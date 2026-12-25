//! `raptor-cli run`

use std::cell::RefCell;

use raptor_app::{
    Command, CopyFormat, End, EventKind, Limits, ProfileId, Refusal, ResultHandle, RunPart,
    ServiceError, StopReason, TabId,
};

use crate::{Problem, connect};

struct Options {
    profile: Option<String>,
    uri: Option<String>,
    schema: Option<String>,
    limits: Limits,
    sql: Option<String>,
}

fn read(mut arguments: impl Iterator<Item = String>) -> Result<Options, Problem> {
    let limits = Limits::default();
    let mut options = Options { profile: None, uri: None, schema: None, limits, sql: None };
    while let Some(argument) = arguments.next() {
        let mut value =
            || arguments.next().ok_or(Problem::Usage(format!("`{argument}` needs a value.")));
        match argument.as_str() {
            "--profile" => options.profile = Some(value()?),
            "--uri" => options.uri = Some(value()?),
            "--schema" => options.schema = Some(value()?),
            "--no-limit" => options.limits.rows = None,
            "--limit" => {
                let rows = value()?.parse();
                options.limits.rows =
                    Some(rows.map_err(|_| Problem::Usage("`--limit` needs a number.".into()))?);
            }
            other if other.starts_with("--") && !other.contains(char::is_whitespace) => {
                return Err(Problem::Usage(format!("There is no option `{other}`.")));
            }
            _ if options.sql.is_none() => options.sql = Some(argument),
            _ => return Err(Problem::Usage("Give the SQL as one quoted argument.".into())),
        }
    }
    Ok(options)
}

pub fn run(arguments: impl Iterator<Item = String>, folder: Option<String>) -> Result<(), Problem> {
    let options = read(arguments)?;
    let text = options.sql.ok_or_else(|| Problem::Usage("The SQL is missing.".into()))?;
    let service = connect::service(folder)?;
    let profile = match (options.profile, options.uri) {
        (Some(name), None) => connect::saved(&service, &name)?,
        (None, Some(uri)) => connect::from_uri(&service, &uri)?,
        _ => return Err(Problem::Usage("Choose one of --profile and --uri.".into())),
    };
    let tab = TabId(1);
    let mut approved = Vec::new();
    loop {
        // Printed once a statement has ended, in order.
        let results = RefCell::new(Vec::<(ResultHandle, End)>::new());
        let command = Command::Run {
            tab,
            profile: ProfileId(profile.id.clone()),
            current_schema: options.schema.clone(),
            text: text.clone(),
            part: RunPart::All,
            approved: approved.clone(),
        };
        let mut failed = None;
        let ended = connect::attempt(&service, command, options.limits, |event| match event {
            EventKind::ResultEnded { result, end } => results.borrow_mut().push((result, end)),
            EventKind::StatementFinished { summary, .. } => {
                let shown = std::mem::take(&mut *results.borrow_mut());
                if shown.is_empty() {
                    eprintln!("{} rows changed.", summary.affected_rows);
                }
                failed = failed.take().or(print(&service, &shown).err());
                for warning in summary.warnings {
                    eprintln!("Warning {}: {}", warning.code, warning.message);
                }
            }
            _ => {}
        })?;
        // What came before the error.
        print(&service, &results.take())?;
        if let Some(problem) = failed {
            return Err(problem);
        }
        match ended {
            Ok(()) => break,
            Err(ServiceError::Refused(Refusal::NeedsConfirmation { spans })) => {
                let found: Vec<_> =
                    spans.iter().map(|span| text[span.range()].to_owned()).collect();
                eprintln!("This changes every row of the table:\n{}", found.join("\n"));
                eprint!("Type `yes` to run it: ");
                if connect::read_line().ok().is_none_or(|answer| answer.trim() != "yes") {
                    return Err(Problem::Failed("Nothing was run.".into()));
                }
                approved = found;
            }
            Err(error) => return Err(Problem::Failed(error.to_string())),
        }
    }
    connect::perform(&service, Command::CloseSession { tab }, |_| {})
}

fn print(
    service: &dyn raptor_app::Service,
    results: &[(ResultHandle, End)],
) -> Result<(), Problem> {
    for (result, end) in results {
        let format = CopyFormat::Csv;
        let copy = Command::CopyResult { result: *result, selection: None, format, names: true };
        connect::perform(service, copy, |event| {
            if let EventKind::Copied(text) = event {
                print!("{text}");
            }
        })?;
        match end {
            End::Done(StopReason::Complete) => {}
            End::Done(StopReason::RowLimit) => eprintln!("There are more rows."),
            _ => eprintln!("The result is incomplete."),
        }
        connect::perform(service, Command::CloseResult { result: *result }, |_| {})?;
    }
    Ok(())
}
