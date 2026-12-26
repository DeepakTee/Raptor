//! Plans of MySQL. There are three forms: the JSON of 8.0 and 8.4, the JSON that
//! newer servers prefer, and the text of `EXPLAIN ANALYZE`.

use serde_json::{Map, Value};

use crate::{
    Plan, Step,
    plan::{Measured, detail, named, number},
};

/// What the server says about a step that it knows nothing about.
const UNKNOWN: &str = "<not executable";
/// More than any real plan has.
const DEEPEST: usize = 200;

pub(super) fn statement(text: &str, measured: bool) -> String {
    // No server writes a measured plan as JSON without a setting of the session.
    let how = if measured { "ANALYZE" } else { "FORMAT=JSON" };
    format!("EXPLAIN {how} {text}")
}

pub(super) fn read(text: &str) -> Option<Plan> {
    if text.trim_start().starts_with("->") {
        return Some(Plan::new(vec![tree(text)?], vec![]));
    }
    let answer: Map<String, Value> = serde_json::from_str(text).ok()?;
    let step = match (answer.get("query_plan"), answer.get("query_block")) {
        (Some(Value::Object(plan)), _) => new(plan)?,
        (None, Some(Value::Object(block))) => old("query_block", block),
        _ => return None,
    };
    let known = ["query", "query_plan", "query_block", "query_type", "json_schema_version"];
    let notes = answer.iter().filter(|(name, _)| !known.contains(&name.as_str()));
    Some(Plan::new(vec![step], notes.map(|(name, value)| detail(name, value)).collect()))
}

/// The JSON of 8.0 and 8.4, where each part is an object under its own name.
fn old(name: &str, part: &Map<String, Value>) -> Step {
    let words = name.replace('_', " ");
    let mut step = Step { operation: capital(&words), ..Step::default() };
    let is = |name: &str| part.get(name).and_then(Value::as_bool) == Some(true);
    let change = ["insert", "replace", "update", "delete"].into_iter().find(|name| is(name));
    for (name, value) in part {
        match (name.as_str(), value) {
            ("table_name", Value::String(name)) => step.object = Some(name.clone()),
            ("key", Value::String(name)) => step.index = Some(name.clone()),
            ("rows_examined_per_scan", _) => step.rows = number(value),
            ("access_type", Value::String(access)) => {
                step.operation = match access.as_str() {
                    // It is written to, and not read.
                    _ if matches!(change, Some("insert" | "replace")) => "Write rows".into(),
                    "ALL" => "Table scan".into(),
                    "index" => "Full index scan".into(),
                    "range" => "Index range scan".into(),
                    "ref" | "ref_or_null" => "Index lookup".into(),
                    "eq_ref" => "Unique index lookup".into(),
                    "const" | "system" => "Single row".into(),
                    other => capital(&other.replace('_', " ")),
                };
            }
            ("cost_info", Value::Object(costs)) => {
                let cost = |name: &str| costs.get(name).and_then(number);
                step.cost = cost("prefix_cost").or(cost("query_cost"));
                step.own_cost = match (cost("read_cost"), cost("eval_cost")) {
                    (Some(read), Some(eval)) => Some(read + eval),
                    _ => cost("sort_cost"),
                };
                let known = ["prefix_cost", "query_cost"];
                let more = costs.iter().filter(|(name, _)| !known.contains(&name.as_str()));
                step.details.extend(more.map(|(name, value)| detail(name, value)));
            }
            ("insert" | "replace" | "update" | "delete", Value::Bool(true)) => {}
            (_, Value::Object(part)) => step.steps.push(old(name, part)),
            (_, Value::Array(parts)) if parts.iter().any(Value::is_object) => {
                let mut below: Vec<_> = parts.iter().map(|part| one_of(name, part)).collect();
                match below.len() {
                    1 => step.steps.append(&mut below),
                    _ => step.steps.push(Step {
                        operation: capital(&name.replace('_', " ")),
                        steps: below,
                        ..Step::default()
                    }),
                }
            }
            _ => step.details.push(detail(name, value)),
        }
    }
    let all = part.get("access_type").and_then(Value::as_str) == Some("ALL");
    let inner = part.contains_key("materialized_from_subquery")
        || step.object.as_ref().is_some_and(|name| name.starts_with('<'));
    step.full_scan = all && !inner && !matches!(change, Some("insert" | "replace"));
    if let Some(change) = change {
        step.operation = format!("{}: {}", capital(change), step.operation);
    }
    step
}

