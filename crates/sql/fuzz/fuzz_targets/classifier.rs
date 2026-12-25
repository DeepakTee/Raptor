#![no_main]

use raptor_sql::{Language, StatementKind};

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let Some((dialect, _, text)) = raptor_sql_fuzz::read(data) else { return };
    let facts = dialect.inspect(text);
    // A safety rule: nothing but a write can touch every row.
    assert!(!facts.affects_every_row || !matches!(facts.kind, StatementKind::Read));
});
