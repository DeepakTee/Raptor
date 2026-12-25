//! Comparing and matching names.

/// A name in the form used for every comparison that ignores case.
pub(crate) fn fold(name: &str) -> String {
    name.to_lowercase()
}

/// Byte offsets into `fold(name)` where a word starts, as in `customer_id` or
/// `customerId`. The first is always the first letter or digit.
pub(crate) fn word_starts(name: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut offset = 0;
    let mut previous = None::<char>;
    for c in name.chars() {
        let begins = c.is_alphanumeric()
            && previous.is_none_or(|p| {
                !p.is_alphanumeric()
                    || (c.is_uppercase() && !p.is_uppercase())
                    || (c.is_numeric() != p.is_numeric())
            });
        if begins {
            starts.push(offset);
        }
        offset += c.to_lowercase().map(char::len_utf8).sum::<usize>();
        previous = Some(c);
    }
    starts
}

/// How well a typed word matches a name. Smaller is better.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NameMatch {
    /// The whole name.
    Exact,
    /// The start of the name.
    Prefix,
    /// The starts of some of its words, in order: `cid` for `customer_id`.
    WordStart,
    /// Its letters appear in order.
    Fuzzy,
}

/// Matches a typed word against a name, ignoring case. `None` if it does not
/// match at all. An empty word is a prefix of everything.
pub fn match_name(typed: &str, name: &str) -> Option<NameMatch> {
    let (typed, folded) = (fold(typed), fold(name));
    if typed == folded {
        Some(NameMatch::Exact)
    } else if folded.starts_with(&typed) {
        Some(NameMatch::Prefix)
    } else if matches_word_starts(&typed, &folded, &word_starts(name)) {
        Some(NameMatch::WordStart)
    } else {
        let mut letters = folded.chars();
        typed.chars().all(|t| letters.any(|l| l == t)).then_some(NameMatch::Fuzzy)
    }
}

/// Whether `typed` is made of prefixes of words of `folded`, in order. Words may
/// be skipped. `_` in `typed` is optional: `c_id` works like `cid`.
///
/// Takes time in proportion to `typed` times `folded`, whatever they contain.
pub(crate) fn matches_word_starts(typed: &str, folded: &str, starts: &[usize]) -> bool {
    let typed: Vec<char> = typed.chars().filter(|c| c.is_alphanumeric()).collect();
    if typed.is_empty() {
        return false;
    }
    // reached[n]: the words so far can spell the first n letters of `typed`.
    let mut reached = vec![false; typed.len() + 1];
    reached[0] = true;
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(folded.len());
        // From the longest down, so one word is not used twice.
        for from in (0..typed.len()).rev().filter(|&n| reached[n]).collect::<Vec<_>>() {
            for (n, letter) in folded[start..end].chars().enumerate() {
                if typed.get(from + n) != Some(&letter) {
                    break;
                }
                reached[from + n + 1] = true;
            }
        }
    }
    reached[typed.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_start_after_separators_case_changes_and_digits() {
        assert_eq!(word_starts("customer_id"), [0, 9]);
        assert_eq!(word_starts("customerId"), [0, 8]);
        assert_eq!(word_starts("_private__x"), [1, 10]);
        assert_eq!(word_starts("address2line"), [0, 7, 8]);
        assert_eq!(word_starts("HTTPServer"), [0]);
        assert_eq!(word_starts("größe_übrig"), [0, 8]);
        assert_eq!(word_starts("İd_x"), [0, 5], "a letter that grows when folded");
        assert!(word_starts("__").is_empty());
        assert!(word_starts("").is_empty());
    }

    #[test]
    fn matches_are_graded() {
        use NameMatch::*;
        for (typed, name, expected) in [
            ("ID", "id", Some(Exact)),
            ("cust", "Customer_ID", Some(Prefix)),
            ("", "anything", Some(Prefix)),
            ("cid", "customer_id", Some(WordStart)),
            ("custid", "customer_id", Some(WordStart)),
            ("c_id", "customer_id", Some(WordStart)),
            ("id", "customer_id", Some(WordStart)),
            ("oid", "order_item_id", Some(WordStart)),
            ("ctid", "customer_id", Some(Fuzzy)),
            ("cx", "customer_id", None),
            ("di", "customer_id", None),
            ("_", "customer_id", Some(Fuzzy)),
        ] {
            assert_eq!(match_name(typed, name), expected, "{typed} in {name}");
        }
    }

    #[test]
    fn a_word_is_not_used_twice() {
        assert!(!matches_word_starts("cc", "customer", &[0]));
        assert!(matches_word_starts("cc", "customer_city", &[0, 9]));
    }
}
