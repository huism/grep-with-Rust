use std::{
    ffi::OsString,
    io::{self, BufRead, Write},
    path::Path,
};

use crate::{args, flavor::GrepFlavor};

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
        if selected {
            found = true;

            if search_opts.count {
                selected_count += 1;
            }
            if search_opts.files_with_matches {
                break;
            }
            if search_opts.files_without_matches {
                continue;
            }
            if search_opts.count {
                continue;
            }
            if search_opts.show_filename() {
                write!(output, "{}:", search_opts.get_filename())?;
            }
            if search_opts.line_number {
                write!(output, "{line_number}:")?;
            }
            output.write_all(text)?;
            output.write_all(b"\n")?;
        }
    }
    if search_opts.show_count() {
        if search_opts.show_filename() {
            write!(output, "{}:", search_opts.get_filename())?;
        }
        writeln!(output, "{selected_count}")?;
    }

    if (search_opts.files_with_matches && found) || (search_opts.files_without_matches && !found) {
        writeln!(output, "{}", search_opts.get_filename())?;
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
    filename: Option<String>,
    files_count: usize,

    line_number: bool,
    fixed_strings: bool,
    invert_match: bool,
    count: bool,
    show_filename: Option<bool>,
    label: Option<OsString>,
    files_with_matches: bool,
    files_without_matches: bool,
}
#[allow(dead_code)]
impl SearchOptions {
    pub fn new() -> SearchOptions {
        SearchOptions::default()
    }

    pub fn set_filename(mut self, path: &Path) -> Self {
        self.filename = match path == Path::new("-") {
            true => {
                if let Some(label) = &self.label {
                    Some(label.clone().as_os_str().to_string_lossy().to_string())
                } else {
                    Some("(standard input)".to_string())
                }
            }
            false => Some(path.as_os_str().to_string_lossy().to_string()),
        };
        self
    }

    fn get_filename(&self) -> &str {
        match &self.filename {
            Some(filename) => filename,
            None => {
                eprintln!("Not parse filename");
                ""
            }
        }
    }
    fn show_filename(&self) -> bool {
        self.show_filename == Some(true) || (self.show_filename.is_none() && self.files_count > 1)
    }
    fn show_count(&self) -> bool {
        match GrepFlavor::current() {
            GrepFlavor::Bsd => self.count,
            GrepFlavor::Gnu => {
                self.count && !self.files_with_matches && !self.files_without_matches
            }
        }
    }
}

impl From<&args::Args> for SearchOptions {
    fn from(args: &args::Args) -> Self {
        SearchOptions {
            filename: None,
            files_count: args.files.len(),

            fixed_strings: args.fixed_strings,
            line_number: args.line_number,
            invert_match: args.invert_match,
            count: args.count,
            show_filename: args.show_filename,
            label: args.label.clone(),
            files_with_matches: args.files_with_matches,
            files_without_matches: args.files_without_match,
        }
    }
}
