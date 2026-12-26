//! Plans of PostgreSQL, whose JSON has kept its form since 9.0.

use serde_json::{Map, Value};

use crate::{
    Plan, Step,
    plan::{Measured, detail, named, number},
};

pub(super) fn statement(text: &str, measured: bool, generic: bool) -> String {
    let more = match (measured, generic) {
        (false, false) => "",
        (true, false) => ", ANALYZE",
        (false, true) => ", GENERIC_PLAN",
        // The server says that these do not go together.
        (true, true) => ", ANALYZE, GENERIC_PLAN",
    };
    format!("EXPLAIN (FORMAT JSON{more}) {text}")
}

pub(super) fn read(text: &str) -> Option<Plan> {
    // A rule can turn one statement into several.
    let answers: Vec<Map<String, Value>> = serde_json::from_str(text).ok()?;
    let mut steps = Vec::new();
    let mut notes = Vec::new();
    for answer in &answers {
        match answer.get("Plan") {
            Some(plan) => steps.push(step(plan.as_object()?)?),
            None => notes.push(Value::Object(answer.clone()).to_string()),
        }
        let more = answer.iter().filter(|(name, value)| *name != "Plan" && says_something(value));
        if answer.contains_key("Plan") {
            notes.extend(more.map(|(name, value)| detail(name, value)));
        }
    }
    (!steps.is_empty()).then(|| Plan::new(steps, notes))
}

/// Most of what a step has is the same everywhere: off, or nothing.
fn says_something(value: &Value) -> bool {
    match value {
        Value::Bool(value) => *value,
        Value::Array(values) => !values.is_empty(),
        Value::Object(values) => values.values().any(says_something),
        Value::Number(value) => value.as_f64() != Some(0.0),
        _ => true,
    }
}

fn step(part: &Map<String, Value>) -> Option<Step> {
    let word = |name: &str| part.get(name).and_then(Value::as_str);
    let value = |name: &str| part.get(name).and_then(number);
    let kind = word("Node Type")?;
    let steps = match part.get("Plans") {
        None => Vec::new(),
        Some(plans) => {
            plans.as_array()?.iter().map(|plan| step(plan.as_object()?)).collect::<Option<_>>()?
        }
    };
    let measured = Measured {
        rows: value("Actual Rows"),
        loops: value("Actual Loops"),
        time: value("Actual Total Time"),
    };
    let known = [
        "Node Type",
        "Plans",
        "Relation Name",
        "Alias",
        "Index Name",
        "Plan Rows",
        "Total Cost",
        "Actual Rows",
        "Actual Loops",
        "Actual Total Time",
    ];
    let more = part
        .iter()
        .filter(|(name, value)| !known.contains(&name.as_str()) && says_something(value));
    let read = word("Relation Name").or(word("CTE Name")).or(word("Function Name"));
    Some(Step {
        // `ModifyTable` says less than `Update`.
        operation: word("Operation").filter(|_| kind == "ModifyTable").unwrap_or(kind).to_owned(),
        object: named(read, word("Alias")),
        index: word("Index Name").map(str::to_owned),
        rows: value("Plan Rows"),
        cost: value("Total Cost"),
        measured: (measured != Measured::default()).then_some(measured),
        full_scan: kind == "Seq Scan",
        details: more.map(|(name, value)| detail(name, value)).collect(),
        steps,
        ..Step::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_parts_stay_as_text() {
        let text = r#"[{"Plan": {"Node Type": "ModifyTable", "Operation": "Update", "Plans": [
            {"Node Type": "Seq Scan", "Relation Name": "orders", "Alias": "o", "Total Cost": 9.5,
             "Disabled": false, "New Thing": {"a": 1}, "Sort Key": ["a", "b"]}]},
            "Planning Time": 0.5, "Triggers": []}]"#;
        let plan = read(text).unwrap();
        assert_eq!(plan.notes, ["Planning Time: 0.5"]);
        assert_eq!(plan.steps[0].operation, "Update");
        let scan = &plan.steps[0].steps[0];
        assert!(scan.full_scan && scan.most_expensive);
        assert_eq!(scan.object.as_deref(), Some("orders as o"));
        assert_eq!(scan.details, ["New Thing: {\"a\":1}", "Sort Key: a, b"]);
    }

    #[test]
    fn what_cannot_be_read_is_no_plan() {
        for text in ["", "[]", "{}", "[{}]", r#"[{"Plan": {}}]"#, r#"["Utility Statement"]"#] {
            assert_eq!(read(text), None, "{text}");
        }
    }
}
