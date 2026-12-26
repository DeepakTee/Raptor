//! The table of one result. Only this module may use the kit's table types
//! (UI-1). It draws the cells that are in view, straight from the stored result.

use std::sync::Arc;

use gpui_kit::{
    base::input::{Copy, SelectAll},
    component::{
        ActiveTheme as _, Sizable as _, Size,
        menu::PopupMenu,
        table::{Column, DataTable, TableDelegate, TableState},
    },
    prelude::{FluentBuilder as _, *},
    *,
};
use raptor_app::{Matches, ResultHandle, Selection, Shown, SortBy, StoredResult, ValueKind, View};

use super::{
    marks::{Go, Marks, Place},
    words::grouped,
};
use crate::{
    actions::{
        CopyAllAs, CopyAs, CopyCsv, CopyInsert, ExportAs, FilterByValue, FindInResults,
        FocusEditor, GoToReferenced, PinResult, ShowReferencing, ShowValue, SortColumn,
    },
    controls::{TextButton, empty_state},
    theme::{ActiveLook as _, ROW},
};

/// The part of a value that a cell shows, in letters. More does not fit.
const LETTERS: usize = 200;
/// Rows that decide how wide a column is.
const SAMPLE: u64 = 200;
/// The widest that a column gets by itself, in letters.
const WIDEST: usize = 48;
const PADDING: Pixels = px(8.);
/// The kit's name for a table that has the focus, inside of our own.
const CONTEXT: &str = "Results > DataTable";

gpui_kit::actions!(
    raptor_grid,
    [
        /// Selects the whole row.
        SelectRow,
        /// Selects nothing but the cell, or closes the value.
        Leave
    ]
);

/// A move with the keyboard.
#[derive(Clone, Copy, PartialEq, Debug, Action)]
#[action(namespace = raptor_grid, no_json)]
struct Move {
    go: Go,
    extend: bool,
}

/// A move by as many rows as are in view.
#[derive(Clone, Copy, PartialEq, Debug, Action)]
#[action(namespace = raptor_grid, no_json)]
struct Page {
    down: bool,
    extend: bool,
}

/// Binds the keys. Call it after `gpui_kit::init`, whose keys would win else.
pub fn init(cx: &mut App) {
    let inside = Some(CONTEXT);
    let moves = [
        ("up", "shift-up", Go::Rows(-1)),
        ("down", "shift-down", Go::Rows(1)),
        ("left", "shift-left", Go::Columns(-1)),
        ("right", "shift-right", Go::Columns(1)),
        ("home", "shift-home", Go::Start),
        ("end", "shift-end", Go::End),
        ("cmd-up", "cmd-shift-up", Go::Top),
        ("cmd-down", "cmd-shift-down", Go::Bottom),
        ("cmd-left", "cmd-shift-left", Go::Start),
        ("cmd-right", "cmd-shift-right", Go::End),
    ];
    for (key, extended, go) in moves {
        cx.bind_keys([
            KeyBinding::new(key, Move { go, extend: false }, inside),
            KeyBinding::new(extended, Move { go, extend: true }, inside),
        ]);
    }
    cx.bind_keys([
        KeyBinding::new("pageup", Page { down: false, extend: false }, inside),
        KeyBinding::new("pagedown", Page { down: true, extend: false }, inside),
        KeyBinding::new("shift-pageup", Page { down: false, extend: true }, inside),
        KeyBinding::new("shift-pagedown", Page { down: true, extend: true }, inside),
        KeyBinding::new("cmd-a", SelectAll, inside),
        KeyBinding::new("cmd-c", Copy, inside),
        KeyBinding::new("shift-space", SelectRow, inside),
        KeyBinding::new("space", ShowValue, inside),
        KeyBinding::new("enter", ShowValue, inside),
        KeyBinding::new("escape", Leave, inside),
    ]);
}

