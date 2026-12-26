//! Numbers and times in the sentences about a run.

use std::time::Duration;

use jiff::ZonedDateTime;
use raptor_app::{End, RunSummary, StopReason, Tally};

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

/// When something was, on a clock. With the day if that was not today.
pub fn clock(at: &ZonedDateTime, now: &ZonedDateTime) -> String {
    let format = if at.date() == now.date() { "%H:%M:%S" } else { "%-d %b, %H:%M:%S" };
    at.strftime(format).to_string()
}

/// What a search has found, and where it looked if that is not everything.
pub fn matches(tally: Tally, partly: bool, complete: bool) -> String {
    let found = match tally.cells {
        0 => "No matches".into(),
        1 => "1 match".into(),
        cells => format!("{} matches", grouped(cells)),
    };
    match (partly, complete) {
        // Those that are hidden are loaded, too.
        (true, _) => format!("{found} in the shown rows"),
        (false, false) => format!("{found} in the loaded rows"),
        (false, true) if tally.cells > 1 => format!("{found} in {}", counted(tally.rows, "row")),
        (false, true) => found,
    }
}

/// How many rows are shown, such as `12 of 500 rows`. `None` shows all of them.
pub fn shown_of(shown: Option<u64>, rows: u64) -> String {
    match shown {
        Some(shown) => format!("{} of {}", grouped(shown), counted(rows, "row")),
        None => counted(rows, "row"),
    }
}

/// What a result holds, such as `500 rows, limit reached`.
pub fn held(shown: Option<u64>, rows: u64, end: Option<End>) -> String {
    let rows = shown_of(shown, rows);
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
        assert_eq!(
            held(None, 500, Some(End::Done(StopReason::RowLimit))),
            "500 rows, limit reached"
        );
        assert_eq!(held(None, 2, Some(End::Broken)), "2 rows, incomplete");
        let limit = Some(End::Done(StopReason::RowLimit));
        assert_eq!(held(Some(12), 1500, limit), "12 of 1,500 rows, limit reached");
    }

    #[test]
    fn a_clock_names_the_day_if_it_is_another_one() {
        let at = |text: &str| text.parse::<ZonedDateTime>().unwrap();
        let run = at("2026-02-03T09:05:06+01:00[Europe/Berlin]");
        assert_eq!(clock(&run, &at("2026-02-03T23:59:00+01:00[Europe/Berlin]")), "09:05:06");
        assert_eq!(clock(&run, &at("2026-02-04T00:01:00+01:00[Europe/Berlin]")), "3 Feb, 09:05:06");
    }

    #[test]
    fn a_search_says_where_it_looked() {
        let tally = |cells, rows| Tally { cells, rows };
        assert_eq!(matches(tally(0, 0), false, true), "No matches");
        assert_eq!(matches(tally(1, 1), false, true), "1 match");
        assert_eq!(matches(tally(1200, 1), false, true), "1,200 matches in 1 row");
        assert_eq!(matches(tally(2, 2), false, false), "2 matches in the loaded rows");
        assert_eq!(matches(tally(0, 0), true, false), "No matches in the shown rows");
    }

    #[test]
    fn a_statement_is_cut_to_a_line() {
        assert_eq!(start_of("SELECT\n  1"), "SELECT 1");
        let long = start_of(&"é".repeat(5000));
        assert_eq!((long.chars().count(), long.ends_with('…')), (100, true));
    }
}
