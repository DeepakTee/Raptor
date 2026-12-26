//! The form, the questions while connecting and the tree, with a server that
//! exists only in memory.

use gpui_kit::{ClipboardItem, Entity};
use raptor_app::{
    Command, DbError, ErrorKind, Profile, ProfileId, Secret, SecretKind, Stage, TlsChoice,
    catalog::{CatalogDelta, test_support},
    samples::SampleServer,
};
use raptor_ui::{
    backend::Backend,
    connections::{ConnectionForm, Field},
    status::Link,
    workspace::Sheet,
};

use crate::support::{App, start_with};

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

pub(crate) fn start(server: &SampleServer) -> App {
    let root = folder();
    std::fs::write(root.path().join("ssh_config"), "Host bastion\n  HostName 192.0.2.1\n").unwrap();
    let setup = server.setup(root.path()).unwrap();
    start_with(root, setup)
}

/// An app that has a connection already, in use by the tab in front.
pub(crate) fn connected(server: &SampleServer) -> App {
    let mut app = start(server);
    let id = save(&mut app, "local-dev");
    app.view.update(app.cx, |view, cx| view.choose(id, cx));
    app.wait_for(&Link::On);
    app.draw();
    app
}

pub(crate) fn save(app: &mut App, name: &str) -> ProfileId {
    save_with(app, name, vec![(SecretKind::DatabasePassword, Secret::from(""))])
}

fn save_with(app: &mut App, name: &str, secrets: Vec<(SecretKind, Secret)>) -> ProfileId {
    let mut profile = Profile::new(name, "mysql", "127.0.0.1", 3306);
    profile.default_schema = Some("shop".into());
    let id = ProfileId(profile.id.clone());
    let command = Command::SaveProfile { profile: Box::new(profile), secrets };
    app.cx.update(|_, cx| Backend::send(cx, command, |_, _| {}));
    let saved = id.clone();
    app.wait("the profile", |view, cx| view.connections().read(cx).get(&saved).is_some());
    id
}

impl App {
    pub(crate) fn wait_for(&mut self, link: &Link) {
        self.wait("the connection", |view, _| view.status().link == *link);
    }

    fn form(&mut self) -> Entity<ConnectionForm> {
        self.view.read_with(self.cx, |view, _| match view.sheet() {
            Some(Sheet::Form(form)) => form.clone(),
            _ => panic!("the form is not open"),
        })
    }

    pub(crate) fn has_sheet(&mut self) -> bool {
        self.view.read_with(self.cx, |view, _| view.sheet().is_some())
    }

    fn field(&mut self, field: Field) -> String {
        let form = self.form();
        form.read_with(self.cx, |form, cx| form.text(field, cx))
    }

    fn fill(&mut self, field: Field, text: &str) {
        let (form, text) = (self.form(), text.to_owned());
        self.cx.update(|window, cx| form.update(cx, |form, cx| form.set(field, text, window, cx)));
    }

    fn problem(&mut self, field: Field) -> Option<String> {
        let form = self.form();
        form.read_with(self.cx, |form, _| form.problem(field).map(Into::into))
    }

    fn wait_form(&mut self, what: &str, mut done: impl FnMut(&ConnectionForm) -> bool) {
        let form = self.form();
        self.wait(what, |_, cx| done(form.read(cx)));
        self.draw();
    }

    fn test(&mut self) {
        let form = self.form();
        form.update(self.cx, |form, cx| form.test(cx));
    }

    pub(crate) fn act(&mut self, name: &str) {
        self.keys("cmd-shift-p");
        self.type_text(name);
        self.keys("enter");
        self.draw();
    }

    fn lines(&mut self) -> Vec<String> {
        self.view.read_with(self.cx, |view, cx| view.tree().read(cx).lines())
    }

    fn row(&mut self) -> String {
        let line = self.lines().into_iter().find(|line| line.starts_with('>'));
        line.unwrap_or_default().trim_start_matches(['>', ' ']).to_owned()
    }

    fn paste(&mut self, text: &str) {
        let item = ClipboardItem::new_string(text.into());
        self.cx.update(|_, cx| cx.write_to_clipboard(item));
        self.keys("cmd-v");
    }

