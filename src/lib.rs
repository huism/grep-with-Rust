use std::{
    ffi::OsStr,
    io::{self, BufWriter, Seek, SeekFrom, Write},
    os::unix::ffi::OsStrExt,
    process::ExitCode,
};
mod args;
mod color;
mod flavor;
mod input;
mod matcher;
mod output;
mod plan;
mod regex_engine;
mod searcher;
mod selection;
mod walk;
use args::Args;
use input::Input;
use plan::{OutputMode, SearchPlan};

fn invocation_name() -> &'static OsStr {
    static NAME: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        std::env::args_os()
            .next()
            .and_then(|p| std::path::Path::new(&p).file_name().map(OsStr::to_owned))
            .unwrap_or_else(|| "rgrep".into())
    })
}

pub fn run_cli() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(message) => {
            diagnostic(message.as_bytes());
            ExitCode::from(2)
        }
    }
}

pub fn run() -> Result<ExitCode, String> {
    let args = match Args::parse(std::env::args_os().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            if e.raw {
                let _ = io::stderr()
                    .lock()
                    .write_all(&[e.message.as_slice(), b"\n"].concat());
            } else {
                diagnostic(&e.message)
            }
            return Ok(ExitCode::from(e.status));
        }
    };
    let mut stdout = io::stdout().lock();
    if args.version {
        writeln!(
            stdout,
            "rgrep {} (PCRE2 {})",
            env!("CARGO_PKG_VERSION"),
            regex_engine::pcre_version()
        )
        .map_err(write_error)?;
        return Ok(ExitCode::SUCCESS);
    }
    if args.help {
        stdout
            .write_all(
                include_str!("help.txt")
                    .replacen("rgrep", &invocation_name().to_string_lossy(), 1)
                    .as_bytes(),
            )
            .map_err(write_error)?;
        return Ok(ExitCode::SUCCESS);
    }
    if args.limit == Some(0) && (args.quiet || args.list != Some(args::ListKind::WithoutMatches)) {
        return Ok(ExitCode::from(1));
    }
    let plan = SearchPlan::compile(&args, flavor::GrepFlavor::current())?;
    if plan.skip_inputs() {
        return Ok(ExitCode::from(1));
    }
    let theme = color::Theme::from_env(&args);
    let dest = if plan.mode == OutputMode::Lines && args.limit != Some(1) {
        input::regular_file_metadata(&stdout).map_err(write_error)?
    } else {
        None
    };
    let mut found = false;
    let mut failed = false;
    let mut group = false;
    for e in walk::Walk::new(&args) {
        let (source, auto_prefix) = match &e {
            walk::Entry::Stdin(p) => (Input::stdin(args.label.as_deref()), *p),
            walk::Entry::File(path, p) => (Input::File(path), *p),
            walk::Entry::Error(path, e) => {
                if !args.no_messages {
                    input_error(path.as_os_str(), &reason(e))
                }
                failed = true;
                continue;
            }
            walk::Entry::Cycle(path) => {
                if !args.no_messages {
                    input_error(path.as_os_str(), "warning: recursive directory loop")
                }
                continue;
            }
        };
        let name = source.name();
        let mut reader = match source.open(dest.as_ref()) {
            Ok(r) => r,
            Err(e) => {
                if !args.no_messages {
                    input_error(name, &reason(&e))
                }
                failed = true;
                continue;
            }
        };
        let md = reader.get_ref().metadata().map_err(|e| reason(&e))?;
        let start = if matches!(source, Input::Stdin(_)) && args.limit.is_some() && md.is_file() {
            Some(reader.stream_position().map_err(|e| reason(&e))?)
        } else {
            None
        };
        let width = if !args.tab {
            0
        } else if md.is_file() {
            md.len().max(1).ilog10() as usize + 1
        } else {
            19
        };
        let mut out = BufWriter::new(&mut stdout);
        let mut writer = output::Output {
            w: &mut out,
            plan: &plan,
            theme: theme.as_ref(),
            name: name.as_bytes(),
            show: args.show_filename.unwrap_or(auto_prefix),
            width,
            encoding_error: false,
        };
        let result = searcher::scan(&mut reader, &mut writer, &mut group).map_err(write_error)?;
        if let Some(e) = result.read_error {
            if !args.no_messages {
                input_error(name, &reason(&e))
            }
            failed = true
        }
        if result.binary {
            input_error(name, "binary file matches")
        }
        if let (Some(start), Some(end)) = (start, result.resume)
            && !args.quiet
            && args.list.is_none()
        {
            reader
                .seek(SeekFrom::Start(start + end))
                .map_err(|e| reason(&e))?;
        }
        if result.selected_count > 0 {
            if args.quiet {
                return Ok(ExitCode::SUCCESS);
            }
            found = true
        }
        out.flush().map_err(write_error)?;
    }
    Ok(if failed {
        ExitCode::from(2)
    } else if found {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}
pub(crate) fn diagnostic(s: &[u8]) {
    let mut w = io::stderr().lock();
    let _ = w
        .write_all(invocation_name().as_bytes())
        .and_then(|()| w.write_all(b": "))
        .and_then(|()| w.write_all(s))
        .and_then(|()| w.write_all(b"\n"));
}
fn input_error(name: &OsStr, s: &str) {
    let mut m = name.as_bytes().to_vec();
    m.extend(b": ");
    m.extend(s.as_bytes());
    diagnostic(&m)
}
fn reason(e: &io::Error) -> String {
    let s = e.to_string();
    s.split(" (os error ").next().unwrap_or(&s).to_owned()
}
fn write_error(e: io::Error) -> String {
    if let Some(err) = e
        .get_ref()
        .and_then(|v| v.downcast_ref::<regex_engine::MatchError>())
    {
        return err.to_string();
    }
    format!("write error: {}", reason(&e))
}
