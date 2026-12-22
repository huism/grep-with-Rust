//! 输出格式化：前缀组件（文件名/行号/字节偏移）、分隔符、`-T`、`-Z`、
//! 计数与列表行、`--color` 效果（M2-T12）。
//!
//! GNU grep 3.11 实测规则（docs/COMPATIBILITY.md「输出与控制」「color 输出
//! 实测语义基线」）：
//! - 分隔符字符由**行类型**决定：匹配行 `:`，上下文行 `-`；前缀内所有
//!   分隔位置（文件名后、行号后、偏移后）统一用该行类型的字符
//!   （实测 `ctx3-1-0-a` / `ctx3:2:2:x`）。
//! - `-Z`：仅把文件名后的分隔符换成 NUL（其余分隔符保持类型字符；
//!   实测 `h1\0 1:x`、`h1\0x`）。NUL 原始（无色），`:` 着色（se）。
//! - `-T`：存在任何前缀组件且**内容非空**时，在最后一段分隔符之后、
//!   内容之前附加一个 `\t`（实测 `t1.txt:\tx`、`1:\tx`、上下文行
//!   `g2-\ty`；单文件无前缀时无 tab；**空内容行不发 tab**——GNU
//!   `len != 0` 条件，实测 `1:\n`）。对齐宽度 = 位数(st_size +
//!   (-n?1:0))（常规文件）或 19（非常规——INTMAX_MAX 位数；实测管道
//!   18 空格），空格填充在色序列内（print_offset `%*`）。
//! - 输出恒以 `\n` 结束（T16：末行无换行也补）。
//! - `-l`/`-L`：文件名（fn 色包裹）+（`-Z` ? NUL : 换行），无其他前缀。
//! - `-c`：[文件名（fn 色）+ 分隔符（se 色）] 计数（原始无色）+ 换行。
//! - 组分隔行：`--`（或自定义原文，se 色包裹）+ 换行（原始）。
//! - color 体（GNU print_line_middle/print_line_tail 镜像）：匹配段
//!   ms/mc 色包裹；段间/段尾前缀 sl/cx 色 start（无配对 end——tail 空
//!   时序列失衡，GNU quirk 照实）；tail 排除 eol（GNU 读取层恒补 eol →
//!   内容末字节 `\r` 亦排除）；零宽区间跳过（GNU mid 回绕语义在
//!   最左最长枚举下等价）。

use std::io::Write;

use crate::args::GroupSep;
use crate::color::Colors;
use crate::engine::Match;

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
    /// `-T` 对齐宽度（GNU print_offset `%*` 填充；0 = 无填充）。
    pub offset_width: usize,
}

/// 着色体参数（GNU prline 着色分支镜像；仅 color 开启时构造）。
pub struct Body<'a> {
    pub colors: &'a Colors,
    /// 本记录内不重叠升序区间（find_all/word_all 契约：不含零宽）。
    /// 零宽若出现亦跳过——GNU mid 回绕等价（左端最长枚举无缝隙）。
    pub spans: &'a [Match],
    /// `-v`（GNU out_invert）：matching = is_match ^ invert；rv 时 sl/cx 互换。
    pub invert: bool,
    /// `-o`（GNU only_matching）：每次调用 = 一个区间：head + 匹配色 +
    /// 区间内容 + 终止符（content 即区间字节）。
    pub only_matching: bool,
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

/// GNU printf("%*PRIdMAX") 等价：空格填充至 width（色序列内）。
fn write_u64_padded(out: &mut impl Write, v: u64, width: usize) -> std::io::Result<()> {
    let mut n = 1usize;
    let mut x = v / 10;
    while x > 0 {
        n += 1;
        x /= 10;
    }
    for _ in n..width {
        out.write_all(b" ")?;
    }
    write_u64(out, v)
}

