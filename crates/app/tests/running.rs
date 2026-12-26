//! Running statements through the service, against a server in memory (M4-3).

use std::time::Duration;

use raptor_app::{
    samples::{SampleAnswer, SampleRows, SampleServer},
    *,
};
use raptor_db::{block_on, timeout};

struct App {
    service: LocalService,
    events: EventStream,
    server: SampleServer,
    profile: Profile,
    folder: tempfile::TempDir,
}

fn app() -> App {
    app_with(|_, _| {})
}

fn app_with(change: impl FnOnce(&mut Setup, &mut Profile)) -> App {
    let folder = tempfile::tempdir().unwrap();
    let server = SampleServer::default();
    let mut setup = server.setup(folder.path()).unwrap();
    let mut profile = Profile::new("Test", "mysql", "db.example.com", 3306);
    profile.default_schema = Some("shop".into());
    change(&mut setup, &mut profile);
    let service = LocalService::new(setup);
    let app = App { events: service.events(), service, server, profile, folder };
    app.save();
    app
}

fn rows(count: usize) -> SampleRows {
    let row =
        |n: usize| vec![Some(n.to_string()), (n.is_multiple_of(2)).then(|| format!("name {n}"))];
    let columns = [("id", ValueKind::Integer), ("name", ValueKind::Text)];
    SampleRows::new(&columns, (0..count).map(row).collect())
}

fn csv(result: ResultHandle, path: &std::path::Path, view: Option<u64>) -> Command {
    let (path, format) = (path.to_owned(), CopyFormat::Csv);
    Command::ExportResult { result, path, view, format, names: true }
}

fn close(result: ResultHandle) -> Command {
    Command::CloseResult { result, unless_pinned: false }
}

impl App {
    fn save(&self) {
        let secrets = vec![(SecretKind::DatabasePassword, "".into())];
        let command = Command::SaveProfile { profile: Box::new(self.profile.clone()), secrets };
        assert!(matches!(self.all(command).last(), Some(EventKind::Finished { .. })));
    }

    fn id(&self) -> ProfileId {
        ProfileId(self.profile.id.clone())
    }

    fn answers(&self, text: &str, answer: SampleAnswer) {
        self.server.with(|state| state.answers.insert(text.into(), answer));
    }

    fn send(&self, command: Command) -> JobId {
        self.service.submit(Request { actor: Actor::User, command, limits: Limits::default() })
    }

    fn next(&self) -> Event {
        let next = block_on(timeout(Duration::from_secs(10), self.events.next()));
        next.expect("something happens").expect("the service runs")
    }

    fn wait(&self, job: JobId) -> Vec<EventKind> {
        let mut found = Vec::new();
        while !matches!(found.last(), Some(EventKind::Finished { .. } | EventKind::Failed(_))) {
            let event = self.next();
            if event.job == job {
                found.push(event.kind);
            }
        }
        found
    }

    /// Reads events until one fits.
    fn until<T>(&self, mut pick: impl FnMut(&EventKind) -> Option<T>) -> T {
        loop {
            if let Some(found) = pick(&self.next().kind) {
                return found;
            }
        }
    }

    fn all(&self, command: Command) -> Vec<EventKind> {
        self.wait(self.send(command))
    }

    fn command(&self, tab: u64, text: &str) -> Command {
        Command::Run {
            tab: TabId(tab),
            profile: self.id(),
            current_schema: None,
            text: text.into(),
            part: RunPart::All,
            values: Vec::new(),
            approved: Vec::new(),
        }
    }

    fn run(&self, text: &str) -> Vec<EventKind> {
        self.all(self.command(1, text))
    }

    fn ran(&self) -> Vec<String> {
        self.server.with(|state| std::mem::take(&mut state.ran))
    }

    fn logins(&self) -> usize {
        self.server.with(|state| state.logins)
    }
}

fn error(events: &[EventKind]) -> &ServiceError {
    match events.last() {
        Some(EventKind::Failed(error)) => error,
        other => panic!("it should fail, not {other:?}"),
    }
}

fn sessions(events: &[EventKind]) -> Vec<TabSession> {
    let state = |event: &EventKind| match event {
        EventKind::SessionChanged { state, .. } => Some(state.clone()),
        _ => None,
    };
    events.iter().filter_map(state).collect()
}

fn results(events: &[EventKind]) -> Vec<ResultHandle> {
    let result = |event: &EventKind| match event {
        EventKind::ResultStarted { result, .. } => Some(*result),
        _ => None,
    };
    events.iter().filter_map(result).collect()
}

