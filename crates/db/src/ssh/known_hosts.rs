//! Reads and extends `known_hosts` files. Stricter than `russh`'s own check,
//! which takes a known host with a new type of key for an unknown one.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use data_encoding::BASE64;
use russh::keys::{Algorithm, PublicKey, PublicKeyBase64, parse_public_key_base64};

/// What the files say about a host's key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Known,
    Unknown,
    /// The host is known with another key, or the key is marked as revoked.
    Changed,
}

struct Line {
    revoked: bool,
    key: PublicKey,
}

/// Every key recorded for a host.
pub(super) struct KnownKeys(Vec<Line>);

impl KnownKeys {
    /// Reads the files. A file that does not exist counts as empty; one that
    /// cannot be read is an error, because it may hold a changed key.
    pub fn read(files: &[PathBuf], host: &str, port: u16) -> io::Result<Self> {
        let mut lines = Vec::new();
        for file in files {
            match fs::read(file) {
                Ok(bytes) => parse(&String::from_utf8_lossy(&bytes), &name(host, port), &mut lines),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(Self(lines))
    }

    pub fn check(&self, key: &PublicKey) -> Verdict {
        let same = |line: &&Line| line.key.key_data() == key.key_data();
        let revoked = self.0.iter().filter(same).any(|line| line.revoked);
        let known = self.0.iter().filter(|line| !line.revoked);
        if revoked {
            Verdict::Changed
        } else if known.clone().any(|line| same(&line)) {
            Verdict::Known
        } else if known.count() > 0 {
            Verdict::Changed
        } else {
            Verdict::Unknown
        }
    }

    /// Puts the types of the known keys first, so that a server with several
    /// keys presents one that can be checked.
    pub fn prefer(&self, algorithms: &[Algorithm]) -> Vec<Algorithm> {
        let family = |a: &Algorithm| match a {
            Algorithm::Rsa { .. } => Algorithm::Rsa { hash: None },
            other => other.clone(),
        };
        let known: Vec<_> = self.0.iter().map(|line| family(&line.key.algorithm())).collect();
        let mut sorted = algorithms.to_vec();
        sorted.sort_by_key(|a| !known.contains(&family(a)));
        sorted
    }
}

/// How the files write a host.
fn name(host: &str, port: u16) -> String {
    let host = host.to_ascii_lowercase();
    if port == 22 { host } else { format!("[{host}]:{port}") }
}

fn parse(text: &str, name: &str, lines: &mut Vec<Line>) {
    for line in text.lines().filter(|l| !l.trim_start().starts_with('#')) {
        let mut words = line.split_whitespace().peekable();
        let marker = words.next_if(|w| w.starts_with('@'));
        // Certificates are not used, so neither are their authorities.
        if marker.is_some_and(|m| m != "@revoked") {
            continue;
        }
        let (Some(hosts), Some(_), Some(key)) = (words.next(), words.next(), words.next()) else {
            continue;
        };
        if matches(hosts, name)
            && let Ok(key) = parse_public_key_base64(key)
        {
            lines.push(Line { revoked: marker.is_some(), key });
        }
    }
}

fn matches(hosts: &str, name: &str) -> bool {
    if let Some(hashed) = hosts.strip_prefix("|1|") {
        let decoded = hashed.split_once('|').and_then(|(salt, hash)| {
            Some((BASE64.decode(salt.as_bytes()).ok()?, BASE64.decode(hash.as_bytes()).ok()?))
        });
        return decoded.is_some_and(|(salt, hash)| {
            let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &salt);
            ring::hmac::verify(&key, name.as_bytes(), &hash).is_ok()
        });
    }
    super::config::matches(hosts.split(','), name)
}

/// Remembers a key that the user has approved, as `ssh` does.
pub(super) fn learn(file: &Path, host: &str, port: u16, key: &PublicKey) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    }
    let ends_in_the_middle =
        fs::read(file).is_ok_and(|text| text.last().is_some_and(|&last| last != b'\n'));
    let start = if ends_in_the_middle { "\n" } else { "" };
    let line =
        format!("{start}{} {} {}\n", name(host, port), key.algorithm(), key.public_key_base64());
    OpenOptions::new().create(true).append(true).mode(0o600).open(file)?.write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ";
    const B: &str = "AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF";
    const ECDSA: &str = "AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBEmKSENjQEezOmxkZMy7opKgwFB9nkt5YRrYMjNuG5N87uRgg6CLrbo5wAdT/y6v0mKV0U2w0WZ2YB/++Tpockg=";

    fn check(text: &str, host: &str, port: u16, key: &str) -> Verdict {
        let mut lines = Vec::new();
        parse(text, &name(host, port), &mut lines);
        KnownKeys(lines).check(&parse_public_key_base64(key).unwrap())
    }

    #[test]
    fn hosts_are_found_however_they_are_written() {
        use Verdict::*;
        let ed =
            |hosts: &str, key: &str| format!("# comment\n\n{hosts} ssh-ed25519 {key} me@mac\n");
        for (text, host, port, expected) in [
            (ed("a.example", A), "a.example", 22, Known),
            (ed("a.example", A), "A.Example", 22, Known),
            (ed("a.example", A), "a.example", 2222, Unknown),
            (ed("[a.example]:2222", A), "a.example", 2222, Known),
            (ed("b,a.example,c", A), "a.example", 22, Known),
            (ed("*.example", A), "a.example", 22, Known),
            (ed("*.example,!a.example", A), "a.example", 22, Unknown),
            (ed("a.example", B), "a.example", 22, Changed),
            (ed("a.example", B) + &ed("a.example", A), "a.example", 22, Known),
            (ed("@revoked a.example", A), "a.example", 22, Changed),
            (ed("@revoked *", A) + &ed("a.example", A), "a.example", 22, Changed),
            (ed("@revoked *", B), "a.example", 22, Unknown),
            (ed("@cert-authority *", A), "a.example", 22, Unknown),
            (ed("a.example", "nonsense"), "a.example", 22, Unknown),
            (ed("a.example", A).replace(' ', "\t"), "a.example", 22, Known),
            (String::new(), "a.example", 22, Unknown),
        ] {
            assert_eq!(check(&text, host, port, A), expected, "{text} {host}:{port}");
        }
        let hashed =
            format!("|1|O33ESRMWPVkMYIwJ1Uw+n877jTo=|nuuC5vEqXlEZ/8BXQR7m619W6Ak= ssh-ed25519 {B}");
        assert_eq!(check(&hashed, "example.com", 22, B), Known);
        assert_eq!(check(&hashed, "example.com", 22, A), Changed);
        assert_eq!(check(&hashed, "example.org", 22, B), Unknown);
    }

    #[test]
    fn a_new_type_of_key_counts_as_changed() {
        let text = format!("a.example ecdsa-sha2-nistp256 {ECDSA}");
        assert_eq!(check(&text, "a.example", 22, ECDSA), Verdict::Known);
        assert_eq!(check(&text, "a.example", 22, A), Verdict::Changed);
        let mut lines = Vec::new();
        parse(&text, "a.example", &mut lines);
        let all = russh::Preferred::DEFAULT.key;
        let preferred = KnownKeys(lines).prefer(&all);
        assert!(matches!(preferred[0], Algorithm::Ecdsa { .. }));
        assert_eq!(preferred.len(), all.len());
    }

    #[test]
    fn learned_keys_are_known() {
        let folder = std::env::temp_dir().join(format!("raptor-known-{}", std::process::id()));
        let file = folder.join("ssh/known_hosts");
        let key = parse_public_key_base64(A).unwrap();
        let verdict = |host, port| {
            KnownKeys::read(std::slice::from_ref(&file), host, port).unwrap().check(&key)
        };
        assert_eq!(verdict("a", 22), Verdict::Unknown);
        learn(&file, "a", 22, &key).unwrap();
        // As an editor may leave it.
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, text.trim_end()).unwrap();
        learn(&file, "b", 2222, &key).unwrap();
        assert_eq!((verdict("a", 22), verdict("b", 2222)), (Verdict::Known, Verdict::Known));
        assert_eq!(verdict("b", 22), Verdict::Unknown);
        fs::remove_dir_all(folder).unwrap();
    }
}