/// What the user does in a grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridEvent {
    /// They are at another cell.
    Moved,
    /// They want to see the whole value.
    Open,
    /// They want another order.
    Sort(Option<SortBy>),
    /// They want to get out of here.
    Leave,
    /// It shows other rows, or another order.
    Arranged,
    /// There may be more rows.
    Grown,
}

/// A cell that stays the same however the rows are sorted and filtered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    /// The row, as the server sent it.
    pub row: u64,
    /// The column.
    pub column: usize,
}

/// What the kit's table asks about.
struct Cells {
    result: Arc<StoredResult>,
    /// Which rows stand where. The result may have another one by now, but what is
    /// drawn, selected and copied always belongs to this one.
    view: Arc<View>,
    /// What a search has found.
    search: Option<Arc<Matches>>,
    /// Rows that are drawn. The result may have more by now.
    rows: usize,
    /// The first is for the numbers of the rows.
    columns: Vec<Column>,
    marks: Marks,
    /// The mouse button went down on a cell and is still down.
    pulling: bool,
    focus: Option<FocusHandle>,
    /// What the grid has to pass on.
    asked: Option<GridEvent>,
}

/// A grid.
pub struct Grid {
    handle: ResultHandle,
    result: Arc<StoredResult>,
    table: Entity<TableState<Cells>>,
    /// The widths fit the first rows.
    fitted: bool,
    /// The digits that fit into the column with the numbers of the rows.
    digits: usize,
    at: Option<Place>,
    /// Finds out where the user is in a new view.
    taking: Option<Task<()>>,
}

impl EventEmitter<GridEvent> for Grid {}

impl Focusable for Grid {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.table.focus_handle(cx)
    }
}

impl Grid {
    /// Shows a result, which may still grow.
    pub fn new(
        handle: ResultHandle,
        result: Arc<StoredResult>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let cells = Cells {
            result: result.clone(),
            view: result.view(),
            search: result.search(),
            rows: 0,
            columns: Vec::new(),
            marks: Marks::default(),
            pulling: false,
            focus: None,
            asked: None,
        };
        let table = cx.new(|cx| {
            let mut table = TableState::new(cells, window, cx)
                .row_selectable(false)
                .col_selectable(false)
                .col_movable(false)
                .sortable(false);
            let focus = table.focus_handle(cx);
            table.delegate_mut().focus = Some(focus);
            table
        });
        cx.observe(&table, |this, table, cx| {
            let (asked, at) = table.update(cx, |table, _| {
                let cells = table.delegate_mut();
                (cells.asked.take(), cells.marks.place())
            });
            if this.at != at {
                this.at = at;
                cx.emit(GridEvent::Moved);
            }
            if let Some(asked) = asked {
                cx.emit(asked);
            }
        })
        .detach();
        let mut this =
            Self { handle, result, table, fitted: false, digits: 0, at: None, taking: None };
        this.fit(window, cx);
        this.grow(window, cx);
        this
    }

    /// The name of its result.
    pub fn handle(&self) -> ResultHandle {
        self.handle
    }

    /// Its result.
    pub fn result(&self) -> &Arc<StoredResult> {
        &self.result
    }

    /// Shows the rows that have come since the last time.
    pub fn grow(&mut self, window: &Window, cx: &mut Context<Self>) {
        let rows = usize::try_from(self.view(cx).len(&self.result)).unwrap_or(usize::MAX);
        if rows != self.rows(cx) {
            self.table.update(cx, |table, cx| {
                table.delegate_mut().rows = rows;
                cx.notify();
            });
        }
        if !self.fitted && !self.result.is_empty() || self.digits_now() > self.digits {
            self.fit(window, cx);
        }
        cx.emit(GridEvent::Grown);
    }

    /// Counts the rows that a filter hides, too, because they may come back.
    fn digits_now(&self) -> usize {
        grouped(self.result.len()).len().max(3)
    }

    /// The rows as they are shown.
    pub fn view(&self, cx: &App) -> Arc<View> {
        self.table.read(cx).delegate().view.clone()
    }

