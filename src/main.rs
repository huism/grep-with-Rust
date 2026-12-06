use std::process::ExitCode;

fn main() -> ExitCode {
    match rgrep::run() {
        Ok(status) => status,
        Err(message) => {
            eprintln!("rgrep: {message}");
            ExitCode::from(2)
        }
    }
}
