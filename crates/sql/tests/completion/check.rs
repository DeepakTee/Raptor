//! Compares what an engine suggests with what a case expects.

use raptor_catalog::CatalogSnapshot;
use raptor_sql::{
    CompletionItem, CompletionList, CompletionRequest, CompletionTrigger, Diagnostic, Language,
};

use crate::format::{Case, Expect, Item};

/// The most entries a list may have.
const LIMIT: usize = 200;

/// Runs one case. The error names the case, its rules and everything that differs.
pub fn run(case: &Case, engine: &dyn Language, catalog: &CatalogSnapshot) -> Result<(), String> {
    let (problems, found) = match case.cursor {
        Some(cursor) => completion(case, cursor, engine, catalog),
        None => {
            let found = engine.diagnose(&case.sql, case.schema.as_deref(), catalog);
            (errors(case, &found), format!("{found:?}"))
        }
    };
    if problems.is_empty() {
        return Ok(());
    }
    let mut query = case.sql.clone();
    if let Some(cursor) = case.cursor {
        query.insert(cursor, '|');
    }
    Err(format!(
        "case `{}` ({})\n  rule: {}\n  query: {query}\n  {}\n  found: {found}",
        case.name,
        case.place,
        case.rules.join(", "),
        problems.join("\n  "),
    ))
}

fn ask(
    case: &Case,
    cursor: usize,
    trigger: CompletionTrigger,
    engine: &dyn Language,
    catalog: &CatalogSnapshot,
) -> CompletionList {
    let request = CompletionRequest {
        text: &case.sql,
        cursor,
        document_version: 7,
        catalog_version: catalog.version(),
        server_version: catalog.settings().version,
        current_schema: case.schema.as_deref(),
        recent: &case.recent,
        favorites: &[],
        trigger,
        cancelled: &|| false,
    };
    engine.complete(&request, catalog)
}

fn completion(
    case: &Case,
    cursor: usize,
    engine: &dyn Language,
    catalog: &CatalogSnapshot,
) -> (Vec<String>, String) {
    let list = ask(case, cursor, case.trigger, engine, catalog);
    let mut problems = always(case, cursor, &list, catalog);
    for expect in &case.expect {
        problems.extend(one(case, expect, &list).err());
    }
    // Where nothing is offered on request, typing must not open a popup either.
    if case.expect.contains(&Expect::NoPopup) && case.trigger == CompletionTrigger::Invoked {
        let typed = ask(case, cursor, CompletionTrigger::Typed, engine, catalog);
        if !typed.items.is_empty() {
            problems.push("expected no popup while typing".into());
        }
    }
    let mut found: Vec<_> = list.items.iter().take(12).map(|i| i.label.as_str()).collect();
    if list.items.len() > found.len() {
        found.push("...");
    }
    let inline = list.inline.as_deref().unwrap_or("none");
    (problems, format!("{} (inline: {inline})", found.join(", ")))
}

/// What must hold for every list, whatever the case expects.
fn always(
    case: &Case,
    cursor: usize,
    list: &CompletionList,
    catalog: &CatalogSnapshot,
) -> Vec<String> {
    let mut problems = Vec::new();
    if list.items.len() > LIMIT {
        problems.push(format!("{} entries, more than {LIMIT}", list.items.len()));
    }
    if list.document_version != 7 || list.catalog_version != catalog.version() {
        problems.push("the list has the wrong document or catalog version".into());
    }
    let replace = list.replace;
    if !list.items.is_empty()
        && (case.sql.get(replace.start..replace.end).is_none()
            || !(replace.start..=replace.end).contains(&cursor))
    {
        problems.push(format!("the replaced text {replace:?} does not hold the cursor"));
    }
    for (at, item) in list.items.iter().enumerate() {
        if list.items[..at].contains(item) {
            problems.push(format!("`{}` is listed twice", item.label));
        }
    }
    problems
}

fn is(wanted: &Item, item: &CompletionItem) -> bool {
    match wanted {
        Item::Label(label) => item.label == *label,
        Item::Kind(kind) => item.kind == *kind,
    }
}

fn show(items: &[Item]) -> String {
    let names: Vec<_> = items.iter().map(show_one).collect();
    names.join(", ")
}

fn show_one(item: &Item) -> String {
    match item {
        Item::Label(label) => label.clone(),
        Item::Kind(kind) => format!("[{kind:?}]"),
    }
}

