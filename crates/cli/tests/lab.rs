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
