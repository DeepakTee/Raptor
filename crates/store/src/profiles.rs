use std::{fmt, path::PathBuf};

use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use crate::{Folders, StoreError, files};

const VERSION: i64 = 1;

/// Turns the file of version 1 into version 2, and so on, one step each.
const UPGRADES: [fn(&mut Table); VERSION as usize - 1] = [];

/// A saved connection. Holds everything except its secrets.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    /// Never changes, also when the name does.
    pub id: String,
    /// What the user calls it.
    pub name: String,
    /// Which kind of database, such as `mysql`.
    pub engine: String,
    /// The database server. Through a tunnel, as the SSH server knows it.
    pub host: String,
    /// The database server's port.
    pub port: u16,
    /// The database user.
    #[serde(default)]
    pub user: String,
    /// The database on the server, for engines whose sessions see only one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    /// The schema a new tab starts in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_schema: Option<String>,
    /// A label such as `red`, so that a production server stands out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Refuse every write.
    #[serde(default)]
    pub read_only: bool,
    /// Keep the schema's names on disk. Off if even those are secret (SEC-4).
    #[serde(default = "yes")]
    pub cache_schema: bool,
    /// Close a session that has not been used for this many minutes.
    #[serde(default = "half_an_hour")]
    pub idle_minutes: u32,
    /// How long to wait for the connection.
    #[serde(default = "ten_seconds")]
    pub timeout_ms: u64,
    /// The session's time zone. The server's own, if not set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
    /// How to protect the connection.
    #[serde(default)]
    pub tls: TlsProfile,
    /// The SSH server to go through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SshProfile>,
    /// Fields of another version of the app. Kept as they are (MCP-5).
    #[serde(flatten)]
    pub unknown: Table,
}

fn yes() -> bool {
    true
}

fn half_an_hour() -> u32 {
    30
}

fn ten_seconds() -> u64 {
    10_000
}

fn ssh_port() -> u16 {
    22
}

impl Profile {
    /// A profile with the usual settings, and an id that no other has.
    pub fn new(name: impl Into<String>, engine: impl Into<String>, host: &str, port: u16) -> Self {
        Self {
            id: new_id(),
            name: name.into(),
            engine: engine.into(),
            host: host.into(),
            port,
            user: String::new(),
            database: None,
            default_schema: None,
            color: None,
            read_only: false,
            cache_schema: true,
            idle_minutes: half_an_hour(),
            timeout_ms: ten_seconds(),
            time_zone: None,
            tls: TlsProfile::default(),
            ssh: None,
            unknown: Table::new(),
        }
    }
}

impl fmt::Debug for Profile {
    /// Leaves out hosts, users and names, which must not reach a log (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Profile")
            .field("read_only", &self.read_only)
            .field("tls", &self.tls.mode)
            .field("ssh", &self.ssh.is_some())
            .finish_non_exhaustive()
    }
}

/// Unique for this user: the time in nanoseconds and the process.
fn new_id() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let nanoseconds = now.map_or(0, |now| now.as_nanos());
    static LAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let number = LAST.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{nanoseconds:x}-{:x}-{number:x}", std::process::id())
}

/// How to protect the connection.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TlsProfile {
    /// The mode.
    #[serde(default)]
    pub mode: TlsChoice,
    /// A certificate authority to trust, in addition to the public ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_file: Option<PathBuf>,
    /// Fields of another version of the app.
    #[serde(flatten)]
    pub unknown: Table,
}

/// The TLS modes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TlsChoice {
    /// Encrypted, with certificate and host name checked.
    #[default]
    Verify,
    /// Encrypted only.
    RequireUnverified,
    /// Not encrypted.
    Off,
}

/// An SSH server to go through.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SshProfile {
    /// The server, or a host from `~/.ssh/config`.
    pub host: String,
    /// Its port.
    #[serde(default = "ssh_port")]
    pub port: u16,
    /// The user there.
    #[serde(default)]
    pub user: String,
    /// How to log in.
    #[serde(default)]
    pub login: SshLogin,
    /// Another SSH server to go through first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jump: Option<SshJump>,
    /// Fields of another version of the app.
    #[serde(flatten)]
    pub unknown: Table,
}

/// An SSH server on the way to the real one. Uses the same login.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SshJump {
    /// The server.
    pub host: String,
    /// Its port.
    #[serde(default = "ssh_port")]
    pub port: u16,
    /// The user there.
    #[serde(default)]
    pub user: String,
}

