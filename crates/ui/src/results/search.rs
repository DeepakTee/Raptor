//! The bar above a grid that finds and filters rows. The service searches, and
//! the grid keeps what it draws until the answer is there.

use gpui_kit::{
    prelude::{FluentBuilder as _, *},
    *,
};
use raptor_app::{Command, EventKind, Find, ServiceError, Shown, Tally};

use super::{
    Grid, GridEvent, ResultsPane, tell,
    words::{matches, start_of},
};
use crate::{
    actions::{FilterResults, FindNext, FindPrevious},
    backend::Backend,
    controls::{InputEvent, InputState, TextButton, field, toggle},
    theme::ActiveLook as _,
};

const CONTEXT: &str = "ResultsSearch";
/// Letters of a value that the bar shows.
const LETTERS: usize = 60;

gpui_kit::actions!(
    raptor_search,
    [
        /// Ends the search and the filter.
        LeaveSearch
    ]
);

/// Binds its keys. Call it after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    let typing = Some("ResultsSearch > Input");
    cx.bind_keys([
        KeyBinding::new("enter", FindNext, typing),
        KeyBinding::new("shift-enter", FindPrevious, typing),
        KeyBinding::new("escape", LeaveSearch, typing),
        KeyBinding::new("escape", LeaveSearch, Some(CONTEXT)),
    ]);
}

/// Which rows are left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    /// None.
    #[default]
    Off,
    /// Those without the text of the search.
    Text,
    /// Those with another value than a cell.
    Same {
        /// The cell's row, as the server sent it.
        row: u64,
        /// Its column.
        column: usize,
    },
}

/// The bar.
pub struct SearchBar {
    pane: WeakEntity<ResultsPane>,
    grid: Entity<Grid>,
    input: Entity<InputState>,
    filter: Filter,
    /// The text that was sent last.
    text: SharedString,
    /// The search with it has not ended.
    searching: bool,
    tally: Option<Tally>,
    counting: Option<Task<()>>,
    /// Go to the first match once it is known.
    seek: bool,
    /// How many matches to go on. Less than zero goes back.
    steps: isize,
    walking: Option<Task<()>>,
}

impl SearchBar {
    pub(super) fn new(
        pane: WeakEntity<ResultsPane>,
        grid: Entity<Grid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in the loaded rows"));
        cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.typed(cx);
            }
        })
        .detach();
        cx.subscribe(&grid, |this, _, event, cx| match event {
            GridEvent::Arranged => {
                this.count(cx);
                if std::mem::take(&mut this.seek) {
                    this.walk(true, cx);
                }
            }
            // A count that runs would never end if every batch began a new one.
            GridEvent::Grown if this.counting.is_none() => this.count(cx),
            _ => {}
        })
        .detach();
        Self {
            pane,
            grid,
            input,
            filter: Filter::Off,
            text: SharedString::default(),
            searching: false,
            tally: None,
            counting: None,
            seek: false,
            steps: 0,
            walking: None,
        }
    }

    /// Moves to its text field.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.select_all(window, cx);
            input.focus(window, cx);
        });
    }

    /// Which rows are left out.
    pub fn filter(&self) -> &Filter {
        &self.filter
    }

    /// What was found, in one line. For limited results, it says so.
    pub fn summary(&self, cx: &App) -> String {
        let Some(tally) = self.tally.filter(|_| !self.text.is_empty()) else {
            return String::new();
        };
        let grid = self.grid.read(cx);
        let partly = matches!(self.filter, Filter::Same { .. });
        matches(tally, partly, grid.result().is_complete())
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value();
        if text != self.text {
            self.text = text;
            self.search(cx);
        }
    }

    fn find(&self) -> Option<Find> {
        (!self.text.is_empty()).then(|| Find::Text(self.text.to_string()))
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let (this, find) = (cx.weak_entity(), self.find());
        let (grid, pane) = (self.grid.downgrade(), self.pane.clone());
        let result = self.grid.read(cx).handle();
        (self.searching, self.steps, self.walking) = (true, 0, None);
        // The service itself ends the search before this one.
        Backend::send(cx, Command::SearchResult { result, find }, move |event, cx| match event {
            EventKind::Searched { cells, rows, .. } => {
                // Also when the bar is closed by now.
                let _ = grid.update(cx, |grid, cx| grid.take_search(cx));
                let _ = this.update(cx, |this, cx| {
                    this.tally = Some(Tally { cells, rows });
                    this.searched(cx);
                });
            }
            // There is a later one, or the result is closed.
            EventKind::Failed(ServiceError::Cancelled | ServiceError::NotFound) => {}
            EventKind::Failed(error) => tell(&pane, error.to_string(), cx),
            _ => {}
        });
        cx.notify();
    }

    fn searched(&mut self, cx: &mut Context<Self>) {
        self.searching = false;
        if self.filter == Filter::Text {
            self.seek = !self.text.is_empty();
            self.apply(cx);
        } else {
            self.walk(true, cx);
        }
        cx.notify();
    }

    /// Shows other rows.
    pub(super) fn set_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        self.filter = filter;
        self.apply(cx);
        cx.notify();
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        let find = match self.filter {
            Filter::Off => None,
            Filter::Text => self.find(),
            Filter::Same { row, column } => Some(Find::Same { row, column }),
        };
        let result = self.grid.read(cx).handle();
        arrange(&self.grid, Command::FilterResult { result, find }, self.pane.clone(), cx);
    }

    /// Shows every row again.
    pub(super) fn end(&mut self, cx: &mut Context<Self>) {
        self.set_filter(Filter::Off, cx);
        self.text = SharedString::default();
        self.search(cx);
    }

    fn count(&mut self, cx: &mut Context<Self>) {
        let grid = self.grid.read(cx);
        let (view, Some(search)) = (grid.view(cx), grid.search(cx)) else {
            return self.counting = None;
        };
        let tally = cx.background_spawn(async move { view.tally(&search) });
        self.counting = Some(cx.spawn(async move |this, cx| {
            let tally = tally.await;
            let _ = this.update(cx, |this, cx| {
                (this.tally, this.counting) = (Some(tally), None);
                cx.notify();
            });
        }));
    }

    /// Goes to the next match, or to the one before.
    pub(super) fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        // The end of the search goes to the first one.
        if self.searching || self.text.is_empty() {
            return;
        }
        self.steps += if forward { 1 } else { -1 };
        if self.walking.is_none() {
            self.walk(false, cx);
        }
    }

    /// Goes to the match where the user is or the first one after it, if `here`.
    /// Then does the steps that wait.
    fn walk(&mut self, here: bool, cx: &mut Context<Self>) {
        let grid = self.grid.read(cx);
        let forward = here || self.steps > 0;
        let (result, view, Some(search)) = (grid.result().clone(), grid.view(cx), grid.search(cx))
        else {
            (self.steps, self.walking) = (0, None);
            return;
        };
        let number = view.number();
        let from = grid.place(cx).map(|place| (place.row as u64, place.column));
        let found =
            cx.background_spawn(
                async move { result.next_match(&view, &search, from, forward, here) },
            );
        self.walking = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                this.walking = None;
                if !here {
                    this.steps -= if forward { 1 } else { -1 };
                }
                this.grid.update(cx, |grid, cx| {
                    // A position means nothing in another view.
                    if let Some((row, column)) = found
                        && grid.view(cx).number() == number
                    {
                        grid.go_to(row as usize, column, cx);
                    }
                });
                if this.steps != 0 {
                    this.walk(false, cx);
                }
            });
        }));
    }

    /// The column and value that a filter by a value wants.
    fn wanted(&self, cx: &App) -> Option<String> {
        let Filter::Same { row, column } = self.filter else { return None };
        let result = self.grid.read(cx).result();
        let name = start_of(&result.columns().get(column)?.name);
        Some(match result.shown(row, column, LETTERS)? {
            Shown::Null => format!("Only rows where {name} is NULL"),
            Shown::Binary(text) => format!("Only rows where {name} is {text}"),
            Shown::Text { text, cut } => {
                let more = if cut { "…" } else { "" };
                format!("Only rows where {name} is “{text}{more}”")
            }
        })
    }
}

