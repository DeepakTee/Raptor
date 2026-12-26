//! The plan of a statement in the results area.

use gpui_kit::{ClipboardItem, Entity};
use raptor_app::{
    ValueKind,
    samples::{SampleAnswer, SampleRows, SampleServer},
};
use raptor_ui::results::PlanView;

use crate::{
    results::{ran, with_text},
    support::App,
};

const QUERY: &str = "SELECT * FROM orders";
const PLAN: &str = r#"{"query_block": {"select_id": 1, "cost_info": {"query_cost": "1202.10"},
"ordering_operation": {"using_filesort": true, "table": {"table_name": "orders",
"access_type": "ALL", "rows_examined_per_scan": 12000, "cost_info": {"read_cost": "2.10",
"eval_cost": "1200.00", "prefix_cost": "1202.10"}}}}}"#;

fn answers(server: &SampleServer, statement: &str, plan: &str) {
    let rows = SampleRows::new(&[("EXPLAIN", ValueKind::Text)], vec![vec![Some(plan.into())]]);
    let answer = SampleAnswer { results: vec![rows], ..SampleAnswer::default() };
    server.with(|state| state.answers.insert(statement.into(), answer));
}

impl App {
    fn plan(&mut self) -> Entity<PlanView> {
        self.view
            .read_with(self.cx, |view, cx| view.results().read(cx).plan().expect("a plan").clone())
    }
}

#[test]
fn explain_shows_a_tree_with_its_marks_and_the_servers_text() {
    let server = SampleServer::default();
    answers(&server, &format!("EXPLAIN FORMAT=JSON {QUERY}"), PLAN);
    let mut app = with_text(&server, QUERY);
    app.keys("cmd-alt-enter");
    app.over();
    // Not the statement itself.
    assert_eq!(ran(&server), [format!("EXPLAIN FORMAT=JSON {QUERY}")]);
    let plan = app.plan();
    let labels = plan.read_with(app.cx, |plan, _| plan.labels());
    assert_eq!(
        labels,
        [
            (0, "Query block, cost 1,202".to_owned()),
            (1, "Ordering operation".to_owned()),
            (
                2,
                "Table scan on orders, full scan, most expensive, rows 12,000, cost 1,202"
                    .to_owned()
            ),
        ]
    );
    // The most expensive step is selected, and the keys move.
    let details = |app: &mut App| plan.read_with(app.cx, |plan, _| plan.details());
    assert_eq!(details(&mut app), ["read cost: 2.10", "eval cost: 1200.00"]);
    app.keys("cmd-3 up");
    assert_eq!(details(&mut app), ["using filesort: true"]);
    let status = app.view.read_with(app.cx, |view, _| view.status().result.to_string());
    assert!(status.starts_with("Explained, not run"), "{status}");

    app.act("Show Plan as");
    assert!(plan.read_with(app.cx, |plan, _| plan.shows_text()));
    app.draw();
    app.cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
    app.keys("cmd-3 cmd-c");
    let copied = app.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(PLAN));
}

#[test]
fn a_plan_that_makes_no_sense_is_shown_as_text() {
    let server = SampleServer::default();
    answers(&server, &format!("EXPLAIN FORMAT=JSON {QUERY}"), "{\"new\": 1}");
    let mut app = with_text(&server, QUERY);
    app.keys("cmd-alt-enter");
    app.over();
    let plan = app.plan();
    plan.read_with(app.cx, |plan, _| {
        assert!(!plan.has_tree() && plan.shows_text());
        assert_eq!(plan.text(), "{\"new\": 1}");
    });
    app.act("Show Plan as");
    assert_eq!(app.told().as_deref(), Some("This plan has only the text."));
}

#[test]
fn what_cannot_be_explained_is_said_and_not_sent() {
    let server = SampleServer::default();
    let mut app = with_text(&server, "DROP TABLE orders");
    app.keys("cmd-alt-enter");
    app.over();
    assert_eq!(app.told().as_deref(), Some("There is no plan for this kind of statement."));
    app.put("DELETE FROM orders");
    app.act("Explain and Run");
    app.over();
    assert!(app.told().unwrap().starts_with("This server measures only queries."));
    assert_eq!(ran(&server), [""; 0]);
}

#[test]
fn an_unknown_function_is_explained_only_after_a_question() {
    let server = SampleServer::default();
    let sql = "SELECT wipe(1) FROM orders";
    let sent = format!("EXPLAIN FORMAT=JSON {sql}");
    answers(&server, &sent, PLAN);
    let mut app = with_text(&server, sql);
    // Cancel is the choice that Enter takes.
    for keys in ["enter", "escape"] {
        app.keys("cmd-alt-enter");
        app.asked("may run a function");
        app.keys(keys);
        app.over();
        assert_eq!(ran(&server), [""; 0]);
    }
    app.keys("cmd-alt-enter");
    app.asked("may run a function");
    let (_, buttons) = app.question().unwrap();
    assert_eq!(buttons, ["Cancel", "Explain Anyway"]);
    app.keys("right enter");
    app.over();
    assert_eq!(ran(&server), [&*sent]);
    app.plan();

    // The yes was for that text, and for that time.
    app.put("SELECT wipe(2) FROM orders");
    app.keys("cmd-alt-enter");
    app.asked("may run a function");
    app.keys("enter");
    app.over();
    assert_eq!(ran(&server).len(), 1);
}

#[test]
fn explain_and_run_shows_what_was_measured() {
    let server = SampleServer::default();
    let tree = "-> Table scan on orders  (cost=2 rows=9) (actual time=0.1..0.35 rows=7 loops=1)";
    answers(&server, &format!("EXPLAIN ANALYZE {QUERY}"), tree);
    let mut app = with_text(&server, QUERY);
    app.act("Explain and Run");
    app.over();
    assert_eq!(ran(&server), [format!("EXPLAIN ANALYZE {QUERY}")]);
    assert!(app.messages().contains("Run and explained"));
    let labels = app.plan().read_with(app.cx, |plan, _| plan.labels());
    assert_eq!(labels, [(0, "Table scan on orders, full scan, rows 9, cost 2".to_owned())]);
}
