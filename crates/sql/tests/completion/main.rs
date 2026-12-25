//! Runs the completion cases in `cases/`. `README.md` explains their format.

mod catalogs;
mod check;
mod coverage;
mod format;
mod proof;

use std::{env, fs, io::Write, path::PathBuf};

use format::Case;
use raptor_catalog::CatalogSnapshot;
use raptor_sql::{Language, mysql::MySql, postgres::Postgres};

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/completion")
}

/// Every case in every file, in file order.
fn all_cases() -> Vec<Case> {
    let mut files: Vec<_> = fs::read_dir(folder().join("cases"))
        .expect("the cases folder exists")
        .map(|entry| entry.expect("the cases folder can be read").path())
        .filter(|path| path.extension().is_some_and(|e| e == "txt"))
        .collect();
    files.sort();
    let mut cases = Vec::new();
    let mut errors = Vec::new();
    for path in files {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let text = fs::read_to_string(&path).expect("a case file is UTF-8 text");
        match format::parse(&name, &text) {
            Ok(found) => cases.extend(found),
            Err(found) => errors.extend(found),
        }
    }
    assert!(errors.is_empty(), "mistakes in the case files:\n{}", errors.join("\n"));
    cases
}

/// The language that a case is written in, as its server reads it.
fn language(case: &Case, catalog: &CatalogSnapshot) -> Box<dyn Language> {
    if case.postgres {
        Box::new(Postgres::new(catalog.settings()))
    } else {
        Box::new(MySql::new(catalog.settings()))
    }
}

/// Prints even when the test passes, which `println!` does not.
fn say(text: &str) {
    let _ = writeln!(std::io::stderr(), "{text}");
}

#[test]
fn completion_cases() {
    // CASE=text runs only the cases with that text in their name, pending or not.
    let wanted = env::var("CASE").ok();
    let (mut passed, mut pending, mut pending_passed) = (0, 0, 0);
    let mut failures = Vec::new();
    for case in all_cases() {
        if wanted.as_ref().is_some_and(|w| !case.name.contains(w.as_str())) {
            continue;
        }
        let catalog = catalogs::for_case(&case);
        let result = check::run(&case, &*language(&case, &catalog), &catalog);
        match result {
            Ok(()) if case.pending && wanted.is_none() => {
                pending += 1;
                pending_passed += 1;
            }
            Ok(()) => passed += 1,
            Err(_) if case.pending && wanted.is_none() => pending += 1,
            Err(problem) => failures.push(problem),
        }
    }
    say(&format!(
        "completion cases: {passed} passed, {} failed, {pending} pending \
         ({pending_passed} of those pass already)",
        failures.len()
    ));
    assert!(failures.is_empty(), "\n\n{}\n", failures.join("\n\n"));
    assert!(passed + pending > 0, "no case has that name");
}

#[test]
fn the_same_input_gives_the_same_output() {
    let wanted = ["columns of all joined tables", "linked tables first after a comma", "no from"];
    let cases: Vec<_> =
        all_cases().into_iter().filter(|c| wanted.contains(&c.name.as_str())).collect();
    assert_eq!(cases.len(), wanted.len());
    for case in cases {
        let first = check::list(&case, &catalogs::for_case(&case));
        for _ in 0..1_000 / wanted.len() + 1 {
            // A new catalog and engine each time, so no hash order can be shared.
            assert_eq!(check::list(&case, &catalogs::for_case(&case)), first, "{}", case.name);
        }
    }
}
