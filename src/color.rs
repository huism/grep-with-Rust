//! `--color` 效果（M2-T12）：GNU grep 3.11 实测 + 源码核对
//! （src/grep.c color 区块、lib/colorize-posix.c）。
//!
//! 实测语义基线（docs/COMPATIBILITY.md「color 输出实测语义基线」）：
//! - WHEN 值大小写不敏感：always/yes/force → 恒着色；never/no/none → 恒不；
//!   auto/tty/if-tty（及无值）→ auto = possibly_tty && should_colorize &&
//!   isatty(stdout)；非法值 → 帮助 + rc0（args 层置 help）。
//! - possibly_tty = 非 -q 且 fstat(1) 为字符设备且非 /dev/null 同 inode。
//! - should_colorize = TERM 已设且 ≠ "dumb"（空 TERM → true——实测）。
//! - SGR：start = `\x1b[<色>m\x1b[K`、end = `\x1b[m\x1b[K`（`ne` 能力去
//!   `\x1b[K`）；空色串不发序列；序列可失衡（tail 为空时 start 无配对
//!   end——GNU quirk，照实复现）。
//! - GREP_COLORS（复数）语法：`名[=值][:名[=值]…]`；值仅 `;`/数字，
//!   非法字符 → **整体中止**（当前段不应用、后续忽略）；`=` 在名首或
//!   第二段 → 整体中止；未知名跳过；`mt` 同时置 ms/mc；`rv` → 着色开且
//!   -v 时 sl/cx 互换（color_option=-1）；`ne` → SGR 去 `\x1b[K`。
//! - GREP_COLOR（单数，legacy）：整串 `;`/数字才采纳（置 ms/mc）；
//!   采纳且 GREP_COLORS 未置 mt → stderr 弃用警告（`-s` 不抑制）。
//! - `-T` 对齐宽度：常规文件 = 位数(st_size + (-n ? 1 : 0))；非常规
//!   （管道/设备等）= 位数(INTMAX_MAX) = 19——空格填充在色序列内。

use std::io::Write;
use std::os::unix::ffi::OsStrExt;

/// GNU INTMAX_MAX（offset_width 非常规文件路径的位数来源）。
const INTMAX_MAX: u64 = i64::MAX as u64;

/// `--color=WHEN` 值映射（大小写不敏感，GNU c_strcasecmp）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Always,
    Never,
    Auto,
}

/// 解析 WHEN 原始值；`None` = 非法（GNU：show_help → 帮助 + rc0）。
pub fn parse_when(v: &[u8]) -> Option<When> {
    let lower = |b: u8| b.to_ascii_lowercase();
    let norm: Vec<u8> = v.iter().map(|&b| lower(b)).collect();
    match norm.as_slice() {
        b"always" | b"yes" | b"force" => Some(When::Always),
        b"never" | b"no" | b"none" => Some(When::Never),
        b"auto" | b"tty" | b"if-tty" => Some(When::Auto),
        _ => None,
    }
}

/// 颜色能力集（默认值 + GREP_COLORS/GREP_COLOR 覆盖）。色值为原始 SGR
/// 参数字节（GNU 直接 `%s` 进 `\x1b[%sm`）；空串 = 不发序列。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Colors {
    /// ms：选中行匹配文本（默认 01;31 粗红）
    pub selected_match: Vec<u8>,
    /// mc：上下文匹配文本（默认 01;31）
    pub context_match: Vec<u8>,
    /// fn：文件名（默认 35 品红）
    pub filename: Vec<u8>,
    /// ln：行号（默认 32 绿）
    pub line_num: Vec<u8>,
    /// bn：字节偏移（默认 32 绿）
    pub byte_num: Vec<u8>,
    /// se：分隔符（默认 36 青）
    pub sep: Vec<u8>,
    /// sl：选中行（默认空）
    pub selected_line: Vec<u8>,
    /// cx：上下文行（默认空）
    pub context_line: Vec<u8>,
    /// rv 能力：着色开且 -v 时 sl/cx 互换（GNU color_option=-1）
    pub invert_lines: bool,
    /// ne 能力：SGR 序列不含 `\x1b[K`（erase-to-EOL）
    pub no_el: bool,
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            selected_match: b"01;31".to_vec(),
            context_match: b"01;31".to_vec(),
            filename: b"35".to_vec(),
            line_num: b"32".to_vec(),
            byte_num: b"32".to_vec(),
            sep: b"36".to_vec(),
            selected_line: Vec::new(),
            context_line: Vec::new(),
            invert_lines: false,
            no_el: false,
        }
    }
}