/// How to log in to an SSH server.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SshLogin {
    /// With the keys that the SSH agent holds.
    #[default]
    Agent,
    /// With a private key. Only its path is kept.
    KeyFile(PathBuf),
    /// With a password.
    Password,
}

#[derive(Serialize, Deserialize)]
struct Document {
    version: i64,
    #[serde(default)]
    profile: Vec<Profile>,
    #[serde(flatten)]
    unknown: Table,
}

/// The file with every profile.
#[derive(Debug)]
pub struct ProfileStore {
    path: PathBuf,
}

impl ProfileStore {
    /// Uses the app's config folder.
    pub fn new(folders: &Folders) -> Self {
        Self { path: folders.config.join("profiles.toml") }
    }

    /// Every profile, in the file's order.
    pub fn list(&self) -> Result<Vec<Profile>, StoreError> {
        Ok(self.read()?.profile)
    }

    /// Adds a profile, or replaces the one with its id.
    pub fn save(&self, profile: Profile) -> Result<(), StoreError> {
        self.change(|profiles| match profiles.iter_mut().find(|p| p.id == profile.id) {
            Some(old) => *old = profile,
            None => profiles.push(profile),
        })
    }

    /// Removes a profile, if it exists.
    pub fn delete(&self, id: &str) -> Result<(), StoreError> {
        self.change(|profiles| profiles.retain(|p| p.id != id))
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Profile>)) -> Result<(), StoreError> {
        // Two windows or a command-line tool may do this at the same time.
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.path.with_extension("lock"))?;
        lock.lock()?;
        // Fails, and so changes nothing, if the file makes no sense.
        let mut document = self.read()?;
        change(&mut document.profile);
        let text = toml::to_string_pretty(&document)
            .map_err(|_| StoreError::Damaged("The connections cannot be written.".into()))?;
        Ok(files::replace(&self.path, text.as_bytes())?)
    }

    fn read(&self) -> Result<Document, StoreError> {
        let Some(bytes) = files::read(&self.path)? else {
            return Ok(Document { version: VERSION, profile: Vec::new(), unknown: Table::new() });
        };
        let text = String::from_utf8(bytes)
            .map_err(|_| StoreError::Damaged("The connections file is not UTF-8 text.".into()))?;
        parse(&text, &UPGRADES)
    }
}

