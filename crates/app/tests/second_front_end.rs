//! Shows that a front end can be written with only `raptor-app`, no window, and
//! nothing but text passing between it and the service.

use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};

use raptor_app::{
    catalog::{CatalogVersion, ObjectDef, ObjectKind, ObjectName},
    *,
};

/// Answers `FetchRows` and refuses the rest.
#[derive(Default)]
struct Fake {
    last_job: AtomicU64,
    listeners: Mutex<Vec<async_channel::Sender<Event>>>,
}

impl Service for Fake {
    fn submit(&self, request: Request) -> JobId {
        let job = JobId(self.last_job.fetch_add(1, Ordering::Relaxed) + 1);
        let kinds = match request.command {
            Command::FetchRows { result, start, count } => {
                let rows = (start..start + count).map(|n| vec![CellValue::Text(n.to_string())]);
                vec![
                    EventKind::Rows { result, start, rows: rows.collect() },
                    EventKind::Finished { summary: None },
                ]
            }
            _ => vec![EventKind::Failed(ServiceError::NotFound)],
        };
        for listener in self.listeners.lock().unwrap().iter() {
            for kind in &kinds {
                listener.send_blocking(Event { job, kind: kind.clone() }).unwrap();
            }
        }
        job
    }

    fn events(&self) -> EventStream {
        let (sender, stream) = EventStream::channel();
        self.listeners.lock().unwrap().push(sender);
        stream
    }
}

fn request(command: Command) -> Request {
    Request { actor: Actor::Cli, command, limits: Limits::default() }
}

#[test]
fn a_front_end_without_a_window_fetches_rows() {
    let service: Box<dyn Service> = Box::new(Fake::default());
    let (first, second) = (service.events(), service.events());
    let result = ResultHandle(7);
    let job = service.submit(request(Command::FetchRows { result, start: 5, count: 2 }));
    for stream in [first, second] {
        let event = stream.next_blocking().unwrap();
        assert_eq!(event.job, job);
        let EventKind::Rows { rows, .. } = event.kind else { panic!("expected rows") };
        assert_eq!(rows[1], [CellValue::Text("6".into())]);
        let last = pollster::block_on(stream.next()).unwrap();
        assert_eq!(last.kind, EventKind::Finished { summary: None });
        assert_eq!(stream.try_next(), None);
    }
}

fn round_trip<T>(value: &T)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let json = serde_json::to_string(value).unwrap();
    assert_eq!(&serde_json::from_str::<T>(&json).unwrap(), value, "{json}");
}

