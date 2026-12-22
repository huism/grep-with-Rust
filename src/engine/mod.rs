//! 模式匹配层。
//!
//! 核心设计（GREP_PROMPT 第 4 节）：把「是否选中记录」与「打印哪些匹配
//! 区间」分开——`is_match` 是选择快路径，`find`/`find_all` 服务 `-o`/`-b`/`-x`/`-w`。
//!
//! 正则方案依据（详见 docs/COMPATIBILITY.md 与 docs/PROGRESS.md 设计决策）：
//! - BRE/ERE 用 libc 的 POSIX `regcomp/regexec`（经 native/posix.c 垫片）：
//!   支持反向引用（T09）与 POSIX 最左最长（T10 实测 `a|ab` 在 `ab` 上取 `ab`）。
//! - 不用 `regex` crate 作主引擎：POSIX 最左最长语义缺失（T09/T10）。
//! - `-F` 固定字符串走纯 Rust 字节搜索（本目录 fixed.rs）。
//! - `-P` 走 PCRE2（本目录 pcre.rs，dlopen 运行时垫片——左端优先语义、
//!   选项位经验识别；GNU 3.11 实测模型见 COMPATIBILITY「-P PCRE2 实测
//!   语义基线」；单模式限制由 runner 计数检查报错）。
//!
//! 已实测的引擎语义边界（glibc 3.x，对照 GNU grep 3.11）：
//! - `.` 不匹配 NUL（GNU `-a` 模式下 `.` 匹配 NUL——差异 D5，待处置）；
//! - 未配对的 `{` 报 REG_EESCAPE/Unmatched（GNU 视为字面量——差异 D4）；
//! - 模式内嵌 NUL 无法表达（GNU 支持——差异 D6）；
//! - 无 REG_NEWLINE 时 `$` 不匹配尾随 `\n` 之前（行模式记录已去 `\n`，
//!   与 GNU 一致；`-z` 模式待 M3-T4 对照）。

pub mod fixed;
pub mod pcre;
pub mod posix;

pub use fixed::FixedMatcher;
pub use pcre::PcreMatcher;
pub use posix::{EngineError, PosixRegex};

/// 一个匹配区间（记录内字节偏移，半开 `[start, end)`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Match {
    pub start: usize,
    pub end: usize,
}

impl Match {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }
    /// 零宽匹配（GNU `-o` 实测：零宽区间不打印，但记录仍算命中，T11）。
    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }
}

/// 模式语法种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 默认 BRE（GNU grep 缺省）。
    Bre,
    /// `-E` ERE。
    Ere,
    /// `-F` 固定字符串。
    Fixed,
    /// `-P` PCRE2（左端优先；单模式限制由 runner 计数检查）。
    Pcre,
}

/// 匹配器集合：多模式为或关系（GNU：`-e` 与位置模式合并；`-P` 单模式）。
#[derive(Debug)]
pub enum Matcher {
    /// 无任何模式（GNU 实测：空 `-f` 文件 → 无模式 → 一律不命中，rc=1）。
    Empty,
    /// BRE/ERE：每模式一个编译结果。
    Regex(Vec<PosixRegex>),
    /// `-F` 固定字符串。
    Fixed(FixedMatcher),
    /// `-P` PCRE2（单模式；anchored = `-x` 覆盖语义）。
    Pcre(PcreMatcher),
}

/// 编译入口。`patterns` 为已按字节保留的模式列表（可为空 → Matcher::Empty）。
/// `icase` 对应 `-i`：正则路径用 REG_ICASE（glibc 实测在 UTF-8 locale 下做多字节
/// 折叠，与 GNU 一致）；固定串路径做 ASCII 折叠（非 ASCII 折叠属 M4-T2，差异登记）；
/// PCRE 路径用 CASELESS 位。`anchored` 仅对 `Kind::Pcre` 有意义（`-x` 覆盖语义：
/// 匹配期 ANCHORED|ENDANCHORED；GNU 实测）。
pub fn compile(
    kind: Kind,
    patterns: &[Vec<u8>],
    icase: bool,
    anchored: bool,
) -> Result<Matcher, EngineError> {
    if patterns.is_empty() {
        return Ok(Matcher::Empty);
    }
    match kind {
        Kind::Fixed => Ok(Matcher::Fixed(FixedMatcher::new(patterns.to_vec(), icase))),
        Kind::Bre | Kind::Ere => {
            let extended = kind == Kind::Ere;
            let mut res = Vec::with_capacity(patterns.len());
            for p in patterns {
                res.push(PosixRegex::new(p, extended, icase)?);
            }
            Ok(Matcher::Regex(res))
        }
        Kind::Pcre => {
            // GNU 实测：-P 仅支持单模式（计数检查在 runner 层先行报错；
            // 此处防御）。UTF 模式按生效 locale codeset 判定（实测模型）。
            let [pat] = patterns else {
                return Err(EngineError::Pcre(
                    "internal: -P only supports a single pattern".to_string(),
                ));
            };
            Ok(Matcher::Pcre(PcreMatcher::new(
                pat,
                icase,
                anchored,
                pcre::locale_is_utf8(),
            )?))
        }
    }
}

/// ERE 前导未转义 `*` 归一化（GNU 实测：每星一条警告后忽略该星；glibc 报
/// REG_EBADC 错误，差异 D7 的处置）。返回（去掉前导星后的模式切片，星数）。
/// BRE 的 `*` 是字面量（两端一致），不适用；`\*` 有转义不剥离。
pub fn normalize_ere_leading_stars(pattern: &[u8]) -> (&[u8], usize) {
    let mut start = 0;
    let mut stars = 0;
    while start < pattern.len() && pattern[start] == b'*' {
        stars += 1;
        start += 1;
    }
    (&pattern[start..], stars)
}

