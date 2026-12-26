//! Running statements: one session for each tab, and one gate for all of them.

use std::{
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use raptor_catalog::ServerSettings;
use raptor_db::{
    DbError, Engine, ErrorKind, Limits, PlanGuard, ResultPart, RowLimitUse, RunId, RunSummary,
    Session, Statement, StopReason, sleep, spawn, timeout,
};
use raptor_sql::{
    Explainable, Filled, Language, Literal, NoPlan, RowLimit, Span, StatementFacts, StatementKind,
    StatementSpan, ValueHint,
};
use raptor_store::{PastEnd, PastRun, Profile};

use crate::{
    Answer, End, EventKind, JobId, NeededValue, NoKey, ProfileId, Question, Refusal, RunPart,
    ServiceError, TabId, TabSession,
    connection::Connection,
    core::Core,
    jobs::{Progress, Stop, lock, panicked},
    keys::{self, Follow, Found},
    policy::{self, Plans, Purpose},
    results::Made,
};

/// Groups of rows that may wait to be stored.
const WAITING_GROUPS: usize = 4;
/// How long a session may take to end by itself.
const GOODBYE: Duration = Duration::from_secs(1);
/// How much more all results may take each time the user agrees.
const MORE_MEMORY: u64 = 512 * 1024 * 1024;
/// After this much rest, a session proves that it works before it is used.
const REST: Duration = Duration::from_secs(5);
/// Between two attempts to stop a statement that has just begun.
const AGAIN: Duration = Duration::from_millis(50);

/// What `Command::Run` and `Command::Explain` ask for.
pub(crate) struct Run {
    pub tab: TabId,
    pub profile: ProfileId,
    pub current_schema: Option<String>,
    pub text: String,
    pub part: RunPart,
    pub values: Vec<(String, Literal)>,
    pub approved: Vec<String>,
    pub limits: Limits,
    pub purpose: Purpose,
    /// The text is still to be made, from a key that the user follows.
    pub follow: Option<Follow>,
}

/// A statement that is to run.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Planned {
    /// Where it is in the document.
    pub span: Span,
    /// Where the next one starts.
    end: usize,
    /// What the text with its values can do. Of the statement itself, without an
    /// `EXPLAIN` in front, if its plan is wanted.
    pub facts: StatementFacts,
    /// The text with its values, if it has any.
    filled: Option<Filled>,
    /// The names and places of its placeholders.
    waits: Vec<(String, Span)>,
    /// The statement after it asks how many rows it has changed, whether that runs
    /// now or later.
    counted: bool,
    /// How the text with its values can be explained, if that is wanted.
    pub explainable: Option<Result<Explainable, NoPlan>>,
}

impl Planned {
    /// What is sent to the server.
    pub fn text<'a>(&'a self, document: &'a str) -> &'a str {
        self.filled.as_ref().map_or(&document[self.span.range()], |filled| &filled.text)
    }
}

/// The statement that people mean with the cursor at a place, if there is one.
pub fn statement_at(
    text: &str,
    statements: &[StatementSpan],
    cursor: usize,
) -> Option<StatementSpan> {
    let same_line = |from: usize| text.get(from..cursor).is_some_and(|t| !t.contains('\n'));
    // The statement before counts while the cursor is still on its last line.
    let before = statements.iter().rfind(|s| s.extent.end <= cursor);
    let around = statements.iter().find(|s| s.extent.start <= cursor && cursor < s.extent.end);
    let starts = around.is_some_and(|s| s.text.start <= cursor);
    let chosen = match before {
        Some(last) if !starts && same_line(last.extent.end) => Some(last),
        // Without a delimiter the last one goes on to the end.
        Some(last) if around.is_none() && last.text.end == last.extent.end => Some(last),
        _ => around,
    };
    chosen.copied()
}

