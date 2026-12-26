//! The real binary against the lab's servers: scripts/db-tests.sh

#![allow(dead_code)]

#[path = "../../../testlab/lab.rs"]
mod lab;

use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

use tempfile::TempDir;

/// A folder for the tool's files, which is also the home folder with `.ssh`.
fn home(profiles: &str) -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(folder.path().join("config")).unwrap();
    let text = format!("version = 1\n{profiles}");
    fs::write(folder.path().join("config/profiles.toml"), text).unwrap();
    folder
}

fn profile(host: &str, port: u16, rest: &str) -> String {
    let ca = lab::authority();
    format!(
        "[[profile]]\nid = 'lab'\nname = 'Lab'\nengine = 'mysql'\nhost = '{host}'\nport = {port}\n\
         user = 'app'\ndefault_schema = 'shop'\n[profile.tls]\nca_file = '{}'\n{rest}",
        ca.display()
    )
}

/// Runs the tool, and types `answers`.
fn run(home: &Path, answers: &[&str], arguments: &[&str]) -> Output {
    let mut tool = Command::new(env!("CARGO_BIN_EXE_raptor-cli"))
        .arg("--folder")
        .arg(home)
        .args(arguments)
        .env("HOME", home)
        .env_remove("SSH_AUTH_SOCK")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The tool may stop before it has read everything.
    let _ = tool.stdin.take().unwrap().write_all((answers.join("\n") + "\n").as_bytes());
    tool.wait_with_output().unwrap()
}

fn labels(home: &Path, answers: &[&str], source: &[&str], sql: &str) -> Vec<String> {
    let output = run(home, answers, &[&["complete"], source, &["--json", sql]].concat());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    assert!(!error.contains(lab::APP.1));
    let list: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let items = list["items"].as_array().unwrap();
    items.iter().map(|i| i["label"].as_str().unwrap().to_owned()).collect()
}

/// What a name stands for in the schema that a real server has.
fn defines(home: &Path, answers: &[&str], source: &[&str], cases: &[(&str, &str)]) {
    for (sql, expected) in cases {
        let output = run(home, answers, &[&["define"], source, &[*sql]].concat());
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), *expected, "{sql}");
        assert_eq!(output.status.success(), !expected.is_empty(), "{sql}");
    }
}

/// The same questions as for the sample catalog.
fn check(home: &Path, answers: &[&str], source: &[&str]) {
    let joins = labels(home, answers, source, "SELECT * FROM orders o JOIN |");
    assert!(joins[..3].contains(&"invoices".into()), "from another schema: {joins:?}");
    assert_eq!(joins[0], "customers");
    // Trusted from now on, so only the passwords are asked for.
    let answers = answers.strip_suffix(&["yes"]).unwrap_or(answers);
    let on = labels(home, answers, source, "SELECT * FROM orders o JOIN customers c ON |");
    assert_eq!(on[0], "o.customer_id = c.id");
    let columns = labels(home, answers, source, "SELECT c.| FROM customers c");
    assert_eq!(columns[..2], ["id", "name"]);
    let values = labels(home, answers, source, "SELECT * FROM orders WHERE status = |");
    assert_eq!(values[..3], ["'new'", "'paid'", "'sent'"]);
    let cases = [
        ("SELECT o.sta|tus FROM orders o", "column shop.orders.status"),
        ("SELECT * FROM billing.inv|oices", "table billing.invoices"),
        ("SELECT i|d FROM orders, customers", ""),
        ("SELECT cou|nt(*) FROM orders", ""),
    ];
    defines(home, answers, source, &cases);
}

#[test]
fn a_saved_profile_directly() {
    let home = home(&profile("127.0.0.1", lab::port("MYSQL84"), ""));
    check(home.path(), &[lab::APP.1], &["--profile", "Lab"]);
    // The cache holds the schema now, but no secret.
    let cache = fs::read_dir(home.path().join("cache")).unwrap().count();
    assert_eq!(cache, 1);
}

