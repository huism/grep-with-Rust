//! `-F` 固定字符串匹配：纯 Rust 字节级搜索，不经过正则引擎。
//!
//! GNU 实测定下的语义（docs/COMPATIBILITY.md）：
//! - 空模式字符串（`-e ''`）命中所有记录（零宽）；`-v -e ''` 选中集为空（T04）。
//! - 空模式**文件**（0 字节）＝无模式 → 一律不命中（rc=1）；只含换行的
//!   `-f` 文件＝一个空模式 → 命中所有。该区分在 `-f` 解析层落实（runner）。
//! - 多模式或关系；`-o` 的最左规则与同起始优先级：实测 GNU `-Fo -e a -e ab`
//!   于 "ab" 输出 "ab"（最长优先）✓ 本实现一致。
//! - `-i`（M4-T2 处置）：GNU 双路径——模式字符全部「单字节且折叠对应集
//!   亦单字节（或无对应且字节 toupper 稳定）」→ bm/Fcompile 字节路径
//!   （ASCII 折叠等价）；否则模式转 DFA 逐字符折叠（`case_folded_counterparts`
//!   集：towupper/towlower + lonesome 表，GNU lib/localeinfo.c）——非法模式
//!   字节 ≈ 字面字节等价（GNU BACKREF 行为，probeL4 实测：`\xff` 模式仅
//!   命中含 `\xff` 主语）。本实现同构双路径（`CompiledPat::Bytes` /
//!   `::Chars`）；Unicode 折叠行为差分 U 组（真实 locale 子进程）验证。
//! - 固定串原生支持模式/记录内嵌 NUL（POSIX 引擎的差异 D6 不适用）。
//!
//! 性能：朴素扫描；正确性基线建立后按 M5-T4 换 memchr/Commentz-Walter。

use super::Match;
use crate::uni;

/// 编译后的模式（构造期按 locale 选定路径）。
#[derive(Debug)]
enum CompiledPat {
    /// 字节级比较（无折叠；或 icase 且全字符折叠仅及单字节——ASCII 折叠
    /// 与 GNU bm 字节路径等价，实测 M08/ECOLE~École 类）。
    Bytes(Vec<u8>),
    /// 字符级折叠（GNU DFA 路径等价）：逐元素——有效字符 → 折叠集
    /// （GNU `case_folded_counterparts`：{c} ∪ counterparts）；非法模式
    /// 字节 → 字面字节（GNU BACKREF ≈ 字节等价）。
    Chars(Vec<CharEl>),
}

#[derive(Debug)]
enum CharEl {
    /// 有效字符的折叠集（含自身）。
    Fold(Vec<i32>),
    /// 非法模式字节 → 字面量匹配。
    Lit(u8),
}

impl CompiledPat {
    fn new(pat: &[u8], icase: bool) -> Self {
        if !icase {
            return Self::Bytes(pat.to_vec());
        }
        // 路径判定（GNU fgrep_icase_available/fgrep_icase_charlen 等价）：
        // - 单字节字符：折叠对应集全为单字节（<0x80）→ 字节级（bm trans
        //   等价——ASCII 折叠）；否则字符级。
        // - 多字节字符：**有任何折叠对应集** → 字符级（GNU：multibyte +
        //   counterparts → DFA；ı/ſ 的对应集虽为 ASCII 字母亦触发——
        //   probeL4 实测 GNU 折叠 ı~i、ſ~s）；无对应集（如 中）→ 字节级
        //   （GNU bm 字节路径 ≈ 精确字节；toupper 字节稳定性未建模——
        //   C/UTF-8 系恒等，登记）。
        // - 非法字节 → 字符级（Lit 字面 ≈ GNU BACKREF 字节等价）。
        let mut chars = false;
        let mut i = 0;
        while i < pat.len() {
            match uni::decode_char(&pat[i..]) {
                Some((wc, len)) => {
                    let cps = uni::folded_counterparts(wc);
                    let ok = if len == 1 {
                        cps.iter().all(|&c| c < 0x80)
                    } else {
                        cps.is_empty()
                    };
                    if !ok {
                        chars = true;
                        break;
                    }
                    i += len;
                }
                None => {
                    chars = true;
                    break;
                }
            }
        }
        if !chars {
            return Self::Bytes(pat.to_vec());
        }
        let mut els = Vec::new();
        let mut i = 0;
        while i < pat.len() {
            match uni::decode_char(&pat[i..]) {
                Some((wc, len)) => {
                    els.push(CharEl::Fold(uni::fold_set(wc)));
                    i += len;
                }
                None => {
                    els.push(CharEl::Lit(pat[i]));
                    i += 1;
                }
            }
        }
        Self::Chars(els)
    }

