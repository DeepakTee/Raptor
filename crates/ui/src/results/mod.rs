//! The results below the editor: what each tab has run, and what came back. It
//! shows and holds, and the workspace sends the statements.

mod grid;
mod marks;
mod plan;
mod search;
mod viewer;
mod words;

use std::{collections::HashMap, time::Instant};

use gpui_kit::{
    base::{
        ResizableState, h_resizable,
        input::{Copy, SelectAll},
        resizable_panel,
    },
    component::menu::ContextMenuExt as _,
    prelude::{FluentBuilder as _, *},
    *,
};
use jiff::ZonedDateTime;
use raptor_app::{
    Command, CopyFormat, End, ErrorKind, EventKind, JobId, KeyName, KeyWay, Literal, ProfileId,
    ResultHandle, RunPart, RunSummary, Selection, ServiceError, SortBy, Span, StopReason, TabId,
    Warning,
};

use crate::{
    actions::{
        CancelQuery, ChooseLimit, CloseResult, CopyAllAs, CopyCsv, CopyInsert, FilterByValue,
        FilterResults, Find, FindInResults, FindNext, FindPrevious, FocusEditor, GoToReferenced,
        LoadAllRows, NextResult, OpenStatement, PinResult, PreviousResult, Run, ShowPlanText,
        ShowReferencing, ShowValue, SortColumn,
    },
    backend::Backend,
    controls::{TextButton, empty_state},
    theme::ActiveLook as _,
};

pub use grid::{Cell, Grid, GridEvent};
pub use marks::Place;
pub use plan::PlanView;
pub use search::{Filter, SearchBar};
pub use viewer::{Value, ValueEvent};
pub use words::{counted, grouped, lasted, sized, start_of};

use search::LeaveSearch;
use words::{changed, clock, held, shown_of};

/// Messages that are drawn. A file may have thousands of statements.
const MESSAGES: usize = 200;
const BAR: Pixels = px(36.);

/// Binds the keys of the grid and the value. Call it after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    grid::init(cx);
    plan::init(cx);
    search::init(cx);
    viewer::init(cx);
}

/// What the user wants to know about a statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wants {
    /// What it returns.
    Results,
    /// Its plan. It does not run.
    Plan,
    /// Its plan, measured while it runs.
    MeasuredPlan,
}

/// What was sent to the service.
#[derive(Clone)]
pub struct Sent {
    /// For which tab.
    pub tab: TabId,
    /// What for.
    pub wants: Wants,
    /// On which connection.
    pub profile: ProfileId,
    /// In which schema.
    pub schema: Option<String>,
    /// The document as it was.
    pub text: SharedString,
    /// What of it.
    pub part: RunPart,
    /// The most rows of a result.
    pub limit: Option<u64>,
    /// The values for its placeholders.
    pub values: Vec<(String, Literal)>,
    /// Statements that the user has let through.
    pub approved: Vec<String>,
    /// Which text of the editor it was, if it was one.
    pub version: Option<u64>,
    /// The key to follow, instead of all this text.
    pub follow: Option<Follow>,
}

/// A foreign key that the user follows from a cell.
#[derive(Clone, PartialEq, Eq)]
pub struct Follow {
    /// The result with the cell.
    pub result: ResultHandle,
    /// The cell.
    pub cell: Cell,
    /// Which way.
    pub way: KeyWay,
    /// The key, if the user has chosen one.
    pub key: Option<KeyName>,
}

/// A run that has not ended.
struct Running {
    job: JobId,
    since: Instant,
    stopping: bool,
    /// Why the server has not stopped it.
    stubborn: Option<SharedString>,
}

/// One result set.
struct Page {
    grid: Entity<Grid>,
    /// The bar to find and filter, if it is open.
    search: Option<Entity<SearchBar>>,
    /// The run that it is from. A pinned one can be older than the messages.
    job: JobId,
    sent: Sent,
    /// When its statement began.
    at: ZonedDateTime,
    /// The statement that returned it.
    span: Span,
    /// The same with its values, if it has any.
    filled: Option<SharedString>,
    end: Option<End>,
    summary: Option<RunSummary>,
}

impl Page {
    /// The schema that its statement ran in. The script may have changed it on the
    /// way, so what was sent does not say.
    fn schema(&self, cx: &App) -> Option<String> {
        self.grid.read(cx).result().schema().map(Into::into)
    }
}

/// How one statement ended.
struct Message {
    statement: SharedString,
    text: SharedString,
    warnings: Vec<Warning>,
    failed: bool,
    /// Where it failed, and in which version of the editor's text.
    place: Option<(usize, u64)>,
}

/// What a run has brought.
struct Outcome {
    job: JobId,
    sent: Sent,
    /// The results, after those that are pinned from earlier runs.
    pages: Vec<Page>,
    messages: Vec<Message>,
    /// The plan, if one was wanted and there is one.
    plan: Option<Entity<PlanView>>,
    /// The result in front. `None` is the messages.
    front: Option<usize>,
    /// The user has chosen what is in front.
    chosen: bool,
    /// Something is there that only the messages tell.
    news: bool,
    statements: usize,
    /// The statement that was sent last, and when.
    started: Span,
    at: ZonedDateTime,
    /// The same with its values, if it has any.
    filled: Option<SharedString>,
}

impl Outcome {
    /// What was sent last.
    fn statement(&self) -> &str {
        let written = || self.sent.text.get(self.started.range()).unwrap_or_default();
        self.filled.as_deref().unwrap_or_else(written)
    }

    /// Whether the run itself has returned rows.
    fn has_rows(&self) -> bool {
        self.pages.iter().any(|page| page.job == self.job)
    }
}

#[derive(Default)]
struct Slot {
    running: Option<Running>,
    outcome: Option<Outcome>,
}

/// What others have to do.
#[derive(Clone)]
pub enum ResultsEvent {
    /// Tell the user.
    Tell(SharedString),
    /// Show this place in the editor, if its text is still of this version.
    Show {
        /// The place.
        at: usize,
        /// The version.
        version: u64,
    },
    /// Run this.
    Send(Box<Sent>),
    /// Open a statement in a new tab.
    Open {
        /// The statement.
        text: SharedString,
        /// The connection that it was for.
        profile: ProfileId,
        /// The schema.
        schema: Option<String>,
    },
}