/// Finds what to run, and puts the values in. `hint` says what fits a place in a
/// statement.
pub(crate) fn plan(
    language: &dyn Language,
    text: &str,
    part: RunPart,
    values: &[(String, Literal)],
    hint: &dyn Fn(&str, Span) -> ValueHint,
    purpose: Purpose,
) -> Result<Vec<Planned>, Refusal> {
    let (offset, inside) = match part {
        RunPart::Selection(span) => (span.start, text.get(span.range()).unwrap_or_default()),
        _ => (0, text),
    };
    let mut found = language.split(inside);
    if let RunPart::At(cursor) = part {
        found = statement_at(text, &found, cursor).into_iter().collect();
    }
    let mut needed = Vec::<NeededValue>::new();
    let mut marks = 0;
    let mut waiting = Vec::with_capacity(found.len());
    for statement in &found {
        let piece = &inside[statement.text.range()];
        let start = statement.text.start + offset;
        let mut waits = Vec::new();
        for place in language.placeholders(piece) {
            // Each `?` is another value.
            let name = if place.name == "?" {
                marks += 1;
                format!("?{marks}")
            } else {
                place.name
            };
            let span = Span::new(start + place.span.start, start + place.span.end);
            let known = needed.iter().position(|value| value.name == name);
            let at = known.unwrap_or_else(|| {
                let (name, places) = (name.clone(), Vec::new());
                needed.push(NeededValue { name, places, hint: ValueHint::default() });
                needed.len() - 1
            });
            needed[at].places.push(span);
            waits.push((name, span));
        }
        waiting.push(waits);
    }
    let value = |name: &str| values.iter().find(|(given, _)| given == name).map(|(_, v)| v);
    // A `?` too many means that the values were given for other places.
    let more = value(&format!("?{}", marks + 1)).is_some();
    if !needed.is_empty() && (more || needed.iter().any(|n| value(&n.name).is_none())) {
        for (statement, waits) in found.iter().zip(&waiting) {
            let start = statement.text.start + offset;
            for (name, span) in waits {
                let place = Span::new(span.start - start, span.end - start);
                // The first place where something is known.
                if let Some(value) = needed.iter_mut().find(|value| value.name == *name)
                    && value.hint == ValueHint::default()
                {
                    value.hint = hint(&inside[statement.text.range()], place);
                }
            }
        }
        return Err(Refusal::NeedsValues { values: needed });
    }
    let planned = found.into_iter().zip(waiting).map(|(statement, waits)| {
        let piece = &inside[statement.text.range()];
        let given: Vec<_> = waits.iter().filter_map(|(name, _)| value(name).cloned()).collect();
        let filled = match waits.is_empty() {
            true => None,
            false => Some(language.fill(piece, &given).map_err(|(number, problem)| {
                Refusal::BadValue { name: waits[number].0.clone(), problem }
            })?),
        };
        let text = filled.as_ref().map_or(piece, |filled| &filled.text);
        let explainable = (purpose != Purpose::Run).then(|| language.explainable(text));
        Ok(Planned {
            span: Span::new(statement.text.start + offset, statement.text.end + offset),
            end: statement.extent.end + offset,
            facts: match &explainable {
                Some(Ok(found)) => found.facts,
                _ => language.inspect(text),
            },
            filled,
            waits,
            counted: false,
            explainable,
        })
    });
    let mut planned = planned.collect::<Result<Vec<Planned>, Refusal>>()?;
    let asks: Vec<_> = planned.iter().skip(1).map(|next| next.facts.asks_row_count).collect();
    // The user may run the one after the last by itself.
    let rest = planned.last().and_then(|last| text.get(last.end..)).unwrap_or_default();
    let next = language.split(rest).first().map(|next| language.inspect(&rest[next.text.range()]));
    let asks = asks.into_iter().chain([next.is_some_and(|next| next.asks_row_count)]);
    planned.iter_mut().zip(asks).for_each(|(planned, asks)| planned.counted = asks);
    Ok(planned)
}

/// A tab that has run something.
#[derive(Default)]
pub(crate) struct Tab {
    /// Locked while something runs.
    session: Arc<async_lock::Mutex<State>>,
    /// What front ends know, and the job that runs.
    seen: Mutex<Seen>,
    /// Drops the session, whatever it does.
    abort: Stop,
}

impl Tab {
    /// Whether its session on a profile has a transaction open.
    pub fn in_transaction(&self, profile: &ProfileId) -> bool {
        let seen = lock(&self.seen);
        seen.profile.as_ref() == Some(profile) && seen.state.in_transaction
    }

    /// Drops the session at once, for the end of the app.
    pub fn abort(&self) {
        self.abort.set();
    }
}

#[derive(Default)]
struct Seen {
    profile: Option<ProfileId>,
    state: TabSession,
    job: Option<JobId>,
}

#[derive(Default)]
struct State {
    open: Option<Open>,
    /// What the last session held when its connection was lost.
    lost: Option<Lost>,
}

struct Lost {
    profile: ProfileId,
    transaction: bool,
    kept: bool,
}

struct Open {
    session: Box<dyn Session>,
    connection: Arc<Connection>,
    /// Names this session.
    number: u64,
    language: Arc<dyn Language>,
    settings: ServerSettings,
    schema: Option<String>,
    /// It may hold something that a new session would lack.
    keeps_state: bool,
    used: Instant,
}

impl Core {
    /// Starts a run whose statements the gate has let through.
    pub fn run(
        self: &Arc<Self>,
        job: JobId,
        stop: Stop,
        run: Run,
    ) -> Result<Progress, ServiceError> {
        let connection = self.connection_for(job, &run.profile)?;
        let tab = lock(&self.tabs).entry(run.tab).or_default().clone();
        let state = tab.session.try_lock_arc().ok_or(ServiceError::Busy)?;
        lock(&tab.seen).job = Some(job);
        let core = self.clone();
        let work = spawn(async move {
            let mut work = Work { core, job, stop, tab, run, connection, state };
            let result = work.perform().await;
            work.settle();
            result
        });
        let core = self.clone();
        spawn(async move {
            let result = work.await.unwrap_or_else(|_| Err(panicked()));
            core.jobs.end(job, result);
        });
        Ok(Progress::HandedOver)
    }

