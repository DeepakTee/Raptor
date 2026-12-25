//! Keeps `COVERAGE.md` complete: every rule in `rules.txt` has a case.

use std::{collections::BTreeSet, env, fmt::Write, fs};

use crate::{all_cases, folder};

#[test]
fn every_rule_has_a_case() {
    let rules = fs::read_to_string(folder().join("rules.txt")).expect("rules.txt can be read");
    let cases = all_cases();
    let mut list = String::from(
        "# Coverage\n\n\
         Which cases test each autocomplete rule in the PRD and TRD. Made from `rules.txt` and\n\
         the case files. After changing them, run:\n\n\
         ```bash\nUPDATE_COVERAGE=1 cargo test -p raptor-sql --test completion\n```\n",
    );
    let mut known = BTreeSet::new();
    let mut problems = Vec::new();
    for line in rules.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split(" | ");
        let (Some(id), Some(text)) = (parts.next(), parts.next()) else {
            problems.push(format!("a rule looks like `id | text`: {line}"));
            continue;
        };
        known.insert(id);
        let names: Vec<_> = cases
            .iter()
            .filter(|c| c.rules.iter().any(|r| r == id))
            .map(|c| c.name.as_str())
            .collect();
        let _ = write!(list, "\n## `{id}`\n\n{text}\n\n");
        // A third part says who tests a rule that this engine cannot.
        match parts.next() {
            Some(elsewhere) => {
                let _ = writeln!(list, "- Not here: {elsewhere}");
            }
            None if names.is_empty() => problems.push(format!("no case covers `{id}`")),
            None => {}
        }
        for name in names {
            let _ = writeln!(list, "- {name}");
        }
    }
    for case in &cases {
        for rule in case.rules.iter().filter(|r| !known.contains(r.as_str())) {
            problems.push(format!("{}: rules.txt has no `{rule}`", case.place));
        }
    }
    let mut names = BTreeSet::new();
    for case in cases.iter().filter(|c| !names.insert(c.name.as_str())) {
        problems.push(format!("{}: another case is called `{}`", case.place, case.name));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));

    let path = folder().join("COVERAGE.md");
    if env::var_os("UPDATE_COVERAGE").is_some() {
        fs::write(&path, &list).expect("COVERAGE.md can be written");
    }
    let saved = fs::read_to_string(&path).unwrap_or_default();
    assert!(saved == list, "COVERAGE.md is out of date; run this test with UPDATE_COVERAGE=1");
}