#[test]
fn a_run_tells_everything_that_happens_in_order() {
    let app = app();
    app.answers("SELECT 1", SampleAnswer { results: vec![rows(501)], ..Default::default() });
    let events = app.run("SELECT 1; UPDATE t SET a = 1 WHERE b");
    let names: Vec<_> = events.iter().map(|event| format!("{event:?}")).collect();
    assert_eq!(
        names,
        [
            "SessionChanged",
            "StatementStarted",
            "ResultStarted",
            "RowsStored",
            "ResultEnded",
            "StatementFinished",
            "StatementStarted",
            "StatementFinished",
            "Finished"
        ]
    );
    let result = results(&events)[0];
    assert_eq!(events[3], EventKind::RowsStored { result, total: 500 });
    let end = End::Done(StopReason::RowLimit);
    assert_eq!(events[4], EventKind::ResultEnded { result, end });
    assert_eq!(events[6], EventKind::StatementStarted { span: Span::new(10, 36), filled: None });
    let state =
        TabSession { open: true, in_transaction: false, current_schema: Some("shop".into()) };
    assert_eq!(sessions(&events), [state]);

    let fetched = app.all(Command::FetchRows { result, start: 498, count: 100 });
    let text = |text: &str| CellValue::Text(text.into());
    let expected = vec![vec![text("498"), text("name 498")], vec![text("499"), CellValue::Null]];
    assert_eq!(fetched[0], EventKind::Rows { result, start: 498, rows: expected });
}

#[test]
fn exactly_the_limit_is_not_limited() {
    let app = app();
    let ends = |text: &str, count| {
        app.answers(text, SampleAnswer { results: vec![rows(count)], ..Default::default() });
        let events = app.run(text);
        let stored = app.service.result(results(&events)[0]).unwrap();
        (stored.len(), stored.is_complete())
    };
    assert_eq!(ends("SELECT 1", 500), (500, true));
    assert_eq!(ends("SELECT 1", 501), (500, false));
    // Its own limit wins, and procedures are never cut.
    assert_eq!(ends("SELECT 1 LIMIT 600", 600), (600, true));
    assert_eq!(ends("CALL p()", 600), (600, true));
}

#[test]
fn only_what_was_asked_for_runs_and_an_error_stops_the_rest() {
    let app = app();
    let text = "SELECT 1; SELECT x; SELECT 3";
    let failure = DbError { position: Some(7), ..DbError::new(Stage::Statement, "no x") };
    app.answers("SELECT x", SampleAnswer { error: Some(failure), ..Default::default() });
    let events = app.run(text);
    let ServiceError::Database(found) = error(&events) else { panic!() };
    assert_eq!(found.position, Some(17), "in the whole text");
    assert_eq!(app.ran(), ["SELECT 1", "SELECT x"]);

    let part = |part| match app.command(1, text) {
        Command::Run { tab, profile, current_schema, text, values, approved, .. } => {
            Command::Run { tab, profile, current_schema, text, values, approved, part }
        }
        _ => unreachable!(),
    };
    app.all(part(RunPart::At(22)));
    app.all(part(RunPart::Selection(Span::new(20, 28))));
    assert_eq!(app.ran(), ["SELECT 3", "SELECT 3"]);
    let nothing = app.all(part(RunPart::Selection(Span::new(8, 10))));
    assert_eq!(error(&nothing), &ServiceError::NothingToRun);
}

#[test]
fn nothing_runs_if_the_gate_refuses_one_of_them() {
    let app = app();
    let text = "SELECT 1; DELETE FROM t";
    let spans = vec![Span::new(10, 23)];
    let texts = vec!["DELETE FROM t".into()];
    let refused = ServiceError::Refused(Refusal::NeedsConfirmation { spans, texts });
    assert_eq!(error(&app.run(text)), &refused);
    assert_eq!((app.ran(), app.logins()), (vec![], 0));
    let approve = |statement: &str| match app.command(1, text) {
        Command::Run { tab, profile, current_schema, text, part, values, .. } => {
            let approved = vec![statement.into()];
            Command::Run { tab, profile, current_schema, text, part, values, approved }
        }
        _ => unreachable!(),
    };
    assert_eq!(error(&app.all(approve("DELETE FROM u"))), &refused);
    app.all(approve("DELETE FROM t"));
    assert_eq!(app.ran(), ["SELECT 1", "DELETE FROM t"]);
}

#[test]
fn a_read_only_profile_stays_so_while_it_is_connected() {
    let mut app = app_with(|_, profile| profile.read_only = true);
    let refused = |app: &App| {
        let events = app.run("INSERT INTO t VALUES (1)");
        assert!(
            matches!(error(&events), ServiceError::Refused(Refusal::ReadOnlyProfile { .. })),
            "{events:?}"
        );
    };
    app.run("SELECT 1");
    refused(&app);
    // Turned off in the settings, but the session began with it.
    app.profile.read_only = false;
    app.save();
    refused(&app);
    assert_eq!(app.ran(), ["SELECT 1"]);
    app.all(Command::Disconnect { profile: app.id() });
    app.run("INSERT INTO t VALUES (1)");
    assert_eq!(app.ran(), ["INSERT INTO t VALUES (1)"]);
    // Turned on again, it counts at once.
    app.profile.read_only = true;
    app.save();
    refused(&app);
}