    /// Ends a tab's session. If something runs, it gets a moment to stop.
    pub fn close_session(self: &Arc<Self>, id: TabId) -> impl Future<Output = ()> + Send + 'static {
        let (core, tab) = (self.clone(), lock(&self.tabs).remove(&id));
        async move {
            let Some(tab) = tab else { return };
            if let Some(job) = lock(&tab.seen).job {
                core.jobs.cancel(job);
            }
            let state = timeout(GOODBYE, tab.session.lock()).await;
            tab.abort.set();
            let mut state = match state {
                Some(state) => state,
                None => tab.session.lock().await,
            };
            if let Some(open) = state.open.take() {
                let _ = timeout(GOODBYE, open.session.close()).await;
            }
            core.show(&tab, id, TabSession::default());
        }
    }

    /// Ends the sessions of every tab that uses a profile.
    pub async fn close_sessions_of(self: &Arc<Self>, profile: &ProfileId) {
        let uses = |tab: &Tab| lock(&tab.seen).profile.as_ref() == Some(profile);
        let tabs =
            lock(&self.tabs).iter().filter(|(_, tab)| uses(tab)).map(|(id, _)| *id).collect();
        let tabs: Vec<TabId> = tabs;
        let closing: Vec<_> = tabs.into_iter().map(|id| spawn(self.close_session(id))).collect();
        for closed in closing {
            let _ = closed.await;
        }
    }

    /// Tells front ends about a session if it has changed.
    fn show(&self, tab: &Tab, id: TabId, state: TabSession) {
        let mut seen = lock(&tab.seen);
        let Some(profile) = seen.profile.clone().filter(|_| seen.state != state) else { return };
        seen.state = state.clone();
        // It belongs to no job that a front end knows, if the session closes.
        let job = seen.job.unwrap_or(JobId(0));
        self.jobs.emit(job, EventKind::SessionChanged { tab: id, profile, state });
    }

    /// Closes a session that has not been used for a while and holds nothing.
    fn close_when_idle(self: &Arc<Self>, tab: &Arc<Tab>, id: TabId, after: Duration) {
        let (core, tab) = (Arc::downgrade(self), Arc::downgrade(tab));
        let still_there = |weak: &Weak<Tab>| weak.upgrade();
        spawn(async move {
            sleep(after).await;
            let (Some(core), Some(tab)) = (core.upgrade(), still_there(&tab)) else { return };
            // If something runs, that run starts another wait.
            let Some(mut state) = tab.session.try_lock() else { return };
            let idle = state.open.take_if(|open| {
                open.used.elapsed() >= after && !open.keeps_state && !open.session.in_transaction()
            });
            if let Some(open) = idle {
                let _ = timeout(GOODBYE, open.session.close()).await;
                core.show(&tab, id, TabSession::default());
            }
        });
    }
}

/// What a statement has returned.
#[derive(Clone, Copy)]
struct Returned {
    rows: u64,
    /// The size of the values.
    bytes: u64,
    /// From sending the statement to the first result.
    first: Duration,
}

struct Work {
    core: Arc<Core>,
    job: JobId,
    stop: Stop,
    tab: Arc<Tab>,
    run: Run,
    connection: Arc<Connection>,
    state: async_lock::MutexGuardArc<State>,
}

impl Work {
    async fn perform(&mut self) -> Result<Option<RunSummary>, ServiceError> {
        if let Some(follow) = &self.run.follow {
            self.is_same_place(&follow.result.made)?;
        }
        self.prepare().await?;
        if let Some(follow) = self.run.follow.take() {
            return self.follow_key(&follow).await;
        }
        let mut language = self.open()?.language.clone();
        // This session may read SQL in another way than the schema's settings
        // say, so everything is looked at again.
        let mut planned = self.plan(&*language, self.run.part)?;
        let mut last = RunSummary::default();
        let mut at = 0;
        while let Some(next) = planned.get(at).cloned() {
            if self.stop.is_set() {
                return Err(ServiceError::Cancelled);
            }
            self.switch_schema().await?;
            last = self.statement(&next, false).await?;
            at += 1;
            let now = self.open()?.language.clone();
            if !Arc::ptr_eq(&now, &language) && at < planned.len() {
                let waits = |planned: &[Planned]| {
                    planned.iter().flat_map(|p| p.waits.clone()).collect::<Vec<_>>()
                };
                let before = waits(&planned[at..]);
                planned = match self.plan(&*now, self.run.part) {
                    Err(ServiceError::Refused(Refusal::NeedsValues { .. })) => {
                        return Err(ServiceError::MeaningChanged);
                    }
                    planned => planned?,
                };
                // It must go on exactly where this one has ended.
                at = planned.iter().take_while(|p| p.end <= next.end).count();
                // A value belongs to the place that the user saw.
                if at == 0 || planned[at - 1].end != next.end || waits(&planned[at..]) != before {
                    return Err(ServiceError::MeaningChanged);
                }
            }
            language = now;
        }
        Ok(Some(last))
    }

