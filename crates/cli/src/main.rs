//! Command-line front end. A thin binary that depends only on `raptor-app`.

mod complete;
mod connect;
mod plan;
mod run;

use std::process::ExitCode;

use raptor_app::PRODUCT_NAME;

const USAGE: &str = "\
Usage: raptor-cli <command>

Commands:
  complete SOURCE [--schema NAME] [--json] SQL
      Prints suggestions for SQL, where `|` marks the cursor. SOURCE is one of:
        --profile NAME    a saved profile, by name or id
        --uri URI         a server, such as jdbc:mysql://db.example.com/shop
                          or postgresql://db.example.com/shop
        --catalog NAME    a sample catalog, `shop` or `large`
      Passwords that are not saved are asked for, never taken from arguments.
  define SOURCE [--schema NAME] [--json] SQL
      Prints what the name at the `|` stands for: a table, column or routine, or
      the line and column where the SQL introduces it. SOURCE is as for `complete`.
  run (--profile NAME | --uri URI) [--schema NAME] [--limit ROWS | --no-limit]
      [--value NAME=TEXT | --number NAME=NUMBER | --null NAME]...
      [--format csv|tsv|json|markdown|insert] [--no-names] SQL
      Runs statements until one fails, and prints their rows, as CSV unless told
      otherwise. --no-names leaves out the line with the names in CSV and TSV.
      Shows at most 500 rows of each unless told otherwise. Asks before it
      changes every row of a table.
      SQL can hold placeholders: `:name`, and `?` in MySQL or `$1` in PostgreSQL.
      Each needs a value. NAME is without the `:`, or the number of the `$1` or
      `?`. Other programs can see arguments, and the shell and the query history
      keep them, so never give a password or another secret as a value.
  explain (--profile NAME | --uri URI) [--schema NAME] [--run] [--text]
      [--value NAME=TEXT | --number NAME=NUMBER | --null NAME]... SQL
      Prints the server's plan for one statement, without running it. With
      --run, the statement really runs, and each step is measured. With --text,
      prints the server's own answer. Other options are as for `run`. Asks
      before the server may run a function that Raptor does not know.
  profiles [--json]
      Lists the saved profiles.

Options:
  --folder PATH    Keeps files in PATH and passwords nowhere (first argument)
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
    let mut arguments = std::env::args().skip(1).peekable();
    let mut folder = None;
    if arguments.next_if(|a| a == "--folder").is_some() {
        folder = arguments.next();
        if folder.is_none() {
            eprintln!("`--folder` needs a path.");
            return ExitCode::from(2);
        }
    }
    let result = match arguments.next().as_deref() {
        None | Some("-h" | "--help") => {
            println!("{PRODUCT_NAME} command-line tool\n\n{USAGE}");
            Ok(())
        }
        Some("-V" | "--version") => {
            println!("{PRODUCT_NAME} {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("complete") => complete::run(arguments, folder, false),
        Some("define") => complete::run(arguments, folder, true),
        Some("run") => run::run(arguments, folder, false),
        Some("explain") => run::run(arguments, folder, true),
        Some("profiles") => connect::list(arguments, folder),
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