#[test]
fn a_changed_sql_mode_changes_what_the_rest_means() {
    let app = app();
    let modes = |modes: &[&str]| {
        app.server.with(|state| {
            let settings = state.schemas.settings.get_or_insert_default();
            settings.sql_modes = modes.iter().map(|mode| mode.to_string()).collect();
        });
    };
    // Looks like two statements before the change, and like three after it.
    let text = r"SET sql_mode = 'NO_BACKSLASH_ESCAPES'; SELECT 'a\'; DELETE FROM t; -- '";
    let set = "SET sql_mode = 'NO_BACKSLASH_ESCAPES'";
    let new = vec!["NO_BACKSLASH_ESCAPES".to_owned()];
    app.answers(set, SampleAnswer { sql_modes: Some(new.clone()), ..Default::default() });
    let events = app.run(text);
    let ServiceError::Refused(Refusal::NeedsConfirmation { spans, .. }) = error(&events) else {
        panic!("{events:?}");
    };
    assert_eq!(&text[spans[0].range()], "DELETE FROM t");
    assert_eq!(app.ran(), [set]);
    // Now the session has another mode than the schema says.
    let events = app.run(r"SELECT 'a\'; DELETE FROM t; -- '");
    assert!(matches!(error(&events), ServiceError::Refused(_)), "{events:?}");
    assert_eq!(app.ran(), [""; 0]);
    // A tab that opens with such a mode knows it from the start.
    modes(&["NO_BACKSLASH_ESCAPES"]);
    let events = app.all(app.command(2, r"SELECT 'a\'; DELETE FROM t; -- '"));
    assert!(matches!(error(&events), ServiceError::Refused(_)), "{events:?}");
    assert_eq!(app.ran(), [""; 0]);
}

#[test]
fn tabs_have_sessions_of_their_own() {
    let app = app();
    let first = app.run("BEGIN");
    assert!(sessions(&first).last().unwrap().in_transaction);
    let second = app.all(app.command(2, "USE billing"));
    let state = sessions(&second).pop().unwrap();
    assert_eq!((state.in_transaction, state.current_schema.as_deref()), (false, Some("billing")));
    assert_eq!(app.logins(), 2);
    // Closing says so, and the next run opens another.
    let job = app.send(Command::CloseSession { tab: TabId(1) });
    app.until(|event| match event {
        EventKind::SessionChanged { tab: TabId(1), state, .. } => {
            assert_eq!(state, &TabSession::default());
            Some(())
        }
        _ => None,
    });
    app.wait(job);
    let events = app.run("SELECT 1");
    assert!(!sessions(&events)[0].in_transaction);
    assert_eq!(app.logins(), 3);
}

#[test]
fn a_schema_picked_in_the_tab_is_used_before_the_statement() {
    let app = app();
    let run = |schema: &str| match app.command(1, "SELECT 1") {
        Command::Run { tab, profile, text, part, values, approved, .. } => {
            let current_schema = Some(schema.into());
            Command::Run { tab, profile, current_schema, text, part, values, approved }
        }
        _ => unreachable!(),
    };
    for schema in ["billing", "shop"] {
        let events = app.all(run(schema));
        let state = sessions(&events).pop().unwrap();
        assert_eq!(state.current_schema.as_deref(), Some(schema));
    }
    assert_eq!(sessions(&app.all(run("shop"))), [], "no news");
    assert_eq!(app.logins(), 1);
}

#[test]
fn another_profile_waits_for_an_open_transaction() {
    let app = app();
    let mut other = Profile::new("Other", "mysql", "db.example.com", 3306);
    other.default_schema = None;
    let id = ProfileId(other.id.clone());
    let secrets = vec![(SecretKind::DatabasePassword, "".into())];
    app.all(Command::SaveProfile { profile: Box::new(other), secrets });
    let run = |text: &str| match app.command(1, text) {
        Command::Run { tab, current_schema, text, part, values, approved, .. } => {
            Command::Run { tab, profile: id.clone(), current_schema, text, part, values, approved }
        }
        _ => unreachable!(),
    };
    app.run("BEGIN");
    let refused = ServiceError::Refused(Refusal::OpenTransaction);
    assert_eq!(error(&app.all(run("SELECT 1"))), &refused);
    app.run("COMMIT");
    assert!(matches!(app.all(run("SELECT 1")).last(), Some(EventKind::Finished { .. })));
    assert_eq!(app.ran(), ["BEGIN", "COMMIT", "SELECT 1"]);
}

