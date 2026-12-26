//! Sorting. It makes a list of row numbers and moves no data (RES-5).

use std::cmp::Ordering;

use raptor_db::ValueKind;
use serde::{Deserialize, Serialize};

use super::Rows;

/// What to sort by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SortBy {
    /// The column's position.
    pub column: usize,
    /// Largest first.
    pub descending: bool,
}

/// The rows of a result in another order.
pub(super) struct Order {
    pub by: SortBy,
    /// Rows as the server sent them, by the position where they are shown.
    pub rows: Vec<u32>,
}

impl Order {
    /// Sorts. `NULL` is less than everything, as MySQL has it. Equal rows stay in
    /// the server's order.
    pub fn new(rows: &Rows, by: SortBy, kind: ValueKind) -> Self {
        // More rows than this do not fit into the memory of a result.
        let count = u32::try_from(rows.total).unwrap_or(u32::MAX);
        let mut values: Vec<(Option<&[u8]>, u32)> =
            (0..count).map(|row| (rows.bytes(u64::from(row), by.column), row)).collect();
        let sort = |values: &mut Vec<(Option<&[u8]>, u32)>, compare: Compare| {
            values.sort_unstable_by(|(a, first), (b, second)| {
                let order = match (a, b) {
                    (Some(a), Some(b)) => compare(a, b),
                    (a, b) => a.is_some().cmp(&b.is_some()),
                };
                let order = if by.descending { order.reverse() } else { order };
                order.then(first.cmp(second))
            });
        };
        match kind {
            ValueKind::Integer | ValueKind::Decimal => sort(&mut values, numbers),
            ValueKind::Float => sort(&mut values, floats),
            ValueKind::Temporal => sort(&mut values, times),
            ValueKind::Text => sort(&mut values, texts),
            ValueKind::Binary | ValueKind::Json => sort(&mut values, <[u8]>::cmp),
        }
        Self { by, rows: values.into_iter().map(|(_, row)| row).collect() }
    }

    pub fn memory(&self) -> u64 {
        (self.rows.capacity() * size_of::<u32>()) as u64
    }
}

type Compare = fn(&[u8], &[u8]) -> Ordering;

/// Compares whole and decimal numbers of any length by their digits.
fn numbers(a: &[u8], b: &[u8]) -> Ordering {
    let order = word(a).cmp(&word(b));
    if order.is_ne() || word(a) != 0 {
        return order;
    }
    let (a, b) = (Number::of(a), Number::of(b));
    match (a.negative, b.negative) {
        (false, true) => Ordering::Greater,
        (true, false) => Ordering::Less,
        (false, false) => a.size(&b),
        (true, true) => b.size(&a),
    }
}

/// Where PostgreSQL puts what has no digits: `NaN` after everything.
fn word(text: &[u8]) -> i8 {
    match text {
        b"-Infinity" => -1,
        b"Infinity" => 1,
        b"NaN" => 2,
        _ => 0,
    }
}

struct Number<'a> {
    negative: bool,
    /// Without zeros at the start.
    whole: &'a [u8],
    /// Without zeros at the end.
    part: &'a [u8],
}

impl<'a> Number<'a> {
    fn of(text: &'a [u8]) -> Self {
        let (negative, digits) = match text {
            [b'-', rest @ ..] => (true, rest),
            [b'+', rest @ ..] => (false, rest),
            text => (false, text),
        };
        let point = digits.iter().position(|b| *b == b'.');
        let (whole, part) = digits.split_at(point.unwrap_or(digits.len()));
        let part = part.get(1..).unwrap_or_default();
        let start = whole.iter().position(|b| *b != b'0').unwrap_or(whole.len());
        let end = part.iter().rposition(|b| *b != b'0').map_or(0, |last| last + 1);
        let (whole, part) = (&whole[start..], &part[..end]);
        // `-0.00` is zero.
        Self { negative: negative && !(whole.is_empty() && part.is_empty()), whole, part }
    }

    fn size(&self, other: &Self) -> Ordering {
        let length = self.whole.len().cmp(&other.whole.len());
        length.then_with(|| self.whole.cmp(other.whole)).then_with(|| self.part.cmp(other.part))
    }
}

