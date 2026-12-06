use std::{
    ffi::OsString,
    io::{self, BufRead, Write},
    path::Path,
};

use crate::args;

pub fn search(
    mut input: impl BufRead,
    mut output: impl Write,
    pattern: &[u8],
    search_opts: &SearchOptions,
) -> io::Result<bool> {
    let patterns: Vec<&[u8]> = pattern.split(|&byte| byte == b'\n').collect();
    let mut found = false;
    let mut line = Vec::new();
    let mut line_number = 0_u64;
    let mut selected_count = 0_u64;
    loop {
        line.clear();
        if input.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        line_number += 1;
        let text = line.strip_suffix(b"\n").unwrap_or(&line);
        let selected = patterns
            .iter()
            .any(|p| p.is_empty() || text.windows(p.len()).any(|window| window == *p));

        let selected = selected != search_opts.invert_match;
        match search_opts.count {
            true if selected => {
                selected_count += 1;
            }
            false if selected => {
                if let Some(filename) = &search_opts.show_filename {
                    write!(output, "{filename}:")?;
                }
                if search_opts.line_number {
                    write!(output, "{line_number}:")?;
                }
                output.write_all(text)?;
                output.write_all(b"\n")?;
                found = true;
            }
            _ => {}
        };
    }
    if search_opts.count {
        if let Some(filename) = &search_opts.show_filename {
            write!(output, "{filename}:")?;
        }
        writeln!(output, "{selected_count}")?;
    }
    Ok(if search_opts.count {
        selected_count > 0
    } else {
        found
    })
}

#[derive(Default)]
#[allow(dead_code)]
pub struct SearchOptions {
    line_number: bool,
    fixed_strings: bool,
    invert_match: bool,
    count: bool,
    show_filename: Option<String>,
    label: Option<OsString>,
}
#[allow(dead_code)]
impl SearchOptions {
    pub fn new() -> SearchOptions {
        SearchOptions::default()
    }

    pub fn show_filename(mut self, args: &args::Args, path: &Path) -> Self {
        if args.show_filename == Some(true)
            || (args.show_filename.is_none() && args.files.len() > 1)
        {
            self.show_filename = match path == Path::new("-") {
                true => {
                    if let Some(label) = &self.label {
                        Some(label.clone().as_os_str().to_string_lossy().to_string())
                    } else {
                        Some("(standard input)".to_string())
                    }
                }
                false => Some(path.as_os_str().to_string_lossy().to_string()),
            };
        }
        self
    }
}

impl From<&args::Args> for SearchOptions {
    fn from(args: &args::Args) -> Self {
        SearchOptions {
            fixed_strings: args.fixed_strings,
            line_number: args.line_number,
            invert_match: args.invert_match,
            count: args.count,
            show_filename: None,
            label: args.label.clone(),
        }
    }
}
