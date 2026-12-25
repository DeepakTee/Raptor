use std::ops::Range;

/// What turning lines into comments, or back, does to the text.
#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    /// What to replace: whole lines.
    pub range: Range<usize>,
    /// What to replace it with.
    pub text: String,
    /// What to select afterwards.
    pub selection: Range<usize>,
}

const MARK: &str = "--";

/// Turns the selected lines into comments. If all of them are comments, turns
/// them back. Empty lines stay as they are.
pub fn toggle(text: &str, selection: Range<usize>) -> Change {
    let start = text[..selection.start].rfind('\n').map_or(0, |at| at + 1);
    // A selection that ends at the start of a line does not mean that line.
    let last = if selection.is_empty() { selection.end } else { selection.end - 1 };
    let last = (0..=last).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0).max(start);
    let end = text[last..].find('\n').map_or(text.len(), |at| last + at);
    let lines: Vec<&str> = text[start..end].split('\n').collect();
    let full = || lines.iter().filter(|line| !line.trim().is_empty());
    let undo = full().count() > 0 && full().all(|line| line.trim_start().starts_with(MARK));
    // The marks stand in one column, left of the least indented line.
    let indent = full().map(|line| line.len() - line.trim_start().len()).min().unwrap_or(0);

    let (mut from, mut to) = (selection.start, selection.end);
    let (mut new, mut at) = (String::new(), start);
    for (row, line) in lines.iter().enumerate() {
        if row > 0 {
            new.push('\n');
        }
        // Lines may be indented with characters of different length.
        let mut cut = indent.min(line.len());
        while !line.is_char_boundary(cut) {
            cut -= 1;
        }
        // Where this line changes, what goes and what comes.
        let (place, gone, added) = if line.trim().is_empty() && lines.len() > 1 {
            (0, 0, "")
        } else if undo {
            let place = line.len() - line.trim_start().len();
            let space = line[place + MARK.len()..].starts_with(' ');
            (place, MARK.len() + usize::from(space), "")
        } else {
            (cut, 0, "-- ")
        };
        new.push_str(&line[..place]);
        new.push_str(added);
        new.push_str(&line[place + gone..]);
        let moved = |old: usize, new: &mut usize| {
            let place = at + place;
            if old >= place + gone {
                *new = *new + added.len() - gone;
            } else if old > place {
                *new -= old - place;
            }
        };
        moved(selection.start, &mut from);
        moved(selection.end, &mut to);
        at += line.len() + 1;
    }
    Change { range: start..end, text: new, selection: from..to.max(from) }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::toggle;

    /// `|` marks the ends of the selection, or the cursor.
    fn run(marked: &str) -> String {
        let from = marked.find('|').unwrap();
        let text = marked.replacen('|', "", 1);
        let to = text.find('|');
        let text = text.replace('|', "");
        let change = toggle(&text, from..to.unwrap_or(from));
        let mut text = text;
        text.replace_range(change.range, &change.text);
        text.insert(change.selection.end, '|');
        if to.is_some() {
            text.insert(change.selection.start, '|');
        }
        text
    }

    #[test]
    fn lines_become_comments_and_back() {
        for (before, after) in [
            ("SELECT |1", "-- SELECT |1"),
            ("-- SELECT |1", "SELECT |1"),
            ("--SELECT |1", "SELECT |1"),
            ("a\n|b\nc|\nd", "a\n-- |b\n-- c|\nd"),
            ("|a\nb\n|c", "-- |a\n-- b\n|c"),
            ("  |a\n    b|", "  -- |a\n  --   b|"),
            ("|a\n\nb|", "-- |a\n\n-- b|"),
            ("|-- a\nb|", "-- |-- a\n-- b|"),
            ("-|- a", "|a"),
            ("|", "-- |"),
        ] {
            assert_eq!(run(before), after, "{before:?}");
        }
    }

    proptest! {
        #[test]
        fn twice_changes_nothing(text in "[a \n]{0,20}", at in 0..21_usize, length in 0..21_usize) {
            let from = at.min(text.len());
            let to = (from + length).min(text.len());
            let first = toggle(&text, from..to);
            let mut once = text.clone();
            once.replace_range(first.range.clone(), &first.text);
            let second = toggle(&once, first.selection);
            let mut twice = once;
            twice.replace_range(second.range, &second.text);
            prop_assert_eq!(twice, text);
        }
    }
}
