use std::{
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, LineWriter, Write},
    os::unix::ffi::OsStrExt,
    path::Path,
    process::ExitCode,
};

mod args;
mod flavor;
mod searcher;

pub fn run() -> Result<ExitCode, String> {
    let args = args::parse_args()?;
    let mut ret = false;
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
        let search_opts = searcher::SearchOptions::from(&args).set_filename(path);
        let found =
            match searcher::search(input, &mut output, args.pattern.as_bytes(), &search_opts) {
                Ok(found) => found,
                Err(message) => {
                    eprintln!("rgrep: {}: {message}", path.to_string_lossy());
                    had_error = true;
                    continue;
                }
            };
        // 多文件，有匹配成功即是SUCCESS
        ret = ret || found;
        if let Err(message) = output.flush() {
            eprintln!("rgrep: {}: {message}", path.to_string_lossy());
            had_error = true;
        }
    }

    Ok(if had_error {
        ExitCode::from(2)
    } else if ret {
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
