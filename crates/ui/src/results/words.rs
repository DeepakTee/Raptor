//! Numbers and times in the sentences about a run.

use std::time::Duration;

use raptor_app::{End, RunSummary, StopReason};

/// `1234567` as `1,234,567`.
pub fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (ix, digit) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// An estimate or a time, without digits that say nothing.
pub fn amount(value: f64) -> String {
    if value >= 1000. {
        return grouped(value.round() as u64);
    }
    let digits = if value < 1. { 3 } else { 2 };
    let text = format!("{value:.digits$}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// `1 row` or `2 rows`.
pub fn counted(number: u64, unit: &str) -> String {
    format!("{} {unit}{}", grouped(number), if number == 1 { "" } else { "s" })
}

/// How long something took.
pub fn lasted(time: Duration) -> String {
    match time.as_millis() {
        ms @ 0..1000 => format!("{ms} ms"),
        ms @ 1000..60_000 => format!("{}.{} s", ms / 1000, ms % 1000 / 100),
        ms => format!("{} min {} s", ms / 60_000, ms % 60_000 / 1000),
    }
}

/// `1536` as `1.5 KB`.
pub fn sized(bytes: u64) -> String {
    const UNITS: [&str; 3] = ["KB", "MB", "GB"];
    if bytes < 1024 {
        return counted(bytes, "byte");
    }
    let mut size = bytes as f64 / 1024.;
    let mut unit = 0;
    while size >= 1024. && unit + 1 < UNITS.len() {
        size /= 1024.;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

/// What a result holds, such as `500 rows, limit reached`.
pub fn held(rows: u64, end: Option<End>) -> String {
    let rows = counted(rows, "row");
    match end {
        None | Some(End::Done(StopReason::Complete)) => rows,
        Some(End::Done(StopReason::RowLimit)) => format!("{rows}, limit reached"),
        Some(End::Done(StopReason::MemoryLimit)) => {
            format!("{rows}, incomplete because the result takes too much memory")
        }
        Some(End::Broken) => format!("{rows}, incomplete"),
    }
}

/// How a statement without rows ended.
pub fn changed(summary: &RunSummary) -> String {
    format!("{} affected, {}", counted(summary.affected_rows, "row"), lasted(summary.elapsed))
}

/// The start of a statement, on one line.
pub fn start_of(statement: &str) -> String {
    const LETTERS: usize = 100;
    let mut line = String::new();
    // Not all of it, because it may hold megabytes of values.
    for word in statement.split_whitespace().take(LETTERS) {
        if !line.is_empty() {
            line.push(' ');
        }
        line.extend(word.chars().take(LETTERS + 1));
        if line.chars().count() > LETTERS {
            break;
        }
    }
    if line.chars().count() > LETTERS {
        line = line.chars().take(LETTERS - 1).collect();
        line.push('…');
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_times_are_easy_to_read() {
        assert_eq!([0, 999, 1000, 1_234_567].map(grouped), ["0", "999", "1,000", "1,234,567"]);
        assert_eq!(counted(1, "row"), "1 row");
        assert_eq!(
            [0., 0.0357, 0.35, 12.504, 100., 1.5e6].map(amount),
            ["0", "0.036", "0.35", "12.5", "100", "1,500,000"]
        );
        assert_eq!(
            [7, 1250, 125_000].map(|ms| lasted(Duration::from_millis(ms))),
            ["7 ms", "1.2 s", "2 min 5 s"]
        );
        assert_eq!([1, 1023, 1536].map(sized), ["1 byte", "1,023 bytes", "1.5 KB"]);
        assert_eq!(sized(256 * 1024 * 1024), "256.0 MB");
        assert_eq!(held(500, Some(End::Done(StopReason::RowLimit))), "500 rows, limit reached");
        assert_eq!(held(2, Some(End::Broken)), "2 rows, incomplete");
    }

    #[test]
    fn a_statement_is_cut_to_a_line() {
        assert_eq!(start_of("SELECT\n  1"), "SELECT 1");
        let long = start_of(&"é".repeat(5000));
        assert_eq!((long.chars().count(), long.ends_with('…')), (100, true));
    }
}
