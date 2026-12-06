use crate::SearchOptions;
use std::{env, ffi::OsString, fmt::Display, os::unix::ffi::OsStrExt, path::PathBuf};

#[derive(Default)]
pub struct Args {
    pub pattern: OsString,
    pub files: Vec<PathBuf>,
    pub search_opts: SearchOptions,
}

impl Display for Args {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut file_strings: String = String::default();
        for path in self.files.clone() {
            if let Ok(p) = path.into_string() {
                file_strings.push('\t');
                file_strings.push_str(p.as_str());
                file_strings.push('\n');
            }
        }
        write!(
            f,
            "
Args:
    PATTERNS = {1},
    -F, --fixed-strings = {2},
    -n, --line-number = {3},
    -v, --invert-match = {4},
    -c, --count = {5},

Input files:
    {0}
",
            file_strings,
            self.pattern.to_str().unwrap(),
            self.search_opts.fixed_strings,
            self.search_opts.line_number,
            self.search_opts.invert_match,
            self.search_opts.count,
        )
    }
}

pub fn parse_args() -> Result<Args, String> {
    let mut args = Args::default();
    let mut accept_options = true;
    let mut operands = Vec::new();
    for arg in env::args_os().skip(1) {
        let arg_bytes = arg.as_bytes();
        if accept_options && arg_bytes == b"--" {
            accept_options = false;
        } else if accept_options && arg_bytes == b"--fixed-strings" {
            args.search_opts.fixed_strings = true;
        } else if accept_options && arg_bytes == b"--line-number" {
            args.search_opts.line_number = true;
        } else if accept_options && arg_bytes == b"--invert-match" {
            args.search_opts.invert_match = true;
        } else if accept_options && arg_bytes == b"--count" {
            args.search_opts.count = true;
        } else if accept_options && arg_bytes.starts_with(b"-") && arg_bytes.len() > 1 {
            for flag in &arg_bytes[1..] {
                match flag {
                    b'F' => args.search_opts.fixed_strings = true,
                    b'n' => args.search_opts.line_number = true,
                    b'v' => args.search_opts.invert_match = true,
                    b'c' => args.search_opts.count = true,
                    _ => return Err(format!("unsupported option '{}'", arg.to_string_lossy())),
                }
            }
        } else {
            operands.push(arg);
        }
    }
    let mut operands = operands.into_iter();
    args.pattern = operands.next().ok_or("expect PATTERN [FILE]")?;
    args.files = operands.map(PathBuf::from).collect();
    if args.files.is_empty() {
        args.files.push(PathBuf::from("-"));
    }
    if !args.search_opts.fixed_strings
        && args
            .pattern
            .as_bytes()
            .iter()
            .any(|b| b".[*^$\\".contains(b))
    {
        return Err("basic regular expressions are pending; use -F for literal text".into());
    }
    Ok(args)
}
