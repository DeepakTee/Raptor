//! What the window does about running statements: it sends them, and asks the
//! user what only they can decide.

use std::{cell::Cell, rc::Rc};

use raptor_app::{
    CopyFormat, DbError, ErrorKind, KeyOffer, Limits, NeededValue, NoKey, Refusal, RunPart,
    ServiceError, Span, TabId, TabSession,
};

use super::*;
use crate::{
    connections::ConnectionsEvent,
    results::{Follow, ResultsEvent, Sent, Wants, counted, grouped, start_of},
    status::Link,
    values::{ValuesEvent, ValuesForm},
};

/// The limits to choose from.
const ROW_LIMITS: [u64; 5] = [100, 500, 1000, 10_000, 100_000];

/// The formats to copy and export in, and whether they begin with the columns' names.
const FORMATS: [(&str, CopyFormat, bool); 7] = [
    ("CSV with column names", CopyFormat::Csv, true),
    ("CSV without column names", CopyFormat::Csv, false),
    ("TSV with column names", CopyFormat::Tabs, true),
    ("TSV without column names", CopyFormat::Tabs, false),
    ("JSON", CopyFormat::Json, true),
    ("Markdown table", CopyFormat::Markdown, true),
    ("INSERT statements", CopyFormat::Insert, true),
];

type Then = Rc<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

impl Workspace {
    pub(super) fn watch_runs(
        results: &Entity<ResultsPane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        vec![
            cx.observe(results, |this, _, cx| this.show_run(cx)),
            cx.subscribe_in(results, window, |this, _, event, window, cx| match event {
                ResultsEvent::Tell(text) => this.tell(text.clone(), cx),
                ResultsEvent::Send(sent) => {
                    // The app knows only what the tab has run, not what it will use.
                    if this.front_profile(cx).as_ref() != Some(&sent.profile) {
                        return this.tell(NoKey::OtherConnection.to_string(), cx);
                    }
                    this.send_run(Sent::clone(sent), window, cx);
                }
                ResultsEvent::Open { text, profile, schema } => {
                    this.open_on(text.to_string(), profile, schema.clone(), window, cx);
                }
                ResultsEvent::Show { at, version } => {
                    this.focus_editor(window, cx);
                    let Some(editor) = this.editor(cx) else { return };
                    editor.update(cx, |editor, cx| {
                        if editor.version() == *version {
                            editor.select(*at..*at, cx);
                        }
                    });
                }
            }),
            cx.subscribe_in(
                &Backend::of(cx),
                window,
                |this, _, event: &raptor_app::Event, _, cx| {
                    if let EventKind::SessionChanged { tab, profile, state } = &event.kind {
                        this.session_changed(*tab, profile, state, cx);
                    }
                },
            ),
        ]
    }

    /// The results.
    pub fn results(&self) -> &Entity<ResultsPane> {
        &self.results
    }

    /// Shows in the status bar what the tab in front does.
    pub(super) fn show_run(&mut self, cx: &mut Context<Self>) {
        let front = self.tabs.read(cx).active();
        self.status.transaction = front.is_some_and(|tab| tab.transaction);
        self.status.result = self.results.read(cx).sentence(cx);
        cx.notify();
    }

    /// Another tab may be in front.
    pub(super) fn show_results(&mut self, cx: &mut Context<Self>) {
        let front = self.tabs.read(cx).active().map(|tab| tab.id);
        self.results.update(cx, |results, cx| results.show(front, cx));
        self.show_run(cx);
    }

    pub(super) fn tab_closed(&mut self, tab: TabId, cx: &mut Context<Self>) {
        self.results.update(cx, |results, cx| results.forget(tab, cx));
        self.sessions.remove(&tab);
        self.values.remove(&tab);
        self.visits.remove(&tab);
        Backend::send(cx, Command::CloseSession { tab }, |_, _| {});
    }

