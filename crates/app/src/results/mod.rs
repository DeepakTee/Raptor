//! Results of statements, held as the server sent them (RES-1).
//!
//! Rows arrive while front ends read. A reader takes a lock only for a moment,
//! and long work, such as sorting or writing a file, uses a copy of the list of
//! blocks. The blocks themselves are shared and never copied.

mod copy;
mod find;
mod order;
mod value;

use std::{
    collections::HashMap,
    ops::Range,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

use raptor_db::{ColumnMeta, RowBatch, StopReason};
use serde::{Deserialize, Serialize};

use crate::{CellValue, ResultHandle, jobs::lock};

pub use copy::{CopyFormat, Selection};
pub use find::Find;
pub use order::SortBy;
pub use value::{Shown, indent_json};

pub(crate) use copy::{Writer, export};

/// Rows in a full block.
const BLOCK: usize = 1024;
/// A block that takes more than this is full with fewer rows.
const BLOCK_BYTES: usize = 1024 * 1024;

/// The rows at one moment.
#[derive(Clone, Default)]
struct Rows {
    blocks: Vec<Arc<RowBatch>>,
    /// The first row of each block.
    starts: Vec<u64>,
    total: u64,
    bytes: u64,
    end: Option<End>,
    order: Option<Arc<order::Order>>,
}

/// How a result ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum End {
    /// The server has sent all that was asked for.
    Done(StopReason),
    /// The statement failed or was cancelled, so rows may be missing.
    Broken,
}

impl Rows {
    /// The row that is shown at a position.
    fn row_at(&self, position: u64) -> u64 {
        // Rows that came after sorting stand behind the sorted ones.
        let sorted = self.order.as_ref().and_then(|order| order.row(position));
        sorted.unwrap_or(position)
    }

    /// The bytes of a value, by its row as the server sent it.
    fn bytes(&self, row: u64, column: usize) -> Option<&[u8]> {
        if row >= self.total {
            return None;
        }
        let block = self.starts.partition_point(|start| *start <= row).checked_sub(1)?;
        self.blocks[block].value((row - self.starts[block]) as usize, column)
    }

    /// The same, by the position where it is shown.
    fn shown(&self, position: u64, column: usize) -> Option<&[u8]> {
        self.bytes(self.row_at(position), column)
    }

    fn push(&mut self, mut batch: RowBatch) {
        if batch.is_empty() {
            return;
        }
        let count = batch.len() as u64;
        // Rows of a slow statement come in small groups.
        let last = self.blocks.last_mut().filter(|last| {
            last.len() + batch.len() <= BLOCK && last.memory() + batch.memory() <= BLOCK_BYTES
        });
        if let Some(last) = last {
            self.bytes -= last.memory() as u64;
            // Copies the block if somebody reads it just now.
            Arc::make_mut(last).append(&batch);
            self.bytes += last.memory() as u64;
        } else {
            batch.shrink();
            self.bytes += batch.memory() as u64;
            self.starts.push(self.total);
            self.blocks.push(Arc::new(batch));
        }
        self.total += count;
    }
}

/// One result set.
pub struct StoredResult {
    columns: Vec<ColumnMeta>,
    rows: RwLock<Rows>,
    /// Counts the times somebody asked for an order. Only the last one counts.
    sorts: AtomicU64,
}

impl StoredResult {
    fn new(columns: Vec<ColumnMeta>) -> Self {
        Self { columns, rows: RwLock::default(), sorts: AtomicU64::new(0) }
    }

