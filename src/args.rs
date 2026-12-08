use std::{
    ffi::{OsStr, OsString},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKind {
    WithMatches,
    WithoutMatches,
}

#[derive(Default)]
pub struct Args {
    pub pattern: OsString,
    pub files: Vec<PathBuf>,
    pub line_number: bool,
    pub fixed_strings: bool,
    pub invert_match: bool,
    pub count: bool,
    pub quiet: bool,
    pub no_messages: bool,
    pub show_filename: Option<bool>,
    pub label: Option<OsString>,
    pub list: Option<ListKind>,
}

impl Args {
    /// Parse operands and options in command-line order, excluding argv[0].
    pub fn parse(argv: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut args = Self::default();
        let mut accept_options = true;
        let mut operands = Vec::new();
        let mut iter = argv.into_iter();
        while let Some(arg) = iter.next() {
            let bytes = arg.as_bytes();
            if !accept_options || bytes == b"-" || !bytes.starts_with(b"-") {
                operands.push(arg);
            } else if bytes == b"--" {
                accept_options = false;
            } else if bytes == b"--label" {
                args.label = Some(iter.next().ok_or("option '--label' requires an argument")?);
            } else if let Some(label) = bytes.strip_prefix(b"--label=") {
                args.label = Some(OsStr::from_bytes(label).into());
            } else {
                let flags: &[u8] = match bytes {
                    b"--fixed-strings" => b"F",
                    b"--line-number" => b"n",
                    b"--invert-match" => b"v",
                    b"--quiet" | b"--silent" => b"q",
                    b"--no-messages" => b"s",
                    b"--count" => b"c",
                    b"--with-filename" => b"H",
                    b"--no-filename" => b"h",
                    b"--files-with-matches" => b"l",
                    b"--files-without-match" => b"L",
                    _ => &bytes[1..],
                };
                for flag in flags {
                    match flag {
                        b'F' => args.fixed_strings = true,
                        b'n' => args.line_number = true,
                        b'v' => args.invert_match = true,
                        b'q' => args.quiet = true,
                        b's' => args.no_messages = true,
                        b'c' => args.count = true,
                        b'H' => args.show_filename = Some(true),
                        b'h' => args.show_filename = Some(false),
                        b'l' => args.list = Some(ListKind::WithMatches),
                        b'L' => args.list = Some(ListKind::WithoutMatches),
                        _ => return Err(format!("unsupported option '{}'", arg.to_string_lossy())),
                    }
                }
            }
        }
        let mut operands = operands.into_iter();
        args.pattern = operands.next().ok_or("expect PATTERN [FILE]")?;
        args.files = operands.map(PathBuf::from).collect();
        if args.files.is_empty() {
            args.files.push("-".into());
        }
        Ok(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn option_order_and_literal_operands_are_preserved() {
        let args = Args::parse(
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
        assert_eq!(args.list, Some(ListKind::WithoutMatches));
        assert_eq!(args.show_filename, Some(false));
        assert_eq!(args.pattern, "--label");
        assert_eq!(args.files, [PathBuf::from("-n")]);
    }
}
