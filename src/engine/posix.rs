//! POSIX regex（BRE/ERE）安全封装。FFI 边界在 `native/posix.c` 垫片：
//! regex_t/regoff_t 布局各平台不同，Rust 侧只接触不透明指针与 i64 偏移。
//!
//! unsafe 面说明（GREP_PROMPT 第 6 节「Rust 与 FFI」）：
//! - `handle`：`grs_re_new` 分配、`Drop` 释放，唯一所有权 ⇒ 恰好释放一次。
//! - 模式：调用前拒绝内嵌 NUL（差异 D6），复制为 NUL 结尾字节串后传入；
//!   regcomp 同步调用、不保留指针。
//! - 匹配：始终在「记录副本 + NUL 哨兵」的 scratch 缓冲上以 REG_STARTEND
//!   范围调用，指针在调用期间有效、范围不越界、不依赖调用方缓冲的终止性。
//! - `Send`：grep-rs 当前单线程、句柄不跨线程；引入线程时须重新评估。
//! - 错误码传播：regexec 的非 0/REG_NOMATCH 返回（如 REG_ESPACE）暂按
//!   未命中处理并在此注明——M4 改进为显式错误（不得伪装成未命中）。

use std::ffi::{CStr, c_void};
use std::os::raw::{c_char, c_int};

use super::Match;

// edition 2024：extern 块必须显式 unsafe（FFI 调用的安全论证见模块头注释）。
unsafe extern "C" {
    fn grs_re_new() -> *mut c_void;
    fn grs_re_free(re: *mut c_void);
    fn grs_re_compile(
        re: *mut c_void,
        pattern: *const c_char,
        extended: c_int,
        icase: c_int,
    ) -> c_int;
    fn grs_re_exec_range(
        re: *mut c_void,
        buf: *const c_char,
        buf_len: usize,
        from: usize,
        to: usize,
        eflags: c_int,
        so: *mut i64,
        eo: *mut i64,
    ) -> c_int;
    fn grs_re_error(re: *mut c_void, code: c_int, buf: *mut c_char, bufsize: usize) -> usize;
    /// 批次 AA-3（Apple only）：字面模式编译验证（native/posix.c
    /// grs_re_fixed_check——Apple grep -F 的系统 regcomp 路径同源 cflags）。
    #[cfg(target_vendor = "apple")]
    fn grs_re_fixed_check(pattern: *const c_char, icase: c_int) -> c_int;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    /// 模式含 NUL 字节：glibc/FreeBSD regcomp 无法表达（GNU 支持，差异 D6）。
    NulInPattern,
    /// regcomp 失败：POSIX 错误码 + regerror 文案（**已对齐 GNU**，M4-T5/D9：
    /// glibc 文案与 GNU bundled 表逐码一致；BRE 深度 0 `\)` 的 EPAREN→ERPAREN
    /// 消息修正在 new() 内）。
    Regcomp(c_int, String),
    /// 垫片分配句柄失败。
    OutOfMemory,
    /// PCRE2 编译失败：pcre2 原始文案（GNU 实测：`{prog}: {原文}` rc2——
    /// 同库同文，M4-T5 无需映射）。
    Pcre(String),
    /// PCRE2 运行时库加载失败（dlopen/dlsym）：参照环境恒有库，该分支
    /// 不可差分对照（登记；文案为本方自定）。
    PcreUnavailable(String),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::NulInPattern => {
                write!(
                    f,
                    "pattern contains a NUL byte (unsupported by this engine)"
                )
            }
            EngineError::Regcomp(_code, msg) => {
                // GNU 实测（D9 处置，M4-T5）：stage-1 错误为裸 `{prog}: {msg}`
                // ——glibc regerror 文案与 GNU bundled 表逐码一致（0–16 全表
                // 核对），无需映射；包装前缀（曾用于诊断自证）已移除。
                write!(f, "{msg}")
            }
            EngineError::OutOfMemory => write!(f, "out of memory compiling pattern"),
            // PCRE 文案即 GNU 输出原文（同库），不再包装前缀。
            EngineError::Pcre(msg) => write!(f, "{msg}"),
            EngineError::PcreUnavailable(msg) => {
                // 库名随平台候选表（批次 Z-远程）——不硬编码 Linux soname；
                // 候选清单（含 brew/MacPorts 绝对路径）见 engine/pcre.rs。
                write!(
                    f,
                    "-P/--perl-regexp requires {} (PCRE2), which could not be loaded: {msg}",
                    crate::engine::pcre::PCRE_LIB_NAMES.join(", ")
                )
            }
        }
    }
}

