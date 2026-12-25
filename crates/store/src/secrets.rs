use std::{
    collections::HashMap,
    fmt,
    sync::{Mutex, MutexGuard, PoisonError},
};

use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};

/// Which of a profile's secrets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SecretKind {
    /// The database user's password.
    DatabasePassword,
    /// The SSH user's password.
    SshPassword,
    /// What unlocks the SSH key file.
    KeyPassphrase,
}

impl SecretKind {
    /// Every kind, for deleting a profile.
    pub const ALL: [Self; 3] = [Self::DatabasePassword, Self::SshPassword, Self::KeyPassphrase];

    fn name(self) -> &'static str {
        match self {
            Self::DatabasePassword => "database-password",
            Self::SshPassword => "ssh-password",
            Self::KeyPassphrase => "key-passphrase",
        }
    }
}

/// Why a secret cannot be read or kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretError {
    /// There is no usable store, or the user did not allow access. Ask for the
    /// secret and keep it in memory only.
    Unavailable,
    /// The store holds something that is not a password of ours.
    Damaged,
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "The Keychain is not available.",
            Self::Damaged => "The Keychain entry cannot be read.",
        })
    }
}

impl std::error::Error for SecretError {}

/// Keeps secrets, by profile and kind.
pub trait SecretStore: Send + Sync {
    /// Reads a secret. `None` if none was saved.
    fn get(&self, profile: &str, kind: SecretKind) -> Result<Option<SecretString>, SecretError>;

    /// Saves a secret, or replaces it.
    fn set(
        &self,
        profile: &str,
        kind: SecretKind,
        secret: &SecretString,
    ) -> Result<(), SecretError>;

    /// Removes a secret, if there is one.
    fn delete(&self, profile: &str, kind: SecretKind) -> Result<(), SecretError>;
}

/// The macOS Keychain.
#[derive(Clone, Debug)]
pub struct Keychain {
    service: String,
}

impl Keychain {
    /// Uses entries of a service, which is the app's name.
    pub fn new(service: impl Into<String>) -> Self {
        Self { service: service.into() }
    }

    fn entry(&self, profile: &str, kind: SecretKind) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(&self.service, &format!("{profile}/{}", kind.name())).map_err(reason)
    }
}

/// Drops the library's own error, which can hold the secret's bytes.
fn reason(error: keyring::Error) -> SecretError {
    match error {
        keyring::Error::BadEncoding(_) | keyring::Error::BadDataFormat(..) => SecretError::Damaged,
        _ => SecretError::Unavailable,
    }
}

impl SecretStore for Keychain {
    fn get(&self, profile: &str, kind: SecretKind) -> Result<Option<SecretString>, SecretError> {
        match self.entry(profile, kind)?.get_password() {
            Ok(secret) => Ok(Some(secret.into())),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(reason(error)),
        }
    }

    fn set(
        &self,
        profile: &str,
        kind: SecretKind,
        secret: &SecretString,
    ) -> Result<(), SecretError> {
        self.entry(profile, kind)?.set_password(secret.expose_secret()).map_err(reason)
    }

    fn delete(&self, profile: &str, kind: SecretKind) -> Result<(), SecretError> {
        match self.entry(profile, kind)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(reason(error)),
        }
    }
}

/// Keeps secrets until the app closes. For when there is no Keychain, for a
/// connection that is not saved, and for tests.
#[derive(Debug, Default)]
pub struct MemorySecrets {
    secrets: Mutex<HashMap<(String, SecretKind), SecretString>>,
}

impl MemorySecrets {
    fn lock(&self) -> MutexGuard<'_, HashMap<(String, SecretKind), SecretString>> {
        self.secrets.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl SecretStore for MemorySecrets {
    fn get(&self, profile: &str, kind: SecretKind) -> Result<Option<SecretString>, SecretError> {
        Ok(self.lock().get(&(profile.to_owned(), kind)).cloned())
    }

    fn set(
        &self,
        profile: &str,
        kind: SecretKind,
        secret: &SecretString,
    ) -> Result<(), SecretError> {
        self.lock().insert((profile.to_owned(), kind), secret.clone());
        Ok(())
    }

    fn delete(&self, profile: &str, kind: SecretKind) -> Result<(), SecretError> {
        self.lock().remove(&(profile.to_owned(), kind));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn try_out(store: &dyn SecretStore) {
        let kind = SecretKind::DatabasePassword;
        let read =
            |profile, kind| store.get(profile, kind).unwrap().map(|s| s.expose_secret().to_owned());
        assert_eq!(read("test-a", kind), None);
        store.set("test-a", kind, &"MARKER pässword".into()).unwrap();
        store.set("test-a", SecretKind::SshPassword, &"other".into()).unwrap();
        assert_eq!(read("test-a", kind).as_deref(), Some("MARKER pässword"));
        assert_eq!(read("test-b", kind), None);
        store.set("test-a", kind, &"changed".into()).unwrap();
        assert_eq!(read("test-a", kind).as_deref(), Some("changed"));
        for kind in SecretKind::ALL {
            store.delete("test-a", kind).unwrap();
            assert_eq!(read("test-a", kind), None);
        }
    }

    #[test]
    fn secrets_in_memory() {
        let store = MemorySecrets::default();
        try_out(&store);
        store.set("a", SecretKind::KeyPassphrase, &"MARKER".into()).unwrap();
        assert!(!format!("{store:?}").contains("MARKER"));
    }

    /// Writes to the real Keychain, so it runs only by hand:
    /// `cargo test -p raptor-store -- --ignored keychain`
    #[test]
    #[ignore = "uses the real Keychain"]
    fn secrets_in_the_keychain() {
        try_out(&Keychain::new("Raptor test"));
    }

    #[test]
    fn the_librarys_errors_do_not_pass_through() {
        let error = reason(keyring::Error::BadEncoding(b"MARKER".to_vec()));
        assert_eq!(error, SecretError::Damaged);
        assert_eq!(reason(keyring::Error::NoDefaultStore), SecretError::Unavailable);
    }
}
