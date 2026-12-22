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
//! - ERE 前导操作符/花括号：GNU 两阶段管线（regcomp 校验 + dfa 告警/退化
//!   语义）已按 `normalize_ere` 归一化处置（差异 D4/D7）；前导花括号模式
//!   的 `-o` 区间两阶段分叉已登记；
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

/// GNU regex `RE_DUP_MAX`（实测 GNU grep 3.11 lib/regex.h：0x7fff）。
/// 区间数字按 `MIN(RE_DUP_MAX + 1, …)` 饱和；超过即 "too big" 错误。
pub const RE_DUP_MAX: u64 = 32767;

/// ERE 归一化扫描结果（GNU grep 3.11 两阶段管线的处置载体，差异 D4/D7）。
///
/// GNU 实测管线（lib/dfa.c + lib/regcomp.c + src/dfasearch.c 源码核对）：
/// - stage-1：bundled GNU regex（regcomp）逐模式校验，任何错误立即终止
///   （大写文案；`-f` 来源加 `文件:行号:` 前缀——登记于 D9），stage-2 警告
///   全部不再发出；
/// - stage-2：自带 DFA（dfa.c）按序解析合并模式串：前导操作符（`*` `+`
///   `?`）与前导区间状 `{...}`（laststart：模式首、`(`、`|`、`^`/`$` 之后
///   仍为真）各发一条警告，随后按退化语义处理；溢出报小写
///   "regular expression too big" 并终止。
///
/// 本扫描以归一化字节流复现 stage-2 的**选择语义**（glibc 编译），警告与
/// 致命标志交 runner 按 GNU 时序发射。前导花括号模式的 `-o` 区间在 GNU
/// 走 stage-1 文案（丢弃 `{` 后解析余部），与本扫描的选择语义分叉——
/// 病理组合，登记于 COMPATIBILITY。
#[derive(Debug)]
pub struct NormScan {
    /// 归一化后的模式字节（交 glibc 编译）。
    pub bytes: Vec<u8>,
    /// 依序发出的警告全文（含 `warning: ` 前缀；GNU：-s/-q 不抑制）。
    pub warnings: Vec<String>,
    /// stage-1 致命（非前导 `{}`、`{n>m}`、`{n,m}` 双逗号形态、数值溢出）：
    /// glibc 对保留字节报同核错误；GNU 在 stage-1 即终止（警告全抑制）。
    pub stage1_fatal: bool,
    /// 前导有效区间且数值溢出：GNU 警告后报 "regular expression too big"
    /// （原文、小写、无 POSIX 包装）。
    pub too_big: bool,
}

impl NormScan {
    /// 非 ERE 路径：原样透传（无警告、无致命）。
    pub fn plain(pattern: &[u8]) -> NormScan {
        NormScan {
            bytes: pattern.to_vec(),
            warnings: Vec::new(),
            stage1_fatal: false,
            too_big: false,
        }
    }
}

/// `fetch_number` 等价（GNU regcomp.c 实测语义）：自 `j` 扫描数字；
/// 停于 `}`/`,`/串尾。返回（数值，终止字符，终止位）；数值：-1 空字段、
/// -2 含非数字（粘性）、否则饱和于 RE_DUP_MAX+1。
fn fetch_number_like(p: &[u8], mut j: usize) -> (i64, u8, usize) {
    let mut num: i64 = -1;
    while j < p.len() {
        let c = p[j];
        if c == b'}' {
            return (num, b'}', j);
        }
        if c == b',' {
            return (num, b',', j);
        }
        if c.is_ascii_digit() {
            num = if num == -2 {
                -2
            } else if num == -1 {
                i64::from(c - b'0')
            } else {
                (num * 10 + i64::from(c - b'0')).min(RE_DUP_MAX as i64 + 1)
            };
        } else {
            num = -2;
        }
        j += 1;
    }
    (-2, 0, j)
}

