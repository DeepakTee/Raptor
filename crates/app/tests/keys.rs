//! Following foreign keys through the service, against a server in memory (M7-3).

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
    _folder: tempfile::TempDir,
}

const ORDERS: &str = "SELECT * FROM shop.orders";
const CUSTOMER: &str = "SELECT * FROM shop.customers WHERE id = 7";

fn app() -> App {
    let folder = tempfile::tempdir().unwrap();
    let server = SampleServer::default();
    let service = LocalService::new(server.setup(folder.path()).unwrap());
    let mut profile = Profile::new("Test", "mysql", "db.example.com", 3306);
    profile.default_schema = Some("shop".into());
    let app = App { events: service.events(), service, server, profile, _folder: folder };
    app.save();
    let columns = [("id", ValueKind::Integer), ("customer_id", ValueKind::Integer)];
    let text = |text: &str| Some(text.to_owned());
    let rows = vec![vec![text("1"), text("7")], vec![text("2"), None]];
    app.answers(ORDERS, SampleRows::new(&columns, rows).from_table("shop", "orders"));
    let customer = SampleRows::new(&columns[..1], vec![vec![text("7")]]);
    app.answers(CUSTOMER, customer.from_table("shop", "customers"));
    app
}

impl App {
    fn save(&self) {
        let secrets = vec![(SecretKind::DatabasePassword, "".into())];
        self.all(Command::SaveProfile { profile: Box::new(self.profile.clone()), secrets });
    }

    fn answers(&self, text: &str, rows: SampleRows) {
        let answer = SampleAnswer { results: vec![rows], ..SampleAnswer::default() };
        self.server.with(|state| state.answers.insert(text.into(), answer));
    }

    fn all(&self, command: Command) -> Vec<EventKind> {
        let request = Request { actor: Actor::User, command, limits: Limits::default() };
        self.wait(self.service.submit(request))
    }

    fn wait(&self, job: JobId) -> Vec<EventKind> {
        let mut found = Vec::new();
        while !matches!(found.last(), Some(EventKind::Finished { .. } | EventKind::Failed(_))) {
            let next = block_on(timeout(Duration::from_secs(10), self.events.next()));
            let event = next.expect("something happens").expect("the service runs");
            if event.job == job {
                found.push(event.kind);
            }
        }
        found
    }

    fn command(&self, profile: &Profile, text: &str) -> Command {
        Command::Run {
            tab: TabId(1),
            profile: ProfileId(profile.id.clone()),
            current_schema: None,
            text: text.into(),
            part: RunPart::All,
            values: Vec::new(),
            approved: Vec::new(),
        }
    }

    fn run(&self, text: &str) -> Vec<EventKind> {
        self.all(self.command(&self.profile, text))
    }

    fn query(&self, text: &str) -> ResultHandle {
        result(&self.run(text)).unwrap()
    }

    fn follow(&self, result: ResultHandle, row: u64, column: usize) -> Vec<EventKind> {
        self.all(Command::FollowKey { result, row, column, way: KeyWay::Referenced, key: None })
    }

    fn ran(&self) -> Vec<String> {
        self.server.with(|state| std::mem::take(&mut state.ran))
    }
}

fn result(events: &[EventKind]) -> Option<ResultHandle> {
    events.iter().find_map(|event| match event {
        EventKind::ResultStarted { result, .. } => Some(*result),
        _ => None,
    })
}

fn error(events: &[EventKind]) -> &ServiceError {
    match events.last() {
        Some(EventKind::Failed(error)) => error,
        other => panic!("it should fail, not {other:?}"),
    }
}

#[test]
fn a_key_is_followed_once_and_the_first_result_stays() {
    let app = app();
    let orders = app.query(ORDERS);
    let events = app.follow(orders, 0, 1);
    assert_eq!(app.ran(), [ORDERS, CUSTOMER]);
    let filled = events.iter().find_map(|event| match event {
        EventKind::StatementStarted { filled, .. } => filled.clone(),
        _ => None,
    });
    assert_eq!(filled.as_deref(), Some(CUSTOMER), "nobody else knows the text");
    assert!(matches!(events.last(), Some(EventKind::Finished { summary: Some(_) })));
    let customer = result(&events).unwrap();
    assert_eq!(app.service.result(customer).unwrap().statement(), CUSTOMER);
    assert!(app.service.result(orders).is_some());
}

#[test]
fn several_keys_are_offered_and_a_wrong_one_is_refused() {
    let app = app();
    let result = app.query(ORDERS);
    let way = KeyWay::Referencing;
    let follow = |key| app.all(Command::FollowKey { result, row: 0, column: 1, way, key });
    let events = follow(None);
    let Some(EventKind::Keys(offers)) = events.iter().rev().nth(1) else { panic!("{events:?}") };
    let mut tables: Vec<_> = offers.iter().map(|offer| offer.table.1.as_str()).collect();
    tables.sort_unstable();
    assert_eq!(tables, ["invoices", "order_items"]);
    assert!(matches!(events.last(), Some(EventKind::Finished { summary: None })));
    assert_eq!(app.ran(), [ORDERS], "nothing is read before the user has chosen");
    let invoices = offers.iter().find(|offer| offer.table.1 == "invoices").unwrap();
    follow(Some(invoices.key.clone()));
    assert_eq!(app.ran(), ["SELECT * FROM billing.invoices WHERE order_id = 1"]);
    let made_up = KeyName { schema: "shop".into(), table: "x".into(), name: "y".into() };
    assert_eq!(error(&follow(Some(made_up))), &ServiceError::NotFound);
    assert_eq!(app.ran(), [""; 0]);
}