    fn session_changed(
        &mut self,
        tab: TabId,
        profile: &ProfileId,
        state: &TabSession,
        cx: &mut Context<Self>,
    ) {
        let tabs = self.tabs.read(cx);
        let Some(known) = tabs.all().get(tab) else { return };
        let same = known.profile.as_ref() == Some(profile);
        let chosen = known.schema.clone();
        let old = self.sessions.insert(tab, state.clone()).unwrap_or_default();
        let visits =
            self.visits.get(&tab).is_some_and(|to| state.current_schema.as_ref() == Some(to));
        self.tabs.update(cx, |tabs, cx| {
            tabs.set_busy(tab, None, Some(state.in_transaction));
            // The user may have chosen another schema for the next run, so only
            // a change in the session counts.
            let changed = old.current_schema != state.current_schema;
            // Without one, the tab's schema was dropped. Going back there would fail
            // before every statement.
            let known = state.current_schema.is_some() || chosen == old.current_schema;
            if same && old.open && state.open && changed && known && !visits {
                tabs.follow_schema(tab, state.current_schema.clone(), cx);
            }
        });
        // Running also connects a profile that was disconnected.
        let link = self.connections.read(cx).state(profile).link;
        if state.open && !old.open && matches!(link, Link::Off | Link::Broken(_)) {
            Connections::connect(&self.connections, profile, cx);
        }
        self.show_run(cx);
    }

    // Running

    fn run(&mut self, whole: bool, wants: Wants, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.read(cx).active() else { return };
        let (id, schema) = (tab.id, tab.schema.clone());
        let Some(editor) = self.editor(cx) else { return };
        let Some(profile) = self.front_profile(cx) else {
            return self.choose_connection(&ChooseConnection, window, cx);
        };
        let editor = editor.read(cx);
        let selection = editor.selection(cx);
        let part = match () {
            () if whole => RunPart::All,
            () if selection.is_empty() => RunPart::At(editor.cursor(cx)),
            () => RunPart::Selection(Span::new(selection.start, selection.end)),
        };
        let sent = Sent {
            tab: id,
            wants,
            profile,
            schema,
            text: editor.text(cx).into(),
            part,
            limit: self.results.read(cx).limit(),
            values: Vec::new(),
            approved: Vec::new(),
            version: Some(editor.version()),
            follow: None,
        };
        self.send_run(sent, window, cx);
    }