/// Sorts or filters, and then lets the grid show it.
pub(super) fn arrange(
    grid: &Entity<Grid>,
    command: Command,
    pane: WeakEntity<ResultsPane>,
    cx: &mut App,
) {
    let grid = grid.downgrade();
    Backend::send(cx, command, move |event, cx| match event {
        EventKind::Arranged { .. } => {
            let _ = grid.update(cx, |grid, cx| grid.take_view(cx));
        }
        // A later one does the work of both, or the result is closed.
        EventKind::Failed(ServiceError::Cancelled | ServiceError::NotFound) => {}
        EventKind::Failed(error) => tell(&pane, error.to_string(), cx),
        _ => {}
    });
}

impl Render for SearchBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *cx.colors();
        let summary = self.summary(cx);
        let any = !self.text.is_empty() && self.tally.is_some_and(|tally| tally.cells > 0);
        let (this, pane) = (cx.weak_entity(), self.pane.clone());
        div()
            .id("results-search")
            .key_context(CONTEXT)
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(colors.line)
            .child(div().w(px(240.)).flex_shrink_0().child(field(&self.input, cx)))
            .child(
                TextButton::new("find-previous", "Previous")
                    .enabled(any)
                    .on_click(|window, cx| window.dispatch_action(Box::new(FindPrevious), cx)),
            )
            .child(
                TextButton::new("find-next", "Next")
                    .enabled(any)
                    .on_click(|window, cx| window.dispatch_action(Box::new(FindNext), cx)),
            )
            .child(toggle(
                "filter-rows",
                "Filter",
                self.filter == Filter::Text,
                move |on, _, cx| {
                    let filter = if on { Filter::Text } else { Filter::Off };
                    let _ = this.update(cx, |this, cx| this.set_filter(filter, cx));
                },
            ))
            .child(
                div()
                    .id("found")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(summary.clone())
                    .min_w_0()
                    .truncate()
                    .text_color(colors.muted)
                    .child(summary),
            )
            .child(div().flex_1().min_w_0().truncate().children(self.wanted(cx)))
            .when(matches!(self.filter, Filter::Same { .. }), |bar| {
                bar.child(
                    TextButton::new("show-all-rows", "Show All Rows")
                        .on_click(|window, cx| window.dispatch_action(Box::new(FilterResults), cx)),
                )
            })
            .child(TextButton::new("close-search", "Close").on_click(move |window, cx| {
                let _ = pane.update(cx, |pane, cx| pane.close_search(window, cx));
            }))
    }
}
