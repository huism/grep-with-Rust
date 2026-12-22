//! 输出格式化：前缀组件（文件名/行号/字节偏移）、分隔符、`-T`、`-Z`、计数与列表行。
//!
//! GNU grep 3.11 实测规则（docs/COMPATIBILITY.md「输出与控制」）：
//! - 分隔符字符由**行类型**决定：匹配行 `:`，上下文行 `-`；前缀内所有
//!   分隔位置（文件名后、行号后、偏移后）统一用该行类型的字符
//!   （实测 `ctx3-1-0-a` / `ctx3:2:2:x`）。
//! - `-Z`：仅把文件名后的分隔符换成 NUL（其余分隔符保持类型字符；
//!   实测 `h1\0 1:x`、`h1\0x`）。
//! - `-T`：存在任何前缀组件时，在最后一段分隔符之后、内容之前附加一个
//!   `\t`（实测 `t1.txt:\tx`、`1:\tx`、上下文行 `g2-\ty`；单文件无前缀时
//!   无 tab）。
//! - 输出恒以 `\n` 结束（T16：末行无换行也补）。
//! - `-l`/`-L`：文件名 +（`-Z` ? NUL : 换行），无其他前缀。
//! - `-c`：[文件名+分隔符] 计数 + 换行（`-Z` 时分隔符为 NUL，实测 `h1\01`）。
//! - 组分隔行：`--`（或 `--group-separator=SEP` 的原文 + 换行；
//!   `--no-group-separator` 时不发）。

use std::io::Write;

use crate::args::GroupSep;

/// 行模式前缀描述。
pub struct Prefix<'a> {
    pub show_name: bool,
    pub name: &'a [u8],
    pub line_number: bool,
    pub byte_offset: bool,
    pub initial_tab: bool,
    pub null_separator: bool,
    /// 内容行终止符（实测：行模式 `\n`、`-z` 模式 `\0`，未尾记录也追加；
    /// `-l/-L/-c` 行恒用 `\n`，不经此字段）。
    pub terminator: u8,
}

/// 无分配的 u64 十进制写出。
fn write_u64(out: &mut impl Write, mut v: u64) -> std::io::Result<()> {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    out.write_all(&buf[i..])
}

/// 发一条内容行。`is_match=true` 用 `:` 分隔（匹配行），`false` 用 `-`（上下文行）。
pub fn emit_line(
    out: &mut impl Write,
    p: &Prefix<'_>,
    lineno: u64,
    offset: u64,
    is_match: bool,
    content: &[u8],
) -> std::io::Result<()> {
    let sep = if is_match { b":" } else { b"-" };
    let mut has_part = false;
    if p.show_name {
        out.write_all(p.name)?;
        out.write_all(if p.null_separator { b"\0" } else { sep })?;
        has_part = true;
    }
    if p.line_number {
        write_u64(out, lineno)?;
        out.write_all(sep)?;
        has_part = true;
    }
    if p.byte_offset {
        write_u64(out, offset)?;
        out.write_all(sep)?;
        has_part = true;
    }
    if p.initial_tab && has_part {
        out.write_all(b"\t")?;
    }
    out.write_all(content)?;
    out.write_all(&[p.terminator])
}

/// `-l`/`-L` 的文件名行。
pub fn emit_list_name(
    out: &mut impl Write,
    name: &[u8],
    null_separator: bool,
) -> std::io::Result<()> {
    out.write_all(name)?;
    out.write_all(if null_separator { b"\0" } else { b"\n" })
}

/// `-c` 的计数行。
pub fn emit_count(
    out: &mut impl Write,
    show_name: bool,
    name: &[u8],
    null_separator: bool,
    count: u64,
) -> std::io::Result<()> {
    if show_name {
        out.write_all(name)?;
        out.write_all(if null_separator { b"\0" } else { b":" })?;
    }
    write_u64(out, count)?;
    out.write_all(b"\n")
}

/// 组分隔行（`GroupSep::None` 时不发）。
pub fn emit_separator(out: &mut impl Write, sep: &GroupSep) -> std::io::Result<()> {
    match sep {
        GroupSep::None => Ok(()),
        GroupSep::Default => out.write_all(b"--\n"),
        GroupSep::Custom(v) => {
            out.write_all(v)?;
            out.write_all(b"\n")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefix(show: bool, name: &[u8], n: bool, b: bool, t: bool, z: bool) -> Prefix<'static> {
        Prefix {
            show_name: show,
            name: Box::leak(name.to_vec().into_boxed_slice()),
            line_number: n,
            byte_offset: b,
            initial_tab: t,
            null_separator: z,
            terminator: b'\n',
        }
    }

    #[test]
    fn match_line_colon_separators() {
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(true, b"ctx3", true, true, false, false),
            2,
            2,
            true,
            b"x",
        )
        .unwrap();
        assert_eq!(out, b"ctx3:2:2:x\n");
    }

    #[test]
    fn context_line_dash_separators() {
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(true, b"ctx3", true, true, false, false),
            1,
            0,
            false,
            b"a",
        )
        .unwrap();
        assert_eq!(out, b"ctx3-1-0-a\n");
    }

    #[test]
    fn tab_and_null_rules() {
        let mut out = Vec::new();
        // -T 单组件：tab 在最后分隔符后
        emit_line(
            &mut out,
            &prefix(false, b"", true, false, true, false),
            1,
            0,
            true,
            b"x",
        )
        .unwrap();
        assert_eq!(out, b"1:\tx\n");
        // -Z -T：名字 NUL 后 tab
        out.clear();
        emit_line(
            &mut out,
            &prefix(true, b"mid", false, false, true, true),
            0,
            0,
            true,
            b"x",
        )
        .unwrap();
        assert_eq!(out, b"mid\0\tx\n");
        // 无前缀组件：-T 无 tab
        out.clear();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, true, false),
            0,
            0,
            true,
            b"x",
        )
        .unwrap();
        assert_eq!(out, b"x\n");
        // -z 终止符：记录行以 \0 结束（GNU 实测 T14）
        out.clear();
        let mut pz = prefix(false, b"", false, false, false, false);
        pz.terminator = b'\0';
        emit_line(&mut out, &pz, 1, 0, true, b"b\nc").unwrap();
        assert_eq!(out, b"b\nc\0");
    }

    #[test]
    fn count_and_list_lines() {
        let mut out = Vec::new();
        emit_count(&mut out, true, b"h1", false, 1).unwrap();
        assert_eq!(out, b"h1:1\n");
        out.clear();
        emit_count(&mut out, true, b"h1", true, 1).unwrap();
        assert_eq!(out, b"h1\x001\n");
        out.clear();
        emit_count(&mut out, false, b"", false, 0).unwrap();
        assert_eq!(out, b"0\n");
        let mut out2 = Vec::new();
        emit_list_name(&mut out2, b"f1", false).unwrap();
        assert_eq!(out2, b"f1\n");
        out2.clear();
        emit_list_name(&mut out2, b"f1", true).unwrap();
        assert_eq!(out2, b"f1\0");
    }

    #[test]
    fn separator_variants() {
        let mut out = Vec::new();
        emit_separator(&mut out, &GroupSep::Default).unwrap();
        emit_separator(&mut out, &GroupSep::Custom(b"@@".to_vec())).unwrap();
        emit_separator(&mut out, &GroupSep::None).unwrap();
        assert_eq!(out, b"--\n@@\n");
    }
}
