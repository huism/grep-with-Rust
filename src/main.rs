use std::{
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, Write},
    os::unix::ffi::OsStrExt,
    path::Path,
    process::ExitCode,
};

mod args;

fn main() -> ExitCode {
    match run() {
        Ok(status) => status,
        Err(message) => {
            eprintln!("rgrep: {message}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let args = args::parse_args()?;
    let mut found = false;
    let mut had_error = false;
    let mut output = BufWriter::new(io::stdout().lock());
    for path in &args.files {
        let input: Box<dyn BufRead> = match open_file(path) {
            Ok(fd) => fd,
            Err(message) => {
                eprintln!("rgrep: {message}");
                had_error = true;
                continue;
            }
        };
        found = match rgrep::search(input, &mut output, args.pattern.as_bytes()) {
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

fn open_file(path: &Path) -> Result<Box<dyn BufRead>, String> {
    if path == Path::new("-") {
        Ok(Box::new(io::stdin().lock()))
    } else {
        let fd = File::open(path).map_err(|err| {
            let message = err.to_string();
            let reason = message.split(" (os error ").next().unwrap_or(&message);
            format!("{}: {reason}", path.display())
        })?;
        Ok(Box::new(BufReader::new(fd)))
    }
}
