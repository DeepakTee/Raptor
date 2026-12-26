#![no_main]

use raptor_sql::{Literal, Token, TokenKind};

// Two bytes choose the kinds of the values and how long the text among them is.
// The rest is that text, and then the statement as the other targets read it.
libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let Some((&[kinds, length], rest)) = data.split_first_chunk::<2>() else { return };
    let Some((value, rest)) = rest.split_at_checked(usize::from(length) % 32) else { return };
    let Ok(value) = std::str::from_utf8(value) else { return };
    let Some((dialect, _, text)) = raptor_sql_fuzz::read(rest) else { return };
    let places = dialect.placeholders(text);
    if places.is_empty() {
        return;
    }
    let values: Vec<_> = (0..places.len())
        .map(|at| match (kinds >> (at % 4 * 2)) & 3 {
            0 => Literal::Null,
            1 => Literal::Number(format!("-{}.5", at)),
            // Mostly no number, which must be refused.
            2 => Literal::Number(value.into()),
            _ => Literal::Text(value.into()),
        })
        .collect();
    let Ok(filled) = dialect.fill(text, &values) else { return };

    // The same tokens as before, with one literal for each placeholder. Written
    // apart from the code that is tested.
    let see = |text: &str| {
        let mut tokens = dialect.tokens(text);
        tokens.retain(|token| token.kind != TokenKind::Whitespace);
        tokens
    };
    let after = see(&filled.text);
    let mut after = after.iter().peekable();
    let mut waiting = places.iter().zip(&values).peekable();
    let is_sign = |token: &Token| matches!(&filled.text[token.span.range()], "+" | "-");
    for token in see(text) {
        if let Some((_, value)) = waiting.next_if(|(place, _)| place.span == token.span) {
            let kind = match value {
                Literal::Null => TokenKind::ReservedWord,
                Literal::Number(_) => TokenKind::Number,
                Literal::Text(_) => TokenKind::Text,
            };
            if kind == TokenKind::Number {
                after.next_if(|token| is_sign(token));
            }
            let literal = after.next().expect("a literal");
            assert!(literal.kind == kind && literal.closed);
            assert_eq!(filled.original(literal.span.start), token.span.start);
        } else {
            let same = after.next().expect("the same token");
            assert_eq!(same.kind, token.kind);
            assert_eq!(&filled.text[same.span.range()], &text[token.span.range()]);
            assert_eq!(filled.original(same.span.start), token.span.start);
        }
    }
    assert!(after.next().is_none() && waiting.next().is_none());
    assert!(dialect.placeholders(&filled.text).is_empty());
});
