//! Finding and filtering in results.

use raptor_app::{
    ValueKind,
    samples::{SampleAnswer, SampleRows, SampleServer},
};
use raptor_ui::results::{Filter, Place};

use crate::{
    results::{answers, orders, returning, showing, with_text},
    support::App,
};

const QUERY: &str = "SELECT * FROM orders";

impl App {
    fn summary(&mut self) -> String {
        self.look(|view, cx| {
            let bar = view.results().read(cx).search().map(|bar| bar.read(cx).summary(cx));
            bar.unwrap_or_default()
        })
    }

    fn found(&mut self, summary: &str) {
        let expected = summary.to_owned();
        self.wait(summary, move |view, cx| {
            let bar = view.results().read(cx).search();
            bar.is_some_and(|bar| bar.read(cx).summary(cx) == expected)
        });
        self.calm();
    }

    /// Waits until the answers have come and are drawn.
    fn calm(&mut self) {
        self.settle();
        self.draw();
    }

    fn at(&mut self, row: usize, column: usize) {
        assert_eq!(self.place(), Some(Place { row, column }));
    }

    fn column(&mut self, column: usize) -> Vec<String> {
        (0..self.rows().unwrap()).map(|row| self.cell(row, column)).collect()
    }
}

#[test]
fn matches_are_counted_and_walked_through() {
    // The numbers go down from 30, and the names go up from 0.
    let mut app = showing(30);
    app.keys("cmd-3 down cmd-f");
    app.type_text("EXAMPLE 1");
    app.found("11 matches in 11 rows");
    app.at(1, 1);
    app.keys("enter");
    app.calm();
    app.at(10, 1);
    app.keys("enter enter");
    app.calm();
    app.at(12, 1);
    app.keys("shift-enter cmd-shift-g cmd-shift-g cmd-shift-g");
    app.calm();
    app.at(19, 1);
    app.keys("cmd-g");
    app.calm();
    app.at(1, 1);
    assert_eq!(app.rows(), Some(30), "nothing is hidden");
    app.type_text("234");
    app.found("No matches");
    app.at(12, 1);
    app.keys("enter");
    app.calm();
    app.at(12, 1);
    // The focus is in the grid again, and nothing is left of the search.
    app.keys("escape down");
    assert!(app.look(|view, cx| view.results().read(cx).search().is_none()));
    app.at(13, 1);
    app.calm();
    let marked =
        app.look(|view, cx| view.results().read(cx).grid().unwrap().read(cx).search(cx).is_some());
    assert!(!marked, "no cell is marked any more");
    app.keys("cmd-g");
    app.type_text("null");
    app.found("No matches");
}

#[test]
fn a_filter_shows_and_copies_only_the_rows_with_a_match() {
    let mut app = showing(30);
    app.keys("cmd-3 down down down cmd-f");
    app.type_text("example 2");
    app.found("11 matches in 11 rows");
    app.at(2, 1);
    app.command("filter results");
    app.calm();
    assert_eq!(app.rows(), Some(11));
    assert_eq!(app.sentence(), "11 of 30 rows, 12 ms");
    app.at(0, 1);
    assert_eq!(app.cell(0, 1), "Example 2", "the user stays at the same cell");
    app.keys("cmd-3 down down");
    assert_eq!(app.copied("cmd-c"), "Example 21");
    assert_eq!(app.told(), None);
    assert_eq!(app.copied("cmd-a cmd-c").lines().count(), 11);
    assert_eq!(app.told().unwrap(), "Copied the rows that are shown. The filter hides 19.");
    // Sorting goes on with the same rows.
    app.keys("cmd-up cmd-left");
    app.command("sort by column");
    app.calm();
    assert_eq!(app.column(0), ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "28"]);
    assert_eq!(app.copied("cmd-c"), "1");
    // Another text filters anew.
    app.keys("cmd-f");
    app.type_text("example 29");
    app.found("1 match");
    assert_eq!((app.rows(), app.cell(0, 0)), (Some(1), "1".into()));
    app.type_text("9");
    app.found("No matches");
    assert_eq!((app.rows(), app.place()), (Some(0), None));
    app.keys("escape");
    app.calm();
    assert_eq!((app.rows(), app.sentence()), (Some(30), "30 rows, 12 ms".into()));
    assert_eq!(app.cell(0, 0), "1", "still sorted");
}

