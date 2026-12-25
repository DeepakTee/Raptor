//! Reads and writes `jdbc:mysql://` and `mysql://` URIs.

use std::{collections::HashMap, time::Duration};

use crate::{ConnectionUri, HostPort, TlsMode, UriError, secrecy::SecretString};

const DEFAULT_PORT: u16 = 3306;

/// Reads a URI as MySQL Connector/J would, with the differences in `notices`.
pub fn parse(uri: &str) -> Result<ConnectionUri, UriError> {
    let rest = after_scheme(uri.trim())?;
    let rest = rest.split('#').next().unwrap_or_default();
    let (address, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (authority, path) = address.split_once('/').unwrap_or((address, ""));
    // An `@` in a password should be encoded, but often is not.
    let (login, server) = match authority.rsplit_once('@') {
        Some((login, server)) => (Some(login), server),
        None => (None, authority),
    };
    let mut found = ConnectionUri::new(read_server(server)?);
    if !path.is_empty() {
        if path.contains('/') {
            return fail("The schema's name contains a slash. Write it as %2F.");
        }
        found.schema = Some(decode(path)?);
    }
    if let Some(login) = login {
        let (user, password) = login.split_once(':').map_or((login, None), |(u, p)| (u, Some(p)));
        found.user = Some(decode(user)?).filter(|u| !u.is_empty());
        found.password = password.map(decode).transpose()?.map(SecretString::from);
    }
    read_parameters(query, &mut found)?;
    Ok(found)
}

fn fail<T>(text: &str) -> Result<T, UriError> {
    Err(UriError(text.into()))
}

/// What follows `//`, for a URI that names a single server.
fn after_scheme(uri: &str) -> Result<&str, UriError> {
    let Some((scheme, rest)) = uri.split_once("//") else {
        return fail("A connection URI starts with jdbc:mysql:// or mysql://.");
    };
    match scheme.to_ascii_lowercase().as_str() {
        "jdbc:mysql:" | "mysql:" => Ok(rest),
        "jdbc:mysql:loadbalance:" => {
            fail("Load balancing between servers is not supported. Give the address of one server.")
        }
        "jdbc:mysql:replication:" => {
            fail("Replication URIs are not supported. Give the address of one server.")
        }
        s if s.contains("+srv:") => {
            fail("Looking up servers through DNS SRV is not supported. Give the server's address.")
        }
        _ => fail("A connection URI starts with jdbc:mysql:// or mysql://."),
    }
}

fn read_server(text: &str) -> Result<HostPort, UriError> {
    if text.contains(',') {
        return fail("URIs with several hosts are not supported. Give the address of one server.");
    }
    if text.contains(['(', ')', '=']) {
        return fail("Write the server as host:port, without parentheses.");
    }
    let (host, port) = if let Some(rest) = text.strip_prefix('[') {
        let Some((host, after)) = rest.split_once(']') else {
            return fail("The IPv6 address has no closing bracket.");
        };
        if host.parse::<std::net::Ipv6Addr>().is_err() {
            return fail("The address in brackets is not an IPv6 address.");
        }
        let port = match after {
            "" => None,
            _ => match after.strip_prefix(':') {
                Some(port) => Some(port),
                None => return fail("Write the server as host:port."),
            },
        };
        (host.to_owned(), port)
    } else {
        let (host, port) = text.split_once(':').map_or((text, None), |(h, p)| (h, Some(p)));
        if port.is_some_and(|p| p.contains(':')) {
            return fail("Put brackets around an IPv6 address, as in [::1]:3306.");
        }
        (decode(host)?, port)
    };
    let port = match port {
        None | Some("") => DEFAULT_PORT,
        Some(port) => match port.parse() {
            Ok(port) if port > 0 => port,
            _ => return fail("The port is not a number from 1 to 65535."),
        },
    };
    // Connector/J connects to this Mac if no host is given.
    let host = if host.is_empty() { "localhost".to_owned() } else { host };
    if host.contains(|c: char| c.is_whitespace() || c.is_control() || "/?#@[]".contains(c)) {
        return fail("The host name contains characters that no host name has.");
    }
    Ok(HostPort { host, port })
}

fn read_parameters(query: &str, found: &mut ConnectionUri) -> Result<(), UriError> {
    // Names in small letters. Connector/J ignores case as well.
    let mut known: HashMap<String, String> = HashMap::new();
    for part in query.split('&').filter(|p| !p.is_empty()) {
        // Without a value it may be the rest of a password with an `&` in it.
        let Some((name, value)) = part.split_once('=') else {
            found.notices.push("Part of the URI after & has no value and was ignored.".into());
            continue;
        };
        let name = decode(name)?;
        let value = decode(value)?;
        let key = name.to_ascii_lowercase();
        if PARAMETERS.iter().any(|p| p.0 == key) {
            if known.get(&key).is_some_and(|before| *before != value) {
                return Err(UriError(format!("The URI sets {} twice.", spelled(&key))));
            }
            known.insert(key, value);
        } else if name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
            && name.len() <= 64
        {
            if !found.ignored.contains(&name) {
                found.ignored.push(name);
            }
        } else {
            found.notices.push("A parameter with an unusual name was ignored.".into());
        }
    }
    let mut take = |name: &str| known.remove(name).filter(|v| !v.is_empty());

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
    if let Some(value) = take("connecttimeout") {
        match value.parse() {
            // To Connector/J, 0 means to wait forever.
            Ok(0) => {}
            Ok(milliseconds) => found.timeout = Some(Duration::from_millis(milliseconds)),
            Err(_) => return fail("connectTimeout is not a number of milliseconds."),
        }
    }
    let zones = (take("connectiontimezone"), take("servertimezone"));
    if let (Some(new), Some(old)) = &zones
        && new != old
    {
        return fail("connectionTimeZone and serverTimezone differ. They mean the same.");
    }
    // These two mean what happens anyway: times are shown as the server sends them.
    let zone = zones.0.or(zones.1);
    let zone = zone.filter(|z| !["LOCAL", "SERVER"].contains(&z.to_ascii_uppercase().as_str()));
    if zone.as_ref().is_some_and(|z| z.len() > 64 || z.contains(char::is_control)) {
        return fail(
            "The time zone is not a name such as Europe/Berlin or an offset such as +01:00.",
        );
    }
    found.time_zone = zone;

    let mode = take("sslmode");
    let flag = |name: &str, value: Option<String>| match value.as_deref() {
        None => Ok(None),
        Some(v) if ["true", "yes"].iter().any(|t| v.eq_ignore_ascii_case(t)) => Ok(Some(true)),
        Some(v) if ["false", "no"].iter().any(|t| v.eq_ignore_ascii_case(t)) => Ok(Some(false)),
        Some(_) => Err(UriError(format!("{} is neither true nor false.", spelled(name)))),
    };
    let use_ssl = flag("usessl", take("usessl"))?;
    let require = flag("requiressl", take("requiressl"))?;
    let verify = flag("verifyservercertificate", take("verifyservercertificate"))?;
    let old_style = use_ssl.is_some() || require.is_some() || verify.is_some();
    let mode = match mode {
        Some(mode) => {
            if old_style {
                found
                    .notices
                    .push("sslMode is used, and the older useSSL settings are ignored.".into());
            }
            Some(mode.to_ascii_uppercase())
        }
        None => match (use_ssl, require, verify) {
            (Some(false), ..) => Some("DISABLED".into()),
            (_, _, Some(true)) => Some("VERIFY_CA".into()),
            (_, Some(true), _) => Some("REQUIRED".into()),
            (Some(true), ..) => Some("PREFERRED".into()),
            _ => None,
        },
    };
    if let Some(mode) = mode {
        found.tls = Some(tls_mode(&mode, found)?);
    }
    Ok(())
}

/// The TRD's table of `sslMode` values.
fn tls_mode(mode: &str, found: &mut ConnectionUri) -> Result<TlsMode, UriError> {
    let (mode, notice) = match mode {
        "VERIFY_IDENTITY" => return Ok(TlsMode::Verify),
        "VERIFY_CA" => (
            TlsMode::Verify,
            "The server's host name is now checked too, not only its certificate.",
        ),
        "REQUIRED" => (
            TlsMode::RequireUnverified,
            "The connection is encrypted, but the server's identity is not checked.",
        ),
        "PREFERRED" => (
            TlsMode::RequireUnverified,
            "Encryption is now required. PREFERRED would fall back to an unencrypted connection. \
             The server's identity is not checked.",
        ),
        "DISABLED" if is_local(&found.server.host) => return Ok(TlsMode::Off),
        "DISABLED" => (
            TlsMode::Off,
            "Warning: this connection is not encrypted. Others on the network can read it.",
        ),
        _ => return fail("sslMode has a value that MySQL does not know."),
    };
    found.notices.push(notice.into());
    Ok(mode)
}

/// Whether a host is this Mac.
pub(crate) fn is_local(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// The parameters that have an effect, in small letters, and their usual spelling.
const PARAMETERS: [(&str, &str); 9] = [
    ("user", "user"),
    ("password", "password"),
    ("sslmode", "sslMode"),
    ("usessl", "useSSL"),
    ("requiressl", "requireSSL"),
    ("verifyservercertificate", "verifyServerCertificate"),
    ("connecttimeout", "connectTimeout"),
    ("connectiontimezone", "connectionTimeZone"),
    ("servertimezone", "serverTimezone"),
];

fn spelled(name: &str) -> &str {
    PARAMETERS.iter().find(|s| s.0 == name).map_or(name, |s| s.1)
}

fn decode(text: &str) -> Result<String, UriError> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        rest = after;
        if *first != b'%' {
            bytes.push(*first);
            continue;
        }
        let digit = |at: usize| after.get(at).and_then(|&b| (b as char).to_digit(16));
        let (Some(high), Some(low)) = (digit(0), digit(1)) else {
            return fail("A % is not followed by two hexadecimal digits. Write a plain % as %25.");
        };
        bytes.push((high * 16 + low) as u8);
        rest = &after[2..];
    }
    String::from_utf8(bytes).or_else(|_| fail("The URI contains characters that are not UTF-8."))
}

fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Writes a JDBC URI. Never includes the password.
pub fn write(settings: &ConnectionUri) -> String {
    let HostPort { host, port } = &settings.server;
    let host = if host.contains(':') { format!("[{host}]") } else { encode(host) };
    let schema = settings.schema.as_deref().map(encode).unwrap_or_default();
    let timeout = settings.timeout.map(|t| t.as_millis().to_string());
    let tls = settings.tls.map(|mode| match mode {
        TlsMode::Verify => "VERIFY_IDENTITY",
        TlsMode::RequireUnverified => "REQUIRED",
        TlsMode::Off => "DISABLED",
    });
    let parameters = [
        ("user", settings.user.as_deref()),
        ("sslMode", tls),
        ("connectTimeout", timeout.as_deref()),
        ("connectionTimeZone", settings.time_zone.as_deref()),
    ];
    let parameters: Vec<_> = parameters
        .into_iter()
        .filter_map(|(name, value)| Some(format!("{name}={}", encode(value?))))
        .collect();
    let query = if parameters.is_empty() { "" } else { "?" };
    format!("jdbc:mysql://{host}:{port}/{schema}{query}{}", parameters.join("&"))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::secrecy::ExposeSecret;

    fn ok(uri: &str) -> ConnectionUri {
        parse(uri).unwrap_or_else(|e| panic!("{uri}: {e}"))
    }

    fn password(uri: &ConnectionUri) -> Option<&str> {
        uri.password.as_ref().map(|p| p.expose_secret())
    }

    #[test]
    fn addresses() {
        for (uri, host, port, schema) in [
            ("jdbc:mysql://db.example.com:3307/shop", "db.example.com", 3307, Some("shop")),
            ("mysql://db.example.com/shop", "db.example.com", 3306, Some("shop")),
            ("JDBC:MySQL://db.example.com", "db.example.com", 3306, None),
            ("  jdbc:mysql://db.example.com/  ", "db.example.com", 3306, None),
            ("jdbc:mysql://[::1]:3307/shop", "::1", 3307, Some("shop")),
            ("jdbc:mysql://[2001:db8::1]", "2001:db8::1", 3306, None),
            ("jdbc:mysql:///shop", "localhost", 3306, Some("shop")),
            ("jdbc:mysql://h:/my%20shop%2F1", "h", 3306, Some("my shop/1")),
            ("jdbc:mysql://h?user=a", "h", 3306, None),
        ] {
            let found = ok(uri);
            assert_eq!(found.server, HostPort { host: host.into(), port }, "{uri}");
            assert_eq!(found.schema.as_deref(), schema, "{uri}");
        }
    }

    #[test]
    fn logins() {
        for (uri, user, secret) in [
            ("jdbc:mysql://h/s?user=app&password=pw", Some("app"), Some("pw")),
            ("mysql://app:pw@h/s", Some("app"), Some("pw")),
            ("mysql://app@h/s", Some("app"), None),
            ("mysql://a%40b:p%3A%25%2F@h", Some("a@b"), Some("p:%/")),
            ("mysql://app:p@w@h", Some("app"), Some("p@w")),
            ("jdbc:mysql://h?PASSWORD=a=b", None, Some("a=b")),
            ("jdbc:mysql://h?user=&password=", None, None),
        ] {
            let found = ok(uri);
            assert_eq!(found.user.as_deref(), user, "{uri}");
            assert_eq!(password(&found), secret, "{uri}");
            assert!(found.notices.is_empty(), "{uri}: {:?}", found.notices);
        }
        let both = ok("mysql://one:first@h?user=two&password=second");
        assert_eq!((both.user.as_deref(), password(&both)), (Some("one"), Some("first")));
        assert_eq!(both.notices.len(), 2);
    }

    #[test]
    fn tls_follows_the_table() {
        use TlsMode::*;
        for (parameters, mode, notice) in [
            ("sslMode=VERIFY_IDENTITY", Some(Verify), ""),
            ("sslMode=VERIFY_CA", Some(Verify), "host name is now checked"),
            ("sslMode=required", Some(RequireUnverified), "identity is not checked"),
            ("sslMode=PREFERRED", Some(RequireUnverified), "now required"),
            ("sslMode=DISABLED", Some(Off), "not encrypted"),
            ("useSSL=false", Some(Off), "not encrypted"),
            ("useSSL=false&requireSSL=true", Some(Off), "not encrypted"),
            ("useSSL=true", Some(RequireUnverified), "now required"),
            ("useSSL=true&requireSSL=true", Some(RequireUnverified), "identity is not checked"),
            ("requireSSL=true", Some(RequireUnverified), "identity is not checked"),
            ("useSSL=true&verifyServerCertificate=true", Some(Verify), "host name is now checked"),
            ("requireSSL=false", None, ""),
            ("sslMode=VERIFY_IDENTITY&useSSL=false", Some(Verify), "older useSSL"),
            ("", None, ""),
        ] {
            let found = ok(&format!("jdbc:mysql://db.example.com/s?{parameters}"));
            assert_eq!(found.tls, mode, "{parameters}");
            let notices = found.notices.join(" ");
            assert!(notices.contains(notice), "{parameters}: {notices}");
            assert_eq!(notices.is_empty(), notice.is_empty(), "{parameters}: {notices}");
        }
        for host in ["localhost", "127.0.0.1", "[::1]"] {
            let found = ok(&format!("jdbc:mysql://{host}/?sslMode=DISABLED"));
            assert_eq!((found.tls, found.notices.len()), (Some(Off), 0), "{host}");
        }
    }

    #[test]
    fn other_parameters() {
        let found = ok("jdbc:mysql://h?connectTimeout=2500&serverTimezone=Europe/Berlin\
                        &cachePrepStmts=true&cachePrepStmts=false&allowMultiQueries=true");
        assert_eq!(found.timeout, Some(Duration::from_millis(2500)));
        assert_eq!(found.time_zone.as_deref(), Some("Europe/Berlin"));
        assert_eq!(found.ignored, ["cachePrepStmts", "allowMultiQueries"]);
        assert_eq!(ok("jdbc:mysql://h?connectionTimeZone=%2B01:00").time_zone.unwrap(), "+01:00");
        assert_eq!(ok("jdbc:mysql://h?connectionTimeZone=SERVER").time_zone, None);
        assert_eq!(ok("jdbc:mysql://h?connectTimeout=0").timeout, None);
    }

    #[test]
    fn what_cannot_work_is_explained() {
        for (uri, expected) in [
            ("jdbc:mysql://a,b/s", "several hosts"),
            ("jdbc:mysql://a:1,b:2/s", "several hosts"),
            ("jdbc:mysql:loadbalance://a,b/s", "Load balancing"),
            ("jdbc:mysql:replication://a,b/s", "Replication"),
            ("jdbc:mysql+srv://a/s", "DNS SRV"),
            ("mysql+srv://a/s", "DNS SRV"),
            ("jdbc:mysql+srv:loadbalance://a/s", "DNS SRV"),
            ("jdbc:mysql://address=(host=a)(port=1)/s", "without parentheses"),
            ("jdbc:postgresql://a/s", "starts with"),
            ("db.example.com", "starts with"),
            ("", "starts with"),
            ("mysql://h:99999", "port"),
            ("mysql://h:0", "port"),
            ("mysql://h:x", "port"),
            ("mysql://::1", "brackets"),
            ("mysql://[::1", "closing bracket"),
            ("mysql://[x]", "not an IPv6"),
            ("mysql://h/a/b", "slash"),
            ("mysql://h?user=%zz", "hexadecimal"),
            ("mysql://h?user=%ff", "UTF-8"),
            ("mysql://h?sslMode=MAYBE", "sslMode"),
            ("mysql://h?useSSL=maybe", "useSSL is neither"),
            ("mysql://h?connectTimeout=soon", "connectTimeout"),
            ("mysql://h?sslMode=REQUIRED&sslmode=DISABLED", "sslMode twice"),
            ("mysql://h?connectionTimeZone=UTC&serverTimezone=CET", "differ"),
        ] {
            let error = parse(uri).expect_err(uri).to_string();
            assert!(error.contains(expected), "{uri}: {error}");
        }
    }

    #[test]
    fn no_message_quotes_a_password() {
        for uri in [
            "mysql://app:MARKER@h?sslMode=REQUIRED",
            "mysql://app:MARKER@h:port",
            "mysql://app:MARKER/x@h/s",
            "mysql://app:MARKER?x@h/s",
            "mysql://app:MARKER#x@h/s",
            "mysql://app:x%MARKER@h/s",
            "mysql:/app:MARKER@h/s",
            "mysql://app:MARKER@a,b",
            "MARKER",
            "mysql://h?password=x&MARKER",
            "mysql://h?password=x&MARKER%20!=1",
            "mysql://h?password=MARKER&password=other",
            "mysql://h?sslMode=MARKER",
            "mysql://h?connectTimeout=MARKER",
            "mysql://h?useSSL=MARKER",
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
            schema in proptest::option::of(".{1,12}"),
            user in proptest::option::of(".{1,12}"),
            tls in 0..4_usize,
            timeout in proptest::option::of(1..100_000_u64),
            zone in proptest::option::of("[A-Z][a-z]{2,8}/[A-Z][a-z]{2,8}|[+-][0-9]{2}:[0-9]{2}"),
        ) {
            let mut settings = ConnectionUri::new(HostPort { host, port });
            settings.schema = schema;
            settings.user = user;
            settings.password = Some("MARKER-secret".into());
            settings.tls = [None, Some(TlsMode::Verify), Some(TlsMode::RequireUnverified),
                Some(TlsMode::Off)][tls];
            settings.timeout = timeout.map(Duration::from_millis);
            settings.time_zone = zone;
            let written = write(&settings);
            prop_assert!(!written.contains("MARKER"));
            settings.password = None;
            let mut again = parse(&written).unwrap();
            again.notices.clear();
            prop_assert_eq!(&again, &settings);
            prop_assert_eq!(write(&again), written);
        }

        #[test]
        fn any_text_gives_an_answer(text in ".{0,60}", rest in "[a-z:/@?&=%#\\[\\],0-9]{0,40}") {
            let _ = parse(&text);
            let _ = parse(&format!("mysql://{rest}"));
        }
    }
}
