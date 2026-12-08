use std::process::ExitCode;

fn main() -> ExitCode {
    // Unix filters terminate by signal when the consumer closes its pipe.
    // SAFETY: at CLI startup, install the system default (no Rust handler).
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
        libc::setlocale(libc::LC_ALL, c"".as_ptr());
    }
    rgrep::run_cli()
}
