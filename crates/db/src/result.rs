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
    /// The table it comes from, as the query calls it, if it is a plain column.
    pub table: Option<String>,
    /// What the server says about where it comes from. `None` for an expression
    /// and a union. [`Session::origins`](crate::Session::origins) turns it into
    /// names that are certain.
    pub origin: Option<Origin>,
}

/// Where a server says that a result column comes from (ORG-1).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Origin {
    /// By name.
    Named(SourceColumn),
    /// By the server's own numbers, which have to be looked up.
    Numbered {
        /// The table.
        table: u32,
        /// The column in it.
        column: i16,
    },
}

/// A column of a table or view, by the names that the server has for them.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SourceColumn {
    /// The schema.
    pub schema: String,
    /// The table or view.
    pub table: String,
    /// The column.
    pub column: String,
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
    /// Where each value ends in `bytes`. The highest bit is set for `NULL`
    /// (RES-3).
    ends: Vec<u32>,
}

const NULL: u32 = 1 << 31;

impl RowBatch {
    /// What a value costs besides its bytes.
    pub const VALUE_COST: usize = size_of::<u32>();
    /// How many bytes a batch may hold. A server sends at most half of that in
    /// one row.
    pub const MAX_BYTES: usize = NULL as usize - 1;

    /// An empty batch for `columns` columns.
    pub fn new(columns: usize) -> Self {
        Self { rows: 0, columns: vec![ColumnValues::default(); columns] }
    }

    /// Adds a row. `None` is `NULL`. Missing values become `NULL`, extra ones
    /// are ignored. Send a batch on before it reaches
    /// [`MAX_BYTES`](Self::MAX_BYTES).
    pub fn push<'a>(&mut self, row: impl IntoIterator<Item = Option<&'a [u8]>>) {
        let mut row = row.into_iter();
        for column in &mut self.columns {
            let value = row.next().flatten();
            column.bytes.extend_from_slice(value.unwrap_or_default());
            assert!(column.bytes.len() <= Self::MAX_BYTES, "a batch is too large");
            let flag = if value.is_some() { 0 } else { NULL };
            column.ends.push(column.bytes.len() as u32 | flag);
        }
        self.rows += 1;
    }

    /// Adds the rows of another batch with the same columns.
    pub fn append(&mut self, other: &Self) {
        for row in 0..other.rows {
            self.push((0..self.columns.len()).map(|column| other.value(row, column)));
        }
    }

    /// Gives back memory that was kept for more rows.
    pub fn shrink(&mut self) {
        for column in &mut self.columns {
            column.bytes.shrink_to_fit();
            column.ends.shrink_to_fit();
        }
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
        let end = *values.ends.get(row)?;
        let start = row.checked_sub(1).map_or(0, |previous| values.ends[previous] & !NULL);
        (end & NULL == 0).then(|| &values.bytes[start as usize..end as usize])
    }

    /// The bytes of its values alone, as the server sent them.
    pub fn data_bytes(&self) -> u64 {
        self.columns.iter().map(|c| c.bytes.len() as u64).sum()
    }

    /// The memory it takes, including the index over it (RES-2).
    pub fn memory(&self) -> usize {
        let of = |c: &ColumnValues| {
            size_of::<ColumnValues>() + c.bytes.capacity() + c.ends.capacity() * Self::VALUE_COST
        };
        size_of::<Self>() + self.columns.iter().map(of).sum::<usize>()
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
    fn batches_can_be_joined() {
        let mut first = RowBatch::new(2);
        first.push([Some(&b"a"[..]), None]);
        let mut second = RowBatch::new(2);
        second.push([None, Some(&b""[..])]);
        second.push([Some(&b"bc"[..]), Some(&b"d"[..])]);
        first.append(&second);
        first.shrink();
        assert_eq!(first.len(), 3);
        assert_eq!((first.value(0, 0), first.value(0, 1)), (Some(&b"a"[..]), None));
        assert_eq!((first.value(1, 0), first.value(1, 1)), (None, Some(&b""[..])));
        assert_eq!((first.value(2, 0), first.value(2, 1)), (Some(&b"bc"[..]), Some(&b"d"[..])));
        assert!(first.memory() < 200);
    }

    #[test]
    fn a_batch_without_columns_still_counts_rows() {
        let mut batch = RowBatch::new(0);
        batch.push([]);
        assert_eq!(batch.len(), 1);
    }
}
