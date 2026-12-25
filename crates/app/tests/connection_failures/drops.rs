//! Connections that break or go silent at a bad moment.

use std::{
    thread,
    time::{Duration, Instant},
};

use raptor_app::*;

use crate::{proxy::Proxy, *};

#[test]
fn a_line_cut_anywhere_during_login_or_loading_is_an_error_and_not_a_hang() {
    thread::scope(|scope| {
        for server in VERSIONS {
            scope.spawn(move || {
                let proxy = Proxy::to(lab::port(server));
                let app = app();
                let mut profile = direct("127.0.0.1", proxy.port);
                profile.timeout_ms = 5000;
                assert!(finished(&app.connect(&profile)));
                let whole = proxy.sent();
                app.ok(Command::Disconnect { profile: id(&profile) });

                // Every few bytes at first, where the handshake is.
                let login = (0..400).step_by(40).chain((400..6000).step_by(700));
                let loading = (1..12).map(|part| whole * part / 12);
                for bytes in login.chain(loading) {
                    proxy.cut_after(bytes);
                    let events = app.connect(&profile);
                    let error = failure(&events);
                    let early = [Stage::DatabaseReach, Stage::DatabaseLogin, Stage::Statement];
                    assert!(early.contains(&error.stage), "{server} {bytes}: {error:?}");
                    assert!(!error.message.is_empty());
                    assert!(stale(&events), "{server} {bytes}");
                    // What was known stays.
                    assert!(app.has(&profile, "shop", "orders"));
                    app.run(Command::Disconnect { profile: id(&profile) });
                }
                proxy.repair();
                let events = app.connect(&profile);
                assert!(finished(&events) && !stale(&events));
            });
        }
    });
}

#[test]
fn a_silent_server_times_out_and_can_be_cancelled() {
    let proxy = Proxy::to(lab::port("MYSQL84"));
    let app = app();
    let mut profile = direct("127.0.0.1", proxy.port);
    profile.timeout_ms = 1000;
    proxy.go_silent();
    let start = Instant::now();
    let events = app.connect(&profile);
    assert_eq!(failure(&events).kind, ErrorKind::TimedOut);
    assert!(start.elapsed() < Duration::from_secs(3));

    // It goes silent while connected. The next use finds out in the same time.
    proxy.repair();
    assert!(finished(&app.connect(&profile)));
    proxy.go_silent();
    let start = Instant::now();
    let events = app.refresh(&profile, IntrospectScope::Schema("shop".into()));
    assert_eq!(failure(&events).kind, ErrorKind::TimedOut);
    assert!(stale(&events));
    assert!(start.elapsed() < Duration::from_secs(4));
}

#[test]
fn an_ssh_connection_that_ends_is_opened_again_when_needed() {
    let _server = ssh_server();
    let app = app();
    let profile = through_ssh("hidden");
    assert!(finished(&app.connect(&profile)));
    lab::run(&["drop-ssh", "ssh"]);
    let events = app.refresh(&profile, IntrospectScope::Schema("shop".into()));
    assert!(finished(&events) && !stale(&events), "{events:?}");
}

#[test]
fn an_ssh_server_that_disappears() {
    let _server = ssh_server();
    let app = app();
    let proxy = Proxy::to(lab::port("SSH"));
    let mut profile = through_ssh("hidden");
    profile.timeout_ms = 1500;
    if let Some(ssh) = &mut profile.ssh {
        ssh.port = proxy.port;
    }
    assert!(finished(&app.connect(&profile)));
    proxy.go_silent();
    let start = Instant::now();
    let events = app.refresh(&profile, IntrospectScope::Schema("shop".into()));
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    failure(&events);
    assert!(stale(&events) && app.has(&profile, "shop", "orders"));

    app.ok(Command::Disconnect { profile: id(&profile) });
    let events = app.connect(&profile);
    assert_eq!(failure(&events).stage, Stage::SshReach);
    app.ok(Command::Disconnect { profile: id(&profile) });
    proxy.repair();
    assert!(finished(&app.connect(&profile)));
}

#[test]
fn sleep_closes_the_tunnel_and_the_next_use_opens_another() {
    let _server = ssh_server();
    let app = app();
    let profile = through_ssh("hidden");
    assert!(finished(&app.connect(&profile)));
    app.ok(Command::Suspend);
    let events = app.refresh(&profile, IntrospectScope::Schema("shop".into()));
    assert!(finished(&events), "{events:?}");
}
