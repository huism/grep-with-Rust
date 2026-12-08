use std::{
    io::{self, Write},
    process::ExitCode,
};

fn main() -> ExitCode {
    // Unix filters terminate by signal when the consumer closes its pipe.
    // SAFETY: at CLI startup, install the system default (no Rust handler).
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
        libc::setlocale(libc::LC_ALL, c"".as_ptr());
    }
    match rgrep::run() {
        Ok(status) => status,
        Err(message) => {
            let _ = writeln!(io::stderr().lock(), "rgrep: {message}");
            ExitCode::from(2)
        }
    }
}
