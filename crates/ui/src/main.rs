//! Starts the app.

use std::process::ExitCode;

fn main() -> ExitCode {
    match raptor_ui::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}