/// The area for results.
pub struct ResultsPane {
    focus: FocusHandle,
    slots: HashMap<TabId, Slot>,
    /// The tab in front.
    tab: Option<TabId>,
    limit: Option<u64>,
    /// The format chosen last, and whether it was with names.
    last_copy: Option<(CopyFormat, bool)>,
    /// The same for files.
    last_export: Option<(CopyFormat, bool)>,
    value: Option<Entity<Value>>,
    halves: Entity<ResizableState>,
    /// How wide the value is.
    value_width: Pixels,
    ticking: Option<Task<()>>,
}

impl EventEmitter<ResultsEvent> for ResultsPane {}

impl Focusable for ResultsPane {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let plan = || self.plan().map(|plan| plan.focus_handle(cx));
        let grid = self.grid().map(|grid| grid.focus_handle(cx));
        grid.or_else(plan).unwrap_or_else(|| self.focus.clone())
    }
}

impl ResultsPane {
    /// An empty area.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            slots: HashMap::new(),
            tab: None,
            limit: raptor_app::Limits::default().rows,
            last_copy: None,
            last_export: None,
            value: None,
            halves: cx.new(|_| ResizableState::default()),
            value_width: px(340.),
            ticking: None,
        }
    }

    // What others may read

    fn slot(&self) -> Option<&Slot> {
        self.slots.get(&self.tab?)
    }

    fn outcome(&self) -> Option<&Outcome> {
        self.slot()?.outcome.as_ref()
    }

    fn page(&self) -> Option<&Page> {
        let outcome = self.outcome()?;
        outcome.pages.get(outcome.front?)
    }

    /// The grid in front, unless the messages are.
    pub fn grid(&self) -> Option<&Entity<Grid>> {
        self.page().map(|page| &page.grid)
    }

    /// The bar to find and filter in the grid in front.
    pub fn search(&self) -> Option<&Entity<SearchBar>> {
        self.page()?.search.as_ref()
    }

    /// The plan in front.
    pub fn plan(&self) -> Option<&Entity<PlanView>> {
        self.outcome()?.plan.as_ref()
    }

    fn has_plan(&self) -> bool {
        self.outcome().is_some_and(|outcome| outcome.plan.is_some())
    }

    /// How many results the tab in front has.
    pub fn count(&self) -> usize {
        self.outcome().map_or(0, |outcome| outcome.pages.len())
    }

    /// The whole value that is shown beside the grid.
    pub fn value(&self) -> Option<&Entity<Value>> {
        self.value.as_ref()
    }

    /// The most rows of a result.
    pub fn limit(&self) -> Option<u64> {
        self.limit
    }

    /// The format that the user has chosen last, and whether it was with names.
    pub fn last_copy(&self) -> Option<(CopyFormat, bool)> {
        self.last_copy
    }

    /// The same for files.
    pub fn last_export(&self) -> Option<(CopyFormat, bool)> {
        self.last_export
    }

    /// The pinned results of all tabs, with the start of their statements and the
    /// memory they take. The largest comes first.
    pub fn pinned(&self, cx: &App) -> Vec<(String, u64)> {
        let outcomes = self.slots.values().filter_map(|slot| slot.outcome.as_ref());
        let results = outcomes.flat_map(|o| &o.pages).map(|page| page.grid.read(cx).result());
        let pinned = results.filter(|result| result.is_pinned());
        let mut pinned: Vec<_> =
            pinned.map(|result| (start_of(result.statement()), result.memory())).collect();
        pinned.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
        pinned
    }

    /// What is said about the result in front if it does not belong to the last run,
    /// or is not meant to: when it was run, and its statement.
    pub fn caption(&self, cx: &App) -> Option<(SharedString, SharedString)> {
        let page = self.page()?;
        let result = page.grid.read(cx).result();
        // The user has not written the statement for a key, so it is shown, too.
        let ours = page.sent.follow.is_some();
        let shown = ours || result.is_pinned() || page.job != self.outcome()?.job;
        let at = clock(&page.at, &ZonedDateTime::now());
        let when = if result.is_pinned() {
            format!("Pinned, run at {at}")
        } else {
            format!("Run at {at}")
        };
        shown.then(|| (when.into(), start_of(result.statement()).into()))
    }

    /// Changes the limit for the next runs.
    pub fn set_limit(&mut self, limit: Option<u64>, cx: &mut Context<Self>) {
        self.limit = limit;
        cx.notify();
    }

    /// The job that runs for a tab.
    pub fn job(&self, tab: TabId) -> Option<JobId> {
        Some(self.slots.get(&tab)?.running.as_ref()?.job)
    }

    /// Whether a job has sent a statement for a tab.
    pub fn has_begun(&self, tab: TabId, job: JobId) -> bool {
        let outcome = self.slots.get(&tab).and_then(|slot| slot.outcome.as_ref());
        outcome.is_some_and(|outcome| outcome.job == job)
    }

    /// The messages, as they are copied.
    pub fn messages(&self) -> String {
        let mut text = String::new();
        for message in self.outcome().into_iter().flat_map(|outcome| &outcome.messages) {
            text.push_str(&format!("{}\n{}\n", message.statement, message.text));
            for warning in &message.warnings {
                text.push_str(&format!("Warning {}: {}\n", warning.code, warning.message));
            }
        }
        text
    }

    /// What was run for the result in front, and which part of it, if there are
    /// more rows than it holds.
    pub fn limited(&self, cx: &App) -> Option<(Sent, Span)> {
        let page = self.page()?;
        let limited = page.end == Some(End::Done(StopReason::RowLimit));
        let sent = limited.then(|| Sent { schema: page.schema(cx), ..page.sent.clone() })?;
        Some(match page.filled.clone() {
            // It has its values, and its places are none of the editor's.
            Some(text) => {
                let span = Span::new(0, text.len());
                let more = Sent { text, values: Vec::new(), version: None, follow: None, ..sent };
                (more, span)
            }
            None => (sent, page.span),
        })
    }

    /// One line about what is in front.
    pub fn sentence(&self, cx: &App) -> SharedString {
        let Some(slot) = self.slot() else { return SharedString::default() };
        let page = self.page();
        if let Some(running) = &slot.running {
            let now = cx.background_executor().now();
            let seconds = now.saturating_duration_since(running.since).as_secs();
            let verb = if running.stopping { "Cancelling" } else { "Running" };
            let rows = page.map(|page| {
                let (shown, rows) = seen(&page.grid, cx);
                shown_of(shown, rows)
            });
            return match rows {
                Some(rows) => format!("{verb}… {rows}, {seconds} s").into(),
                None => format!("{verb}… {seconds} s").into(),
            };
        }
        if let Some(Page { grid, end, summary, .. }) = page {
            let (shown, rows) = seen(grid, cx);
            let held = held(shown, rows, *end);
            return match summary {
                Some(summary) => format!("{held}, {}", lasted(summary.elapsed)).into(),
                None => held.into(),
            };
        }
        let last = slot.outcome.as_ref().and_then(|outcome| outcome.messages.last());
        match last {
            Some(last) if last.failed => "The statement has failed".into(),
            Some(last) => last.text.clone(),
            None => SharedString::default(),
        }
    }

    // What the workspace tells

    /// Another tab is in front.
    pub fn show(&mut self, tab: Option<TabId>, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            self.value = None;
            self.tick(cx);
            cx.notify();
        }
    }

    /// A tab is closed.
    pub fn forget(&mut self, tab: TabId, cx: &mut Context<Self>) {
        if let Some(outcome) = self.slots.remove(&tab).and_then(|slot| slot.outcome) {
            outcome.pages.iter().for_each(|page| free(page, false, cx));
        }
        cx.notify();
    }

    /// Something was sent.
    pub fn begin(&mut self, tab: TabId, job: JobId, cx: &mut Context<Self>) {
        let since = cx.background_executor().now();
        self.slots.entry(tab).or_default().running =
            Some(Running { job, since, stopping: false, stubborn: None });
        self.tick(cx);
        cx.notify();
    }

    /// The user wants it to stop.
    pub fn stopping(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let running = self.slots.get_mut(&tab).and_then(|slot| slot.running.as_mut());
        if let Some(running) = running {
            running.stopping = true;
            cx.notify();
        }
    }

    /// The server has not stopped it. If it was asked to, `why` says so, and asking
    /// again would change nothing.
    pub fn not_stopped(&mut self, tab: TabId, why: Option<SharedString>, cx: &mut Context<Self>) {
        let running = self.slots.get_mut(&tab).and_then(|slot| slot.running.as_mut());
        if let Some(running) = running {
            (running.stopping, running.stubborn) = (false, why);
            cx.notify();
        }
    }

    /// Why the server has not stopped what runs, if it was asked to.
    pub fn stubborn(&self, tab: TabId) -> Option<SharedString> {
        self.slots.get(&tab)?.running.as_ref()?.stubborn.clone()
    }

    /// What a run did last.
    pub fn heard(
        &mut self,
        job: JobId,
        sent: &Sent,
        event: EventKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The user is in the rows, and goes on in those that a key brings.
        let follows = sent.follow.is_some() && self.focus_handle(cx).contains_focused(window, cx);
        if let EventKind::Finished { .. } | EventKind::Failed(_) = event
            && let Some(slot) = self.slots.get_mut(&sent.tab)
        {
            slot.running.take_if(|running| running.job == job);
        }
        match event {
            EventKind::StatementStarted { span, filled } => {
                if let Some(outcome) = self.outcome_of(job, sent, cx) {
                    outcome.statements += 1;
                    (outcome.started, outcome.at) = (span, ZonedDateTime::now());
                    outcome.filled = filled.map(Into::into);
                }
            }
            EventKind::Explained { plan, text, .. } => {
                let new = cx.new(|cx| PlanView::new(plan, text, cx));
                cx.observe(&new, |_, _, cx| cx.notify()).detach();
                if let Some(outcome) = self.outcome_of(job, sent, cx) {
                    outcome.plan = Some(new);
                }
            }
            EventKind::ResultStarted { result, .. } => {
                let stored = Backend::service(cx).result(result);
                let known = self.slots.contains_key(&sent.tab);
                let Some(stored) = stored.filter(|_| known) else {
                    // The tab was closed while the event was on its way.
                    Backend::send(
                        cx,
                        Command::CloseResult { result, unless_pinned: false },
                        |_, _| {},
                    );
                    return;
                };
                let grid = cx.new(|cx| Grid::new(result, stored, window, cx));
                cx.subscribe_in(&grid, window, |this, grid, event, window, cx| {
                    this.heard_grid(grid, *event, window, cx);
                })
                .detach();
                if let Some(outcome) = self.outcome_of(job, sent, cx) {
                    let (span, filled) = (outcome.started, outcome.filled.clone());
                    let at = outcome.at.clone();
                    let (sent, search) = (sent.clone(), None);
                    let (end, summary) = (None, None);
                    let page = Page { grid, search, job, sent, at, span, filled, end, summary };
                    outcome.pages.push(page);
                    if !outcome.chosen && outcome.front.is_none() {
                        outcome.front = Some(outcome.pages.len() - 1);
                    }
                }
            }
            EventKind::RowsStored { result, .. } => {
                if let Some(page) = self.page_of(sent.tab, result, cx) {
                    page.grid.clone().update(cx, |grid, cx| grid.grow(window, cx));
                }
            }
            EventKind::ResultEnded { result, end } => {
                if let Some(page) = self.page_of(sent.tab, result, cx) {
                    page.end = Some(end);
                    page.grid.clone().update(cx, |grid, cx| {
                        grid.grow(window, cx);
                        cx.notify();
                    });
                }
            }
            EventKind::StatementFinished { summary, .. } => {
                self.statement_finished(job, sent, summary, cx);
            }
            // Else nothing has replaced the last results.
            EventKind::Failed(error) if self.has_begun(sent.tab, job) => {
                let mut position = None;
                let text = match &error {
                    ServiceError::Database(error) => {
                        position = error.position;
                        let text = match &error.code {
                            Some(code) => format!("Error {code}: {}", error.message),
                            None => error.message.clone(),
                        };
                        if error.kind == ErrorKind::ConnectionLost {
                            // Nobody knows whether the server has finished it.
                            format!(
                                "{text}\nThe connection was lost. The statement may have taken \
                                 effect, so check before you run it again. The next run opens a \
                                 new connection."
                            )
                        } else {
                            text
                        }
                    }
                    error => error.to_string(),
                };
                if let Some(outcome) = self.outcome_of(job, sent, cx) {
                    outcome.messages.push(Message {
                        statement: start_of(outcome.statement()).into(),
                        text: text.into(),
                        warnings: Vec::new(),
                        failed: true,
                        place: sent
                            .version
                            .map(|version| (position.unwrap_or(outcome.started.start), version)),
                    });
                    outcome.news = true;
                    // Rows of a cancelled query are still worth a look.
                    let cancelled = matches!(error, ServiceError::Cancelled);
                    if !(outcome.chosen || cancelled && outcome.has_rows()) {
                        outcome.front = None;
                    }
                }
            }
            _ => {}
        }
        if follows && self.tab == Some(sent.tab) {
            self.focus_handle(cx).focus(window, cx);
        }
        self.tick(cx);
        cx.notify();
    }

    fn statement_finished(
        &mut self,
        job: JobId,
        sent: &Sent,
        summary: RunSummary,
        cx: &mut Context<Self>,
    ) {
        let Some(outcome) = self.outcome_of(job, sent, cx) else { return };
        if outcome.plan.is_some() {
            let what = match sent.wants {
                Wants::MeasuredPlan => "Run and explained",
                _ => "Explained, not run",
            };
            outcome.messages.push(Message {
                statement: start_of(outcome.statement()).into(),
                text: format!("{what}, {}", lasted(summary.elapsed)).into(),
                // MySQL "warns" with the statement as it reads it.
                warnings: Vec::new(),
                failed: false,
                place: None,
            });
            return;
        }
        let mut rows = Vec::new();
        for page in outcome.pages.iter_mut().rev() {
            if page.summary.is_some() || page.job != job {
                break;
            }
            page.summary = Some(summary.clone());
            rows.push(held(None, page.grid.read(cx).result().len(), page.end));
        }
        rows.reverse();
        let text = match rows.is_empty() {
            true => changed(&summary),
            false => format!("{}, {}", rows.join(" and "), lasted(summary.elapsed)),
        };
        // `outcome` cannot be used while `cx` is, so this looks it up again.
        let Some(outcome) = self.outcome_of(job, sent, cx) else { return };
        outcome.news |= rows.is_empty() || !summary.warnings.is_empty();
        outcome.messages.push(Message {
            statement: start_of(outcome.statement()).into(),
            text: text.into(),
            warnings: summary.warnings,
            failed: false,
            place: None,
        });
    }

    /// Where the news of a run goes. The first one replaces the last run.
    fn outcome_of(
        &mut self,
        job: JobId,
        sent: &Sent,
        cx: &mut Context<Self>,
    ) -> Option<&mut Outcome> {
        let slot = self.slots.get_mut(&sent.tab)?;
        if let Some(outcome) = &mut slot.outcome
            && outcome.job != job
            && sent.follow.is_some()
        {
            // One more result. Everything else stays (NAV-2).
            (outcome.job, outcome.sent) = (job, sent.clone());
            (outcome.front, outcome.chosen, outcome.statements) = (None, false, 0);
            if self.tab == Some(sent.tab) {
                self.value = None;
            }
        }
        let slot = self.slots.get_mut(&sent.tab)?;
        if slot.outcome.as_ref().is_none_or(|outcome| outcome.job != job) {
            let old = slot.outcome.take().map_or_else(Vec::new, |old| old.pages);
            let (pages, over): (Vec<_>, Vec<_>) =
                old.into_iter().partition(|page| page.grid.read(cx).result().is_pinned());
            slot.outcome = Some(Outcome {
                job,
                sent: sent.clone(),
                pages,
                messages: Vec::new(),
                plan: None,
                front: None,
                chosen: false,
                news: false,
                statements: 0,
                started: Span::new(0, 0),
                at: ZonedDateTime::now(),
                filled: None,
            });
            over.iter().for_each(|page| free(page, true, cx));
            if self.tab == Some(sent.tab) {
                self.value = None;
            }
        }
        self.slots.get_mut(&sent.tab)?.outcome.as_mut()
    }

    fn page_of(&mut self, tab: TabId, result: ResultHandle, cx: &App) -> Option<&mut Page> {
        let outcome = self.slots.get_mut(&tab)?.outcome.as_mut()?;
        outcome.pages.iter_mut().find(|page| page.grid.read(cx).handle() == result)
    }

    /// Counts the seconds while something runs.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.slot().is_none_or(|slot| slot.running.is_none()) {
            self.ticking = None;
        } else if self.ticking.is_none() {
            self.ticking = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }));
        }
    }

    // What the user does

    fn heard_grid(
        &mut self,
        grid: &Entity<Grid>,
        event: GridEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.grid() != Some(grid) {
            return;
        }
        match event {
            GridEvent::Moved => {
                let result = grid.read(cx).result().clone();
                match (&self.value, grid.read(cx).cell(cx)) {
                    (Some(value), Some(cell)) => {
                        value.update(cx, |value, cx| value.show(result, cell, cx));
                    }
                    // The filter has left no row.
                    (Some(_), None) => self.toggle_value(window, cx),
                    (None, _) => {}
                }
            }
            GridEvent::Open => {
                if self.value.is_none() {
                    self.toggle_value(window, cx);
                }
            }
            GridEvent::Sort(by) => self.sort(by, cx),
            GridEvent::Leave => {
                if self.value.is_some() {
                    self.toggle_value(window, cx);
                } else if self.search().is_some() {
                    self.close_search(window, cx);
                } else {
                    window.dispatch_action(Box::new(FocusEditor), cx);
                }
            }
            // The sentence about the rows is drawn anew.
            GridEvent::Arranged | GridEvent::Grown => {}
        }
        cx.notify();
    }

    fn toggle_value(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if let Some(value) = self.value.take() {
            // A new state would forget what the user has chosen.
            let sizes = self.halves.read(cx).sizes();
            if let Some(width) = sizes.get(1).copied().filter(|width| *width > px(0.)) {
                self.value_width = width;
            }
            if value.focus_handle(cx).contains_focused(window, cx) {
                self.focus_handle(cx).focus(window, cx);
            }
            return;
        }
        let Some(grid) = self.grid().map(|grid| grid.read(cx)) else { return };
        let Some(cell) = grid.cell(cx) else {
            return cx.emit(ResultsEvent::Tell("Select a cell first.".into()));
        };
        let result = grid.result().clone();
        let value = cx.new(|cx| Value::new(result, cell, cx));
        cx.subscribe_in(&value, window, |this, _, event, window, cx| match event {
            ValueEvent::Close => {
                this.focus_handle(cx).focus(window, cx);
                this.toggle_value(window, cx);
            }
            ValueEvent::Copy => {
                let Some(grid) = this.grid().map(|grid| grid.read(cx)) else { return };
                if let Some(Place { row, column }) = grid.place(cx) {
                    let row = row as u64..row as u64 + 1;
                    let view = Some(grid.view(cx).number());
                    let one = Selection { rows: vec![row], columns: vec![column], view };
                    this.copy_cells(grid.handle(), one, CopyFormat::Tabs, false, None, cx);
                }
            }
        })
        .detach();
        self.value = Some(value);
        self.halves = cx.new(|_| ResizableState::default());
    }

    fn sort(&mut self, by: Option<SortBy>, cx: &mut Context<Self>) {
        let Some(grid) = self.grid().cloned() else { return };
        let result = grid.read(cx).handle();
        search::arrange(&grid, Command::SortResult { result, by }, cx.weak_entity(), cx);
    }

    /// Opens the bar to find and filter, and returns it.
    fn open_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<SearchBar>> {
        let Some(page) = self.page() else {
            let text = match self.plan() {
                Some(_) => "This is a plan. Only rows can be searched.",
                None => "There are no rows to search.",
            };
            cx.emit(ResultsEvent::Tell(text.into()));
            return None;
        };
        if let Some(bar) = &page.search {
            return Some(bar.clone());
        }
        let (grid, this) = (page.grid.clone(), cx.weak_entity());
        let result = grid.read(cx).handle();
        let bar = cx.new(|cx| SearchBar::new(this, grid, window, cx));
        let page = self.tab.and_then(|tab| self.page_of(tab, result, cx))?;
        page.search = Some(bar.clone());
        cx.notify();
        Some(bar)
    }

    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bar) = self.open_search(window, cx) {
            bar.update(cx, |bar, cx| bar.focus(window, cx));
        }
    }

    fn find_next(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.search().cloned() {
            Some(bar) => bar.update(cx, |bar, cx| bar.step(forward, cx)),
            None => self.find(window, cx),
        }
    }

    /// Hides the rows without a match, or shows every row again.
    fn switch_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_open = self.search().is_some();
        let Some(bar) = self.open_search(window, cx) else { return };
        bar.update(cx, |bar, cx| {
            let filter = if *bar.filter() == Filter::Off { Filter::Text } else { Filter::Off };
            bar.set_filter(filter, cx);
            if !was_open {
                bar.focus(window, cx);
            }
        });
    }

    fn filter_by_value(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cell = self.grid().map(|grid| grid.read(cx).cell(cx));
        if cell == Some(None) {
            return cx.emit(ResultsEvent::Tell("Select a cell first.".into()));
        }
        let bar = self.open_search(window, cx);
        if let (Some(bar), Some(Some(Cell { row, column }))) = (bar, cell) {
            bar.update(cx, |bar, cx| bar.set_filter(Filter::Same { row, column }, cx));
        }
    }

    /// Closes the bar, and shows every row again.
    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(result) = self.grid().map(|grid| grid.read(cx).handle()) else { return };
        let page = self.tab.and_then(|tab| self.page_of(tab, result, cx));
        let Some(bar) = page.and_then(|page| page.search.take()) else { return };
        bar.update(cx, |bar, cx| bar.end(cx));
        self.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn copy(&mut self, format: CopyFormat, cx: &mut Context<Self>) {
        let Some(grid) = self.grid() else {
            let plan = self.plan().map(|plan| plan.read(cx).text().to_owned());
            let text = plan.unwrap_or_else(|| self.messages());
            if !text.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            return;
        };
        let selection = grid.read(cx).selection(cx);
        // Without cells the user can only mean everything, but not for Cmd+C.
        if selection.is_none() && format == CopyFormat::Tabs {
            return cx.emit(ResultsEvent::Tell("Select cells first.".into()));
        }
        self.copy_from(&grid.clone(), selection, format, format != CopyFormat::Tabs, cx);
    }

    /// Copies cells, or everything that is shown, in a format that the user has
    /// chosen.
    pub fn copy_as(
        &mut self,
        grid: &Entity<Grid>,
        selection: Option<Selection>,
        format: CopyFormat,
        names: bool,
        cx: &mut Context<Self>,
    ) {
        self.last_copy = Some((format, names));
        self.copy_from(grid, selection, format, names, cx);
    }

    fn copy_from(
        &self,
        grid: &Entity<Grid>,
        selection: Option<Selection>,
        format: CopyFormat,
        names: bool,
        cx: &mut Context<Self>,
    ) {
        let (shown, rows) = seen(grid, cx);
        let grid = grid.read(cx);
        // Selecting every row is asking for everything, too.
        let every = 0..grid.rows(cx) as u64;
        let all = selection.as_ref().is_none_or(|some| some.rows.contains(&every));
        let mut note = Vec::new();
        if let Some(shown) = shown.filter(|_| all) {
            let hidden = grouped(rows.saturating_sub(shown));
            note.push(format!("Copied the rows that are shown. The filter hides {hidden}."));
        }
        if selection.is_none() && !grid.result().is_complete() {
            if note.is_empty() {
                note.push("Copied the rows that are loaded.".into());
            }
            note.push("The statement may return more than these.".into());
        }
        let note = (!note.is_empty()).then(|| note.join(" "));
        let selection = selection.unwrap_or_else(|| grid.everything(cx));
        self.copy_cells(grid.handle(), selection, format, names, note, cx);
    }

    fn copy_cells(
        &self,
        result: ResultHandle,
        selection: Selection,
        format: CopyFormat,
        names: bool,
        note: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        let selection = Some(selection);
        let command = Command::CopyResult { result, selection, format, names };
        Backend::send(cx, command, move |event, cx| match event {
            EventKind::Copied(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                if let Some(note) = note.clone() {
                    tell(&this, note, cx);
                }
            }
            EventKind::Failed(error) => tell(&this, error.to_string(), cx),
            _ => {}
        });
    }

    /// Keeps the result in front when the next statement runs, or no longer.
    fn pin(&mut self, cx: &mut Context<Self>) {
        let Some(grid) = self.grid().map(|grid| grid.read(cx)) else {
            return cx.emit(ResultsEvent::Tell("Only a result with rows can be pinned.".into()));
        };
        let (result, pinned) = (grid.handle(), !grid.result().is_pinned());
        let this = cx.weak_entity();
        Backend::send(cx, Command::PinResult { result, pinned }, move |event, cx| {
            if let EventKind::Failed(error) = event {
                tell(&this, error.to_string(), cx);
            }
        });
        cx.notify();
    }

    /// Opens the statement of the result in front in a new tab.
    fn open_statement(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.page() else {
            return cx.emit(ResultsEvent::Tell("There is no result here.".into()));
        };
        let text = page.grid.read(cx).result().statement().to_owned().into();
        let (profile, schema) = (page.sent.profile.clone(), page.schema(cx));
        cx.emit(ResultsEvent::Open { text, profile, schema });
    }

    /// Reads what a foreign key of the cell leads to.
    fn follow(&mut self, way: KeyWay, cx: &mut Context<Self>) {
        let Some(page) = self.page() else {
            return cx.emit(ResultsEvent::Tell("There is no result here.".into()));
        };
        let grid = page.grid.read(cx);
        let (Some(cell), Some(tab)) = (grid.cell(cx), self.tab) else {
            return cx.emit(ResultsEvent::Tell("Select a cell first.".into()));
        };
        let follow = Follow { result: grid.handle(), cell, way, key: None };
        let sent = Sent {
            tab,
            wants: Wants::Results,
            profile: page.sent.profile.clone(),
            schema: page.schema(cx),
            text: SharedString::default(),
            part: RunPart::All,
            limit: self.limit,
            values: Vec::new(),
            approved: Vec::new(),
            version: None,
            follow: Some(follow),
        };
        cx.emit(ResultsEvent::Send(Box::new(sent)));
    }

    /// Asks for a file, and writes everything that is shown to it.
    pub fn export_as(
        &mut self,
        grid: &Entity<Grid>,
        format: CopyFormat,
        names: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_export = Some((format, names));
        let grid = grid.clone();
        let folder = std::env::home_dir().unwrap_or_default().join("Downloads");
        let ending = match format {
            CopyFormat::Csv => "csv",
            CopyFormat::Tabs => "tsv",
            CopyFormat::Json => "json",
            CopyFormat::Markdown => "md",
            CopyFormat::Insert => "sql",
        };
        let answer = cx.prompt_for_new_path(&folder, Some(&format!("result.{ending}")));
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = answer.await.ok().and_then(Result::ok).flatten() else { return };
            let _ = this.update(cx, |this, cx| this.export_to(&grid, path, format, names, cx));
        })
        .detach();
    }

    fn export_to(
        &mut self,
        grid: &Entity<Grid>,
        path: std::path::PathBuf,
        format: CopyFormat,
        names: bool,
        cx: &mut Context<Self>,
    ) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (this, grid) = (cx.weak_entity(), grid.read(cx));
        // The rows that the user sees, or none if that changes before.
        let (result, view) = (grid.handle(), Some(grid.view(cx).number()));
        let command = Command::ExportResult { result, path, view, format, names };
        Backend::send(cx, command, move |event, cx| match event {
            EventKind::Exported { rows, hidden, complete } => {
                let mut text = format!("{} written to {name}.", counted(rows, "row"));
                if hidden > 0 {
                    text.push_str(&format!(" The filter hides {} more.", grouped(hidden)));
                }
                if !complete {
                    text.push_str(
                        " The result is incomplete, so the statement returns more rows than these.",
                    );
                }
                tell(&this, text, cx);
            }
            EventKind::Failed(error) => tell(&this, error.to_string(), cx),
            _ => {}
        });
    }

    fn choose(&mut self, front: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.focus_handle(cx).contains_focused(window, cx);
        let slot = self.tab.and_then(|tab| self.slots.get_mut(&tab));
        let Some(outcome) = slot.and_then(|slot| slot.outcome.as_mut()) else { return };
        (outcome.front, outcome.chosen) = (front, true);
        self.value = None;
        if focused {
            self.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Moves to the next result, or to the messages, which come last.
    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(outcome) = self.outcome() else { return };
        let count = outcome.pages.len() + usize::from(outcome.has_messages());
        if count > 0 {
            let now = outcome.front.unwrap_or(outcome.pages.len());
            let next = (now + if forward { 1 } else { count - 1 }) % count;
            self.choose(Some(next).filter(|ix| *ix < self.count()), window, cx);
        }
    }

    fn close_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page().is_none() {
            return;
        }
        let front = self.outcome().and_then(|outcome| outcome.front).unwrap_or_default();
        let slot = self.tab.and_then(|tab| self.slots.get_mut(&tab));
        let Some(outcome) = slot.and_then(|slot| slot.outcome.as_mut()) else { return };
        let page = outcome.pages.remove(front);
        let next = outcome.pages.len().checked_sub(1).map(|last| front.min(last));
        free(&page, false, cx);
        self.choose(next, window, cx);
        self.focus_handle(cx).focus(window, cx);
    }

    /// What the actions about results do.
    pub fn actions(this: &Entity<Self>, root: Stateful<Div>, window: &Window) -> Stateful<Div> {
        root.on_action(window.listener_for(this, |this, _: &ShowValue, window, cx| {
            this.toggle_value(window, cx);
        }))
        .on_action(window.listener_for(this, |this, _: &ShowPlanText, _, cx| {
            match this.plan().cloned() {
                Some(plan) if plan.read(cx).has_tree() => {
                    plan.update(cx, |plan, cx| plan.switch(cx));
                }
                Some(_) => cx.emit(ResultsEvent::Tell("This plan has only the text.".into())),
                None => cx.emit(ResultsEvent::Tell("There is no plan here.".into())),
            }
        }))
        .on_action(window.listener_for(this, |this, _: &SortColumn, _, cx| {
            if let Some(grid) = this.grid().cloned() {
                grid.update(cx, |grid, cx| grid.sort_here(cx));
            }
        }))
        .on_action(window.listener_for(this, |this, _: &FindInResults, window, cx| {
            this.find(window, cx);
        }))
        .on_action(window.listener_for(this, |this, _: &FindNext, window, cx| {
            this.find_next(true, window, cx);
        }))
        .on_action(window.listener_for(this, |this, _: &FindPrevious, window, cx| {
            this.find_next(false, window, cx);
        }))
        .on_action(window.listener_for(this, |this, _: &FilterResults, window, cx| {
            this.switch_filter(window, cx);
        }))
        .on_action(window.listener_for(this, |this, _: &FilterByValue, window, cx| {
            this.filter_by_value(window, cx);
        }))
        .on_action(window.listener_for(this, |this, _: &CopyCsv, _, cx| {
            this.copy(CopyFormat::Csv, cx);
        }))
        .on_action(window.listener_for(this, |this, _: &CopyInsert, _, cx| {
            this.copy(CopyFormat::Insert, cx);
        }))
        .on_action(window.listener_for(this, |this, _: &PinResult, _, cx| this.pin(cx)))
        .on_action(window.listener_for(this, |this, _: &GoToReferenced, _, cx| {
            this.follow(KeyWay::Referenced, cx);
        }))
        .on_action(window.listener_for(this, |this, _: &ShowReferencing, _, cx| {
            this.follow(KeyWay::Referencing, cx);
        }))
        .on_action(window.listener_for(this, |this, _: &OpenStatement, _, cx| {
            this.open_statement(cx);
        }))
        .on_action(window.listener_for(this, |this, _: &NextResult, window, cx| {
            this.step(true, window, cx);
        }))
        .on_action(window.listener_for(this, |this, _: &PreviousResult, window, cx| {
            this.step(false, window, cx);
        }))
        .on_action(window.listener_for(this, |this, _: &CloseResult, window, cx| {
            this.close_page(window, cx);
        }))
    }

    // Drawing

    fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = *cx.colors();
        let running = self.slot().and_then(|slot| slot.running.as_ref());
        let run = match running {
            None => TextButton::new("run", "Run").on_click(|window, cx| {
                // The user goes on writing there.
                window.dispatch_action(Box::new(FocusEditor), cx);
                window.dispatch_action(Box::new(Run), cx);
            }),
            Some(running) => {
                let label = if running.stopping { "Cancelling…" } else { "Cancel" };
                TextButton::new("run", label)
                    .enabled(!running.stopping)
                    .on_click(|window, cx| window.dispatch_action(Box::new(CancelQuery), cx))
            }
        };
        let limit = match self.limit {
            Some(limit) => format!("Limit {}", grouped(limit)),
            None => "No Limit".into(),
        };
        let limit = TextButton::new("limit", limit)
            .on_click(|window, cx| window.dispatch_action(Box::new(ChooseLimit), cx));
        let outcome = self.outcome();
        let pages = outcome.map_or(0, |outcome| outcome.pages.len());
        let messages = outcome.is_some_and(Outcome::has_messages);
        let front = outcome.and_then(|outcome| outcome.front);
        let mut tabs = Vec::new();
        if pages + usize::from(messages) > 1 {
            let (mut number, now) = (0, ZonedDateTime::now());
            for (ix, page) in outcome.iter().flat_map(|outcome| &outcome.pages).enumerate() {
                let name = if page.grid.read(cx).result().is_pinned() {
                    format!("Pinned {}", clock(&page.at, &now))
                } else {
                    number += 1;
                    format!("Result {number}")
                };
                tabs.push((name, Some(ix)));
            }
            let rest = if self.has_plan() { "Plan" } else { "Messages" };
            tabs.extend(messages.then(|| (rest.to_owned(), None)));
        }
        let tabs = tabs.into_iter().enumerate().map(|(at, (name, ix))| {
            div()
                .id(("result", at))
                .test_support()
                .role(Role::Tab)
                .aria_label(name.clone())
                .aria_selected(ix == front)
                .flex()
                .flex_shrink_0()
                .items_center()
                .h_full()
                .px_2()
                .border_b_2()
                .border_color(if ix == front { colors.accent } else { transparent_black() })
                .text_color(if ix == front { colors.text } else { colors.muted })
                .hover(move |style| style.text_color(colors.text))
                .child(name)
                .on_click(cx.listener(move |this, _, window, cx| this.choose(ix, window, cx)))
        });
        let tabs: Vec<_> = tabs.collect();
        let page = self.page();
        let limited = page.is_some_and(|page| page.end == Some(End::Done(StopReason::RowLimit)));
        let whole = page.is_some_and(|page| page.end == Some(End::Done(StopReason::Complete)));
        let sorted = page.is_some_and(|page| page.grid.read(cx).sort(cx).is_some());
        let warnings: usize =
            page.and_then(|page| page.summary.as_ref()).map_or(0, |summary| summary.warnings.len());
        let plan = self.plan().map(|plan| plan.read(cx));
        let switch = plan.filter(|plan| plan.has_tree()).map(|plan| {
            let label = if plan.shows_text() { "Show Tree" } else { "Show Server's Text" };
            TextButton::new("plan-text", label)
                .on_click(|window, cx| window.dispatch_action(Box::new(ShowPlanText), cx))
        });
        let this = cx.weak_entity();
        div()
            .id("results-bar")
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .h(BAR)
            .px_2()
            .border_b_1()
            .border_color(colors.line)
            .child(run)
            .child(limit)
            .child(
                div()
                    .id("result-tabs")
                    .role(Role::TabList)
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_x_scroll()
                    .children(tabs),
            )
            .children(switch)
            .when(sorted && !whole, |bar| {
                let text = "Only the loaded rows are sorted";
                bar.child(div().text_color(colors.muted).truncate().child(text))
            })
            .when(warnings > 0, |bar| {
                let label = counted(warnings as u64, "Warning");
                bar.child(TextButton::new("warnings", label).on_click(move |window, cx| {
                    let _ = this.update(cx, |this, cx| this.choose(None, window, cx));
                }))
            })
            .when(page.is_some(), |bar| {
                bar.child(TextButton::new("copy-all", "Copy…").on_click(|window, cx| {
                    window.dispatch_action(Box::new(CopyAllAs), cx);
                }))
            })
            .when(limited, |bar| {
                bar.child(TextButton::new("load-all", "Load All Rows…").on_click(|window, cx| {
                    window.dispatch_action(Box::new(LoadAllRows), cx);
                }))
            })
    }

    /// Tells what a result is that does not belong to the last run.
    fn caption_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (when, statement) = self.caption(cx)?;
        let look = cx.look();
        let colors = look.theme.colors;
        let pinned = self.grid().is_some_and(|grid| grid.read(cx).result().is_pinned());
        Some(
            div()
                .id("caption")
                .test_support()
                .role(Role::Group)
                .aria_label(when.clone())
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .h(BAR)
                .px_3()
                .border_b_1()
                .border_color(colors.line)
                .child(div().flex_shrink_0().text_color(colors.muted).child(when))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(look.code_font.clone())
                        .child(statement),
                )
                .child(TextButton::new("open-statement", "Open in Tab").on_click(|window, cx| {
                    window.dispatch_action(Box::new(OpenStatement), cx);
                }))
                .children(pinned.then(|| {
                    TextButton::new("unpin", "Unpin")
                        .on_click(|window, cx| window.dispatch_action(Box::new(PinResult), cx))
                })),
        )
    }

    fn message_list(&self, outcome: &Outcome, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = cx.look().clone();
        let colors = look.theme.colors;
        let this = cx.weak_entity();
        let hidden = outcome.messages.len().saturating_sub(MESSAGES);
        let list = outcome.messages.iter().skip(hidden).map(|message| {
            let warnings = message.warnings.iter().map(|warning| {
                let text = format!("Warning {}: {}", warning.code, warning.message);
                div().text_color(colors.warning).child(text)
            });
            div()
                .flex()
                .flex_col()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(colors.line)
                .when(!message.statement.is_empty(), |this| {
                    this.child(
                        div()
                            .truncate()
                            .text_color(colors.muted)
                            .font_family(look.code_font.clone())
                            .child(message.statement.clone()),
                    )
                })
                .child(
                    div()
                        .when(message.failed, |this| this.text_color(colors.error))
                        .child(message.text.clone()),
                )
                .children(message.place.map(|(at, version)| {
                    let this = this.clone();
                    let show = TextButton::new("show-error", "Show in Query");
                    div().flex().pt_2().child(show.on_click(move |_, cx| {
                        let _ = this.update(cx, |_, cx| {
                            cx.emit(ResultsEvent::Show { at, version });
                        });
                    }))
                }))
                .children(warnings)
        });
        div()
            .id("messages")
            .test_support()
            .role(Role::Log)
            .size_full()
            .overflow_y_scroll()
            .when(hidden > 0, |this| {
                let text = format!("{} before these", counted(hidden as u64, "statement"));
                this.child(div().px_3().py_2().text_color(colors.muted).child(text))
            })
            .children(list)
            .context_menu(|menu, _, _| menu.menu("Copy", Box::new(Copy)))
    }
}

