//! What the text says about the rows behind a result's columns (ORG-3).

use super::{
    Dialect,
    parser::{self, Name, Origin, Source, Tree},
};
use crate::{RowSource, split::split_tokens};

pub(crate) fn row_source(
    statement: &str,
    table: &str,
    alias: Option<&str>,
    dialect: &dyn Dialect,
) -> RowSource {
    let doubt = if alias.is_some() { RowSource::Unknown } else { RowSource::Several };
    let tokens = dialect.tokens(statement);
    let extents = split_tokens(statement.len(), tokens.iter().copied());
    let [extent] = &extents[..] else { return doubt };
    let input = parser::whole(statement, &tokens, extent.extent, dialect.grammar());
    if input.too_large {
        return doubt;
    }
    let tree = parser::parse(statement, &input);
    // Something was not understood, so the rest may be wrong as well.
    if tree.gaps > 0 {
        return doubt;
    }
    let sources = || tree.blocks.iter().flat_map(|block| &block.sources);
    let reads_table = |source: &Source<'_>| {
        matches!(&source.origin, Origin::Table(names) if last(names, table))
            && !is_cte(&tree, source)
    };
    let Some(alias) = alias else {
        let reads = sources().filter(|source| reads_table(source)).count();
        // Whatever reads a CTE twice also reads its tables twice.
        let reads_cte = |source: &&Source<'_>, name: &str| matches!(&source.origin, Origin::Table(names) if last(names, name));
        let shared = tree
            .ctes
            .iter()
            .any(|cte| sources().filter(|s| reads_cte(s, &cte.name.text)).nth(1).is_some());
        return if reads == 1 && !shared { RowSource::One } else { RowSource::Several };
    };
    let mut called = sources().filter(|source| is_called(source, alias)).peekable();
    let certain = called.peek().is_some()
        && called.all(|source| reads_table(source) && source.columns.is_empty());
    if certain { RowSource::One } else { RowSource::Unknown }
}

/// Compares names without case. That finds too many rather than too few, and then
/// the answer is a doubt.
fn same(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
}

fn last(names: &[Name<'_>], name: &str) -> bool {
    names.last().is_some_and(|last| same(&last.text, name))
}

/// Whether columns of a source can have this name in front of them.
fn is_called(source: &Source<'_>, name: &str) -> bool {
    match (&source.alias, &source.origin) {
        (Some(alias), _) => same(&alias.text, name),
        (None, Origin::Table(names)) => last(names, name),
        (None, _) => false,
    }
}

/// Whether a source could be a CTE, wherever that is written.
fn is_cte(tree: &Tree<'_>, source: &Source<'_>) -> bool {
    let Origin::Table(names) = &source.origin else { return false };
    let [name] = &names[..] else { return false };
    tree.ctes.iter().any(|cte| same(&cte.name.text, &name.text))
}

#[cfg(test)]
mod tests {
    use crate::{
        Language,
        RowSource::{self, *},
        mysql::MySql,
        postgres::Postgres,
    };

    fn check(language: &dyn Language, alias: Option<&str>, cases: &[(&str, RowSource)]) {
        for (text, expected) in cases {
            assert_eq!(language.row_source(text, "orders", alias), *expected, "{text}");
        }
    }

    /// The server sends the table behind a derived table, but the name that the
    /// column has in there.
    #[test]
    fn with_an_alias_the_table_must_stand_right_there() {
        let columns = "SELECT customer_id AS id FROM orders";
        check(
            &MySql::default(),
            Some("o"),
            &[
                ("SELECT o.id FROM orders o", One),
                ("SELECT O.id FROM shop.`orders` AS `O` WHERE o.id = 1 ORDER BY 1 LIMIT 3", One),
                ("SELECT o.id, p.id FROM orders o JOIN orders p USING (id)", One),
                ("SELECT o.id FROM orders o WHERE id IN (SELECT o.id FROM orders o)", One),
                ("WITH r AS (SELECT 1) SELECT o.id FROM orders o JOIN r", One),
                (&format!("SELECT o.id FROM ({columns}) o"), Unknown),
                (&format!("SELECT o.id FROM ({columns} o) o"), Unknown),
                (&format!("WITH o AS ({columns}) SELECT id FROM o"), Unknown),
                (&format!("WITH c AS ({columns}) SELECT o.id FROM c o"), Unknown),
                (&format!("WITH c AS ({columns} o) SELECT o.id FROM c AS o"), Unknown),
                (&format!("WITH orders AS ({columns}) SELECT o.id FROM orders o"), Unknown),
                (&format!("WITH orders AS ({columns}) SELECT o.id FROM shop.orders o"), One),
                ("SELECT o.id FROM customers o", Unknown),
                ("SELECT id FROM orders", Unknown),
                ("CALL report()", Unknown),
                ("SELECT o.id FROM orders o ) ( oops", Unknown),
                ("SELECT o.id FROM orders o; SELECT 1", Unknown),
                ("", Unknown),
            ],
        );
        check(
            &MySql::default(),
            Some("orders"),
            &[
                ("SELECT id FROM shop.orders", One),
                (&format!("SELECT id FROM ({columns}) orders"), Unknown),
                (&format!("WITH orders AS ({columns}) SELECT id FROM orders"), Unknown),
            ],
        );
    }

    #[test]
    fn without_an_alias_the_table_may_be_read_only_once() {
        check(
            &Postgres::default(),
            None,
            &[
                ("SELECT id, status FROM orders", One),
                ("SELECT o.id FROM shop.orders o JOIN customers c ON c.id = o.customer_id", One),
                ("SELECT x.id FROM (SELECT * FROM orders) x", One),
                ("WITH c AS (SELECT * FROM orders) SELECT id FROM c", One),
                ("SELECT a.id, b.status FROM orders a JOIN orders b ON a.id <> b.id", Several),
                ("WITH c AS (SELECT * FROM orders) SELECT a.id, b.id FROM c a, c b", Several),
                ("SELECT id FROM orders WHERE id IN (SELECT id FROM \"orders\")", Several),
                ("UPDATE orders SET status = 'x' RETURNING id", One),
                ("SELECT id FROM paid", Several),
                ("SELECT id FROM orders ) ( oops", Several),
            ],
        );
    }
}
