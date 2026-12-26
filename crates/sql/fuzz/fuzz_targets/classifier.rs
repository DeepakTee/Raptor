#![no_main]

use raptor_sql::StatementKind;

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let Some((dialect, _, text)) = raptor_sql_fuzz::read(data) else { return };
    let facts = dialect.inspect(text);
    // A safety rule: nothing but a write can touch every row.
    assert!(!facts.affects_every_row || !matches!(facts.kind, StatementKind::Read));
    // What Explain sends after its own `EXPLAIN` is one statement, and no `EXPLAIN`
    // (EXP-4).
    if let Ok(found) = dialect.explainable(text) {
        let own = &text[found.start..];
        assert_eq!(dialect.split(own).len(), 1);
        assert_eq!(found.facts, dialect.inspect(own));
        assert!(!own.to_uppercase().starts_with("EXPLAIN"));
    }
});
