//! The plan of a statement, in a form that belongs to no database (EXP-1).

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How a server runs a statement.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// Usually one step, which has the others in it.
    pub steps: Vec<Step>,
    /// What the server says about the plan as a whole, such as the planning time.
    pub notes: Vec<String>,
}

/// One step of a plan.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// What it does, in the server's words.
    pub operation: String,
    /// The table or whatever else it reads or changes.
    pub object: Option<String>,
    /// The index that it uses.
    pub index: Option<String>,
    /// The rows that the server expects.
    pub rows: Option<f64>,
    /// The estimated cost, with the steps below. Each server has its own unit.
    pub cost: Option<f64>,
    /// The estimated cost of this step alone, if the server says so.
    pub own_cost: Option<f64>,
    /// What really happened, if the statement ran.
    pub measured: Option<Measured>,
    /// It reads all of a table.
    pub full_scan: bool,
    /// No other step takes more, by the time if it was measured, or by the cost.
    pub most_expensive: bool,
    /// Everything else that the server says about it, as text (EXP-3).
    pub details: Vec<String>,
    /// The steps that it gets its rows from.
    pub steps: Vec<Step>,
}

/// What a step did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    /// Rows, each time it ran.
    pub rows: Option<f64>,
    /// How often it ran.
    pub loops: Option<f64>,
    /// Milliseconds until its last row, each time it ran, with the steps below.
    pub time: Option<f64>,
}

impl fmt::Debug for Plan {
    /// Leaves out names and conditions (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Plan").field("steps", &self.steps.len()).finish_non_exhaustive()
    }
}

impl fmt::Debug for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Step").field("steps", &self.steps.len()).finish_non_exhaustive()
    }
}

impl Plan {
    /// Finishes a plan that an engine has read.
    pub(crate) fn new(steps: Vec<Step>, notes: Vec<String>) -> Self {
        let mut plan = Self { steps, notes };
        plan.mark_most_expensive();
        plan
    }

    fn mark_most_expensive(&mut self) {
        let mut all = Vec::new();
        self.steps.iter().for_each(|step| list(step, &mut all));
        let time = all.iter().any(|step| step.time().is_some());
        let own = all.iter().map(|step| step.own(time));
        // The first of equals.
        let most = own.enumerate().fold(None, |most: Option<(usize, f64)>, (at, own)| match most {
            Some((_, before)) if before >= own => most,
            _ => Some((at, own)),
        });
        // Where there is one step, it says nothing.
        if let Some((at, own)) = most.filter(|_| all.len() > 1)
            && own > 0.0
        {
            let mut left = at;
            self.steps.iter_mut().find_map(|step| nth(step, &mut left)).into_iter().for_each(
                |step| {
                    step.most_expensive = true;
                },
            );
        }
    }
}

/// A step and those below, from top to bottom.
fn list<'a>(step: &'a Step, all: &mut Vec<&'a Step>) {
    all.push(step);
    step.steps.iter().for_each(|step| list(step, all));
}

fn nth<'a>(step: &'a mut Step, left: &mut usize) -> Option<&'a mut Step> {
    if *left == 0 {
        return Some(step);
    }
    *left -= 1;
    step.steps.iter_mut().find_map(|step| nth(step, left))
}

impl Step {
    /// The operation with its table and index, which some servers name in the
    /// operation already.
    pub fn label(&self) -> String {
        let mut label = self.operation.clone();
        for (word, name) in [("on", &self.object), ("using", &self.index)] {
            if let Some(name) = name.as_ref().filter(|name| !self.operation.contains(&***name)) {
                label.push_str(&format!(" {word} {name}"));
            }
        }
        label
    }

    /// The time of all loops together.
    fn time(&self) -> Option<f64> {
        let measured = self.measured?;
        Some(measured.time? * measured.loops.unwrap_or(1.0))
    }

    /// The time or cost with the steps below, as far as it is known.
    fn total(&self, time: bool) -> f64 {
        let known = if time { self.time() } else { self.cost };
        known.unwrap_or_else(|| self.steps.iter().map(|step| step.total(time)).sum())
    }

    /// Without the steps below.
    fn own(&self, time: bool) -> f64 {
        if let (false, Some(own)) = (time, self.own_cost) {
            return own;
        }
        let below: f64 = self.steps.iter().map(|step| step.total(time)).sum();
        (self.total(time) - below).max(0.0)
    }
}

/// Writes something that has no field of its own as `name: value`.
pub(crate) fn detail(name: &str, value: &Value) -> String {
    format!("{}: {}", name.replace('_', " "), text(value))
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(values) if !values.iter().any(Value::is_object) => {
            values.iter().map(text).collect::<Vec<_>>().join(", ")
        }
        other => other.to_string(),
    }
}

/// A number, which some servers write as text.
pub(crate) fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.parse().ok()).filter(|n| n.is_finite())
}

/// A name, and the other name that the statement gives it.
pub(crate) fn named(name: Option<&str>, alias: Option<&str>) -> Option<String> {
    match (name, alias) {
        (Some(name), Some(alias)) if name != alias => Some(format!("{name} as {alias}")),
        (name, alias) => name.or(alias).map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(cost: Option<f64>, steps: Vec<Step>) -> Step {
        Step { cost, steps, ..Step::default() }
    }

    fn marked(plan: &Plan) -> Vec<bool> {
        let mut all = Vec::new();
        plan.steps.iter().for_each(|step| list(step, &mut all));
        all.iter().map(|step| step.most_expensive).collect()
    }

    #[test]
    fn the_most_expensive_step_counts_without_those_below() {
        let plan = |steps| Plan::new(steps, vec![]);
        let below = vec![step(Some(3.0), vec![]), step(Some(6.0), vec![])];
        assert_eq!(marked(&plan(vec![step(Some(10.0), below)])), [false, false, true]);
        // Without a cost, a step passes on what is below.
        let hidden = step(None, vec![step(Some(9.0), vec![])]);
        assert_eq!(marked(&plan(vec![step(Some(10.0), vec![hidden])])), [false, false, true]);
        assert_eq!(marked(&plan(vec![step(Some(1.0), vec![])])), [false]);
        assert_eq!(marked(&plan(vec![step(None, vec![step(None, vec![])])])), [false, false]);
        assert_eq!(marked(&plan(vec![])), [false; 0]);
    }

    #[test]
    fn a_measured_time_counts_for_every_loop_and_before_the_cost() {
        let timed = |time, loops, steps| Step {
            cost: Some(100.0 - time),
            measured: Some(Measured { rows: None, loops: Some(loops), time: Some(time) }),
            steps,
            ..Step::default()
        };
        let plan = timed(10.0, 1.0, vec![timed(3.0, 1.0, vec![]), timed(0.5, 10.0, vec![])]);
        assert_eq!(marked(&Plan::new(vec![plan], vec![])), [false, false, true]);
    }
}