    /// Whether a filter hides rows.
    pub fn is_filtered(&self, cx: &App) -> bool {
        self.table.read(cx).delegate().view.is_filtered()
    }

    /// What the search has found that is marked.
    pub fn search(&self, cx: &App) -> Option<Arc<Matches>> {
        self.table.read(cx).delegate().search.clone()
    }

    /// Marks what the last search has found.
    pub fn take_search(&mut self, cx: &mut Context<Self>) {
        let search = self.result.search();
        self.table.update(cx, |table, cx| {
            table.delegate_mut().search = search;
            cx.notify();
        });
    }

    /// Shows the rows as the result has them now. With another filter, the user
    /// stays at the same cell if it is still there. In another order, they stay at
    /// the same place, as they are used to.
    pub fn take_view(&mut self, cx: &mut Context<Self>) {
        let (old, view, cell) = (self.view(cx), self.result.view(), self.cell(cx));
        if old.number() == view.number() {
            return;
        }
        let follows = !view.has_filter_of(&old);
        let looked = cx.background_spawn(async move {
            let position = cell.filter(|_| follows).and_then(|cell| view.position(cell.row));
            (view, position)
        });
        self.taking = Some(cx.spawn(async move |this, cx| {
            let (view, position) = looked.await;
            let _ = this.update(cx, |this, cx| this.show(view, follows, position, cx));
        }));
    }

    fn show(
        &mut self,
        view: Arc<View>,
        follows: bool,
        position: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        self.taking = None;
        let rows = usize::try_from(view.len(&self.result)).unwrap_or(usize::MAX);
        self.table.update(cx, |table, cx| {
            let cells = table.delegate_mut();
            (cells.view, cells.rows) = (view, rows);
            if follows && let Some(place) = cells.marks.place() {
                // Other rows may stand between those that were selected.
                cells.marks.clear();
                if rows > 0 {
                    let row = position.map_or(0, |row| row as usize);
                    cells.marks.select(Place { row, ..place }, false);
                    table.scroll_to_row(row, cx);
                }
            }
            cx.notify();
        });
        // Another value may be at the same place.
        cx.emit(GridEvent::Moved);
        cx.emit(GridEvent::Arranged);
    }

    /// How many rows it shows.
    pub fn rows(&self, cx: &App) -> usize {
        self.table.read(cx).delegate().rows
    }

    /// The cell where the user is.
    pub fn place(&self, cx: &App) -> Option<Place> {
        self.table.read(cx).delegate().marks.place()
    }

    /// The same, whatever happens to the order.
    pub fn cell(&self, cx: &App) -> Option<Cell> {
        let cells = self.table.read(cx).delegate();
        let Place { row, column } = cells.marks.place()?;
        Some(Cell { row: cells.view.row(row as u64)?, column })
    }

    /// Moves the user to a cell.
    pub fn go_to(&mut self, row: usize, column: usize, cx: &mut Context<Self>) {
        self.change(cx, |marks, _, _| marks.select(Place { row, column }, false));
    }

    /// What is selected.
    pub fn selection(&self, cx: &App) -> Option<Selection> {
        let cells = self.table.read(cx).delegate();
        cells.marks.selection(self.result.columns().len(), cells.view.number())
    }

    /// Everything that is shown.
    pub fn everything(&self, cx: &App) -> Selection {
        Selection { view: Some(self.view(cx).number()), ..Selection::all(&self.result) }
    }

    /// The order that is shown.
    pub fn sort(&self, cx: &App) -> Option<SortBy> {
        self.table.read(cx).delegate().view.sorted_by()
    }

    /// What a cell shows. For tests.
    pub fn text(&self, row: usize, column: usize, cx: &App) -> Option<String> {
        let shown = self.table.read(cx).delegate().shown(row, column);
        shown.map(|shown| label(&shown))
    }

