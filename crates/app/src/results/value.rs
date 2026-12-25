//! Values as text. Nothing here changes a value: it is shown as it is, or as hex.

use raptor_db::ValueKind;

use crate::CellValue;

/// The start of a value, for one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    /// `NULL`.
    Null,
    /// The value or its start, without line breaks.
    Text {
        /// What to draw.
        text: String,
        /// There is more of it than is shown, or it has several lines.
        cut: bool,
    },
    /// Bytes as hex with their count.
    Binary(String),
}

/// A value as plain data. Text that is not valid is bytes, so that nothing is
/// lost.
pub(super) fn cell_value(bytes: Option<&[u8]>, kind: ValueKind) -> CellValue {
    match bytes {
        None => CellValue::Null,
        Some(bytes) if kind == ValueKind::Binary => CellValue::Binary(bytes.into()),
        Some(bytes) => match std::str::from_utf8(bytes) {
            Ok(text) => CellValue::Text(text.into()),
            Err(_) => CellValue::Binary(bytes.into()),
        },
    }
}

pub(super) fn shown(bytes: Option<&[u8]>, kind: ValueKind, letters: usize) -> Shown {
    let Some(bytes) = bytes else { return Shown::Null };
    // Looks only at the start, because the value may have megabytes. The bytes
    // that a cut leaves of a letter are no error.
    let start = &bytes[..bytes.len().min(letters.saturating_mul(4).saturating_add(4))];
    let text = match std::str::from_utf8(start) {
        _ if kind == ValueKind::Binary => None,
        Ok(text) => Some(text),
        Err(error) if start.len() < bytes.len() && error.error_len().is_none() => {
            std::str::from_utf8(&start[..error.valid_up_to()]).ok()
        }
        Err(_) => None,
    };
    let Some(text) = text else { return Shown::Binary(hex(bytes, letters / 2)) };
    let end = text.char_indices().nth(letters).map_or(text.len(), |(at, _)| at);
    let line = &text[..end];
    let plain = !line.contains(|c: char| c.is_control());
    let shown = if plain {
        line.to_owned()
    } else {
        // A sign for each, so that two values that differ also look different.
        line.chars().map(|c| if c.is_control() { control_picture(c) } else { c }).collect()
    };
    Shown::Text { text: shown, cut: end < bytes.len() || !plain }
}

/// The sign that stands for a control character, such as `␊` for a line break.
fn control_picture(c: char) -> char {
    match u32::from(c) {
        code @ 0..0x20 => char::from_u32(0x2400 + code).unwrap_or('␦'),
        0x7f => '␡',
        _ => '␦',
    }
}

/// Bytes as `0x00FF10 (3 bytes)`, cut after some of them.
fn hex(bytes: &[u8], most: usize) -> String {
    use std::fmt::Write as _;
    let mut text = String::from("0x");
    for byte in bytes.iter().take(most.max(1)) {
        let _ = write!(text, "{byte:02X}");
    }
    let more = if bytes.len() > most.max(1) { "…" } else { "" };
    let unit = if bytes.len() == 1 { "byte" } else { "bytes" };
    let _ = write!(text, "{more} ({} {unit})", bytes.len());
    text
}

/// Puts JSON on several lines. It moves only white space between tokens, so
/// that every number and text stays as it is. Text that is no JSON comes back
/// in some layout, but complete.
pub fn indent_json(json: &str) -> String {
    let mut out = String::with_capacity(json.len() * 2);
    let mut depth = 0_usize;
    let (mut in_text, mut escaped) = (false, false);
    let mut letters = json.chars().peekable();
    let new_line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    while let Some(letter) = letters.next() {
        if in_text {
            out.push(letter);
            in_text = escaped || letter != '"';
            escaped = letter == '\\' && !escaped;
            continue;
        }
        match letter {
            '"' => {
                in_text = true;
                out.push(letter);
            }
            '{' | '[' => {
                out.push(letter);
                while letters.next_if(|c| c.is_ascii_whitespace()).is_some() {}
                if let Some(end) = letters.next_if(|c| matches!(c, '}' | ']')) {
                    out.push(end);
                } else {
                    depth += 1;
                    new_line(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                new_line(&mut out, depth);
                out.push(letter);
            }
            ',' => {
                out.push(letter);
                new_line(&mut out, depth);
            }
            ':' => out.push_str(": "),
            letter if letter.is_ascii_whitespace() => {}
            letter => out.push(letter),
        }
    }
    out
}
