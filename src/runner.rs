//! 搜索编排：输入模型、输出模式优先级、上下文状态机接线、退出状态聚合。
//!
//! 实测语义基线（GNU grep 3.11，探测记录见 docs/COMPATIBILITY.md）：
//! - 模式优先级：`-q` > `-l`/`-L`（后者覆盖前者） > `-c` > 行模式（`-o` 覆盖整行）。
//! - `-q`：首个选中行立即退出 0（此前已发出的错误诊断不收回；无选中时错误仍 → 2）。
//! - `-m`：按输入（文件）计；达到上限后尾随上下文发完即停读该输入（上下文模式
//!   由状态机处理）；`-m0` 在 args 之后短路（rc1、无 I/O、无诊断）。
//! - `-l`：首个选中行发文件名并停读该输入；`-L`：读完该输入，零选中才发名。
//! - 状态聚合：任何错误 → 2；否则任何选中 → 0；否则 1（-q 提前退出除外）。
//! - 前缀/分隔符/`-T`/`-Z` 规则在 format 层（实测登记）。
//!
//! 批次 B 已知限制（明确报错或登记，不静默）：
//! - 遍历/过滤（-r -R -d recurse --include --exclude --exclude-from --exclude-dir）
//!   未实现 → 明确报错（M3-T1）。
//! - `-P` 未实现 → 明确报错，绝不静默降级（M4-T1）。
//! - 二进制检测未实现（M3-T3）：NUL 按普通字节处理（现状被 CLI 测试固定）。
//! - 写错误/EPIPE 统一 rc2；GNU 的 SIGPIPE 信号行为在 M2-T11 对齐。

use crate::args::{DirAction, Kind as ArgKind, ListMode, PatternSource, Settings};
use crate::context::{Action as CtxAction, ContextEngine};
use crate::engine::{self, Kind, Match, Matcher};
use crate::format::{self, Prefix};
use crate::input::{RecordMeta, RecordReader, Separator};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;

enum InputSpec {
    Stdin,
    File(OsString),
}

#[derive(Default)]
struct Status {
    error: bool,
    selected: bool,
}

enum Mode {
    Quiet,
    /// `without=true` 为 `-L`。
    List {
        without: bool,
    },
    Count,
    Lines {
        context: bool,
    },
}

pub fn run(
    s: &Settings,
    prog: &str,
    stdin: impl Read,
    stdout: impl Write,
    stderr: impl Write,
) -> i32 {
    let mut out = std::io::BufWriter::new(stdout);
    let mut err = std::io::BufWriter::new(stderr);
    let code = search(s, prog, stdin, &mut out, &mut err);
    // 刷新失败（如管道已关闭）：rc2。GNU 的 SIGPIPE 行为对齐在 M2-T11。
    if out.flush().is_err() || err.flush().is_err() {
        return 2;
    }
    code
}

