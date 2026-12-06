use std::{env, ffi::OsString, fmt::Display, os::unix::ffi::OsStrExt, path::PathBuf};

#[derive(Default)]
pub struct Args {
    pub pattern: OsString,
    pub files: Vec<PathBuf>,

    pub line_number: bool,
    pub fixed_strings: bool,
    pub invert_match: bool,
    pub count: bool,
    pub show_filename: Option<bool>,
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
    -H, --with-filename = {6},
    -h, --no-filename = {7},

Input files:
    {0}
",
            file_strings,
            self.pattern.to_str().unwrap(),
            self.fixed_strings,
            self.line_number,
            self.invert_match,
            self.count,
            self.show_filename.unwrap_or(self.files.len() > 1),
            self.show_filename.unwrap_or(self.files.len() < 2),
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
            args.fixed_strings = true;
        } else if accept_options && arg_bytes == b"--line-number" {
            args.line_number = true;
        } else if accept_options && arg_bytes == b"--invert-match" {
            args.invert_match = true;
        } else if accept_options && arg_bytes == b"--count" {
            args.count = true;
        } else if accept_options && arg_bytes == b"--with-filename" {
            args.show_filename = Some(true);
        } else if accept_options && arg_bytes == b"--no-filename" {
            args.show_filename = Some(false);
        } else if accept_options && arg_bytes.starts_with(b"-") && arg_bytes.len() > 1 {
            for flag in &arg_bytes[1..] {
                match flag {
                    b'F' => args.fixed_strings = true,
                    b'n' => args.line_number = true,
                    b'v' => args.invert_match = true,
                    b'c' => args.count = true,
                    b'H' => args.show_filename = Some(true),
                    b'h' => args.show_filename = Some(false),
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
    if !args.fixed_strings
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