/// How many rows are shown, if a filter hides some, and how many are loaded.
fn seen(grid: &Entity<Grid>, cx: &App) -> (Option<u64>, u64) {
    let grid = grid.read(cx);
    let rows = grid.rows(cx) as u64;
    if grid.is_filtered(cx) { (Some(rows), grid.result().len()) } else { (None, rows) }
}

impl Outcome {
    /// Whether the messages say more than the results do.
    fn has_messages(&self) -> bool {
        self.news || self.statements > 1 || !self.has_rows()
    }
}

fn free(page: &Page, unless_pinned: bool, cx: &mut App) {
    let result = page.grid.read(cx).handle();
    Backend::send(cx, Command::CloseResult { result, unless_pinned }, |_, _| {});
}

fn tell(this: &WeakEntity<ResultsPane>, text: String, cx: &mut App) {
    let _ = this.update(cx, |_, cx| cx.emit(ResultsEvent::Tell(text.into())));
}

impl Render for ResultsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *cx.colors();
        let content = match (self.grid().cloned(), self.outcome()) {
            (Some(grid), _) if self.value.is_none() => grid.into_any_element(),
            (Some(grid), _) => h_resizable("value-halves")
                .with_state(&self.halves)
                .child(resizable_panel().child(grid))
                .child(
                    resizable_panel()
                        .size(self.value_width)
                        .size_range(px(160.)..px(2000.))
                        .children(self.value.clone()),
                )
                .into_any_element(),
            (None, Some(Outcome { plan: Some(plan), .. })) => plan.clone().into_any_element(),
            (None, Some(outcome)) if !outcome.messages.is_empty() => {
                self.message_list(outcome, cx).into_any_element()
            }
            _ if self.slot().is_some_and(|slot| slot.running.is_some()) => {
                empty_state("Running…", vec![], cx).into_any_element()
            }
            _ => empty_state("Results appear here. Run a statement with ⌘↩.", vec![], cx)
                .into_any_element(),
        };
        div()
            .id("results-pane")
            .key_context("ResultsPane")
            // With a grid, that is where Tab stops.
            .track_focus(
                &self.focus.clone().tab_stop(self.grid().is_none() && self.plan().is_none()),
            )
            .size_full()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(if self.focus.is_focused(window) { colors.accent } else { colors.line })
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(CopyFormat::Tabs, cx)))
            .on_action(cx.listener(|_, _: &SelectAll, _, _| {}))
            .on_action(cx.listener(|this, _: &Find, window, cx| this.find(window, cx)))
            .on_action(cx.listener(|this, _: &LeaveSearch, window, cx| {
                this.close_search(window, cx);
            }))
            .child(self.bar(cx))
            .children(self.caption_bar(cx))
            .children(self.search().cloned())
            .child(div().flex_1().min_h_0().child(content))
    }
}