impl std::error::Error for EngineError {}

pub struct PosixRegex {
    /// 编译句柄；`synthetic_empty` 时为 null（不分配、不 regfree）。
    handle: *mut c_void,
    /// 合成空模式（仅 Apple 平台置位）：系统 regcomp 恒拒空模式
    /// （rc14 "empty (sub)expression"，enh 探针实测），而参照程序 Apple
    /// grep 以 matchall 全局标志绕过 regcomp、空模式命中一切记录
    /// （`-e ''` 实测 rc0 全命中）。此处合成零宽匹配对齐该语义；
    /// glibc 接受空模式（自然零宽命中），Linux 路径不走此分支。
    synthetic_empty: bool,
}

// 安全论证见模块头注释：单线程程序，句柄不跨线程共享或访问。
unsafe impl Send for PosixRegex {}

impl std::fmt::Debug for PosixRegex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PosixRegex").finish_non_exhaustive()
    }
}

impl PosixRegex {
    /// 编译一个模式。`extended=false` 为 BRE（GNU 缺省），`true` 为 ERE（`-E`）。
    /// `icase` 对应 `-i` 的 REG_ICASE（与 GNU 折叠语义的对照在 M2-T10 验证）。
    pub fn new(pattern: &[u8], extended: bool, icase: bool) -> Result<Self, EngineError> {
        if pattern.contains(&0) {
            return Err(EngineError::NulInPattern);
        }
        // Apple 平台：系统 regcomp 恒拒空模式；参照程序 Apple grep 行为
        // （matchall）= 空模式命中一切记录。合成零宽匹配对齐（GNU 语义
        // 同：空模式在起始位置零宽命中，含空记录）。Linux/glibc 路径
        // 不变（regcomp 接受空模式、自然零宽命中）。
        if pattern.is_empty() && cfg!(target_vendor = "apple") {
            return Ok(Self {
                handle: std::ptr::null_mut(),
                synthetic_empty: true,
            });
        }
        // SAFETY: 见模块头注释。以下均在单线程、同步调用假设下成立。
        unsafe {
            let handle = grs_re_new();
            if handle.is_null() {
                return Err(EngineError::OutOfMemory);
            }
            let mut z: Vec<u8> = pattern.to_vec();
            z.push(0); // NUL 终止（regcomp 读 C 字符串，不保留指针）
            let rc = grs_re_compile(
                handle,
                z.as_ptr() as *const c_char,
                c_int::from(extended),
                c_int::from(icase),
            );
            if rc != 0 {
                let msg = regerror_text(handle, rc);
                grs_re_free(handle);
                // F3（D9 批，GNU 实测 + regcomp.c 核对）：BRE 深度 0 `\)`——
                // glibc 报 EPAREN "Unmatched ( or \("，GNU parse_expr RPAREN
                // 案例报 ERPAREN "Unmatched ) or \)"（RE_SYNTAX_GREP 无
                // RE_UNMATCHED_RIGHT_PAREN_ORD）。按消息判据修正（码值平台
                // 差异不敏感）。
                let msg = if !extended
                    && msg == "Unmatched ( or \\("
                    && super::bre_depth0_rparen(pattern)
                {
                    "Unmatched ) or \\)".to_string()
                } else {
                    msg
                };
                return Err(EngineError::Regcomp(rc, msg));
            }
            Ok(Self {
                handle,
                synthetic_empty: false,
            })
        }
    }