#[test]
fn a_cancel_stops_the_statement_and_the_session_lives() {
    let app = app();
    let (_open, gate) = async_channel::bounded(1);
    let slow = SampleAnswer { results: vec![rows(10)], gate: Some(gate), ..Default::default() };
    app.answers("SELECT slow", slow);
    let job = app.send(app.command(1, "SELECT slow; SELECT 2"));
    let result = app.until(|event| match event {
        EventKind::RowsStored { result, .. } => Some(*result),
        _ => None,
    });
    // The tab is busy, and other tabs are not.
    assert_eq!(error(&app.run("SELECT 3")), &ServiceError::Busy);
    app.all(app.command(2, "SELECT 4"));
    app.send(Command::Cancel { job });
    let events = app.wait(job);
    assert_eq!(error(&events), &ServiceError::Cancelled);
    assert!(events.contains(&EventKind::ResultEnded { result, end: End::Broken }));
    assert_eq!(app.service.result(result).unwrap().len(), 10, "what came is kept");
    app.run("SELECT 5");
    assert_eq!(app.ran(), ["SELECT slow", "SELECT 4", "SELECT 5"]);
    assert_eq!(app.logins(), 2);
}

#[test]
fn closing_a_tab_ends_what_it_runs() {
    let app = app();
    let (_open, gate) = async_channel::bounded(1);
    app.answers("SELECT slow", SampleAnswer { gate: Some(gate), ..Default::default() });
    let job = app.send(app.command(1, "SELECT slow"));
    app.until(|event| matches!(event, EventKind::StatementStarted { .. }).then_some(()));
    app.send(Command::CloseSession { tab: TabId(1) });
    assert_eq!(error(&app.wait(job)), &ServiceError::Cancelled);
}

fn lost() -> SampleAnswer {
    let error = DbError::new(Stage::Statement, "gone").with_kind(ErrorKind::ConnectionLost);
    SampleAnswer { error: Some(error), ..Default::default() }
}

#[test]
fn a_lost_connection_is_replaced_and_nothing_runs_again() {
    let app = app();
    app.answers("SELECT lost", lost());
    let events = app.run("SELECT lost");
    assert!(matches!(error(&events), ServiceError::Database(_)));
    assert_eq!(sessions(&events).last(), Some(&TabSession::default()));
    assert_eq!(app.ran(), ["SELECT lost"]);
    let events = app.run("SELECT 1");
    assert!(events.contains(&EventKind::Reconnected { tab: TabId(1) }));
    assert_eq!((app.ran(), app.logins()), (vec!["SELECT 1".into()], 2));
}

#[test]
fn what_relied_on_a_lost_session_does_not_run_in_the_new_one() {
    for (before, transaction) in [("BEGIN", true), ("SET @a = 1", false)] {
        let app = app();
        app.answers("SELECT lost", lost());
        app.run(before);
        app.run("SELECT lost");
        app.ran();
        let events = app.run("UPDATE t SET a = @a WHERE b");
        assert_eq!(error(&events), &ServiceError::SessionLost { transaction });
        assert_eq!(app.ran(), [""; 0]);
        // Having been told, the user may go on.
        app.run("UPDATE t SET a = 1 WHERE b");
        assert_eq!(app.ran(), ["UPDATE t SET a = 1 WHERE b"]);
    }
}

#[test]
fn an_idle_session_closes_unless_it_holds_something() {
    let quick = |setup: &mut Setup, profile: &mut Profile| {
        setup.timing.minute = Duration::from_millis(100);
        profile.idle_minutes = 1;
    };
    let app = app_with(quick);
    app.run("SELECT 1");
    app.until(|event| match event {
        EventKind::SessionChanged { state, .. } if !state.open => Some(()),
        _ => None,
    });
    let events = app.run("SELECT 1");
    assert!(!events.iter().any(|event| matches!(event, EventKind::Reconnected { .. })));
    assert_eq!(app.logins(), 2);
    for text in ["BEGIN", "CREATE TEMPORARY TABLE x (a INT)"] {
        let app = app_with(quick);
        app.run(text);
        std::thread::sleep(Duration::from_millis(400));
        app.run("SELECT 1");
        assert_eq!(app.logins(), 1, "{text}");
    }
}

