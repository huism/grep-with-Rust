use std::{
    ffi::OsStr,
    io::{self, BufRead, BufWriter, Write},
    os::unix::ffi::OsStrExt,
    process::ExitCode,
};

mod args;
mod flavor;
mod input;
mod matcher;
mod output;
mod plan;
mod searcher;

use args::Args;
use flavor::GrepFlavor;
use input::Input;
use output::OutputMode;
use plan::SearchPlan;

pub fn run() -> Result<ExitCode, String> {
    let args = Args::parse(std::env::args_os().skip(1))?;
    let plan = SearchPlan::compile(&args, GrepFlavor::current())?;
    if plan.skip_inputs {
        return Ok(ExitCode::from(1));
    }

    let mut stdout = io::stdout().lock();
    let destination = if matches!(plan.output.mode, OutputMode::Lines { .. }) {
        input::regular_file_metadata(&stdout).map_err(write_error)?
    } else {
        None
    };
    let mut selected = false;
    let mut had_error = false;
    for path in &args.files {
        let source = Input::new(path, args.label.as_deref());
        let name = source.name();
        let reader = match source.open(destination.as_ref()) {
            Ok(reader) => reader,
            Err(err) => {
                if !args.no_messages {
                    input_error(name, &reason(&err));
                }
                had_error = true;
                continue;
            }
        };
        let mut buffered;
        let out: &mut dyn Write = match source {
            Input::Stdin(_) => &mut stdout,
            Input::File(_) => {
                buffered = BufWriter::new(&mut stdout);
                &mut buffered
            }
        };
        let result = search_input(&plan, reader, &mut *out, name).map_err(write_error)?;
        if let Some(err) = result.read_error {
            if !args.no_messages {
                input_error(name, &reason(&err));
            }
            had_error = true;
        }
        if args.quiet && result.selected_count > 0 {
            return Ok(ExitCode::SUCCESS);
        }
        selected |= result.selected_count > 0;
        out.flush().map_err(write_error)?;
    }
    Ok(if had_error {
        ExitCode::from(2)
    } else if selected {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

fn search_input(
    plan: &SearchPlan<'_>,
    reader: impl BufRead,
    mut out: impl Write,
    name: &OsStr,
) -> io::Result<searcher::SearchResult> {
    let name = name.as_bytes();
    let result = searcher::scan(reader, &plan.matcher, plan.scan, |n, line| {
        plan.output.selected_line(&mut out, name, n, line)
    })?;
    plan.output
        .finish_input(&mut out, name, result.selected_count)?;
    Ok(result)
}

fn reason(error: &io::Error) -> String {
    let msg = error.to_string();
    msg.split(" (os error ").next().unwrap_or(&msg).to_owned()
}
fn write_error(error: io::Error) -> String {
    format!("write error: {}", reason(&error))
}

fn input_error(name: &OsStr, message: &str) {
    let mut stderr = io::stderr().lock();
    let _ = stderr
        .write_all(b"rgrep: ")
        .and_then(|()| stderr.write_all(name.as_bytes()))
        .and_then(|()| writeln!(stderr, ": {message}"));
}
