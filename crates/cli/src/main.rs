//! Command-line front end. A thin binary that depends only on `raptor-app`.

mod complete;

use std::process::ExitCode;

use raptor_app::PRODUCT_NAME;

const USAGE: &str = "\
Usage: raptor-cli <command>

Commands:
  complete --catalog NAME [--schema NAME] [--json] SQL
      Prints suggestions for SQL, where `|` marks the cursor. The sample
      catalogs are `shop` and `large`.

Options:
  -h, --help       Prints this text
  -V, --version    Prints the version";

/// Why the tool stops. The text goes to the person who called it.
enum Problem {
    /// The command line makes no sense.
    Usage(String),
    /// The work failed.
    Failed(String),
}

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let result = match arguments.next().as_deref() {
        None | Some("-h" | "--help") => {
            println!("{PRODUCT_NAME} command-line tool\n\n{USAGE}");
            Ok(())
        }
        Some("-V" | "--version") => {
            println!("{PRODUCT_NAME} {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("complete") => complete::run(arguments),
        Some(other) => Err(Problem::Usage(format!("There is no command `{other}`."))),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(Problem::Usage(text)) => {
            eprintln!("{text} Run with --help to see what is available.");
            ExitCode::from(2)
        }
        Err(Problem::Failed(text)) => {
            eprintln!("{text}");
            ExitCode::FAILURE
        }
    }
}
