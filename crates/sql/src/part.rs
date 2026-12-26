use crate::TokenKind;

/// A token that is not trivia, as the classifiers see it.
#[derive(Clone, Copy)]
pub(crate) struct Part<'a> {
    pub kind: TokenKind,
    pub text: &'a str,
    /// How many parentheses are open around it. Both of a pair have the depth
    /// outside.
    pub depth: usize,
    /// It touches the token before it.
    pub adjacent: bool,
}

impl Part<'_> {
    /// Whether it is an unquoted word.
    pub fn is_unquoted(&self) -> bool {
        matches!(self.kind, TokenKind::ReservedWord | TokenKind::Word)
    }

    /// Whether it is this keyword, given in upper case.
    pub fn is(&self, word: &str) -> bool {
        self.is_unquoted() && self.text.eq_ignore_ascii_case(word)
    }

    pub fn is_any(&self, words: &[&str]) -> bool {
        words.iter().any(|word| self.is(word))
    }

    /// Where it starts in the text that it is from.
    pub fn start(&self, text: &str) -> usize {
        self.text.as_ptr() as usize - text.as_ptr() as usize
    }

    pub fn is_symbol(&self, symbol: &str) -> bool {
        matches!(self.kind, TokenKind::Punctuation | TokenKind::Operator) && self.text == symbol
    }
}

/// Whether these parentheses are followed by `AS (`, as in a list of CTEs.
pub(crate) fn columns_of_cte(parts: &[Part<'_>]) -> bool {
    let depth = parts[0].depth;
    let close = parts.iter().skip(1).position(|p| p.is_symbol(")") && p.depth == depth);
    let after = |n| close.and_then(|close| parts.get(close + 1 + n));
    after(1).is_some_and(|p| p.is("AS")) && after(2).is_some_and(|p| p.is_symbol("("))
}

/// `ROW_COUNT()`, also in `GET DIAGNOSTICS`. Too much is harmless here.
pub(crate) fn asks_row_count(parts: &[Part<'_>]) -> bool {
    parts.iter().any(|p| p.is("ROW_COUNT"))
}

/// `READ WRITE` or `READ ONLY`.
pub(crate) fn names_access_mode(parts: &[Part<'_>]) -> bool {
    parts.windows(2).any(|pair| pair[0].is("READ") && pair[1].is_any(&["WRITE", "ONLY"]))
}
