//! Turns a saved profile into what an engine and a tunnel need, and back.

use std::time::Duration;

use raptor_db::{
    ConnectSpec, ConnectionUri, HostPort, TlsMode, TlsSettings,
    secrecy::{ExposeSecret, SecretString},
    ssh::{SshLogin, SshSettings},
};
use raptor_store::{self as store, Profile, SecretKind, SshProfile, TlsChoice};

/// The usual protection for a server: none on this Mac, all of it elsewhere.
pub fn usual_tls(host: &str) -> TlsChoice {
    let local = host.eq_ignore_ascii_case("localhost")
        || host.parse().is_ok_and(|ip: std::net::IpAddr| ip.is_loopback());
    if local { TlsChoice::Off } else { TlsChoice::Verify }
}

fn mode(choice: TlsChoice) -> TlsMode {
    match choice {
        TlsChoice::Verify => TlsMode::Verify,
        TlsChoice::RequireUnverified => TlsMode::RequireUnverified,
        TlsChoice::Off => TlsMode::Off,
    }
}

fn wait(profile: &Profile) -> Duration {
    Duration::from_millis(profile.timeout_ms.max(1))
}

pub(crate) fn server(profile: &Profile) -> HostPort {
    HostPort { host: profile.host.clone(), port: profile.port }
}

pub(crate) fn spec(profile: &Profile, password: SecretString) -> ConnectSpec {
    ConnectSpec {
        user: profile.user.clone(),
        password: Some(password).filter(|p| !p.expose_secret().is_empty()),
        database: profile.database.clone().filter(|d| !d.is_empty()),
        default_schema: profile.default_schema.clone().filter(|s| !s.is_empty()),
        tls: TlsSettings { mode: mode(profile.tls.mode), ca_file: profile.tls.ca_file.clone() },
        read_only: profile.read_only,
        time_zone: profile.time_zone.clone(),
        timeout: wait(profile),
    }
}

/// The secret without which there is no point in trying. A key's passphrase is
/// not one: the key may have none.
pub(crate) fn needed_for_ssh(ssh: &SshProfile) -> Option<SecretKind> {
    matches!(ssh.login, store::SshLogin::Password).then_some(SecretKind::SshPassword)
}

pub(crate) fn tunnel(
    profile: &Profile,
    ssh: &SshProfile,
    password: Option<SecretString>,
    passphrase: Option<SecretString>,
) -> SshSettings {
    SshSettings {
        server: HostPort { host: ssh.host.clone(), port: ssh.port },
        user: ssh.user.clone(),
        login: match &ssh.login {
            store::SshLogin::Agent => SshLogin::Agent { passphrase },
            store::SshLogin::KeyFile(path) => SshLogin::KeyFile { path: path.clone(), passphrase },
            store::SshLogin::Password => SshLogin::Password(password.unwrap_or_default()),
        },
        jump: ssh
            .jump
            .as_ref()
            .map(|jump| (HostPort { host: jump.host.clone(), port: jump.port }, jump.user.clone())),
        timeout: wait(profile),
    }
}

/// Puts what a URI says into a profile. What it does not name stays.
pub(crate) fn fill_in(profile: &mut Profile, uri: &ConnectionUri) {
    profile.host = uri.server.host.clone();
    profile.port = uri.server.port;
    profile.tls.mode = match uri.tls {
        Some(TlsMode::Verify) => TlsChoice::Verify,
        Some(TlsMode::RequireUnverified) => TlsChoice::RequireUnverified,
        Some(TlsMode::Off) => TlsChoice::Off,
        None => usual_tls(&uri.server.host),
    };
    if let Some(user) = &uri.user {
        profile.user = user.clone();
    }
    if uri.database.is_some() {
        profile.database = uri.database.clone();
    }
    if uri.schema.is_some() {
        profile.default_schema = uri.schema.clone();
    }
    if uri.time_zone.is_some() {
        profile.time_zone = uri.time_zone.clone();
    }
    if let Some(timeout) = uri.timeout {
        profile.timeout_ms = u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX);
    }
    if profile.name.is_empty() {
        profile.name = uri.server.host.clone();
    }
}

/// The reverse, without a password.
pub(crate) fn as_uri(profile: &Profile) -> ConnectionUri {
    ConnectionUri {
        database: profile.database.clone(),
        schema: profile.default_schema.clone(),
        user: Some(profile.user.clone()).filter(|u| !u.is_empty()),
        tls: Some(mode(profile.tls.mode)),
        // The usual time says nothing.
        timeout: Some(wait(profile)).filter(|t| t.as_secs() != 10 || t.subsec_nanos() != 0),
        time_zone: profile.time_zone.clone(),
        ..ConnectionUri::new(server(profile))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_mac_goes_without_encryption() {
        for host in ["localhost", "LOCALHOST", "127.0.0.1", "127.1.2.3", "::1"] {
            assert_eq!(usual_tls(host), TlsChoice::Off, "{host}");
        }
        for host in ["db.example.com", "10.0.0.1", "localhost.example.com", ""] {
            assert_eq!(usual_tls(host), TlsChoice::Verify, "{host}");
        }
    }
}
