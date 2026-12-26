//! The statements that were run: a list to look at them and use them again.

use std::{
    rc::Rc,
    time::{Duration, SystemTime},
};

use raptor_app::{PastEnd, PastRun};

use super::*;
use crate::results::{counted, lasted, sized, start_of};

impl Workspace {
    pub(super) fn show_history(
        &mut self,
        _: &ShowHistory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (this, handle) = (cx.weak_entity(), window.window_handle());
        Backend::send(cx, Command::ListHistory, move |event, cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| match event {
                    EventKind::History(runs) => this.list_history(runs, window, cx),
                    EventKind::Failed(error) => this.tell(error.to_string(), cx),
                    _ => {}
                });
            });
        });
    }

    fn list_history(
        &mut self,
        mut runs: Vec<PastRun>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Running a statement again and again should not fill the list. The
        // latest of them stays.
        runs.dedup_by(|older, newer| {
            (&older.statement, &older.profile, &older.schema)
                == (&newer.statement, &newer.profile, &newer.schema)
        });
        let (this, now) = (cx.weak_entity(), SystemTime::now());
        let items = runs.into_iter().map(|run| {
            let age = now.duration_since(run.started()).unwrap_or_default();
            let end = match &run.end {
                PastEnd::Rows(rows) => counted(*rows, "row"),
                PastEnd::Changed(rows) => format!("{} affected", counted(*rows, "row")),
                PastEnd::Failed(Some(code)) => format!("error {code}"),
                PastEnd::Failed(None) => "failed".into(),
                PastEnd::Cancelled => "cancelled".into(),
            };
            let took = lasted(Duration::from_millis(run.took));
            let age = crate::status::words(age);
            let detail = format!("{end} · {took} · {} · {age}", run.profile_name);
            let facts = measured(&run);
            let (this, label) = (this.clone(), start_of(&run.statement));
            let text = run.statement.clone();
            Item::new(label, detail, move |window, cx| {
                let _ = this.update(cx, |this, cx| this.use_again(&run, window, cx));
            })
            .text(&text)
            .facts(facts)
        });
        let items: Vec<_> = items.collect();
        let nothing = "Nothing found. Statements are listed here once they have run.";
        let picker = move |window: &mut Window, cx: &mut Context<Picker>| {
            Picker::new("Search the statements that were run", nothing, items, window, cx)
                .in_order()
        };
        self.pick_with(picker, window, cx);
    }

    /// Opens a statement in a new tab, on the connection where it ran. Never runs
    /// it (RUN-7).
    fn use_again(&mut self, run: &PastRun, window: &mut Window, cx: &mut Context<Self>) {
        let id = ProfileId(run.profile.clone());
        self.open_on(run.statement.clone(), &id, run.schema.clone(), window, cx);
    }

    /// Opens a statement in a new tab, on a connection if that still exists.
    pub(super) fn open_on(
        &mut self,
        text: String,
        profile: &ProfileId,
        schema: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let exists = self.connections.read(cx).get(profile).is_some();
        let (profile, schema) =
            if exists { (Some(profile.clone()), schema) } else { self.front_source(cx) };
        self.tabs.update(cx, |tabs, cx| {
            tabs.act(window, cx, |tabs, _, _| tabs.new_tab_with(text, profile, schema));
        });
    }

    pub(super) fn clear_history(
        &mut self,
        _: &ClearHistory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = |window: &mut Window, cx: &mut Context<Dialog>| {
            let title = "Forget every statement that was run?";
            Dialog::new(title, ["Cancel", "Clear History"], 0, window, cx)
                .details(["Your tabs and files stay as they are.".to_owned()])
        };
        let this = cx.weak_entity();
        let answered = move |reply: Reply, _: &mut Window, cx: &mut App| {
            if reply.button != 1 {
                return;
            }
            let this = this.clone();
            Backend::send(cx, Command::ClearHistory, move |event, cx| {
                if let EventKind::Failed(error) = event {
                    let _ = this.update(cx, |this, cx| this.tell(error.to_string(), cx));
                }
            });
        };
        self.ask(dialog, Rc::new(answered), window, cx);
    }
}

/// Where the time of a statement went, and what came back.
fn measured(run: &PastRun) -> String {
    let time = |milliseconds| lasted(Duration::from_millis(milliseconds));
    let mut parts = vec![format!("Took {}", time(run.took))];
    if let Some(first) = run.first {
        parts.push(format!("first result after {}", time(first)));
        parts.push(format!("reading rows {}", time(run.took.saturating_sub(first))));
    }
    parts.extend(run.bytes.map(sized));
    parts.extend(run.schema.as_ref().map(|schema| format!("schema {schema}")));
    parts.join(" · ")
}