    /// Fails if the tab, or its profile, has moved to another server since a result
    /// was read. Ends no session for that.
    fn is_same_place(&self, made: &Made) -> Result<(), NoKey> {
        let elsewhere = |open: &Open| open.connection.id != made.profile;
        if self.state.open.as_ref().is_some_and(elsewhere)
            || !keys::same_place(&self.connection.profile, &made.place)
        {
            return Err(NoKey::OtherConnection);
        }
        Ok(())
    }

    /// Reads what a key leads to, once it is known which one. The user has not
    /// written this statement, so it must not end their transaction.
    async fn follow_key(&mut self, follow: &Follow) -> Result<Option<RunSummary>, ServiceError> {
        let transaction = self.open()?.session.in_transaction();
        self.open()?.session.shield().await.map_err(ServiceError::Database)?;
        let result = self.follow_shielded(follow).await;
        if let Some(open) = &mut self.state.open
            && let Err(error) = open.session.unshield(result.is_err()).await
        {
            self.lose(transaction);
            return Err(ServiceError::Database(error));
        }
        result
    }

    async fn follow_shielded(
        &mut self,
        follow: &Follow,
    ) -> Result<Option<RunSummary>, ServiceError> {
        self.run.text = match self.find_key(follow).await? {
            Found::One(text) => text,
            Found::Several(keys) => {
                self.core.jobs.emit(self.job, EventKind::Keys(keys));
                return Ok(None);
            }
        };
        if self.stop.is_set() {
            return Err(ServiceError::Cancelled);
        }
        // The gate judges it like any other.
        let language = self.open()?.language.clone();
        let planned = self.plan(&*language, RunPart::All)?;
        match &planned[..] {
            [one] if one.facts.kind == StatementKind::Read => {
                let one = one.clone();
                self.statement(&one, true).await.map(Some)
            }
            _ => Err(ServiceError::Internal("The query for a key is not a single read.".into())),
        }
    }

    /// Finds the key that the user follows, and makes the query for it.
    async fn find_key(&mut self, follow: &Follow) -> Result<Found, ServiceError> {
        let (core, job, stop, tab) =
            (self.core.clone(), self.job, self.stop.clone(), self.tab.clone());
        let made = &follow.result.made;
        let open = self.open()?;
        if made.kept && open.number != made.session {
            return Err(NoKey::OtherSession.into());
        }
        let (transaction, language) = (open.session.in_transaction(), open.language.clone());
        let work = follow.find(&core, job, &stop, &mut *open.session, &*language);
        // Not stopped halfway: the session has to be able to go on.
        let found = tab.abort.or(work).await?;
        if let Err(ServiceError::Database(error)) = &found
            && error.kind == ErrorKind::ConnectionLost
        {
            self.lose(transaction);
        }
        found
    }

    fn open(&mut self) -> Result<&mut Open, ServiceError> {
        self.state.open.as_mut().ok_or(ServiceError::NotConnected)
    }

    /// Finds the statements and asks the gate.
    fn plan(&self, language: &dyn Language, part: RunPart) -> Result<Vec<Planned>, ServiceError> {
        let profile = &self.run.profile;
        let open = self.state.open.as_ref();
        let schema = open.and_then(|open| open.schema.as_deref());
        let hint = |statement: &str, place| {
            self.core.value_hint(language, profile, schema, statement, place)
        };
        let Run { text, values, approved, purpose, .. } = &self.run;
        let planned =
            plan(language, text, part, values, &hint, *purpose).map_err(ServiceError::Refused)?;
        let read_only = self.core.is_read_only(&self.run.profile)
            || open.is_some_and(|open| open.connection.profile.read_only);
        let checked = if *purpose == Purpose::Run {
            policy::check_statements(text, &planned, read_only, approved)
        } else {
            let known = self.connection.kind.engine.capabilities();
            let plans = Plans {
                explains: known.explain,
                guards_every: known.guards_every_plan,
                in_transaction: open.is_some_and(|open| open.session.in_transaction()),
            };
            let measured = *purpose == Purpose::Measure;
            policy::check_plan(text, &planned, read_only, plans, measured, approved)
        };
        checked.map_err(ServiceError::Refused)?;
        if planned.is_empty() { Err(ServiceError::NothingToRun) } else { Ok(planned) }
    }

