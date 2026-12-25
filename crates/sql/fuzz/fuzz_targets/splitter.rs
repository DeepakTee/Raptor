#![no_main]

use raptor_sql::Language;

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let Some((dialect, _, text)) = raptor_sql_fuzz::read(data) else { return };
    let mut end = 0;
    for statement in dialect.split(text) {
        assert!(statement.extent.start >= end, "extents are in order");
        assert!(statement.extent.start <= statement.text.start);
        assert!(statement.text.end <= statement.extent.end);
        // Not `trim`: to MySQL, a non-breaking space is a name.
        assert!(!text[statement.text.range()].trim_ascii().is_empty());
        end = statement.extent.end;
    }
    assert!(end <= text.len());
});
