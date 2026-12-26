//! Nothing private in our files, and no password on the wire.

use std::{
    fs,
    path::{Path, PathBuf},
};

use raptor_app::*;

use crate::*;

fn contains(bytes: &[u8], text: &str) -> bool {
    bytes.windows(text.len()).any(|window| window == text.as_bytes())
}

#[test]
fn no_password_crosses_the_far_side_of_a_tunnel_in_clear() {
    let _server = ssh_server();
    lab::run(&["capture-start"]);
    let app = app();
    let mut profile = through_ssh("notls");
    profile.tls.mode = TlsChoice::Off;
    let open = app.connect(&profile);
    let encrypted = app.connect(&through_ssh("hidden"));
    let refused = app.connect(&through_ssh("notls"));
    lab::run(&["capture-stop"]);
    assert!(finished(&open) && finished(&encrypted));
    failure(&refused);
    let capture = fs::read(lab::folder().join("run/capture.pcap")).unwrap();
    // The capture does see what is sent in clear.
    assert!(contains(&capture, "information_schema") && contains(&capture, lab::APP.0));
    assert!(!contains(&capture, lab::APP.1));
}

fn every_file(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            every_file(&path, found);
        } else {
            found.push(path);
        }
    }
}

#[test]
fn planted_markers_reach_no_file() {
    let _server = ssh_server();
    let secrets = ["MARKER-password", "MARKER-ssh-password", lab::KEY_PASSPHRASE, lab::APP.1];
    let private = ["MARKER-host", "MARKER-user", "MARKER-sql"];
    let kinds = [SecretKind::DatabasePassword, SecretKind::SshPassword, SecretKind::KeyPassphrase];
    let typed = kinds.into_iter().zip(secrets.map(String::from)).collect();
    let mut app = App { passwords: typed, ..app() };
    record_crashes(&Folders::inside(app.home.path()).unwrap());
    let mut seen = String::new();

    // Failures at each step, with everything private in the profile.
    let mut nowhere = direct("MARKER-host.invalid", 3306);
    nowhere.user = "MARKER-user".into();
    let mut denied = direct("127.0.0.1", lab::port("MYSQL84"));
    denied.user = "MARKER-user".into();
    let mut ssh = through_ssh("MARKER-host.invalid");
    let mut ssh_denied = through_ssh("hidden");
    let locked = SshLogin::KeyFile(lab::ssh_file("client_locked"));
    ssh.ssh.as_mut().unwrap().login = locked;
    ssh_denied.ssh.as_mut().unwrap().login = SshLogin::Password;
    for profile in [&nowhere, &denied, &ssh, &ssh_denied] {
        let events = app.connect(profile);
        failure(&events);
        seen += &format!("{events:?} {profile:?}");
    }

    // A profile that works, with a cache on disk and SQL that names a marker.
    app.passwords[0].1 = lab::APP.1.into();
    let works = direct("127.0.0.1", lab::port("MYSQL84"));
    assert!(finished(&app.connect(&works)));
    let sql = "CREATE TABLE shop.`MARKER-sql` (a INT DEFAULT 'MARKER-sql')";
    app.ok(Command::Complete {
        profile: Some(id(&works)),
        current_schema: Some("shop".into()),
        text: sql.into(),
        cursor: 3,
        document_version: 1,
        trigger: CompletionTrigger::Invoked,
    });
    for text in
        ["SELECT 'MARKER-sql'", "SELECT `MARKER-sql`", "CREATE TABLE `MARKER-sql`.t (a INT)"]
    {
        let events = app.run(Command::Run {
            tab: TabId(1),
            profile: id(&works),
            current_schema: None,
            text: text.into(),
            part: RunPart::All,
            values: Vec::new(),
            approved: Vec::new(),
        });
        seen += &format!("{events:?}");
    }
    app.ok(Command::Disconnect { profile: id(&works) });

    // A crash whose text quotes all of it.
    let crash = std::thread::spawn(|| panic!("MARKER-password MARKER-host MARKER-sql"));
    assert!(crash.join().is_err());

    let mut files = Vec::new();
    for folder in ["config", "data", "cache", "logs"] {
        every_file(&app.home.path().join(folder), &mut files);
    }
    let names: Vec<_> = files.iter().map(|f| f.file_name().unwrap().to_str().unwrap()).collect();
    for expected in ["profiles.toml", "app.log", "crash.log"] {
        assert!(names.contains(&expected), "{names:?}");
    }
    assert!(names.iter().any(|n| n.ends_with(".catalog")), "{names:?}");
    for file in &files {
        let bytes = fs::read(file).unwrap();
        for secret in secrets {
            assert!(!contains(&bytes, secret), "{secret} in {}", file.display());
        }
        // Hosts and users belong in the profiles, and nowhere else.
        let allowed = file.ends_with("config/profiles.toml");
        // SQL belongs in the history, and nowhere else.
        let history = file.ends_with("data/history.jsonl");
        for text in private {
            let found = contains(&bytes, text);
            let expected = if text == "MARKER-sql" { history } else { allowed };
            assert!(!found || expected, "{text} in {}", file.display());
        }
    }
    assert!(!seen.contains("MARKER"), "{seen}");
    let _ = std::panic::take_hook();
}
