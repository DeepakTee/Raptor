/// What is known about the rows of a table that a result's columns come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowSource {
    /// Columns that come from this table show one row of it in each row of the
    /// result.
    One,
    /// The columns are right, but two of them may show different rows, as in a join
    /// of the table with itself.
    Several,
    /// Even the name of the column may be wrong.
    Unknown,
}
