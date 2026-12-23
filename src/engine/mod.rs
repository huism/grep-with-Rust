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

use crate::uni;

/// Apple 批次 AA-3：每输入二进制文件上下文（rdar 10462853 locale 切换 +
/// `-F` 字面模拟的共享判据）。
///
/// 来源：Apple grep `file.c` grep_open 尾部（L351-358）——open 时一次性
/// 检测：首读 ≤ `MAXBUFSIZ`(32768) 内 memchr NUL → `f->binary`；不受
/// binbehave 限制（`-a`/`-I` 也检测），仅 `-z`（fileeol='\0'）禁用。
/// probe-aa3 实测边界：NUL@32767 → 检测、NUL@32768 → 不检测。
///
/// 消费方：
/// - [`posix::PosixRegex::exec`]：`LocaleGuard` 包装每次 regexec FFI
///   （rdar 10462853：util.c L616-636——检测为二进制 → regexec 前
///   `setlocale(LC_ALL,"C")`、后恢复 `""`；**原始标志**，`-a` 也切）。
/// - [`fixed::FixedMatcher`]：Apple `-F` 经系统 regcomp(REG_NOSPEC)
///   （grep.c:744-757，macOS SDK 定义 REG_NOSPEC=0020）——UTF-8 locale
///   编译的模式在 C locale 执行下含多字节字符者恒 NOMATCH（probe-aa3
///   实测 'éx'/'héllo' → 0；ASCII 模式正常）。
///
/// 线程模型：runner 单线程按输入处理；`setlocale` 是进程全局状态变更——
/// 测试进程（cfg(test)）**不切换**（并行测试线程会在执行中途看到 C
/// locale，批次 Y-remote 同类污染风险；切换行为验证归 CLI 子进程测试），
/// 单字节 locale 下守卫恒 None（C→C 恒等 → 零 setlocale 调用）。
#[cfg(target_vendor = "apple")]
pub(crate) mod binctx {
    use std::cell::Cell;

    thread_local! {
        static IN_BINARY: Cell<bool> = const { Cell::new(false) };
    }

    /// runner 在每输入预扫描后置位（原始检测标志，不含 binbehave 过滤）。
    pub(crate) fn set(v: bool) {
        IN_BINARY.with(|c| c.set(v));
    }

    /// 当前输入是否处于二进制文件上下文。
    pub(crate) fn get() -> bool {
        IN_BINARY.with(|c| c.get())
    }

    /// regexec locale 切换守卫（rdar 10462853）。二进制上下文未激活、
    /// 单字节 locale（[`crate::uni::multibyte`] = false → C→C 恒等）或
    /// 测试进程下返回 None（零 setlocale 调用）。
    pub(crate) fn locale_guard() -> Option<LocaleGuard> {
        if cfg!(test) || !get() || !crate::uni::multibyte() {
            return None;
        }
        // SAFETY: 单线程假设（engine 模块头）；Drop 成对恢复（Apple 同
        // 构：util.c L619 切 / L634 恢复 ""）。
        unsafe { libc::setlocale(libc::LC_ALL, c"C".as_ptr()) };
        Some(LocaleGuard)
    }

    /// 恢复进程 locale（`setlocale(LC_ALL, "")` = 环境变量语义）。
    pub(crate) struct LocaleGuard;