#[test]
fn full_memory_asks_and_frees_nothing() {
    let app = app_with(|setup, _| setup.timing.results = 100_000);
    app.answers("SELECT 1", SampleAnswer { results: vec![rows(400)], ..Default::default() });
    let mut kept = Vec::new();
    let mut asked = false;
    while !asked {
        let job = app.send(app.command(1, "SELECT 1"));
        loop {
            let event = app.next();
            match event.kind {
                EventKind::ResultStarted { result, .. } => {
                    // Pinned ones count, too.
                    app.send(Command::PinResult { result, pinned: kept.len() % 2 == 0 });
                    kept.push(result);
                }
                EventKind::Asked(Question::ResultsFull { bytes }) => {
                    assert!(bytes >= 100_000);
                    asked = true;
                    app.send(Command::Answer { job, answer: Answer::Refuse });
                }
                EventKind::Failed(error) if event.job == job => {
                    assert!(asked && error == ServiceError::Cancelled, "{error:?}");
                    break;
                }
                EventKind::Finished { .. } if event.job == job => break,
                _ => {}
            }
        }
    }
    let last = kept.pop().unwrap();
    assert_eq!(app.service.result(last).unwrap().len(), 0);
    assert!(kept.iter().all(|result| app.service.result(*result).unwrap().len() == 400));
    // Agreeing goes on.
    let job = app.send(app.command(1, "SELECT 1"));
    app.until(|event| matches!(event, EventKind::Asked(_)).then_some(()));
    app.send(Command::Answer { job, answer: Answer::Continue });
    assert!(matches!(app.wait(job).last(), Some(EventKind::Finished { .. })));
}

#[test]
fn results_are_sorted_copied_exported_and_closed() {
    let app = app();
    app.answers("SELECT 1", SampleAnswer { results: vec![rows(501)], ..Default::default() });
    let result = results(&app.run("SELECT 1"))[0];
    app.all(Command::SortResult { result, by: Some(SortBy { column: 0, descending: true }) });
    let selection = Some(Selection { rows: vec![0..1, 1..2], columns: vec![0, 1], view: None });
    let copy = Command::CopyResult { result, selection, format: CopyFormat::Insert, names: true };
    let expected = "INSERT INTO orders (id, name) VALUES\n  (499, NULL),\n  (498, 'name 498');\n";
    assert_eq!(app.all(copy)[0], EventKind::Copied(expected.into()));
    let path = app.folder.path().join("out.csv");
    let events = app.all(csv(result, &path, None));
    assert_eq!(events[0], EventKind::Exported { rows: 500, hidden: 0, complete: false });
    let text = std::fs::read_to_string(path).unwrap();
    assert!(text.starts_with("id,name\n499,\n498,name 498\n"), "{}", &text[..40]);
    let missing = app.folder.path().join("missing/out.csv");
    let events = app.all(csv(result, &missing, None));
    assert!(matches!(error(&events), ServiceError::Files(_)));
    app.all(close(result));
    let gone = app.all(Command::FetchRows { result, start: 0, count: 1 });
    assert_eq!(error(&gone), &ServiceError::NotFound);
}

#[test]
fn every_format_can_be_exported() {
    let app = app();
    app.answers("SELECT 1", SampleAnswer { results: vec![rows(20)], ..Default::default() });
    let result = results(&app.run("SELECT 1"))[0];
    let path = app.folder.path().join("out");
    let formats = [
        CopyFormat::Csv,
        CopyFormat::Tabs,
        CopyFormat::Json,
        CopyFormat::Markdown,
        CopyFormat::Insert,
    ];
    for (format, names) in formats.into_iter().flat_map(|f| [(f, true), (f, false)]) {
        let copy = Command::CopyResult { result, selection: None, format, names };
        let EventKind::Copied(copied) = app.all(copy).remove(0) else { panic!("no copy") };
        let export =
            Command::ExportResult { result, path: path.clone(), view: None, format, names };
        let expected = EventKind::Exported { rows: 20, hidden: 0, complete: true };
        assert_eq!(app.all(export)[0], expected);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), copied, "{format:?} {names}");
    }
}

#[test]
fn a_pinned_result_stays_until_somebody_closes_it() {
    let app = app();
    app.answers("SELECT 1", SampleAnswer { results: vec![rows(3)], ..Default::default() });
    let result = results(&app.run("SELECT 1"))[0];
    let stored = app.service.result(result).unwrap();
    assert_eq!(stored.statement(), "SELECT 1");
    let making_room = || app.all(Command::CloseResult { result, unless_pinned: true });
    // Even if that comes right behind it.
    app.send(Command::PinResult { result, pinned: true });
    making_room();
    assert!(app.service.result(result).is_some_and(|stored| stored.is_pinned()));
    app.all(Command::PinResult { result, pinned: false });
    making_room();
    assert!(app.service.result(result).is_none());
    let gone = app.all(Command::PinResult { result, pinned: true });
    assert_eq!(error(&gone), &ServiceError::NotFound);

    let result = results(&app.run("SELECT 1"))[0];
    app.all(Command::PinResult { result, pinned: true });
    app.all(close(result));
    assert!(app.service.result(result).is_none(), "the user may close it");
}