    /// 字符级匹配：自 `start` 起逐元素比对；成功返回终点偏移。
    fn match_at(&self, rec: &[u8], els: &[CharEl], start: usize) -> Option<usize> {
        let mut p = start;
        for el in els {
            match el {
                CharEl::Lit(b) => {
                    if rec.get(p) == Some(b) {
                        p += 1;
                    } else {
                        return None;
                    }
                }
                CharEl::Fold(set) => {
                    let (wc, len) = uni::decode_char(&rec[p..])?;
                    if set.contains(&wc) {
                        p += len;
                    } else {
                        return None;
                    }
                }
            }
        }
        Some(p)
    }
}

#[derive(Debug)]
pub struct FixedMatcher {
    pats: Vec<CompiledPat>,
    icase: bool,
}

impl FixedMatcher {
    pub fn new(pats: Vec<Vec<u8>>, icase: bool) -> Self {
        Self {
            pats: pats.iter().map(|p| CompiledPat::new(p, icase)).collect(),
            icase,
        }
    }

    /// 字节（串）比较；icase 时按 ASCII 折叠比较（Unicode 折叠在
    /// `CompiledPat::Chars` 路径）。
    /// clippy::manual_ignore_case_cmp 豁免：建议的 `eq_ignore_ascii_case`
    /// 面向 str/整体切片，此处需要逐字节折叠语义，保留显式实现。
    #[allow(clippy::manual_ignore_case_cmp)]
    fn bytes_eq(&self, a: &[u8], b: &[u8]) -> bool {
        if !self.icase {
            return a == b;
        }
        a.iter()
            .zip(b)
            .all(|(x, y)| x.to_ascii_lowercase() == y.to_ascii_lowercase())
    }

    /// Apple 批次 AA-3 `-F` 二进制模拟：二进制文件上下文 + 多字节 locale
    /// 下，Apple `-F` 经系统 regcomp(REG_NOSPEC)（UTF-8 编译）× rdar
    /// 10462853 C 执行 → 含多字节字符的字面量恒 NOMATCH（probe-aa3 实测：
    /// 'éx'/'héllo' → 0；ASCII 字面量照常字节匹配；C locale 下模式按
    /// 字节编译执行 → 匹配——守卫含 multibyte() 门）。非法模式字节已在
    /// 编译层 rc2（engine::compile_collected 验证），不会走到这里。
    /// 单字节 locale / 非二进制上下文恒 false → 零行为变化。
    #[cfg(target_vendor = "apple")]
    fn binary_nomatch(pat: &CompiledPat) -> bool {
        super::binctx::get() && uni::multibyte() && pat.has_non_ascii()
    }

    /// 单模式最左出现位置（起始 ≥ from）。空模式 → 在 `from` 处零宽命中
    /// （随 from 前进，避免 `-w` 迭代死循环；GNU 实测 `-w ''` 永不命中，
    /// 由 boundary_ok 对零宽恒假保证）。
    fn find_in(&self, rec: &[u8], pat: &CompiledPat, from: usize) -> Option<Match> {
        #[cfg(target_vendor = "apple")]
        {
            if Self::binary_nomatch(pat) {
                return None;
            }
        }
        if from > rec.len() {
            return None;
        }
        match pat {
            CompiledPat::Bytes(p) => {
                if p.is_empty() {
                    return Some(Match::new(from, from));
                }
                if p.len() > rec.len() {
                    return None;
                }
                let plen = p.len();
                let last_start = rec.len() - plen;
                if from > last_start {
                    return None;
                }
                for i in from..=last_start {
                    if self.bytes_eq(&rec[i..i + plen], p) {
                        return Some(Match::new(i, i + plen));
                    }
                }
                None
            }
            CompiledPat::Chars(els) => {
                if els.is_empty() {
                    return Some(Match::new(from, from));
                }
                for i in from..=rec.len() {
                    if let Some(end) = pat.match_at(rec, els, i) {
                        return Some(Match::new(i, end));
                    }
                }
                None
            }
        }
    }

    pub fn is_match(&self, rec: &[u8]) -> bool {
        self.pats.iter().any(|p| self.find_in(rec, p, 0).is_some())
    }