/// 分隔符字符（se 色包裹——GNU print_sep；无色模式原始）。
fn write_sep(out: &mut impl Write, sep: &[u8], body: Option<&Body<'_>>) -> std::io::Result<()> {
    if let Some(b) = body {
        b.colors.sgr_start(out, &b.colors.sep)?;
        out.write_all(sep)?;
        b.colors.sgr_end(out, &b.colors.sep)?;
    } else {
        out.write_all(sep)?;
    }
    Ok(())
}

/// 发一条内容行。`is_match=true` 用 `:` 分隔（匹配行），`false` 用 `-`
/// （上下文行）。`body` = Some 时前缀与内容按 color 规则着色。
pub fn emit_line(
    out: &mut impl Write,
    p: &Prefix<'_>,
    lineno: u64,
    offset: u64,
    is_match: bool,
    content: &[u8],
    body: Option<&Body<'_>>,
) -> std::io::Result<()> {
    let sep: &[u8] = if is_match { b":" } else { b"-" };
    let mut has_part = false;
    // —— 前缀（GNU print_line_head）——
    if p.show_name {
        if let Some(b) = body {
            b.colors.sgr_start(out, &b.colors.filename)?;
        }
        out.write_all(p.name)?;
        if let Some(b) = body {
            b.colors.sgr_end(out, &b.colors.filename)?;
        }
        if p.null_separator {
            out.write_all(b"\0")?; // GNU：filename_mask==0 → NUL 原始
        } else {
            write_sep(out, sep, body)?;
        }
        has_part = true;
    }
    if p.line_number {
        if let Some(b) = body {
            b.colors.sgr_start(out, &b.colors.line_num)?;
        }
        write_u64_padded(out, lineno, p.offset_width)?;
        if let Some(b) = body {
            b.colors.sgr_end(out, &b.colors.line_num)?;
        }
        write_sep(out, sep, body)?;
        has_part = true;
    }
    if p.byte_offset {
        if let Some(b) = body {
            b.colors.sgr_start(out, &b.colors.byte_num)?;
        }
        write_u64_padded(out, offset, p.offset_width)?;
        if let Some(b) = body {
            b.colors.sgr_end(out, &b.colors.byte_num)?;
        }
        write_sep(out, sep, body)?;
        has_part = true;
    }
    // GNU：align_tabs && (file|line|byte) && len != 0 —— 空内容行不发 tab
    if p.initial_tab && has_part && !content.is_empty() {
        out.write_all(b"\t")?;
    }
    // —— 体 ——
    match body {
        None => {
            out.write_all(content)?;
            out.write_all(&[p.terminator])
        }
        Some(b) if b.only_matching => {
            // GNU -o（print_line_middle only_matching 分支）：head（上）+
            // 匹配色（invert → mc）+ 区间 + eolbyte
            let mc = if b.invert {
                &b.colors.context_match
            } else {
                &b.colors.selected_match
            };
            b.colors.sgr_start(out, mc)?;
            out.write_all(content)?;
            b.colors.sgr_end(out, mc)?;
            out.write_all(&[p.terminator])
        }
        Some(b) => {
            let matching = is_match ^ b.invert;
            // GNU：line_color = ((sep==SELECTED) ^ (out_invert && rv)) ? sl : cx
            let line_color: &[u8] = if is_match ^ (b.invert && b.colors.invert_lines) {
                &b.colors.selected_line
            } else {
                &b.colors.context_line
            };
            let match_color: &[u8] = if is_match {
                &b.colors.selected_match
            } else {
                &b.colors.context_match
            };
            let mut cur = 0usize;
            if matching && !match_color.is_empty() {
                // GNU print_line_middle：每段 line_color start（无 end）+
                // 前缀原始 + 匹配色包裹
                for m in b.spans {
                    debug_assert!(m.start >= cur && m.end <= content.len());
                    if m.is_empty() {
                        continue; // GNU mid 回绕等价（见模块注释）
                    }
                    b.colors.sgr_start(out, line_color)?;
                    out.write_all(&content[cur..m.start])?;
                    b.colors.sgr_start(out, match_color)?;
                    out.write_all(&content[m.start..m.end])?;
                    b.colors.sgr_end(out, match_color)?;
                    cur = m.end;
                }
            }
            // GNU print_line_tail：读取层恒补 eol → 行 = content + term；
            // eol_size = 1 + (content 末字节 '\r' ? 1 : 0)；tail 排除 eol 区。
            if !line_color.is_empty() {
                let eol_size = 1 + usize::from(content.last() == Some(&b'\r'));
                let tail_end = content.len() + 1 - eol_size;
                if tail_end > cur {
                    b.colors.sgr_start(out, line_color)?;
                    out.write_all(&content[cur..tail_end])?;
                    b.colors.sgr_end(out, line_color)?;
                    cur = tail_end;
                }
            }
            out.write_all(&content[cur..])?;
            out.write_all(&[p.terminator])
        }
    }
}

