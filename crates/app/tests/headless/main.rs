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
        let command = Command::Run {
            tab: TabId(1),
            profile: profile.clone(),
            current_schema: None,
            text: text.into(),
            part: RunPart::All,
            values: Vec::new(),
            approved: Vec::new(),
        };
        let events = self.ask(command, limits)?;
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
