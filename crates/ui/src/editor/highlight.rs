//! Colors words with the tokens of our own lexer (CMP-6).

use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui_kit::{
    App, Context, HighlightStyle, Hsla, SharedString, Window,
    base::input::{FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter},
    component::input::{EditorState, Rope},
};
use raptor_app::{Token, TokenKind};

use crate::theme::{ActiveLook as _, Syntax};

/// What a word is, as far as its color is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Color {
    Keyword,
    Function,
    Text,
    Number,
    Comment,
    Operator,
    Variable,
    Quoted,
}

/// Colored parts of the text, in order. The rest has the usual color.
pub(super) type Parts = Rc<RefCell<Vec<(Range<usize>, Color)>>>;

/// The part that was just run, to be marked for a moment.
pub(super) type Mark = Rc<RefCell<Option<Range<usize>>>>;

/// Colors for tokens.
pub(super) fn colors(tokens: &[Token], text: &str) -> Vec<(Range<usize>, Color)> {
    let mut parts = Vec::new();
    for (ix, token) in tokens.iter().enumerate() {
        let color = match token.kind {
            TokenKind::ReservedWord | TokenKind::ClientCommand => Color::Keyword,
            TokenKind::Word => {
                let range = token.span.end..;
                if !text.get(range).is_some_and(|rest| rest.starts_with('(')) {
                    continue;
                }
                // `INSERT INTO t(` names a table.
                let before = tokens[..ix].iter().rev().find(|t| t.kind != TokenKind::Whitespace);
                let after_into = before.is_some_and(|t| {
                    let word = text.get(t.span.start..t.span.end).unwrap_or_default();
                    ["into", "table", "join", "from"].iter().any(|w| word.eq_ignore_ascii_case(w))
                });
                if after_into {
                    continue;
                }
                Color::Function
            }
            TokenKind::Text => Color::Text,
            TokenKind::Number => Color::Number,
            TokenKind::Comment
            | TokenKind::ExecutableCommentStart
            | TokenKind::ExecutableCommentEnd => Color::Comment,
            TokenKind::Operator | TokenKind::Delimiter => Color::Operator,
            TokenKind::Variable | TokenKind::Placeholder => Color::Variable,
            TokenKind::QuotedName => Color::Quoted,
            TokenKind::Whitespace | TokenKind::Punctuation | TokenKind::Unknown => continue,
        };
        parts.push((token.span.start..token.span.end, color));
    }
    parts
}

/// Moves parts with an edit, until the new tokens arrive. A part that the edit
/// touches grows or shrinks, so that typing in a word keeps its color.
fn shift(parts: &mut Vec<(Range<usize>, Color)>, edit: &InputEdit) {
    let (start, old, new) = (edit.start_byte, edit.old_end_byte, edit.new_end_byte);
    parts.retain_mut(|(range, _)| {
        if range.end < start {
            return true;
        }
        if range.start >= old {
            // Also one that starts where the text was typed.
            range.start = range.start - old + new;
            range.end = range.end - old + new;
            return true;
        }
        range.start = range.start.min(start);
        range.end = if range.end > old { range.end - old + new } else { new.max(start) };
        range.start < range.end
    });
}

/// Puts a background behind a part of the runs.
fn marked(
    runs: Vec<(Range<usize>, HighlightStyle)>,
    mark: &Range<usize>,
    color: Hsla,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut all = Vec::with_capacity(runs.len() + 2);
    for (run, style) in runs {
        let start = mark.start.clamp(run.start, run.end);
        let end = mark.end.clamp(start, run.end);
        let behind = HighlightStyle { background_color: Some(color), ..style };
        let parts = [(run.start..start, style), (start..end, behind), (end..run.end, style)];
        all.extend(parts.into_iter().filter(|(part, _)| !part.is_empty()));
    }
    all
}

/// Hands our colors to the kit's editor.
pub(super) struct Colored {
    parts: Parts,
    mark: Mark,
    syntax: Syntax,
    marked: Hsla,
}

impl Colored {
    pub fn new(parts: Parts, mark: Mark) -> Self {
        Self { parts, mark, syntax: Syntax::default(), marked: Hsla::default() }
    }

    fn look(&mut self, cx: &App) {
        self.syntax = cx.look().theme.syntax;
        self.marked = cx.look().theme.colors.selection;
    }
}

impl InputHighlighter for Colored {
    fn language(&self) -> SharedString {
        "sql".into()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        _: &Rope,
        _: bool,
        _: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        self.look(cx);
        if let Some(edit) = edit {
            shift(&mut self.parts.borrow_mut(), &edit);
            self.mark.borrow_mut().take();
        }
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let parts = self.parts.borrow();
        let first = parts.partition_point(|(part, _)| part.end <= range.start);
        let (mut runs, mut at) = (Vec::new(), range.start);
        for (part, color) in parts[first..].iter().take_while(|(part, _)| part.start < range.end) {
            let (start, end) = (part.start.max(at), part.end.min(range.end));
            if start > at {
                runs.push((at..start, HighlightStyle::default()));
            }
            if end > start {
                let color = match color {
                    Color::Keyword => self.syntax.keyword,
                    Color::Function => self.syntax.function,
                    Color::Text => self.syntax.text,
                    Color::Number => self.syntax.number,
                    Color::Comment => self.syntax.comment,
                    Color::Operator => self.syntax.operator,
                    Color::Variable => self.syntax.variable,
                    Color::Quoted => self.syntax.quoted,
                };
                runs.push((
                    start..end,
                    HighlightStyle { color: Some(color), ..Default::default() },
                ));
                at = end;
            }
        }
        if at < range.end {
            runs.push((at..range.end, HighlightStyle::default()));
        }
        match &*self.mark.borrow() {
            Some(mark) => marked(runs, mark, self.marked),
            None => runs,
        }
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::base::input::{InputEdit, Point};

    use super::{Color, HighlightStyle, Hsla, marked, shift};

    #[test]
    fn a_mark_splits_the_runs_that_it_touches() {
        let runs = vec![(0..5, HighlightStyle::default()), (5..9, HighlightStyle::default())];
        let found = marked(runs, &(3..7), Hsla::default());
        let found: Vec<_> =
            found.into_iter().map(|(run, s)| (run, s.background_color.is_some())).collect();
        assert_eq!(found, [(0..3, false), (3..5, true), (5..7, true), (7..9, false)]);
    }

    #[test]
    fn colors_move_with_the_text() {
        let moved = |start, old_end, new_end| {
            let mut parts = vec![(0..6, Color::Keyword), (7..10, Color::Number)];
            let place = Point::new(0, 0);
            let edit = InputEdit {
                start_byte: start,
                old_end_byte: old_end,
                new_end_byte: new_end,
                start_position: place,
                old_end_position: place,
                new_end_position: place,
            };
            shift(&mut parts, &edit);
            parts.into_iter().map(|(range, _)| range).collect::<Vec<_>>()
        };
        assert_eq!(moved(7, 7, 8), [0..6, 8..11], "typed between them");
        assert_eq!(moved(3, 3, 4), [0..7, 8..11], "typed in the first");
        assert_eq!(moved(10, 10, 11), [0..6, 7..11], "typed at the end of the second");
        assert_eq!(moved(2, 8, 2), [0..2, 2..4], "deleted from one into the other");
        assert_eq!(moved(0, 10, 0), Vec::<std::ops::Range<usize>>::new(), "deleted everything");
    }
}