    /// 把记录复制进 scratch 并追加 NUL 哨兵，返回 scratch 切片。
    fn prepare<'a>(scratch: &'a mut Vec<u8>, rec: &[u8]) -> &'a [u8] {
        scratch.clear();
        scratch.extend_from_slice(rec);
        scratch.push(0);
        scratch
    }

    /// 在已准备好的 scratch 上搜索 `[from, rec_len)`（绝对偏移，REG_STARTEND）。
    fn exec(&self, buf: &[u8], rec_len: usize, from: usize) -> Option<Match> {
        debug_assert!(from <= rec_len && buf.len() > rec_len);
        if from > rec_len {
            return None;
        }
        if self.synthetic_empty {
            // 合成空模式：起始位置零宽命中（含空记录 from == rec_len）。
            return Some(Match::new(from, from));
        }
        // Apple 批次 AA-3（rdar 10462853，util.c L616-636）：二进制文件
        // 上下文 → regexec 前切 C locale、后恢复 ""（原始 f->binary 标志，
        // `-a` 也切）。守卫在单字节 locale / 测试进程恒 None（零 setlocale
        // 调用——批次 Y-remote 并行污染教训，见 engine::binctx）。作用域
        // 延到函数尾：其间仅 Match 构造，无 locale 敏感操作（与 Apple
        // 「regexec 后立即恢复」等价）。
        #[cfg(target_vendor = "apple")]
        let _guard = super::binctx::locale_guard();
        let mut so: i64 = 0;
        let mut eo: i64 = 0;
        // SAFETY: buf 存活且长度足够；from/to 已检查；so/eo 为有效指针。
        let rc = unsafe {
            grs_re_exec_range(
                self.handle,
                buf.as_ptr() as *const c_char,
                buf.len(),
                from,
                rec_len,
                0,
                &mut so,
                &mut eo,
            )
        };
        if rc == 0 {
            // glibc 实测：STARTEND 返回绝对偏移且 0 <= so <= eo <= rec_len。
            Some(Match::new(so as usize, eo as usize))
        } else {
            // REG_NOMATCH(1) → 未命中；其余错误码（如 REG_ESPACE）暂按未命中
            // 处理并在模块头注明，M4 改为显式错误传播。
            None
        }
    }

    /// 最左（最长）匹配；多模式合并规则见 `super::Matcher::find`。
    pub fn find_with_scratch(&self, rec: &[u8], scratch: &mut Vec<u8>) -> Option<Match> {
        let buf = Self::prepare(scratch, rec);
        self.exec(buf, rec.len(), 0)
    }

    /// 起始位置 ≥ `from` 的最左（最长）匹配（`-w` 边界过滤迭代用）。
    pub fn find_from_with_scratch(
        &self,
        rec: &[u8],
        scratch: &mut Vec<u8>,
        from: usize,
    ) -> Option<Match> {
        let buf = Self::prepare(scratch, rec);
        self.exec(buf, rec.len(), from)
    }

    /// `-o` 区间迭代：自左向右不重叠；零宽区间跳过输出并前进 1 字节
    /// （GNU 实测：T11 `-o '^'` 无输出但 rc=0；`-o 'x*'` 于 `aba` 无输出）。
    pub fn find_all_with_scratch(&self, rec: &[u8], scratch: &mut Vec<u8>) -> Vec<Match> {
        let buf = Self::prepare(scratch, rec);
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos <= rec.len() {
            match self.exec(buf, rec.len(), pos) {
                None => break,
                Some(m) if m.is_empty() => pos = m.start + 1,
                Some(m) => {
                    out.push(m);
                    pos = m.end;
                }
            }
        }
        out
    }
}

impl Drop for PosixRegex {
    fn drop(&mut self) {
        // SAFETY: handle 唯一所有权，此处释放恰好一次；grs_re_free 内部
        // regfree。合成空模式句柄为 null——垫片 grs_re_free 对 NULL 安全
        // （先判空再 regfree/free）。
        unsafe { grs_re_free(self.handle) }
    }
}

/// regerror 文案（截断到 512 字节；GNU 措辞对齐在 M4-T5）。
fn regerror_text(handle: *mut c_void, code: c_int) -> String {
    // SAFETY: 512 字节栈缓冲；grs_re_error 至多写入 bufsize 字节并 NUL 终止。
    // 缓冲用 u8（字节语义）+ 显式 `as *mut/*const c_char` 转换：**c_char
    // 符号性随平台**（x86_64-linux = i8、aarch64-linux = u8）——CI 首跑
    // arm 教训：i8 缓冲直传 c_char 形参在 aarch64 上 E0308（clippy/diff
    // 两 job 同根因——diff job 编译同一 lib）。文件内既有调用点（模式/
    // 搜索缓冲）同约定。
    unsafe {
        let mut buf = [0u8; 512];
        let need = grs_re_error(handle, code, buf.as_mut_ptr() as *mut c_char, buf.len());
        buf[buf.len() - 1] = 0; // 防御性保证终止
        if need == 0 {
            return format!("POSIX regex error {code}");
        }
        CStr::from_ptr(buf.as_ptr() as *const c_char)
            .to_string_lossy()
            .into_owned()
    }
}

