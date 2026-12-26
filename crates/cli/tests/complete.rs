//! Runs the real binary on cases from the PRD.

use std::process::{Command, Output};

fn run(arguments: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_raptor-cli"));
    command.args(arguments).output().expect("the tool starts")
}

/// The labels, as a program reading `--json` sees them.
fn labels(sql: &str) -> Vec<String> {
    let output = run(&["complete", "--catalog", "shop", "--json", sql]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let list: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
    let items = list["items"].as_array().expect("a list");
    items.iter().map(|i| i["label"].as_str().expect("a text").to_owned()).collect()
}

#[test]
fn the_tool_gives_the_prds_results() {
    assert_eq!(labels("SELECT c.| FROM customers c"), ["id", "name", "email"]);
    assert_eq!(labels("SELECT * FROM billing.|"), ["invoices"]);
    let joins = labels("SELECT * FROM orders o JOIN |");
    assert_eq!(joins[..3], ["customers", "order_items", "invoices"]);
    let on = labels("SELECT * FROM orders o JOIN customers c ON |");
    assert_eq!(on[0], "o.customer_id = c.id");
    let values = labels("SELECT * FROM orders WHERE status = |");
    assert_eq!(values[..3], ["'new'", "'paid'", "'sent'"]);
    let cte = labels("WITH t AS (SELECT id AS cid FROM customers) SELECT t.| FROM t");
    assert_eq!(cte, ["cid"]);
}

#[test]
fn the_table_shows_type_and_owner() {
    let output = run(&["complete", "--catalog", "shop", "SELECT * FROM orders o JOIN inv|"]);
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next().unwrap_or_default();
    assert_eq!(line.split_whitespace().collect::<Vec<_>>(), ["invoices", "table", "billing"]);
}

#[test]
fn define_says_what_a_name_stands_for() {
    for (sql, expected) in [
        ("SELECT o.to|tal FROM orders o", "column shop.orders.total"),
        ("SELECT * FROM billing.inv|oices", "table billing.invoices"),
        ("SELECT o|.total\nFROM orders o", "o at line 2, column 13"),
    ] {
        let output = run(&["define", "--catalog", "shop", sql]);
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), expected);
    }
    let output = run(&["define", "--catalog", "shop", "SELECT * FROM noth|ing"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("not certain"));
}

#[test]
fn mistakes_on_the_command_line_are_explained() {
    for (arguments, expected) in [
        (&["nonsense"][..], "no command `nonsense`"),
        (&["complete", "--catalog", "shop", "SELECT 1"], "Mark the cursor"),
        (&["complete", "SELECT |"], "Choose one of"),
        (&["complete", "--uri", "mysql://a:b@h", "|"], "Leave the password out"),
        (&["complete", "--catalog"], "needs a value"),
        (&["complete", "--catalog", "nope", "|"], "sample catalogs are"),
    ] {
        let output = run(arguments);
        assert_eq!(output.status.code(), Some(2));
        let text = String::from_utf8_lossy(&output.stderr);
        assert!(text.contains(expected), "{arguments:?}: {text}");
    }
}
