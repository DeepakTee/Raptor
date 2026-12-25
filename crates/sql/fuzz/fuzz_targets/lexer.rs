#![no_main]

use raptor_sql::Language;

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let Some((dialect, _, text)) = raptor_sql_fuzz::read(data) else { return };
    let mut end = 0;
    for token in dialect.tokens(text) {
        assert_eq!(token.span.start, end, "tokens touch");
        assert!(token.span.end > end, "no token is empty");
        assert!(text.is_char_boundary(token.span.end));
        end = token.span.end;
    }
    assert_eq!(end, text.len(), "tokens cover the text");
});
