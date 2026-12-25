use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Limits on one request. Part of each request, never a global setting (MCP-3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// The most rows to return, or no limit.
    pub rows: Option<u64>,
    /// The most memory one result may take, in bytes.
    pub bytes: u64,
    /// The longest a statement may run, or no limit.
    pub time: Option<Duration>,
}

impl Default for Limits {
    /// 500 rows and 256 MB, as the PRD sets.
    fn default() -> Self {
        Self { rows: Some(500), bytes: 256 * 1024 * 1024, time: None }
    }
}

/// Where a session sends results. Bounded, so a slow reader slows the server.
pub type ResultSink = async_channel::Sender<ResultPart>;

/// A piece of a statement's results, in the order the server sent them.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive] // a document result may come with another engine
pub enum ResultPart {
    /// A new result set begins. A statement may return several.
    Columns(Vec<ColumnMeta>),
    /// Rows of the current result set.
    Rows(RowBatch),
    /// The current result set ends, and why. Missing if the statement failed or
    /// was cancelled.
    End(StopReason),
}

/// What a value is, for alignment, sorting and copying.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ValueKind {
    /// A whole number of any size.
    Integer,
    /// An exact decimal.
    Decimal,
    /// A floating-point number.
    Float,
    /// Text.
    #[default]
    Text,
    /// Bytes that are not text.
    Binary,
    /// A date, a time or both, written as the server sent it.
    Temporal,
    /// JSON text.
    Json,
}

/// A result column.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnMeta {
    /// The name or alias from the query.
    pub name: String,
    /// The type as the server names it.
    pub type_name: String,
    /// What its values are.
    pub kind: ValueKind,
    /// The table it comes from, if it is a plain column.
    pub table: Option<String>,
}

/// Rows stored by column, holding the server's bytes unchanged (RES-1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowBatch {
    rows: usize,
    columns: Vec<ColumnValues>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ColumnValues {
    bytes: Vec<u8>,
    /// Where each value ends in `bytes`, and false for `NULL` (RES-3).
    ends: Vec<(usize, bool)>,
}

impl RowBatch {
    /// An empty batch for `columns` columns.
    pub fn new(columns: usize) -> Self {
        Self { rows: 0, columns: vec![ColumnValues::default(); columns] }
    }

    /// Adds a row. `None` is `NULL`. Missing values become `NULL`, extra ones
    /// are ignored.
    pub fn push<'a>(&mut self, row: impl IntoIterator<Item = Option<&'a [u8]>>) {
        let mut row = row.into_iter();
        for column in &mut self.columns {
            let value = row.next().flatten();
            column.bytes.extend_from_slice(value.unwrap_or_default());
            column.ends.push((column.bytes.len(), value.is_some()));
        }
        self.rows += 1;
    }

    /// How many rows it holds.
    pub fn len(&self) -> usize {
        self.rows
    }

    /// Whether it holds no rows.
    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    /// A value's bytes. `None` for `NULL` and for a position outside the batch.
    pub fn value(&self, row: usize, column: usize) -> Option<&[u8]> {
        let values = self.columns.get(column)?;
        let &(end, present) = values.ends.get(row)?;
        let start = row.checked_sub(1).map_or(0, |previous| values.ends[previous].0);
        present.then(|| &values.bytes[start..end])
    }

    /// The memory it takes, including the index over it (RES-2).
    pub fn memory(&self) -> usize {
        let index = size_of::<(usize, bool)>();
        self.columns.iter().map(|c| c.bytes.capacity() + c.ends.capacity() * index).sum()
    }
}

/// Why a result ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StopReason {
    /// It is complete.
    #[default]
    Complete,
    /// There are more rows than the row limit.
    RowLimit,
    /// It reached the memory limit.
    MemoryLimit,
}

/// A warning from the server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Warning {
    /// The server's own code.
    pub code: String,
    /// The server's own text. Show it, never log it.
    pub message: String,
}

/// How a statement ended.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSummary {
    /// Rows changed, for a statement that returns none.
    pub affected_rows: u64,
    /// Warnings from the server.
    pub warnings: Vec<Warning>,
    /// Why the result ended.
    pub stopped: StopReason,
    /// From sending the statement to reading the last row.
    pub elapsed: Duration,
    /// Whether a transaction is open now.
    pub in_transaction: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_differs_from_empty_text() {
        let mut batch = RowBatch::new(2);
        batch.push([Some(&b"12345678901234567890.10"[..]), None]);
        batch.push([None, Some(&b""[..])]);
        batch.push([Some(&b"x"[..])]);
        assert_eq!(batch.len(), 3);
        assert_eq!(batch.value(0, 0), Some(&b"12345678901234567890.10"[..]));
        assert_eq!(batch.value(0, 1), None);
        assert_eq!(batch.value(1, 0), None);
        assert_eq!(batch.value(1, 1), Some(&b""[..]));
        assert_eq!(batch.value(2, 0), Some(&b"x"[..]));
        assert_eq!(batch.value(2, 1), None);
        assert_eq!(batch.value(3, 0), None);
        assert_eq!(batch.value(0, 2), None);
    }

    #[test]
    fn a_batch_without_columns_still_counts_rows() {
        let mut batch = RowBatch::new(0);
        batch.push([]);
        assert_eq!(batch.len(), 1);
    }
}