impl Colors {
    /// GNU sgr_start（`\x1b[%sm` + ne 外 `\x1b[K`）；空色不发。
    pub fn sgr_start(&self, out: &mut impl Write, color: &[u8]) -> std::io::Result<()> {
        if color.is_empty() {
            return Ok(());
        }
        out.write_all(b"\x1b[")?;
        out.write_all(color)?;
        out.write_all(b"m")?;
        if !self.no_el {
            out.write_all(b"\x1b[K")?;
        }
        Ok(())
    }

    /// GNU sgr_end（`\x1b[m` + ne 外 `\x1b[K`）；空色不发。
    pub fn sgr_end(&self, out: &mut impl Write, color: &[u8]) -> std::io::Result<()> {
        if color.is_empty() {
            return Ok(());
        }
        out.write_all(b"\x1b[m")?;
        if !self.no_el {
            out.write_all(b"\x1b[K")?;
        }
        Ok(())
    }
}

/// GREP_COLOR（单数，legacy）采纳判定：非空且整串仅 `;`/ASCII 数字
/// （GNU 循环镜像——首字符非法即不采纳；`;`、`01;31;`、`12` 采纳，
/// `x`、`1x` 不采纳——probeC2 实测）。
pub fn legacy_adopted(v: &[u8]) -> bool {
    !v.is_empty() && v.iter().all(|&b| b == b';' || b.is_ascii_digit())
}

/// GREP_COLORS 解析结果附加标志（警告判据用）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct GcFlags {
    /// mt 被赋值（有值）——legacy 警告抑制判据（GNU 指针相等语义：
    /// mt 置换 selected 与 context 两指针；ms/mc 单置不抑制）。
    pub mt_assigned: bool,
}

/// GREP_COLORS 语法解析（GNU parse_grep_colors 逐行镜像）。
///
/// 中止语义：值内非法字符、名首 `=`、段内第二个 `=` → **立即 return**
/// （当前段不应用、后续段忽略——已应用段保留，probeC1 C20–C23 实测）。
pub fn parse_grep_colors(colors: &mut Colors, spec: &[u8], flags: &mut GcFlags) {
    if spec.is_empty() {
        return; // GNU：*p == '\0' → return
    }
    let mut i = 0usize;
    let mut name_start = 0usize;
    // 名终点（GNU `*q++ = '\0'` 于 '=' 处终结名；无 '=' 段止于段尾）。
    let mut name_stop: Option<usize> = None;
    let mut val: Option<usize> = None;
    loop {
        let c = if i < spec.len() { Some(spec[i]) } else { None };
        match c {
            // 段终止（':' 或串尾）：应用当前段
            None | Some(b':') => {
                let name = &spec[name_start..name_stop.unwrap_or(i)];
                let v = val.map(|s| &spec[s..i]);
                apply_cap(colors, name, v, flags);
                if c.is_none() {
                    return;
                }
                i += 1;
                name_start = i;
                name_stop = None;
                val = None;
            }
            Some(b'=') => {
                // GNU：q == name（空名带 =）或 val 已置（段内双 =）→ 中止
                if i == name_start || val.is_some() {
                    return;
                }
                name_stop = Some(i);
                val = Some(i + 1);
                i += 1;
            }
            _ => {
                if val.is_none() {
                    i += 1; // 名累积（GNU 无名内字符校验）
                } else if c == Some(b';') || c.unwrap().is_ascii_digit() {
                    i += 1; // 值累积（仅 ';'/'0-9'——终端保护）
                } else {
                    return; // 值内非法字符 → 整体中止
                }
            }
        }
    }
}