/// dfa.c 区间解析（stage-2 语义）：自 `{`（索引 `i`）扫描 min/max。
/// 返回（`}` 后一索引或扫描停位，minrep，maxrep；-1 表示缺省）。
fn dfa_interval(p: &[u8], i: usize) -> (usize, i64, i64) {
    let mut j = i + 1;
    let mut minrep: i64 = -1;
    while j < p.len() && p[j].is_ascii_digit() {
        minrep = if minrep < 0 {
            i64::from(p[j] - b'0')
        } else {
            (minrep * 10 + i64::from(p[j] - b'0')).min(RE_DUP_MAX as i64 + 1)
        };
        j += 1;
    }
    let mut maxrep: i64 = -1;
    if j < p.len() && p[j] == b',' {
        if minrep < 0 {
            minrep = 0;
        }
        j += 1;
        while j < p.len() && p[j].is_ascii_digit() {
            maxrep = if maxrep < 0 {
                i64::from(p[j] - b'0')
            } else {
                (maxrep * 10 + i64::from(p[j] - b'0')).min(RE_DUP_MAX as i64 + 1)
            };
            j += 1;
        }
    } else if j < p.len() {
        maxrep = minrep;
    }
    let closed = j < p.len() && p[j] == b'}';
    if closed {
        j += 1;
    }
    (j, minrep, maxrep)
}

/// POSIX ERE 括号类扫描（GNU/glibc 实测一致：类内反斜杠不转义；首个 `]`
/// （`[`/`[^` 之后）为成员；`[:...:]` 为字符类）。返回类结束 `]` 后一
/// 索引；未闭合返回 `p.len()`（余部整体视为类内——glibc 同报错）。
fn class_end(p: &[u8], start: usize) -> usize {
    let mut j = start + 1;
    if j < p.len() && p[j] == b'^' {
        j += 1;
    }
    if j < p.len() && p[j] == b']' {
        j += 1;
    }
    while j < p.len() {
        if p[j] == b']' {
            return j + 1;
        }
        if p[j] == b'[' && j + 1 < p.len() && p[j + 1] == b':' {
            // [:...:] 字符类：定位收尾 ":]"
            if let Some(k) = p[j + 2..].windows(2).position(|w| w == b":]") {
                j = j + 2 + k + 2;
                continue;
            }
        }
        j += 1;
    }
    p.len()
}

