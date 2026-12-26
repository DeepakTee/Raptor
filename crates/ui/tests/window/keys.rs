//! Following foreign keys from the grid, with a server in memory.

use raptor_app::{
    DbError, Stage, ValueKind,
    samples::{SampleAnswer, SampleRows, SampleServer},
};

use crate::{
    connections::save,
    results::{answers, ran, returning, with_text},
    support::App,
};

const ORDERS: &str = "SELECT * FROM shop.orders";
const CUSTOMER: &str = "SELECT * FROM shop.customers WHERE id = 7";
const ITEMS: &str = "SELECT * FROM shop.order_items WHERE order_id = 1";

fn numbers(names: &[&str], rows: &[&[&str]], table: &str) -> SampleRows {
    let columns: Vec<_> = names.iter().map(|name| (*name, ValueKind::Integer)).collect();
    let value = |text: &&str| (*text != "NULL").then(|| (*text).to_owned());
    let rows = rows.iter().map(|row| row.iter().map(value).collect()).collect();
    SampleRows::new(&columns, rows).from_table("shop", table)
}

/// An app that shows two orders, the second without a customer.
fn orders() -> (SampleServer, App) {
    let server = SampleServer::default();
    let rows = numbers(&["id", "customer_id"], &[&["1", "7"], &["2", "NULL"]], "orders");
    answers(&server, ORDERS, returning(rows));
    answers(&server, CUSTOMER, returning(numbers(&["id"], &[&["7"]], "customers")));
    answers(&server, ITEMS, returning(numbers(&["id", "order_id"], &[&["5", "1"]], "order_items")));
    let mut app = with_text(&server, ORDERS);
    app.keys("cmd-enter");
    app.over();
    app.settle();
    (server, app)
}

impl App {
    fn above(&mut self) -> Option<String> {
        self.look(|view, cx| view.results().read(cx).caption(cx).map(|(_, text)| text.to_string()))
    }

    fn all_results(&mut self) -> usize {
        self.look(|view, cx| view.results().read(cx).count())
    }
}

#[test]
fn a_key_adds_a_result_with_its_statement() {
    let (server, mut app) = orders();
    app.keys("cmd-3 down right");
    assert_eq!(app.cell(0, 1), "7");
    app.command("go to referenced row");
    app.over();
    assert_eq!(ran(&server), [ORDERS, CUSTOMER]);
    assert_eq!((app.all_results(), app.cell(0, 0)), (2, "7".into()));
    assert_eq!(app.above().as_deref(), Some(CUSTOMER));
    assert_eq!(app.told(), None);
    // On from there, because the keyboard is in the new rows, and back.
    app.keys("down");
    app.command("show referencing rows");
    app.over();
    assert_eq!(ran(&server)[2], "SELECT * FROM shop.orders WHERE customer_id = 7");
    app.keys("cmd-alt-]");
    assert_eq!(app.above().as_deref(), Some(ORDERS), "the first one is still there");
    // It opens in a tab, but does not run there.
    app.keys("cmd-alt-]");
    app.command("open statement of result");
    app.wait("the tab", |view, cx| view.tabs().read(cx).titles().len() == 2);
    app.draw();
    assert_eq!(app.text(), CUSTOMER);
    assert_eq!(ran(&server).len(), 3);
}

#[test]
fn the_next_run_replaces_what_keys_have_brought() {
    let (_server, mut app) = orders();
    app.keys("cmd-3 down right");
    app.command("go to referenced row");
    app.over();
    app.keys("cmd-2 cmd-enter");
    app.over();
    assert_eq!((app.all_results(), app.rows()), (1, Some(2)));
}

#[test]
fn several_tables_are_a_list_to_choose_from() {
    let (server, mut app) = orders();
    app.keys("cmd-3 down");
    app.command("show referencing rows");
    app.wait("the list", |view, _| view.picker().is_some());
    app.draw();
    let mut labels = app.labels();
    labels.sort();
    assert_eq!(labels, ["invoices", "order_items"]);
    assert_eq!(ran(&server), [ORDERS], "nothing is read yet");
    app.over();
    app.type_text("items");
    app.keys("enter");
    app.wait("the rows", |view, cx| view.results().read(cx).count() == 2);
    app.over();
    assert_eq!(ran(&server), [ORDERS, ITEMS]);
    assert_eq!(app.cell(0, 0), "5");
}

#[test]
fn a_sentence_says_why_there_is_no_key() {
    let (server, mut app) = orders();
    app.command("go to referenced row");
    assert_eq!(app.told().unwrap(), "Select a cell first.");
    app.keys("cmd-3 down down right");
    app.command("go to referenced row");
    app.over();
    assert!(app.told().unwrap().contains("is NULL"), "{:?}", app.told());
    app.keys("left");
    app.command("go to referenced row");
    app.over();
    assert!(app.told().unwrap().contains("in no foreign key"), "{:?}", app.told());
    assert_eq!((app.all_results(), app.rows()), (1, Some(2)), "everything stays");
    // The tab goes on with another connection.
    save(&mut app, "other");
    app.keys("cmd-k");
    app.type_text("other");
    app.keys("enter");
    app.keys("cmd-3 up right");
    app.command("go to referenced row");
    assert!(app.told().unwrap().contains("another connection"), "{:?}", app.told());
    assert_eq!(ran(&server), [ORDERS]);
}

#[test]
fn a_query_for_a_key_that_fails_says_so_and_keeps_the_rest() {
    let (server, mut app) = orders();
    let error = DbError::new(Stage::Statement, "SELECT command denied");
    let answer = SampleAnswer { error: Some(error), ..SampleAnswer::default() };
    answers(&server, CUSTOMER, answer);
    app.keys("cmd-3 down right");
    app.command("go to referenced row");
    app.over();
    assert!(app.messages().contains("denied"), "{}", app.messages());
    assert_eq!((app.all_results(), app.rows()), (1, None));
    let failure = app.look(|view, cx| view.editor(cx).unwrap().read(cx).failure().cloned());
    assert_eq!(failure, None, "it is not in the user's text");
    app.keys("cmd-alt-]");
    assert_eq!(app.rows(), Some(2));
}