/// 单能力应用（GNU color_dict + fct 语义：赋值在前、fct 在后；
/// 无名能力（rv/ne）无值也执行 fct）。
fn apply_cap(colors: &mut Colors, name: &[u8], val: Option<&[u8]>, flags: &mut GcFlags) {
    match name {
        b"mt" => {
            if let Some(v) = val {
                colors.selected_match = v.to_vec();
                flags.mt_assigned = true;
            }
            // mt fct：context = selected（无论有无值）
            colors.context_match = colors.selected_match.clone();
        }
        b"ms" => {
            if let Some(v) = val {
                colors.selected_match = v.to_vec();
            }
        }
        b"mc" => {
            if let Some(v) = val {
                colors.context_match = v.to_vec();
            }
        }
        b"fn" => {
            if let Some(v) = val {
                colors.filename = v.to_vec();
            }
        }
        b"ln" => {
            if let Some(v) = val {
                colors.line_num = v.to_vec();
            }
        }
        b"bn" => {
            if let Some(v) = val {
                colors.byte_num = v.to_vec();
            }
        }
        b"se" => {
            if let Some(v) = val {
                colors.sep = v.to_vec();
            }
        }
        b"sl" => {
            if let Some(v) = val {
                colors.selected_line = v.to_vec();
            }
        }
        b"cx" => {
            if let Some(v) = val {
                colors.context_line = v.to_vec();
            }
        }
        b"rv" => {
            // fct：color_option = -1（着色已开；-v 时 sl/cx 互换）
            colors.invert_lines = true;
        }
        b"ne" => {
            colors.no_el = true;
        }
        _ => {} // 未知名：前向兼容跳过
    }
}

/// 环境应用（GNU main 2920–2940 镜像）：legacy GREP_COLOR 采纳 →
/// GREP_COLORS 覆盖（复数优先）→ 返回弃用警告值（legacy 采纳且
/// GREP_COLORS 未置 mt；GNU 指针相等语义的等价判据）。
pub fn apply_color_env(colors: &mut Colors) -> Option<Vec<u8>> {
    let legacy = std::env::var_os("GREP_COLOR")
        .map(|v| v.as_os_str().as_bytes().to_vec())
        .filter(|v| !v.is_empty() && legacy_adopted(v));
    if let Some(v) = &legacy {
        colors.selected_match = v.clone();
        colors.context_match = v.clone();
    }
    let mut flags = GcFlags::default();
    // var_os：GNU getenv 字节语义（非 UTF-8 值按字节走语法——非法字符
    // 中止/未知名跳过，不整段丢弃）。
    if let Some(gc) = std::env::var_os("GREP_COLORS") {
        parse_grep_colors(colors, gc.as_os_str().as_bytes(), &mut flags);
    }
    // GNU：selected == userval || context == userval（指针）——legacy 采纳
    // 且 mt 未置换两指针时警告。
    if legacy.is_some() && !flags.mt_assigned {
        return legacy;
    }
    None
}

/// TERM 检查（GNU should_colorize：TERM 已设且 ≠ "dumb"；空串 → true）。
pub fn should_colorize() -> bool {
    match std::env::var_os("TERM") {
        Some(t) => t != "dumb",
        None => false,
    }
}

/// stdout 是否 tty（auto 判定第三条件）。
pub fn is_stdout_tty() -> bool {
    unsafe { libc::isatty(libc::STDOUT_FILENO) == 1 }
}

/// fstat(fd)：常规文件 → Some(st_size)（GNU usable_st_size 的 S_ISREG
/// 主路径；SHM/TMO 扩展类型不建模——登记）。
pub fn stat_reg_size(fd: libc::c_int) -> Option<u64> {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut st) } != 0 {
        return None;
    }
    if st.st_mode & libc::S_IFREG == libc::S_IFREG {
        Some(st.st_size as u64)
    } else {
        None
    }
}

/// fstat(1) 是否字符设备（possibly_tty 前置；GNU grep.c:2876-2889）。
fn stdout_is_char_dev() -> bool {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(libc::STDOUT_FILENO, &mut st) } != 0 {
        return false;
    }
    st.st_mode & libc::S_IFCHR == libc::S_IFCHR
}

/// stdout 是否 /dev/null（同 dev+ino——GNU SAME_INODE；dev_null_output
/// → possibly_tty=false 且 out_quiet 抑制 stderr 消息）。
pub fn stdout_is_dev_null() -> bool {
    if !stdout_is_char_dev() {
        return false;
    }
    let mut st1: libc::stat = unsafe { std::mem::zeroed() };
    let mut stn: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(libc::STDOUT_FILENO, &mut st1) } != 0 {
        return false;
    }
    let Ok(path) = std::ffi::CString::new("/dev/null") else {
        return false;
    };
    if unsafe { libc::stat(path.as_ptr(), &mut stn) } != 0 {
        return false;
    }
    st1.st_dev == stn.st_dev && st1.st_ino == stn.st_ino
}