    fn read<T>(&self, read: impl FnOnce(&Rows) -> T) -> T {
        read(&self.rows.read().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    fn change<T>(&self, change: impl FnOnce(&mut Rows) -> T) -> T {
        change(&mut self.rows.write().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    /// Its columns.
    pub fn columns(&self) -> &[ColumnMeta] {
        &self.columns
    }

    /// How many rows it holds now.
    pub fn len(&self) -> u64 {
        self.read(|rows| rows.total)
    }

    /// Whether it holds no rows.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How it ended. `None` while rows may still arrive.
    pub fn end(&self) -> Option<End> {
        self.read(|rows| rows.end)
    }

    /// Whether it certainly holds everything that the statement returns.
    pub fn is_complete(&self) -> bool {
        self.end() == Some(End::Done(StopReason::Complete))
    }

    /// The memory it takes, in bytes.
    pub fn memory(&self) -> u64 {
        let order = |rows: &Rows| rows.order.as_ref().map_or(0, |order| order.memory());
        self.read(|rows| rows.bytes + order(rows))
    }

    /// How it is sorted. `None` for the server's order.
    pub fn sorted_by(&self) -> Option<SortBy> {
        self.read(|rows| rows.order.as_ref().map(|order| order.by))
    }

    /// A value as it is, by the position where it is shown. `None` outside the
    /// result.
    pub fn value(&self, position: u64, column: usize) -> Option<CellValue> {
        let meta = self.columns.get(column)?;
        self.read(|rows| {
            (position < rows.total)
                .then(|| value::cell_value(rows.shown(position, column), meta.kind))
        })
    }

    /// The start of a value for showing in one line, with at most `letters`
    /// letters.
    pub fn shown(&self, position: u64, column: usize, letters: usize) -> Option<Shown> {
        let meta = self.columns.get(column)?;
        self.read(|rows| {
            (position < rows.total)
                .then(|| value::shown(rows.shown(position, column), meta.kind, letters))
        })
    }

    /// Rows as plain data, by the positions where they are shown.
    pub fn rows(&self, range: Range<u64>) -> Vec<Vec<CellValue>> {
        let rows = self.snapshot();
        let row = |position| {
            let value = |(column, meta): (usize, &ColumnMeta)| {
                value::cell_value(rows.shown(position, column), meta.kind)
            };
            self.columns.iter().enumerate().map(value).collect()
        };
        (range.start..range.end.min(rows.total)).map(row).collect()
    }

    /// The rows of this moment. Takes no memory worth counting.
    fn snapshot(&self) -> Rows {
        self.read(Rows::clone)
    }

    /// Sorts the rows of this moment, or goes back to the server's order. Takes a
    /// while: never call it on a main thread. A later call wins.
    pub(crate) fn sort(&self, by: Option<SortBy>) {
        let ticket = self.sorts.fetch_add(1, Ordering::Relaxed) + 1;
        let order = by.filter(|by| by.column < self.columns.len()).map(|by| {
            Arc::new(order::Order::new(&self.snapshot(), by, self.columns[by.column].kind))
        });
        self.change(|rows| {
            if self.sorts.load(Ordering::Relaxed) == ticket {
                rows.order = order;
            }
        });
    }
}

/// Every open result.
pub(crate) struct Results {
    last: AtomicU64,
    open: Mutex<HashMap<ResultHandle, Arc<StoredResult>>>,
    /// All of them together may take this much before the user is asked (RES-2).
    limit: AtomicU64,
}

impl Results {
    pub fn new(limit: u64) -> Self {
        Self { last: AtomicU64::new(0), open: Mutex::default(), limit: AtomicU64::new(limit) }
    }

    /// A new result without rows.
    pub fn open(&self, columns: Vec<ColumnMeta>) -> (ResultHandle, Arc<StoredResult>) {
        let handle = ResultHandle(self.last.fetch_add(1, Ordering::Relaxed) + 1);
        let result = Arc::new(StoredResult::new(columns));
        lock(&self.open).insert(handle, result.clone());
        (handle, result)
    }

    pub fn get(&self, handle: ResultHandle) -> Option<Arc<StoredResult>> {
        lock(&self.open).get(&handle).cloned()
    }

    /// Frees a result. Whoever still reads it keeps it until they are done.
    pub fn close(&self, handle: ResultHandle) {
        lock(&self.open).remove(&handle);
    }

    /// Adds rows.
    pub fn push(&self, result: &StoredResult, batch: RowBatch) -> u64 {
        result.change(|rows| {
            rows.push(batch);
            rows.total
        })
    }

    /// Notes how a result ended.
    pub fn end(&self, result: &StoredResult, end: End) {
        result.change(|rows| {
            rows.end.get_or_insert(end);
        });
    }

    /// What all of them take, in bytes.
    pub fn memory(&self) -> u64 {
        lock(&self.open).values().map(|result| result.memory()).sum()
    }

    /// Whether they take more than the user has agreed to. Nothing is freed.
    pub fn is_full(&self) -> bool {
        self.memory() >= self.limit.load(Ordering::Relaxed)
    }

    /// The user has agreed to this much more than is taken now.
    pub fn allow(&self, more: u64) {
        self.limit.store(self.memory().saturating_add(more), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests;