    /// Sorts by the column where the user is, or changes the direction.
    pub fn sort_here(&mut self, cx: &mut Context<Self>) {
        let column = self.place(cx).unwrap_or_default().column;
        let next = self.table.read(cx).delegate().next_sort(column);
        cx.emit(GridEvent::Sort(next));
    }

    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Marks, usize, usize)) {
        let columns = self.result.columns().len();
        self.table.update(cx, |table, cx| {
            let cells = table.delegate_mut();
            change(&mut cells.marks, cells.rows, columns);
            if let Some(place) = cells.marks.place() {
                table.scroll_to_row(place.row, cx);
                table.scroll_to_col(place.column + 1, cx);
            }
            cx.notify();
        });
    }

    fn page(&mut self, page: Page, cx: &mut Context<Self>) {
        let seen = self.table.read(cx).visible_range().rows().len();
        // The rows at the edges may be cut.
        let by = seen.saturating_sub(2).max(1) as isize;
        let go = Go::Rows(if page.down { by } else { -by });
        self.change(cx, |marks, rows, columns| marks.go(go, page.extend, rows, columns));
    }

    /// Makes the columns as wide as their names and first values. That happens
    /// once, because the user may choose other widths.
    fn fit(&mut self, window: &Window, cx: &mut Context<Self>) {
        let look = cx.look();
        let (font, size) = (font(look.code_font.clone()), look.code_size);
        let text = window.text_system();
        let letter = text.ch_advance(text.resolve_font(&font), size).unwrap_or(size * 0.6);
        let width = |letters: usize| letter * letters as f32 + PADDING * 2. + px(2.);
        let (result, table) = (&self.result, self.table.read(cx));
        let numbers = Column::new("rows", "")
            .width(width(self.digits_now()))
            .resizable(false)
            .fixed_left()
            .p_0();
        let sample = SAMPLE.min(result.len());
        let columns = result.columns().iter().enumerate().map(|(ix, column)| {
            let chosen = table.col_width(ix + 1).filter(|_| self.fitted);
            let width = chosen.unwrap_or_else(|| {
                let shown = (0..sample).filter_map(|row| result.shown(row, ix, WIDEST));
                let longest = shown.map(|shown| wide(&label(&shown)) + 1).max();
                // The name needs room for the arrow, too.
                let letters = (wide(&column.name) + 2).max(longest.unwrap_or_default());
                width(letters.clamp(6, WIDEST))
            });
            Column::new(ix.to_string(), column.name.clone()).width(width).p_0()
        });
        let columns = std::iter::once(numbers).chain(columns).collect();
        (self.fitted, self.digits) = (sample > 0, self.digits_now());
        self.table.update(cx, |table, cx| {
            table.delegate_mut().columns = columns;
            table.refresh(cx);
            cx.notify();
        });
    }
}

/// How many letters wide a text is. Letters of East Asia take two places.
pub(super) fn wide(text: &str) -> usize {
    text.chars().map(|c| if u32::from(c) < 0x1100 { 1 } else { 2 }).sum()
}

fn label(shown: &Shown) -> String {
    match shown {
        Shown::Null => "NULL".into(),
        Shown::Text { text, cut: false } | Shown::Binary(text) => text.clone(),
        Shown::Text { text, cut: true } => format!("{text}…"),
    }
}

impl Render for Grid {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = cx.look().clone();
        div()
            .id("results")
            .key_context("Results")
            .size_full()
            .font_family(look.code_font)
            .text_size(look.code_size)
            .on_action(cx.listener(|this, step: &Move, _, cx| {
                let Move { go, extend } = *step;
                this.change(cx, |marks, rows, columns| marks.go(go, extend, rows, columns));
            }))
            .on_action(cx.listener(|this, page: &Page, _, cx| this.page(*page, cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                // Without scrolling to where the user is.
                this.table.update(cx, |table, cx| {
                    let cells = table.delegate_mut();
                    cells.marks.select_all(cells.rows);
                    cx.notify();
                });
            }))
            .on_action(cx.listener(|this, _: &SelectRow, _, cx| {
                this.change(cx, |marks, _, _| marks.widen());
            }))
            .on_action(cx.listener(|_, _: &Leave, _, cx| cx.emit(GridEvent::Leave)))
            .child(
                DataTable::new(&self.table)
                    .with_size(Size::Size(ROW))
                    .bordered(false)
                    .stripe(false)
                    .accessibility_label("Results"),
            )
    }
}