/// possibly_tty（GNU：!exit_on_match && fstat(1) 字符设备 && 非 /dev/null）。
pub fn possibly_tty(quiet: bool) -> bool {
    !quiet && stdout_is_char_dev() && !stdout_is_dev_null()
}

/// auto 判定（GNU grep.c:2916-2917 短路合取）。
pub fn auto_enabled(quiet: bool) -> bool {
    possibly_tty(quiet) && should_colorize() && is_stdout_tty()
}

/// 十进制位数（offset_width 用）。
pub fn digits(v: u64) -> usize {
    let mut n = 1;
    let mut x = v / 10;
    while x > 0 {
        n += 1;
        x /= 10;
    }
    n
}

/// `-T` 对齐宽度（GNU grep.c:1541-1551）：常规文件 → 位数(st_size +
/// (-n ? 1 : 0))；非常规 → 位数(INTMAX_MAX) = 19（实测管道 18 空格）。
pub fn offset_width(st_size: Option<u64>, line_number: bool) -> usize {
    match st_size {
        Some(sz) => digits(sz + if line_number { 1 } else { 0 }),
        None => digits(INTMAX_MAX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 单测进程 env 不受控（Rust 2024 set_var 为 unsafe）——纯函数注入测试。

    #[test]
    fn when_mapping() {
        assert_eq!(parse_when(b"always"), Some(When::Always));
        assert_eq!(parse_when(b"ALWAYS"), Some(When::Always));
        assert_eq!(parse_when(b"Yes"), Some(When::Always));
        assert_eq!(parse_when(b"force"), Some(When::Always));
        assert_eq!(parse_when(b"never"), Some(When::Never));
        assert_eq!(parse_when(b"NO"), Some(When::Never));
        assert_eq!(parse_when(b"none"), Some(When::Never));
        assert_eq!(parse_when(b"auto"), Some(When::Auto));
        assert_eq!(parse_when(b"Tty"), Some(When::Auto));
        assert_eq!(parse_when(b"if-tty"), Some(When::Auto));
        assert_eq!(parse_when(b"bogus"), None);
        assert_eq!(parse_when(b""), None);
    }

    #[test]
    fn legacy_adoption_matrix() {
        assert!(legacy_adopted(b";")); // probeC2 C78 实测采纳
        assert!(legacy_adopted(b"01;31;")); // C79 尾随 ';' 采纳
        assert!(legacy_adopted(b"12"));
        assert!(legacy_adopted(b"0"));
        assert!(!legacy_adopted(b""));
        assert!(!legacy_adopted(b"x"));
        assert!(!legacy_adopted(b"1x"));
        assert!(!legacy_adopted(b"x1"));
        assert!(!legacy_adopted(b"01 31"));
    }

    fn caps(c: &Colors) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        (
            c.selected_match.clone(),
            c.context_match.clone(),
            c.filename.clone(),
        )
    }

    #[test]
    fn gc_grammar_matrix() {
        // 基础赋值
        let mut c = Colors::default();
        let mut f = GcFlags::default();
        parse_grep_colors(&mut c, b"ms=31", &mut f);
        assert_eq!(
            caps(&c),
            (b"31".to_vec(), b"01;31".to_vec(), b"35".to_vec())
        );
        // mt 同时置 ms/mc
        let mut c = Colors::default();
        let mut f = GcFlags::default();
        parse_grep_colors(&mut c, b"mt=32", &mut f);
        assert_eq!(c.selected_match, b"32");
        assert_eq!(c.context_match, b"32");
        assert!(f.mt_assigned);
        // mt 先、ms 覆盖（probeC2 C91 顺序语义）
        let mut c = Colors::default();
        let mut f = GcFlags::default();
        parse_grep_colors(&mut c, b"mt=32:ms=33", &mut f);
        assert_eq!(c.selected_match, b"33");
        assert_eq!(c.context_match, b"32");
        // 空值 → 空色（不发序列，C18）
        let mut c = Colors::default();
        let mut f = GcFlags::default();
        parse_grep_colors(&mut c, b"ms=", &mut f);
        assert!(c.selected_match.is_empty());
        // 无名能力（rv/ne）无值也执行（C92/C25）
        let mut c = Colors::default();
        let mut f = GcFlags::default();
        parse_grep_colors(&mut c, b"rv:ne", &mut f);
        assert!(c.invert_lines && c.no_el);
        // 未知名跳过、后续保留（C19）
        let mut c = Colors::default();
        let mut f = GcFlags::default();
        parse_grep_colors(&mut c, b"xx=31:ms=32", &mut f);
        assert_eq!(c.selected_match, b"32");
        // 空名段忽略（C117）
        let mut c = Colors::default();
        let mut f = GcFlags::default();
        parse_grep_colors(&mut c, b":ms=31", &mut f);
        assert_eq!(c.selected_match, b"31");
        // 值内非法字符 → 中止（C23：ms=3a → 默认保留）
        let mut c = Colors::default();
        let mut f = GcFlags::default();
        parse_grep_colors(&mut c, b"ms=3a", &mut f);
        assert_eq!(c.selected_match, b"01;31");
        // 中止前已应用段保留（ms=31:x → x 为名（未知）非值字符——ms 保留）
        let mut c = Colors::default();
        let mut f = GcFlags::default();
        parse_grep_colors(&mut c, b"ms=31:fn", &mut f);
        assert_eq!(
            (c.selected_match.clone(), c.filename.clone()),
            (b"31".to_vec(), b"35".to_vec())
        );
        // 名首 '=' → 中止（C21：默认保留）
        let mut c = Colors::default();
        let mut f = GcFlags::default();
        parse_grep_colors(&mut c, b"=31", &mut f);
        assert_eq!(c.selected_match, b"01;31");
        // 段内双 '=' → 中止且当前段不应用（C22：ms=31=2 → 默认保留）
        let mut c = Colors::default();
        let mut f = GcFlags::default();
        parse_grep_colors(&mut c, b"ms=31=2", &mut f);
        assert_eq!(c.selected_match, b"01;31");
        // 中止后段忽略：ms=3a:fn=33 → fn 也不应用
        let mut c = Colors::default();
        let mut f = GcFlags::default();
        parse_grep_colors(&mut c, b"ms=3a:fn=33", &mut f);
        assert_eq!(c.filename, b"35");
        // 值仅 ';' 合法（C116）
        let mut c = Colors::default();
        let mut f = GcFlags::default();
        parse_grep_colors(&mut c, b"ms=;", &mut f);
        assert_eq!(c.selected_match, b";");
        // 空 spec → 无操作
        let mut c = Colors::default();
        let mut f = GcFlags::default();
        parse_grep_colors(&mut c, b"", &mut f);
        assert_eq!(c.selected_match, b"01;31");
    }

    #[test]
    fn sgr_bytes() {
        let c = Colors::default();
        let mut out = Vec::new();
        c.sgr_start(&mut out, b"01;31").unwrap();
        c.sgr_end(&mut out, b"01;31").unwrap();
        assert_eq!(out, b"\x1b[01;31m\x1b[K\x1b[m\x1b[K"); // probeC1 C1 实测
        out.clear();
        c.sgr_start(&mut out, b"").unwrap();
        c.sgr_end(&mut out, b"").unwrap();
        assert!(out.is_empty()); // 空色不发（C18）
        let ne = Colors {
            no_el: true,
            ..Default::default()
        };
        out.clear();
        ne.sgr_start(&mut out, b"31").unwrap();
        ne.sgr_end(&mut out, b"31").unwrap();
        assert_eq!(out, b"\x1b[31m\x1b[m"); // C17/C92 实测
    }

    #[test]
    fn width_and_digits() {
        assert_eq!(digits(0), 1);
        assert_eq!(digits(9), 1);
        assert_eq!(digits(10), 2);
        assert_eq!(digits(INTMAX_MAX), 19);
        // 常规文件：st_size + (-n?1:0) 位数（C81：251+1 → 3；C115：1006+1 → 4）
        assert_eq!(offset_width(Some(251), true), 3);
        assert_eq!(offset_width(Some(251), false), 3);
        assert_eq!(offset_width(Some(1006), true), 4);
        // 非常规（管道）→ 19（C48 实测 18 空格）
        assert_eq!(offset_width(None, true), 19);
        assert_eq!(offset_width(None, false), 19);
    }
}