    impl Drop for LocaleGuard {
        fn drop(&mut self) {
            // SAFETY: 与 locale_guard 的切换成对出现（同一作用域栈展开）。
            unsafe { libc::setlocale(libc::LC_ALL, c"".as_ptr()) };
        }
    }
}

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
/// BRE 同规则（`pub(crate)`：normalize_bre/bre_depth0_rparen 复用）。
pub(crate) fn class_end(p: &[u8], start: usize) -> usize {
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

/// D16 锚链：降序应用删除标记（`Vec::remove` 位移安全）、清标记。标记位置
/// 可能因中途 truncate（花括号路径）失效——`p < out.len()` 守卫跳过。
fn flush_anchor_dels(out: &mut Vec<u8>, dels: &mut Vec<usize>) {
    dels.sort_unstable();
    while let Some(p) = dels.pop() {
        if p < out.len() {
            out.remove(p);
        }
    }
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
///   - 操作符链含 `*`/`?` → 零宽断言重复 ≡ ε → **标记操作数锚删除**
///     （`x$*y` ≡ "xy"、`^*x` ≡ "x" 任意处；警告仅在 laststart 时发）；
///     链全 `+` → ≡ 锚本身（`x$+y` 中 y 在行尾后 → 永不匹配；`x$+` ≡ "x"
///     行尾）。**多锚链**（D16(1) 细化——GNU postfix 操作数语义实测）：
///     每个 `*`/`?` 绑定最近未消费锚（同锚多算子传递、交错链各自绑定）——
///     `x$$*y` rc1（仅删末锚、首锚 firing）、`x$**y` rc0、`x$$**y` rc1、
///     `x$$$*y` rc1、`x$+*y` rc0、`x^*^*y` rc0、`^^?y` rc0+警告（首锚保留）。
///   - `{...}`：无效 → 字面量化 `\{`（断链）；有效且溢出 → `too_big`
///     （dfa.c 检查无条件；laststart 假 → 无警告、runner 发小写错误）；
///     minrep==0 → ε 移除锚（`x${0}y` ≡ "xy"）；minrep≥1 → 剥离花括号
///     保留锚（`x${2}` ≡ "x" 行尾；`x${2}y` 永不匹配）。
/// - **断言量化族**（D16，M4-T4 实测锁定——未分组 `\b`/`\B`（GNU
///   LIMWORD/NOTLIMWORD）紧随 `*`/`?`/`+`/`{...}`）：GNU 引擎按 locale
///   分叉——C locale 走自有 DFA（树语义：`{1}` 展开空 ≡ 裸断言、`*`/`?`
///   ≡ ε 移除），UTF-8/多字节 locale LIMWORD 在树 → dfasupported=false →
///   glibc 回退（RE_SYNTAX_EGREP：`*?+` ≡ required 断言、有效区间恒死、
///   溢出 dfaerror 小写）。grep-rs 对齐 glibc/多字节语义（多数 locale）：
///   - `*`/`?`/`+` → 剥离量词、保留断言（required；`+` 双端一致，`*`/`?`
///     GNU-C ≡ ε 分叉登记）。
///   - `{0}`/`{0,0}` → ε 移除（GNU 解析期移除断言——LIMWORD 离树、双
///     locale 皆走自有 DFA → 断言随区间消失）。
///   - 其余有效区间（`{1}`/`{2}`/`{m,n}`/`{,n}`/`{m,}`/`{0,n≥1}`）→ 死
///     片段 `$0`（`$` 恒锚——其后字面量永不匹配；GNU-C ≡ 裸断言/ε 分叉
///     登记）。
///   - 溢出（maxrep > RE_DUP_MAX）→ `too_big`（GNU dfaerror 小写消息路径
///     ——保留断言 + 字面量化 `\{`；裸 `x{overflow}` 走 glibc ESIZE 大写
///     ——断言后与裸形态不同源，实测可辨）。
///   - 无效形态（`{}`、`{n>m}`、`{n,m}` 后非 `}`、含非数字、未闭合）→
///     保留断言 + 字面量化 `\{`（无警告；`\b` 前缀翻转 `{}` 命运——裸
///     `x{}` dfaerror rc2、`x\b{}` 字面化；GNU-UTF8 中段 `\b{2x}`/前导
///     `\b{}` dead 分叉登记）。
///   - `\b`/`\B` 不清 laststart（GNU lex 实测）：前导 `\b*`/`\b?`/`\b+`/
///     `\b{0}`/`\b{1}` 照常告警（`{...}`/操作符 at start）。
///   - 分组 `(\b){op}`/`(\B){op}` 不属本族（glibc 接受、双端 + 本实现
///     一致——`*`/`?` ≡ ε、`+` ≡ required、`{0}` ≡ ε、`{1}` ≡ required）。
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
    // **锚链模型**（D16(1) 细化——M4-T4 fuzz idx=205 发现多锚链分叉后重
    // 建模，GNU postfix 操作数语义实测锁定）：chain_anchor = 最近锚在 out
    // 中的位置（操作数——每个锚重指）；`*`/`?` 把操作数锚记入 pending_dels
    // （ε 移除标记；同锚多算子传递绑定 `x$**y`、交错链 `x^*^*y` 各自绑定）；
    // `+` 不删（约束 firing ≡ 锚本身）；断链（普通 token/组界/串尾）时
    // flush 降序移除标记位。实测：`x$$*y` rc1（仅删末锚——首锚 firing →
    // 中段锚失败）、`x$**y` rc0、`x$$**y` rc1、`x$$$*y` rc1、`x$+*y` rc0、
    // `^^?y` rc0+警告（首锚保留）。单锚链行为与旧 anchor_idx-truncate 等价
    // （`x$*y`≡`xy`、`^*x`≡`x`、`x$+y` 保留、`x$$y` 全保留）。
    let mut at_seg = false;
    let mut chain_anchor: Option<usize> = None;
    let mut pending_dels: Vec<usize> = Vec::new();
    // D16（M4-T4）断言量化族：末位 token 为未分组 `\b`/`\B`（GNU LIMWORD/
    // NOTLIMWORD），assert_idx = 断言字节串在 out 中的起始索引（ε/dead 处置
    // 时 truncate 移除）。GNU lex 的 `\b`/`\B` 不清 laststart——前导操作符/
    // 花括号告警照常（实测 `\b*`/`\b?`/`\b+`/`\b{0}`/`\b{1}` 模式首均告警）。
    let mut at_assert = false;
    let mut assert_idx: Option<usize> = None;
    // D16(4)（M4-T4 fuzz 发现）：bundled-regex（GNU stage-1）段首标记 es——
    // 模式首/`(`/`|`/锚/断言/被剥 es 操作符链置真；普通原子/类/`)`/区间/
    // 普通操作符推送置假。组内（depth>0）es 位 `*?+` 链紧邻 `)` → GNU
    // stage-1 "Unmatched ( or \(" rc2（无警告——stage-1 错误抑制 stage-2）。
    // 与 laststart（dfa.c lex 语义）不同源：`x\b*` laststart 假而 es 真。
    let mut es = true;
    // 组深度（`(`/`)` 计数；类/转义内不计）。
    let mut depth: i32 = 0;
    // 形状命中后待删除的 `)`（输出未闭合 `(` → 本方 glibc REG_EPAREN 同文）。
    let mut pending_rparen = false;
    let mut i = 0;
    while i < pattern.len() {
        // D16：断言量化区间族预处置（命中即消费并 continue）。
        if at_assert && pattern[i] == b'{' {
            es = false; // 各形态均消费区间（Literal/Overflow/Valid 皆 continue）
            // 分类镜像 stage-1 fetch_number_like 判定（M4-T3 锁定），溢出单列：
            // GNU 对断言后溢出走 dfaerror 小写 "regular expression too big"
            // （实测 `x\b{99999999999}` 小写；裸 `x{99999999999}` 大写 = glibc
            // ESIZE——两者不同源，断言后必须走 too_big 小写消息路径）。
            let (start0, tok1, j1) = fetch_number_like(pattern, i + 1);
            enum AssertIv {
                Literal,
                Overflow,
                Valid(i64, i64),
            }
            let cls = if (start0 == -1 && tok1 != b',') || start0 == -2 {
                // '{}'（空段）或含非数字（粘性 -2）/未闭合 → 字面量化
                AssertIv::Literal
            } else {
                let start = if start0 == -1 { 0 } else { start0 };
                let (end, tok2) = if tok1 == b',' {
                    let (e, t, _) = fetch_number_like(pattern, j1 + 1);
                    (e, t)
                } else {
                    (start, b'}')
                };
                if end == -2 || (end != -1 && start > end) || tok2 != b'}' {
                    // 含非数字 / `{n>m}` / `{n,m}` 后非 '}' → 字面量化
                    AssertIv::Literal
                } else if (if end == -1 { start } else { end }) > RE_DUP_MAX as i64 {
                    AssertIv::Overflow
                } else {
                    AssertIv::Valid(start, end)
                }
            };
            match cls {
                AssertIv::Literal => {
                    // D16 实测：`\b`/`\B` 后无效形态一律字面量化——`\b` 前缀
                    // 翻转 `{}` 命运（裸 `x{}` dfaerror rc2 "Invalid content"，
                    // 但 `x\b{}`/前导 `\b{}` 字面化 rc1；`{2x}`/未闭合/`{n>m}`
                    // 同走字面量）。保留断言字节 + 转义 `{`；无警告（无效形态
                    // 在 laststart 检查前即 normal_char 回退）。GNU-UTF8 中段
                    // `\b{2x}` dead、前导 `\b{}` dead 之分叉登记（D16）。
                    out.push(b'\\');
                    out.push(b'{');
                    i += 1;
                    laststart = false;
                    at_assert = false;
                    assert_idx = None;
                    at_seg = false;
                    continue;
                }
                AssertIv::Overflow => {
                    if laststart {
                        warnings.push("warning: {...} at start of expression".to_string());
                    }
                    too_big = true;
                    out.push(b'\\');
                    out.push(b'{');
                    i += 1;
                    laststart = false;
                    at_assert = false;
                    assert_idx = None;
                    at_seg = false;
                    continue;
                }
                AssertIv::Valid(minrep, maxrep) => {
                    if laststart {
                        warnings.push("warning: {...} at start of expression".to_string());
                    }
                    let (j, _, _) = dfa_interval(pattern, i);
                    if let Some(s) = assert_idx.take() {
                        out.truncate(s);
                    }
                    if minrep == 0 && maxrep == 0 {
                        // {0}/{0,0}：GNU 解析期移除断言（LIMWORD 离树 →
                        // 双 locale 皆走自有 DFA）→ ε 移除：断言随区间消失
                    } else {
                        // 其余有效区间：glibc 回退（GNU-UTF8 实测）恒不匹配
                        // → 死片段 `$0`（`$` 恒锚——其后字面量永不匹配；
                        // M4-T3 已证 glibc REG_EXTENDED `$` 中段恒锚）。
                        // GNU-C 自有 DFA ≡ 裸断言/ε 分叉登记（D16）。
                        out.extend_from_slice(b"$0");
                    }
                    i = j;
                    laststart = false; // GNU lex REPMN 置 laststart 假
                    at_assert = false;
                    assert_idx = None;
                    at_seg = false;
                    flush_anchor_dels(&mut out, &mut pending_dels);
                    chain_anchor = None;
                    continue;
                }
            }
        }
        match pattern[i] {
            b'\\' => {
                out.push(pattern[i]);
                let mut word_assert = false;
                if i + 1 < pattern.len() {
                    let next = pattern[i + 1];
                    out.push(next);
                    i += 2;
                    // D16：GNU lex `\b`/`\B`（LIMWORD/NOTLIMWORD）不清 laststart
                    word_assert = next == b'b' || next == b'B';
                } else {
                    i += 1;
                }
                if word_assert {
                    at_assert = true;
                    assert_idx = Some(out.len() - 2);
                } else {
                    laststart = false;
                }
                // es：断言 → 段首（bundled parse 提前返回语义）；其余转义 → 原子
                es = word_assert;
                at_seg = false;
                flush_anchor_dels(&mut out, &mut pending_dels);
                chain_anchor = None;
            }
            b'[' => {
                let end = class_end(pattern, i);
                out.extend_from_slice(&pattern[i..end]);
                i = end;
                laststart = false;
                es = false;
                at_seg = false;
                flush_anchor_dels(&mut out, &mut pending_dels);
                chain_anchor = None;
                at_assert = false;
                assert_idx = None;
            }
            b'^' | b'$' => {
                chain_anchor = Some(out.len());
                out.push(pattern[i]);
                i += 1;
                at_seg = true;
                es = true; // 锚使 bundled parse_expr 提前返回 → 段首
                at_assert = false;
                assert_idx = None;
                // laststart 不变（GNU 实测：'^+x' 仍告警；'x$*y' 无告警）
            }
            b'(' => {
                out.push(pattern[i]);
                i += 1;
                laststart = true;
                es = true;
                depth += 1;
                at_seg = false;
                flush_anchor_dels(&mut out, &mut pending_dels);
                chain_anchor = None;
                at_assert = false;
                assert_idx = None;
            }
            b')' => {
                // D16(4)：形状命中的对应 `)` 删除（输出未闭合 `(` → EPAREN）；
                // 深度仍递减（语义上组已闭合）
                if pending_rparen {
                    pending_rparen = false;
                } else {
                    out.push(pattern[i]);
                }
                i += 1;
                laststart = false;
                es = false;
                depth = (depth - 1).max(0);
                at_seg = false;
                flush_anchor_dels(&mut out, &mut pending_dels);
                chain_anchor = None;
                at_assert = false;
                assert_idx = None;
            }
            b'|' => {
                out.push(pattern[i]);
                i += 1;
                laststart = true;
                es = true;
                at_seg = false;
                flush_anchor_dels(&mut out, &mut pending_dels);
                chain_anchor = None;
                at_assert = false;
                assert_idx = None;
            }
            b'*' | b'+' | b'?' => {
                // D16(4)（M4-T4 fuzz 发现，probeL9 边界锁定）：组内（depth>0）
                // es 段首 `*?+` 链紧邻 `)` → GNU stage-1（bundled regex）
                // "Unmatched ( or \(" rc2、无警告（stage-1 错误抑制 stage-2
                // 警告——本方 runner 错误路径先于警告发射，天然一致）。实测
                // 触发：(^?)/(^*)/(^+)/($?)/($*)/(x^?)/(x$*)/(\b?)/(x\B?)/
                // (*)/(a|*)/(a|?)/(|*)/((|*))/((^?))/(\b*?)/(^?)y；不触发：
                // 算子后非 `)`（(^?y)/(*|x)/(x|*|y)/(^*x)）、顶层（x|*、*x）、
                // 普通量化链（(x*?)）、区间（(^{2})/(a|{2})）、未闭合组
                // （(x^?y——两端同 EPAREN）。处置：剥整条链 + 标记对应 `)`
                // 删除 → 输出未闭合 `(` → 本方 glibc REG_EPAREN 同文（regerror
                // 表逐码一致——M4-T5）。
                let mut j = i;
                while j < pattern.len() && matches!(pattern[j], b'*' | b'+' | b'?') {
                    j += 1;
                }
                if es && depth > 0 && pattern.get(j) == Some(&b')') {
                    pending_rparen = true;
                    es = true; // 链延续：后续操作符仍 es 段首
                    i = j;
                    continue;
                }
                if laststart {
                    warnings.push(format!(
                        "warning: {} at start of expression",
                        pattern[i] as char
                    ));
                    // 警告照发（GNU：laststart 即告警，与锚后段族叠加亦然）
                }
                if at_assert {
                    // D16：剥离量词、保留断言——GNU-UTF8（glibc 回退）语义：
                    // 断言 required、操作符无效（实测 `x\b*`/`x\b?`/`x\b+` vs
                    // "x" rc0、vs "xy" rc1 ≡ 裸断言）。`+` 双端一致；`*`/`?`
                    // GNU-C 自有 DFA ≡ ε 移除分叉登记（D16）。laststart 不变
                    // （GNU lex 操作符不清；`\b**` 链按 GNU 逐 token 告警）。
                } else if at_seg {
                    // 锚后段首：stage-1 剥离（INDEP_OPS）；stage-2 零宽断言
                    // 重复——锚链模型（D16(1) 细化，fuzz idx=205 重建模）：
                    // `*`/`?` 标记操作数锚（chain_anchor）待删（ε；同锚多算子
                    // 传递绑定、交错链各自绑定——实测 `x$**y` 删该锚 rc0、
                    // `x^*^*y` 双删 rc0）；`+` 不删（约束 firing ≡ 锚本身）。
                    // 断链（普通 token/组界/串尾）时 flush 降序应用标记。
                    if pattern[i] == b'*' || pattern[i] == b'?' {
                        if let Some(p) = chain_anchor {
                            if !pending_dels.contains(&p) {
                                pending_dels.push(p);
                            }
                        }
                    }
                } else if !laststart {
                    out.push(pattern[i]); // 普通操作符
                    es = false;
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
                    flush_anchor_dels(&mut out, &mut pending_dels);
                    chain_anchor = None;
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
                        flush_anchor_dels(&mut out, &mut pending_dels);
                        chain_anchor = None;
                    } else if maxrep > RE_DUP_MAX as i64 {
                        // dfa.c 溢出检查无条件（无警告）：runner 发小写
                        // "regular expression too big" 后 rc2（字节无关）
                        too_big = true;
                        i = j;
                    } else if minrep == 0 {
                        // {0}/{0,n}：退化移除操作数锚 → ε（链模型：操作数 =
                        // 最近锚——GNU nsubtoks 移除前件 token；多锚+花括号
                        // 病理边缘 D16(1) 登记近似）
                        flush_anchor_dels(&mut out, &mut pending_dels);
                        if let Some(s) = chain_anchor.take() {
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
                es = false; // 区间已消费（余部按原子流动置假）
            }
            other => {
                out.push(other);
                i += 1;
                laststart = false;
                es = false;
                at_seg = false;
                flush_anchor_dels(&mut out, &mut pending_dels);
                chain_anchor = None;
                at_assert = false;
                assert_idx = None;
            }
        }
    }
    // D16 锚链：串尾断链——应用删除标记
    flush_anchor_dels(&mut out, &mut pending_dels);
    NormScan {
        bytes: out,
        warnings,
        stage1_fatal,
        too_big,
    }
}

/// BRE 区间 token _extent：自 `\{` 后（`from`）扫描区间内容，返回 token
/// 结束索引（闭合 `\}` 后；未闭合/无效形态返回扫描停位——该形态 glibc/GNU
/// 同报错（BADBR/EBRACE），extent 仅影响包裹边界、无害）。内容规则镜像
/// fetch_number：数字段、可选 `,`+数字段；停于 `\}`（闭合）或余部。
fn bre_interval_end(p: &[u8], from: usize) -> usize {
    let mut k = from;
    while k < p.len() && p[k].is_ascii_digit() {
        k += 1;
    }
    if k < p.len() && p[k] == b',' {
        k += 1;
        while k < p.len() && p[k].is_ascii_digit() {
            k += 1;
        }
    }
    if k + 1 < p.len() && p[k] == b'\\' && p[k + 1] == b'}' {
        return k + 2;
    }
    // 未以 `\}` 闭合：区间必错（两端同核报错）——扫至首个 `\}` 或串尾，
    // 保持后续 token 边界稳定。
    while k < p.len() {
        if k + 1 < p.len() && p[k] == b'\\' && p[k + 1] == b'}' {
            return k + 2;
        }
        k += 1;
    }
    k
}

/// `$` 锚判定（GNU fetch_token case '$'，BRE 位集）：模式末（left==0）或
/// 下一字符（跨反斜杠一位）为 `)`/`|` → ENDLINE；否则字面量。
fn dollar_anchor_next(p: &[u8], j: usize) -> bool {
    if j >= p.len() {
        return true;
    }
    if p[j] == b')' || p[j] == b'|' {
        return true;
    }
    p[j] == b'\\' && j + 1 < p.len() && (p[j + 1] == b')' || p[j + 1] == b'|')
}

/// BRE 归一化扫描（M4-T5/D9 批：GNU RE_SYNTAX_GREP 清除 RE_CONTEXT_INVALID_DUP
/// 而 glibc REG_BASIC 保留 → BADRPT 分叉的消除；lib/regcomp.c 源码核对 +
/// 探测 probe11–13）。返回 NormScan（警告/标志恒空——安装版 GNU 对 BRE
/// 不发任何 stage-2 警告，实测 `x\ y`/`\{2\}` 均无告警）：
/// - **F1 段首 `\{` → 字面量 `{`**：GNU parse_expr OP_OPEN_DUP_NUM fallthrough
///   （INVALID_DUP 清除、无 INDEP_OPS）→ 字面 `{`；glibc INVALID_DUP →
///   BADRPT。段首（es）= parse_expr 首 token：模式首、`\|` 后、`\(` 后、
///   锚后（`^` es 时锚、`$` 按位置锚）；组闭 `\)` 后 es=假（dup 循环语境）。
/// - **F2 连续重复包裹**：重复算子 T2 ∈ {`*`, `\{…\}`} 紧随已处理重复 T1
///   （`*`、`\{…\}`、`\+`、`\?`）→ GNU 允许嵌套（stage-1 fallthrough/stage-2
///   closure 自然嵌套；实测 `a**` ≡ a*、`a\{2\}\{3\}` ≡ a{6}）、glibc
///   INVALID_DUP 检查（仅 ASTERISK/OPEN_DUP_NUM 触发）报 BADRPT → 在
///   [atom 起点, T1 终点] 外插 `\(`…`\)`（包裹原子+T1；BRE 组必须转义
///   形式——裸括号是字面量；`\)` 落入两重复之间即避开检查）：`a**` →
///   `\(a*\)*`、`a\{2\}\{3\}` → `\(a\{2\}\)\{3\}`、`\(ab\)**` →
///   `\(\(ab\)*\)*`。
///   T2 ∈ {\`\, `\?`} 不触发 → 不包裹。es 下 `*`/`\+`/`\?` 为字面量原子
///   （fallthrough），非重复。
/// - 其余原样透传（区间内容、`\)`/`\(`、类、字符——两端同核；`\)` 深度 0
///   的消息差异 F3 在 posix 层修正）。
pub fn normalize_bre(pattern: &[u8]) -> NormScan {
    let mut out: Vec<u8> = Vec::with_capacity(pattern.len() + 8);
    // es：下一 token 为 parse_expr 首（段首）——模式首真；`\|`/`\(`/锚后真；
    // 原子/类/组闭后假。
    let mut es = true;
    // 末 token 为 `^` 锚（GNU fetch_token case '^'：lasttok ∈ {END, LPAREN,
    // OR} 才锚——连续第二个 `^` 为字面量）。
    let mut prev_anchor = false;
    // 末原子在 out 中的起点（F2 包裹左界；组原子 = `\(` 时 out 起点）。
    let mut atom_start: Option<usize> = None;
    let mut prev_was_dup = false;
    let mut group_stack: Vec<usize> = Vec::new();
    let mut i = 0;
    // F2 包裹：在 [atom_start, out.len()) 外插 `\(`…`\)`，随后 atom_start
    // 移到 `\(`（新原子 = 组）。atom_start 恒 Some（prev_was_dup 前置必有
    // 原子）。**BRE 组 = `\(`/`\)`——裸 `(`/`)` 是字面量（GNU/glibc 一致），
    // 插入必须用转义形式。**
    macro_rules! wrap_prev {
        () => {
            if let Some(a) = atom_start {
                out.insert(a, b'\\');
                out.insert(a + 1, b'(');
                out.push(b'\\');
                out.push(b')');
                atom_start = Some(a);
            }
        };
    }
    while i < pattern.len() {
        match pattern[i] {
            b'\\' => {
                let next = pattern.get(i + 1).copied();
                match next {
                    Some(b'{') if es => {
                        // F1：段首 `\{` → 字面量 `{`（丢弃反斜杠）
                        out.push(b'{');
                        atom_start = Some(out.len() - 1);
                        es = false;
                        prev_was_dup = false;
                        i += 2;
                    }
                    Some(b'{') => {
                        // 区间 T：T2 触发集成员——先包裹（若 prev 为重复）
                        if prev_was_dup {
                            wrap_prev!();
                        }
                        let end = bre_interval_end(pattern, i + 2);
                        out.extend_from_slice(&pattern[i..end]);
                        i = end;
                        es = false;
                        prev_was_dup = true;
                    }
                    Some(b'(') => {
                        group_stack.push(out.len());
                        out.push(b'\\');
                        out.push(b'(');
                        i += 2;
                        es = true;
                        prev_was_dup = false;
                        prev_anchor = false;
                    }
                    Some(b')') => {
                        out.push(b'\\');
                        out.push(b')');
                        i += 2;
                        if let Some(g) = group_stack.pop() {
                            atom_start = Some(g);
                        }
                        // 深度 0 `\)`：GNU ERPAREN / glibc EPAREN——消息修正
                        // 在 posix 层（F3）；字节原样。
                        es = false;
                        prev_was_dup = false;
                    }
                    Some(b'|') => {
                        out.push(b'\\');
                        out.push(b'|');
                        i += 2;
                        es = true;
                        prev_was_dup = false;
                        prev_anchor = false;
                    }
                    Some(n @ (b'+' | b'?')) => {
                        out.push(pattern[i]);
                        out.push(n);
                        i += 2;
                        if es {
                            // fallthrough → 字面量原子
                            atom_start = Some(out.len() - 2);
                            es = false;
                            prev_was_dup = false;
                        } else {
                            // T2 ∈ {\+,\?} 不在触发集 → 不包裹
                            prev_was_dup = true;
                        }
                    }
                    _ => {
                        // 其他转义 = 字面量原子（尾部孤立 `\` 原样——glibc
                        // EESCAPE 错误，两端同）
                        let start = out.len();
                        out.push(pattern[i]);
                        match next {
                            Some(n) => {
                                out.push(n);
                                i += 2;
                            }
                            None => {
                                i += 1;
                            }
                        }
                        atom_start = Some(start);
                        es = false;
                        prev_was_dup = false;
                        prev_anchor = false;
                    }
                }
            }
            b'*' => {
                if es {
                    // fallthrough → 字面量原子（GNU/glibc 一致，实测 `\|^*x`）
                    out.push(b'*');
                    i += 1;
                    atom_start = Some(out.len() - 1);
                    es = false;
                    prev_was_dup = false;
                } else {
                    if prev_was_dup {
                        wrap_prev!();
                    }
                    out.push(b'*');
                    i += 1;
                    prev_was_dup = true;
                }
            }
            b'[' => {
                let start = out.len();
                let end = class_end(pattern, i);
                out.extend_from_slice(&pattern[i..end]);
                i = end;
                atom_start = Some(start);
                es = false;
                prev_was_dup = false;
            }
            b'^' => {
                out.push(b'^');
                i += 1;
                if es && !prev_anchor {
                    // 锚（GNU lasttok ∈ {END, LPAREN, OR}）→ parse_expr 返回
                    // → 段首延续（es 保持真）；atom_start 不变（锚后 `*` 为
                    // 字面量，非重复）
                    prev_anchor = true;
                } else {
                    // 字面量 `^`（非段首，或连续第二个锚）
                    atom_start = Some(out.len() - 1);
                    es = false;
                    prev_was_dup = false;
                    prev_anchor = false;
                }
            }
            b'$' => {
                out.push(b'$');
                i += 1;
                if dollar_anchor_next(pattern, i) {
                    // 锚（位置判定）→ parse_expr 返回 → 段首延续
                    es = true;
                    prev_anchor = false;
                } else {
                    atom_start = Some(out.len() - 1);
                    es = false;
                    prev_was_dup = false;
                    prev_anchor = false;
                }
            }
            _ => {
                // 普通字符（BRE 裸 `+`/`?`/`(`/`)` 均字面量）
                let start = out.len();
                out.push(pattern[i]);
                i += 1;
                atom_start = Some(start);
                es = false;
                prev_was_dup = false;
                prev_anchor = false;
            }
        }
    }
    NormScan {
        bytes: out,
        warnings: Vec::new(),
        stage1_fatal: false,
        too_big: false,
    }
}

/// BRE 深度 0 `\)` 探测（F3 消息修正判据）：`\)` 在 `\(` 深度 0 → GNU
/// parse_expr RPAREN 案例报 REG_ERPAREN（"Unmatched ) or \)"），glibc 报
/// EPAREN（"Unmatched ( or \("）——文案修正用。类内容/其他转义跳过。
pub(crate) fn bre_depth0_rparen(p: &[u8]) -> bool {
    let mut depth: i32 = 0;
    let mut i = 0;
    while i < p.len() {
        match p[i] {
            b'\\' => {
                if i + 1 >= p.len() {
                    return false; // 尾部反斜杠 → EESCAPE（非本修正范围）
                }
                match p[i + 1] {
                    b'(' => depth += 1,
                    b')' => {
                        if depth == 0 {
                            return true;
                        }
                        depth -= 1;
                    }
                    _ => {}
                }
                i += 2;
            }
            b'[' => {
                i = class_end(p, i);
            }
            _ => {
                i += 1;
            }
        }
    }
    false
}

/// 逐模式编译收集全部错误（GNU stage-1 时序实测：按模式序发出**全部**
/// stage-1 错误后 exit(2)——`-e 'a(' -e 'b[' -e 'c\'` → 3 行；D9 处置）。
/// 错误携带模式索引，runner 以之关联 `-f` 来源前缀（`{文件}:{行号}: `）。
pub fn compile_collected(
    kind: Kind,
    patterns: &[Vec<u8>],
    icase: bool,
    anchored: bool,
) -> Result<Matcher, Vec<(usize, EngineError)>> {
    if patterns.is_empty() {
        return Ok(Matcher::Empty);
    }
    match kind {
        Kind::Fixed => {
            // Apple 批次 AA-3：-F 经系统 regcomp(REG_NOSPEC)（grep.c:744-757）
            // → 多字节 locale 非法 UTF-8 模式 → rc2 系统 regerror 文案
            // （probe-aa3 实测 "illegal byte sequence"；-f 文件按模式序首个
            // 非法即 rc2——check_fixed_patterns 注释）。locale 门在调用方：
            // 单字节 locale 字节恒有效（C 探针实测 rc0）→ 验证可跳过。
            // （仅 compile_collected 为生产入口；compile() 无生产调用者。）
            #[cfg(target_vendor = "apple")]
            {
                if uni::multibyte() {
                    if let Some((k, e)) = posix::check_fixed_patterns(patterns, icase) {
                        return Err(vec![(k, e)]);
                    }
                }
            }
            Ok(Matcher::Fixed(FixedMatcher::new(patterns.to_vec(), icase)))
        }
        Kind::Bre | Kind::Ere => {
            let extended = kind == Kind::Ere;
            let mut res = Vec::with_capacity(patterns.len());
            let mut errs = Vec::new();
            for (k, p) in patterns.iter().enumerate() {
                match PosixRegex::new(p, extended, icase) {
                    Ok(r) => res.push(r),
                    Err(e) => errs.push((k, e)),
                }
            }
            if errs.is_empty() {
                Ok(Matcher::Regex(res))
            } else {
                Err(errs)
            }
        }
        Kind::Pcre => {
            let [pat] = patterns else {
                return Err(vec![(
                    0,
                    EngineError::Pcre("internal: -P only supports a single pattern".to_string()),
                )]);
            };
            PcreMatcher::new(pat, icase, anchored, pcre::locale_is_utf8())
                .map(Matcher::Pcre)
                .map_err(|e| vec![(0, e)])
        }
    }
}

/// 词构成字符判定（M4-T2 locale 感知，GNU 实测语义）：
/// - 多字节 locale：iswalnum(wc) + `_`（é/中/µ/ß/ñ 为词构成、² 非——
///   probeL2/L4 实测；GNU dfa.c「Word-constituent characters are those
///   that satisfy iswalnum, plus '_'」）；
/// - 单字节 locale：逐字节 alnum + `_`（C locale ≥0x80 字节非词——实测）；
/// - 非法编码 → 非词（GNU 边界行为，probeL5 实测 `-w x` 于 "\xffx" 命中）。
///
/// 实现经 `crate::uni`（C 垫片 → libc locale 接口）。
///
/// **零宽区间同规则**（GNU -w 变体 `(^|[^[:alnum:]_])(pat)([^[:alnum:]_]|$)`
/// 对空 pat：边界有效处命中——实测 `-w ''` 于 "²\n"（² 非词构成）rc0 命中、
/// 于 ASCII 记录 rc1 永不命中；旧断言「零宽恒不满足」系 ASCII 文件特例，
/// probeL2 修正）。选择计数含零宽命中；`-o` 区间不含（T11 规则，word_all
/// 过滤）。
pub fn boundary_ok(rec: &[u8], m: &Match) -> bool {
    // 零宽候选须为字符边界（GNU DFA 字符对齐——实测 `-w ''` 于 "中\n" rc1，
    // probeL2 字节中缝案例）；非零宽有效模式字节的匹配天然对齐（首字节
    // ≥0xC0 或 ASCII，与延续字节 0x80–0xBF 不相交；无效字节 BACKREF 路径
    // 两端字节级一致）。
    if m.is_empty() && !uni::is_char_boundary(rec, m.start) {
        return false;
    }
    let before_ok = m.start == 0 || !uni::word_before(rec, m.start);
    let after_ok = m.end == rec.len() || !uni::word_after(rec, m.end);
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

    // M4-T4/D16：断言量化族（未分组 `\b`/`\B` + 操作符/区间）。GNU 双引擎
    // 分叉实测锁定（C=自有 DFA 树语义；UTF-8=glibc 回退），grep-rs 对齐
    // glibc/多字节语义——完整矩阵见 normalize_ere 文档注释与
    // docs/COMPATIBILITY.md D16 细化。

    #[test]
    fn normalize_ere_assert_quant_operators() {
        // `*`/`?`/`+` → 剥离量词、保留断言（required）；非前导无警告
        for pat in [b"x\\b*", b"x\\b?", b"x\\b+", b"x\\B*", b"x\\B?", b"x\\B+"] {
            let s = normalize_ere(pat);
            assert!(s.warnings.is_empty(), "{pat:?}");
            assert!(!s.too_big && !s.stage1_fatal, "{pat:?}");
            assert_eq!(s.bytes, &pat[..pat.len() - 1], "{pat:?}");
        }
        // 前导：`\b`/`\B` 不清 laststart → 警告照发
        let s = normalize_ere(b"\\b*");
        assert_eq!(
            s.warnings,
            vec!["warning: * at start of expression".to_string()]
        );
        assert_eq!(s.bytes, b"\\b");
        let s = normalize_ere(b"\\b?");
        assert_eq!(
            s.warnings,
            vec!["warning: ? at start of expression".to_string()]
        );
        assert_eq!(s.bytes, b"\\b");
        let s = normalize_ere(b"\\B+");
        assert_eq!(
            s.warnings,
            vec!["warning: + at start of expression".to_string()]
        );
        assert_eq!(s.bytes, b"\\B");
        // 中段链：x 清 laststart → 后续 `\b*` 无警告
        let s = normalize_ere(b"\\bx\\b*");
        assert!(s.warnings.is_empty());
        assert_eq!(s.bytes, b"\\bx\\b");
        // 双操作符链：逐 token 告警（GNU lex 操作符不清 laststart）
        let s = normalize_ere(b"\\b**");
        assert_eq!(s.warnings.len(), 2);
        assert_eq!(s.bytes, b"\\b");
    }

    #[test]
    fn normalize_ere_assert_quant_zero() {
        // `{0}`/`{0,0}` → ε 移除（断言随区间消失；GNU 解析期移除 LIMWORD）
        let s = normalize_ere(b"x\\b{0}y");
        assert_eq!(s.bytes, b"xy");
        assert!(s.warnings.is_empty() && !s.too_big && !s.stage1_fatal);
        let s = normalize_ere(b"x\\B{0,0}");
        assert_eq!(s.bytes, b"x");
        // 前导 `{0}`：警告 + ε 移除 → 空模式（选择一切记录）
        let s = normalize_ere(b"\\b{0}");
        assert_eq!(
            s.warnings,
            vec!["warning: {...} at start of expression".to_string()]
        );
        assert!(s.bytes.is_empty());
        // 中段双断言：仅移除相邻断言
        let s = normalize_ere(b"\\bx\\b{0}");
        assert_eq!(s.bytes, b"\\bx");
        assert!(s.warnings.is_empty());
    }

    #[test]
    fn normalize_ere_assert_quant_dead() {
        // 其余有效区间 → 死片段 `$0`（glibc 回退恒不匹配；GNU-C 分叉登记）
        for pat in [
            b"x\\b{1}".as_slice(),
            b"x\\b{2}",
            b"x\\b{0,1}",
            b"x\\b{1,2}",
            b"x\\b{,3}",
            b"x\\b{1,}",
            b"x\\b{0,2}",
            b"x\\b{2,}",
            b"x\\B{1}",
            b"x\\B{0,1}",
        ] {
            let s = normalize_ere(pat);
            assert_eq!(s.bytes, b"x$0", "{pat:?}");
            assert!(
                s.warnings.is_empty() && !s.too_big && !s.stage1_fatal,
                "{pat:?}"
            );
        }
        // 前导：警告 + 死片段（余部照旧——`$` 锚使全模式死）
        let s = normalize_ere(b"\\b{1}y");
        assert_eq!(
            s.warnings,
            vec!["warning: {...} at start of expression".to_string()]
        );
        assert_eq!(s.bytes, b"$0y");
        let s = normalize_ere(b"\\B{1}");
        assert_eq!(s.warnings.len(), 1);
        assert_eq!(s.bytes, b"$0");
    }

    #[test]
    fn normalize_ere_assert_quant_invalid() {
        // 无效形态 → 保留断言 + 字面量化 `\{`（无警告；`\b` 前缀翻转 `{}`
        // 命运——裸 `x{}` 为 stage-1 Fatal，断言后字面量化）
        for pat in [
            b"x\\b{}".as_slice(),
            b"x\\b{2,1}",
            b"x\\b{2x}",
            b"x\\b{2",
            b"x\\b{2,3,4}",
            b"x\\b{2,3x}",
        ] {
            let s = normalize_ere(pat);
            assert!(s.warnings.is_empty(), "{pat:?}");
            assert!(!s.too_big && !s.stage1_fatal, "{pat:?}");
            assert!(s.bytes.starts_with(&pat[..3]), "{pat:?}: {:?}", s.bytes);
            assert!(s.bytes[3..].starts_with(b"\\{"), "{pat:?}: {:?}", s.bytes);
        }
        // 前导无效：字面量化（断言保留；余部直落——`}` 不转义）
        let s = normalize_ere(b"\\b{}");
        assert!(s.warnings.is_empty());
        assert_eq!(s.bytes, b"\\b\\{}");
        let s = normalize_ere(b"\\b{2x}");
        assert!(s.warnings.is_empty());
        assert_eq!(s.bytes, b"\\b\\{2x}");
    }

    #[test]
    fn normalize_ere_assert_quant_overflow() {
        // 溢出 → too_big（GNU dfaerror 小写消息路径）+ 保留断言 + 字面量化
        let s = normalize_ere(b"x\\b{99999999999}");
        assert!(s.too_big);
        assert!(s.warnings.is_empty());
        assert!(s.bytes.starts_with(b"x\\b\\{"));
        // 前导溢出：警告 + too_big
        let s = normalize_ere(b"\\b{32768}");
        assert!(s.too_big);
        assert_eq!(s.warnings.len(), 1);
        assert!(s.bytes.starts_with(b"\\b\\{"));
        // 边界：32767 不溢出 → 死片段（有效区间）
        let s = normalize_ere(b"x\\b{32767}");
        assert!(!s.too_big);
        assert_eq!(s.bytes, b"x$0");
    }

    #[test]
    fn normalize_ere_assert_quant_grouped_unchanged() {
        // 分组形态不属本族：原样透传（glibc 接受；双端 + 本实现一致——
        // `*`/`?` ≡ ε、`+` ≡ required、`{0}` ≡ ε、`{1}` ≡ required 断言）
        for pat in [
            b"x(\\b){1}".as_slice(),
            b"x(\\b)*",
            b"x(\\b)+",
            b"x(\\b)?",
            b"x(\\b){0}",
            b"x(\\B){2}",
            b"[\\b]{1}",
            // 组内量化作用于组（`)` 清 at_assert）；`x(\b{1})y` 属断言族 → dead
            b"x((\\b)){1}",
        ] {
            let s = normalize_ere(pat);
            assert_eq!(s.bytes, pat, "{pat:?}");
            assert!(
                s.warnings.is_empty() && !s.too_big && !s.stage1_fatal,
                "{pat:?}"
            );
        }
    }

    #[test]
    fn normalize_ere_anchor_chain() {
        // GNU 后缀操作数语义：`*`/`?` 绑定**最近一个**未消费锚（链尾），
        // 同锚多操作符传递绑定；交错链各自绑定。仅链尾锚被 ε 移除。
        // （fuzz idx=205 `Ec*[0147]*^^?` 假阳性修复：旧首锚截断模型误删全链）
        // 仅最后一个 `$` 被移除，首个保留（中段 `$` 为字面量 → "xy" 不匹配）
        let s = normalize_ere(b"x$$*y");
        assert_eq!(s.bytes, b"x$y");
        assert!(s.warnings.is_empty() && !s.too_big && !s.stage1_fatal);
        // 同锚双 `*`：传递绑定同一锚（去重标记一次）→ 两锚皆移除
        let s = normalize_ere(b"x$**y");
        assert_eq!(s.bytes, b"xy");
        assert!(s.warnings.is_empty());
        // 交错链：各自绑定各自的锚 → 全移除
        let s = normalize_ere(b"x^*^*y");
        assert_eq!(s.bytes, b"xy");
        assert!(s.warnings.is_empty());
        // `+` 不标记（保留锚 ≡ required），但不清链：后续 `*` 仍绑定该锚
        let s = normalize_ere(b"x$+*y");
        assert_eq!(s.bytes, b"xy");
        assert!(s.warnings.is_empty());
        // 三锚一量词：仅链尾（第三个 `$`）移除
        let s = normalize_ere(b"x$$$*y");
        assert_eq!(s.bytes, b"x$$y");
        assert!(s.warnings.is_empty());
        // 前导双锚 + `?`：`^` 不清 laststart → 警告照发；仅第二锚移除
        let s = normalize_ere(b"^^?y");
        assert_eq!(
            s.warnings,
            vec!["warning: ? at start of expression".to_string()]
        );
        assert_eq!(s.bytes, b"^y");
    }

    #[test]
    fn normalize_ere_group_es_op_unmatched() {
        // D16(4)：组内（depth>0）es 段首位置的 `*`/`?` 链紧邻 `)` →
        // GNU stage-1 "Unmatched ( or \(" rc2（无警告——stage-1 错误抑制
        // stage-2）。处置：剥链 + pending_rparen（`)` 不入输出）→ 本方
        // glibc REG_EPAREN 同消息（regerror 表逐字节一致，M4-T5）。
        for pat in [
            b"(^?)".as_slice(),
            b"($?)",
            b"(^*)",
            b"(*)",
            b"(a|*)",
            b"(a|?)",
        ] {
            let s = normalize_ere(pat);
            // 输出 = 剥链后的未闭 `(` 前缀（`)` 被吞）
            assert_eq!(s.bytes, &pat[..pat.len() - 2], "{pat:?}");
            assert!(
                s.warnings.is_empty() && !s.too_big && !s.stage1_fatal,
                "{pat:?}"
            );
        }
        // 链后非 `)`（原子）→ 不触发：照常剥离/标记（at_seg 语义）
        let s = normalize_ere(b"(^?y)");
        assert_eq!(s.bytes, b"(y)");
        // es=false（原子后操作符）→ 不触发：原样透传（glibc 接受）
        let s = normalize_ere(b"(x*?)");
        assert_eq!(s.bytes, b"(x*?)");
        assert!(s.warnings.is_empty() && !s.too_big && !s.stage1_fatal);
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

    // M4-T5/D9 批：BRE 归一化（F1 段首 `\{` 字面量化、F2 连续重复 `\(`…`\)`
    // 包裹）与 F3 判据（GNU RE_SYNTAX_GREP 清除 RE_CONTEXT_INVALID_DUP、
    // glibc 保留 → BADRPT 分叉消除；探测 probe11–13 + 源码核对）

    #[test]
    fn normalize_bre_f1_leading_brace() {
        // 段首 `\{` → 字面量 `{`（GNU fallthrough 字面、无警告；glibc BADRPT 消除）
        let cases: &[(&[u8], &[u8])] = &[
            (br"\{2\}", b"{2\\}"),
            (br"\{2,1\}", b"{2,1\\}"),
            (br"\{2", b"{2"),
            (br"\{2x\}", b"{2x\\}"),
            (br"\{,\}", b"{,\\}"),
            (br"\{2,3\}", b"{2,3\\}"),
            (br"^\{2\}", b"^{2\\}"),         // 锚后 es 延续 → 仍段首
            (br"a\|\{2\}", b"a\\|{2\\}"),    // `\|` 后 es
            (br"\(\{2\}\)", b"\\({2\\}\\)"), // `\(` 后 es（`\}` 反斜杠保留）
        ];
        for &(pat, want) in cases {
            let s = normalize_bre(pat);
            assert_eq!(
                s.bytes.as_slice(),
                want,
                "{:?}",
                String::from_utf8_lossy(pat)
            );
            assert!(s.warnings.is_empty());
            assert!(!s.stage1_fatal && !s.too_big);
        }
        // 非段首：区间原样（glibc/GNU 同核区间语义）
        let pats: &[&[u8]] = &[br"x\{2\}", br"\(a\)\{2\}", br"a\|b\{2\}"];
        for &pat in pats {
            let s = normalize_bre(pat);
            assert_eq!(s.bytes, pat, "{:?}", String::from_utf8_lossy(pat));
        }
    }

    #[test]
    fn normalize_bre_f2_consecutive_dups() {
        // T2 ∈ {`*`, `\{…\}`} 紧随重复 T1 → `\(`…`\)` 包裹（BRE 组须转义
        // 形式——裸括号是字面量；`\)` 落入两重复之间避开 glibc INVALID_DUP
        // 检查；GNU 嵌套语义保持）
        let cases: &[(&[u8], &[u8])] = &[
            (b"a**", br"\(a*\)*"),
            (br"a\{2\}\{3\}", br"\(a\{2\}\)\{3\}"),
            (br"a\{2\}*", br"\(a\{2\}\)*"),
            (br"a\?\{2\}", br"\(a\?\)\{2\}"),
            (br"a\+*", br"\(a\+\)*"),
            (b"ab**", br"a\(b*\)*"),
            (b"[ab]**", br"\([ab]*\)*"),
            (br"\(ab\)**", br"\(\(ab\)*\)*"),
            (b"a***", br"\(\(a*\)*\)*"),
            // 不触发/字面形态：原样
            (br"a\+\*", br"a\+\*"),       // T2 = 转义字面 `*`
            (br"a\{2\}\+", br"a\{2\}\+"), // T2 = `\+` 不在触发集
            (b"**", b"**"),               // es fallthrough 字面 + 单重复
            (br"\|^*x", br"\|^*x"),       // es `*` 字面量
            (b"x*", b"x*"),
        ];
        for &(pat, want) in cases {
            let s = normalize_bre(pat);
            assert_eq!(
                s.bytes.as_slice(),
                want,
                "{:?}",
                String::from_utf8_lossy(pat)
            );
        }
    }

    #[test]
    fn normalize_bre_es_tracking() {
        // es（段首）跟踪：连续第二个 `^` 为字面量（GNU lasttok 规则）→ 其后
        // 区间非段首原样；`$` 锚按位置（末端/跨反斜杠 `)`、`|`）
        let s = normalize_bre(br"^^\{2\}");
        assert_eq!(s.bytes, br"^^\{2\}");
        let s = normalize_bre(br"^\{2\}");
        assert_eq!(s.bytes, b"^{2\\}");
        let s = normalize_bre(br"x$\|y");
        assert_eq!(s.bytes, br"x$\|y"); // $ 跨反斜杠锚 + \| OR
        let s = normalize_bre(br"x$");
        assert_eq!(s.bytes, b"x$"); // 末端 $ 锚
        let s = normalize_bre(b"x$y");
        assert_eq!(s.bytes, b"x$y"); // $ 字面量
    }

    #[test]
    fn bre_depth0_rparen_detection() {
        // F3 判据：深度 0 `\)`（GNU ERPAREN）——类内容/深度内闭合不算
        assert!(bre_depth0_rparen(br"\)"));
        assert!(bre_depth0_rparen(br"a\)"));
        assert!(bre_depth0_rparen(br"\(a\)\)"));
        assert!(bre_depth0_rparen(br"[\)]\)"));
        assert!(!bre_depth0_rparen(br"\(a\)"));
        assert!(!bre_depth0_rparen(br"\(a\)\(b"));
        assert!(!bre_depth0_rparen(br"[\)]"));
        assert!(!bre_depth0_rparen(b")")); // 裸 ) 字面量
        assert!(!bre_depth0_rparen(br"\(")); // 未闭合组 → EPAREN 非 ERPAREN
        assert!(!bre_depth0_rparen(b"\\")); // 尾反斜杠 → EESCAPE
    }

    #[test]
    fn compile_collected_emits_all_errors() {
        // GNU stage-1 时序：全部模式错误按序收集（runner 逐条发射）
        let pats: Vec<Vec<u8>> = vec![b"a(".to_vec(), b"x".to_vec(), b"b[".to_vec()];
        let errs = compile_collected(Kind::Ere, &pats, false, false).unwrap_err();
        assert_eq!(errs.len(), 2);
        assert_eq!(errs[0].0, 0);
        assert_eq!(errs[1].0, 2);
        // 全合法 → Ok
        let ok = compile_collected(Kind::Ere, &[b"x".to_vec(), b"y".to_vec()], false, false);
        assert!(ok.is_ok());
    }
}
