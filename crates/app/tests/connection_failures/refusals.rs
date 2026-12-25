//! Servers that must be refused, and failures that must say what went wrong.

use raptor_app::*;

use crate::*;

#[test]
fn verified_through_a_tunnel_on_every_version() {
    let _server = ssh_server();
    let app = app();
    for host in ["mysql80", "mysql84", "mysql97"] {
        let events = app.connect(&through_ssh(host));
        assert!(finished(&events), "{events:?}");
        let encrypted =
            events.iter().any(|e| matches!(e, EventKind::Connected { encrypted: true, .. }));
        assert!(encrypted, "{host}");
    }
}

#[test]
fn servers_without_tls_or_with_another_name_are_refused() {
    let _server = ssh_server();
    let app = app();
    for (profile, expected) in [
        (direct("127.0.0.1", lab::port("NOTLS")), "does not offer"),
        (direct("127.0.0.1", lab::port("WRONGHOST")), "another host name"),
        (through_ssh("notls"), "does not offer"),
        (through_ssh("wronghost"), "another host name"),
        // Its certificate is good for 127.0.0.1, where the tunnel ends, but not for
        // the name that Docker gives it (CON-2).
        (through_ssh("raptor-testlab-mysql84-1"), "another host name"),
    ] {
        let events = app.connect(&profile);
        let error = failure(&events);
        assert_eq!((error.stage, &error.kind), (Stage::DatabaseReach, &ErrorKind::TlsRefused));
        assert!(error.message.contains(expected), "{error}");
        assert!(!events.iter().any(|e| matches!(e, EventKind::Connected { .. })));
    }
}

#[test]
fn a_changed_ssh_key_is_refused_without_a_question() {
    let _server = ssh_server();
    let app = app();
    let profile = through_ssh("hidden");
    let events = app.connect(&profile);
    assert!(asked(&events) && finished(&events));
    let known = std::fs::read(app.known_hosts()).unwrap();

    lab::run(&["rotate-host-key"]);
    // While connected, when the connection has to be opened again.
    lab::run(&["drop-ssh", "ssh"]);
    let again = app.refresh(&profile, IntrospectScope::AllSchemas);
    // And on the first connection after a new start.
    let App { service, home, .. } = app;
    drop(service);
    let app = app_in(home);
    let first = app.connect(&profile);
    lab::run(&["restore-host-key"]);

    for events in [again, first] {
        let error = failure(&events);
        assert_eq!((error.stage, &error.kind), (Stage::SshReach, &ErrorKind::HostKeyChanged));
        assert!(!asked(&events), "there must be no way to accept it");
    }
    assert_eq!(std::fs::read(app.known_hosts()).unwrap(), known);
}

#[test]
fn an_ssh_server_that_the_user_does_not_trust_gets_no_login() {
    let _server = ssh_server();
    let app = App { trusting: false, ..app() };
    let events = app.connect(&through_ssh("hidden"));
    assert!(asked(&events));
    assert_eq!(events.last(), Some(&EventKind::Failed(ServiceError::Cancelled)));
    assert!(!app.known_hosts().exists());
}

#[test]
fn few_privileges_and_lower_case_names() {
    for server in VERSIONS {
        let password = (SecretKind::DatabasePassword, lab::READER.1.to_owned());
        let app = App { passwords: vec![password], ..app() };
        let mut profile = direct("127.0.0.1", lab::port(server));
        profile.user = lab::READER.0.into();
        assert!(finished(&app.connect(&profile)));
        assert!(app.has(&profile, "shop", "orders"));
        assert!(app.service.catalog(&id(&profile)).unwrap().schema("billing").is_none());
    }
    let app = app();
    let profile = direct("127.0.0.1", lab::port("LOWERCASE"));
    assert!(finished(&app.connect(&profile)));
    assert!(app.has(&profile, "SHOP", "Orders"));
}

#[test]
fn every_failure_names_its_step_and_helps() {
    let _server = ssh_server();
    let app = app();
    // Trusted from here on.
    assert!(finished(&app.connect(&through_ssh("hidden"))));
    let local = || direct("127.0.0.1", lab::port("MYSQL84"));
    let change = |mut profile: Profile, change: fn(&mut Profile)| {
        change(&mut profile);
        profile
    };
    let ssh = |change: fn(&mut SshProfile)| {
        let mut profile = through_ssh("hidden");
        profile.ssh.as_mut().map(change);
        profile
    };
    use Stage::*;
    for (what, profile, stage) in [
        ("closed port", change(local(), |p| p.port = 1), DatabaseReach),
        ("no such host", change(local(), |p| p.host = "nowhere.invalid".into()), DatabaseReach),
        ("no such user", change(local(), |p| p.user = "nobody".into()), DatabaseLogin),
        ("no CA file", change(local(), |p| p.tls.ca_file = Some("/none".into())), DatabaseReach),
        ("bad time zone", change(local(), |p| p.time_zone = Some("Mars".into())), DatabaseLogin),
        ("SSH port", ssh(|s| s.port = 1), SshReach),
        ("SSH host", ssh(|s| s.host = "nowhere.invalid".into()), SshReach),
        ("SSH user", ssh(|s| s.user = "nobody".into()), SshLogin),
        ("no key", ssh(|s| s.login = raptor_app::SshLogin::KeyFile("/none".into())), SshLogin),
        ("SSH password", ssh(|s| s.login = raptor_app::SshLogin::Password), SshLogin),
        ("no agent", ssh(|s| s.login = raptor_app::SshLogin::Agent), SshLogin),
        ("host behind SSH", change(through_ssh("nowhere"), |_| ()), DatabaseReach),
        ("port behind SSH", change(through_ssh("hidden"), |p| p.port = 1), DatabaseReach),
    ] {
        let events = app.connect(&profile);
        let error = failure(&events);
        assert_eq!(error.stage, stage, "{what}: {error}");
        assert!(!error.message.contains("entity"), "{what}: {error}");
        assert!(error.message.len() > 15, "{what}: {error}");
        assert!(!error.to_string().contains(lab::APP.1));
        println!("{what}: {error}");
    }
}
