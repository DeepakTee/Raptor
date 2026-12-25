#![no_main]

use raptor_db::{ConnectionUri, UriError, mysql, postgres, secrecy::ExposeSecret};

libfuzzer_sys::fuzz_target!(|text: &str| {
    check(text, mysql::uri::parse, mysql::uri::write);
    check(text, postgres::uri::parse, postgres::uri::write);
});

fn check(
    text: &str,
    parse: fn(&str) -> Result<ConnectionUri, UriError>,
    write: fn(&ConnectionUri) -> String,
) {
    let Ok(first) = parse(text) else { return };
    // What we write, we read back the same, and it holds no password.
    let written = write(&first);
    let second = parse(&written).expect("our own URI is valid");
    assert!(second.password.is_none());
    assert_eq!(write(&second), written);
    assert_eq!((&second.server, &second.schema), (&first.server, &first.schema));
    assert_eq!(second.database, first.database);
    assert_eq!((&second.user, second.tls), (&first.user, first.tls));
    // Long enough not to occur by chance.
    if let Some(password) = &first.password
        && password.expose_secret().len() >= 12
        && !text.replacen(password.expose_secret(), "", 1).contains(password.expose_secret())
    {
        assert!(!format!("{first:?} {:?}", first.notices).contains(password.expose_secret()));
    }
}