#[test]
fn every_command_survives_serialization() {
    let profile = ProfileId("local".into());
    let object = ObjectName::new(ObjectKind::Table, "orders");
    let mut saved = Box::new(Profile::new("Local", "mysql", "db.example.com", 3306));
    saved.ssh = Some(SshProfile {
        host: "bastion".into(),
        port: 22,
        user: "me".into(),
        login: SshLogin::KeyFile("/key".into()),
        jump: None,
        unknown: Default::default(),
    });
    let secrets = vec![(SecretKind::DatabasePassword, Secret::from("s"))];
    for command in [
        Command::ListProfiles,
        Command::SaveProfile { profile: saved.clone(), secrets: secrets.clone() },
        Command::TestConnection { profile: saved.clone(), secrets },
        Command::ReadUri { profile: saved, uri: "mysql://h".into() },
        Command::Answer {
            job: JobId(1),
            answer: Answer::Secret { secret: "s".into(), remember: true },
        },
        Command::Connect { profile: profile.clone() },
        Command::Disconnect { profile: profile.clone() },
        Command::Refresh {
            profile: profile.clone(),
            step: IntrospectStep::Structure,
            scope: IntrospectScope::Object { schema: "shop".into(), object: object.clone() },
        },
        Command::Describe { profile: profile.clone(), schema: "shop".into(), object },
        Command::Complete {
            profile: None,
            current_schema: Some("shop".into()),
            text: "SELECT ".into(),
            cursor: 7,
            document_version: 3,
            trigger: CompletionTrigger::Invoked,
        },
        Command::Define {
            profile: None,
            current_schema: Some("shop".into()),
            text: "SELECT 1".into(),
            cursor: 0,
        },
        Command::Run {
            tab: TabId(1),
            profile,
            current_schema: Some("shop".into()),
            text: "SELECT 1".into(),
            part: RunPart::Selection(Span::new(0, 8)),
            values: vec![(":a".into(), Literal::Text("x".into()))],
            approved: vec!["DELETE FROM t".into()],
        },
        Command::CloseSession { tab: TabId(1) },
        Command::SortResult {
            result: ResultHandle(1),
            by: Some(SortBy { column: 1, descending: true }),
        },
        Command::SearchResult { result: ResultHandle(1), find: Some(Find::Text("x".into())) },
        Command::FilterResult {
            result: ResultHandle(1),
            find: Some(Find::Same { row: 5, column: 1 }),
        },
        Command::CopyResult {
            result: ResultHandle(1),
            selection: Some(Selection { rows: vec![0..1, 1..2], columns: vec![0], view: Some(3) }),
            format: CopyFormat::Insert,
            names: false,
        },
        Command::ExportResult {
            result: ResultHandle(1),
            path: "/x.csv".into(),
            view: Some(3),
            format: CopyFormat::Json,
            names: true,
        },
        Command::FollowKey {
            result: ResultHandle(1),
            row: 1,
            column: 2,
            way: KeyWay::Referencing,
            key: Some(KeyName { schema: "s".into(), table: "t".into(), name: "k".into() }),
        },
        Command::PinResult { result: ResultHandle(1), pinned: true },
        Command::Cancel { job: JobId(4) },
        Command::ListHistory,
        Command::ClearHistory,
        Command::ListFavorites,
        Command::SaveFavorite { favorite: Box::new(Favorite::new("n", "a", "SELECT 1")) },
        Command::DeleteFavorite { id: "1".into() },
        Command::FetchRows { result: ResultHandle(1), start: 0, count: 100 },
        Command::CloseResult { result: ResultHandle(1), unless_pinned: true },
    ] {
        round_trip(&request(command));
    }
}

#[test]
fn every_event_survives_serialization() {
    let profile = ProfileId("local".into());
    let result = ResultHandle(1);
    let exact = "123456789012345678901234567890.123456789";
    for kind in [
        EventKind::Profiles(vec![Profile::new("Local", "mysql", "db.example.com", 3306)]),
        EventKind::Asked(Question::HostKey { message: "m".into(), fingerprint: "f".into() }),
        EventKind::Connected {
            profile: profile.clone(),
            server_version: "8.4.3".into(),
            encrypted: true,
        },
        EventKind::CatalogChanged {
            profile,
            version: CatalogVersion(2),
            stale: true,
            refreshed: Some(std::time::SystemTime::UNIX_EPOCH),
        },
        EventKind::Completed(CompletionList {
            items: vec![CompletionItem {
                label: "group".into(),
                insert: "`group`".into(),
                cursor: None,
                kind: ItemKind::Table,
                detail: None,
                comment: None,
            }],
            inline: Some("id".into()),
            ..CompletionList::default()
        }),
        EventKind::Described(Box::new(ObjectDef::new(ObjectKind::View, "v"))),
        EventKind::StatementStarted { span: Span::new(1, 2), filled: Some("SELECT 'x'".into()) },
        EventKind::StatementFinished { span: Span::new(1, 2), summary: RunSummary::default() },
        EventKind::SessionChanged {
            tab: TabId(1),
            profile: ProfileId("p".into()),
            state: TabSession { open: true, in_transaction: true, current_schema: None },
        },
        EventKind::History(vec![PastRun {
            at: 1,
            profile: "p".into(),
            profile_name: "Local".into(),
            schema: None,
            statement: "SELECT 1".into(),
            end: PastEnd::Failed(Some("1064".into())),
            took: 2,
            first: None,
            bytes: Some(3),
        }]),
        EventKind::Favorites(vec![Favorite::new("n", "a", "SELECT 1")]),
        EventKind::Failed(ServiceError::BadFavorite(FavoriteProblem::AliasTaken)),
        EventKind::ResultEnded { result, end: End::Done(StopReason::RowLimit) },
        EventKind::Exported { rows: 1, hidden: 2, complete: false },
        EventKind::Searched { result, cells: 3, rows: 2 },
        EventKind::Arranged { result, view: 1, rows: 2 },
        EventKind::Failed(ServiceError::Rearranged),
        EventKind::Failed(ServiceError::NoKey(NoKey::Missing(vec!["a".into()]))),
        EventKind::ReadingStructure { schemas: 2 },
        EventKind::Keys(vec![KeyOffer {
            key: KeyName { schema: "s".into(), table: "t".into(), name: "k".into() },
            table: ("s".into(), "t".into()),
            columns: vec!["a".into()],
        }]),
        EventKind::Failed(ServiceError::SessionLost { transaction: true }),
        EventKind::ResultStarted { result, columns: vec![ColumnMeta::default()] },
        EventKind::RowsStored { result, total: 1 },
        EventKind::Rows {
            result,
            start: 0,
            rows: vec![vec![
                CellValue::Null,
                CellValue::Text(String::new()),
                CellValue::Text(exact.into()),
                CellValue::Binary(vec![0, 255]),
            ]],
        },
        EventKind::Finished {
            summary: Some(RunSummary {
                warnings: vec![Warning { code: "1".into(), message: "w".into() }],
                stopped: StopReason::RowLimit,
                ..RunSummary::default()
            }),
        },
        EventKind::Failed(ServiceError::Refused(Refusal::ReadOnlyProfile {
            kind: StatementKind::Unknown,
            span: Span::new(0, 1),
        })),
        EventKind::Failed(ServiceError::Database(
            DbError::new(Stage::SshReach, "x")
                .with_kind(ErrorKind::HostKeyUnknown { fingerprint: "SHA256:x".into() }),
        )),
    ] {
        round_trip(&Event { job: JobId(1), kind });
    }
}