    fn send_run(&mut self, sent: Sent, window: &mut Window, cx: &mut Context<Self>) {
        if self.results.read(cx).job(sent.tab).is_some() {
            return self.tell("This tab is still running something. Cancel that first.", cx);
        }
        self.notice = None;
        let tab = sent.tab;
        // Such as for more rows of an older result. The tab itself stays.
        let own = self.tabs.read(cx).all().get(tab).and_then(|tab| tab.schema.clone());
        match sent.schema.clone().filter(|schema| own.as_ref() != Some(schema)) {
            Some(schema) => self.visits.insert(tab, schema),
            None => self.visits.remove(&tab),
        };
        let (profile, current_schema) = (sent.profile.clone(), sent.schema.clone());
        let (text, part) = (sent.text.to_string(), sent.part);
        let (values, approved) = (sent.values.clone(), sent.approved.clone());
        let command = match sent.wants {
            _ if let Some(follow) = &sent.follow => {
                let Follow { result, cell, way, key } = follow.clone();
                Command::FollowKey { result, row: cell.row, column: cell.column, way, key }
            }
            Wants::Results => {
                Command::Run { tab, profile, current_schema, text, part, values, approved }
            }
            wants => {
                let measured = wants == Wants::MeasuredPlan;
                Command::Explain {
                    tab,
                    profile,
                    current_schema,
                    text,
                    part,
                    values,
                    measured,
                    approved,
                }
            }
        };
        let limits = Limits { rows: sent.limit, ..Limits::default() };
        // Events come later than the number of the job.
        let number = Rc::new(Cell::new(None));
        let (this, known, handle) = (cx.weak_entity(), number.clone(), window.window_handle());
        let job = Backend::send_with(cx, command, limits, move |event, cx| {
            let Some(job) = known.get() else { return };
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.heard_run(job, &sent, event, window, cx));
            });
        });
        number.set(Some(job));
        self.tabs.update(cx, |tabs, _| tabs.set_busy(tab, Some(true), None));
        self.results.update(cx, |results, cx| results.begin(tab, job, cx));
    }

    fn heard_run(
        &mut self,
        job: JobId,
        sent: &Sent,
        event: EventKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = self.tabs.read(cx).editor_of(sent.tab).cloned();
        // Places in a text that has changed since would be wrong.
        let editor = editor.filter(|editor| Some(editor.read(cx).version()) == sent.version);
        match &event {
            EventKind::StatementStarted { span, .. } => {
                if sent.follow.is_some() {
                    // That the structure is read first is over.
                    self.notice = None;
                }
                if let Some(editor) = &editor {
                    editor.update(cx, |editor, cx| editor.mark(*span, cx));
                }
            }
            EventKind::Asked(question) => {
                self.ask_while_connecting(job, question.clone(), window, cx);
            }
            EventKind::SecretsNotSaved => {
                self.connections.update(cx, |_, cx| {
                    cx.emit(ConnectionsEvent::Tell(crate::connections::NOT_SAVED.into()));
                });
            }
            EventKind::NotStopped(error) => {
                let why = SharedString::from(error.message.clone());
                // Else the request may not have arrived, and another one can.
                let stubborn = (error.kind == ErrorKind::StillRunning).then(|| why.clone());
                self.results.update(cx, |results, cx| {
                    results.not_stopped(sent.tab, stubborn, cx);
                });
                self.ask_to_give_up(job, sent.tab, why, window, cx);
            }
            EventKind::ReadingStructure { schemas } => {
                let schemas = counted(*schemas as u64, "schema");
                self.tell(format!("Reading the structure of {schemas} first…"), cx);
            }
            EventKind::Keys(offers) => self.choose_key(sent.clone(), offers, window, cx),
            EventKind::Reconnected { .. } => {
                self.tell("The connection was lost while nothing ran. This is a new one.", cx);
            }
            EventKind::Finished { .. } | EventKind::Failed(_) => {
                self.tabs.update(cx, |tabs, _| tabs.set_busy(sent.tab, Some(false), None));
                self.withdraw(job, window, cx);
            }
            _ => {}
        }
        let started = self.results.read(cx).has_begun(sent.tab, job);
        if let EventKind::Failed(error) = &event {
            match error {
                ServiceError::Refused(Refusal::NeedsConfirmation { texts, .. }) => {
                    self.ask_to_run(sent.clone(), texts, window, cx);
                }
                ServiceError::Refused(Refusal::MayRunFunctions { text, .. }) => {
                    self.ask_to_explain(sent.clone(), text.clone(), window, cx);
                }
                ServiceError::Refused(Refusal::NeedsValues { values }) => {
                    self.ask_for_values(sent.clone(), values.clone(), window, cx);
                }
                ServiceError::Database(DbError { position: Some(at), message, .. }) => {
                    if let Some(editor) = &editor {
                        editor.update(cx, |editor, cx| editor.fail(*at, message.clone(), cx));
                    }
                }
                _ => {}
            }
            let asked = matches!(
                error,
                ServiceError::Refused(
                    Refusal::NeedsConfirmation { .. }
                        | Refusal::MayRunFunctions { .. }
                        | Refusal::NeedsValues { .. }
                ) | ServiceError::Cancelled
            );
            // The last results stay, because nothing has replaced them.
            if !started && !asked {
                self.tell(error.to_string(), cx);
            }
        }
        self.results.update(cx, |results, cx| results.heard(job, sent, event, window, cx));
    }

    fn cancel_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.read(cx).active().map(|tab| tab.id) else { return };
        let Some(job) = self.results.read(cx).job(tab) else { return };
        if let Some(why) = self.results.read(cx).stubborn(tab) {
            // Asking the server again would change nothing.
            return self.ask_to_give_up(job, tab, why, window, cx);
        }
        Backend::send(cx, Command::Cancel { job }, |_, _| {});
        self.results.update(cx, |results, cx| results.stopping(tab, cx));
    }

    // Questions

    /// Asks before statements that change every row of a table.
    fn ask_to_run(
        &mut self,
        mut sent: Sent,
        texts: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut lines: Vec<String> = texts.iter().take(5).map(|text| start_of(text)).collect();
        if texts.len() > lines.len() {
            lines.push(format!("and {} more", texts.len() - lines.len()));
        }
        lines.push("There is no WHERE and no LIMIT.".into());
        let title = match texts.len() {
            1 => "This statement changes every row of the table",
            _ => "These statements change every row of their tables",
        };
        sent.approved = texts.to_vec();
        self.ask_to_send(sent, title, "Run Anyway", lines, window, cx);
    }

    /// Asks before the plan of a statement with functions that are not known.
    fn ask_to_explain(
        &mut self,
        mut sent: Sent,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lines = vec![
            start_of(&text),
            "It calls a function that Raptor does not know. The server may run it while it works \
             out the plan."
                .into(),
            "It cannot change your tables then. But it could wait, take a lock, change a \
             temporary table or have other effects."
                .into(),
        ];
        sent.approved = vec![text];
        let title = "The server may run a function of this statement";
        self.ask_to_send(sent, title, "Explain Anyway", lines, window, cx);
    }

    /// Sends a command again if the user agrees.
    fn ask_to_send(
        &mut self,
        sent: Sent,
        title: &'static str,
        yes: &'static str,
        lines: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = move |window: &mut Window, cx: &mut Context<Dialog>| {
            Dialog::new(title, ["Cancel", yes], 0, window, cx).details(lines)
        };
        let this = cx.weak_entity();
        let answered = move |reply: Reply, window: &mut Window, cx: &mut App| {
            if reply.button == 1 {
                let _ = this.update(cx, |this, cx| {
                    // Nothing runs for a tab that was closed in the meantime.
                    if this.tabs.read(cx).all().get(sent.tab).is_some() {
                        this.send_run(sent.clone(), window, cx);
                    }
                });
            }
        };
        self.ask(dialog, Rc::new(answered), window, cx);
    }

    /// Opens the form for the values that statements wait for.
    fn ask_for_values(
        &mut self,
        sent: Sent,
        needed: Vec<NeededValue>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sheet.is_some() {
            // It may hold something that the user has typed.
            return self.tell("Close the open form first, then run the statement again.", cx);
        }
        self.before_sheet = window.focused(cx);
        let last = self.values.get(&sent.tab).cloned().unwrap_or_default();
        let form = cx.new(|cx| ValuesForm::new(needed, &last, window, cx));
        cx.subscribe_in(&form, window, move |this, _, event, window, cx| {
            this.close_sheet(window, cx);
            let ValuesEvent::Given { values, entered } = event else { return };
            // Nothing runs for a tab that was closed in the meantime.
            if this.tabs.read(cx).all().get(sent.tab).is_some() {
                this.values.entry(sent.tab).or_default().extend(entered.iter().cloned());
                let sent = Sent { values: values.clone(), ..sent.clone() };
                this.send_run(sent, window, cx);
            }
        })
        .detach();
        self.sheet = Some(Sheet::Values(form));
        cx.notify();
    }

    /// A cancel has had no effect.
    fn ask_to_give_up(
        &mut self,
        job: JobId,
        tab: TabId,
        why: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lines = [
            why,
            "Closing the connection ends the wait. The server may still work on the statement, \
             and rolls back an open transaction."
                .into(),
        ];
        let dialog = move |window: &mut Window, cx: &mut Context<Dialog>| {
            let buttons = ["Keep Waiting", "Close the Connection"];
            Dialog::new("The server has not stopped the statement", buttons, 0, window, cx)
                .details(lines)
        };
        let answered = move |reply: Reply, _: &mut Window, cx: &mut App| {
            if reply.button == 1 {
                Backend::send(cx, Command::CloseSession { tab }, |_, _| {});
            }
        };
        self.ask_for(Some(job), Box::new(dialog), Rc::new(answered), window, cx);
    }

    fn load_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Exactly the statement that ran, even if the text has changed since.
        let Some((mut sent, span)) = self.results.read(cx).limited(cx) else {
            return self.tell("The result has no more rows to load.", cx);
        };
        (sent.part, sent.limit) = (RunPart::Selection(span), None);
        let lines = [
            start_of(sent.text.get(span.range()).unwrap_or_default()),
            "The rows may have changed since. A result that takes more than 256 MB is cut."
                .to_owned(),
        ];
        let dialog = move |window: &mut Window, cx: &mut Context<Dialog>| {
            let title = "This runs the statement again, without a row limit";
            Dialog::new(title, ["Load All Rows", "Cancel"], 1, window, cx).details(lines)
        };
        let this = cx.weak_entity();
        let answered = move |reply: Reply, window: &mut Window, cx: &mut App| {
            if reply.button == 0 {
                let _ = this.update(cx, |this, cx| this.send_run(sent.clone(), window, cx));
            }
        };
        self.ask(dialog, Rc::new(answered), window, cx);
    }

    /// Tabs that would lose something if their session ended.
    pub(super) fn busy_tabs(&self, profile: Option<&ProfileId>, cx: &App) -> Vec<TabId> {
        let tabs = self.tabs.read(cx).all().all().iter();
        let of_profile = tabs.filter(|tab| profile.is_none() || tab.profile.as_ref() == profile);
        of_profile.filter(|tab| tab.transaction || tab.running).map(|tab| tab.id).collect()
    }

    /// Does something that ends sessions. Asks first if they hold something.
    fn end_sessions(
        &mut self,
        tabs: &[TabId],
        button: &'static str,
        then: Then,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tabs.is_empty() {
            return then(self, window, cx);
        }
        let all = self.tabs.read(cx).all();
        let lines = tabs.iter().filter_map(|id| {
            let what = if all.get(*id)?.transaction {
                "has an open transaction. Its changes are rolled back."
            } else {
                "is still running a statement. It is stopped."
            };
            Some(format!("{} {what}", all.title(*id)))
        });
        let lines: Vec<_> = lines.collect();
        let dialog = move |window: &mut Window, cx: &mut Context<Dialog>| {
            Dialog::new("Some work is not finished", ["Cancel", button], 0, window, cx)
                .details(lines)
        };
        let this = cx.weak_entity();
        let answered = move |reply: Reply, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.leaving = false;
                if reply.button == 1 {
                    then(this, window, cx);
                }
            });
        };
        self.ask(dialog, Rc::new(answered), window, cx);
    }

    /// Uses a connection for the tab in front, and asks first if that ends a
    /// transaction.
    pub(super) fn choose_or_ask(
        &mut self,
        id: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.read(cx).active() else { return };
        let (tab, busy) = (tab.id, tab.transaction || tab.running);
        let ends = busy && self.front_profile(cx).as_ref() != Some(&id);
        let then = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            if ends {
                Backend::send(cx, Command::CloseSession { tab }, |_, _| {});
            }
            // Another tab may be in front after the question.
            if this.tabs.read(cx).active().is_some_and(|front| front.id == tab) {
                this.choose(id.clone(), cx);
            }
        };
        let tabs = if ends { vec![tab] } else { Vec::new() };
        self.end_sessions(&tabs, "Change Connection", Rc::new(then), window, cx);
    }

    pub(super) fn disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.front_profile(cx) else { return };
        let tabs = self.busy_tabs(Some(&id), cx);
        let then = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            Connections::stop(&this.connections, &id, cx);
            Connections::disconnect(&id, cx);
        };
        self.end_sessions(&tabs, "Disconnect", Rc::new(then), window, cx);
    }

    pub(super) fn quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.leaving, true) {
            // The question is open already, or it is over in a moment.
            return;
        }
        let then = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.leaving = true;
            this.leave(window, cx);
        };
        self.end_sessions(&self.busy_tabs(None, cx), "Quit", Rc::new(then), window, cx);
    }

    // Actions

    fn choose_limit(&mut self, _: &ChooseLimit, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.results.read(cx).limit();
        let limits = ROW_LIMITS.into_iter().map(Some).chain([None]);
        let items = limits.map(|limit| {
            let name = limit.map_or("No limit".into(), |rows| format!("{} rows", grouped(rows)));
            let results = self.results.clone();
            Item::new(name, if limit == now { "in use" } else { "" }, move |_, cx| {
                results.update(cx, |results, cx| results.set_limit(limit, cx));
            })
        });
        let hint = "How many rows may a query return?";
        self.pick(hint, "There is no such limit.", items.collect(), window, cx);
    }

    /// Asks for a format, and copies the selected cells or the whole result.
    fn choose_format(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let results = self.results.read(cx);
        let Some(front) = results.grid().cloned() else {
            return self.tell("There is no result to copy.", cx);
        };
        let grid = front.read(cx);
        let selection = grid.selection(cx).filter(|_| !all);
        let (rows, columns) = match &selection {
            Some(some) => (some.rows.iter().map(|r| r.end - r.start).sum(), some.columns.len()),
            None => (grid.rows(cx) as u64, grid.result().columns().len()),
        };
        let size = format!("{}, {}", counted(rows, "row"), counted(columns as u64, "column"));
        let mut formats = FORMATS;
        // The last choice comes first, so that Enter repeats it.
        formats.sort_by_key(|(_, format, names)| results.last_copy() != Some((*format, *names)));
        let pane = self.results.clone();
        let items = formats.into_iter().map(|(name, format, names)| {
            let (pane, front, selection) = (pane.clone(), front.clone(), selection.clone());
            Item::new(name, size.clone(), move |_, cx| {
                let selection = selection.clone();
                pane.update(cx, |pane, cx| pane.copy_as(&front, selection, format, names, cx));
            })
        });
        let hint = match selection {
            Some(_) => "Copy the selected cells as",
            None if grid.is_filtered(cx) => "Copy the rows that are shown as",
            None => "Copy the whole result as",
        };
        self.pick(hint, "There is no such format.", items.collect(), window, cx);
    }

    /// Lists the keys that lead away from a cell, and follows the chosen one.
    fn choose_key(
        &mut self,
        sent: Sent,
        offers: &[KeyOffer],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        let items = offers.iter().map(|KeyOffer { key, table: (schema, table), columns }| {
            let detail = format!("{} · {schema} · {}", columns.join(", "), key.name);
            let follow = sent.follow.clone();
            let follow = follow.map(|follow| Follow { key: Some(key.clone()), ..follow });
            let (this, sent) = (this.clone(), Sent { follow, ..sent.clone() });
            Item::new(table.clone(), detail, move |window, cx| {
                let _ = this.update(cx, |this, cx| this.send_run(sent.clone(), window, cx));
            })
        });
        let items = items.collect();
        self.pick("Follow which foreign key?", "There is no such key.", items, window, cx);
    }

    /// Asks for a format, and then for the file.
    fn choose_export(&mut self, _: &ExportAs, window: &mut Window, cx: &mut Context<Self>) {
        let results = self.results.read(cx);
        let Some(front) = results.grid().cloned() else {
            return self.tell("There is no result to export.", cx);
        };
        let grid = front.read(cx);
        let size = counted(grid.rows(cx) as u64, "row");
        let hint = match grid.is_filtered(cx) {
            true => "Export the rows that are shown as",
            false => "Export the result as",
        };
        let mut formats = FORMATS;
        formats.sort_by_key(|(_, format, names)| results.last_export() != Some((*format, *names)));
        let pane = self.results.clone();
        let items = formats.into_iter().map(|(name, format, names)| {
            let (pane, front) = (pane.clone(), front.clone());
            Item::new(name, size.clone(), move |window, cx| {
                pane.update(cx, |pane, cx| pane.export_as(&front, format, names, window, cx));
            })
        });
        self.pick(hint, "There is no such format.", items.collect(), window, cx);
    }

    /// What the actions about running do.
    pub(super) fn run_actions(
        &self,
        root: Stateful<Div>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let root = root
            .on_action(cx.listener(|this, _: &Run, window, cx| {
                this.run(false, Wants::Results, window, cx);
            }))
            .on_action(cx.listener(|this, _: &RunFile, window, cx| {
                this.run(true, Wants::Results, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Explain, window, cx| {
                this.run(false, Wants::Plan, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExplainAndRun, window, cx| {
                this.run(false, Wants::MeasuredPlan, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CancelQuery, window, cx| this.cancel_run(window, cx)))
            .on_action(cx.listener(Self::choose_limit))
            .on_action(cx.listener(Self::choose_export))
            .on_action(cx.listener(|this, _: &CopyAs, window, cx| {
                this.choose_format(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyAllAs, window, cx| {
                this.choose_format(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &LoadAllRows, window, cx| {
                this.load_all(window, cx);
            }));
        ResultsPane::actions(&self.results, root, window)
    }
}