    /// 最左匹配；同起始取最长、再同取模式序靠前（GNU 实测一致）。
    pub fn find(&self, rec: &[u8]) -> Option<Match> {
        self.find_from(rec, 0)
    }

    pub fn find_from(&self, rec: &[u8], from: usize) -> Option<Match> {
        self.pats
            .iter()
            .enumerate()
            .filter_map(|(i, p)| self.find_in(rec, p, from).map(|m| (m, i)))
            .min_by_key(|(m, i)| (m.start, std::cmp::Reverse(m.end), *i))
            .map(|(m, _)| m)
    }

    /// `-o` 输出区间：收集全部出现，按（起始升序、同起始最长优先）贪心
    /// 取不重叠；零宽（空模式）不输出（与 POSIX 引擎规则一致，GNU 实测
    /// `-Fo -e ''` 输出空但 rc=0）。
    pub fn find_all(&self, rec: &[u8]) -> Vec<Match> {
        let mut cands: Vec<Match> = Vec::new();
        for p in &self.pats {
            // 零宽模式不产区间（外层规则）；长度不足直接跳过
            if p.is_zero_width() || p.min_len() > rec.len() {
                continue;
            }
            let mut i = 0;
            while i <= rec.len() {
                match self.find_in_at(rec, p, i) {
                    Some(m) => {
                        cands.push(m);
                        i = m.end.max(m.start + 1);
                    }
                    None => break,
                }
            }
        }
        cands.sort_unstable_by_key(|m| (m.start, std::cmp::Reverse(m.end)));
        let mut out = Vec::new();
        let mut last_end = 0usize;
        for m in cands {
            if m.start >= last_end {
                last_end = m.end;
                out.push(m);
            }
        }
        out
    }

    /// 自 `from` 起的单次出现（find_all 内部用）。
    fn find_in_at(&self, rec: &[u8], pat: &CompiledPat, from: usize) -> Option<Match> {
        #[cfg(target_vendor = "apple")]
        {
            if Self::binary_nomatch(pat) {
                return None;
            }
        }
        match pat {
            CompiledPat::Bytes(p) => {
                if p.len() > rec.len() {
                    return None;
                }
                let plen = p.len();
                let last_start = rec.len() - plen;
                if from > last_start {
                    return None;
                }
                for i in from..=last_start {
                    if self.bytes_eq(&rec[i..i + plen], p) {
                        return Some(Match::new(i, i + plen));
                    }
                }
                None
            }
            CompiledPat::Chars(els) => {
                for i in from..=rec.len() {
                    if let Some(end) = pat.match_at(rec, els, i) {
                        if end > i {
                            return Some(Match::new(i, end));
                        }
                    }
                }
                None
            }
        }
    }
}

impl CompiledPat {
    fn is_zero_width(&self) -> bool {
        match self {
            Self::Bytes(b) => b.is_empty(),
            Self::Chars(els) => els.is_empty(),
        }
    }

    /// 模式是否含非 ASCII 字节/字符（Apple AA-3 `-F` 二进制模拟判据，
    /// [`FixedMatcher::binary_nomatch`] 用）。构造期 locale 选路径不影响
    /// 判据：Bytes 查字节 ≥0x80；Chars 查折叠集/字面量 ≥0x80。
    #[cfg(target_vendor = "apple")]
    fn has_non_ascii(&self) -> bool {
        match self {
            Self::Bytes(b) => b.iter().any(|&c| c >= 0x80),
            Self::Chars(els) => els.iter().any(|el| match el {
                CharEl::Fold(set) => set.iter().any(|&c| c >= 0x80),
                CharEl::Lit(b) => *b >= 0x80,
            }),
        }
    }

