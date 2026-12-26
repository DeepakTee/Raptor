//! Results of statements, held as the server sent them (RES-1).
//!
//! Rows arrive while front ends read. A reader takes a lock only for a moment,
//! and long work, such as sorting or writing a file, uses a copy of the list of
//! blocks. The blocks themselves are shared and never copied.

mod copy;
mod find;
mod order;
mod value;
mod view;

use std::{
    collections::HashMap,
    ops::Range,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use raptor_db::{ColumnMeta, RowBatch, StopReason, ValueKind};
use raptor_sql::Language;
use raptor_store::Profile;
use serde::{Deserialize, Serialize};

use crate::{
    CellValue, JobId, ProfileId, ResultHandle, ServiceError, TabId,
    jobs::{Stop, lock},
};

pub use copy::{CopyFormat, Selection};
pub use find::{Find, Matches, Tally};
pub use order::SortBy;
pub use value::{Shown, indent_json};
pub use view::View;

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
    /// The bytes of a value, by its row as the server sent it.
    fn bytes(&self, row: u64, column: usize) -> Option<&[u8]> {
        if row >= self.total {
            return None;
        }
        let block = self.starts.partition_point(|start| *start <= row).checked_sub(1)?;
        self.blocks[block].value((row - self.starts[block]) as usize, column)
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

/// What a result is the answer to.
#[derive(Clone)]
pub(crate) struct Made {
    /// The tab whose session has read it.
    pub tab: TabId,
    pub profile: ProfileId,
    /// The profile as it was.
    pub place: Arc<Profile>,
    /// Names that session, and whether it held something that a new one lacks.
    pub session: u64,
    pub kept: bool,
    /// How that server read the statement.
    pub language: Arc<dyn Language>,
    /// The default schema that it ran in.
    pub schema: Option<String>,
    /// The statement as it was sent.
    pub statement: Arc<str>,
}

/// One result set.
pub struct StoredResult {
    columns: Vec<ColumnMeta>,
    pub(crate) made: Made,
    pinned: AtomicBool,
    rows: RwLock<Rows>,
    view: RwLock<Arc<View>>,
    search: RwLock<Option<Arc<Matches>>>,
    asked: Mutex<Asked>,
}

/// What front ends want to see. Work for something else is out of date.
#[derive(Default)]
struct Asked {
    sort: Option<SortBy>,
    /// Sort again, although the order has the same name: there may be new rows.
    sort_anew: bool,
    filter: Option<Find>,
    find: Option<Find>,
    /// Who works on the order and filter.
    arranging: Option<(JobId, Stop)>,
    /// Who works on the search.
    searching: Option<(JobId, Stop)>,
}

/// A wish for what is shown.
pub(crate) enum Wish {
    /// Another order.
    Sort(Option<SortBy>),
    /// Another filter.
    Filter(Option<Find>),
    /// Another search.
    Search(Option<Find>),
}

fn get<T: Clone>(lock: &RwLock<T>) -> T {
    lock.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

fn set<T>(lock: &RwLock<T>, new: T) {
    *lock.write().unwrap_or_else(std::sync::PoisonError::into_inner) = new;
}

impl StoredResult {
    fn new(columns: Vec<ColumnMeta>, made: Made) -> Self {
        Self {
            columns,
            made,
            pinned: AtomicBool::new(false),
            rows: RwLock::default(),
            view: RwLock::default(),
            search: RwLock::default(),
            asked: Mutex::default(),
        }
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

    /// The statement that returned it, with its values, as it was sent.
    pub fn statement(&self) -> &str {
        &self.made.statement
    }

    /// The default schema that the statement ran in.
    pub fn schema(&self) -> Option<&str> {
        self.made.schema.as_deref()
    }

    /// Whether it stays when its tab runs something else (PIN-1).
    pub fn is_pinned(&self) -> bool {
        self.pinned.load(Ordering::Relaxed)
    }

    pub(crate) fn pin(&self, pinned: bool) {
        self.pinned.store(pinned, Ordering::Relaxed);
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
        let (view, search) = (self.view(), self.search());
        let filter = view.filter.as_ref().map(|filter| &filter.matches);
        let searches = search.iter().chain(filter.filter(|f| !same(Some(f), search.as_ref())));
        self.read(|rows| rows.bytes)
            + view.memory()
            + searches.map(|matches| matches.memory()).sum::<u64>()
    }

    /// Which rows are shown now, and in which order.
    pub fn view(&self) -> Arc<View> {
        get(&self.view)
    }

    /// What the search has found, if there is one.
    pub fn search(&self) -> Option<Arc<Matches>> {
        get(&self.search)
    }

    /// A value as it is, by its row as the server sent it. `None` outside the
    /// result.
    pub fn value(&self, row: u64, column: usize) -> Option<CellValue> {
        let meta = self.columns.get(column)?;
        self.read(|rows| {
            (row < rows.total).then(|| value::cell_value(rows.bytes(row, column), meta.kind))
        })
    }

    /// The start of a value for showing in one line, with at most `letters`
    /// letters. By its row as the server sent it.
    pub fn shown(&self, row: u64, column: usize, letters: usize) -> Option<Shown> {
        let meta = self.columns.get(column)?;
        self.read(|rows| {
            (row < rows.total).then(|| value::shown(rows.bytes(row, column), meta.kind, letters))
        })
    }

    /// Rows as plain data, by the positions where they are shown now.
    pub fn rows(&self, range: Range<u64>) -> Vec<Vec<CellValue>> {
        let view = self.view();
        let end = range.end.min(view.len(self));
        // After the view, which knows only rows that are there.
        let rows = self.snapshot();
        let row = |position| {
            let row = view.row(position).unwrap_or(u64::MAX);
            let value = |(column, meta): (usize, &ColumnMeta)| {
                value::cell_value(rows.bytes(row, column), meta.kind)
            };
            self.columns.iter().enumerate().map(value).collect()
        };
        (range.start..end).map(row).collect()
    }

    /// The next value that a search has found, or the one before. `from` is a
    /// position and a column, and counts itself only if `here`. Goes on at the
    /// other end. May look at every row, so not for a main thread.
    pub fn next_match(
        &self,
        view: &View,
        matches: &Matches,
        from: Option<(u64, usize)>,
        forward: bool,
        here: bool,
    ) -> Option<(u64, usize)> {
        let (rows, columns) = (view.len(self), self.columns.len());
        let find = |position: u64, columns: Range<usize>| {
            let row = view.row(position)?;
            Some((position, matches.in_row(row, columns, forward)?))
        };
        let Some((row, column)) = from.filter(|(row, _)| *row < rows) else {
            let mut all = 0..rows;
            let mut find = |position| find(position, 0..columns);
            return if forward { all.find_map(find) } else { all.rev().find_map(&mut find) };
        };
        let first = if forward {
            find(row, column + usize::from(!here)..columns)
        } else {
            find(row, 0..column + usize::from(here))
        };
        let mut others = (1..=rows).map(|step| match forward {
            true => (row + step) % rows,
            false => (row + rows - step) % rows,
        });
        first.or_else(|| others.find_map(|position| find(position, 0..columns)))
    }

    /// The rows of this moment. Takes no memory worth counting.
    fn snapshot(&self) -> Rows {
        self.read(Rows::clone)
    }

    /// Notes what somebody wants to see, and stops work for something else. Quick,
    /// and to be called in the order in which the user asks. The job then calls
    /// [`arrange`](Self::arrange) or [`look`](Self::look).
    pub(crate) fn ask(&self, wish: Wish, job: JobId, stop: Stop) {
        let mut asked = lock(&self.asked);
        let work = match &wish {
            Wish::Search(_) => &mut asked.searching,
            _ => &mut asked.arranging,
        };
        if let Some((_, older)) = work.replace((job, stop)) {
            older.set();
        }
        match wish {
            Wish::Sort(by) => {
                asked.sort = by.filter(|by| by.column < self.columns.len());
                asked.sort_anew = true;
            }
            Wish::Filter(find) => asked.filter = find.filter(is_something),
            Wish::Search(find) => asked.find = find.filter(is_something),
        }
    }

    /// Makes the view that was asked for. Takes a while: never call it on a main
    /// thread. Fails if something else is wanted by now.
    pub(crate) fn arrange(&self, job: JobId, stop: &Stop) -> Result<Arc<View>, ServiceError> {
        let made = self.arranged(stop);
        let mut asked = lock(&self.asked);
        let view = made.and_then(|view| if stop.is_set() { Err(CANCELLED) } else { Ok(view) });
        if !asked.arranging.as_ref().is_some_and(|(last, _)| *last == job) {
            return Err(CANCELLED);
        }
        asked.arranging = None;
        asked.sort_anew = false;
        match &view {
            Ok(view) => set(&self.view, view.clone()),
            Err(_) => {
                // The next job must not do what this one did not.
                let now = self.view();
                asked.sort = now.sorted_by();
                asked.filter = now.filter.as_ref().map(|filter| filter.matches.find.clone());
            }
        }
        drop(asked);
        self.catch_up();
        view
    }

    fn arranged(&self, stop: &Stop) -> Result<Arc<View>, ServiceError> {
        let (sort, anew, filter) = {
            let asked = lock(&self.asked);
            (asked.sort, asked.sort_anew, asked.filter.clone())
        };
        if stop.is_set() {
            return Err(CANCELLED);
        }
        let now = self.view();
        let old = now.sorted.clone().filter(|order| !anew && Some(order.by) == sort);
        let sorted = old.or_else(|| {
            let by = sort?;
            let kind = self.columns[by.column].kind;
            Some(Arc::new(order::Order::new(&self.snapshot(), by, kind)))
        });
        let matches = filter.map(|find| self.matches(find, stop)).transpose()?;
        Ok(Arc::new(View::new(now.number + 1, sorted, matches)))
    }

    /// Searches as it was asked for. The same rules as for
    /// [`arrange`](Self::arrange).
    pub(crate) fn look(&self, job: JobId, stop: &Stop) -> Result<Tally, ServiceError> {
        let find = lock(&self.asked).find.clone();
        let made = find.map(|find| self.matches(find, stop)).transpose();
        let mut asked = lock(&self.asked);
        let made = made.and_then(|made| if stop.is_set() { Err(CANCELLED) } else { Ok(made) });
        if asked.searching.take_if(|(last, _)| *last == job).is_none() {
            return Err(CANCELLED);
        }
        let matches = made?;
        set(&self.search, matches.clone());
        drop(asked);
        self.catch_up();
        Ok(matches.map(|matches| self.view().tally(&matches)).unwrap_or_default())
    }

    /// What matches in the rows of now. Nothing is searched twice for the same.
    fn matches(&self, find: Find, stop: &Stop) -> Result<Arc<Matches>, ServiceError> {
        let filter = self.view().filter.as_ref().map(|filter| filter.matches.clone());
        let known = self.search().into_iter().chain(filter).find(|known| known.find == find);
        let matches = match known {
            Some(known) => known,
            None => {
                let kinds: Vec<ValueKind> = self.columns.iter().map(|column| column.kind).collect();
                let new = Matches::new(find, &self.snapshot(), kinds);
                Arc::new(new.ok_or(ServiceError::NotFound)?)
            }
        };
        let done = matches.search(|| self.snapshot(), &|| stop.is_set());
        done.then_some(matches).ok_or(CANCELLED)
    }

    /// Searches the rows that are new (FND-3).
    fn catch_up(&self) {
        let (view, search) = (self.view(), self.search());
        let filter = view.filter.as_ref().map(|filter| &filter.matches);
        for matches in search.iter().chain(filter) {
            matches.search(|| self.snapshot(), &|| false);
        }
        view.catch_up();
    }
}

const CANCELLED: ServiceError = ServiceError::Cancelled;

/// An empty text would find everything, which is no search.
fn is_something(find: &Find) -> bool {
    !matches!(find, Find::Text(text) if text.is_empty())
}

fn same(a: Option<&Arc<Matches>>, b: Option<&Arc<Matches>>) -> bool {
    a.zip(b).is_some_and(|(a, b)| Arc::ptr_eq(a, b))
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
    pub fn open(&self, columns: Vec<ColumnMeta>, made: Made) -> (ResultHandle, Arc<StoredResult>) {
        let handle = ResultHandle(self.last.fetch_add(1, Ordering::Relaxed) + 1);
        let result = Arc::new(StoredResult::new(columns, made));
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
        let total = result.change(|rows| {
            rows.push(batch);
            rows.total
        });
        // Before anybody hears of the new rows.
        result.catch_up();
        total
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