    fn wait_question(&mut self) -> (String, Vec<String>) {
        self.wait("a question", |view, _| view.dialog().is_some());
        self.draw();
        self.question().unwrap()
    }
}

#[test]
fn from_the_first_start_to_a_schema_by_keyboard() {
    let server = SampleServer::default();
    server.with(|state| state.password = "right".into());
    let mut app = start(&server);
    // Without a connection, choosing one means making one.
    app.keys("cmd-k");
    for text in ["home", "localhost", "", "app", "wrong", "shop"] {
        app.type_text(text);
        app.keys("tab");
    }
    assert_eq!(app.field(Field::Port), "3306", "it is filled in");
    app.test();
    app.wait_form("the answer", |form| form.problem(Field::Password).is_some());
    assert!(app.problem(Field::Password).unwrap().contains("Access denied"));
    assert_eq!(app.field(Field::Password), "wrong", "nothing is lost");
    assert_eq!(app.field(Field::User), "app");
    app.fill(Field::Password, "right");
    assert_eq!(app.problem(Field::Password), None);
    app.test();
    app.wait_form("the answer", |form| form.message().is_some());
    let form = app.form();
    let message = form.read_with(app.cx, |form, _| form.message().unwrap().to_owned());
    assert_eq!(message, "It works. Server version 8.4.0-sample, not encrypted.");
    app.cx.update(|window, cx| form.update(cx, |form, cx| form.save(window, cx)));
    app.wait_for(&Link::On);
    assert!(!app.has_sheet());
    app.draw();
    let lines = app.lines();
    assert!(lines.contains(&"shop current".to_owned()), "{lines:?}");
    assert!(lines.iter().any(|line| line.trim().starts_with("customers")), "{lines:?}");
    // The editor knows it too.
    app.type_text("SELECT * FROM cust");
    app.wait("a suggestion", |view, cx| {
        let editor = view.editor(cx).unwrap();
        let labels = editor.read(cx).suggestions();
        labels.iter().any(|label| label.contains("customers"))
    });
}

#[test]
fn every_error_is_marked_where_it_can_be_fixed() {
    let server = SampleServer::default();
    let mut app = start(&server);
    app.act("new connection");
    app.fill(Field::Port, "0");
    app.test();
    assert!(app.problem(Field::Host).unwrap().contains("missing"));
    assert!(app.problem(Field::Port).unwrap().contains("65535"));
    app.fill(Field::Host, "db.example.com");
    app.fill(Field::Port, "3306");
    app.fill(Field::Password, "secret");
    for (error, field) in [
        (DbError::new(Stage::DatabaseReach, "No route"), Field::Host),
        (DbError::new(Stage::DatabaseReach, "No TLS").with_kind(ErrorKind::TlsRefused), Field::Tls),
        (DbError::new(Stage::DatabaseLogin, "Denied"), Field::Password),
    ] {
        let words = error.message.clone();
        server.with(|state| state.failures.push_back(error));
        app.test();
        app.wait_form("the error", |form| form.problem(field).is_some());
        assert!(app.problem(field).unwrap().contains(&words));
        assert_eq!(app.field(Field::Host), "db.example.com");
    }
    // Nothing is saved, and Escape leaves.
    app.keys("escape");
    assert!(!app.has_sheet());
    assert!(app.view.read_with(app.cx, |view, cx| view.connections().read(cx).all().is_empty()));
}