#[test]
fn results_are_searched_and_filtered() {
    let app = app();
    app.answers("SELECT 1", SampleAnswer { results: vec![rows(501)], ..Default::default() });
    let result = results(&app.run("SELECT 1"))[0];
    let text = |text: &str| Some(Find::Text(text.into()));
    let events = app.all(Command::SearchResult { result, find: text("NAME 49") });
    assert_eq!(events[0], EventKind::Searched { result, cells: 5, rows: 5 });
    let events = app.all(Command::FilterResult { result, find: text("name 49") });
    assert_eq!(events[0], EventKind::Arranged { result, view: 1, rows: 5 });
    let events = app.all(Command::FetchRows { result, start: 4, count: 9 });
    let last = vec![CellValue::Text("498".into()), CellValue::Text("name 498".into())];
    assert_eq!(events[0], EventKind::Rows { result, start: 4, rows: vec![last] });
    let format = CopyFormat::Tabs;
    let copy = Command::CopyResult { result, selection: None, format, names: false };
    let EventKind::Copied(copied) = &app.all(copy)[0] else { panic!("no copy") };
    assert_eq!(copied.lines().count(), 5, "takes what is shown");
    let path = app.folder.path().join("out.csv");
    let export = |view| csv(result, &path, view);
    assert_eq!(error(&app.all(export(Some(0)))), &ServiceError::Rearranged);
    assert!(!path.exists());
    let expected = EventKind::Exported { rows: 5, hidden: 495, complete: false };
    assert_eq!(app.all(export(Some(1)))[0], expected);
    let events = app.all(Command::FilterResult { result, find: None });
    assert_eq!(events[0], EventKind::Arranged { result, view: 2, rows: 500 });
    let gone = app.all(Command::FilterResult { result: ResultHandle(99), find: None });
    assert_eq!(error(&gone), &ServiceError::NotFound);
}

#[test]
fn only_the_last_of_many_searches_and_filters_counts() {
    let app = app();
    app.answers("SELECT 1", SampleAnswer { results: vec![rows(400)], ..Default::default() });
    let result = results(&app.run("SELECT 1"))[0];
    for round in 0..20 {
        let find = |n: usize| Some(Find::Text(format!("name {}", n % 7 + 1)));
        let mut last = Vec::new();
        for n in round..round + 10 {
            let by = Some(SortBy { column: 0, descending: n % 2 == 0 });
            app.send(Command::SortResult { result, by });
            app.send(Command::FilterResult { result, find: find(n) });
            last = vec![
                app.send(Command::SortResult { result, by }),
                app.send(Command::SearchResult { result, find: find(n) }),
            ];
        }
        while !last.is_empty() {
            let event = app.next();
            if let EventKind::Failed(_) | EventKind::Finished { .. } = event.kind {
                last.retain(|job| *job != event.job);
            }
        }
        let n = round + 9;
        let stored = app.service.result(result).unwrap();
        let (view, search) = (stored.view(), stored.search().unwrap());
        assert_eq!(view.sorted_by(), Some(SortBy { column: 0, descending: n % 2 == 0 }));
        let expected: Vec<u64> = (0..400).filter(|row| search.contains(*row, 1)).collect();
        assert!(!expected.is_empty());
        let mut shown: Vec<u64> =
            (0..view.len(&stored)).filter_map(|position| view.row(position)).collect();
        assert_eq!(shown.is_sorted(), n % 2 != 0);
        shown.sort_unstable();
        assert_eq!(shown, expected);
    }
}

fn history(app: &App) -> Vec<PastRun> {
    match app.all(Command::ListHistory).swap_remove(0) {
        EventKind::History(runs) => runs,
        other => panic!("{other:?}"),
    }
}

#[test]
fn every_statement_is_in_the_history() {
    let app = app();
    let summary = RunSummary { elapsed: Duration::from_secs(9), ..Default::default() };
    app.answers("SELECT 1", SampleAnswer { results: vec![rows(3)], summary, ..Default::default() });
    let failure = DbError { code: Some("1064".into()), ..DbError::new(Stage::Statement, "MARKER") };
    app.answers("SELEC", SampleAnswer { error: Some(failure), ..Default::default() });
    app.run("SELECT 1; UPDATE t SET a = 1 WHERE id = 2; SELEC; SELECT 'never'");
    app.run("CREATE USER me IDENTIFIED BY 'secret'");
    // Was refused, so it did not run.
    app.run("DELETE FROM t");
    let found = history(&app);
    let short: Vec<_> = found.iter().map(|run| (&*run.statement, run.end.clone())).collect();
    assert_eq!(
        short,
        [
            ("SELEC", PastEnd::Failed(Some("1064".into()))),
            ("UPDATE t SET a = 1 WHERE id = 2", PastEnd::Changed(0)),
            ("SELECT 1", PastEnd::Rows(3)),
        ]
    );
    assert_eq!((&*found[0].profile_name, found[0].schema.as_deref()), ("Test", Some("shop")));
    assert_eq!(found[0].profile, app.profile.id);
    // `0`, `1` and `2`, and `name 0` and `name 2`.
    assert_eq!((found[2].took, found[2].bytes), (9000, Some(15)));
    assert!(found[2].first.unwrap() < 9000);
    assert_eq!((found[1].first, found[1].bytes), (None, None));
    let file = std::fs::read_to_string(app.folder.path().join("data/history.jsonl")).unwrap();
    assert!(!file.contains("secret") && !file.contains("MARKER"));
    app.all(Command::ClearHistory);
    assert_eq!(history(&app), []);
}