#[allow(clippy::too_many_lines)]
fn search(
    s: &Settings,
    prog: &str,
    mut stdin: impl Read,
    out: &mut impl Write,
    err: &mut impl Write,
) -> i32 {
    // 0. `-m0` 短路（实测：解析后 rc1，无 I/O、无诊断、不编译模式）
    if s.max_count == Some(0) {
        return 1;
    }
    // 1. 遍历/过滤未实现 → 明确报错
    if s.recursive.is_some()
        || s.directories == DirAction::Recurse
        || !s.includes.is_empty()
        || !s.excludes.is_empty()
        || !s.exclude_dirs.is_empty()
        || !s.exclude_from.is_empty()
    {
        diag(
            err,
            prog,
            "traversal and filter options are not implemented yet (roadmap M3-T1)",
        );
        return 2;
    }
    // 2. `-P` 未实现 → 明确报错，绝不静默降级
    if s.kind == ArgKind::Pcre {
        diag(
            err,
            prog,
            "-P/--perl-regexp is not implemented in this build (roadmap M4-T1); refusing to silently downgrade to -E",
        );
        return 2;
    }
    // 3. 模式解析（-f 文件按 argv 顺序读取；-f - 先消费 stdin）
    let patterns = match resolve_patterns(s, prog, &mut stdin, err) {
        Ok(p) => p,
        Err(code) => return code,
    };
    // 4. 编译（ERE 前导 `*` 归一化 + 警告；差异 D7 处置）
    let kind = match s.kind {
        ArgKind::Bre => Kind::Bre,
        ArgKind::Ere => Kind::Ere,
        ArgKind::Fixed => Kind::Fixed,
        ArgKind::Pcre => unreachable!(),
    };
    let normalized = normalize_patterns(kind, &patterns, prog, err);
    let matcher = match engine::compile(kind, &normalized, s.ignore_case) {
        Ok(m) => m,
        Err(e) => {
            diag(err, prog, &e.to_string());
            return 2;
        }
    };
    // 5. 输入列表与文件名前缀规则（实测：≥2 输入显示前缀；-H/-h 覆盖）
    let inputs: Vec<InputSpec> = if s.files.is_empty() {
        vec![InputSpec::Stdin]
    } else {
        s.files
            .iter()
            .map(|f| {
                if f.as_bytes() == b"-" {
                    InputSpec::Stdin
                } else {
                    InputSpec::File(f.clone())
                }
            })
            .collect()
    };
    let show_name = s.with_filename.unwrap_or(inputs.len() >= 2);
    // 6. 模式优先级（实测：-q > -l/-L > -c > 行模式）
    let mode = if s.quiet {
        Mode::Quiet
    } else if s.list_mode == ListMode::WithMatch {
        Mode::List { without: false }
    } else if s.list_mode == ListMode::WithoutMatch {
        Mode::List { without: true }
    } else if s.count {
        Mode::Count
    } else {
        Mode::Lines {
            context: s.before + s.after > 0,
        }
    };
    // 7. 主循环
    let mut st = Status::default();
    // 上下文模式的全局标志：此前任何输入发过上下文行（文件边界分隔，实测）
    let mut any_emitted = false;
    let mut write_failed = false;
    'inputs: for input in &inputs {
        let name = input_name(input, s);
        // 打开输入
        let reader: Box<dyn Read> = match input {
            InputSpec::Stdin => Box::new(&mut stdin),
            InputSpec::File(path) => {
                // 目录判定（实测：缺省报 "Is a directory" rc2；-d skip 静默跳过）
                match std::fs::metadata(path) {
                    Ok(md) if md.is_dir() => {
                        if s.directories == DirAction::Skip {
                            continue 'inputs;
                        }
                        if !s.suppress_messages {
                            file_diag(err, prog, &name, "Is a directory");
                        }
                        st.error = true;
                        continue 'inputs;
                    }
                    Ok(_) => {}
                    Err(e) => {
                        if !s.suppress_messages {
                            file_diag(err, prog, &name, &os_strerror(&e));
                        }
                        st.error = true;
                        continue 'inputs;
                    }
                }
                match std::fs::File::open(path) {
                    Ok(f) => Box::new(f),
                    Err(e) => {
                        if !s.suppress_messages {
                            file_diag(err, prog, &name, &os_strerror(&e));
                        }
                        st.error = true;
                        continue 'inputs;
                    }
                }
            }
        };
        let sep = if s.null_data {
            Separator::Nul
        } else {
            Separator::Line
        };
        let mut rr = RecordReader::new(reader, sep);
        let mut rec: Vec<u8> = Vec::new();
        let mut meta = RecordMeta::default();
        let mut scratch: Vec<u8> = Vec::new();
        let mut count: u64 = 0;
        let mut ctx_engine = matches!(mode, Mode::Lines { context: true })
            .then(|| ContextEngine::new(s.before, s.after, s.max_count));
        let prefix = Prefix {
            show_name,
            name: &name,
            line_number: s.line_number,
            byte_offset: s.byte_offset,
            initial_tab: s.initial_tab,
            null_separator: s.null_separator,
            // GNU 实测：内容行终止符 = 输入记录分隔符（未尾记录也追加）；
            // -l/-L/-c 行恒为 \n（format 层单独处理）。
            terminator: if s.null_data { b'\0' } else { b'\n' },
        };
        'records: loop {
            match rr.read_record(&mut rec, &mut meta) {
                Ok(true) => {
                    let (sel, spans) = evaluate(&matcher, &rec, &mut scratch, s);
                    if sel {
                        st.selected = true;
                        count += 1;
                    }
                    match mode {
                        Mode::Quiet => {
                            if sel {
                                // 实测：命中即退出 0，不再处理后续输入
                                let _ = out.flush();
                                let _ = err.flush();
                                return 0;
                            }
                        }
                        Mode::List { without } => {
                            // 实测：首个选中行即决定该文件的列出结果；
                            // -l 发名并停读，-L 直接停读（零选中才发名）
                            if sel {
                                if !without
                                    && format::emit_list_name(out, &name, s.null_separator).is_err()
                                {
                                    write_failed = true;
                                    break 'records;
                                }
                                break 'records;
                            }
                        }
                        Mode::Count => {
                            if let Some(mc) = s.max_count {
                                if count >= mc {
                                    break 'records;
                                }
                            }
                        }
                        Mode::Lines { context } => {
                            if context {
                                let eng = ctx_engine.as_mut().expect("context engine");
                                let actions =
                                    eng.feed(meta.line_no, meta.offset, &rec, sel, any_emitted);
                                for a in actions {
                                    match a {
                                        CtxAction::Separator => {
                                            if format::emit_separator(out, &s.group_sep).is_err() {
                                                write_failed = true;
                                                break 'records;
                                            }
                                        }
                                        CtxAction::Match { line } => {
                                            // -o：仅发匹配区间（实测零宽不发）；
                                            // 上下文行在 -o 下抑制（实测 Y9）
                                            if s.only_matching {
                                                for m in &spans {
                                                    // GNU 实测 T12：-b -o 报匹配的
                                                    // 绝对偏移（记录起始 + 区间起点）
                                                    if format::emit_line(
                                                        out,
                                                        &prefix,
                                                        line,
                                                        meta.offset + m.start as u64,
                                                        true,
                                                        &rec[m.start..m.end],
                                                    )
                                                    .is_err()
                                                    {
                                                        write_failed = true;
                                                        break 'records;
                                                    }
                                                }
                                            } else if format::emit_line(
                                                out,
                                                &prefix,
                                                line,
                                                meta.offset,
                                                true,
                                                &rec,
                                            )
                                            .is_err()
                                            {
                                                write_failed = true;
                                                break 'records;
                                            }
                                            any_emitted = true;
                                            if s.line_buffered {
                                                let _ = out.flush();
                                            }
                                        }
                                        CtxAction::Context { line } => {
                                            if !s.only_matching {
                                                let emitted = if line == meta.line_no {
                                                    // 尾随上下文：当前记录
                                                    format::emit_line(
                                                        out,
                                                        &prefix,
                                                        line,
                                                        meta.offset,
                                                        false,
                                                        &rec,
                                                    )
                                                } else if let Some(p) = eng.pending_record(line) {
                                                    // 前导上下文：窗口快照
                                                    format::emit_line(
                                                        out, &prefix, p.line, p.offset, false,
                                                        &p.bytes,
                                                    )
                                                } else {
                                                    Ok(())
                                                };
                                                if emitted.is_err() {
                                                    write_failed = true;
                                                    break 'records;
                                                }
                                                any_emitted = true;
                                                if s.line_buffered {
                                                    let _ = out.flush();
                                                }
                                            }
                                        }
                                    }
                                }
                                if write_failed {
                                    break 'records;
                                }
                                if eng.stopped() {
                                    break 'records;
                                }
                            } else if sel {
                                // 普通行模式
                                let ok = if s.only_matching {
                                    spans.iter().all(|m| {
                                        format::emit_line(
                                            out,
                                            &prefix,
                                            meta.line_no,
                                            meta.offset + m.start as u64,
                                            true,
                                            &rec[m.start..m.end],
                                        )
                                        .is_ok()
                                    })
                                } else {
                                    format::emit_line(
                                        out,
                                        &prefix,
                                        meta.line_no,
                                        meta.offset,
                                        true,
                                        &rec,
                                    )
                                    .is_ok()
                                };
                                if !ok {
                                    write_failed = true;
                                    break 'records;
                                }
                                if s.line_buffered {
                                    let _ = out.flush();
                                }
                                // -m：按输入计，达到上限停读（T15）
                                if let Some(mc) = s.max_count {
                                    if count >= mc {
                                        break 'records;
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(false) => {
                    // EOF 尾巴（实测：-L 零选中发名；-c 发计数）
                    let tail_ok = match mode {
                        Mode::List { without: true } => {
                            if count == 0 {
                                format::emit_list_name(out, &name, s.null_separator).is_ok()
                            } else {
                                true
                            }
                        }
                        Mode::Count => {
                            format::emit_count(out, show_name, &name, s.null_separator, count)
                                .is_ok()
                        }
                        _ => true,
                    };
                    if !tail_ok {
                        write_failed = true;
                    }
                    break 'records;
                }
                Err(e) => {
                    if !s.suppress_messages {
                        file_diag(err, prog, &name, &format!("read error: {e}"));
                    }
                    st.error = true;
                    break 'records;
                }
            }
        }
        if write_failed {
            break 'inputs;
        }
    }
    if write_failed {
        // M2-T11：GNU 的 SIGPIPE/写错误精确行为待对齐；当前统一 rc2。
        return 2;
    }
    // 8. 状态聚合（实测：错误 → 2；选中 → 0；否则 1）
    if st.error {
        2
    } else if st.selected {
        0
    } else {
        1
    }
}

/// 模式解析：-e/-f 按序累积；-f 文件按 \n 切分（实测：尾随换行不产生额外
/// 空模式；无尾随换行的最后一段也是模式；空文件 → 零模式）。
fn resolve_patterns(
    s: &Settings,
    prog: &str,
    stdin: &mut impl Read,
    err: &mut impl Write,
) -> Result<Vec<Vec<u8>>, i32> {
    let mut pats: Vec<Vec<u8>> = Vec::new();
    for src in &s.pattern_sources {
        match src {
            PatternSource::Inline(v) => pats.push(v.clone()),
            PatternSource::File(path) => {
                let data: Vec<u8> = if path.as_bytes() == b"-" {
                    let mut buf = Vec::new();
                    if stdin.read_to_end(&mut buf).is_err() {
                        diag(err, prog, "read error on pattern source stdin");
                        return Err(2);
                    }
                    buf
                } else {
                    match std::fs::read(path) {
                        Ok(d) => d,
                        Err(e) => {
                            if !s.suppress_messages {
                                file_diag(err, prog, path.as_bytes(), &os_strerror(&e));
                            }
                            return Err(2);
                        }
                    }
                };
                pats.extend(split_patterns(&data));
            }
        }
    }
    Ok(pats)
}

fn split_patterns(data: &[u8]) -> Vec<Vec<u8>> {
    if data.is_empty() {
        return Vec::new();
    }
    let mut pats: Vec<Vec<u8>> = data.split(|&b| b == b'\n').map(|x| x.to_vec()).collect();
    if data.ends_with(b"\n") {
        pats.pop();
    }
    pats
}

/// ERE 前导 `*` 归一化：GNU 实测每星一条警告后忽略（差异 D7 处置）。
/// -s 是否抑制警告未实测，暂不抑制（登记）。
fn normalize_patterns(
    kind: Kind,
    pats: &[Vec<u8>],
    prog: &str,
    err: &mut impl Write,
) -> Vec<Vec<u8>> {
    if kind != Kind::Ere {
        return pats.to_vec();
    }
    let mut out = Vec::with_capacity(pats.len());
    for p in pats {
        let (np, stars) = engine::normalize_ere_leading_stars(p);
        for _ in 0..stars {
            let _ = writeln!(err, "{prog}: warning: * at start of expression");
        }
        out.push(np.to_vec());
    }
    out
}

fn input_name(input: &InputSpec, s: &Settings) -> Vec<u8> {
    match input {
        InputSpec::Stdin => s
            .label
            .clone()
            .unwrap_or_else(|| b"(standard input)".to_vec()),
        InputSpec::File(p) => p.as_bytes().to_vec(),
    }
}

fn diag(err: &mut impl Write, prog: &str, msg: &str) {
    let _ = writeln!(err, "{prog}: {msg}");
}

fn file_diag(err: &mut impl Write, prog: &str, name: &[u8], msg: &str) {
    // GNU 输出原始字节名；非 UTF-8 名的字节精确输出在 M3-T5 处理（当前 lossy）。
    let _ = writeln!(err, "{prog}: {}: {msg}", String::from_utf8_lossy(name));
}

/// io::Error → GNU 风格 strerror 文案（无 "(os error N)" 后缀）。
fn os_strerror(e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(code) => {
            // SAFETY: libc::strerror 返回指向静态/线程局部文案的指针，
            // 立即复制为 String；code 来自真实 errno。
            unsafe {
                std::ffi::CStr::from_ptr(libc::strerror(code))
                    .to_string_lossy()
                    .into_owned()
            }
        }
        None => e.to_string(),
    }
}

/// 选择管线：匹配计算（-w 边界过滤迭代 / -x 覆盖判定）与 -v 反转；
/// `-o` 区间仅在「选中且非反转」时计算（实测 `-v -o` 无输出）。
fn evaluate(
    matcher: &Matcher,
    rec: &[u8],
    scratch: &mut Vec<u8>,
    s: &Settings,
) -> (bool, Vec<Match>) {
    let raw: Option<Match> = if s.word_regexp {
        word_leftmost(matcher, rec, scratch)
    } else {
        matcher.find(rec, scratch)
    };
    // -x：最左匹配须覆盖整行。等价性论证（docs/COMPATIBILITY.md）：在
    // 最左最长语义下，「存在覆盖匹配」⟺「最左匹配覆盖」——覆盖匹配起始
    // 于 0，则最左起始为 0 且该处最长匹配不短于它。多模式 best（最小起始、
    // 最长优先）保持该等价。
    let raw = if s.line_regexp {
        raw.filter(|m| m.start == 0 && m.end == rec.len())
    } else {
        raw
    };
    let matched = raw.is_some();
    let sel = matched != s.invert;
    let spans = if s.only_matching && sel && !s.invert {
        if s.line_regexp {
            // 实测：-x -o 发出覆盖区间（如 `-Exo '(ab)+'` 于 "abab" → "abab"）
            vec![raw.expect("coverage match")]
        } else if s.word_regexp {
            word_all(matcher, rec, scratch)
        } else {
            matcher.find_all(rec, scratch)
        }
    } else {
        Vec::new()
    };
    (sel, spans)
}

/// `-w` 最左「边界有效」匹配：GNU 实测是带约束搜索而非事后检查
/// （`afoo foo` 上 `-w foo` 命中第二个 foo）。零宽匹配恒不满足边界。
fn word_leftmost(matcher: &Matcher, rec: &[u8], scratch: &mut Vec<u8>) -> Option<Match> {
    let mut pos = 0;
    while pos <= rec.len() {
        let m = matcher.find_from(rec, scratch, pos)?;
        if engine::boundary_ok(rec, &m) {
            return Some(m);
        }
        pos = m.start + 1;
    }
    None
}

/// `-w` 的全部边界有效不重叠区间（`-o` 用）；零宽跳过并前进。
fn word_all(matcher: &Matcher, rec: &[u8], scratch: &mut Vec<u8>) -> Vec<Match> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos <= rec.len() {
        let m = match matcher.find_from(rec, scratch, pos) {
            Some(m) => m,
            None => break,
        };
        if engine::boundary_ok(rec, &m) {
            out.push(m);
            pos = m.end;
        } else {
            pos = m.start + 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::io::Cursor;

    fn count_occurrences(hay: &[u8], needle: &[u8]) -> usize {
        if needle.is_empty() {
            return hay.len() + 1;
        }
        hay.windows(needle.len()).filter(|w| *w == needle).count()
    }

    fn parse_args(args: &[&str]) -> Settings {
        crate::args::parse(&args.iter().map(OsString::from).collect::<Vec<_>>(), false).unwrap()
    }

    fn run_str(s: &Settings, stdin: &[u8]) -> (Vec<u8>, Vec<u8>, i32) {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run(s, "grep-rs", Cursor::new(stdin), &mut out, &mut err);
        (out, err, code)
    }

    fn grep_str(args: &[&str], stdin: &[u8]) -> (Vec<u8>, Vec<u8>, i32) {
        run_str(&parse_args(args), stdin)
    }

    #[test]
    fn t01_t02_baseline() {
        let (out, _, code) = grep_str(&["hit"], b"miss\nhit\n");
        assert_eq!(out, b"hit\n");
        assert_eq!(code, 0);
        let (out, _, code) = grep_str(&["hit"], b"miss\n");
        assert_eq!(out, b"");
        assert_eq!(code, 1);
    }

    #[test]
    fn t03_fixed_icase_number() {
        let (out, _, code) = grep_str(&["-Fin", "a.b"], b"axb\nA.B\n");
        assert_eq!(out, b"2:A.B\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t04_v_empty_pattern() {
        let (out, _, code) = grep_str(&["-v", "-e", ""], b"a\n\n");
        assert_eq!(out, b"");
        assert_eq!(code, 1);
    }

    #[test]
    fn t05_x_multi_patterns() {
        let (out, _, code) = grep_str(&["-x", "-e", "x", "-e", "y"], b"x\nxy\ny\n");
        assert_eq!(out, b"x\ny\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t06_double_dash() {
        let (out, _, code) = grep_str(&["--", "-n"], b"-n\nn\n");
        assert_eq!(out, b"-n\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t07_count() {
        let (out, _, code) = grep_str(&["-c", "x"], b"xx\nx\nz\n");
        assert_eq!(out, b"2\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t08_quiet() {
        let (out, _, code) = grep_str(&["-q", "x"], b"x\n");
        assert_eq!(out, b"");
        assert_eq!(code, 0);
    }

    #[test]
    fn t09_backref_bre() {
        let (out, _, code) = grep_str(&["-G", r"^\(ab\)\1$"], b"abab\nab\n");
        assert_eq!(out, b"abab\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t10_ere_o_longest() {
        let (out, _, code) = grep_str(&["-Eo", "a|ab"], b"ab\n");
        assert_eq!(out, b"ab\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t11_zero_width_o() {
        let (out, _, code) = grep_str(&["-o", "^"], b"abc\n");
        assert_eq!(out, b"");
        assert_eq!(code, 0);
    }

    #[test]
    fn t12_nbo() {
        let (out, _, code) = grep_str(&["-nbo", "ab"], b"x\nzab ab\n");
        assert_eq!(out, b"2:3:ab\n2:6:ab\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t13_context() {
        let (out, _, code) = grep_str(&["-n", "-C1", "x"], b"a\nx\nb\nx\nc\n");
        assert_eq!(out, b"1-a\n2:x\n3-b\n4:x\n5-c\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t14_z_nul_separator() {
        let (out, _, code) = grep_str(&["-z", "b"], b"a\0b\nc\0");
        assert_eq!(out, b"b\nc\0");
        assert_eq!(code, 0);
    }

    #[test]
    fn t15_m1() {
        let (out, _, code) = grep_str(&["-m1", "x"], b"x1\nx2\n");
        assert_eq!(out, b"x1\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t16_no_trailing_newline() {
        let (out, _, code) = grep_str(&["x"], b"x");
        assert_eq!(out, b"x\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn t18_quiet_s_missing_stdin() {
        // T17/T18 涉及缺失文件：需要文件参数路径，见 tests/cli.rs 的
        // 真实子进程测试（含临时目录中 absent 不存在的保证）。
        // 此处固定 -q -s 组合的「不产生输出」半边。
        let (out, _, _) = grep_str(&["-qs", "x"], b"x\n");
        assert_eq!(out, b"");
    }

    #[test]
    fn word_regexp_boundaries() {
        // GNU 实测：标点为边界；下划线/字母数字为词字符
        let (out, _, code) = grep_str(&["-w", "foo"], b"foo,bar;foo.baz foo\nafoo\n");
        assert_eq!(out, b"foo,bar;foo.baz foo\n");
        assert_eq!(code, 0);
        let (out, _, code) = grep_str(&["-w", "foo"], b"_foo_\nfoo_foo\n");
        assert_eq!(out, b"");
        assert_eq!(code, 1);
    }

    #[test]
    fn word_leftmost_continues_past_failed() {
        // GNU 实测：'afoo foo' 上 -w foo 命中（最左有效在第二个 foo）
        let (out, _, code) = grep_str(&["-w", "-o", "foo"], b"afoo foo\n");
        assert_eq!(out, b"foo\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn v_o_produces_nothing() {
        // GNU 实测：-v -o 无输出（选中行无匹配区间）
        let (out, _, code) = grep_str(&["-v", "-o", "ab"], b"ab ab\n");
        assert_eq!(out, b"");
        assert_eq!(code, 1);
    }

    #[test]
    fn context_separator_and_merge() {
        // P8 实测：间隙 → "--"；相邻/重叠 → 合并
        let (out, _, _) = grep_str(&["-C1", "x"], b"a\nx\nb\nc\nd\nx\ne\n");
        assert_eq!(out, b"a\nx\nb\n--\nd\nx\ne\n");
        let (out, _, _) = grep_str(&["-C1", "x"], b"a\nx\nb\nc\nx\n");
        assert_eq!(out, b"a\nx\nb\nc\nx\n");
    }

    #[test]
    fn context_group_separator_custom() {
        let (out, _, _) = grep_str(
            &["-C1", "--group-separator=@@", "x"],
            b"a\nx\nb\nc\nd\nx\ne\n",
        );
        assert_eq!(out, b"a\nx\nb\n@@\nd\nx\ne\n");
        let (out, _, _) = grep_str(
            &["-C1", "--no-group-separator", "x"],
            b"a\nx\nb\nc\nd\nx\ne\n",
        );
        assert_eq!(out, b"a\nx\nb\nd\nx\ne\n");
    }

    #[test]
    fn m_with_trailing_context() {
        // Y10 实测：-m1 -A2 于 "x a b c" → x,a,b；-m2 -A1 于 "x a x b x" → x,a,x,b
        let (out, _, _) = grep_str(&["-m1", "-A2", "x"], b"x\na\nb\nc\n");
        assert_eq!(out, b"x\na\nb\n");
        let (out, _, _) = grep_str(&["-m2", "-A1", "x"], b"x\na\nx\nb\nx\n");
        assert_eq!(out, b"x\na\nx\nb\n");
    }

    #[test]
    fn m_limit_selected_in_window_as_context() {
        // 实测：-m1 -C1 -n 于 "x x y" → "1:x\n2-x"（上限后窗口内选中行作上下文）
        let (out, _, _) = grep_str(&["-m1", "-C1", "-n", "x"], b"x\nx\ny\n");
        assert_eq!(out, b"1:x\n2-x\n");
    }

    #[test]
    fn v_context_combination() {
        // Y8 实测：-A1 -v x 于 "a x b" → a,x,b（上下文围绕未选中行）
        let (out, _, _) = grep_str(&["-A1", "-v", "x"], b"a\nx\nb\n");
        assert_eq!(out, b"a\nx\nb\n");
    }

    #[test]
    fn x_coverage_with_alternation() {
        // x1 实测：-Ex 'foo|barfoo' 于 "barfoo" 命中（最左最长覆盖）
        let (out, _, code) = grep_str(&["-Ex", "foo|barfoo"], b"barfoo\n");
        assert_eq!(out, b"barfoo\n");
        assert_eq!(code, 0);
        let (out, _, code) = grep_str(&["-Ex", "foo"], b"barfoo\n");
        assert_eq!(out, b"");
        assert_eq!(code, 1);
    }

    #[test]
    fn ere_leading_star_normalized_with_warning() {
        // Y4 实测：GNU 对每颗前导星警告一次并忽略；glibc 会报错（D7 处置）
        let (out, err, code) = grep_str(&["-E", "*a"], b"xa\n");
        assert_eq!(out, b"xa\n");
        assert_eq!(code, 0);
        assert_eq!(err, b"grep-rs: warning: * at start of expression\n");
        let (out, err, code) = grep_str(&["-E", "***a"], b"a\n");
        assert_eq!(out, b"a\n");
        assert_eq!(code, 0);
        assert_eq!(
            count_occurrences(&err, b"warning: * at start of expression"),
            3
        );
    }

    #[test]
    fn m0_short_circuit() {
        // 实测：-m0 → rc1、无输出、无诊断（即使有缺失文件参数）
        let (out, err, code) = grep_str(&["-m0", "x"], b"x\n");
        assert_eq!(out, b"");
        assert_eq!(err, b"");
        assert_eq!(code, 1);
    }

    #[test]
    fn p_not_implemented_error() {
        let (_, err, code) = grep_str(&["-P", "x"], b"x\n");
        assert_eq!(code, 2);
        assert!(String::from_utf8_lossy(&err).contains("not implemented"));
    }

    #[test]
    fn traversal_options_error() {
        let (_, err, code) = grep_str(&["-r", "x"], b"x\n");
        assert_eq!(code, 2);
        assert!(String::from_utf8_lossy(&err).contains("not implemented"));
    }

    #[test]
    fn conflicting_matchers() {
        // 解析层错误（不经过 runner）：走 crate::run 全路径
        let argv: Vec<OsString> = ["-EF", "x"].iter().map(OsString::from).collect();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = crate::run(
            OsString::from("grep-rs"),
            argv,
            Cursor::new(b"x\n"),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 2);
        assert!(String::from_utf8_lossy(&err).contains("conflicting matchers"));
    }

    #[test]
    fn invalid_pattern_message() {
        let (_, err, code) = grep_str(&["["], b"x\n");
        assert_eq!(code, 2);
        assert!(!err.is_empty());
    }

    #[test]
    fn f_file_patterns() {
        // 用临时文件验证 -f 语义（空文件、只含换行、常规）
        let dir = std::env::temp_dir().join("grep_rs_runner_f_tests");
        let _ = std::fs::create_dir_all(&dir);
        let empty = dir.join("empty.pats");
        let nl = dir.join("nl.pats");
        let norm = dir.join("norm.pats");
        std::fs::write(&empty, b"").unwrap();
        std::fs::write(&nl, b"\n").unwrap();
        std::fs::write(&norm, b"x\ny").unwrap(); // 无尾随换行
        let s_empty = parse_args(&["-f", empty.to_str().unwrap()]);
        let (out, _, code) = run_str(&s_empty, b"a\n");
        assert_eq!(out, b"");
        assert_eq!(code, 1); // 实测：空模式文件 → 零模式 → 不命中
        let s_nl = parse_args(&["-f", nl.to_str().unwrap()]);
        let (out, _, code) = run_str(&s_nl, b"a\n\nb\n");
        assert_eq!(out, b"a\n\nb\n");
        assert_eq!(code, 0); // 实测：只含换行 → 一个空模式 → 全命中
        let s_norm = parse_args(&["-f", norm.to_str().unwrap()]);
        let (out, _, code) = run_str(&s_norm, b"x\ny\nz\n");
        assert_eq!(out, b"x\ny\n");
        assert_eq!(code, 0); // 无尾随换行的最后一段也是模式
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_pattern_source_is_usage_error() {
        let parsed = crate::args::parse(&[], false);
        assert!(parsed.is_err());
    }
}