#[test]
fn a_pasted_uri_fills_the_form_and_hides_its_password() {
    let server = SampleServer::default();
    let mut app = start(&server);
    app.act("new connection");
    // Into the field for the host, where people put it.
    app.keys("tab");
    app.paste(
        "jdbc:mysql://db.example.com:3307/shop?user=app&password=s3cret&sslMode=PREFERRED&rewriteBatchedStatements=true",
    );
    app.wait("the form", |view, cx| match view.sheet() {
        Some(Sheet::Form(form)) => form.read(cx).text(Field::Uri, cx).contains("db.example.com"),
        _ => false,
    });
    assert_eq!(app.field(Field::Host), "db.example.com");
    assert_eq!(app.field(Field::Port), "3307");
    assert_eq!(app.field(Field::User), "app");
    assert_eq!(app.field(Field::Schema), "shop");
    assert_eq!(app.field(Field::Password), "s3cret");
    assert!(!app.field(Field::Uri).contains("s3cret"));
    let form = app.form();
    let (notes, tls) = form.read_with(app.cx, |form, _| (form.notes().join("\n"), form.tls()));
    assert!(notes.contains("rewriteBatchedStatements"), "{notes}");
    assert_eq!(tls, TlsChoice::RequireUnverified, "PREFERRED may not fall back");
    assert!(!notes.contains("s3cret"));
    // A wrong one with a password goes away as well.
    app.fill(Field::Host, "");
    app.paste("jdbc:mysql:loadbalance://a,b/shop?password=s3cret");
    app.wait_form("the problem", |form| form.problem(Field::Host).is_some());
    assert!(!app.field(Field::Host).contains("s3cret"));
}

#[test]
fn ssh_has_its_own_fields_and_offers_known_hosts() {
    let server = SampleServer::default();
    let mut app = start(&server);
    app.act("new connection");
    app.fill(Field::Host, "db.internal");
    let form = app.form();
    form.update(app.cx, |form, cx| form.use_ssh(true, cx));
    app.settle();
    app.draw();
    app.test();
    assert!(app.problem(Field::SshHost).unwrap().contains("missing"));
    let offered = form.read_with(app.cx, |form, _| form.hosts().to_vec());
    assert_eq!(offered, ["bastion"]);
}

#[test]
fn a_missing_password_is_asked_for() {
    let server = SampleServer::default();
    server.with(|state| state.password = "right".into());
    let mut app = start(&server);
    let id = save_with(&mut app, "local-dev", vec![]);
    app.view.update(app.cx, |view, cx| view.choose(id, cx));
    let (title, buttons) = app.wait_question();
    assert_eq!(title, "Enter the database password");
    assert_eq!(buttons, ["Connect", "Cancel"]);
    app.type_text("right");
    app.keys("enter");
    app.wait_for(&Link::On);
    assert_eq!(app.question(), None);
}

#[test]
fn a_question_goes_away_with_its_job() {
    let server = SampleServer::default();
    server.with(|state| state.password = "right".into());
    let mut app = start(&server);
    let id = save_with(&mut app, "local-dev", vec![]);
    app.view.update(app.cx, |view, cx| view.choose(id.clone(), cx));
    app.wait_question();
    let all = app.view.read_with(app.cx, |view, _| view.connections().clone());
    app.cx.update(|_, cx| raptor_ui::connections::Connections::stop(&all, &id, cx));
    app.wait("the end", |view, _| view.dialog().is_none());
    // The focus is back in the editor.
    app.type_text("x");
    assert_eq!(app.text(), "x");
}

#[test]
fn a_new_key_is_a_question_and_a_changed_one_is_the_end() {
    let server = SampleServer::default();
    let mut app = start(&server);
    let id = save(&mut app, "local-dev");
    let fingerprint = "SHA256:abc".to_owned();
    let unknown = ErrorKind::HostKeyUnknown { fingerprint };
    server.with(|state| {
        let error = |kind| DbError::new(Stage::SshReach, "bastion is new here").with_kind(kind);
        state.failures.extend([error(unknown), error(ErrorKind::HostKeyChanged)]);
    });
    app.view.update(app.cx, |view, cx| view.choose(id, cx));
    let (title, buttons) = app.wait_question();
    assert_eq!(title, "Do you trust this SSH server?");
    assert_eq!(buttons, ["Cancel", "Trust and Connect"]);
    app.keys("right enter");
    app.wait("the warning", |view, cx| {
        view.dialog().is_some_and(|dialog| dialog.read(cx).title().contains("has changed"))
    });
    assert_eq!(app.question().unwrap().1, ["Close"], "there is no way past it");
    app.keys("enter");
    assert_eq!(app.question(), None);
    let link = app.view.read_with(app.cx, |view, _| view.status().link.clone());
    assert!(matches!(link, Link::Broken(_)));
}

