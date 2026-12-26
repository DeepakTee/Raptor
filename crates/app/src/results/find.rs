//! Finding values in the rows that are loaded (FND-1 to FND-5).

use std::{
    fmt,
    ops::Range,
    sync::{Mutex, PoisonError, RwLock, RwLockReadGuard},
};

use raptor_db::ValueKind;
use serde::{Deserialize, Serialize};

use super::Rows;
use crate::jobs::lock;

/// What to look for in a result.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Find {
    /// Values that contain this text, without regard to case. Bytes are searched
    /// as `0x…`, and `NULL` never matches.
    Text(String),
    /// Values of one column that equal the value of a cell. `NULL` finds `NULL`.
    Same {
        /// The cell's row, as the server sent it and not as it is shown.
        row: u64,
        /// Its column.
        column: usize,
    },
}

impl fmt::Debug for Find {
    /// Only the kind, because the text may be a value (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Text(_) => "Text",
            Self::Same { .. } => "Same",
        })
    }
}

/// Rows whose cells share whole words of bits.
const GROUP: u64 = 64;
/// A thread of its own is worth it for this many rows.
const ROWS_PER_THREAD: u64 = 8 * 1024;

/// The cells of a result that match. Rows are those that the server sent, so it
/// stays true however the rows are sorted.
pub struct Matches {
    pub(super) find: Find,
    test: Test,
    kinds: Vec<ValueKind>,
    /// Held by whoever searches, so that no row is searched twice.
    searching: Mutex<()>,
    found: RwLock<Found>,
}

#[derive(Default)]
struct Found {
    /// A bit for each cell, row by row.
    bits: Vec<u64>,
    /// Rows from here on have not been searched.
    searched: u64,
    cells: u64,
    rows: u64,
}

/// What a search has found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    /// Values that match.
    pub cells: u64,
    /// Rows that have one.
    pub rows: u64,
}

impl Matches {
    /// Prepares a search. `None` if the cell to compare with does not exist.
    pub(super) fn new(find: Find, rows: &Rows, kinds: Vec<ValueKind>) -> Option<Self> {
        let test = match &find {
            Find::Text(text) => Test::Contains(Needle::new(text)),
            Find::Same { row, column } if *row < rows.total && *column < kinds.len() => {
                let value = rows.bytes(*row, *column).map(<[u8]>::to_vec);
                Test::Equals { column: *column, value }
            }
            Find::Same { .. } => return None,
        };
        let (searching, found) = (Mutex::default(), RwLock::default());
        Some(Self { find, test, kinds, searching, found })
    }