/// Apple 批次 AA-3：`-F` 模式编译验证（系统 regcomp 路径——cflags 细节与
/// 依据见 native/posix.c `grs_re_fixed_check`）。按模式序验证、首个失败即
/// 返回 `(序号, 错误)`——对齐 Apple regcomp 循环 `errx(2, …)` 时序
/// （grep.c:774-786：`-f` 文件按序首个非法即 rc2，probe-aa3 pf_inv/pf_inv2
/// 实测）。文案经 `regerror_text(NULL, code)` 取系统 regerror（与 Apple
/// 同源、不硬编码；编码错误消息与 preg 内容无关——C 探针实测 NULL/有效
/// preg 文案一致）。仅多字节 locale 有可观察差异（C locale 字节恒有效
/// → rc0），locale 门在调用方（engine::compile_collected）。
#[cfg(target_vendor = "apple")]
pub(super) fn check_fixed_patterns(
    patterns: &[Vec<u8>],
    icase: bool,
) -> Option<(usize, EngineError)> {
    for (k, p) in patterns.iter().enumerate() {
        let mut z = p.clone();
        z.push(0); // NUL 终止；内嵌 NUL 截断语义与 Apple 的 C 字符串入参一致（D6 族）
        // SAFETY: 单线程同步调用；z 在调用期间存活；grs_re_fixed_check
        // 不保留 pattern 指针（regcomp 同步）。
        let rc = unsafe { grs_re_fixed_check(z.as_ptr() as *const c_char, c_int::from(icase)) };
        if rc != 0 {
            let msg = regerror_text(std::ptr::null_mut(), rc);
            return Some((k, EngineError::Regcomp(rc, msg)));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pat: &[u8], ere: bool, subj: &[u8]) -> Option<Match> {
        let re = PosixRegex::new(pat, ere, false).expect("compile");
        let mut scratch = Vec::new();
        re.find_with_scratch(subj, &mut scratch)
    }

    fn all(pat: &[u8], ere: bool, subj: &[u8]) -> Vec<Match> {
        let re = PosixRegex::new(pat, ere, false).expect("compile");
        let mut scratch = Vec::new();
        re.find_all_with_scratch(subj, &mut scratch)
    }

    // 门控沿革：批次 X 曾按「反向引用=glibc 扩展、BSD 不支持」假设门控
    // 四个测试——被批次 Y enh 电池证伪（macOS BRE 原生支持反向引用、ERE
    // 加 REG_ENHANCED 即通过，Apple grep 正是如此；垫片 Apple cflags 已
    // 启用）。按远程交接建议（a1ce67f）：backref ×2 与 range_crosses_nul
    // 经本地（真机 macOS）实跑验证后解禁；dot_does_not_match_nul_glibc
    // 保持门控（Apple 侧 `.`-NUL 语义相反——dot_matches_nul_apple 断言
    // 在位）。glibc 侧行为不变（门控前这些测试即在 glibc 通过）。
    // （注：run #5/#6 macos-15-intel lib 失败的主根因是 setlocale 并行
    // 污染——批次 Y-远程已修；门控为语义正确性措施，非该失败之充分解释。）
    #[test]
    fn backref_bre_t09() {
        // T09: -G '^\(ab\)\1$' 于 "abab" 命中、于 "ab" 不命中
        assert_eq!(m(br"^\(ab\)\1$", false, b"abab"), Some(Match::new(0, 4)));
        assert_eq!(m(br"^\(ab\)\1$", false, b"ab"), None);
    }

    #[test]
    fn backref_ere() {
        assert_eq!(m(br"(ab)\1", true, b"abab"), Some(Match::new(0, 4)));
        assert_eq!(m(br"(ab)\1", true, b"ab"), None);
    }

    #[test]
    fn leftmost_longest_t10() {
        // T10 前置：ERE 'a|ab' 在 "ab" 上取最长 "ab"（POSIX 语义，regex crate 做不到）
        assert_eq!(m(b"a|ab", true, b"ab"), Some(Match::new(0, 2)));
        assert_eq!(m(b"a|ab", true, b"abab"), Some(Match::new(0, 2)));
        assert_eq!(
            all(b"a|ab", true, b"abab"),
            vec![Match::new(0, 2), Match::new(2, 4)]
        );
    }

    #[test]
    fn zero_width_t11() {
        assert_eq!(m(b"^", false, b"abc"), Some(Match::new(0, 0)));
        // 零宽不进入 -o 输出
        assert!(all(b"^", false, b"abc").is_empty());
        assert!(all(b"x*", false, b"aba").is_empty());
    }

    #[test]
    fn empty_pattern_matches_empty_record() {
        // 空模式命中所有记录（T04 依赖；GNU 实测基线）。BSD/macOS 系统
        // regcomp 拒绝空模式（REG_EMPTY 14 "empty (sub)expression"——CI
        // macos-15-intel 实测），但 Apple grep 自身以 matchall 绕过（本地
        // 批次 Y cmp_apple 实测：空模式命中，与 GNU 同向）→ 产品层在 Apple
        // 平台合成空模式（synthetic_empty，cfg target_vendor="apple"）——
        // 平台统一命中断言（批次 Z-远程的 REG_EMPTY 分叉断言被此实测取代）。
        assert_eq!(m(b"", false, b""), Some(Match::new(0, 0)));
        assert_eq!(m(b"", false, b"a"), Some(Match::new(0, 0)));
    }

    #[test]
    fn range_crosses_nul() {
        // 记录含内嵌 NUL（-a/文本模式或 -z 边界）：范围匹配不受 NUL 截断
        assert_eq!(m(b"cd", false, b"a\0cd"), Some(Match::new(2, 4)));
    }

    // glibc 专属断言：`.` 不匹配 NUL 是 glibc 行为（macOS 系统 regex 相反，
    // 见 dot_matches_nul_apple）。平台差异登记于 COMPATIBILITY D5。
    #[cfg(target_env = "gnu")]
    #[test]
    fn dot_does_not_match_nul_glibc() {
        // 已登记差异 D5：glibc `.` 不匹配 NUL；GNU `-a` 下 `.` 匹配 NUL。
        // 本测试固定 glibc 现状，处置（对齐 GNU 或登记豁免）在 M3-T3/M4。
        assert_eq!(m(b"a.b", false, b"a\0b"), None);
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn dot_matches_nul_apple() {
        // macOS 实测（regc2 探针 + Apple grep 并排）：STARTEND 范围内 `.`
        // 匹配 NUL（与 GNU `-a` 一致、与 glibc 默认相反——D5 平台差异，
        // COMPATIBILITY 登记）。
        assert_eq!(m(b"a.b", false, b"a\0b"), Some(Match::new(0, 3)));
    }

    #[test]
    fn intervals() {
        assert_eq!(m(br"a\{2\}", false, b"aaa"), Some(Match::new(0, 2)));
        assert_eq!(m(br"a\{2,3\}", false, b"a"), None);
        assert_eq!(m(br"a\{2,3\}", false, b"aaaa"), Some(Match::new(0, 3)));
    }

    #[test]
    fn invalid_pattern_is_error() {
        let err = PosixRegex::new(b"[", false, false).unwrap_err();
        assert!(matches!(err, EngineError::Regcomp(_, _)));
    }

    #[test]
    fn nul_pattern_rejected_d6() {
        // 差异 D6：GNU 支持模式内嵌 NUL，本引擎拒绝（明确报错而非静默截断）
        assert_eq!(
            PosixRegex::new(b"a\0b", false, false).unwrap_err(),
            EngineError::NulInPattern
        );
    }

    #[test]
    fn dollar_semantics_without_newline_flag() {
        // glibc 实测：无 REG_NEWLINE 时 `$` 不匹配尾随 \n 之前。
        // 行模式记录已去 \n，与 GNU 一致；-z 记录含尾随 \n 的行为待 M3-T4 对照。
        // 批次 AA-2：Apple 垫片置 REG_NEWLINE（对齐 Apple grep 基 cflags，
        // grep.c:73）——`$` 额外匹配串内 \n 之前（分叉断言见下）。
        #[cfg(target_env = "gnu")]
        {
            assert_eq!(m(b"b$", false, b"ab\n"), None);
        }
        #[cfg(target_vendor = "apple")]
        {
            // probe-aa2 实测（regex(3) 手册语义 + -z 电池）：REG_NEWLINE 下
            // `$` 在串内 \n 前匹配空串 → `b$` 于 "ab\n" 命中 (1,2)。
            assert_eq!(m(b"b$", false, b"ab\n"), Some(Match::new(1, 2)));
        }
        // 无 \n 记录：两平台一致（$ 在串尾）。
        assert_eq!(m(b"b$", false, b"ab"), Some(Match::new(1, 2)));
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn newline_sensitive_reg_newline_apple() {
        // 批次 AA-2：垫片 Apple 置 REG_NEWLINE（对齐参照程序基 cflags）。
        // 语义（regex(3) 手册 + probe-aa2 -z 电池实测）：`.` 与 `[^...]`
        // 不匹配 `\n`；`^`/`$` 除正常功能外还在串内 `\n` 后/前匹配空串。
        // 行模式记录已去尾随 \n（无可观察差异）；-z 记录含内嵌 \n 时生效。
        assert_eq!(m(b"a.b", false, b"a\nb"), None); // `.` 不匹配 \n
        assert_eq!(m(b".", false, b"a\nb"), Some(Match::new(0, 1))); // 匹配 'a'
        assert_eq!(m(b"a$", false, b"a\nb"), Some(Match::new(0, 1))); // $ 在 \n 前
        assert_eq!(m(b"^b", false, b"a\nb"), Some(Match::new(2, 3))); // ^ 在 \n 后
        assert_eq!(m(b"[^x]", false, b"\nx"), None); // [^...] 不匹配 \n 也不匹配 x
        assert_eq!(m(b"^", false, b"a\nb"), Some(Match::new(0, 0))); // 串首正常功能
    }

    #[test]
    fn find_all_nonoverlapping_advance() {
        // 'ab|b' ERE 于 "xabby"：pos1 最长 "ab"[1,3)，pos3 "b"[3,4)
        assert_eq!(
            all(br"ab|b", true, b"xabby"),
            vec![Match::new(1, 3), Match::new(3, 4)]
        );
        // 零宽后继续：'x*a' 于 "xax" → "xa"[0,2)
        assert_eq!(all(b"x*a", false, b"xax"), vec![Match::new(0, 2)]);
    }

    #[test]
    fn icase_flag() {
        let re = PosixRegex::new(b"hello", false, true).unwrap();
        let mut scratch = Vec::new();
        assert!(re.find_with_scratch(b"say HELLO!", &mut scratch).is_some());
        let re2 = PosixRegex::new(b"hello", false, false).unwrap();
        assert!(re2.find_with_scratch(b"say HELLO!", &mut scratch).is_none());
    }

    #[test]
    fn utf8_bytes_passthrough() {
        // C locale 下按字节：é = c3 a9，模式 b"\xc3\xa9" 命中
        assert_eq!(
            m(b"\xc3\xa9", false, "aéb".as_bytes()),
            Some(Match::new(1, 3))
        );
    }

    #[test]
    fn regcomp_error_behavior_portable() {
        // 行为断言（可移植）：下列输入除 `[\)]` 外都必须报错——不依赖
        // regerror 具体文案。macOS/BSD 文案不同源（CI 首跑
        // macos-15-intel lib 失败根因定位：src 内唯一平台相关文案断言
        // 簇；文案对齐见下方 glibc 专属测试），行为对齐全平台覆盖。
        assert!(PosixRegex::new(br"\)", false, false).is_err());
        assert!(PosixRegex::new(br"a\)\(", false, false).is_err());
        // 未闭合组 → 报错
        assert!(PosixRegex::new(br"\(a", false, false).is_err());
        // ERE 不做 F3 修正（ERE `\)` 字面量、裸 `)` 字面量）→ 裸 `(` 未闭组必报错
        assert!(PosixRegex::new(b"(", true, false).is_err());
        // 类内 `\)` 不算深度 0 闭合符
        let ok = PosixRegex::new(br"[\)]", false, false);
        assert!(ok.is_ok());
        assert!(PosixRegex::new(b"a{2,1}", true, false).is_err());
        assert!(PosixRegex::new(b"[", true, false).is_err());
        assert!(PosixRegex::new(b"a\\", false, false).is_err());
        assert!(PosixRegex::new(b"a{32768}", true, false).is_err());
    }

    // GNU/glibc 文案表断言：错误文案与 glibc regerror 逐码一致（D9 基线）。
    // macOS 系统 regex 为 BSD 文案（见 regcomp_error_bsd_text_apple），
    // 平台差异登记于 COMPATIBILITY（Apple grep 直接透传 regerror 文案）。
    #[test]
    #[cfg(target_env = "gnu")]
    fn regcomp_error_gnu_aligned_f3() {
        // D9 处置（M4-T5）：裸文案（无包装）+ F3 修正——BRE 深度 0 `\)`：
        // glibc EPAREN → GNU ERPAREN "Unmatched ) or \)"（实测对照）。
        // 文案断言仅 glibc regerror（与 GNU bundled 表逐码一致，全表核对；
        // target_env="gnu" 门控——musl/macOS 文案不同源，行为对齐由上方
        // 可移植测试覆盖；macOS 文案对齐待平台实测）。
        let err = PosixRegex::new(br"\)", false, false).unwrap_err();
        assert_eq!(err.to_string(), "Unmatched ) or \\)");
        let err = PosixRegex::new(br"a\)\(", false, false).unwrap_err();
        assert_eq!(err.to_string(), "Unmatched ) or \\)");
        // 未闭合组 → EPAREN 保持（GNU 同文）
        let err = PosixRegex::new(br"\(a", false, false).unwrap_err();
        assert_eq!(err.to_string(), "Unmatched ( or \\(");
        // ERE 不做 F3 修正（ERE `\)` 字面量、裸 `)` 字面量）
        let err = PosixRegex::new(b"(", true, false).unwrap_err();
        assert_eq!(err.to_string(), "Unmatched ( or \\(");
        // 类内 `\)` 不算深度 0 闭合符
        let err = PosixRegex::new(br"[\)]", false, false);
        assert!(err.is_ok());
        // 其余文案 = glibc regerror（与 GNU bundled 表逐码一致，全表核对）
        let err = PosixRegex::new(b"a{2,1}", true, false).unwrap_err();
        assert_eq!(err.to_string(), "Invalid content of \\{\\}");
        let err = PosixRegex::new(b"[", true, false).unwrap_err();
        assert_eq!(err.to_string(), "Invalid regular expression");
        let err = PosixRegex::new(b"a\\", false, false).unwrap_err();
        assert_eq!(err.to_string(), "Trailing backslash");
        let err = PosixRegex::new(b"a{32768}", true, false).unwrap_err();
        assert_eq!(err.to_string(), "Regular expression too big");
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn regcomp_error_bsd_text_apple() {
        // macOS 实测（enh 探针 compile-only 电池 + Apple grep 并排对照）：
        // 系统 regerror 为 BSD 文案；参照程序 Apple grep 直接透传
        // （`grep: {文案}` rc2，无包装）。GNU 文案表在 Apple 平台不适用
        // （平台差异，COMPATIBILITY 登记）；F3 修正分支按消息判据、在
        // BSD 文案下不触发（无害）。
        let err = PosixRegex::new(br"\)", false, false).unwrap_err();
        assert_eq!(err.to_string(), "parentheses not balanced");
        let err = PosixRegex::new(b"(", true, false).unwrap_err();
        assert_eq!(err.to_string(), "parentheses not balanced");
        let err = PosixRegex::new(b"[", false, false).unwrap_err();
        assert_eq!(err.to_string(), "brackets ([ ]) not balanced");
        let err = PosixRegex::new(b"a{2,1}", true, false).unwrap_err();
        assert_eq!(err.to_string(), "invalid repetition count(s)");
        let err = PosixRegex::new(b"a\\", false, false).unwrap_err();
        assert_eq!(err.to_string(), r"trailing backslash (\)");
        let err = PosixRegex::new(b"+a", true, false).unwrap_err();
        assert_eq!(err.to_string(), "repetition-operator operand invalid");
        // 重复上限 255（RE_DUP_MAX 平台差异：glibc 32767 / BSD 255）
        let err = PosixRegex::new(b"a{255}", true, false);
        assert!(err.is_ok());
        let err = PosixRegex::new(b"a{256}", true, false).unwrap_err();
        assert_eq!(err.to_string(), "maximum repetition exceeds 255");
    }
}