#[test]
fn a_filter_by_a_value_starts_from_the_cell() {
    let mut app = showing(9);
    let filter = |app: &mut App| {
        app.look(|view, cx| {
            view.results().read(cx).search().map(|bar| bar.read(cx).filter().clone())
        })
    };
    app.command("filter by this value");
    assert_eq!(app.told().unwrap(), "Select a cell first.");
    app.keys("cmd-3 down down down down end");
    assert_eq!(app.cell(3, 2), "NULL");
    app.command("filter by this value");
    app.calm();
    assert_eq!(filter(&mut app), Some(Filter::Same { row: 3, column: 2 }));
    assert_eq!(app.column(2), ["NULL"; 3], "a NULL finds NULL");
    assert_eq!(app.column(0), ["9", "6", "3"]);
    app.at(1, 2);
    // A search counts what is shown.
    app.keys("cmd-f");
    app.type_text("example 1");
    app.found("No matches in the shown rows");
    app.command("filter results");
    app.calm();
    assert_eq!((filter(&mut app), app.rows()), (Some(Filter::Off), Some(9)));
    assert_eq!(app.summary(), "1 match");
    // Escape leaves the filter first, and the results only then.
    app.keys("cmd-3 cmd-up home");
    app.command("filter by this value");
    app.calm();
    assert_eq!(app.column(0), ["9"]);
    app.keys("escape");
    app.calm();
    assert_eq!((app.rows(), filter(&mut app)), (Some(9), None));
    app.at(0, 0);
}

#[test]
fn rows_that_come_later_pass_the_filter_too() {
    let server = SampleServer::default();
    let (open, gate) = async_channel::bounded(1);
    let answer = SampleAnswer {
        // The gate is before the end of each result.
        gate: Some(gate),
        ..returning(orders(1500))
    };
    answers(&server, QUERY, answer);
    let mut app = with_text(&server, QUERY);
    app.keys("cmd-enter");
    app.wait("rows", |view, cx| {
        view.results().read(cx).grid().is_some_and(|grid| grid.read(cx).rows(cx) == 500)
    });
    app.draw();
    app.keys("cmd-3 cmd-f");
    app.type_text("example 49");
    app.wait("the matches", |view, cx| {
        view.results().read(cx).search().unwrap().read(cx).summary(cx).starts_with("11 matches")
    });
    assert!(app.sentence().starts_with("Running… 500 rows"), "{}", app.sentence());
    app.command("filter results");
    app.wait("the filter", |view, _| view.status().result.starts_with("Running… 11 of 500 rows"));
    open.close();
    app.over();
    app.found("11 matches in the loaded rows");
    assert_eq!(app.sentence(), "11 of 500 rows, limit reached, 12 ms");
}

#[test]
fn copying_all_and_exporting_say_what_is_hidden() {
    let mut app = showing(501);
    app.keys("cmd-3 cmd-f");
    app.type_text("example 77");
    app.command("filter results");
    app.calm();
    app.command("copy whole result as");
    assert_eq!(app.copied_as("csv without"), "424,Example 77,\"{\"\"a\"\":[1.0,2]}\"\n");
    let told = "Copied the rows that are shown. The filter hides 499. \
                The statement may return more than these.";
    assert_eq!(app.told().unwrap(), told);
    let path = app.path().join("out.csv");
    app.command("export as");
    app.wait("the formats", |view, _| view.picker().is_some());
    app.type_text("csv with column");
    app.keys("enter");
    app.cx.simulate_new_path_selection(|_| Some(path.clone()));
    app.calm();
    let told = app.told().unwrap();
    assert!(told.starts_with("1 row written to out.csv. The filter hides 499 more."), "{told}");
    let text = std::fs::read_to_string(path).unwrap();
    assert_eq!(text, "id,name,note\n424,Example 77,\"{\"\"a\"\":[1.0,2]}\"\n");
}

#[test]
fn a_whole_value_follows_its_cell() {
    let mut app = showing(9);
    app.keys("cmd-3 down down down right space");
    let value = |app: &mut App| {
        app.calm();
        app.look(|view, cx| {
            let value = view.results().read(cx).value()?.read(cx);
            Some(value.lines().first()?.to_string())
        })
    };
    assert_eq!(value(&mut app).as_deref(), Some("Example 2"));
    app.command("filter by this value");
    assert_eq!(value(&mut app).as_deref(), Some("Example 2"));
    app.at(0, 1);
    app.keys("cmd-f");
    app.type_text("nothing like it");
    app.command("filter results");
    app.command("filter results");
    app.calm();
    assert_eq!(app.rows(), Some(0));
    assert_eq!(value(&mut app), None, "there is no cell any more");
}

#[test]
fn without_rows_there_is_nothing_to_find() {
    let server = SampleServer::default();
    let one = SampleRows::new(&[("a", ValueKind::Integer)], vec![vec![Some("1".into())]]);
    answers(&server, QUERY, returning(one));
    let mut app = with_text(&server, QUERY);
    app.command("find in results");
    assert_eq!(app.told().unwrap(), "There are no rows to search.");
    app.keys("cmd-enter");
    app.over();
    app.command("find in results");
    app.type_text("1");
    app.found("1 match");
    // In the editor, Cmd+F searches there.
    app.keys("cmd-2 cmd-f");
    app.type_text("orders");
    assert_eq!(app.summary(), "1 match");
}
