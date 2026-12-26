//! `raptor-cli run` and `raptor-cli explain`

use std::cell::RefCell;

use raptor_app::{
    Command, CopyFormat, End, EventKind, Limits, Literal, NeededValue, ProfileId, Refusal,
    ResultHandle, RunPart, ServiceError, StopReason, TabId,
};

use crate::{Problem, connect, plan};

struct Options {
    profile: Option<String>,
    uri: Option<String>,
    schema: Option<String>,
    limits: Limits,
    /// By the names of the placeholders without `:`, `$` or `?`.
    values: Vec<(String, Literal)>,
    sql: Option<String>,
    /// How to print rows, and whether CSV and TSV begin with the names.
    format: CopyFormat,
    names: bool,
    /// Really run the statement that is explained.
    measured: bool,
    /// Print the server's own answer.
    text: bool,
}

fn read(mut arguments: impl Iterator<Item = String>, explains: bool) -> Result<Options, Problem> {
    let limits = Limits::default();
    let mut options = Options {
        profile: None,
        uri: None,
        schema: None,
        limits,
        values: Vec::new(),
        sql: None,
        format: CopyFormat::Csv,
        names: true,
        measured: false,
        text: false,
    };
    while let Some(argument) = arguments.next() {
        let mut value =
            || arguments.next().ok_or(Problem::Usage(format!("`{argument}` needs a value.")));
        match argument.as_str() {
            "--profile" => options.profile = Some(value()?),
            "--uri" => options.uri = Some(value()?),
            "--schema" => options.schema = Some(value()?),
            "--value" => {
                let (name, text) = pair(&value()?, "--value")?;
                options.values.push((name, Literal::Text(text)));
            }
            "--number" => {
                let (name, number) = pair(&value()?, "--number")?;
                options.values.push((name, Literal::Number(number)));
            }
            "--null" => options.values.push((value()?, Literal::Null)),
            "--run" if explains => options.measured = true,
            "--text" if explains => options.text = true,
            "--no-names" if !explains => options.names = false,
            "--format" if !explains => {
                options.format = match value()?.as_str() {
                    "csv" => CopyFormat::Csv,
                    "tsv" => CopyFormat::Tabs,
                    "json" => CopyFormat::Json,
                    "markdown" => CopyFormat::Markdown,
                    "insert" => CopyFormat::Insert,
                    _ => {
                        let text = "`--format` is one of csv, tsv, json, markdown and insert.";
                        return Err(Problem::Usage(text.into()));
                    }
                };
            }
            "--no-limit" if !explains => options.limits.rows = None,
            "--limit" if !explains => {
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

/// Reads `NAME=VALUE`. Never repeats the value.
fn pair(argument: &str, option: &str) -> Result<(String, String), Problem> {
    let found = argument.split_once('=').filter(|(name, _)| !name.is_empty());
    let (name, value) =
        found.ok_or_else(|| Problem::Usage(format!("`{option}` needs NAME=VALUE.")))?;
    Ok((name.to_owned(), value.to_owned()))
}

/// Finds the value for each placeholder. Every one must be given, and no other.
fn fit(
    given: &[(String, Literal)],
    needed: &[NeededValue],
) -> Result<Vec<(String, Literal)>, Problem> {
    let is_for = |name: &str, needed: &NeededValue| needed.name.get(1..) == Some(name);
    for (at, (name, _)) in given.iter().enumerate() {
        if !needed.iter().any(|needed| is_for(name, needed)) {
            return Err(Problem::Usage(format!("The SQL has no placeholder `{name}`.")));
        }
        if given[..at].iter().any(|(other, _)| other == name) {
            return Err(Problem::Usage(format!("There are two values for `{name}`.")));
        }
    }
    let values = needed.iter().map(|needed| {
        let value = given.iter().find(|(name, _)| is_for(name, needed));
        value.map(|(_, value)| (needed.name.clone(), value.clone())).ok_or(&*needed.name)
    });
    let missing: Vec<_> = values.clone().filter_map(Result::err).collect();
    if !missing.is_empty() {
        let missing = missing.join(", ");
        return Err(Problem::Usage(format!(
            "Values are missing for {missing}. Give them with --value, --number or --null."
        )));
    }
    Ok(values.filter_map(Result::ok).collect())
}

/// Runs statements, or prints the plan of one.
pub fn run(
    arguments: impl Iterator<Item = String>,
    folder: Option<String>,
    explains: bool,
) -> Result<(), Problem> {
    let options = read(arguments, explains)?;
    let text = options.sql.ok_or_else(|| Problem::Usage("The SQL is missing.".into()))?;
    let service = connect::service(folder)?;
    let profile = match (options.profile, options.uri) {
        (Some(name), None) => connect::saved(&service, &name)?,
        (None, Some(uri)) => connect::from_uri(&service, &uri)?,
        _ => return Err(Problem::Usage("Choose one of --profile and --uri.".into())),
    };
    let (tab, format) = (TabId(1), (options.format, options.names));
    let mut approved = Vec::new();
    let mut values = Vec::new();
    loop {
        // Printed once a statement has ended, in order.
        let results = RefCell::new(Vec::<(ResultHandle, End)>::new());
        let (profile, current_schema) = (ProfileId(profile.id.clone()), options.schema.clone());
        let (text, part, measured) = (text.clone(), RunPart::All, options.measured);
        let (values_now, approved_now) = (values.clone(), approved.clone());
        let command = if explains {
            Command::Explain {
                tab,
                profile,
                current_schema,
                text,
                part,
                values: values_now,
                measured,
                approved: approved_now,
            }
        } else {
            Command::Run {
                tab,
                profile,
                current_schema,
                text,
                part,
                values: values_now,
                approved: approved_now,
            }
        };
        let mut failed = None;
        let ended = connect::attempt(&service, command, options.limits, |event| match event {
            EventKind::ResultEnded { result, end } => results.borrow_mut().push((result, end)),
            EventKind::Explained { plan, text, .. } => match plan.filter(|_| !options.text) {
                Some(plan) => print!("{}", plan::lines(&plan)),
                None => println!("{text}"),
            },
            // What the server says about a plan is the statement again.
            EventKind::StatementFinished { .. } if explains => {}
            EventKind::StatementFinished { summary, .. } => {
                let shown = std::mem::take(&mut *results.borrow_mut());
                if shown.is_empty() {
                    eprintln!("{} rows changed.", summary.affected_rows);
                }
                failed = failed.take().or(print(&service, &shown, format).err());
                for warning in summary.warnings {
                    eprintln!("Warning {}: {}", warning.code, warning.message);
                }
            }
            _ => {}
        })?;
        // What came before the error.
        print(&service, &results.take(), format)?;
        if let Some(problem) = failed {
            return Err(problem);
        }
        match ended {
            Ok(()) => {
                if values.is_empty() && !options.values.is_empty() {
                    eprintln!("The SQL has no placeholders, so no value was used.");
                }
                break;
            }
            Err(ServiceError::Refused(Refusal::NeedsValues { values: needed })) => {
                let found = fit(&options.values, &needed)?;
                if found == values {
                    return Err(Problem::Failed("The values do not fit the SQL.".into()));
                }
                values = found;
            }
            Err(ServiceError::Refused(Refusal::NeedsConfirmation { texts: found, .. })) => {
                eprintln!("This changes every row of the table:\n{}", found.join("\n"));
                eprint!("Type `yes` to run it: ");
                if connect::read_line().ok().is_none_or(|answer| answer.trim() != "yes") {
                    return Err(Problem::Failed("Nothing was run.".into()));
                }
                approved = found;
            }
            Err(ServiceError::Refused(Refusal::MayRunFunctions { text: found, .. })) => {
                eprintln!(
                    "This calls a function that Raptor does not know. The server may run it while \
                     it works out the plan:\n{found}\nIt cannot change your tables then. But it \
                     could wait, take a lock, change a temporary table or have other effects."
                );
                eprint!("Type `yes` to explain it: ");
                if connect::read_line().ok().is_none_or(|answer| answer.trim() != "yes") {
                    return Err(Problem::Failed("Nothing was sent.".into()));
                }
                approved = vec![found];
            }
            Err(error) => return Err(Problem::Failed(error.to_string())),
        }
    }
    connect::perform(&service, Command::CloseSession { tab }, |_| {})
}

fn print(
    service: &dyn raptor_app::Service,
    results: &[(ResultHandle, End)],
    (format, names): (CopyFormat, bool),
) -> Result<(), Problem> {
    for (result, end) in results {
        let copy = Command::CopyResult { result: *result, selection: None, format, names };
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
        connect::perform(
            service,
            Command::CloseResult { result: *result, unless_pinned: false },
            |_| {},
        )?;
    }
    Ok(())
}
