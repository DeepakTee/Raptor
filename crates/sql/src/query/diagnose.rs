//! Finds tables and columns that certainly do not exist. Any doubt means
//! silence: a false error is worse than a missed one.

use std::collections::HashSet;

use raptor_catalog::{CatalogSnapshot, ObjectKind, ObjectView};

use super::{
    Dialect, Grammar,
    parser::{self, BlockKind, Clause, ColumnName, Input, Item, Origin, unquote},
    scope::{self, Relation, Scope},
};
use crate::{Diagnostic, DiagnosticKind, Span, Token, TokenKind, split::split_tokens};

/// Statements whose names are all read as tables and columns.
const CHECKED: &[&str] =
    &["SELECT", "WITH", "(", "TABLE", "INSERT", "REPLACE", "UPDATE", "DELETE", "MERGE", "EXPLAIN"];

/// Words that are no columns in some places, although they are not reserved.
const NOT_COLUMNS: &[&str] = &[
    "_ROWID",
    "DAY",
    "HOUR",
    "MICROSECOND",
    "MINUTE",
    "MONTH",
    "OFF",
    "QUARTER",
    "SECOND",
    "UNKNOWN",
    "WEEK",
    "YEAR",
];

pub(crate) fn diagnose(
    text: &str,
    current_schema: Option<&str>,
    catalog: &CatalogSnapshot,
    dialect: &dyn Dialect,
) -> Vec<Diagnostic> {
    let tokens = dialect.tokens(text);
    let statements: Vec<_> = split_tokens(text.len(), tokens.iter().copied())
        .into_iter()
        .map(|s| parser::whole(text, &tokens, s.extent, dialect.grammar()))
        .collect();
    let changed = changed_tables(text, &statements);
    let postgres = dialect.grammar() == Grammar::Postgres;
    if postgres && statements.iter().any(|s| sets_search_path(text, s)) {
        return Vec::new(); // names may mean something else then
    }
    let mut found = Vec::new();
    for (input, in_program) in statements.iter().zip(in_programs(text, &statements)) {
        // The variables of a stored program look like columns.
        if in_program || !(Words { text, tokens: &input.tokens }.is(0, CHECKED)) {
            continue;
        }
        let Some(scope) = scope::analyze(text, input, current_schema, catalog, dialect, &|| false)
        else {
            continue;
        };
        // Something was not understood, so the rest may be wrong as well.
        if scope.tree.gaps == 0 {
            check(&scope, catalog, dialect, &changed, &mut found);
        }
    }
    found
}

/// For each statement, whether it follows the beginning of a stored program whose end
/// has not come yet.
pub(super) fn in_programs(text: &str, statements: &[Input]) -> Vec<bool> {
    let mut inside = false;
    let mut found = Vec::with_capacity(statements.len());
    for input in statements {
        found.push(inside);
        let words = Words { text, tokens: &input.tokens };
        let count = input.tokens.len();
        inside = if inside {
            !(words.is(0, &["END"]) && count <= 2 && !names_a_block(text, input))
        } else {
            words.is(0, &["CREATE", "ALTER"])
                && (0..count).any(|at| words.is(at, &["BEGIN"]))
                && !words.is(count - 1, &["END"])
        };
    }
    found
}

pub(super) struct Words<'a> {
    pub text: &'a str,
    pub tokens: &'a [Token],
}

impl Words<'_> {
    pub fn piece(&self, at: usize) -> &str {
        self.tokens.get(at).map_or("", |t| &self.text[t.span.range()])
    }

    pub fn is(&self, at: usize, words: &[&str]) -> bool {
        words.iter().any(|w| self.piece(at).eq_ignore_ascii_case(w))
    }
}

/// `END IF` and the like, which close only a part of a stored program.
fn names_a_block(text: &str, input: &Input) -> bool {
    Words { text, tokens: &input.tokens }.is(1, &["IF", "CASE", "LOOP", "WHILE", "REPEAT"])
}

