//! Which cells of a grid are selected. Knows nothing about drawing.

use std::ops::{Range, RangeInclusive};

use raptor_app::Selection;

/// A cell, by the position where it is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    /// The row.
    pub row: usize,
    /// The column.
    pub column: usize,
}

/// Where a key goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go {
    /// Some rows up or down.
    Rows(isize),
    /// Some columns to the left or right.
    Columns(isize),
    /// The first row.
    Top,
    /// The last row.
    Bottom,
    /// The first column.
    Start,
    /// The last column.
    End,
}

/// A block of cells, from where the user began to where they are now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    ends: Option<(Place, Place)>,
    whole_rows: bool,
}

impl Marks {
    /// The cell where the user is.
    pub fn place(&self) -> Option<Place> {
        self.ends.map(|(_, now)| now)
    }

    /// Selects one cell, or everything up to it.
    pub fn select(&mut self, place: Place, extend: bool) {
        let from = self.ends.filter(|_| extend).map_or(place, |(from, _)| from);
        self.ends = Some((from, place));
        self.whole_rows &= extend;
    }

    /// Selects nothing.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Selects one row, or every row up to it.
    pub fn select_row(&mut self, row: usize, extend: bool) {
        let column = self.place().unwrap_or_default().column;
        self.select(Place { row, column }, extend);
        self.whole_rows = true;
    }

    /// Selects the whole rows of the block.
    pub fn widen(&mut self) {
        self.whole_rows = self.ends.is_some();
    }

    /// Selects everything. The user stays where they are.
    pub fn select_all(&mut self, rows: usize) {
        if let Some(last) = rows.checked_sub(1) {
            let column = self.place().unwrap_or_default().column;
            self.ends = Some((Place { row: last, column }, Place { row: 0, column }));
            self.whole_rows = true;
        }
    }

    /// Moves with a key. The first key goes to the first cell.
    pub fn go(&mut self, go: Go, extend: bool, rows: usize, columns: usize) {
        let (Some(last_row), Some(last_column)) = (rows.checked_sub(1), columns.checked_sub(1))
        else {
            return;
        };
        let Some(Place { mut row, mut column }) = self.place() else {
            return self.select(Place::default(), false);
        };
        match go {
            Go::Rows(by) => row = row.saturating_add_signed(by),
            Go::Columns(by) => column = column.saturating_add_signed(by),
            Go::Top => row = 0,
            Go::Bottom => row = last_row,
            Go::Start => column = 0,
            Go::End => column = last_column,
        }
        self.select(Place { row: row.min(last_row), column: column.min(last_column) }, extend);
    }

    fn rows(&self) -> Option<RangeInclusive<usize>> {
        self.ends.map(|(a, b)| a.row.min(b.row)..=a.row.max(b.row))
    }

    fn columns(&self, count: usize) -> Range<usize> {
        match self.ends {
            _ if self.whole_rows => 0..count,
            Some((a, b)) => a.column.min(b.column)..a.column.max(b.column) + 1,
            None => 0..0,
        }
    }

    /// Whether a cell is selected.
    pub fn contains(&self, place: Place) -> bool {
        self.contains_row(place.row) && (self.whole_rows || self.columns(0).contains(&place.column))
    }

    /// Whether a cell of the row is selected.
    pub fn contains_row(&self, row: usize) -> bool {
        self.rows().is_some_and(|rows| rows.contains(&row))
    }

    /// The same for the service, with the view that the positions belong to.
    pub fn selection(&self, columns: usize, view: u64) -> Option<Selection> {
        let rows = self.rows()?;
        let rows = *rows.start() as u64..*rows.end() as u64 + 1;
        Some(Selection {
            rows: vec![rows],
            columns: self.columns(columns).collect(),
            view: Some(view),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Go, Marks, Place};

    fn at(row: usize, column: usize) -> Place {
        Place { row, column }
    }

    fn block(marks: &Marks) -> (std::ops::Range<u64>, Vec<usize>) {
        let selection = marks.selection(4, 0).unwrap();
        (selection.rows[0].clone(), selection.columns)
    }

    #[test]
    fn keys_move_and_extend() {
        let mut marks = Marks::default();
        assert_eq!(marks.selection(4, 0), None);
        marks.go(Go::Rows(1), false, 10, 4);
        assert_eq!(marks.place(), Some(at(0, 0)), "the first key only enters the grid");
        marks.go(Go::Rows(3), false, 10, 4);
        marks.go(Go::Columns(1), false, 10, 4);
        assert_eq!(block(&marks), (3..4, vec![1]));
        marks.go(Go::Rows(-2), true, 10, 4);
        marks.go(Go::Columns(1), true, 10, 4);
        assert_eq!(block(&marks), (1..4, vec![1, 2]));
        assert!(marks.contains(at(2, 2)) && !marks.contains(at(2, 3)));
        marks.go(Go::Bottom, false, 10, 4);
        marks.go(Go::End, false, 10, 4);
        marks.go(Go::Rows(5), false, 10, 4);
        marks.go(Go::Columns(5), false, 10, 4);
        assert_eq!(block(&marks), (9..10, vec![3]), "stops at the edge");
        marks.go(Go::Top, true, 10, 4);
        marks.go(Go::Start, true, 10, 4);
        assert_eq!(block(&marks), (0..10, vec![0, 1, 2, 3]));
    }

    #[test]
    fn rows_and_everything() {
        let mut marks = Marks::default();
        marks.select(at(2, 1), false);
        marks.widen();
        assert_eq!(block(&marks), (2..3, vec![0, 1, 2, 3]));
        marks.select_row(4, true);
        assert_eq!(block(&marks), (2..5, vec![0, 1, 2, 3]));
        marks.select(at(0, 0), false);
        assert_eq!(block(&marks), (0..1, vec![0]), "a new cell is only a cell");
        marks.select_all(7);
        assert_eq!(block(&marks), (0..7, vec![0, 1, 2, 3]));
        let mut none = Marks::default();
        none.select_all(0);
        none.go(Go::Top, false, 0, 4);
        assert_eq!(none.place(), None, "there is nothing to select");
    }
}
