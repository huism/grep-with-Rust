use std::{
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, LineWriter, Write},
    os::unix::ffi::OsStrExt,
    path::Path,
    process::ExitCode,
};

mod args;

pub fn run() -> Result<ExitCode, String> {
    let args = args::parse_args()?;
    let mut found = false;
    let mut had_error = false;
    for path in &args.files {
        let (input, mut output) = match open_files(path) {
            Ok(fd) => fd,
            Err(message) => {
                eprintln!("rgrep: {message}");
                had_error = true;
                continue;
            }
        };
        found = match search(
            input,
            &mut output,
            args.pattern.as_bytes(),
            &args.search_opts,
        ) {
            Ok(found) => found,
            Err(message) => {
                eprintln!("rgrep: {}: {message}", path.to_string_lossy());
                had_error = true;
                continue;
            }
        };
        if let Err(message) = output.flush() {
            eprintln!("rgrep: {}: {message}", path.to_string_lossy());
            had_error = true;
        }
    }

    Ok(if had_error {
        ExitCode::from(2)
    } else if found {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

type Input = Box<dyn BufRead>;
type Output = Box<dyn Write>;

fn open_files(path: &Path) -> Result<(Input, Output), String> {
    if path == Path::new("-") {
        Ok((
            Box::new(io::stdin().lock()),
            Box::new(LineWriter::new(io::stdout().lock())),
        ))
    } else {
        let fd = File::open(path).map_err(|err| {
            let message = err.to_string();
            let reason = message.split(" (os error ").next().unwrap_or(&message);
            format!("{}: {reason}", path.display())
        })?;
        Ok((
            Box::new(BufReader::new(fd)),
            Box::new(BufWriter::new(io::stdout().lock())),
        ))
    }
}

#[derive(Default)]
struct SearchOptions {
    line_number: bool,
    fixed_strings: bool,
    invert_match: bool,
    count: bool,
}

fn search(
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
        writeln!(output, "{selected_count}")?;
    }
    Ok(if search_opts.count {
        selected_count > 0
    } else {
        found
    })
}