#[test]
fn the_tree_works_by_keyboard() {
    let mut app = connected(&SampleServer::default());
    app.keys("cmd-1 home");
    assert_eq!(app.row(), "billing");
    app.keys("down right right right");
    let lines = app.lines();
    let from =
        lines.iter().position(|line| line.trim_start_matches('>').trim().starts_with("customers"));
    let shown: Vec<_> =
        lines[from.unwrap()..].iter().take(5).map(|l| l.trim().to_owned()).collect();
    assert_eq!(shown[0], ">    customers Everybody who has bought something");
    assert!(shown[1].starts_with("id bigint"), "{shown:?}");
    assert!(lines.iter().any(|line| line.trim() == "More details 1"), "{lines:?}");
    // Out of it again, and up to the schema.
    app.keys("left left left left");
    assert_eq!(app.row(), "shop current");
    app.keys("left");
    assert_eq!(app.lines(), ["billing", ">shop current"]);
}

#[test]
fn the_filter_finds_tables_and_escape_ends_it() {
    let mut app = connected(&SampleServer::default());
    app.keys("cmd-1 cmd-f");
    app.type_text("ord");
    let lines = app.lines();
    assert!(lines.iter().any(|line| line.contains("order_items")));
    assert!(!lines.iter().any(|line| line.contains("customers")));
    app.keys("enter down");
    assert!(app.row().starts_with("orders"), "{:?}", app.lines());
    app.keys("escape");
    assert!(app.lines().iter().any(|line| line.contains("customers")));
    assert!(app.row().starts_with("orders"), "it stays selected");
}

#[test]
fn a_definition_is_read_when_somebody_looks() {
    let mut app = connected(&SampleServer::default());
    app.keys("cmd-p");
    app.type_text("paid");
    assert_eq!(app.labels(), ["paid_orders"]);
    app.keys("enter");
    assert!(app.row().starts_with("paid_orders"));
    app.keys("space");
    app.wait("the definition", |view, cx| match view.sheet() {
        Some(Sheet::Details(details)) => details.read(cx).source().is_some(),
        _ => false,
    });
    app.keys("escape");
    assert!(!app.has_sheet());
    app.keys("up");
    assert!(!app.row().starts_with("paid_orders"), "the tree has the focus again");
}

#[test]
fn unknown_details_are_shown() {
    let mut app = connected(&SampleServer::default());
    app.keys("cmd-p");
    app.type_text("customers");
    app.keys("enter space");
    let lines = app.view.read_with(app.cx, |view, cx| match view.sheet() {
        Some(Sheet::Details(details)) => details.read(cx).lines().to_vec(),
        _ => panic!("no details"),
    });
    assert!(lines.contains(&("Engine".into(), "InnoDB".into())), "{lines:?}");
}

#[test]
fn a_schema_says_while_it_is_not_loaded() {
    let server = SampleServer::default();
    let (open, gate) = async_channel::bounded(1);
    server.with(|state| state.gate = Some(gate));
    let mut app = start(&server);
    let id = save(&mut app, "local-dev");
    app.view.update(app.cx, |view, cx| view.choose(id, cx));
    app.wait("the names", |view, cx| !view.tree().read(cx).is_empty());
    let lines = app.lines();
    assert!(lines.contains(&"shop names only".to_owned()), "{lines:?}");
    assert_eq!(app.view.read_with(app.cx, |view, _| view.status().link.clone()), Link::Loading);
    app.keys("cmd-p");
    app.type_text("orders");
    app.keys("enter");
    assert!(app.lines().iter().any(|line| line.contains("not loaded yet")));
    // The editor already suggests tables, and columns as soon as they are here.
    app.keys("cmd-2");
    app.type_text("SELECT * FROM ord");
    let suggests = |view: &raptor_ui::workspace::Workspace, cx: &gpui_kit::App, name: &str| {
        let suggestions = view.editor(cx).unwrap().read(cx).suggestions();
        suggestions.iter().any(|label| label.contains(name))
    };
    app.wait("a table", |view, cx| suggests(view, cx, "orders"));
    drop(open);
    app.wait_for(&Link::On);
    assert!(!app.lines().iter().any(|line| line.contains("not loaded yet")));
    app.type_text("ers WHERE stat");
    app.wait("a column", |view, cx| suggests(view, cx, "status"));
}