#[test]
fn a_jdbc_uri_on_every_version() {
    for server in ["MYSQL80", "MYSQL84", "MYSQL97"] {
        let home = home("");
        let port = lab::port(server);
        let uri = format!("jdbc:mysql://127.0.0.1:{port}/shop?user=app&sslMode=REQUIRED");
        check(home.path(), &[lab::APP.1], &["--uri", &uri]);
    }
}

fn through_ssh(login: &str) -> String {
    let ssh = format!(
        "[profile.ssh]\nhost = '127.0.0.1'\nport = {}\nuser = '{}'\nlogin = {login}\n",
        lab::port("SSH"),
        lab::SSH_USER
    );
    // No port of this server is open on this Mac.
    profile("hidden", 3306, &ssh)
}

#[test]
fn through_ssh_with_a_key_and_with_a_password() {
    let key = format!("{{ key-file = '{}' }}", lab::ssh_file("client_plain").display());
    let home1 = home(&through_ssh(&key));
    check(home1.path(), &[lab::APP.1, "yes"], &["--profile", "Lab"]);
    let home2 = home(&through_ssh("'password'"));
    // Connecting asks in this order: SSH password, database password, host key.
    let output = run(
        home2.path(),
        &[lab::SSH_PASSWORD, lab::APP.1, "yes"],
        &["complete", "--profile", "Lab", "SELECT * FROM billing.|"],
    );
    let (text, error) =
        (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(text.starts_with("invoices"), "{text}{error}");
}

#[test]
fn a_locked_key_asks_for_its_passphrase() {
    let key = format!("{{ key-file = '{}' }}", lab::ssh_file("client_locked").display());
    let home = home(&through_ssh(&key));
    let output = run(
        home.path(),
        &[lab::APP.1, "yes", lab::KEY_PASSPHRASE],
        &["complete", "--profile", "Lab", "SELECT * FROM billing.|"],
    );
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    assert!(error.contains("Passphrase of the SSH key"));
}

#[test]
fn a_host_that_the_user_does_not_trust_is_left_alone() {
    let key = format!("{{ key-file = '{}' }}", lab::ssh_file("client_plain").display());
    let home = home(&through_ssh(&key));
    let arguments = ["complete", "--profile", "Lab", "SELECT |"];
    let output = run(home.path(), &[lab::APP.1, "no"], &arguments);
    assert!(!output.status.success());
    assert!(!home.path().join(".ssh/known_hosts").exists());
}

fn output(home: &Path, answers: &[&str], arguments: &[&str]) -> (bool, String, String) {
    let output = run(home, answers, arguments);
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (output.status.success(), text(&output.stdout), text(&output.stderr))
}

#[test]
fn statements_run_through_the_same_gate() {
    let writes = home(&profile("localhost", lab::port("MYSQL84"), ""));
    let sql = "SELECT id, email FROM customers WHERE id > 1 ORDER BY id; SELECT 1 AS a";
    let arguments = ["run", "--profile", "Lab", "--limit", "1", sql];
    let (ok, shown, notes) = output(writes.path(), &[lab::APP.1], &arguments);
    assert!(ok, "{notes}");
    assert_eq!(shown, "id,email\n2,b@example.com\na\n1\n");
    assert!(notes.contains("There are more rows."), "{notes}");

    // Nobody agrees, so nothing changes.
    let unsafe_one = "DELETE FROM lab.stock";
    let arguments = ["run", "--profile", "Lab", unsafe_one];
    let (ok, _, notes) = output(writes.path(), &["no"], &arguments);
    assert!(!ok && notes.contains(unsafe_one) && notes.contains("Nothing was run."), "{notes}");

    let error = output(writes.path(), &[lab::APP.1], &["run", "--profile", "Lab", "SELECT x"]);
    assert!(!error.0 && error.2.contains("1054"), "{}", error.2);

    let text = profile("localhost", lab::port("MYSQL84"), "")
        .replace("[profile.tls]", "read_only = true\n[profile.tls]");
    let arguments = ["run", "--profile", "Lab", "SELECT 1; DELETE FROM lab.stock WHERE qty = 1"];
    let (ok, shown, notes) = output(home(&text).path(), &[], &arguments);
    assert!(!ok && shown.is_empty() && notes.contains("read-only"), "{notes}");
}

/// The same questions as for MySQL, and what only PostgreSQL has.
fn check_postgres(home: &Path, answers: &[&str], source: &[&str]) {
    let joins = labels(home, answers, source, "SELECT * FROM orders o JOIN |");
    assert_eq!(joins[0], "customers");
    assert!(joins[..3].contains(&"invoices".into()), "from another schema: {joins:?}");
    let answers = answers.strip_suffix(&["yes"]).unwrap_or(answers);
    let on = labels(home, answers, source, "SELECT * FROM orders o JOIN customers c ON |");
    assert_eq!(on[0], "o.customer_id = c.id");
    let columns = labels(home, answers, source, "SELECT g.| FROM \"group\" g");
    assert!(columns.contains(&"\"Mixed Case\"".into()) || columns.contains(&"Mixed Case".into()));
    // Aggregates come from the server's own catalog, as all functions do.
    for (typed, function) in [("cou", "count"), ("lab", "label"), ("string_a", "string_agg")] {
        let found = labels(home, answers, source, &format!("SELECT {typed}| FROM orders"));
        assert!(found.iter().any(|l| l.starts_with(function)), "{function}: {found:?}");
    }
    let cases = [
        ("SELECT o.cust|omer_id FROM orders o", "column shop.orders.customer_id"),
        ("SELECT rel|name FROM pg_class", "column pg_catalog.pg_class.relname"),
        ("SELECT * FROM billing.inv|oices", "table billing.invoices"),
        ("SELECT * FROM inv|oices", ""),
        ("SELECT i|d FROM orders, customers", ""),
        ("SELECT cou|nt(*) FROM orders", ""),
    ];
    defines(home, answers, source, &cases);
}

#[test]
fn a_postgres_uri_on_every_version() {
    // Side by side, because reading a whole schema takes a moment.
    std::thread::scope(|scope| {
        for (server, tls) in
            [("PG90", "disable"), ("PG96", "require"), ("PG14", "require"), ("PG18", "require")]
        {
            scope.spawn(move || {
                let home = home("");
                let port = lab::port(server);
                let uri = format!(
                    "postgresql://app@127.0.0.1:{port}/lab?currentSchema=shop&sslmode={tls}"
                );
                check_postgres(home.path(), &[lab::APP.1], &["--uri", &uri]);
                let sql = "SELECT id, name FROM customers ORDER BY id LIMIT 1; SELECT 1::text";
                let arguments = ["run", "--uri", &uri, sql];
                let (ok, shown, notes) = output(home.path(), &[lab::APP.1], &arguments);
                assert!(ok, "{server}: {notes}");
                assert_eq!(shown, "id,name\n1,Example A\ntext\n1\n", "{server}");
            });
        }
    });
}

fn postgres_profile(host: &str, port: u16, rest: &str) -> String {
    profile(host, port, rest).replace("engine = 'mysql'", "engine = 'postgres'\ndatabase = 'lab'")
}

#[test]
fn postgres_through_ssh_with_its_certificate_checked() {
    let key = format!("{{ key-file = '{}' }}", lab::ssh_file("client_plain").display());
    let ssh = format!(
        "[profile.ssh]\nhost = '127.0.0.1'\nport = {}\nuser = '{}'\nlogin = {key}\n",
        lab::port("SSH"),
        lab::SSH_USER
    );
    let home = home(&postgres_profile("pg18", 5432, &ssh));
    check_postgres(home.path(), &[lab::APP.1, "yes"], &["--profile", "Lab"]);
}

#[test]
fn postgres_statements_run_through_the_same_gate() {
    let writes = home(&postgres_profile("localhost", lab::port("PG14"), ""));
    let unsafe_one = "DELETE FROM shop.numbers";
    let arguments = ["run", "--profile", "Lab", unsafe_one];
    let (ok, _, notes) = output(writes.path(), &["no"], &arguments);
    assert!(!ok && notes.contains(unsafe_one) && notes.contains("Nothing was run."), "{notes}");

    let error = output(writes.path(), &[lab::APP.1], &["run", "--profile", "Lab", "SELECT x"]);
    assert!(!error.0 && error.2.contains("42703"), "{}", error.2);

    let text = postgres_profile("localhost", lab::port("PG14"), "")
        .replace("[profile.tls]", "read_only = true\n[profile.tls]");
    let sql = "SELECT 1; WITH gone AS (DELETE FROM numbers RETURNING n) SELECT * FROM gone";
    let arguments = ["run", "--profile", "Lab", sql];
    let (ok, shown, notes) = output(home(&text).path(), &[], &arguments);
    assert!(!ok && shown.is_empty() && notes.contains("read-only"), "{notes}");
}

/// Something that would run a statement of its own if it left its quotes.
const EVIL: &str = r"it\'s \'; DELETE FROM shop.customers; -- /* \";

#[test]
fn values_arrive_as_they_are_on_every_server() {
    let mysql = ["MYSQL80", "MYSQL84", "MYSQL97"].map(|server| {
        let uri = format!("jdbc:mysql://127.0.0.1:{}/shop?user=app", lab::port(server));
        let set = "SET sql_mode = 'NO_BACKSLASH_ESCAPES,ANSI_QUOTES'";
        (server, uri + "&sslMode=REQUIRED", set, "?")
    });
    let postgres =
        [("PG90", "disable"), ("PG96", "require"), ("PG14", "require"), ("PG18", "require")];
    let postgres = postgres.map(|(server, tls)| {
        let port = lab::port(server);
        let uri = format!("postgresql://app@127.0.0.1:{port}/lab?currentSchema=shop&sslmode={tls}");
        (server, uri, "SET standard_conforming_strings = off", "$1")
    });
    std::thread::scope(|scope| {
        for (server, uri, set, mark) in mysql.into_iter().chain(postgres) {
            scope.spawn(move || {
                let home = home("");
                // With and without backslash escapes in one session.
                let sql = format!(
                    "SELECT :evil AS a; {set}; SELECT :evil AS a; \
                     SELECT id, 1-:n AS m FROM customers WHERE id = {mark} AND :none IS NULL"
                );
                let evil = format!("evil={EVIL}");
                let values = ["--value", &evil, "--number", "n=-5", "--number", "1=2"];
                let source = ["run", "--uri", &uri, "--null", "none"];
                let run = |rest: &[&str]| {
                    output(home.path(), &[lab::APP.1], &[&source, rest, &[&sql]].concat())
                };
                let (ok, shown, notes) = run(&values);
                assert!(ok, "{server}: {notes}");
                assert_eq!(shown, format!("a\n{EVIL}\na\n{EVIL}\nid,m\n2,6\n"), "{server}");

                let (ok, shown, notes) = run(&values[..4]);
                let missing = format!("missing for {}", mark.replace('?', "?1"));
                assert!(!ok && shown.is_empty() && notes.contains(&missing), "{server}: {notes}");
                let (ok, _, notes) = run(&["--number", "n=1 OR 1", "--value", "x=secret"]);
                assert!(!ok && notes.contains("no placeholder `x`"), "{server}: {notes}");
                assert!(!notes.contains("secret"), "{server}: {notes}");
            });
        }
    });
}

#[test]
fn a_filled_statement_passes_the_same_gate() {
    for text in [
        profile("localhost", lab::port("MYSQL84"), ""),
        postgres_profile("localhost", lab::port("PG14"), ""),
    ] {
        let writes = home(&text);
        let sql = "UPDATE customers SET name = :name";
        let arguments = ["run", "--profile", "Lab", "--value", "name=x' WHERE '1", sql];
        let (ok, _, notes) = output(writes.path(), &["no"], &arguments);
        assert!(!ok && notes.contains("Nothing was run."), "{notes}");
        assert!(notes.contains("SET name = 'x'' WHERE ''1'"), "what would run: {notes}");

        let reads = home(&text.replace("[profile.tls]", "read_only = true\n[profile.tls]"));
        let sql = "DELETE FROM customers WHERE id = :id";
        let arguments = ["run", "--profile", "Lab", "--number", "id=1", sql];
        let (ok, _, notes) = output(reads.path(), &[], &arguments);
        assert!(!ok && notes.contains("read-only"), "{notes}");
    }
}

#[test]
fn a_plan_is_printed_and_nothing_runs() {
    for (server, uri) in [
        ("MYSQL84", "mysql://app@127.0.0.1:{}/shop?sslMode=REQUIRED"),
        ("PG18", "postgresql://app@127.0.0.1:{}/lab?currentSchema=shop&sslmode=require"),
    ] {
        let home = home("");
        let uri = uri.replace("{}", &lab::port(server).to_string());
        let explain = |rest: &[&str]| {
            let arguments = [&["explain", "--uri", &uri], rest].concat();
            output(home.path(), &[lab::APP.1], &arguments)
        };
        let sql = "SELECT * FROM customers WHERE name = :who";
        let (ok, shown, notes) = explain(&["--value", "who=x", sql]);
        assert!(ok && shown.contains("customers") && shown.contains("FULL SCAN"), "{shown}{notes}");
        let (ok, shown, notes) = explain(&["--run", "SELECT * FROM customers"]);
        assert!(ok && shown.contains("real rows"), "{server}: {shown}{notes}");
        let (ok, shown, _) = explain(&["--text", "DELETE FROM customers"]);
        assert!(ok && shown.trim_start().starts_with(['{', '[']), "{server}: {shown}");
        let (ok, shown, notes) = explain(&["DROP TABLE customers"]);
        assert!(!ok && shown.is_empty() && notes.contains("no plan"), "{server}: {notes}");
        let (ok, ..) = explain(&["--limit", "1", "SELECT 1"]);
        assert!(!ok);

        // It does not exist, so the server's error shows that it was asked.
        let sql = "SELECT shop.nobody_knows(1)";
        for (answer, said) in [("no", "Nothing was sent."), ("yes", "nobody_knows")] {
            let arguments = ["explain", "--uri", &uri, sql];
            // The question comes before the tool connects.
            let answers = [answer, lab::APP.1];
            let (ok, shown, notes) = output(home.path(), &answers, &arguments);
            assert!(!ok && shown.is_empty() && notes.contains("Type `yes`"), "{server}: {notes}");
            assert!(notes.contains(said), "{server}: {notes}");
        }
    }
}

#[test]
fn rows_are_printed_in_a_format_to_choose() {
    let mysql = home(&profile("127.0.0.1", lab::port("MYSQL84"), ""));
    let postgres = home(&postgres_profile("localhost", lab::port("PG14"), ""));
    let print = |home: &TempDir, sql: &str, options: &[&str]| {
        let arguments = [&["run", "--profile", "Lab"], options, &[sql]].concat();
        output(home.path(), &[lab::APP.1], &arguments).1
    };
    let sql = "SELECT 1 AS id, NULL AS note";
    assert_eq!(print(&mysql, sql, &["--format", "tsv"]), "id\tnote\n1\t\n");
    assert_eq!(print(&mysql, sql, &["--no-names"]), "1,\n");
    assert_eq!(
        print(&postgres, sql, &["--format", "json"]),
        "[\n  {\"id\": 1, \"note\": null}\n]\n"
    );
    // Names and bytes as the server of the rows writes them.
    let insert = ["--format", "insert"];
    assert_eq!(
        print(&mysql, "SELECT x'00FF' AS `two words`", &insert),
        "INSERT INTO table_name (`two words`) VALUES\n  (X'00FF');\n"
    );
    let sql = "SELECT '\\x00ff'::bytea AS \"two words\"";
    let expected = "INSERT INTO table_name (\"two words\") VALUES\n  (E'\\\\x00ff'::bytea);\n";
    assert_eq!(print(&postgres, sql, &insert), expected);
    let wrong = ["run", "--profile", "Lab", "--format", "xml", "SELECT 1"];
    assert!(output(mysql.path(), &[], &wrong).2.contains("one of csv, tsv"));
}
