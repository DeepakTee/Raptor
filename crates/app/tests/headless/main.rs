//! A front end with no window. It connects, runs a query and reads its rows,
//! and uses nothing but `raptor-app`, as a later MCP server would (ARC-2, MCP-1
//! to MCP-4).

use raptor_app::{
    samples::{SampleAnswer, SampleRows, SampleServer},
    *,
};

#[cfg(feature = "db-tests")]
#[allow(dead_code)]
#[path = "../../../../testlab/lab.rs"]
mod lab;

/// Everything that this front end is.
struct FrontEnd {
    service: Box<dyn Service>,
    events: EventStream,
}

impl FrontEnd {
    fn new(service: impl Service + 'static) -> Self {
        Self { events: service.events(), service: Box::new(service) }
    }

    /// Sends a command with its own limits, and waits for the end.
    fn ask(&self, command: Command, limits: Limits) -> Result<Vec<EventKind>, ServiceError> {
        let job = self.service.submit(Request { actor: Actor::Cli, command, limits });
        let mut found = Vec::new();
        loop {
            let event = self.events.next_blocking().expect("the service runs");
            match event.kind {
                _ if event.job != job => {}
                EventKind::Finished { .. } => return Ok(found),
                EventKind::Failed(error) => return Err(error),
                kind => found.push(kind),
            }
        }
    }

    /// Runs a statement and returns the rows that the limit allows, as text.
    fn query(
        &self,
        profile: &ProfileId,
        text: &str,
        rows: u64,
    ) -> Result<Vec<Vec<String>>, ServiceError> {
        let limits = Limits { rows: Some(rows), ..Limits::default() };
        let events = self.ask(run(profile, None, text, RunPart::All), limits)?;
        let result = events.iter().find_map(|event| match event {
            EventKind::ResultStarted { result, .. } => Some(*result),
            _ => None,
        });
        let result = result.expect("a result");
        // The handle names the result, so no state is needed between the two.
        let command = Command::FetchRows { result, start: 0, count: 1000 };
        let events = self.ask(command, Limits::default())?;
        let rows = events.into_iter().find_map(|event| match event {
            EventKind::Rows { rows, .. } => Some(rows),
            _ => None,
        });
        let text = |value: CellValue| match value {
            CellValue::Text(text) => text,
            other => format!("{other:?}"),
        };
        let rows = rows.expect("rows").into_iter();
        Ok(rows.map(|row| row.into_iter().map(text).collect()).collect())
    }
}

fn run(profile: &ProfileId, schema: Option<&str>, text: &str, part: RunPart) -> Command {
    Command::Run {
        tab: TabId(1),
        profile: profile.clone(),
        current_schema: schema.map(Into::into),
        text: text.into(),
        part,
        values: Vec::new(),
        approved: Vec::new(),
    }
}

/// Saves a profile and connects.
fn connect(front: &FrontEnd, profile: Profile, password: &str) -> ProfileId {
    let id = ProfileId(profile.id.clone());
    let secrets = vec![(SecretKind::DatabasePassword, password.into())];
    let save = Command::SaveProfile { profile: Box::new(profile), secrets };
    front.ask(save, Limits::default()).unwrap();
    front.ask(Command::Connect { profile: id.clone() }, Limits::default()).unwrap();
    id
}

#[test]
fn it_runs_a_query_on_a_fake_server() {
    let folder = tempfile::tempdir().unwrap();
    let server = SampleServer::default();
    let rows = (1..=9).map(|n| vec![Some(n.to_string())]).collect();
    let rows = SampleRows::new(&[("n", ValueKind::Integer)], rows);
    let answer = SampleAnswer { results: vec![rows], ..SampleAnswer::default() };
    server.with(|state| state.answers.insert("SELECT n FROM numbers".into(), answer));
    let front = FrontEnd::new(LocalService::new(server.setup(folder.path()).unwrap()));
    let profile = connect(&front, Profile::new("fake", "mysql", "127.0.0.1", 3306), "");
    let rows = front.query(&profile, "SELECT n FROM numbers", 3).unwrap();
    assert_eq!(rows, [["1"], ["2"], ["3"]]);
}