    /// Searches the rows that are new since the last time. False if it was stopped.
    pub(super) fn search(
        &self,
        rows: impl FnOnce() -> Rows,
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> bool {
        let _one_at_a_time = lock(&self.searching);
        // Taken now, so that nobody waits here only to find old rows.
        let rows = rows();
        let from = self.found().searched;
        let new = rows.total.saturating_sub(from);
        if new == 0 {
            return !stopped();
        }
        // Half of the Mac, so that the window and the server's rows keep moving.
        let threads = (std::thread::available_parallelism().map_or(1, usize::from) / 2).max(1);
        let size = (new / threads as u64).max(ROWS_PER_THREAD).next_multiple_of(GROUP);
        // Parts begin at a group, so that no two of them share a word of bits.
        let first = from / GROUP * GROUP;
        let parts = (first..rows.total).step_by(size as usize);
        let parts: Vec<_> =
            parts.map(|start| start.max(from)..(start + size).min(rows.total)).collect();
        let part = |part: &Range<u64>| self.look(&rows, part.clone(), stopped);
        let bits: Option<Vec<_>> = match &parts[..] {
            // The usual case for rows that arrive in small batches.
            [one] => part(one).map(|bits| vec![bits]),
            _ => std::thread::scope(|scope| {
                let work: Vec<_> =
                    parts.iter().map(|range| scope.spawn(move || part(range))).collect();
                let done = work.into_iter().map(|work| match work.join() {
                    Ok(bits) => bits,
                    Err(panic) => std::panic::resume_unwind(panic),
                });
                done.collect()
            }),
        };
        let Some(bits) = bits else { return false };
        let columns = self.kinds.len();
        let counts = parts.iter().zip(&bits).map(|(range, bits)| {
            let base = range.start / GROUP * GROUP;
            let has = |row: &u64| any(bits, (row - base) as usize * columns, columns);
            let cells: u32 = bits.iter().map(|word| word.count_ones()).sum();
            (u64::from(cells), range.clone().filter(has).count() as u64)
        });
        let (cells, with) = counts.fold((0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1));
        let mut found = self.found.write().unwrap_or_else(PoisonError::into_inner);
        for (range, bits) in parts.iter().zip(bits) {
            let at = (range.start / GROUP) as usize * columns;
            // Only the first part can meet a group that was begun before.
            let shared = found.bits.len().saturating_sub(at);
            for (old, new) in found.bits[at..].iter_mut().zip(&bits) {
                *old |= new;
            }
            found.bits.extend(bits.into_iter().skip(shared));
        }
        found.searched = rows.total;
        found.cells += cells;
        found.rows += with;
        true
    }

    /// Searches some rows. The bits begin with the group of the first one, and end
    /// with a whole group, so that the next rows go on with a word of their own.
    fn look(
        &self,
        rows: &Rows,
        range: Range<u64>,
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Option<Vec<u64>> {
        let (base, columns) = (range.start / GROUP * GROUP, self.kinds.len());
        let groups = (range.end - base).div_ceil(GROUP) as usize;
        let mut bits = vec![0_u64; groups * columns];
        let first = rows.starts.partition_point(|start| *start <= range.start).saturating_sub(1);
        for (block, start) in rows.blocks.iter().zip(&rows.starts).skip(first) {
            if *start >= range.end {
                break;
            }
            let end = (start + block.len() as u64).min(range.end);
            for (column, kind) in self.kinds.iter().enumerate() {
                if stopped() {
                    return None;
                }
                if !self.test.wants(column) {
                    continue;
                }
                for row in range.start.max(*start)..end {
                    if self.test.accepts(block.value((row - start) as usize, column), *kind) {
                        let bit = (row - base) as usize * columns + column;
                        bits[bit / 64] |= 1 << (bit % 64);
                    }
                }
            }
        }
        Some(bits)
    }

    fn found(&self) -> RwLockReadGuard<'_, Found> {
        self.found.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a value matches, by its row as the server sent it.
    pub fn contains(&self, row: u64, column: usize) -> bool {
        let columns = self.kinds.len();
        column < columns && any(&self.found().bits, row as usize * columns + column, 1)
    }

    /// Everything that it has found.
    pub(super) fn tally(&self) -> Tally {
        let found = self.found();
        Tally { cells: found.cells, rows: found.rows }
    }

    /// The same for some rows only.
    pub(super) fn tally_of(&self, rows: &[u32]) -> Tally {
        let (found, columns) = (self.found(), self.kinds.len());
        let cells = |row: &u32| count(&found.bits, *row as usize * columns, columns);
        rows.iter().map(cells).filter(|cells| *cells > 0).fold(Tally::default(), |sum, cells| {
            Tally { cells: sum.cells + cells, rows: sum.rows + 1 }
        })
    }

    /// Those of some rows that have a match.
    pub(super) fn keep(&self, rows: impl Iterator<Item = u32>, kept: &mut Vec<u32>) {
        let (found, columns) = (self.found(), self.kinds.len());
        kept.extend(rows.filter(|row| any(&found.bits, *row as usize * columns, columns)));
    }

    /// How many rows it has looked at.
    pub(super) fn searched(&self) -> u64 {
        self.found().searched
    }

    /// The first or last match of a row in some columns.
    pub(super) fn in_row(&self, row: u64, columns: Range<usize>, forward: bool) -> Option<usize> {
        let (found, start) = (self.found(), row as usize * self.kinds.len());
        if !any(&found.bits, start, self.kinds.len()) {
            return None;
        }
        let mut columns = columns.filter(|column| any(&found.bits, start + column, 1));
        if forward { columns.next() } else { columns.next_back() }
    }

    pub(super) fn memory(&self) -> u64 {
        (self.found().bits.capacity() * size_of::<u64>()) as u64
    }
}

/// The parts of the words that hold some bits, from the first bit on.
fn words(bits: &[u64], start: usize, len: usize) -> impl Iterator<Item = u64> + '_ {
    let end = (start + len).min(bits.len() * 64);
    (start / 64..end.div_ceil(64)).map(move |ix| {
        let from = start.saturating_sub(ix * 64);
        let to = (end - ix * 64).min(64);
        bits[ix] & (u64::MAX << from) & (u64::MAX >> (64 - to))
    })
}

fn any(bits: &[u64], start: usize, len: usize) -> bool {
    words(bits, start, len).any(|word| word != 0)
}

fn count(bits: &[u64], start: usize, len: usize) -> u64 {
    words(bits, start, len).map(|word| u64::from(word.count_ones())).sum()
}

enum Test {
    Contains(Needle),
    Equals { column: usize, value: Option<Vec<u8>> },
}

impl Test {
    fn wants(&self, column: usize) -> bool {
        !matches!(self, Self::Equals { column: only, .. } if *only != column)
    }

