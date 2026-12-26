//! Which rows are shown, and in which order. Sorting and filtering make another
//! view and move no data (RES-5, FND-2).

use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard};

use super::{SortBy, StoredResult, Tally, find::Matches, order::Order};

/// The rows of a result as they are shown. It never moves a row to another
/// position: rows that arrive later only come after the others. So a position
/// means something only together with its view, while a row's own number, as the
/// server sent it, always means the same.
#[derive(Default)]
pub struct View {
    pub(super) number: u64,
    pub(super) sorted: Option<Arc<Order>>,
    pub(super) filter: Option<Filter>,
}

pub(super) struct Filter {
    pub matches: Arc<Matches>,
    kept: RwLock<Kept>,
}

#[derive(Default)]
struct Kept {
    /// The rows that are shown.
    rows: Vec<u32>,
    /// Rows from here on have not been looked at.
    until: u64,
}

impl Filter {
    fn kept(&self) -> RwLockReadGuard<'_, Kept> {
        self.kept.read().unwrap_or_else(PoisonError::into_inner)
    }
}

impl View {
    /// `matches` must have looked at every row that is sorted.
    pub(super) fn new(
        number: u64,
        sorted: Option<Arc<Order>>,
        matches: Option<Arc<Matches>>,
    ) -> Self {
        let filter = matches.map(|matches| {
            let mut kept = Kept::default();
            if let Some(order) = &sorted {
                matches.keep(order.rows.iter().copied(), &mut kept.rows);
                kept.until = order.rows.len() as u64;
            }
            Filter { matches, kept: RwLock::new(kept) }
        });
        let this = Self { number, sorted, filter };
        this.catch_up();
        this
    }

    /// Adds the rows that were searched since the last time.
    pub(super) fn catch_up(&self) {
        let Some(Filter { matches, kept }) = &self.filter else { return };
        let mut kept = kept.write().unwrap_or_else(PoisonError::into_inner);
        let searched = matches.searched();
        let until = std::mem::replace(&mut kept.until, searched);
        matches.keep((until..searched).filter_map(|row| u32::try_from(row).ok()), &mut kept.rows);
    }

    /// Names it. Commands with positions take this along.
    pub fn number(&self) -> u64 {
        self.number
    }

    /// How it is sorted. `None` for the server's order.
    pub fn sorted_by(&self) -> Option<SortBy> {
        self.sorted.as_ref().map(|order| order.by)
    }

    /// Whether rows without a match are left out.
    pub fn is_filtered(&self) -> bool {
        self.filter.is_some()
    }

    /// Whether it leaves out the same rows as another view of its result.
    pub fn has_filter_of(&self, other: &Self) -> bool {
        let find = |view: &Self| view.filter.as_ref().map(|filter| filter.matches.find.clone());
        find(self) == find(other)
    }

    /// How many rows of its result it shows now.
    pub fn len(&self, result: &StoredResult) -> u64 {
        match &self.filter {
            Some(filter) => filter.kept().rows.len() as u64,
            None => result.len(),
        }
    }

    /// The row at a position, as the server sent it. For a position behind the
    /// last one, this is `None` or a row that the result does not have.
    pub fn row(&self, position: u64) -> Option<u64> {
        let at = usize::try_from(position).ok()?;
        if let Some(filter) = &self.filter {
            return filter.kept().rows.get(at).copied().map(u64::from);
        }
        // Rows that came after sorting stand behind the sorted ones.
        let sorted = self.sorted.as_ref().and_then(|order| order.rows.get(at).copied());
        Some(sorted.map_or(position, u64::from))
    }

    /// Where a row is shown, if it is. Looks at all of them, so not for a main
    /// thread.
    pub fn position(&self, row: u64) -> Option<u64> {
        let place = |rows: &[u32]| rows.iter().position(|other| u64::from(*other) == row);
        let at = match (&self.filter, &self.sorted) {
            (Some(filter), _) => place(&filter.kept().rows),
            (None, Some(order)) if row < order.rows.len() as u64 => place(&order.rows),
            (None, _) => return Some(row),
        };
        at.map(|at| at as u64)
    }

    /// How much of a search is in the rows that it shows. Not for a main thread.
    pub fn tally(&self, matches: &Matches) -> Tally {
        match &self.filter {
            Some(filter) if !std::ptr::eq(&*filter.matches, matches) => {
                matches.tally_of(&filter.kept().rows)
            }
            _ => matches.tally(),
        }
    }

    pub(super) fn memory(&self) -> u64 {
        let kept = |filter: &Filter| filter.kept().rows.capacity() * size_of::<u32>();
        let kept = self.filter.as_ref().map_or(0, kept) as u64;
        kept + self.sorted.as_ref().map_or(0, |order| order.memory())
    }
}
