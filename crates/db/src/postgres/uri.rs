//! Reads and writes `jdbc:postgresql://` and `postgresql://` URIs.

use std::time::Duration;

use crate::{
    ConnectionUri, HostPort, TlsMode, UriError,
    secrecy::SecretString,
    uri::{decode, encode, fail, is_local, read_server},
};

const DEFAULT_PORT: u16 = 5432;
const START: &str = "A connection URI starts with jdbc:postgresql:// or postgresql://.";

/// Reads a URI as `libpq` or the JDBC driver would, with the differences in
/// `notices`.
pub fn parse(uri: &str) -> Result<ConnectionUri, UriError> {
    let Some((scheme, rest)) = uri.trim().split_once("//") else { return fail(START) };
    let jdbc = match scheme.to_ascii_lowercase().as_str() {
        "jdbc:postgresql:" => true,
        "postgresql:" | "postgres:" => false,
        _ => return fail(START),
    };
    let rest = rest.split('#').next().unwrap_or_default();
    let (address, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (authority, path) = address.split_once('/').unwrap_or((address, ""));
    // An `@` in a password should be encoded, but often is not.
    let (login, server) = match authority.rsplit_once('@') {
        Some((login, server)) => (Some(login), server),
        None => (None, authority),
    };
    let mut found = ConnectionUri::new(read_server(server, DEFAULT_PORT)?);
    if !path.is_empty() {
        if path.contains('/') {
            return fail("The database's name contains a slash. Write it as %2F.");
        }
        found.database = Some(decode(path)?);
    }
    if let Some(login) = login {
        let (user, password) = login.split_once(':').map_or((login, None), |(u, p)| (u, Some(p)));
        found.user = Some(decode(user)?).filter(|u| !u.is_empty());
        found.password = password.map(decode).transpose()?.map(SecretString::from);
    }
    read_parameters(query, jdbc, &mut found)?;
    Ok(found)
}

/// The parameters that have an effect, in small letters, and their usual spelling.
const PARAMETERS: [(&str, &str); 11] = [
    ("user", "user"),
    ("password", "password"),
    ("sslmode", "sslmode"),
    ("ssl", "ssl"),
    ("sslrootcert", "sslrootcert"),
    ("currentschema", "currentSchema"),
    ("connect_timeout", "connect_timeout"),
    ("connecttimeout", "connectTimeout"),
    // These would send the user to another server or database than the one shown.
    ("host", "host"),
    ("port", "port"),
    ("dbname", "dbname"),
];

fn read_parameters(query: &str, jdbc: bool, found: &mut ConnectionUri) -> Result<(), UriError> {
    let mut known: Vec<(&str, &str, String)> = Vec::new();
    for part in query.split('&').filter(|p| !p.is_empty()) {
        let Some((name, value)) = part.split_once('=') else {
            // To the JDBC driver, a bare `ssl` turns it on.
            if jdbc && part.eq_ignore_ascii_case("ssl") {
                known.push(("ssl", "ssl", "true".into()));
            } else {
                // It may be the rest of a password with an `&` in it.
                found.notices.push("Part of the URI after & has no value and was ignored.".into());
            }
            continue;
        };
        let (name, value) = (decode(name)?, decode(value)?);
        let key = name.to_ascii_lowercase();
        if let Some((key, spelled)) = PARAMETERS.iter().find(|p| p.0 == key) {
            match known.iter().find(|k| k.0 == *key) {
                Some(before) if before.2 != value => {
                    return Err(UriError(format!("The URI sets {spelled} twice.")));
                }
                Some(_) => {}
                None => known.push((key, spelled, value)),
            }
        } else if name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.".contains(&b))
            && name.len() <= 64
        {
            if !found.ignored.contains(&name) {
                found.ignored.push(name);
            }
        } else {
            found.notices.push("A parameter with an unusual name was ignored.".into());
        }
    }
    let take = |name: &str| {
        known.iter().find(|k| k.0 == name).map(|k| k.2.clone()).filter(|v| !v.is_empty())
    };

    if ["host", "port", "dbname"].iter().any(|name| take(name).is_some()) {
        return fail(
            "Write the server and the database in front of the question mark, as in \
             postgresql://db.example.com:5432/shop.",
        );
    }
    if let Some(user) = take("user") {
        match &found.user {
            Some(first) if *first != user => found
                .notices
                .push("The URI names two users. The one before the host is used.".into()),
            _ => found.user = Some(user),
        }
    }
    if let Some(password) = take("password") {
        if found.password.is_some() {
            found
                .notices
                .push("The URI has two passwords. The one before the host is used.".into());
        } else {
            found.password = Some(password.into());
        }
    }
    if let Some(value) = take("connect_timeout").or(take("connecttimeout")) {
        // Both drivers count in seconds, and 0 means to wait forever.
        match value.parse::<u32>() {
            Ok(0) => {}
            Ok(seconds) => found.timeout = Some(Duration::from_secs(seconds.into())),
            Err(_) => return fail("The time to wait for a connection is not a number of seconds."),
        }
    }
    if let Some(path) = take("currentschema") {
        let (schema, more) = first_name(&path);
        found.schema = Some(schema).filter(|s| !s.is_empty());
        if more {
            found.notices.push("Of the schemas in currentSchema, only the first is used.".into());
        }
    }
    if take("sslrootcert").is_some() {
        found.notices.push("Choose the CA file under Advanced. The URI's is not used.".into());
    }
    let mode = match (take("sslmode"), take("ssl")) {
        (Some(mode), _) => Some(mode.to_ascii_lowercase()),
        (None, Some(on)) if on.eq_ignore_ascii_case("true") => Some("verify-full".into()),
        (None, Some(off)) if off.eq_ignore_ascii_case("false") => None,
        (None, Some(_)) => return fail("ssl is neither true nor false."),
        (None, None) => None,
    };
    if let Some(mode) = mode {
        found.tls = Some(tls_mode(&mode, found)?);
    }
    Ok(())
}

/// The first name of a `search_path`, and whether others follow. Without quotes
/// the server turns it into small letters.
fn first_name(path: &str) -> (String, bool) {
    let path = path.trim();
    let Some(quoted) = path.strip_prefix('"') else {
        let (first, rest) = path.split_once(',').unwrap_or((path, ""));
        return (first.trim().to_ascii_lowercase(), !rest.trim().is_empty());
    };
    let mut name = String::new();
    let mut letters = quoted.chars();
    while let Some(letter) = letters.next() {
        if letter == '"' {
            if !letters.as_str().starts_with('"') {
                break;
            }
            letters.next();
        }
        name.push(letter);
    }
    (name, !letters.as_str().trim().is_empty())
}

/// The reverse, for one name.
fn as_path(schema: &str) -> String {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    if schema.chars().all(plain) && !schema.starts_with(|c: char| c.is_ascii_digit()) {
        schema.into()
    } else {
        format!("\"{}\"", schema.replace('"', "\"\""))
    }
}

fn tls_mode(mode: &str, found: &mut ConnectionUri) -> Result<TlsMode, UriError> {
    let (mode, notice) = match mode {
        "verify-full" => return Ok(TlsMode::Verify),
        "verify-ca" => (
            TlsMode::Verify,
            "The server's host name is now checked too, not only its certificate.",
        ),
        "require" => (
            TlsMode::RequireUnverified,
            "The connection is encrypted, but the server's identity is not checked.",
        ),
        "prefer" | "allow" => (
            TlsMode::RequireUnverified,
            "Encryption is now required. The URI allows an unencrypted connection. The server's \
             identity is not checked.",
        ),
        "disable" if is_local(&found.server.host) => return Ok(TlsMode::Off),
        "disable" => (
            TlsMode::Off,
            "Warning: this connection is not encrypted. Others on the network can read it.",
        ),
        _ => return fail("sslmode has a value that PostgreSQL does not know."),
    };
    found.notices.push(notice.into());
    Ok(mode)
}

/// Writes a JDBC URI. Never includes the password.
pub fn write(settings: &ConnectionUri) -> String {
    let HostPort { host, port } = &settings.server;
    let host = if host.contains(':') { format!("[{host}]") } else { encode(host) };
    let database = settings.database.as_deref().map(encode).unwrap_or_default();
    // Whole seconds, rounded up: 0 would mean forever.
    let timeout = settings.timeout.map(|t| t.as_millis().div_ceil(1000).max(1).to_string());
    let tls = settings.tls.map(|mode| match mode {
        TlsMode::Verify => "verify-full",
        TlsMode::RequireUnverified => "require",
        TlsMode::Off => "disable",
    });
    let schema = settings.schema.as_deref().map(as_path);
    let parameters = [
        ("user", settings.user.as_deref()),
        ("currentSchema", schema.as_deref()),
        ("sslmode", tls),
        ("connectTimeout", timeout.as_deref()),
    ];
    let parameters: Vec<_> = parameters
        .into_iter()
        .filter_map(|(name, value)| Some(format!("{name}={}", encode(value?))))
        .collect();
    let query = if parameters.is_empty() { "" } else { "?" };
    format!("jdbc:postgresql://{host}:{port}/{database}{query}{}", parameters.join("&"))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::secrecy::ExposeSecret;

    fn ok(uri: &str) -> ConnectionUri {
        parse(uri).unwrap_or_else(|e| panic!("{uri}: {e}"))
    }

    #[test]
    fn addresses_and_logins() {
        for (uri, host, port, database, user, password) in [
            ("jdbc:postgresql://db.example.com:5433/shop", "db.example.com", 5433, "shop", "", ""),
            ("postgres://app:pw@db.example.com/shop", "db.example.com", 5432, "shop", "app", "pw"),
            ("PostgreSQL://app@[::1]", "::1", 5432, "", "app", ""),
            ("postgresql:///my%20shop", "localhost", 5432, "my shop", "", ""),
            ("jdbc:postgresql://h/s?user=app&password=a=b", "h", 5432, "s", "app", "a=b"),
            ("postgresql://app:p@w@h/s", "h", 5432, "s", "app", "p@w"),
        ] {
            let found = ok(uri);
            assert_eq!(found.server, HostPort { host: host.into(), port }, "{uri}");
            assert_eq!(found.database.as_deref().unwrap_or_default(), database, "{uri}");
            assert_eq!(found.user.as_deref().unwrap_or_default(), user, "{uri}");
            let secret = found.password.as_ref().map_or("", |p| p.expose_secret());
            assert_eq!(secret, password, "{uri}");
            assert!(found.notices.is_empty(), "{uri}: {:?}", found.notices);
        }
    }

    #[test]
    fn parameters() {
        use TlsMode::*;
        for (parameters, mode, notice) in [
            ("sslmode=verify-full", Some(Verify), ""),
            ("sslmode=verify-ca", Some(Verify), "host name is now checked"),
            ("sslmode=require", Some(RequireUnverified), "identity is not checked"),
            ("sslmode=prefer", Some(RequireUnverified), "now required"),
            ("sslmode=disable", Some(Off), "not encrypted"),
            ("ssl=true", Some(Verify), ""),
            ("ssl", Some(Verify), ""),
            ("ssl=true&sslmode=require", Some(RequireUnverified), "identity is not checked"),
            ("ssl=false", None, ""),
            ("sslrootcert=/a/b", None, "CA file"),
            ("currentSchema=a,b", None, "only the first"),
        ] {
            let found = ok(&format!("jdbc:postgresql://db.example.com/s?{parameters}"));
            assert_eq!(found.tls, mode, "{parameters}");
            let notices = found.notices.join(" ");
            assert!(notices.contains(notice), "{parameters}: {notices}");
            assert_eq!(notices.is_empty(), notice.is_empty(), "{parameters}: {notices}");
        }
        let found = ok("postgresql://h/s?connect_timeout=3&application_name=x&currentSchema=shop");
        assert_eq!(found.timeout, Some(Duration::from_secs(3)));
        assert_eq!(
            (found.schema.as_deref(), found.ignored),
            (Some("shop"), vec!["application_name".into()])
        );
        assert_eq!(ok("postgresql://localhost/s?sslmode=disable").notices, [""; 0]);
    }

    #[test]
    fn the_schema_is_read_as_the_server_reads_a_search_path() {
        for (path, schema, more) in [
            ("Shop", "shop", false),
            ("%22Shop%22", "Shop", false),
            ("%22a%22%22b,c%22%20,%20public", "a\"b,c", true),
            ("shop,public", "shop", true),
        ] {
            let found = ok(&format!("postgresql://h/s?currentSchema={path}"));
            assert_eq!((found.schema.as_deref(), found.notices.len()), (Some(schema), more.into()));
        }
    }

    #[test]
    fn what_cannot_work_is_explained() {
        for (uri, expected) in [
            ("jdbc:mysql://a/s", "starts with"),
            ("jdbc:postgresql:shop", "starts with"),
            ("", "starts with"),
            ("postgresql://a,b/s", "several hosts"),
            ("postgresql://h:0", "port"),
            ("postgresql://::1", "[::1]:5432"),
            ("postgresql://h/a/b", "slash"),
            ("postgresql:///s?host=/var/run/postgresql", "in front of the question mark"),
            ("postgresql://h?sslmode=maybe", "sslmode"),
            ("postgresql://h?ssl=maybe", "ssl is neither"),
            ("postgresql://h?sslmode=require&sslmode=disable", "sslmode twice"),
            ("postgresql://h?connect_timeout=soon", "seconds"),
        ] {
            let error = parse(uri).expect_err(uri).to_string();
            assert!(error.contains(expected), "{uri}: {error}");
        }
    }

    #[test]
    fn no_message_quotes_a_password() {
        for uri in [
            "postgresql://app:MARKER@h:port",
            "postgresql://app:MARKER/x@h/s",
            "postgresql://app:MARKER?x@h/s",
            "postgresql://app:x%MARKER@h/s",
            "postgresql:/app:MARKER@h/s",
            "postgresql://h?password=x&MARKER",
            "postgresql://h?password=MARKER&password=other",
            "postgresql://h?sslmode=MARKER",
            "postgresql://h?ssl=MARKER",
            "postgresql://h?connect_timeout=MARKER",
        ] {
            let shown = match parse(uri) {
                Ok(found) => {
                    let notices = found.notices.join(" ") + &found.ignored.join(" ");
                    format!("{found:?} {notices} {}", write(&found))
                }
                Err(error) => format!("{error} {error:?}"),
            };
            assert!(!shown.contains("MARKER"), "{uri}: {shown}");
        }
    }

    proptest! {
        #[test]
        fn writing_and_reading_again_changes_nothing(
            host in "[a-z][a-z0-9.-]{0,20}|::1|2001:db8::1",
            port in 1..=u16::MAX,
            database in proptest::option::of(".{1,12}"),
            schema in proptest::option::of(".{1,12}"),
            user in proptest::option::of(".{1,12}"),
            tls in 0..4_usize,
            timeout in proptest::option::of(1..1000_u64),
        ) {
            let mut settings = ConnectionUri::new(HostPort { host, port });
            settings.database = database;
            settings.schema = schema;
            settings.user = user;
            settings.password = Some("MARKER-secret".into());
            settings.tls = [None, Some(TlsMode::Verify), Some(TlsMode::RequireUnverified),
                Some(TlsMode::Off)][tls];
            settings.timeout = timeout.map(Duration::from_secs);
            let written = write(&settings);
            prop_assert!(!written.contains("MARKER"));
            settings.password = None;
            let mut again = parse(&written).unwrap();
            again.notices.clear();
            prop_assert_eq!(&again, &settings);
        }

        #[test]
        fn any_text_gives_an_answer(text in ".{0,60}", rest in "[a-z:/@?&=%#\\[\\],0-9]{0,40}") {
            let _ = parse(&text);
            let _ = parse(&format!("postgresql://{rest}"));
        }
    }
}
