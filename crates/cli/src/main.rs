//! Command-line front end. A thin binary that depends only on `raptor-app`.

use std::process::ExitCode;

use raptor_app::PRODUCT_NAME;

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        None | Some("-h" | "--help") => {
            println!("{PRODUCT_NAME} command-line tool\n\nUsage: raptor-cli [--help | --version]");
            ExitCode::SUCCESS
        }
        Some("-V" | "--version") => {
            println!("{PRODUCT_NAME} {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some(_) => {
            eprintln!("Unknown argument. Run with --help to see what is available.");
            ExitCode::from(2)
        }
    }
}