    /// Makes sure that the session works and is where it should be.
    async fn prepare(&mut self) -> Result<(), ServiceError> {
        let other = |open: &Open| open.connection.id != self.run.profile;
        if self.state.open.as_ref().is_some_and(other) {
            let open = self.state.open.take_if(|open| !open.session.in_transaction());
            let open = open.ok_or(ServiceError::Refused(Refusal::OpenTransaction))?;
            let _ = timeout(GOODBYE, open.session.close()).await;
        }
        self.state.lost.take_if(|lost| lost.profile != self.run.profile);
        lock(&self.tab.seen).profile = Some(self.run.profile.clone());
        if self.state.open.as_ref().is_some_and(|open| open.used.elapsed() > REST) {
            let transaction = self.open()?.session.in_transaction();
            let (stop, tab) = (self.stop.clone(), self.tab.clone());
            let ping = self.open()?.session.ping();
            let answer = tab.abort.or(stop.or(ping)).await;
            match answer {
                Ok(Ok(Ok(()))) => {}
                Ok(Ok(Err(_))) => self.lose(transaction),
                _ => {
                    // Half a question may be on its way.
                    self.lose(transaction);
                    return Err(ServiceError::Cancelled);
                }
            }
        }
        if self.state.open.is_none() {
            self.connect().await?;
        }
        self.switch_schema().await?;
        self.show();
        Ok(())
    }

    /// Goes to the schema that the user has picked for the tab, once. In a failed
    /// transaction the server refuses that, so it waits until the user has ended it.
    async fn switch_schema(&mut self) -> Result<(), ServiceError> {
        if self.open()?.session.transaction_failed() {
            return Ok(());
        }
        let wanted = self.run.current_schema.take();
        let open = self.open()?;
        if let Some(schema) = wanted.filter(|schema| open.schema.as_ref() != Some(schema)) {
            let transaction = open.session.in_transaction();
            match open.session.use_schema(&schema).await {
                Ok(()) => open.schema = Some(schema),
                Err(error) => {
                    if error.kind == ErrorKind::ConnectionLost {
                        self.lose(transaction);
                    }
                    return Err(ServiceError::Database(error));
                }
            }
        }
        Ok(())
    }

    async fn connect(&mut self) -> Result<(), ServiceError> {
        let mut profile = Profile::clone(&self.connection.profile);
        // The saved switch may have been turned on since.
        profile.read_only |= self.core.is_read_only(&self.run.profile);
        if let Some(schema) = &self.run.current_schema {
            profile.default_schema = Some(schema.clone());
        }
        let opening = self.core.open(&self.connection, &profile, self.job, &self.stop);
        let session = self.tab.abort.or(opening).await??;
        let settings = session.server().settings.clone();
        self.state.open = Some(Open {
            session,
            number: self.core.next_run(),
            connection: self.connection.clone(),
            language: self.connection.language(&settings),
            settings,
            schema: profile.default_schema.filter(|schema| !schema.is_empty()),
            keeps_state: false,
            used: Instant::now(),
        });
        if let Some(lost) = self.state.lost.take() {
            self.show();
            if lost.transaction || lost.kept {
                return Err(ServiceError::SessionLost { transaction: lost.transaction });
            }
            self.core.jobs.emit(self.job, EventKind::Reconnected { tab: self.run.tab });
        }
        Ok(())
    }

    /// Notes what a lost connection takes with it, for the next run (CON-9).
    fn lose(&mut self, transaction: bool) {
        if let Some(open) = self.state.open.take() {
            let kept = open.keeps_state;
            let profile = open.connection.id.clone();
            self.state.lost = Some(Lost { profile, transaction, kept });
        }
        self.show();
    }

    fn show(&self) {
        let state = self.state.open.as_ref().map_or_else(TabSession::default, |open| TabSession {
            open: true,
            in_transaction: open.session.in_transaction(),
            current_schema: open.schema.clone(),
        });
        self.core.show(&self.tab, self.run.tab, state);
    }

    /// What to send for a statement, whose text with its values is `own`.
    fn sending(&mut self, planned: &Planned, own: &str) -> Result<Sending, ServiceError> {
        let purpose = self.run.purpose;
        let open = self.open()?;
        let limit = |text: &str| open.language.inspect(text).row_limit;
        if purpose == Purpose::Run {
            let row_limit = planned.facts.row_limit;
            let (text, counted) = (own.into(), planned.counted);
            return Ok(Sending { text, before: (0, 0), row_limit, guard: None, counted });
        }
        let no_plan = |why| ServiceError::Refused(Refusal::NoPlan { why, span: planned.span });
        // The gate has let it through, so this is there.
        let Some(Ok(found)) = &planned.explainable else { return Err(no_plan(NoPlan::Unclear)) };
        let engine = &open.connection.kind.engine;
        let statement = &own[found.start..];
        let text = engine.explain(statement, purpose == Purpose::Measure, found.generic);
        let text = text.ok_or_else(|| no_plan(NoPlan::NotSupported))?;
        let guard = (purpose == Purpose::Explain).then(|| PlanGuard {
            reads: found.facts.kind == StatementKind::Read,
            functions: found.may_run,
            names: found.names.clone(),
        });
        let before = (text.len() - statement.len(), found.start);
        Ok(Sending { row_limit: limit(&text), text, before, guard, counted: false })
    }