/// The names of tables that the document itself creates or changes, in small
/// letters. The catalog may not know them yet.
fn changed_tables(text: &str, statements: &[Input]) -> HashSet<String> {
    let mut found = HashSet::new();
    for input in statements {
        let words = Words { text, tokens: &input.tokens };
        for at in (1..input.tokens.len()).filter(|&at| words.is(at, &["INTO"])) {
            // `SELECT … INTO TEMP TABLE x`
            let next = (at + 1..at + 5)
                .find(|&n| !words.is(n, &["TEMP", "TEMPORARY", "UNLOGGED", "TABLE"]));
            if words.is(0, &["SELECT", "WITH"])
                && !words.is(at - 1, &["INSERT", "MERGE"])
                && let Some(next) = next
            {
                found.insert(unquote(words.piece(next)).to_lowercase());
            }
        }
        if !words.is(0, &["CREATE", "ALTER", "RENAME"]) {
            continue;
        }
        let Some(start) = (1..input.tokens.len()).find(|&at| words.is(at, &["TABLE", "VIEW"]))
        else {
            continue;
        };
        // Every name in it: an ALTER can also rename. Too many do no harm.
        for (at, token) in input.tokens.iter().enumerate().skip(start) {
            if matches!(token.kind, TokenKind::Word | TokenKind::QuotedName) {
                found.insert(unquote(words.piece(at)).to_lowercase());
            }
        }
    }
    found
}

fn check(
    scope: &Scope<'_>,
    catalog: &CatalogSnapshot,
    dialect: &dyn Dialect,
    changed: &HashSet<String>,
    found: &mut Vec<Diagnostic>,
) {
    let is_changed = |origin: &Origin<'_>| {
        let Origin::Table(names) = origin else { return false };
        names.last().is_some_and(|n| changed.contains(&n.text.to_lowercase()))
    };
    // Its columns may be about to change.
    let uncertain =
        scope.tree.blocks.iter().flat_map(|b| &b.sources).any(|s| is_changed(&s.origin));
    for (id, block) in scope.tree.blocks.iter().enumerate() {
        for (at, source) in block.sources.iter().enumerate() {
            let Origin::Table(names) = &source.origin else { continue };
            let Some(name) = names.last() else { continue };
            if matches!(scope.relation(id, at), Relation::Missing) && !is_changed(&source.origin) {
                let message = format!("There is no table `{}`.", name.text);
                add(found, name.span, DiagnosticKind::UnknownTable, message);
            }
        }
        if block.kind == BlockKind::Insert && !block.sources.is_empty() && !uncertain {
            for name in &block.listed {
                if has(scope, catalog, scope.relation(id, 0), &name.text) == Some(false) {
                    let message = format!("The table has no column `{}`.", name.text);
                    add(found, name.span, DiagnosticKind::UnknownColumn, message);
                }
            }
        }
    }
    if uncertain {
        return;
    }
    for column in &scope.tree.names {
        if let Some(name) = column.names.last()
            && is_missing(scope, catalog, column)
            && !(dialect.grammar() == Grammar::Postgres
                && may_be_row(scope, catalog, dialect, column))
        {
            let message = format!("No table in this query has a column `{}`.", name.text);
            add(found, name.span, DiagnosticKind::UnknownColumn, message);
        }
    }
}

fn add(found: &mut Vec<Diagnostic>, span: Span, kind: DiagnosticKind, message: String) {
    if !found.iter().rev().take(50).any(|d| d.span == span) {
        found.push(Diagnostic { span, kind, message });
    }
}

/// `SET search_path` or `set_config('search_path', …)`.
pub(super) fn sets_search_path(text: &str, input: &Input) -> bool {
    let words = Words { text, tokens: &input.tokens };
    (0..input.tokens.len()).any(|at| unquote(words.piece(at)).eq_ignore_ascii_case("search_path"))
        && !words.is(0, &["SHOW"])
}

/// Whether a name can also be a hidden column, a whole row as in `count(o)`, or a
/// function as in `o.total_price`.
fn may_be_row(
    scope: &Scope<'_>,
    catalog: &CatalogSnapshot,
    dialect: &dyn Dialect,
    column: &ColumnName<'_>,
) -> bool {
    let Some((name, qualifier)) = column.names.split_last() else { return false };
    if dialect.hidden_columns().contains(&&*name.text) {
        return true;
    }
    if qualifier.is_empty() {
        return scope.qualified_source(column.env.view, &column.names).is_some();
    }
    let is_function = |o: ObjectView<'_>| o.kind() == ObjectKind::Function && o.name() == name.text;
    catalog.schemas().any(|s| s.objects_with_prefix(&name.text).any(is_function))
}