#[test]
fn a_profile_that_is_not_saved_leaves_no_history() {
    let app = app();
    let mut profile = app.profile.clone();
    profile.id = "unsaved".into();
    let secrets = vec![(SecretKind::DatabasePassword, "".into())];
    app.all(Command::UseProfile { profile: Box::new(profile), secrets });
    let mut command = app.command(1, "SELECT 1");
    if let Command::Run { profile, .. } = &mut command {
        *profile = ProfileId("unsaved".into());
    }
    assert!(matches!(app.all(command).last(), Some(EventKind::Finished { .. })));
    assert_eq!(app.ran(), ["SELECT 1"]);
    assert_eq!(history(&app), []);
}

impl App {
    /// Runs all of a text with values.
    fn fill(&self, text: &str, given: &[(&str, Literal)]) -> Vec<EventKind> {
        let mut command = self.command(1, text);
        if let Command::Run { values, .. } = &mut command {
            *values = given.iter().map(|(name, v)| (name.to_string(), v.clone())).collect();
        }
        self.all(command)
    }

    fn history(&self) -> Vec<String> {
        match &self.all(Command::ListHistory)[0] {
            EventKind::History(runs) => runs.iter().map(|run| run.statement.clone()).collect(),
            other => panic!("{other:?}"),
        }
    }
}

fn text(value: &str) -> Literal {
    Literal::Text(value.into())
}

#[test]
fn a_statement_waits_for_its_values_and_nothing_is_sent() {
    let app = app();
    let sql = "SELECT ?; SELECT :a, ? WHERE x = :a";
    let needed = |events: &[EventKind]| match error(events) {
        ServiceError::Refused(Refusal::NeedsValues { values }) => values.clone(),
        other => panic!("{other:?}"),
    };
    let found = needed(&app.run(sql));
    let names: Vec<_> = found.iter().map(|value| &*value.name).collect();
    assert_eq!(names, ["?1", ":a", "?2"]);
    let places: Vec<_> = found[1].places.iter().map(|span| &sql[span.range()]).collect();
    assert_eq!(places, [":a", ":a"]);
    // One is missing, and one too many was meant for another text.
    let (one, a, two) = (("?1", Literal::Null), (":a", text("x")), ("?2", text("y")));
    assert_eq!(needed(&app.fill(sql, &[one.clone(), a.clone()])).len(), 3);
    let more = [one.clone(), a.clone(), two.clone(), ("?3", Literal::Null)];
    assert_eq!(needed(&app.fill(sql, &more)).len(), 3);
    let wrong = [one.clone(), a.clone(), ("?2", Literal::Number("1 OR 1".into()))];
    let ServiceError::Refused(Refusal::BadValue { name, .. }) =
        error(&app.fill(sql, &wrong)).clone()
    else {
        panic!()
    };
    assert_eq!(name, "?2");
    assert_eq!((app.ran(), app.logins()), (vec![], 0));

    let events = app.fill(sql, &[one, a, two]);
    let sent = ["SELECT NULL", "SELECT 'x', 'y' WHERE x = 'x'"];
    assert_eq!(app.ran(), sent);
    let started: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            EventKind::StatementStarted { filled, .. } => filled.clone(),
            _ => None,
        })
        .collect();
    assert_eq!(started, sent);
    let mut history = app.history();
    history.reverse();
    assert_eq!(history, sent, "as they ran");
}