#[test]
fn debug_output_holds_no_user_data() {
    let run = request(Command::Run {
        tab: TabId(1),
        profile: ProfileId("MARKER".into()),
        current_schema: Some("MARKER".into()),
        text: "SELECT 'MARKER'".into(),
        part: RunPart::All,
        values: vec![(":MARKER".into(), Literal::Text("MARKER".into()))],
        approved: vec!["MARKER".into()],
    });
    let state = TabSession { current_schema: Some("MARKER".into()), ..TabSession::default() };
    assert!(!format!("{state:?}").contains("MARKER"));
    let failed = Event {
        job: JobId(1),
        kind: EventKind::Failed(ServiceError::Database(DbError::new(Stage::Statement, "MARKER"))),
    };
    let rows = Event {
        job: JobId(1),
        kind: EventKind::Rows {
            result: ResultHandle(1),
            start: 0,
            rows: vec![vec![CellValue::Text("MARKER".into())]],
        },
    };
    let test = request(Command::TestConnection {
        profile: Box::new(Profile::new("MARKER", "mysql", "MARKER", 3306)),
        secrets: vec![(SecretKind::DatabasePassword, "MARKER".into())],
    });
    let asked = EventKind::Asked(Question::HostKey {
        message: "MARKER".into(),
        fingerprint: "MARKER".into(),
    });
    let answer = Answer::Secret { secret: "MARKER".into(), remember: true };
    let favorite = Favorite::new("MARKER", "MARKER", "MARKER");
    let kept = EventKind::Favorites(vec![favorite.clone()]);
    let keep = request(Command::SaveFavorite { favorite: Box::new(favorite) });
    for text in [format!("{kept:?}"), format!("{keep:?}")] {
        assert!(!text.contains("MARKER"), "{text}");
    }
    let find = Find::Text("MARKER".into());
    assert!(!format!("{find:?}").contains("MARKER"));
    for text in [format!("{test:?}"), format!("{asked:?}"), format!("{answer:?}")] {
        assert!(!text.contains("MARKER"), "{text}");
    }
    for text in [format!("{run:?}"), format!("{failed:?}"), format!("{rows:?}")] {
        assert!(!text.contains("MARKER"), "{text}");
    }
}