    fn accepts(&self, bytes: Option<&[u8]>, kind: ValueKind) -> bool {
        match self {
            Self::Contains(needle) => bytes.is_some_and(|bytes| needle.is_in(bytes, kind)),
            Self::Equals { value, .. } => bytes == value.as_deref(),
        }
    }
}

/// A text to look for.
struct Needle {
    /// In lower case.
    text: String,
    /// It could be a part of `0x00FF`.
    hex: bool,
}

/// Letters that are not in ASCII, but whose lower case is: the sign for kelvin and
/// the Turkish I with a dot.
const LOWER_IS_ASCII: [char; 2] = ['\u{212a}', '\u{130}'];

impl Needle {
    fn new(text: &str) -> Self {
        let text = lower(text);
        let digits = text.strip_prefix("0x").or(text.strip_prefix('x')).unwrap_or(&text);
        let hex = digits.bytes().all(|b| b.is_ascii_hexdigit());
        Self { text, hex }
    }

    /// Looks at the whole value, whatever part of it a cell shows (FND-5).
    fn is_in(&self, bytes: &[u8], kind: ValueKind) -> bool {
        if kind == ValueKind::Binary {
            return self.is_in_hex(bytes);
        }
        if self.text.is_ascii() && contains(bytes, self.text.as_bytes()) {
            return true;
        }
        if bytes.is_ascii() {
            return false;
        }
        match std::str::from_utf8(bytes) {
            Ok(text) if self.text.is_ascii() && !text.contains(LOWER_IS_ASCII) => false,
            Ok(text) => lower(text).contains(&self.text),
            // The grid shows it as hex.
            Err(_) => self.is_in_hex(bytes),
        }
    }

    fn is_in_hex(&self, bytes: &[u8]) -> bool {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        if !self.hex {
            return false;
        }
        // In pieces, because the value may have megabytes.
        let mut text = b"0x".to_vec();
        let mut pieces = bytes.chunks(4096);
        loop {
            let piece = pieces.next().unwrap_or_default();
            text.extend(
                piece.iter().flat_map(|byte| {
                    [DIGITS[usize::from(byte >> 4)], DIGITS[usize::from(byte & 15)]]
                }),
            );
            if contains(&text, self.text.as_bytes()) {
                return true;
            }
            if piece.is_empty() {
                return false;
            }
            // A match may begin in one piece and end in the next.
            text.drain(..text.len().saturating_sub(self.text.len().saturating_sub(1)));
        }
    }
}

/// Lower case, letter by letter. The Greek sigma at the end of a word counts as
/// any other, because a search does not know where the word ends.
fn lower(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.chars().flat_map(char::to_lowercase).map(|c| if c == 'ς' { 'σ' } else { c }).collect()
}

/// Whether bytes contain a text in lower-case ASCII, without regard to case.
fn contains(bytes: &[u8], text: &[u8]) -> bool {
    let Some((first, rest)) = text.split_first() else { return true };
    let Some(last) = bytes.len().checked_sub(text.len()) else { return false };
    let upper = first.to_ascii_uppercase();
    bytes[..=last].iter().enumerate().any(|(at, byte)| {
        (byte == first || *byte == upper)
            && bytes[at + 1..][..rest.len()].eq_ignore_ascii_case(rest)
    })
}
