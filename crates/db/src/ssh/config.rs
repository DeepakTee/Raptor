//! The part of `~/.ssh/config` that this app uses.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// What an SSH config file says.
#[derive(Clone, Debug, Default)]
pub struct SshConfig {
    home: PathBuf,
    /// The patterns of a `Host` line and the settings below it, in order.
    blocks: Vec<Block>,
}

#[derive(Clone, Debug, Default)]
struct Block {
    patterns: Vec<String>,
    /// Names in small letters.
    settings: Vec<(String, String)>,
    /// Below a `Match` line, which is not understood.
    skipped: bool,
}

/// The settings for one host. `None` where the file says nothing.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SshHost {
    /// The real name or address.
    pub host_name: Option<String>,
    /// The user there.
    pub user: Option<String>,
    /// The port.
    pub port: Option<u16>,
    /// The private key.
    pub identity_file: Option<PathBuf>,
    /// The server to go through first, as written: `user@host:port`.
    pub proxy_jump: Option<String>,
    /// Settings for this host that have no effect here, as written.
    pub ignored: Vec<String>,
}

const USED: [&str; 5] = ["hostname", "user", "port", "identityfile", "proxyjump"];

impl SshConfig {
    /// Reads a file. One that does not exist counts as empty.
    pub fn read(file: &Path, home: &Path) -> io::Result<Self> {
        match fs::read(file) {
            Ok(text) => Ok(Self::parse(&String::from_utf8_lossy(&text), home)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    fn parse(text: &str, home: &Path) -> Self {
        // Settings before the first `Host` line are for every host.
        let mut blocks = vec![Block { patterns: vec!["*".into()], ..Block::default() }];
        for line in text.lines() {
            let line = line.trim();
            let end = line.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(line.len());
            let (name, value) = line.split_at(end);
            if name.is_empty() || name.starts_with('#') {
                continue;
            }
            let value = value.trim_start().strip_prefix('=').unwrap_or(value).trim();
            let block = |patterns, skipped| Block { patterns, skipped, ..Block::default() };
            match name.to_ascii_lowercase().as_str() {
                "host" => blocks.push(block(words(value), false)),
                "match" => {
                    let mut skipped = block(vec!["*".into()], true);
                    skipped.settings.push((name.into(), String::new()));
                    blocks.push(skipped);
                }
                _ => {
                    let value = words(value).into_iter().next().unwrap_or_default();
                    if let Some(block) = blocks.last_mut() {
                        block.settings.push((name.into(), value));
                    }
                }
            }
        }
        Self { home: home.into(), blocks }
    }

    /// The hosts to offer: every one that is named without a pattern.
    pub fn hosts(&self) -> Vec<String> {
        let mut hosts = Vec::new();
        for pattern in self.blocks.iter().skip(1).filter(|b| !b.skipped).flat_map(|b| &b.patterns) {
            if !pattern.contains(['*', '?', '!']) && !hosts.contains(pattern) {
                hosts.push(pattern.clone());
            }
        }
        hosts
    }

    /// The settings for a host as the user writes it. As in `ssh`, the first
    /// value found for a setting counts.
    pub fn host(&self, name: &str) -> SshHost {
        let mut found = SshHost::default();
        for block in &self.blocks {
            if !matches(block.patterns.iter().map(String::as_str), name) {
                continue;
            }
            for (setting, value) in &block.settings {
                let lower = setting.to_ascii_lowercase();
                if block.skipped || !USED.contains(&lower.as_str()) {
                    // Of a `Match` block, only the line itself is reported.
                    if (!block.skipped || lower == "match") && !found.ignored.contains(setting) {
                        found.ignored.push(setting.clone());
                    }
                    continue;
                }
                fn first<T>(slot: &mut Option<T>, value: impl FnOnce() -> Option<T>) {
                    if slot.is_none() {
                        *slot = value();
                    }
                }
                match lower.as_str() {
                    "hostname" => first(&mut found.host_name, || Some(value.replace("%h", name))),
                    "user" => first(&mut found.user, || Some(value.clone())),
                    "port" => first(&mut found.port, || value.parse().ok()),
                    "identityfile" => first(&mut found.identity_file, || Some(self.path(value))),
                    _ => first(&mut found.proxy_jump, || Some(value.clone())),
                }
            }
        }
        // `none` turns off what a later block would set.
        found.proxy_jump = found.proxy_jump.filter(|j| !j.eq_ignore_ascii_case("none"));
        found
    }

    fn path(&self, text: &str) -> PathBuf {
        let home = self.home.to_string_lossy();
        let text = text.replace("%d", &home).replace("%%", "%");
        match text.strip_prefix("~/") {
            Some(rest) => self.home.join(rest),
            None => PathBuf::from(text),
        }
    }
}

fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() && !rest.starts_with('#') {
        let (word, after) = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len())),
        };
        words.push(word.to_owned());
        rest = after.trim_start();
    }
    words
}