/// ERE 前导操作符/花括号归一化扫描（GNU 实测两阶段管线处置，差异 D4/D7）。
///
/// - 前导（laststart）操作符 `*` `+` `?`：各发一条警告后剥离（GNU 退化
///   语义 ≡ 忽略；stage-1 同丢弃，`-o` 区间一致）。
/// - 前导区间状 `{...}`（闭合且内容纯数字/逗号序）：警告后以 `()`（空
///   匹配原子）替换——GNU stage-2 退化语义（选择一切记录）；`-o` 区间
///   分叉已登记。数值溢出（maxrep ≥ RE_DUP_MAX+1）：警告 + `too_big`。
/// - 前导非区间状/未闭合/`{n>m}`：字面量化 `\{`（无警告；GNU stage-2
///   RE_INVALID_INTERVAL_ORD 回退，stage-1 丢弃 `{` 解析余部——选择语义
///   一致，`-o` 分叉登记）。
/// - 非前导：stage-1 致命形态（`{}`、`{n>m}`、`{n,m}` 后非 `}`、数值
///   溢出）原样保留（glibc 报同核错误）；回退形态（含非数字、未闭合）
///   字面量化；有效区间原样保留（glibc 区间语义一致，含 `{,m}`≡`{0,m}`）。
/// - **锚后段族**（ERE：`^`/`$` 因 RE_CONTEXT_INDEP_ANCHORS 恒为锚——
///   glibc REG_EXTENDED 同位，实测 `a^b`/`x$y` 中段均不匹配字面量）：
///   锚使 stage-1 parse_expr 提前返回，紧随的操作符/`{` 位于表达式段首
///   → stage-1 一律剥离（INDEP_OPS；GNU RE_SYNTAX_EGREP 清除
///   RE_CONTEXT_INVALID_OPS，故无 stage-1 错误——glibc REG_EXTENDED 保留
///   该位会报 BADRPT，必须由本扫描消除）；选择语义由 stage-2 决定
///   （GNU grep 3.11 实测）：
///   - 操作符链含 `*`/`?` → 零宽断言重复 ≡ ε → **移除锚字节**（`x$*y`
///     ≡ "xy"、`^*x` ≡ "x" 任意处；警告仅在 laststart 时发）；链全 `+`
///     → ≡ 锚本身（`x$+y` 中 y 在行尾后 → 永不匹配；`x$+` ≡ "x" 行尾）。
///   - `{...}`：无效 → 字面量化 `\{`（断链）；有效且溢出 → `too_big`
///     （dfa.c 检查无条件；laststart 假 → 无警告、runner 发小写错误）；
///     minrep==0 → ε 移除锚（`x${0}y` ≡ "xy"）；minrep≥1 → 剥离花括号
///     保留锚（`x${2}` ≡ "x" 行尾；`x${2}y` 永不匹配）。
/// - 未探测的链式组合（锚移除后再随操作符/花括号、双锚链溢出等）登记为
///   病理边缘；`-o`/`-b` 区间在锚后段族走 stage-1 文案，分叉同前导族登记。
///
/// BRE 不适用（花括号/操作符均为字面量，两端一致）；`-F`/`-P` 不归一化。
pub fn normalize_ere(pattern: &[u8]) -> NormScan {
    let mut out: Vec<u8> = Vec::with_capacity(pattern.len() + 8);
    let mut warnings: Vec<String> = Vec::new();
    let mut stage1_fatal = false;
    let mut too_big = false;
    // laststart（GNU dfa.c lex.laststart）：模式首为真；`(`、`|` 置真；
    // `)` 与普通原子置假；`^`/`$` 锚与操作符不改变；REPMN 置假。
    let mut laststart = true;
    // 锚后段（at_seg）：末位 token 为 `^`/`$` 锚、或锚后链中已剥离的操作符
    // /保留锚的花括号——stage-1 视后续操作符/`{` 为段首（剥离不报错）。
    // anchor_idx：锚字节串在 out 中的起始索引（ε 处置时 truncate 移除）。
    let mut at_seg = false;
    let mut anchor_idx: Option<usize> = None;
    let mut i = 0;
    while i < pattern.len() {
        match pattern[i] {
            b'\\' => {
                out.push(pattern[i]);
                if i + 1 < pattern.len() {
                    out.push(pattern[i + 1]);
                    i += 2;
                } else {
                    i += 1;
                }
                laststart = false;
                at_seg = false;
                anchor_idx = None;
            }
            b'[' => {
                let end = class_end(pattern, i);
                out.extend_from_slice(&pattern[i..end]);
                i = end;
                laststart = false;
                at_seg = false;
                anchor_idx = None;
            }
            b'^' | b'$' => {
                if anchor_idx.is_none() {
                    anchor_idx = Some(out.len());
                }
                out.push(pattern[i]);
                i += 1;
                at_seg = true;
                // laststart 不变（GNU 实测：'^+x' 仍告警；'x$*y' 无告警）
            }
            b'(' => {
                out.push(pattern[i]);
                i += 1;
                laststart = true;
                at_seg = false;
                anchor_idx = None;
            }
            b')' => {
                out.push(pattern[i]);
                i += 1;
                laststart = false;
                at_seg = false;
                anchor_idx = None;
            }
            b'|' => {
                out.push(pattern[i]);
                i += 1;
                laststart = true;
                at_seg = false;
                anchor_idx = None;
            }
            b'*' | b'+' | b'?' => {
                if laststart {
                    warnings.push(format!(
                        "warning: {} at start of expression",
                        pattern[i] as char
                    ));
                    // 警告照发（GNU：laststart 即告警，与锚后段族叠加亦然）
                }
                if at_seg {
                    // 锚后段首：stage-1 剥离（INDEP_OPS）；stage-2 零宽断言
                    // 重复——链含 `*`/`?` → ε（移除锚串）；`+` → 保留锚
                    // （链状态延续，后续操作符/花括号仍在段首）。
                    if pattern[i] == b'*' || pattern[i] == b'?' {
                        if let Some(s) = anchor_idx.take() {
                            out.truncate(s);
                        }
                    }
                } else if !laststart {
                    out.push(pattern[i]); // 普通操作符
                }
                // laststart 且非锚后段：剥离（退化，GNU 忽略）；laststart 不变
                i += 1;
            }
            b'{' => {
                if laststart {
                    // stage-2（dfa.c）语义
                    let (j, minrep, maxrep) = dfa_interval(pattern, i);
                    let invalid = minrep < 0
                        || (maxrep >= 0 && minrep > maxrep)
                        || pattern.get(j - 1) != Some(&b'}');
                    if invalid {
                        // RE_INVALID_INTERVAL_ORD → 字面量（无警告）
                        out.push(b'\\');
                        out.push(b'{');
                        i += 1;
                        laststart = false;
                    } else {
                        warnings.push("warning: {...} at start of expression".to_string());
                        if maxrep > RE_DUP_MAX as i64 {
                            too_big = true;
                            // 字节保留字面量化（runner 将在警告后报错终止）
                            out.push(b'\\');
                            out.push(b'{');
                            i += 1;
                        } else {
                            // 退化空匹配原子：GNU 选择一切记录
                            out.extend_from_slice(b"()");
                            i = j;
                        }
                        laststart = false;
                    }
                    // 前导花括号已消费（锚链断开——后续操作符按普通语义）
                    at_seg = false;
                    anchor_idx = None;
                } else if at_seg {
                    // 锚后段首：stage-1 剥离 `{`（parse_expr 因锚提前返回，
                    // INDEP_OPS 丢弃 `{` 重解析余部——无 stage-1 错误可能；
                    // glibc REG_EXTENDED 含 RE_CONTEXT_INVALID_OPS 会报
                    // BADRPT/ESIZE，故必须在此消除）。选择语义由 stage-2
                    // dfa.c 决定（laststart 假 → 无警告）：
                    let (j, minrep, maxrep) = dfa_interval(pattern, i);
                    let invalid = minrep < 0
                        || (maxrep >= 0 && minrep > maxrep)
                        || pattern.get(j - 1) != Some(&b'}');
                    if invalid {
                        // RE_INVALID_INTERVAL_ORD → 字面量（断链）
                        out.push(b'\\');
                        out.push(b'{');
                        i += 1;
                        at_seg = false;
                        anchor_idx = None;
                    } else if maxrep > RE_DUP_MAX as i64 {
                        // dfa.c 溢出检查无条件（无警告）：runner 发小写
                        // "regular expression too big" 后 rc2（字节无关）
                        too_big = true;
                        i = j;
                    } else if minrep == 0 {
                        // {0}/{0,n}：退化移除前件或 QMARK/PLUS 零宽 → ε
                        if let Some(s) = anchor_idx.take() {
                            out.truncate(s);
                        }
                        i = j;
                        // 锚链状态延续（stage-2 closure 继续处理链后续）
                    } else {
                        // {n≥1}/{n,}：锚重复 ≡ 锚本身（零宽可在边界满足）
                        // → 剥离花括号、保留锚（链状态延续）
                        i = j;
                    }
                } else {
                    // stage-1（regcomp parse_dup_op + fetch_number 语义）先行
                    // 校验：致命形态原样保留（glibc 报同核错误），回退形态
                    // 字面量化，有效区间原样保留（glibc 区间语义一致）。
                    let (start0, tok1, j1) = fetch_number_like(pattern, i + 1);
                    enum Stage1 {
                        Fatal,
                        Rollback,
                        Valid,
                    }
                    let verdict = if start0 == -1 && tok1 != b',' {
                        Stage1::Fatal // '{}' → REG_BADBR
                    } else if start0 == -2 {
                        Stage1::Rollback // 含非数字（粘性 -2）→ 回退字面量
                    } else {
                        let start = if start0 == -1 { 0 } else { start0 };
                        let (end, tok2) = if tok1 == b',' {
                            let (e, t, _) = fetch_number_like(pattern, j1 + 1);
                            (e, t)
                        } else {
                            // tok1 == '}'（End 已由 start0 == -2 覆盖）
                            (start, b'}')
                        };
                        if end == -2 {
                            Stage1::Rollback
                        } else if (end != -1 && start > end)
                            || tok2 != b'}'
                            || (if end == -1 { start } else { end }) > RE_DUP_MAX as i64
                        {
                            Stage1::Fatal // REG_BADBR（{n>m}、{n,m} 后非 '}'）/ REG_ESIZE 溢出
                        } else {
                            Stage1::Valid
                        }
                    };
                    stage1_fatal |= matches!(verdict, Stage1::Fatal);
                    if matches!(verdict, Stage1::Rollback) {
                        out.push(b'\\');
                    }
                    out.push(pattern[i]);
                    i += 1;
                    laststart = false;
                }
            }
            other => {
                out.push(other);
                i += 1;
                laststart = false;
                at_seg = false;
                anchor_idx = None;
            }
        }
    }
    NormScan {
        bytes: out,
        warnings,
        stage1_fatal,
        too_big,
    }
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

    // M4-T3：normalize_ere 两阶段管线扫描（GNU grep 3.11 源码核对 + 探测）

    #[test]
    fn normalize_ere_leading_intervals() {
        // {2}：警告 + () 退化（GNU stage-2：前导有效区间 → REPMN 退化）
        let s = normalize_ere(b"{2}");
        assert_eq!(s.bytes, b"()");
        assert_eq!(
            s.warnings,
            vec!["warning: {...} at start of expression".to_string()]
        );
        assert!(!s.stage1_fatal && !s.too_big);
        // {2}abc{3}：前导退化 + 非前导区间保留（≡ abccc）
        let s = normalize_ere(b"{2}abc{3}");
        assert_eq!(s.bytes, b"()abc{3}");
        assert_eq!(s.warnings.len(), 1);
        // {2}{3}：第二个非前导（laststart 已假）→ 区间保留
        let s = normalize_ere(b"{2}{3}");
        assert_eq!(s.bytes, b"(){3}");
        assert_eq!(s.warnings.len(), 1);
        // 溢出边界：32767 不溢出；32768/99999 饱和 → too_big（警告 + 小写错误）
        let s = normalize_ere(b"{32767}");
        assert!(!s.too_big);
        assert_eq!(s.bytes, b"()");
        for pat in ["{32768}", "{99999}", "{2,32768}", "{,32768}"] {
            let s = normalize_ere(pat.as_bytes());
            assert!(s.too_big, "{pat}");
            assert_eq!(s.warnings.len(), 1, "{pat}");
        }
    }

    #[test]
    fn normalize_ere_leading_invalid_literal() {
        // 无效/回退形态：字面量化 \{，无警告（stage-1 丢弃前导 `{` 不报错）
        for pat in [
            "{2x}",
            "{999...}",
            "{999...,}",
            "{2,999...}",
            "{2, 3}",
            "{ 2}",
            "{2,3x}",
            "{}",
            "{2,1}",
            "{2,3,4}",
            "{",
            "{2",
            "{2*}",
        ] {
            let s = normalize_ere(pat.as_bytes());
            assert!(s.warnings.is_empty(), "{pat}");
            assert!(!s.stage1_fatal && !s.too_big, "{pat}");
            assert!(s.bytes.starts_with(b"\\{"), "{pat}: {:?}", s.bytes);
        }
    }

    #[test]
    fn normalize_ere_operators() {
        // 前导操作符：警告 + 剥离（退化忽略）
        let s = normalize_ere(b"*x");
        assert_eq!(s.bytes, b"x");
        assert_eq!(
            s.warnings,
            vec!["warning: * at start of expression".to_string()]
        );
        assert_eq!(normalize_ere(b"*+x").warnings.len(), 2);
        // ^ 不清 laststart：警告照发；+ 保留锚（≡ ^x）
        let s = normalize_ere(b"^+x");
        assert_eq!(s.bytes, b"^x");
        assert_eq!(
            s.warnings,
            vec!["warning: + at start of expression".to_string()]
        );
        // `*` 链 → ε：锚移除（GNU 实测 ^*x ≡ x 任意处）
        let s = normalize_ere(b"^*x");
        assert_eq!(s.bytes, b"x");
        assert_eq!(s.warnings.len(), 1);
        // ( 与 | 置 laststart 真
        assert_eq!(normalize_ere(b"({2})").warnings.len(), 1);
        let s = normalize_ere(b"a|{2}");
        assert_eq!(s.bytes, b"a|()");
        assert_eq!(s.warnings.len(), 1);
        // ) 清 laststart → 非前导区间保留
        let s = normalize_ere(b"(a){2}");
        assert!(s.warnings.is_empty());
        assert_eq!(s.bytes, b"(a){2}");
    }

    #[test]
    fn normalize_ere_anchor_segment_family() {
        // 锚后段（laststart 假）：操作符链 */? → ε 移除锚；+ → 保留锚
        let s = normalize_ere(b"x$*y");
        assert_eq!(s.bytes, b"xy");
        assert!(s.warnings.is_empty());
        let s = normalize_ere(b"x$+y");
        assert_eq!(s.bytes, b"x$y");
        let s = normalize_ere(b"x$**y");
        assert_eq!(s.bytes, b"xy");
        // 花括号：{n≥1} 剥括号保留锚；{0} 族移除锚；溢出 → too_big 无警告
        let s = normalize_ere(b"x${2}y");
        assert_eq!(s.bytes, b"x$y");
        let s = normalize_ere(b"x${0}y");
        assert_eq!(s.bytes, b"xy");
        let s = normalize_ere(b"x${32768}y");
        assert!(s.too_big);
        assert!(s.warnings.is_empty()); // laststart 假 → 无警告
        // 无效花括号 → 字面量化断链
        let s = normalize_ere(b"x${2x}y");
        assert_eq!(s.bytes, b"x$\\{2x}y");
    }

    #[test]
    fn normalize_ere_nonleading_stage1() {
        // 有效区间原样保留（glibc 同核区间语义，含 {,m}≡{0,m} 与 {0} 退化）
        for pat in ["a{2,3}", "a{,3}", "a{0}", "a{2,}", "a{0,0}", "a{2,32767}"] {
            let s = normalize_ere(pat.as_bytes());
            assert_eq!(s.bytes, pat.as_bytes(), "{pat}");
            assert!(!s.stage1_fatal && !s.too_big, "{pat}");
            assert!(s.warnings.is_empty(), "{pat}");
        }
        // stage-1 致命形态原样保留（glibc 报同核错误；D9 文案差异登记）
        for pat in [
            "a{}",
            "a{2,1}",
            "a{2,3,4}",
            "a{32768}",
            "a{2,32768}",
            "a{,32768}",
            "a{99999}",
            "a{2,3,4x}",
        ] {
            let s = normalize_ere(pat.as_bytes());
            assert!(s.stage1_fatal, "{pat}");
            assert_eq!(s.bytes, pat.as_bytes(), "{pat}");
        }
        // 回退形态（含非数字/未闭合/粘性）→ 字面量化
        for pat in [
            "a{2x}",
            "a{999...}",
            "a{2, 3}",
            "a{ 2}",
            "a{2,3x}",
            "a{999...,}",
        ] {
            let s = normalize_ere(pat.as_bytes());
            assert!(!s.stage1_fatal, "{pat}");
            assert!(s.bytes.starts_with(b"a\\{"), "{pat}: {:?}", s.bytes);
        }
    }
}