#[cfg(feature = "db-tests")]
#[test]
fn it_runs_a_query_on_mysql() {
    for server in ["MYSQL80", "MYSQL84", "MYSQL97"] {
        let folder = tempfile::tempdir().unwrap();
        // Keeps its files and passwords in the folder, but reaches real servers.
        let folders = Some(Folders::inside(folder.path()).unwrap());
        let front = FrontEnd::new(LocalService::new(Setup { folders, ..Setup::default() }));
        let mut profile = Profile::new("lab", "mysql", "localhost", lab::port(server));
        profile.user = lab::READER.0.into();
        profile.tls.ca_file = Some(lab::authority());
        let profile = connect(&front, profile, lab::READER.1);
        let rows = front.query(&profile, "SELECT 18446744073709551615 UNION SELECT 2", 1).unwrap();
        assert_eq!(rows, [["18446744073709551615"]], "{server}");
    }
}

#[cfg(feature = "db-tests")]
#[test]
fn row_count_answers_about_a_write_with_warnings() {
    for server in ["MYSQL80", "MYSQL84", "MYSQL97"] {
        let folder = tempfile::tempdir().unwrap();
        let folders = Some(Folders::inside(folder.path()).unwrap());
        let front = FrontEnd::new(LocalService::new(Setup { folders, ..Setup::default() }));
        let mut profile = Profile::new("lab", "mysql", "localhost", lab::port(server));
        profile.user = lab::ROOT.0.into();
        profile.tls.ca_file = Some(lab::authority());
        let profile = connect(&front, profile, lab::ROOT.1);
        let warnings = |events: &[EventKind]| {
            events
                .iter()
                .filter_map(|event| match event {
                    EventKind::StatementFinished { summary, .. } => Some(summary.warnings.len()),
                    _ => None,
                })
                .sum::<usize>()
        };
        let all = |text: &str| {
            front.ask(run(&profile, None, text, RunPart::All), Limits::default()).unwrap()
        };
        all("DROP DATABASE IF EXISTS lab_counts; CREATE DATABASE lab_counts; \
             CREATE TABLE lab_counts.t (a INT PRIMARY KEY); INSERT INTO lab_counts.t VALUES (1)");
        // Both in one run.
        let text = "INSERT IGNORE INTO lab_counts.t VALUES (1), (2), (3); SELECT ROW_COUNT()";
        assert_eq!(front.query(&profile, text, 500).unwrap(), [["2"]], "{server}");
        // One after the other, with the cursor in each.
        let text = "INSERT IGNORE INTO lab_counts.t VALUES (1), (4), (5);\nSELECT ROW_COUNT();";
        let events =
            front.ask(run(&profile, None, text, RunPart::At(3)), Limits::default()).unwrap();
        assert_eq!(warnings(&events), 1, "it says that there are some");
        assert_eq!(front.query(&profile, "SELECT ROW_COUNT()", 500).unwrap(), [["2"]], "{server}");
        // Otherwise they are read as ever.
        let events = all("INSERT IGNORE INTO lab_counts.t VALUES (1), (2), (6)");
        assert_eq!(warnings(&events), 2);
        all("DROP DATABASE lab_counts");
    }
}

#[cfg(feature = "db-tests")]
#[test]
fn a_failed_transaction_on_postgresql_can_be_rolled_back_from_another_schema() {
    for server in ["PG90", "PG96", "PG14", "PG18"] {
        let folder = tempfile::tempdir().unwrap();
        let folders = Some(Folders::inside(folder.path()).unwrap());
        let front = FrontEnd::new(LocalService::new(Setup { folders, ..Setup::default() }));
        let mut profile = Profile::new("lab", "postgres", "localhost", lab::port(server));
        profile.user = lab::APP.0.into();
        profile.database = Some("lab".into());
        profile.default_schema = Some("shop".into());
        match server {
            "PG90" => profile.tls.mode = TlsChoice::Off,
            _ => profile.tls.ca_file = Some(lab::authority()),
        }
        let profile = connect(&front, profile, lab::APP.1);
        let ask = |schema, text| {
            front.ask(run(&profile, Some(schema), text, RunPart::All), Limits::default())
        };
        ask("shop", "BEGIN").unwrap();
        ask("shop", "SELECT no_such_column").unwrap_err();
        ask("public", "ROLLBACK").unwrap_or_else(|error| panic!("{server}: {error}"));
        ask("public", "SELECT 1").unwrap();
        let schema = front.query(&profile, "SELECT current_schema()", 1).unwrap();
        assert_eq!(schema, [["public"]], "{server}");
    }
}