/// `-l`/`-L` 的文件名行（GNU：fn 色包裹名字；终止符原始）。
pub fn emit_list_name(
    out: &mut impl Write,
    name: &[u8],
    null_separator: bool,
    colors: Option<&Colors>,
) -> std::io::Result<()> {
    if let Some(c) = colors {
        c.sgr_start(out, &c.filename)?;
    }
    out.write_all(name)?;
    if let Some(c) = colors {
        c.sgr_end(out, &c.filename)?;
    }
    out.write_all(if null_separator { b"\0" } else { b"\n" })
}

/// `-c` 的计数行（GNU：fn 色名字 + se 色 ':'（-Z 时 NUL 原始）+ 计数原始）。
pub fn emit_count(
    out: &mut impl Write,
    show_name: bool,
    name: &[u8],
    null_separator: bool,
    count: u64,
    colors: Option<&Colors>,
) -> std::io::Result<()> {
    if show_name {
        if let Some(c) = colors {
            c.sgr_start(out, &c.filename)?;
        }
        out.write_all(name)?;
        if let Some(c) = colors {
            c.sgr_end(out, &c.filename)?;
        }
        if null_separator {
            out.write_all(b"\0")?;
        } else {
            if let Some(c) = colors {
                c.sgr_start(out, &c.sep)?;
            }
            out.write_all(b":")?;
            if let Some(c) = colors {
                c.sgr_end(out, &c.sep)?;
            }
        }
    }
    write_u64(out, count)?;
    out.write_all(b"\n")
}

/// 组分隔行（GNU：se 色包裹分隔文本；换行原始；`GroupSep::None` 不发）。
pub fn emit_separator(
    out: &mut impl Write,
    sep: &GroupSep,
    colors: Option<&Colors>,
) -> std::io::Result<()> {
    match sep {
        GroupSep::None => Ok(()),
        GroupSep::Default => {
            write_sep_text(out, b"--", colors)?;
            out.write_all(b"\n")
        }
        GroupSep::Custom(v) => {
            write_sep_text(out, v, colors)?;
            out.write_all(b"\n")
        }
    }
}

