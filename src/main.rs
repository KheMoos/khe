use std::process::ExitCode;

fn main() -> ExitCode {
    match khe::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("khe: {e}");
            ExitCode::FAILURE
        }
    }
}