#[test]
fn doubt_ends_it_with_a_reason_and_without_a_statement() {
    let app = app();
    let orders = app.query(ORDERS);
    let no_key = |events: Vec<EventKind>| match error(&events) {
        ServiceError::NoKey(why) => why.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(no_key(app.follow(orders, 1, 1)), NoKey::Null);
    assert_eq!(no_key(app.follow(orders, 0, 0)), NoKey::NotReferenced);
    assert_eq!(error(&app.follow(orders, 9, 1)), &ServiceError::NotFound);
    assert_eq!(error(&app.follow(orders, 0, 9)), &ServiceError::NotFound);
    assert_eq!(error(&app.follow(ResultHandle(99), 0, 1)), &ServiceError::NotFound);
    // What MySQL sends for this looks like the column of the table.
    let derived = "SELECT customer_id FROM (SELECT id AS customer_id FROM shop.orders) orders";
    let rows =
        SampleRows::new(&[("customer_id", ValueKind::Integer)], vec![vec![Some("1".into())]]);
    app.answers(derived, rows.from_table("shop", "orders"));
    let result = app.query(derived);
    assert_eq!(no_key(app.follow(result, 0, 0)), NoKey::Uncertain);
    app.answers(
        "SELECT 1",
        SampleRows::new(&[("1", ValueKind::Integer)], vec![vec![Some("1".into())]]),
    );
    let result = app.query("SELECT 1");
    assert_eq!(no_key(app.follow(result, 0, 0)), NoKey::NoColumn);
    assert_eq!(app.ran(), [ORDERS, derived, "SELECT 1"]);
}

#[test]
fn a_busy_tab_and_another_connection_are_left_alone() {
    let app = app();
    let orders = app.query(ORDERS);
    let (_open, gate) = async_channel::bounded(1);
    let slow = SampleAnswer { gate: Some(gate), ..SampleAnswer::default() };
    app.server.with(|state| state.answers.insert("SELECT slow".into(), slow));
    let command = app.command(&app.profile, "SELECT slow");
    let job =
        app.service.submit(Request { actor: Actor::User, command, limits: Limits::default() });
    while app.server.with(|state| state.ran.last().is_none_or(|last| last != "SELECT slow")) {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(error(&app.follow(orders, 0, 1)), &ServiceError::Busy);
    let command = Command::Cancel { job };
    app.service.submit(Request { actor: Actor::User, command, limits: Limits::default() });
    app.wait(job);

    // The tab goes on elsewhere, with a transaction that must not end for this.
    let other = Profile::new("Other", "mysql", "other.example.com", 3306);
    let secrets = vec![(SecretKind::DatabasePassword, "".into())];
    app.all(Command::SaveProfile { profile: Box::new(other.clone()), secrets });
    app.all(app.command(&other, "BEGIN"));
    app.ran();
    let elsewhere = ServiceError::NoKey(NoKey::OtherConnection);
    assert_eq!(error(&app.follow(orders, 0, 1)), &elsewhere);
    let events = app.all(app.command(&other, "SELECT 2"));
    let open = |event: &EventKind| matches!(event, EventKind::StatementFinished { summary, .. } if summary.in_transaction);
    assert!(events.iter().any(open), "still open");
    assert_eq!(app.ran(), ["SELECT 2"]);
}

#[test]
fn a_changed_profile_or_a_lost_session_ends_the_way_back() {
    let mut app = app();
    app.run("CREATE TEMPORARY TABLE x (a INT)");
    let orders = app.query(ORDERS);
    app.all(Command::CloseSession { tab: TabId(1) });
    // The result may be from a table that only the old session had.
    let events = app.follow(orders, 0, 1);
    assert_eq!(error(&events), &ServiceError::NoKey(NoKey::OtherSession));
    // One that held nothing can be replaced.
    let orders = app.query(ORDERS);
    app.all(Command::CloseSession { tab: TabId(1) });
    assert!(result(&app.follow(orders, 0, 1)).is_some());
    app.all(Command::CloseSession { tab: TabId(1) });
    app.all(Command::Disconnect { profile: ProfileId(app.profile.id.clone()) });
    app.profile.host = "other.example.com".into();
    app.save();
    let events = app.follow(orders, 0, 1);
    assert_eq!(error(&events), &ServiceError::NoKey(NoKey::OtherConnection));
}

#[test]
fn a_read_only_profile_follows_keys_too() {
    let mut app = app();
    app.profile.read_only = true;
    app.save();
    let orders = app.query(ORDERS);
    assert!(result(&app.follow(orders, 0, 1)).is_some());
}