    /// Runs one statement, and follows what it changes.
    /// `ours` is a text that front ends have not seen.
    async fn statement(
        &mut self,
        planned: &Planned,
        ours: bool,
    ) -> Result<RunSummary, ServiceError> {
        let Planned { span, mut facts, .. } = *planned;
        let own = planned.text(&self.run.text).to_owned();
        let filled = (ours || planned.filled.is_some()).then(|| own.clone());
        let sending = self.sending(planned, &own)?;
        let plans_only = self.run.purpose == Purpose::Explain;
        if plans_only {
            // Nothing of what it does happens.
            facts = StatementFacts { kind: StatementKind::Read, ..StatementFacts::default() };
        }
        self.core.jobs.emit(self.job, EventKind::StatementStarted { span, filled });
        let transaction = self.open()?.session.in_transaction();
        let schema = self.open()?.schema.clone();
        let (at, clock) = (SystemTime::now(), Instant::now());
        let (text, before) = (sending.text.clone(), sending.before);
        let result = self.send(span, sending).await;
        if !facts.holds_password && !plans_only {
            let returned = result.as_ref().ok().and_then(|(_, returned)| *returned);
            // The time that the messages show, too.
            let took = match &result {
                Ok((Ok(summary), _)) => summary.elapsed,
                _ => clock.elapsed(),
            };
            let end = match &result {
                Ok((Ok(_), Some(returned))) => PastEnd::Rows(returned.rows),
                Ok((Ok(summary), None)) => PastEnd::Changed(summary.affected_rows),
                Ok((Err(error), _)) if error.kind != ErrorKind::Cancelled => {
                    PastEnd::Failed(error.code.clone())
                }
                _ => PastEnd::Cancelled,
            };
            self.remember(&text, schema, at, took, returned, end);
        }
        let result = result.map(|(result, _)| result);
        let open = self.open()?;
        open.used = Instant::now();
        open.keeps_state |= facts.keeps_state;
        let summary = match result {
            Ok(Ok(summary)) => summary,
            Ok(Err(mut error)) => {
                if error.kind == ErrorKind::ConnectionLost {
                    self.lose(transaction);
                } else {
                    self.show();
                }
                // An `EXPLAIN` of ours is not in the user's text.
                let position = error.position.and_then(|position| {
                    let (ours, theirs) = before;
                    Some(position.checked_sub(ours)? + theirs)
                });
                error.position = position.map(|position| {
                    let filled = planned.filled.as_ref();
                    span.start + filled.map_or(position, |filled| filled.original(position))
                });
                let cancelled = error.kind == ErrorKind::Cancelled;
                let database = ServiceError::Database(error);
                return Err(if cancelled { ServiceError::Cancelled } else { database });
            }
            // The tab closes.
            Err(error) => {
                self.state.open = None;
                return Err(error);
            }
        };
        let event = EventKind::StatementFinished { span, summary: summary.clone() };
        self.core.jobs.emit(self.job, event);
        if facts.kind == StatementKind::Ddl {
            let schema = self.open()?.schema.clone();
            self.core.refresh_changed(&self.run.profile, schema, &own);
        }
        if facts.changes_context {
            self.follow().await?;
        }
        self.show();
        Ok(summary)
    }

    /// Adds a statement to the history. That it cannot be written is no reason to
    /// fail, and nothing waits for it.
    fn remember(
        &self,
        statement: &str,
        schema: Option<String>,
        at: SystemTime,
        took: Duration,
        returned: Option<Returned>,
        end: PastEnd,
    ) {
        // Nothing of a profile that is not saved is written anywhere.
        if self.core.files.is_none() || lock(&self.core.unsaved).contains_key(&self.run.profile) {
            return;
        }
        let milliseconds = |time: Duration| u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
        let run = PastRun {
            at: milliseconds(at.duration_since(UNIX_EPOCH).unwrap_or_default()),
            profile: self.run.profile.0.clone(),
            profile_name: self.connection.profile.name.clone(),
            schema,
            statement: statement.to_owned(),
            end,
            took: milliseconds(took),
            first: returned.map(|returned| milliseconds(returned.first.min(took))),
            bytes: returned.map(|returned| returned.bytes),
        };
        let core = self.core.clone();
        self.core.history.spawn(move || {
            if let Some(files) = &core.files
                && files.history.add(&run).is_err()
            {
                files.log.write("history not written", &[]);
            }
        });
    }

    /// Reads the default schema and the settings again.
    async fn follow(&mut self) -> Result<(), ServiceError> {
        let connection = self.connection.clone();
        let open = self.open()?;
        let transaction = open.session.in_transaction();
        match open.session.context().await {
            Ok(context) => {
                open.schema = context.current_schema;
                if open.settings != context.settings {
                    open.language = connection.language(&context.settings);
                    open.settings = context.settings;
                }
                Ok(())
            }
            Err(error) => {
                // Without it, the gate could not trust itself. The statement has
                // run, so only what follows fails.
                self.lose(transaction);
                Err(ServiceError::Database(error))
            }
        }
    }

