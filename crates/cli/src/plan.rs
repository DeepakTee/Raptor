//! Plans as lines of text.

use raptor_app::{Plan, PlanStep};

pub fn lines(plan: &Plan) -> String {
    let mut text = String::new();
    plan.steps.iter().for_each(|step| add(step, 0, &mut text));
    for note in &plan.notes {
        text.push_str(note);
        text.push('\n');
    }
    text
}

fn add(step: &PlanStep, depth: usize, text: &mut String) {
    let mut line = format!("{}{}", "  ".repeat(depth), step.operation);
    // Some servers name it in the operation already.
    let mut also = |word: &str, name: &Option<String>| {
        if let Some(name) = name.as_ref().filter(|name| !step.operation.contains(name.as_str())) {
            line += &format!(" {word} {name}");
        }
    };
    also("on", &step.object);
    also("using", &step.index);
    let mut facts = Vec::new();
    let mut fact = |name: &str, value: Option<f64>, unit: &str| {
        facts.extend(value.map(|value| format!("{name} {}{unit}", short(value))));
    };
    fact("rows", step.rows, "");
    fact("cost", step.cost, "");
    if let Some(measured) = step.measured {
        fact("real rows", measured.rows, "");
        fact("time", measured.time, " ms");
        fact("loops", measured.loops, "");
    }
    facts.extend(step.full_scan.then(|| "FULL SCAN".into()));
    facts.extend(step.most_expensive.then(|| "MOST EXPENSIVE".into()));
    if !facts.is_empty() {
        line += &format!("  ({})", facts.join(", "));
    }
    text.push_str(&line.replace('\n', " "));
    text.push('\n');
    step.steps.iter().for_each(|step| add(step, depth + 1, text));
}

/// Without digits that say nothing.
fn short(value: f64) -> String {
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_is_an_indented_list() {
        let scan = PlanStep {
            operation: "Table scan".into(),
            object: Some("orders".into()),
            rows: Some(1200.0),
            cost: Some(0.350_000_002),
            full_scan: true,
            most_expensive: true,
            ..PlanStep::default()
        };
        let sort = PlanStep { operation: "Sort".into(), steps: vec![scan], ..PlanStep::default() };
        let plan = Plan { steps: vec![sort], notes: vec!["Planning Time: 1".into()] };
        assert_eq!(
            lines(&plan),
            "Sort\n  Table scan on orders  (rows 1200, cost 0.35, FULL SCAN, MOST EXPENSIVE)\n\
             Planning Time: 1\n"
        );
    }
}