#[test]
fn each_tab_has_its_own_connection_and_schema() {
    let mut app = connected(&SampleServer::default());
    let other = save(&mut app, "staging");
    app.keys("cmd-shift-k");
    app.type_text("billing");
    app.keys("enter");
    let schema = |app: &mut App| {
        app.view.read_with(app.cx, |view, _| {
            let status = view.status();
            (status.profile.as_ref().unwrap().name.clone(), status.schema.clone().unwrap())
        })
    };
    assert_eq!(schema(&mut app), ("local-dev".into(), "billing".into()));
    app.keys("cmd-t");
    app.wait("a tab", |view, cx| view.tabs().read(cx).titles().len() == 2);
    app.keys("cmd-k");
    assert_eq!(app.labels(), ["local-dev", "staging", "New Connection"]);
    app.type_text("stag");
    app.keys("enter");
    app.wait("the other", |view, cx| view.connections().read(cx).state(&other).link == Link::On);
    assert_eq!(schema(&mut app), ("staging".into(), "shop".into()));
    app.keys("ctrl-tab");
    assert_eq!(schema(&mut app), ("local-dev".into(), "billing".into()));
}

#[test]
fn a_connection_is_deleted_only_after_a_question() {
    let mut app = connected(&SampleServer::default());
    app.act("edit connection");
    assert_eq!(app.field(Field::Name), "local-dev");
    let ask = |app: &mut App| {
        let form = app.form();
        form.update(app.cx, |form, cx| form.delete(cx));
        app.wait_question()
    };
    assert_eq!(ask(&mut app).1, ["Cancel", "Delete"]);
    app.keys("enter");
    assert!(app.has_sheet(), "Enter does no harm");
    ask(&mut app);
    app.keys("right enter");
    app.wait("the end", |view, cx| view.connections().read(cx).all().is_empty());
    assert!(!app.has_sheet());
}

#[test]
fn five_thousand_tables_draw_within_a_frame() {
    let server = SampleServer::default();
    let large: CatalogDelta = test_support::large();
    server.with(|state| state.schemas = large);
    let mut app = start(&server);
    let id = save(&mut app, "large");
    app.view.update(app.cx, |view, cx| view.choose(id, cx));
    app.wait_for(&Link::On);
    app.keys("cmd-p");
    assert_eq!(app.labels().len(), test_support::LARGE_TABLES);
    app.keys("enter end home pagedown");
    // Generous, because this runs without optimization. See the report.
    let start = std::time::Instant::now();
    for _ in 0..20 {
        app.keys("down");
    }
    assert!(start.elapsed().as_millis() / 20 < 100, "{:?}", start.elapsed() / 20);
}

#[test]
fn the_form_offers_every_kind_of_database() {
    let root = folder();
    let setup = SampleServer::default().setup(root.path()).unwrap();
    let engines = raptor_app::Setup::default().engines;
    let mut app = start_with(root, raptor_app::Setup { engines, ..setup });
    app.act("new connection");
    let form = app.form();
    assert_eq!(form.read_with(app.cx, |form, _| form.engine().to_owned()), "mysql");
    let choose = |app: &mut App, name: &'static str| {
        let form = app.form();
        app.cx.update(|window, cx| {
            form.update(cx, |form, cx| form.choose_engine(name, window, cx));
        });
        app.draw();
    };
    choose(&mut app, "postgres");
    assert_eq!(app.field(Field::Port), "5432");
    // A port of the user's own stays.
    app.fill(Field::Port, "6000");
    choose(&mut app, "mysql");
    assert_eq!(app.field(Field::Port), "6000");
    // The name has the focus at first, and the host comes next.
    app.keys("tab");
    app.paste("postgresql://app@db.example.com/lab?currentSchema=shop");
    app.wait_form("the URI", |form| form.engine() == "postgres");
    for (field, text) in [
        (Field::Host, "db.example.com"),
        (Field::Port, "5432"),
        (Field::Database, "lab"),
        (Field::Schema, "shop"),
    ] {
        assert_eq!(app.field(field), text);
    }
}