/// Whether a name fits a list of patterns, of which `!` ones exclude.
pub(super) fn matches<'a>(patterns: impl Iterator<Item = &'a str>, name: &str) -> bool {
    let mut found = false;
    for pattern in patterns {
        match pattern.strip_prefix('!') {
            Some(pattern) if fits(pattern.as_bytes(), name.as_bytes()) => return false,
            Some(_) => {}
            None => found |= fits(pattern.as_bytes(), name.as_bytes()),
        }
    }
    found
}

/// `*` stands for any text and `?` for one character. Takes time in proportion
/// to both lengths, whatever the pattern.
fn fits(pattern: &[u8], name: &[u8]) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut star = None;
    while n < name.len() {
        match pattern.get(p) {
            Some(b'*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(&c) if c == b'?' || c.eq_ignore_ascii_case(&name[n]) => {
                p += 1;
                n += 1;
            }
            // Let the last star take one character more.
            _ => match star {
                Some((at, from)) => {
                    star = Some((at, from + 1));
                    p = at + 1;
                    n = from + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == b'*')
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"
# Comment
ServerAliveInterval 30

Host shop-db shop-db-2 *.internal
    HostName=10.0.0.%h
    User "first user"
    IdentityFile ~/.ssh/shop key
    ProxyJump jump.example.com:2222
    ForwardAgent yes

host !shop-db *
    user second
    Port 2200
    identityfile "/keys/with space"

Match host x exec "true"
    User matched

Host direct
    ProxyJump none
Host *
    ProxyJump everywhere
"#;

    #[test]
    fn the_first_value_counts() {
        let config = SshConfig::parse(TEXT, Path::new("/home/me"));
        assert_eq!(config.hosts(), ["shop-db", "shop-db-2", "direct"]);

        let host = config.host("shop-db");
        assert_eq!(host.host_name.as_deref(), Some("10.0.0.shop-db"));
        assert_eq!(host.user.as_deref(), Some("first user"));
        assert_eq!(host.port, None);
        assert_eq!(host.identity_file.as_deref(), Some(Path::new("/home/me/.ssh/shop")));
        assert_eq!(host.proxy_jump.as_deref(), Some("jump.example.com:2222"));
        assert_eq!(host.ignored, ["ServerAliveInterval", "ForwardAgent", "Match"]);

        let host = config.host("direct");
        assert_eq!((host.user.as_deref(), host.port), (Some("second"), Some(2200)));
        assert_eq!(host.identity_file.as_deref(), Some(Path::new("/keys/with space")));
        assert_eq!(host.proxy_jump, None);
        assert_eq!(config.host("a.internal").user.as_deref(), Some("first user"));
        assert_eq!(config.host("other").proxy_jump.as_deref(), Some("everywhere"));
    }

    #[test]
    fn patterns() {
        for (pattern, name, expected) in [
            ("a", "a", true),
            ("A", "a", true),
            ("a", "ab", false),
            ("*", "", true),
            ("*.b", "a.b", true),
            ("*.b", "a.b.c", false),
            ("a?c", "abc", true),
            ("a?c", "ac", false),
            ("*a*b*", "xxaxxbxx", true),
            ("a*b*c", "abxc", true),
            ("", "a", false),
        ] {
            assert_eq!(fits(pattern.as_bytes(), name.as_bytes()), expected, "{pattern} {name}");
        }
        assert!(!fits("*a".repeat(500).as_bytes(), "a".repeat(400).as_bytes()));
    }

    #[test]
    fn a_missing_file_is_empty() {
        let config = SshConfig::read(Path::new("/no/such/file"), Path::new("/")).unwrap();
        assert!(config.host("a") == SshHost::default() && config.hosts().is_empty());
    }
}