    fn min_len(&self) -> usize {
        match self {
            Self::Bytes(b) => b.len(),
            // 字符模式：每元素至少消费 1 字节（Fold 有效字符 ≥1 字节、
            // Lit 1 字节）
            Self::Chars(els) => els.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_not_regex() {
        // T03 的固定串部分：'a.b' 是字面量，不匹配 "axb"
        let f = FixedMatcher::new(vec![b"a.b".to_vec()], false);
        assert!(!f.is_match(b"axb"));
        assert!(f.is_match(b"x a.b y"));
    }

    #[test]
    fn icase_ascii_fold() {
        // GNU 实测：-i -F hello 命中 "Hello"（ASCII 部分）
        let f = FixedMatcher::new(vec![b"a.b".to_vec()], true);
        assert!(f.is_match(b"A.B"));
        assert!(f.is_match(b"a.b"));
        let f2 = FixedMatcher::new(vec![b"a.b".to_vec()], false);
        assert!(!f2.is_match(b"A.B"));
    }

    #[test]
    fn empty_pattern_matches_all() {
        let f = FixedMatcher::new(vec![b"".to_vec()], false);
        assert!(f.is_match(b""));
        assert!(f.is_match(b"anything"));
        assert_eq!(f.find(b"abc"), Some(Match::new(0, 0)));
        assert!(f.find_all(b"abc").is_empty()); // 零宽不输出
    }

    #[test]
    fn no_patterns_never_match() {
        let f = FixedMatcher::new(vec![], false);
        assert!(!f.is_match(b"anything"));
    }

    #[test]
    fn multi_pattern_leftmost_longest() {
        let f = FixedMatcher::new(vec![b"a".to_vec(), b"ab".to_vec()], false);
        // 同起始 0：最长 "ab" 优先（GNU 实测 `-Fo -e a -e ab` 于 "ab" → "ab"）
        assert_eq!(f.find(b"ab"), Some(Match::new(0, 2)));
        assert_eq!(f.find_all(b"ab"), vec![Match::new(0, 2)]);
    }

    #[test]
    fn nonoverlapping_scan() {
        let f = FixedMatcher::new(vec![b"aa".to_vec()], false);
        assert_eq!(
            f.find_all(b"aaaa"),
            vec![Match::new(0, 2), Match::new(2, 4)]
        );
        // 重叠候选被贪心跳过
        let f2 = FixedMatcher::new(vec![b"ab".to_vec(), b"bc".to_vec()], false);
        assert_eq!(f2.find_all(b"abc"), vec![Match::new(0, 2)]);
    }

    #[test]
    fn find_from_skips_earlier() {
        let f = FixedMatcher::new(vec![b"foo".to_vec()], false);
        // GNU 实测：'afoo foo' 上 -w foo 的最左有效匹配在第二个 foo
        assert_eq!(f.find_from(b"afoo foo", 0), Some(Match::new(1, 4)));
        assert_eq!(f.find_from(b"afoo foo", 2), Some(Match::new(5, 8)));
        assert_eq!(f.find_from(b"afoo foo", 6), None);
    }

    #[test]
    fn nul_bytes_in_pattern_and_record() {
        // 固定串原生支持 NUL（POSIX 引擎的差异 D6 不适用于 -F）
        let f = FixedMatcher::new(vec![b"a\0b".to_vec()], false);
        assert!(f.is_match(b"xa\0by"));
        assert!(!f.is_match(b"xab y"));
        assert_eq!(f.find(b"xa\0by"), Some(Match::new(1, 4)));
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn has_non_ascii_criteria() {
        // Apple AA-3 判据（locale 无关：Bytes/Chars 两路径均覆盖）
        assert!(!CompiledPat::new(b"abc", false).has_non_ascii());
        assert!(CompiledPat::new("aéb".as_bytes(), false).has_non_ascii());
        // icase 多字节 → Chars 折叠集含 ≥0x80（或 Bytes 路径含 ≥0x80 字节）
        assert!(CompiledPat::new("éx".as_bytes(), true).has_non_ascii());
        // 非法字节 → Lit ≥0x80
        assert!(CompiledPat::new(b"\xff", true).has_non_ascii());
        // ASCII 折叠 → Bytes 全 <0x80
        assert!(!CompiledPat::new(b"aB", true).has_non_ascii());
        // 空模式
        assert!(!CompiledPat::new(b"", false).has_non_ascii());
    }

    #[test]
    fn compiled_pat_paths_c_locale() {
        // 测试进程 C locale：全部模式走字节路径（decode 恒成功、折叠
        // 仅 ASCII 对——单字节）；Unicode 折叠路径归差分 U 组验证。
        let bytes_pat = CompiledPat::new(b"aB", true);
        assert!(matches!(bytes_pat, CompiledPat::Bytes(_)));
        let plain = CompiledPat::new(b"ab", false);
        assert!(matches!(plain, CompiledPat::Bytes(_)));
        // 空模式零宽判定
        assert!(CompiledPat::new(b"", true).is_zero_width());
        assert!(CompiledPat::new(b"", false).is_zero_width());
    }
}