/// Whether `items` starts with `wanted`, in order.
fn starts_with(items: &[CompletionItem], wanted: &[Item]) -> bool {
    items.len() >= wanted.len() && wanted.iter().zip(items).all(|(w, i)| is(w, i))
}

/// Checks that at least one of the entries called `wanted` has `text`.
fn some_entry(
    list: &CompletionList,
    wanted: &Item,
    what: &str,
    text: &str,
    matches: impl Fn(&CompletionItem) -> bool,
) -> Result<(), String> {
    let mut entries = list.items.iter().filter(|i| is(wanted, i)).peekable();
    if entries.peek().is_none() {
        return Err(format!("expected {}, which is not offered", show_one(wanted)));
    }
    if entries.any(matches) {
        return Ok(());
    }
    Err(format!("expected {} with {what} `{text}`", show_one(wanted)))
}

fn one(case: &Case, expect: &Expect, list: &CompletionList) -> Result<(), String> {
    let items = &list.items;
    let need = |ok: bool, problem: String| if ok { Ok(()) } else { Err(problem) };
    match expect {
        Expect::First(wanted) => {
            need(starts_with(items, wanted), format!("expected first: {}", show(wanted)))
        }
        Expect::Exactly(wanted) => need(
            items.len() == wanted.len() && starts_with(items, wanted),
            format!("expected exactly: {}", show(wanted)),
        ),
        Expect::Include(wanted) => {
            let missing: Vec<_> =
                wanted.iter().filter(|w| !items.iter().any(|i| is(w, i))).map(show_one).collect();
            need(missing.is_empty(), format!("missing: {}", missing.join(", ")))
        }
        Expect::Exclude(unwanted) => {
            let extra: Vec<_> =
                unwanted.iter().filter(|w| items.iter().any(|i| is(w, i))).map(show_one).collect();
            need(extra.is_empty(), format!("must not be offered: {}", extra.join(", ")))
        }
        Expect::Before(wanted) => {
            let places: Vec<_> =
                wanted.iter().map(|w| items.iter().position(|i| is(w, i))).collect();
            let ordered = places.iter().all(Option::is_some) && places.is_sorted();
            need(ordered, format!("expected in this order: {}", show(wanted)))
        }
        Expect::Inserts(item, text) => {
            some_entry(list, item, "inserted text", text, |i| i.insert == *text)
        }
        Expect::Result(item, text) => some_entry(list, item, "resulting query", text, |i| {
            let mut query = case.sql.clone();
            let range = list.replace.range();
            if query.get(range.clone()).is_some() {
                query.replace_range(range, &i.insert);
            }
            query == *text
        }),
        Expect::Detail(item, text) => some_entry(list, item, "detail", text, |i| {
            i.detail.as_ref().is_some_and(|d| d.contains(text.as_str()))
        }),
        Expect::Comment(item, text) => {
            some_entry(list, item, "comment", text, |i| i.comment.as_ref() == Some(text))
        }
        Expect::Kind(item, kind) => {
            some_entry(list, item, "kind", &format!("{kind:?}"), |i| i.kind == *kind)
        }
        Expect::Count(count) => {
            need(items.len() == *count, format!("expected {count} entries, not {}", items.len()))
        }
        Expect::NoPopup => need(items.is_empty(), "expected no popup".into()),
        Expect::Inline(text) => need(
            list.inline == *text,
            format!("expected inline text: {}", text.as_deref().unwrap_or("none")),
        ),
        Expect::Errors(_) => Ok(()),
    }
}

fn errors(case: &Case, found: &[Diagnostic]) -> Vec<String> {
    let mut found: Vec<_> = found
        .iter()
        .map(|d| (d.kind, case.sql.get(d.span.range()).unwrap_or("a bad range").to_owned()))
        .collect();
    found.sort_by_key(|(kind, text)| (format!("{kind:?}"), text.clone()));
    let mut problems = Vec::new();
    for expect in &case.expect {
        let Expect::Errors(wanted) = expect else { continue };
        let mut wanted = wanted.clone();
        wanted.sort_by_key(|(kind, text)| (format!("{kind:?}"), text.clone()));
        if wanted != found {
            problems.push(format!("expected errors: {wanted:?}"));
        }
    }
    problems
}

/// What the real engine offers in a case.
pub fn list(case: &Case, catalog: &CatalogSnapshot) -> CompletionList {
    let engine = crate::language(case, catalog);
    ask(case, case.cursor.unwrap_or_default(), case.trigger, &*engine, catalog)
}