#[test]
fn the_filled_statement_is_judged_and_its_errors_point_into_the_tab() {
    let app = app();
    let sql = "SELECT 1; SELECT :long_name, x";
    let sent = "SELECT 'a', x";
    let failure = DbError { position: sent.find('x'), ..DbError::new(Stage::Statement, "no x") };
    app.answers(sent, SampleAnswer { error: Some(failure), ..Default::default() });
    let events = app.fill(sql, &[(":long_name", text("a"))]);
    let ServiceError::Database(found) = error(&events) else { panic!("{events:?}") };
    assert_eq!(found.position, sql.find('x'));
    app.ran();

    // A password in a value is not kept either.
    app.fill("ALTER USER a IDENTIFIED BY :p", &[(":p", text("secret"))]);
    assert_eq!(app.ran().len(), 1);
    assert!(app.history().iter().all(|statement| !statement.contains("secret")));

    // The question shows the value, and the answer counts for that value only.
    let sql = "UPDATE t SET a = :a";
    let events = app.fill(sql, &[(":a", text("x"))]);
    let ServiceError::Refused(Refusal::NeedsConfirmation { texts, .. }) = error(&events) else {
        panic!("{events:?}");
    };
    assert_eq!(texts, &["UPDATE t SET a = 'x'"]);
    let approve = |value: &str| {
        let mut command = app.command(1, sql);
        if let Command::Run { values, approved, .. } = &mut command {
            (*values, *approved) = (vec![(":a".into(), text(value))], texts.clone());
        }
        app.all(command)
    };
    assert!(matches!(error(&approve("y")), ServiceError::Refused(_)));
    assert_eq!(app.ran(), [""; 0]);
    approve("x");
    assert_eq!(app.ran(), *texts);
}

#[test]
fn values_get_quotes_for_the_session_as_it_is_now() {
    let app = app();
    let set = "SET sql_mode = 'NO_BACKSLASH_ESCAPES'";
    let modes = Some(vec!["NO_BACKSLASH_ESCAPES".to_owned()]);
    app.answers(set, SampleAnswer { sql_modes: modes, ..Default::default() });
    let value = [(":a", text(r"\' OR 1"))];
    app.fill(&format!("SELECT :a; {set}; SELECT :a"), &value);
    assert_eq!(app.ran(), [r"SELECT '\\'' OR 1'", set, r"SELECT '\'' OR 1'"]);
    // Placeholders at other places than the user has seen.
    app.all(Command::CloseSession { tab: TabId(1) });
    let moved = format!(r"{set}; SELECT 'a\', ?, ' ?'");
    let events = app.fill(&moved, &[("?1", Literal::Null)]);
    assert_eq!(app.ran(), [set]);
    assert_eq!(error(&events), &ServiceError::MeaningChanged);
}

#[test]
fn a_cancel_that_did_not_reach_the_server_can_be_repeated() {
    let app = app();
    let (_open, gate) = async_channel::bounded(1);
    app.answers("SELECT slow", SampleAnswer { gate: Some(gate), ..Default::default() });
    let full = DbError::new(Stage::DatabaseLogin, "Too many connections");
    app.server.with(|state| state.cancel_failures.push_back(full.clone()));
    let job = app.send(app.command(1, "BEGIN; SELECT slow"));
    let second = Span::new(7, 18);
    app.until(|event| {
        matches!(event, EventKind::StatementStarted { span, .. } if *span == second).then_some(())
    });
    app.send(Command::Cancel { job });
    let why = app.until(|event| match event {
        EventKind::NotStopped(error) => Some(error.clone()),
        _ => None,
    });
    assert_eq!(why, full);
    app.send(Command::Cancel { job });
    assert_eq!(error(&app.wait(job)), &ServiceError::Cancelled);
    // The transaction is still there.
    app.run("COMMIT");
    assert_eq!((app.ran(), app.logins()), (table(&["BEGIN", "SELECT slow", "COMMIT"]), 1));
}

fn table(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| (*text).into()).collect()
}

#[test]
fn a_failed_transaction_can_be_rolled_back_after_another_schema_was_picked() {
    let app = app();
    app.server.with(|state| state.strict = true);
    let failure = DbError::new(Stage::Statement, "no x");
    app.answers("SELECT x", SampleAnswer { error: Some(failure), ..Default::default() });
    app.run("BEGIN; SELECT x");
    app.server.with(|state| (state.ran.clear(), state.ran_in.clear()));
    let run = |text: &str| match app.command(1, text) {
        Command::Run { tab, profile, text, part, values, approved, .. } => {
            let current_schema = Some("billing".into());
            app.all(Command::Run { tab, profile, current_schema, text, part, values, approved })
        }
        _ => unreachable!(),
    };
    let events = run("ROLLBACK; SELECT 1");
    assert!(matches!(events.last(), Some(EventKind::Finished { .. })), "{events:?}");
    assert_eq!(app.ran(), ["ROLLBACK", "SELECT 1"]);
    // What comes after it runs where the user wants it.
    let schemas = app.server.with(|state| state.ran_in.clone());
    assert_eq!(schemas, [Some("shop".into()), Some("billing".into())]);
    assert_eq!(sessions(&events).pop().unwrap().current_schema.as_deref(), Some("billing"));
}
