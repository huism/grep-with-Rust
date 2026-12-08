use crate::{args::Binary, output::Output, plan::OutputMode};
use std::{
    collections::VecDeque,
    io::{self, BufRead},
};
pub struct SearchResult {
    pub selected_count: u64,
    pub read_error: Option<io::Error>,
    pub binary: bool,
    pub resume: Option<u64>,
}
/// Read through a record delimiter without waiting for EOF on a live pipe.
/// Binary detection examines the bytes actually available from the reader.
fn read_record(
    r: &mut impl BufRead,
    raw: &mut Vec<u8>,
    nul: bool,
    policy: Binary,
    binary: &mut bool,
    checked: &mut usize,
) -> io::Result<bool> {
    raw.clear();
    loop {
        let block = match r.fill_buf() {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            x => x?,
        };
        if block.is_empty() {
            return Ok(!raw.is_empty());
        }
        if !nul && policy != Binary::Text && !*binary && *checked == 0 {
            *checked = block.len();
            *binary = block.contains(&0);
            if *binary && policy == Binary::Ignore {
                return Ok(false);
            }
        }
        let e = block.iter().position(|b| {
            if nul {
                *b == 0
            } else {
                *b == b'\n' || (*binary && *b == 0)
            }
        });
        let take = e.map_or(block.len(), |i| i + 1);
        raw.extend_from_slice(&block[..take]);
        r.consume(take);
        *checked = checked.saturating_sub(take);
        if e.is_some() {
            return Ok(true);
        }
    }
}
pub fn scan(
    input: &mut impl BufRead,
    out: &mut Output<'_, '_>,
    previous_group: &mut bool,
) -> io::Result<SearchResult> {
    let p = out.plan;
    let a = p.args;
    let mut result = SearchResult {
        selected_count: 0,
        read_error: None,
        binary: false,
        resume: None,
    };
    if a.limit == Some(0) {
        result.read_error = input.fill_buf().err();
        out.finish(0)?;
        return Ok(result);
    }
    let mut raw = Vec::new();
    let mut binary = false;
    let mut checked = 0;
    let mut off = 0u64;
    let mut n = 0u64;
    let context = p.mode == OutputMode::Lines
        && (a.context.is_some() || a.before.is_some() || a.after.is_some());
    let before = a.before.or(a.context).unwrap_or(0);
    let after = a.after.or(a.context).unwrap_or(0);
    let mut left = 0;
    let mut queue = VecDeque::<(u64, u64, Vec<u8>)>::new();
    let mut last = 0;
    loop {
        match read_record(
            input,
            &mut raw,
            a.null_data,
            a.binary,
            &mut binary,
            &mut checked,
        ) {
            Ok(false) => break,
            Err(e) => {
                result.read_error = Some(e);
                break;
            }
            _ => {}
        }
        let at = off;
        off += raw.len() as u64;
        n += 1;
        let term = if a.null_data { 0 } else { b'\n' };
        let line = raw
            .strip_suffix(&[term])
            .or_else(|| if binary { raw.strip_suffix(&[0]) } else { None })
            .unwrap_or(&raw);
        let select = result.resume.is_none()
            && (p
                .matcher
                .selects(line)
                .map_err(crate::regex_engine::match_error)?
                != a.invert_match);
        if select {
            result.selected_count += 1;
            if a.limit == Some(result.selected_count) {
                result.resume = Some(off)
            }
        }
        if select
            && (p.mode == OutputMode::Quiet
                || (matches!(p.mode, OutputMode::Files(_)) && p.early_list))
        {
            break;
        }
        if p.mode == OutputMode::Lines {
            if select && a.binary != Binary::Text && binary {
                if a.binary == Binary::Detect {
                    result.binary = true;
                    break;
                }
            } else if select || left > 0 {
                if context {
                    let first = queue.front().map_or(n, |r| r.0);
                    if *previous_group && (last == 0 || first > last + 1) {
                        out.separator()?
                    }
                    *previous_group = true;
                    for (nr, ofs, text) in queue.drain(..) {
                        out.record(nr, ofs, &text, false)?;
                    }
                    last = n;
                }
                out.record(n, at, line, select)?;
                if select {
                    left = after
                } else {
                    left = left.saturating_sub(1)
                }
            } else if context && before > 0 {
                if queue.len() == before {
                    queue.pop_front();
                }
                queue.push_back((n, at, line.to_vec()));
            }
        }
        if result.resume.is_some() && left == 0 {
            break;
        }
    }
    result.binary |= out.encoding_error && a.binary == Binary::Detect;
    out.finish(result.selected_count)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{args::Args, flavor::GrepFlavor, plan::SearchPlan};
    use std::io::{BufReader, Cursor, Read, Write};

    struct Fail;
    impl Read for Fail {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("read failed"))
        }
    }
    impl Write for Fail {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    fn run<R: BufRead>(args: &Args, r: &mut R, w: &mut dyn Write) -> io::Result<SearchResult> {
        let plan = SearchPlan::compile(args, GrepFlavor::Gnu).unwrap();
        scan(
            r,
            &mut Output {
                w,
                plan: &plan,
                theme: None,
                name: b"a",
                show: false,
                width: 0,
                encoding_error: false,
            },
            &mut false,
        )
    }
    #[test]
    fn late_read_error_preserves_selected_count() {
        let args = Args::parse(["-c", "hit"].map(Into::into)).unwrap();
        let mut input = BufReader::new(Cursor::new(b"hit\nmiss\nhit\n").chain(Fail));
        let mut bytes = Vec::new();
        let r = run(&args, &mut input, &mut bytes).unwrap();
        assert!(r.read_error.is_some());
        assert_eq!(r.selected_count, 2);
        assert_eq!(bytes, b"2\n");
    }
    #[test]
    fn output_failure_stays_fatal() {
        let a = Args::parse(["x"].map(Into::into)).unwrap();
        assert_eq!(
            run(&a, &mut &b"x\n"[..], &mut Fail).err().unwrap().kind(),
            io::ErrorKind::BrokenPipe
        );
    }
    #[test]
    fn mixed_options_preserve_final_list_choice_and_operands() {
        let a = Args::parse(
            [
                "-lH",
                "--files-without-match",
                "--no-filename",
                "--",
                "--label",
                "-n",
            ]
            .map(Into::into),
        )
        .unwrap();
        assert_eq!(a.patterns, [b"--label"]);
        assert_eq!(a.files, [std::path::PathBuf::from("-n")]);
        assert_eq!(a.show_filename, Some(false));
        assert_eq!(a.list, Some(crate::args::ListKind::WithoutMatches));
    }
    #[test]
    fn binary_safe_fixed_patterns_invert_the_union() {
        let a = Args {
            patterns: vec![b"\xff".to_vec(), b"ok".to_vec()],
            syntax: crate::args::Syntax::Fixed,
            invert_match: true,
            ..Args::default()
        };
        let mut bytes = Vec::new();
        let r = run(&a, &mut &b"\xff\nlooks ok\nnone\n"[..], &mut bytes).unwrap();
        assert_eq!(r.selected_count, 1);
        assert_eq!(bytes, b"none\n");
    }
    #[test]
    fn bsd_count_with_file_list_keeps_its_distinct_policy() {
        let a = Args::parse(["-Lc", "x"].map(Into::into)).unwrap();
        let g = SearchPlan::compile(&a, GrepFlavor::Gnu).unwrap();
        let b = SearchPlan::compile(&a, GrepFlavor::Bsd).unwrap();
        assert!(g.early_list && !g.prior_count);
        assert!(b.prior_count && !b.early_list);
    }
}