fn floats(a: &[u8], b: &[u8]) -> Ordering {
    let parse = |text: &[u8]| std::str::from_utf8(text).ok()?.parse::<f64>().ok();
    match (parse(a), parse(b)) {
        // `NaN` comes after all numbers. If it were equal to them, there would be
        // no order at all.
        (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or_else(|| a.is_nan().cmp(&b.is_nan())),
        (a, b) => a.is_some().cmp(&b.is_some()),
    }
}

/// Dates sort by their text. Times such as `-838:59:59` need a closer look.
fn times(a: &[u8], b: &[u8]) -> Ordering {
    let is_time = |text: &[u8]| {
        let colon = text.iter().position(|b| *b == b':');
        colon.is_some() && !text.contains(&b' ')
    };
    if !is_time(a) || !is_time(b) {
        return a.cmp(b);
    }
    let split = |text: &[u8]| {
        let negative = text.starts_with(b"-");
        let text = if negative { &text[1..] } else { text };
        let colon = text.iter().position(|b| *b == b':').unwrap_or(text.len());
        let hours = text[..colon].iter().filter(|b| b.is_ascii_digit());
        let hours =
            hours.fold(0_u64, |sum, b| sum.saturating_mul(10).saturating_add(u64::from(b - b'0')));
        (negative, hours, text[colon..].to_vec())
    };
    let ((less_a, hours_a, rest_a), (less_b, hours_b, rest_b)) = (split(a), split(b));
    let size = hours_a.cmp(&hours_b).then_with(|| rest_a.cmp(&rest_b));
    match (less_a, less_b) {
        (false, false) => size,
        (true, true) => size.reverse(),
        (less_a, less_b) => less_b.cmp(&less_a),
    }
}

/// Compares text without regard to case, and by its bytes if that is equal. The
/// server's own rules depend on the collation, which is not known here.
fn texts(a: &[u8], b: &[u8]) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        // Most pairs differ early, so this makes no copies.
        let pairs =
            a.iter().zip(b).map(|(a, b)| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));
        let first = { pairs }.find(|order| order.is_ne());
        let order = first.unwrap_or_else(|| a.len().cmp(&b.len()));
        return order.then_with(|| a.cmp(b));
    }
    let lower = |text| String::from_utf8_lossy(text).to_lowercase();
    lower(a).cmp(&lower(b)).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(compare: Compare, texts: &[&str]) -> bool {
        texts.is_sorted_by(|a, b| compare(a.as_bytes(), b.as_bytes()).is_lt())
    }

    #[test]
    fn numbers_compare_by_value_whatever_their_length() {
        assert!(sorted(
            numbers,
            &[
                "-12345678901234567890123456789012345.2",
                "-12345678901234567890123456789012345.123",
                "-9223372036854775808",
                "-10",
                "-9.5",
                "-9",
                "-0.001",
                "0",
                "0.000000000000000000000000000001",
                "0.09",
                "0.1",
                "2",
                "10",
                "9223372036854775807",
                "18446744073709551615",
                "18446744073709551615.5",
            ]
        ));
        for (a, b) in [("0", "-0.00"), ("1.50", "1.5"), ("007", "7"), ("+3", "3")] {
            assert_eq!(numbers(a.as_bytes(), b.as_bytes()), Ordering::Equal, "{a} {b}");
        }
    }

    #[test]
    fn times_and_dates_compare_by_value() {
        assert!(sorted(
            times,
            &[
                "-838:59:59",
                "-10:00:00",
                "-01:00:00.5",
                "-01:00:00",
                "00:00:00",
                "09:00:00",
                "10:00:00",
                "100:00:00",
                "838:59:59"
            ]
        ));
        assert!(sorted(
            times,
            &[
                "0000-00-00",
                "1000-01-01",
                "2026-02-28",
                "2026-02-28 00:00:00.000001",
                "2026-02-28 23:59:59",
                "9999-12-31"
            ]
        ));
    }

    #[test]
    fn floats_and_texts_compare_as_people_expect() {
        assert!(sorted(floats, &["-1e30", "-2", "0", "1e-5", "9", "10", "1.5e10"]));
        assert!(sorted(texts, &["", "Apfel", "apfel", "Zebra", "zebra", "Äpfel", "äpfel"]));
    }
}