/// One of several parts, such as `{"table": {…}}`.
fn one_of(name: &str, part: &Value) -> Step {
    match part {
        Value::Object(part) => match part.iter().next() {
            Some((name, Value::Object(only))) if part.len() == 1 => old(name, only),
            _ => old(name, part),
        },
        other => Step { operation: detail(name, other), ..Step::default() },
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

/// The JSON of newer servers, where each step names itself.
fn new(part: &Map<String, Value>) -> Option<Step> {
    let word = |name: &str| part.get(name).and_then(Value::as_str);
    let value = |name: &str| part.get(name).and_then(number);
    let operation = word("operation").filter(|text| !text.starts_with(UNKNOWN))?.to_owned();
    let steps = match part.get("inputs") {
        None => Vec::new(),
        Some(Value::Array(inputs)) => {
            inputs.iter().map(|input| new(input.as_object()?)).collect::<Option<_>>()?
        }
        Some(_) => return None,
    };
    let measured = Measured {
        rows: value("actual_rows"),
        loops: value("actual_loops"),
        time: value("actual_last_row_ms"),
    };
    let known = [
        "operation",
        "inputs",
        "alias",
        "table_name",
        "index_name",
        "estimated_rows",
        "estimated_total_cost",
        "actual_rows",
        "actual_loops",
        "actual_last_row_ms",
    ];
    let more = part.iter().filter(|(name, _)| !known.contains(&name.as_str()));
    Some(Step {
        operation,
        object: named(word("table_name"), word("alias")),
        index: word("index_name").map(str::to_owned),
        rows: value("estimated_rows"),
        cost: value("estimated_total_cost"),
        measured: (measured != Measured::default()).then_some(measured),
        // A result inside the statement belongs to no schema.
        full_scan: word("access_type") == Some("table") && part.contains_key("schema_name"),
        details: more.map(|(name, value)| detail(name, value)).collect(),
        steps,
        ..Step::default()
    })
}

/// The text of `EXPLAIN ANALYZE`: a step on each line, below the one that it
/// belongs to.
fn tree(text: &str) -> Option<Step> {
    // The steps that can still get others.
    let mut open = Vec::<Step>::new();
    let close = |open: &mut Vec<Step>, depth: usize| {
        while open.len() > depth.max(1) {
            let Some(mut step) = open.pop() else { break };
            step.full_scan &= step.steps.is_empty();
            if let Some(above) = open.last_mut() {
                above.steps.push(step);
            }
        }
    };
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let words = line.trim_start();
        let Some(words) = words.strip_prefix("-> ") else {
            // A condition can hold a line break.
            open.last_mut()?.details.push(words.to_owned());
            continue;
        };
        let depth = (line.len() - line.trim_start().len()) / 4;
        if depth > open.len() || depth > DEEPEST || (depth == 0 && !open.is_empty()) {
            return None;
        }
        close(&mut open, depth);
        open.push(tree_line(words)?);
    }
    close(&mut open, 0);
    let mut step = open.pop()?;
    step.full_scan &= step.steps.is_empty();
    Some(step)
}

fn tree_line(line: &str) -> Option<Step> {
    if line.starts_with(UNKNOWN) {
        return None;
    }
    let numbers = line
        .rfind("  (cost=")
        .or_else(|| line.rfind("  (actual time="))
        .or_else(|| line.rfind("  (never executed)"));
    let (operation, numbers) = line.split_at(numbers.unwrap_or(line.len()));
    let (estimated, measured) = match numbers.find("(actual time=") {
        Some(at) => numbers.split_at(at),
        None => (numbers, ""),
    };
    // Of `a..b`, the second is for all rows.
    let after = |text: &str, name: &str| {
        let value = &text[text.find(name)? + name.len()..];
        let value = value.split([' ', ')']).next()?;
        value.rsplit("..").next()?.parse::<f64>().ok()
    };
    // `Index lookup on t using by_day (day = '…')`
    let place = [" scan on ", " lookup on "].iter().find_map(|w| Some(operation.split_once(w)?.1));
    let mut place = place.unwrap_or_default().split(' ');
    let object = place.next().filter(|name| !name.is_empty()).map(str::to_owned);
    let index = (place.next() == Some("using")).then(|| place.next()).flatten();
    let measured = if numbers.contains("(never executed)") {
        Some(Measured { rows: Some(0.0), loops: Some(0.0), time: None })
    } else {
        (!measured.is_empty()).then(|| Measured {
            rows: after(measured, " rows="),
            loops: after(measured, " loops="),
            time: after(measured, "time="),
        })
    };
    Some(Step {
        operation: operation.trim_end().to_owned(),
        // Not final: a result inside the statement has steps below.
        full_scan: operation.starts_with("Table scan on ")
            && object.as_ref().is_some_and(|name| !name.starts_with('<')),
        object,
        index: index.map(str::to_owned),
        rows: after(estimated, " rows="),
        cost: after(estimated, "(cost="),
        measured,
        ..Step::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_measured_plan_is_read_from_its_text() {
        let text = "\
-> Sort: n  (actual time=9.1..9.2 rows=2 loops=1)
    -> Nested loop inner join  (cost=1.15 rows=2) (actual time=0.09..8.5 rows=2 loops=1)
        -> Filter: (u.a = 'x\ny')  (cost=0.45 rows=2) (actual time=0.04..0.05 rows=2 loops=1)
            -> Table scan on u  (cost=0.45 rows=2e+6) (actual time=0.01..0.04 rows=2 loops=1)
        -> Index lookup on t using by_a (a=u.a)  (cost=0.1..0.3 rows=1) (never executed)
";
        let plan = read(text).unwrap();
        let join = &plan.steps[0].steps[0];
        assert!(join.most_expensive);
        assert_eq!(join.measured.unwrap().time, Some(8.5));
        let scan = &join.steps[0].steps[0];
        assert!(scan.full_scan && !join.full_scan);
        assert_eq!((scan.object.as_deref(), scan.rows), (Some("u"), Some(2e6)));
        assert_eq!(
            join.steps[0].details,
            ["y')  (cost=0.45 rows=2) (actual time=0.04..0.05 rows=2 loops=1)"]
        );
        let lookup = &join.steps[1];
        assert_eq!((lookup.object.as_deref(), lookup.index.as_deref()), (Some("t"), Some("by_a")));
        assert_eq!((lookup.cost, lookup.measured.unwrap().loops), (Some(0.3), Some(0.0)));
    }

    #[test]
    fn unknown_parts_stay_as_text() {
        let text = r#"{"query_block": {"select_id": 1, "message": "Hi", "new_operation": {
            "table": {"table_name": "t", "access_type": "ALL", "news": [1, 2], "strange": true}}}}"#;
        let plan = read(text).unwrap();
        assert_eq!(plan.steps[0].details, ["message: Hi", "select id: 1"]);
        let new = &plan.steps[0].steps[0];
        assert_eq!(new.operation, "New operation");
        assert!(new.steps[0].full_scan);
        assert_eq!(new.steps[0].details, ["news: 1, 2", "strange: true"]);
    }

    #[test]
    fn what_cannot_be_read_is_no_plan() {
        for text in [
            "",
            "->",
            "{}",
            "[]",
            "{\"query_plan\": {\"operation\": \"<not executable by iterator executor>\"}}",
            "{\"query_plan\": {\"operation\": \"a\", \"inputs\": [1]}}",
            "-> <not executable by iterator executor>\n",
            "-> a\n        -> b",
            "-> a\n-> b",
            "{\"query_block\": {",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
        let deep = "{\"a\":".repeat(500);
        assert_eq!(read(&format!("{{\"query_block\":{deep}")), None);
    }
}