fn parse(text: &str, upgrades: &[fn(&mut Table)]) -> Result<Document, StoreError> {
    // The parser's own text quotes the file, so only the line is passed on.
    let damaged = |error: toml::de::Error| {
        let line = error.span().and_then(|s| text.get(..s.start)).map(|t| t.matches('\n').count());
        StoreError::Damaged(match line {
            Some(line) => format!("The connections file has a mistake near line {}.", line + 1),
            None => "The connections file has a mistake.".into(),
        })
    };
    let mut table: Table = text.parse().map_err(damaged)?;
    let current = upgrades.len() as i64 + 1;
    // A file written by hand may not say.
    let version = table.get("version").map_or(Some(current), Value::as_integer);
    let version = version.filter(|v| *v >= 1);
    let version = version.ok_or_else(|| {
        StoreError::Damaged("The connections file has an unknown version.".into())
    })?;
    if version > current {
        return Err(StoreError::TooNew);
    }
    for upgrade in &upgrades[version as usize - 1..] {
        upgrade(&mut table);
    }
    table.insert("version".into(), current.into());
    table.try_into().map_err(damaged)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn store() -> (tempfile::TempDir, ProfileStore) {
        let root = tempfile::tempdir().unwrap();
        let store = ProfileStore::new(&Folders::inside(root.path()).unwrap());
        (root, store)
    }

    fn full() -> Profile {
        let mut profile = Profile::new("Shop", "mysql", "db.example.com", 3307);
        profile.user = "app".into();
        profile.default_schema = Some("shop".into());
        profile.color = Some("red".into());
        profile.read_only = true;
        profile.cache_schema = false;
        profile.time_zone = Some("+01:00".into());
        profile.tls = TlsProfile {
            mode: TlsChoice::RequireUnverified,
            ca_file: Some("/tmp/ca.pem".into()),
            ..TlsProfile::default()
        };
        profile.ssh = Some(SshProfile {
            host: "ssh.example.com".into(),
            port: 2222,
            user: "me".into(),
            login: SshLogin::KeyFile("/tmp/id_ed25519".into()),
            jump: Some(SshJump { host: "jump.example.com".into(), port: 22, user: "me".into() }),
            unknown: Table::new(),
        });
        profile
    }

    #[test]
    fn profiles_come_back_as_they_were_saved() {
        let (_root, store) = store();
        assert_eq!(store.list().unwrap(), []);
        let (first, mut second) = (full(), Profile::new("Local", "mysql", "localhost", 3306));
        second.ssh = Some(SshProfile {
            host: "h".into(),
            port: 22,
            user: String::new(),
            login: SshLogin::Password,
            jump: None,
            unknown: Table::new(),
        });
        store.save(first.clone()).unwrap();
        store.save(second.clone()).unwrap();
        assert_eq!(store.list().unwrap(), [first.clone(), second.clone()]);
        second.name = "Renamed".into();
        store.save(second.clone()).unwrap();
        store.delete(&first.id).unwrap();
        store.delete("no such id").unwrap();
        assert_eq!(store.list().unwrap(), [second]);
    }

    #[test]
    fn fields_of_another_version_survive_a_change() {
        let (_root, store) = store();
        let text = "\
version = 1
theme = 'dark'

[[profile]]
id = 'a'
name = 'A'
engine = 'mysql'
host = 'h'
port = 3306
novelty = [1, 2]

[profile.mcp]
allowed = true

[profile.tls]
mode = 'verify'
pinned = 'x'

[[profile]]
id = 'b'
name = 'B'
engine = 'other'
host = 'h'
port = 1

[mcp]
enabled = false
";
        fs::write(&store.path, text).unwrap();
        let mut a = store.list().unwrap().remove(0);
        assert_eq!((a.idle_minutes, a.cache_schema, a.timeout_ms), (30, true, 10_000));
        a.name = "Changed".into();
        store.save(a).unwrap();
        let before: Table = text.replace("name = 'A'", "name = 'Changed'").parse().unwrap();
        let after: Table = fs::read_to_string(&store.path).unwrap().parse().unwrap();
        assert_eq!(after["theme"], before["theme"]);
        assert_eq!(after["mcp"], before["mcp"]);
        assert_eq!(after["profile"][0]["mcp"], before["profile"][0]["mcp"]);
        assert_eq!(after["profile"][0]["novelty"], before["profile"][0]["novelty"]);
        assert_eq!(after["profile"][0]["tls"], before["profile"][0]["tls"]);
        assert_eq!(after["profile"][1]["engine"], before["profile"][1]["engine"]);
    }

    #[test]
    fn old_files_are_upgraded_step_by_step() {
        fn rename(table: &mut Table) {
            let old = table.remove("connection").unwrap();
            table.insert("profile".into(), old);
        }
        fn add_engine(table: &mut Table) {
            for profile in table["profile"].as_array_mut().unwrap() {
                profile.as_table_mut().unwrap().insert("engine".into(), "mysql".into());
            }
        }
        let old = "version = 1\n[[connection]]\nid='a'\nname='A'\nhost='h'\nport=1";
        let document = parse(old, &[rename, add_engine]).unwrap();
        assert_eq!((document.version, &*document.profile[0].engine), (3, "mysql"));
        let middle = old.replace("connection", "profile").replace("= 1\n", "= 2\n");
        assert_eq!(parse(&middle, &[rename, add_engine]).unwrap().profile.len(), 1);
    }

    #[test]
    fn a_file_that_makes_no_sense_is_never_overwritten() {
        for (text, expected) in [
            ("version = 1\n[[profile]]\nname = MARKER", "near line 3"),
            ("version = 1\n[[profile]]\nname = 'MARKER'", "mistake"),
            ("version = 'x'", "unknown version"),
            ("version = 0", "unknown version"),
            ("version = 99", "newer version"),
        ] {
            let (_root, store) = store();
            fs::write(&store.path, text).unwrap();
            let error = store.save(full()).unwrap_err();
            assert!(error.to_string().contains(expected), "{text}: {error}");
            assert!(!format!("{error}{error:?}").contains("MARKER"));
            assert_eq!(fs::read_to_string(&store.path).unwrap(), text);
        }
    }

    #[test]
    fn debug_output_hides_everything_private() {
        let text = format!("{:?}", full());
        for private in ["example", "app", "Shop", "shop", "tmp"] {
            assert!(!text.contains(private), "{text}");
        }
    }

    #[test]
    fn ids_differ() {
        let ids: std::collections::HashSet<_> = (0..1000).map(|_| new_id()).collect();
        assert_eq!(ids.len(), 1000);
    }
}