type Table<'a> = Context<'a, TableState<Cells>>;

impl Cells {
    /// What a cell shows, by the position of its row.
    fn shown(&self, row: usize, column: usize) -> Option<Shown> {
        self.result.shown(self.view.row(row as u64)?, column, LETTERS)
    }

    fn is_found(&self, place: Place) -> bool {
        self.search
            .as_ref()
            .zip(self.view.row(place.row as u64))
            .is_some_and(|(search, row)| search.contains(row, place.column))
    }

    fn next_sort(&self, column: usize) -> Option<SortBy> {
        match self.view.sorted_by().filter(|sort| sort.column == column) {
            None => Some(SortBy { column, descending: false }),
            Some(SortBy { descending: false, .. }) => Some(SortBy { column, descending: true }),
            Some(_) => None,
        }
    }

    /// Whether a column holds numbers, which stand on the right.
    fn is_number(&self, column: usize) -> bool {
        self.result.columns().get(column).is_some_and(|column| {
            matches!(column.kind, ValueKind::Integer | ValueKind::Decimal | ValueKind::Float)
        })
    }

    fn number(&self, row: usize, cx: &mut Table) -> Div {
        let colors = cx.colors();
        let marked = self.marks.contains_row(row);
        div()
            .text_color(if marked { colors.text } else { colors.muted })
            .text_right()
            .child(grouped(row as u64 + 1))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |table, event: &MouseDownEvent, _, cx| {
                    let cells = table.delegate_mut();
                    cells.marks.select_row(row, event.modifiers.shift);
                    cells.pulling = true;
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |table, event: &MouseMoveEvent, _, cx| {
                let cells = table.delegate_mut();
                if cells.pull(event) && cells.marks.place().is_some_and(|at| at.row != row) {
                    cells.marks.select_row(row, true);
                    cx.notify();
                }
            }))
    }

    fn pull(&mut self, event: &MouseMoveEvent) -> bool {
        self.pulling &= event.dragging();
        self.pulling
    }

    fn cell(&self, place: Place, window: &Window, cx: &mut Table) -> Div {
        let colors = *cx.colors();
        let shown = self.shown(place.row, place.column);
        let null = matches!(shown, Some(Shown::Null));
        let here = self.marks.place() == Some(place)
            && self.focus.as_ref().is_some_and(|focus| focus.is_focused(window));
        div()
            .border_1()
            .border_color(if here { colors.accent } else { transparent_black() })
            .when(self.is_number(place.column), |cell| cell.text_right())
            .when(null, |cell| cell.italic().text_color(colors.muted))
            .children(shown.map(|shown| label(&shown)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |table, event: &MouseDownEvent, _, cx| {
                    let cells = table.delegate_mut();
                    cells.marks.select(place, event.modifiers.shift);
                    cells.pulling = true;
                    if event.click_count == 2 {
                        cells.asked = Some(GridEvent::Open);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                // The menu is about what is selected.
                cx.listener(move |table, _, _, cx| {
                    let marks = &mut table.delegate_mut().marks;
                    if !marks.contains(place) {
                        marks.select(place, false);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |table, event: &MouseMoveEvent, _, cx| {
                let cells = table.delegate_mut();
                if cells.pull(event) && cells.marks.place() != Some(place) {
                    cells.marks.select(place, true);
                    cx.notify();
                }
            }))
    }
}

impl TableDelegate for Cells {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows
    }

    fn column(&self, ix: usize, _: &App) -> Column {
        self.columns.get(ix).cloned().unwrap_or_default()
    }

    fn cell_label(&self, row: usize, ix: usize, _: &App) -> Option<SharedString> {
        let Some(column) = ix.checked_sub(1) else { return Some(grouped(row as u64 + 1).into()) };
        self.shown(row, column).map(|shown| label(&shown).into())
    }

    fn render_th(&mut self, ix: usize, _: &mut Window, cx: &mut Table) -> impl IntoElement {
        let Some(column) = ix.checked_sub(1) else { return div().into_any_element() };
        let sort = self.view.sorted_by().filter(|sort| sort.column == column);
        let name = self.columns.get(ix).map(|column| column.name.clone()).unwrap_or_default();
        div()
            .id(("sort", column))
            .size_full()
            .flex()
            .items_center()
            .gap_1()
            // The kit adds the same on the right.
            .pl(PADDING)
            .when(self.is_number(column), |head| head.justify_end())
            .child(div().truncate().child(name))
            .children(sort.map(|sort| {
                let arrow = if sort.descending { "↓" } else { "↑" };
                div().flex_shrink_0().text_color(cx.colors().accent).child(arrow)
            }))
            .on_click(cx.listener(move |table, _, _, cx| {
                let cells = table.delegate_mut();
                cells.asked = Some(GridEvent::Sort(cells.next_sort(column)));
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_td(
        &mut self,
        row: usize,
        ix: usize,
        window: &mut Window,
        cx: &mut Table,
    ) -> impl IntoElement {
        let place = ix.checked_sub(1).map(|column| Place { row, column });
        let marked = place.is_some_and(|place| self.marks.contains(place));
        let found = place.is_some_and(|place| self.is_found(place));
        let cell = match ix.checked_sub(1) {
            Some(column) => self.cell(Place { row, column }, window, cx),
            None => self.number(row, cx),
        };
        cell.size_full()
            .px(PADDING)
            .line_height(ROW - px(3.))
            .truncate()
            .when(found, |cell| cell.bg(cx.colors().found))
            .when(marked, |cell| cell.bg(cx.colors().selection))
    }

    fn render_empty(&mut self, _: &mut Window, cx: &mut Table) -> impl IntoElement {
        if self.result.end().is_none() {
            return div();
        }
        if self.view.is_filtered() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .font_family(cx.theme().font_family.clone())
                .text_size(cx.look().size)
                .text_color(cx.colors().muted)
                .child("No loaded row matches the filter.");
        }
        let back = TextButton::new("back", "Back to the Query")
            .on_click(|window, cx| window.dispatch_action(Box::new(FocusEditor), cx));
        let size = cx.look().size;
        empty_state("The statement returned no rows.", vec![back], cx)
            .font_family(cx.theme().font_family.clone())
            .text_size(size)
    }

    fn context_menu(
        &mut self,
        _: usize,
        menu: PopupMenu,
        _: &mut Window,
        _: &mut Table,
    ) -> PopupMenu {
        let menu = match self.focus.clone() {
            Some(focus) => menu.action_context(focus),
            None => menu,
        };
        menu.menu("Copy", Box::new(Copy))
            .menu("Copy As…", Box::new(CopyAs))
            .menu("Copy Whole Result As…", Box::new(CopyAllAs))
            .menu("Copy as CSV", Box::new(CopyCsv))
            .menu("Copy as INSERT", Box::new(CopyInsert))
            .separator()
            .menu("Show Value", Box::new(ShowValue))
            .menu("Sort by Column", Box::new(SortColumn))
            .menu("Filter by This Value", Box::new(FilterByValue))
            .menu("Find in Results…", Box::new(FindInResults))
            .separator()
            .menu("Go to Referenced Row", Box::new(GoToReferenced))
            .menu("Show Referencing Rows…", Box::new(ShowReferencing))
            .separator()
            .menu("Export As…", Box::new(ExportAs))
            .menu("Pin or Unpin Result", Box::new(PinResult))
    }
}
