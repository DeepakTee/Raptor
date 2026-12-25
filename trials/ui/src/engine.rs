//! Fake suggestions and a toy lexer. Stand-ins for the `sql` crate.

use std::ops::Range;

/// Already ranked: deliberately neither alphabetical nor by length.
pub const NAMES: &[(&str, &str)] = &[
    ("orders", "table"),
    ("customers", "table"),
    ("order_items", "table"),
    ("customer_id", "bigint"),
    ("created_at", "datetime"),
    ("name", "varchar"),
    ("status", "enum"),
    ("total", "decimal"),
    ("email", "varchar"),
    ("id", "bigint"),
    ("products", "table"),
    ("FROM", "keyword"),
    ("WHERE", "keyword"),
    ("JOIN", "keyword"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub label: String,
    pub detail: String,
}

pub fn item(label: &str, detail: &str) -> Item {
    Item {
        label: label.into(),
        detail: detail.into(),
    }
}

/// The word before `offset`, and the matching items in rank order.
pub fn suggest(before: &str, forced: bool) -> (Range<usize>, Vec<Item>) {
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
        .last()
        .map_or(before.len(), |(i, _)| i);
    let word = before[start..].to_lowercase();
    let after_dot = before[..start].ends_with('.');
    if word.is_empty() && !after_dot && !forced {
        return (start..start, vec![]);
    }
    let items = NAMES
        .iter()
        .filter(|(name, _)| name.to_lowercase().starts_with(&word))
        .map(|(name, detail)| item(name, detail))
        .collect();
    (start..before.len(), items)
}

/// One clear continuation: the foreign-key condition after `ON `.
pub fn inline(before: &str) -> Option<&'static str> {
    before.ends_with(" ON ").then_some("o.customer_id = c.id")
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Token {
    Keyword,
    Text,
    Comment,
    Number,
    Plain,
}

/// Covers the whole input, in order, without gaps.
pub fn lex(text: &str) -> Vec<(Range<usize>, Token)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80;
        let token = match bytes[i] {
            b'\'' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'\'' {
                    i += 1;
                }
                i = (i + 1).min(bytes.len());
                Token::Text
            }
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                Token::Comment
            }
            b if word(b) => {
                while i < bytes.len() && word(bytes[i]) {
                    i += 1;
                }
                let upper = text[start..i].to_ascii_uppercase();
                if b.is_ascii_digit() {
                    Token::Number
                } else if matches!(
                    upper.as_str(),
                    "SELECT" | "FROM" | "JOIN" | "ON" | "WHERE" | "AND" | "ORDER" | "BY" | "LIMIT"
                ) {
                    Token::Keyword
                } else {
                    Token::Plain
                }
            }
            _ => {
                while i < bytes.len() && !word(bytes[i]) && !matches!(bytes[i], b'\'' | b'-') {
                    i += 1;
                }
                i = i.max(start + 1);
                Token::Plain
            }
        };
        out.push((start..i, token));
    }
    out
}

/// 2,000 lines of plausible SQL.
pub fn document(lines: usize) -> String {
    (0..lines)
        .map(|n| match n % 8 {
            0 => format!("-- report {}\n", n / 8),
            1 => "SELECT c.name, o.total, o.status, COUNT(*) AS n\n".into(),
            2 => "FROM orders o\n".into(),
            3 => "JOIN customers c ON o.customer_id = c.id\n".into(),
            4 => format!("WHERE o.total > {n} AND o.status = 'paid'\n"),
            5 => "ORDER BY o.created_at\n".into(),
            6 => "LIMIT 100;\n".into(),
            _ => "\n".into(),
        })
        .collect()
}