/// Whether no source that a column could come from has it.
fn is_missing(scope: &Scope<'_>, catalog: &CatalogSnapshot, column: &ColumnName<'_>) -> bool {
    let Some((name, qualifier)) = column.names.split_last() else { return false };
    if !qualifier.is_empty() {
        // An unknown qualifier may be a schema or something being typed.
        let Some((block, at)) = scope.qualified_source(column.env.view, qualifier) else {
            return false;
        };
        return has(scope, catalog, scope.relation(block, at), &name.text) == Some(false);
    }
    if matches!(column.clause, Clause::Limit | Clause::Other | Clause::From)
        || NOT_COLUMNS.iter().any(|w| w.eq_ignore_ascii_case(&name.text))
    {
        return false;
    }
    for (depth, view) in scope.levels_from(column.env.view).enumerate() {
        let block = &scope.tree.blocks[view.block];
        // The end of a union sees only names of its result, and FROM may come later.
        if matches!(block.kind, BlockKind::Tail(_)) || (depth == 0 && block.sources.is_empty()) {
            return false;
        }
        let sees_aliases = depth > 0
            || matches!(column.clause, Clause::GroupBy | Clause::Having | Clause::OrderBy);
        let is_alias = |item: &Item<'_>| matches!(item, Item::Value { name: alias, .. } if alias.to_lowercase() == name.text.to_lowercase());
        if sees_aliases && block.items.iter().any(is_alias) {
            return false;
        }
        for (at, _) in scope.sources(view) {
            if has(scope, catalog, scope.relation(view.block, at), &name.text) != Some(false) {
                return false;
            }
        }
    }
    column.env.view.is_some()
}

/// Whether a source has a column. None if that is not known.
fn has(
    scope: &Scope<'_>,
    catalog: &CatalogSnapshot,
    relation: &Relation,
    name: &str,
) -> Option<bool> {
    if let Relation::Table(id) = relation
        && catalog.object_by_id(*id)?.column(name).is_some()
    {
        return Some(true);
    }
    let found = |output: &scope::Output| {
        output.columns.iter().any(|c| c.name.to_lowercase() == name.to_lowercase())
    };
    match relation {
        Relation::Query(output) if found(output) => Some(true),
        Relation::Query(output) => output.complete.then_some(false),
        Relation::Table(_) => scope.is_loaded(relation).then_some(false),
        Relation::Missing | Relation::Unknown => None,
    }
}

#[cfg(test)]
mod tests {
    use raptor_catalog::test_support::{shop_and_billing, snapshot};

    use crate::{Language, mysql::MySql};

    fn errors(text: &str) -> Vec<&str> {
        let catalog = snapshot(shop_and_billing());
        let found = MySql::default().diagnose(text, Some("shop"), &catalog);
        found.iter().map(|d| &text[d.span.range()]).collect()
    }

    #[test]
    fn variables_in_stored_programs_are_not_columns() {
        let program = "CREATE PROCEDURE p() BEGIN DECLARE v INT; \
                       SELECT total INTO v FROM orders; \
                       IF v > 1 THEN UPDATE orders SET total = v; END IF; \
                       SELECT v FROM orders; END; SELECT v FROM orders";
        assert_eq!(errors(program), ["v"], "only after the program");
        let delimited = format!(
            "DELIMITER //\n{}//\nDELIMITER ;\nSELECT v FROM orders",
            "CREATE PROCEDURE p() BEGIN DECLARE v INT; SELECT v FROM orders; END"
        );
        assert_eq!(errors(&delimited), ["v"]);
    }

    #[test]
    fn tables_that_the_document_changes_are_left_alone() {
        assert!(errors("ALTER TABLE orders ADD note TEXT; SELECT note FROM orders").is_empty());
        assert!(errors("CREATE TABLE a (b INT); INSERT INTO a (b) VALUES (1)").is_empty());
        assert!(errors("RENAME TABLE orders TO sales; SELECT * FROM sales").is_empty());
    }

    #[test]
    fn words_that_only_look_like_columns_are_left_alone() {
        for text in [
            "SELECT id FROM orders WHERE total IS UNKNOWN",
            "SELECT id FROM orders WHERE created_at > NOW() - INTERVAL (1 + 1) DAY",
            "SELECT total AS t FROM orders HAVING EXISTS (SELECT 1 FROM customers WHERE id = t)",
            "SELECT id FROM orders UNION SELECT id FROM customers ORDER BY whatever",
            "SELECT TIMESTAMPDIFF(DAY, created_at, NOW()) FROM orders",
            "SELECT id FROM orders LIMIT n",
            "INSERT INTO orders (id) SELECT id FROM customers ON DUPLICATE KEY UPDATE total = VALUES(total)",
        ] {
            assert!(errors(text).is_empty(), "{text}: {:?}", errors(text));
        }
    }
}