/// 词构成字符（C locale 实测：alnum + `_`；UTF-8 locale 的 Unicode 词构成
/// 属 M4-T2，差异登记）。
pub fn word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `-w` 边界检查（GNU 实测）：匹配区间前后须为非词字符或记录边界；
/// 零宽区间恒不满足（实测 `-w ''` 永不命中，rc=1）。
pub fn boundary_ok(rec: &[u8], m: &Match) -> bool {
    if m.is_empty() {
        return false;
    }
    let before_ok = m.start == 0 || !word_char(rec[m.start - 1]);
    let after_ok = m.end == rec.len() || !word_char(rec[m.end]);
    before_ok && after_ok
}

impl Matcher {
    /// 是否选中记录（选择与区间打印分离的「选择」半边）。
    pub fn is_match(&self, rec: &[u8], scratch: &mut Vec<u8>) -> bool {
        match self {
            Matcher::Empty => false,
            Matcher::Fixed(f) => f.is_match(rec),
            Matcher::Pcre(p) => p.find_from(rec, 0).is_some(),
            Matcher::Regex(res) => res
                .iter()
                .any(|re| re.find_with_scratch(rec, scratch).is_some()),
        }
    }

    /// 最左匹配。多正则模式间：起始最小者胜；同起始取最长；再同取模式序
    /// 靠前（GNU 合并 DFA 的同分规则待 M2-T4 实测校正，已登记假设）。
    pub fn find(&self, rec: &[u8], scratch: &mut Vec<u8>) -> Option<Match> {
        self.find_from(rec, scratch, 0)
    }

    /// 起始位置 ≥ `from` 的最左匹配（`-w` 的边界过滤迭代用：GNU 实测
    /// `-w` 是最左「边界有效」匹配，而非对最左匹配的事后检查——
    /// `afoo foo` 中 `-w foo` 命中第二个 foo）。
    pub fn find_from(&self, rec: &[u8], scratch: &mut Vec<u8>, from: usize) -> Option<Match> {
        match self {
            Matcher::Empty => None,
            Matcher::Fixed(f) => f.find_from(rec, from),
            Matcher::Pcre(p) => p.find_from(rec, from),
            Matcher::Regex(res) => {
                if from > rec.len() {
                    return None;
                }
                let mut best: Option<(usize, usize, usize)> = None; // (start, end, idx)
                for (idx, re) in res.iter().enumerate() {
                    if let Some(m) = re.find_from_with_scratch(rec, scratch, from) {
                        let cand = (m.start, m.end, idx);
                        best = Some(match best {
                            Some(b) if better(cand, b) => cand,
                            Some(b) => b,
                            None => cand,
                        });
                    }
                }
                best.map(|(s, e, _)| Match::new(s, e))
            }
        }
    }

    /// `-o` 输出区间：自左向右不重叠；零宽区间不输出（GNU 实测：T11 `-o '^'`
    /// 输出空但 rc=0；`-o 'x*'` 于 `aba` 输出空）。多模式下按（起始升序、
    /// 同起始最长优先）贪心取不重叠——GNU 合并引擎的精确同分规则待实测。
    pub fn find_all(&self, rec: &[u8], scratch: &mut Vec<u8>) -> Vec<Match> {
        match self {
            Matcher::Empty => Vec::new(),
            Matcher::Fixed(f) => f.find_all(rec),
            Matcher::Pcre(p) => p.find_all(rec),
            Matcher::Regex(res) => {
                if res.len() == 1 {
                    return res[0].find_all_with_scratch(rec, scratch);
                }
                let mut cands: Vec<(Match, usize)> = Vec::new();
                for (idx, re) in res.iter().enumerate() {
                    for m in re.find_all_with_scratch(rec, scratch) {
                        if !m.is_empty() {
                            cands.push((m, idx));
                        }
                    }
                }
                cands.sort_unstable_by_key(|(m, idx)| (m.start, std::cmp::Reverse(m.end), *idx));
                let mut out = Vec::new();
                let mut last_end = 0usize;
                for (m, _) in cands {
                    if m.start >= last_end {
                        last_end = m.end;
                        out.push(m);
                    }
                }
                out
            }
        }
    }
}

/// 候选比较：起始小者优先；同起始长者优先；再同模式序小者优先。
fn better(a: (usize, usize, usize), b: (usize, usize, usize)) -> bool {
    (a.0, std::cmp::Reverse(a.1), a.2) < (b.0, std::cmp::Reverse(b.1), b.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compile_empty_is_never_match() {
        let m = compile(Kind::Bre, &[], false, false).unwrap();
        let mut s = Vec::new();
        assert!(!m.is_match(b"anything", &mut s));
        assert_eq!(m.find(b"anything", &mut s), None);
        assert!(m.find_all(b"anything", &mut s).is_empty());
    }

    #[test]
    fn compile_fixed_empty_pattern_matches_everything() {
        // GNU 实测：`-e ''` 命中所有记录（含空行）；`-v -e ''` 选中集为空（T04）
        let m = compile(Kind::Fixed, &[b"".to_vec()], false, false).unwrap();
        let mut s = Vec::new();
        assert!(m.is_match(b"a", &mut s));
        assert!(m.is_match(b"", &mut s));
    }

    #[test]
    fn multi_pattern_or() {
        let m = compile(Kind::Bre, &[b"x".to_vec(), b"y".to_vec()], false, false).unwrap();
        let mut s = Vec::new();
        assert!(m.is_match(b"y", &mut s));
        assert!(!m.is_match(b"z", &mut s));
    }
}