fn write_sep_text(
    out: &mut impl Write,
    text: &[u8],
    colors: Option<&Colors>,
) -> std::io::Result<()> {
    match colors {
        Some(c) => {
            c.sgr_start(out, &c.sep)?;
            out.write_all(text)?;
            c.sgr_end(out, &c.sep)?;
        }
        None => out.write_all(text)?,
    }
    Ok(())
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
            offset_width: 0,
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
            None,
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
            None,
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
            None,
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
            None,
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
            None,
        )
        .unwrap();
        assert_eq!(out, b"x\n");
        // 空内容行：GNU len!=0 条件 → 不发 tab（实测 `1:\n`）
        out.clear();
        emit_line(
            &mut out,
            &prefix(false, b"", true, false, true, false),
            1,
            0,
            true,
            b"",
            None,
        )
        .unwrap();
        assert_eq!(out, b"1:\n");
        // -z 终止符：记录行以 \0 结束（GNU 实测 T14）
        out.clear();
        let mut pz = prefix(false, b"", false, false, false, false);
        pz.terminator = b'\0';
        emit_line(&mut out, &pz, 1, 0, true, b"b\nc", None).unwrap();
        assert_eq!(out, b"b\nc\0");
    }

    #[test]
    fn count_and_list_lines() {
        let mut out = Vec::new();
        emit_count(&mut out, true, b"h1", false, 1, None).unwrap();
        assert_eq!(out, b"h1:1\n");
        out.clear();
        emit_count(&mut out, true, b"h1", true, 1, None).unwrap();
        assert_eq!(out, b"h1\x001\n");
        out.clear();
        emit_count(&mut out, false, b"", false, 0, None).unwrap();
        assert_eq!(out, b"0\n");
        let mut out2 = Vec::new();
        emit_list_name(&mut out2, b"f1", false, None).unwrap();
        assert_eq!(out2, b"f1\n");
        out2.clear();
        emit_list_name(&mut out2, b"f1", true, None).unwrap();
        assert_eq!(out2, b"f1\0");
    }

    #[test]
    fn separator_variants() {
        let mut out = Vec::new();
        emit_separator(&mut out, &GroupSep::Default, None).unwrap();
        emit_separator(&mut out, &GroupSep::Custom(b"@@".to_vec()), None).unwrap();
        emit_separator(&mut out, &GroupSep::None, None).unwrap();
        assert_eq!(out, b"--\n@@\n");
    }

    // —— M2-T12：color 体（probeC1/C2/C3 实测字节序列锁定；期望值单字面量）——

    fn body_of<'a>(colors: &'a Colors, spans: &'a [Match], invert: bool, om: bool) -> Body<'a> {
        Body {
            colors,
            spans,
            invert,
            only_matching: om,
        }
    }

    #[test]
    fn color_basic_match() {
        let c = Colors::default();
        // C1：整行命中（sl="" 默认 → 无行色序列）
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, false, false),
            1,
            0,
            true,
            b"a",
            Some(&body_of(&c, &[Match::new(0, 1)], false, false)),
        )
        .unwrap();
        assert_eq!(out, b"\x1b[01;31m\x1b[Ka\x1b[m\x1b[K\n");
        // C2：行中段命中（前缀/后缀原始——sl="" 无 middle start）
        out.clear();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, false, false),
            1,
            0,
            true,
            b"abc",
            Some(&body_of(&c, &[Match::new(1, 2)], false, false)),
        )
        .unwrap();
        assert_eq!(out, b"a\x1b[01;31m\x1b[Kb\x1b[m\x1b[Kc\n");
        // C3：多命中（sl="" → 段间原始）
        out.clear();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, false, false),
            1,
            0,
            true,
            b"aba",
            Some(&body_of(
                &c,
                &[Match::new(0, 1), Match::new(2, 3)],
                false,
                false,
            )),
        )
        .unwrap();
        assert_eq!(
            out,
            b"\x1b[01;31m\x1b[Ka\x1b[m\x1b[Kb\x1b[01;31m\x1b[Ka\x1b[m\x1b[K\n"
        );
    }

    #[test]
    fn color_line_color_and_tail() {
        let c = Colors {
            selected_line: b"01;32".to_vec(),
            ..Default::default()
        };
        // C13：匹配行 tail 空 → sl start 无配对 end（GNU quirk 失衡照实）
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, false, false),
            1,
            0,
            true,
            b"a",
            Some(&body_of(&c, &[Match::new(0, 1)], false, false)),
        )
        .unwrap();
        assert_eq!(out, b"\x1b[01;32m\x1b[K\x1b[01;31m\x1b[Ka\x1b[m\x1b[K\n");
        // C46：无区间（空模式语义）→ tail 全行色 + end 配对
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, false, false),
            1,
            0,
            true,
            b"abc",
            Some(&body_of(&c, &[], false, false)),
        )
        .unwrap();
        assert_eq!(out, b"\x1b[01;32m\x1b[Kabc\x1b[m\x1b[K\n");
        // tail 排除 eol 与前导 \r（GNU 读取层恒补 eol → 内容末字节 '\r' 亦排除）
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, false, false),
            1,
            0,
            true,
            b"ab\r",
            Some(&body_of(&c, &[], false, false)),
        )
        .unwrap();
        // tail = [0, len+1-eol_size) = [0,2) = "ab"；"\r" 入原始余部
        assert_eq!(out, b"\x1b[01;32m\x1b[Kab\x1b[m\x1b[K\r\n");
        // 段尾 tail：sl 色包裹 [cur, eol)
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, false, false),
            1,
            0,
            true,
            b"abc",
            Some(&body_of(&c, &[Match::new(0, 1)], false, false)),
        )
        .unwrap();
        assert_eq!(
            out,
            b"\x1b[01;32m\x1b[K\x1b[01;31m\x1b[Ka\x1b[m\x1b[K\x1b[01;32m\x1b[Kbc\x1b[m\x1b[K\n"
        );
    }

    #[test]
    fn color_context_and_invert() {
        let c = Colors::default();
        // C74 形态：-v 上下文行（is_match=false, invert）→ matching=true，
        // mc（默认 01;31）着色、cx="" 无行色
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, false, false),
            2,
            0,
            false,
            b"a",
            Some(&body_of(&c, &[Match::new(0, 1)], true, false)),
        )
        .unwrap();
        assert_eq!(out, b"\x1b[01;31m\x1b[Ka\x1b[m\x1b[K\n");
        // C73 形态：cx=34 + mc=33 → cx start + mc 包裹 + 无 cx end（tail 空）
        let c2 = Colors {
            context_line: b"34".to_vec(),
            context_match: b"33".to_vec(),
            ..Default::default()
        };
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, false, false),
            2,
            0,
            false,
            b"a",
            Some(&body_of(&c2, &[Match::new(0, 1)], true, false)),
        )
        .unwrap();
        assert_eq!(out, b"\x1b[34m\x1b[K\x1b[33m\x1b[Ka\x1b[m\x1b[K\n");
        // C25 形态：rv 时 -v 选中行（is_match=true, invert, rv）→ cx
        let c3 = Colors {
            invert_lines: true,
            selected_line: b"32".to_vec(),
            context_line: b"34".to_vec(),
            selected_match: Vec::new(), // matching=false → 无 middle，仅 tail
            ..Default::default()
        };
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, false, false),
            2,
            0,
            true,
            b"y",
            Some(&body_of(&c3, &[], true, false)),
        )
        .unwrap();
        assert_eq!(out, b"\x1b[34m\x1b[Ky\x1b[m\x1b[K\n");
        // 非 -v 上下文行：matching=false → 仅 cx tail（整行）
        let c4 = Colors {
            context_line: b"34".to_vec(),
            ..Default::default()
        };
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, false, false),
            2,
            0,
            false,
            b"x",
            Some(&body_of(&c4, &[], false, false)),
        )
        .unwrap();
        assert_eq!(out, b"\x1b[34m\x1b[Kx\x1b[m\x1b[K\n");
    }

    #[test]
    fn color_head_and_o_and_count_list() {
        let c = Colors::default();
        // C4 形态：-n head（ln=32 + se=36 ':'）+ 匹配
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(false, b"", true, false, false, false),
            1,
            0,
            true,
            b"a",
            Some(&body_of(&c, &[Match::new(0, 1)], false, false)),
        )
        .unwrap();
        assert_eq!(
            out,
            b"\x1b[32m\x1b[K1\x1b[m\x1b[K\x1b[36m\x1b[K:\x1b[m\x1b[K\x1b[01;31m\x1b[Ka\x1b[m\x1b[K\n"
        );
        // C49 形态：-H head（fn=35 + se）
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(true, b"f", true, false, false, false),
            1,
            0,
            true,
            b"a",
            Some(&body_of(&c, &[Match::new(0, 1)], false, false)),
        )
        .unwrap();
        assert_eq!(
            out,
            b"\x1b[35m\x1b[Kf\x1b[m\x1b[K\x1b[36m\x1b[K:\x1b[m\x1b[K\x1b[32m\x1b[K1\x1b[m\x1b[K\x1b[36m\x1b[K:\x1b[m\x1b[K\x1b[01;31m\x1b[Ka\x1b[m\x1b[K\n"
        );
        // C56 形态：-Z 名字后 NUL 原始（无 se 色）
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(true, b"f", false, false, false, true),
            1,
            0,
            true,
            b"a",
            Some(&body_of(&c, &[Match::new(0, 1)], false, false)),
        )
        .unwrap();
        assert_eq!(
            out,
            b"\x1b[35m\x1b[Kf\x1b[m\x1b[K\0\x1b[01;31m\x1b[Ka\x1b[m\x1b[K\n"
        );
        // C40 形态：-o 每区间（head + ms 色 + 区间 + eol）
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, false, false),
            1,
            1,
            true,
            b"b",
            Some(&body_of(&c, &[], false, true)),
        )
        .unwrap();
        assert_eq!(out, b"\x1b[01;31m\x1b[Kb\x1b[m\x1b[K\n");
        // C50 形态：-c（fn 名 + se ':' + 计数原始）
        let mut out = Vec::new();
        emit_count(&mut out, true, b"f", false, 1, Some(&c)).unwrap();
        assert_eq!(
            out,
            b"\x1b[35m\x1b[Kf\x1b[m\x1b[K\x1b[36m\x1b[K:\x1b[m\x1b[K1\n"
        );
        // C51 形态：-l（fn 名 + 原始换行，无 se）
        let mut out = Vec::new();
        emit_list_name(&mut out, b"f", false, Some(&c)).unwrap();
        assert_eq!(out, b"\x1b[35m\x1b[Kf\x1b[m\x1b[K\n");
        // C70 形态：组分隔（se 包裹 '--'，换行原始）
        let mut out = Vec::new();
        emit_separator(&mut out, &GroupSep::Default, Some(&c)).unwrap();
        assert_eq!(out, b"\x1b[36m\x1b[K--\x1b[m\x1b[K\n");
    }

    #[test]
    fn color_width_and_ne() {
        // C81 形态：-T 宽度填充在色序列内（width=3 → "  1"）
        let mut p = prefix(false, b"", true, false, true, false);
        p.offset_width = 3;
        let mut out = Vec::new();
        emit_line(&mut out, &p, 1, 0, true, b"x", None).unwrap();
        assert_eq!(out, b"  1:\tx\n");
        // C17/C92 形态：ne → 无 \x1b[K
        let ne = Colors {
            no_el: true,
            ..Default::default()
        };
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, false, false),
            1,
            0,
            true,
            b"a",
            Some(&body_of(&ne, &[Match::new(0, 1)], false, false)),
        )
        .unwrap();
        assert_eq!(out, b"\x1b[01;31ma\x1b[m\n");
        // C18 形态：空色值 → 不发序列（middle 不入、tail 不入 → 原始）
        let empty = Colors {
            selected_match: Vec::new(),
            ..Default::default()
        };
        let mut out = Vec::new();
        emit_line(
            &mut out,
            &prefix(false, b"", false, false, false, false),
            1,
            0,
            true,
            b"a",
            Some(&body_of(&empty, &[Match::new(0, 1)], false, false)),
        )
        .unwrap();
        assert_eq!(out, b"a\n");
    }
}