    /// Sends a statement and stores what it returns, or passes its plan on. Also
    /// says what came back, if there was a result. Fails if the tab closes.
    async fn send(
        &mut self,
        span: Span,
        sending: Sending,
    ) -> Result<(Result<RunSummary, DbError>, Option<Returned>), ServiceError> {
        let run = RunId(self.core.next_run());
        let statement = Statement {
            run,
            text: sending.text,
            row_limit: match sending.row_limit {
                RowLimit::Applies => RowLimitUse::Cut,
                RowLimit::Own => RowLimitUse::Ignore,
                RowLimit::Harmful => RowLimitUse::Lift,
            },
            counted: sending.counted,
        };
        let (sender, parts) = async_channel::bounded(WAITING_GROUPS);
        let (core, job) = (self.core.clone(), self.job);
        let storing = if self.run.purpose == Purpose::Run {
            let (tab, profile) = (self.run.tab, self.run.profile.clone());
            let open = self.open()?;
            let made = Made {
                tab,
                profile,
                place: Arc::new(open.connection.profile.clone()),
                session: open.number,
                kept: open.keeps_state,
                language: open.language.clone(),
                schema: open.schema.clone(),
                statement: statement.text.as_str().into(),
            };
            spawn(store(core, job, self.stop.clone(), made, parts))
        } else {
            let engine = self.open()?.connection.kind.engine.clone();
            spawn(show_plan(core, job, span, engine, parts))
        };
        let ended = Stop::default();
        let (limits, abort) = (self.run.limits, self.tab.clone());
        let (core, job, stop, over) =
            (self.core.clone(), self.job, self.stop.clone(), ended.clone());
        let session = &mut self.open()?.session;
        let canceller = session.canceller();
        spawn(async move {
            if over.or(stop.wait()).await.is_err() {
                return;
            }
            // The first attempt may come before the statement has begun.
            while !over.is_set() {
                if let Err(error) = canceller.cancel(run).await {
                    if over.is_set() {
                        return;
                    }
                    stop.forget_again();
                    core.jobs.emit(job, EventKind::NotStopped(error));
                    // The user may try once more, such as when the server had no
                    // connection left for the request.
                    if over.or(stop.again()).await.is_err() {
                        return;
                    }
                    continue;
                }
                let _ = over.or(sleep(AGAIN)).await;
            }
        });
        let result = async {
            match sending.guard {
                Some(guard) => session.plan(statement, guard, limits, sender).await,
                None => session.run(statement, limits, sender).await,
            }
        };
        let result = abort.abort.or(result).await;
        ended.set();
        // Everything has been sent, so this only waits for the last rows.
        let returned = storing.await.ok().flatten();
        Ok((result?, returned))
    }

    /// The last step, however the run has ended.
    fn settle(&mut self) {
        lock(&self.tab.seen).job = None;
        let minutes = self.connection.profile.idle_minutes;
        // Zero turns it off.
        if self.state.open.is_some() && minutes > 0 {
            let after = self.core.timing.minute.saturating_mul(minutes);
            self.core.close_when_idle(&self.tab, self.run.tab, after);
        }
    }
}

/// One statement on its way to the server.
struct Sending {
    text: String,
    /// How much of `text` is ours, and how much of the user's was left out for it.
    before: (usize, usize),
    row_limit: RowLimit,
    /// It asks for a plan, and nothing may be written for that.
    guard: Option<PlanGuard>,
    /// See [`Statement::counted`].
    counted: bool,
}

/// Reads the plan that the server answers. Returns what arrived, like [`store`].
async fn show_plan(
    core: Arc<Core>,
    job: JobId,
    span: Span,
    engine: Arc<dyn Engine>,
    parts: async_channel::Receiver<ResultPart>,
) -> Option<Returned> {
    let begun = Instant::now();
    let mut returned = None;
    let mut text = String::new();
    let mut ended = None;
    while let Ok(part) = parts.recv().await {
        match part {
            ResultPart::Columns(_) => {
                returned.get_or_insert(Returned { rows: 0, bytes: 0, first: begun.elapsed() });
            }
            ResultPart::Rows(rows) => {
                if let Some(returned) = &mut returned {
                    returned.rows += rows.len() as u64;
                    returned.bytes += rows.data_bytes();
                }
                for row in 0..rows.len() {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    let line = rows.value(row, 0).unwrap_or_default();
                    text.push_str(&String::from_utf8_lossy(line));
                }
            }
            ResultPart::End(why) => ended = Some(why),
            _ => {}
        }
    }
    // The start of a plan can look like a whole one.
    let plan = engine.read_plan(&text).filter(|_| ended == Some(StopReason::Complete));
    ended?;
    core.jobs.emit(job, EventKind::Explained { span, plan, text });
    returned
}

/// Stores the results of one statement as they arrive. Returns what they
/// hold together, if there are any.
async fn store(
    core: Arc<Core>,
    job: JobId,
    stop: Stop,
    made: Made,
    parts: async_channel::Receiver<ResultPart>,
) -> Option<Returned> {
    let begun = Instant::now();
    let results = &core.results;
    let mut current = None;
    let mut returned = None;
    while let Ok(part) = parts.recv().await {
        match (part, &current) {
            (ResultPart::Columns(columns), _) => {
                let (result, stored) = results.open(columns.clone(), made.clone());
                core.jobs.emit(job, EventKind::ResultStarted { result, columns });
                returned.get_or_insert(Returned { rows: 0, bytes: 0, first: begun.elapsed() });
                current = Some((result, stored));
            }
            (ResultPart::Rows(rows), Some((result, stored))) => {
                // Meanwhile the server waits, because nobody reads.
                while results.is_full() {
                    let question = Question::ResultsFull { bytes: results.memory() };
                    match core.ask(job, &stop, question).await {
                        Ok(Answer::Continue) => results.allow(MORE_MEMORY),
                        _ => {
                            stop.set();
                            break;
                        }
                    }
                }
                if stop.is_set() && results.is_full() {
                    break;
                }
                if let Some(returned) = &mut returned {
                    returned.rows += rows.len() as u64;
                    returned.bytes += rows.data_bytes();
                }
                let total = results.push(stored, rows);
                core.jobs.emit(job, EventKind::RowsStored { result: *result, total });
            }
            (ResultPart::End(why), Some((result, stored))) => {
                results.end(stored, End::Done(why));
                core.jobs
                    .emit(job, EventKind::ResultEnded { result: *result, end: End::Done(why) });
                current = None;
            }
            // Nothing else comes, and rows without columns make no sense.
            _ => {}
        }
    }
    if let Some((result, stored)) = current {
        results.end(&stored, End::Broken);
        core.jobs.emit(job, EventKind::ResultEnded { result, end: End::Broken });
    }
    returned
}

#[cfg(test)]
mod tests {
    use raptor_sql::mysql::MySql;

    use super::*;

    fn plan(text: &str, part: RunPart) -> Vec<Planned> {
        super::plan(&MySql::default(), text, part, &[], &|_, _| ValueHint::default(), Purpose::Run)
            .unwrap()
    }

    /// Runs with the cursor at `|`, and returns what would run.
    fn at_cursor(marked: &str) -> Option<String> {
        let cursor = marked.find('|').unwrap();
        let text = marked.replacen('|', "", 1);
        let planned = plan(&text, RunPart::At(cursor));
        assert!(planned.len() <= 1);
        planned.first().map(|p| text[p.span.range()].to_owned())
    }

    #[test]
    fn the_statement_at_the_cursor_is_the_one_people_mean() {
        for (text, expected) in [
            ("|SELECT 1; SELECT 2;", Some("SELECT 1")),
            ("SELECT 1|; SELECT 2;", Some("SELECT 1")),
            ("SELECT 1;| SELECT 2;", Some("SELECT 1")),
            ("SELECT 1; |SELECT 2;", Some("SELECT 2")),
            ("SELECT 1;|SELECT 2;", Some("SELECT 2")),
            ("SELECT 1; SELECT 2;|", Some("SELECT 2")),
            ("SELECT 1; SELECT 2;  |", Some("SELECT 2")),
            ("SELECT 1; -- one|\nSELECT 2;", Some("SELECT 1")),
            ("SELECT 1;\n|SELECT 2;", Some("SELECT 2")),
            ("SELECT 1;\n\n|\n\nSELECT 2;", Some("SELECT 2")),
            ("SELECT 1;\n-- tw|o\nSELECT 2;", Some("SELECT 2")),
            ("SELECT 1;\nSELECT 2|\n", Some("SELECT 2")),
            // The last one has no delimiter, so it is still being written.
            ("SELECT 1;\nSELECT 2\n\n|", Some("SELECT 2")),
            // Far from a finished one, nothing runs by surprise.
            ("DELETE FROM t;\n\n|", None),
            ("SELECT ';|', 1; SELECT 2", Some("SELECT ';', 1")),
            ("|", None),
            ("-- not|hing", None),
        ] {
            assert_eq!(at_cursor(text).as_deref(), expected, "{text:?}");
        }
    }

    #[test]
    fn a_selection_runs_exactly_as_it_is() {
        let text = "SELECT 1; SELECT é, 2 FROM t; SELECT 3";
        let run = |from: &str, to: &str| {
            let span = Span::new(text.find(from).unwrap(), text.find(to).unwrap() + to.len());
            let planned = plan(text, RunPart::Selection(span));
            planned.iter().map(|p| &text[p.span.range()]).collect::<Vec<_>>()
        };
        assert_eq!(run("SELECT é", "2"), ["SELECT é, 2"]);
        assert_eq!(run("SELECT 1", "FROM t"), ["SELECT 1", "SELECT é, 2 FROM t"]);
        assert_eq!(run("; SELECT é", ";"), [""; 0]);
        // Half a letter, or beyond the end.
        for span in [Span::new(18, 19), Span::new(0, 999)] {
            assert_eq!(plan(text, RunPart::Selection(span)), []);
        }
    }
}
