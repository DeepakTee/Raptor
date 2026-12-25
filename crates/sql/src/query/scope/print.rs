//! Writes a scope in words. Shows names from the text, so never log it (SEC-2).

use std::fmt;

use super::{
    super::parser::{BlockKind, Clause, Name, Origin, Position, Source, TableUse},
    Column, Output, Relation, Scope,
};

impl fmt::Display for Scope<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "at: {}", position(self.position()))?;
        if !self.typed.prefix.is_empty() || self.typed.quoted {
            let quoted = if self.typed.quoted { " in quotes" } else { "" };
            writeln!(f, "typed: {}{quoted}", self.typed.prefix)?;
        }
        let Some(cursor) = &self.tree.cursor else { return Ok(()) };
        if !cursor.qualifier.is_empty() {
            write!(f, "of: {}", dotted(&cursor.qualifier))?;
            match self.qualified_source(cursor.env.view, &cursor.qualifier) {
                Some((block, at)) => {
                    let source = &self.tree.blocks[block].sources[at];
                    writeln!(f, " = {}", self.source(block, at, source))?;
                }
                None => writeln!(f)?,
            }
        }
        for (depth, level) in self.levels().enumerate() {
            let sources: Vec<_> =
                self.sources(level).map(|(at, s)| self.source(level.block, at, s)).collect();
            let label = if depth == 0 { "sees" } else { "outer" };
            let kind = match self.tree.blocks[level.block].kind {
                BlockKind::Select => "select",
                BlockKind::Tail(_) => "end of query",
                BlockKind::Insert => "insert",
                BlockKind::Update => "update",
                BlockKind::Delete => "delete",
            };
            let sources = if sources.is_empty() { "nothing".into() } else { sources.join(", ") };
            writeln!(f, "{label}: {sources} [{kind}]")?;
            let listed = &self.tree.blocks[level.block].listed;
            if depth == 0 && !listed.is_empty() {
                let listed: Vec<_> = listed.iter().map(|n| &*n.text).collect();
                writeln!(f, "listed: {}", listed.join(", "))?;
            }
        }
        if let (Position::UsingColumn(merge), Some(view)) = (&cursor.position, cursor.env.view)
            && let Some(merge) = self.tree.blocks[view.block].merges.get(*merge)
        {
            let common = self.common_columns(view.block, merge.left, merge.right);
            writeln!(f, "common: {}", names(&common))?;
        }
        if let (Position::Star, Some(view)) = (&cursor.position, cursor.env.view) {
            let star = self.star(view.block, &cursor.qualifier);
            let columns = star.columns.into_iter().map(|(_, column)| column).collect();
            writeln!(f, "stands for: {}", output(&Output { columns, complete: star.complete }))?;
        }
        let aliases = self.select_aliases();
        if !aliases.is_empty() {
            writeln!(f, "aliases: {}", aliases.join(", "))?;
        }
        let ctes = self.visible_ctes();
        if !ctes.is_empty() {
            let ctes: Vec<_> = ctes
                .into_iter()
                .map(|id| {
                    let columns = self.cte_output(id);
                    let columns = columns.map_or("(…)".into(), |o| output(&o));
                    format!("{} {columns}", self.tree.ctes[id].name.text)
                })
                .collect();
            writeln!(f, "ctes: {}", ctes.join(", "))?;
        }
        if self.tree.gaps > 0 {
            writeln!(f, "gaps: {}", self.tree.gaps)?;
        }
        Ok(())
    }
}

impl Scope<'_> {
    fn source(&self, block: usize, at: usize, source: &Source<'_>) -> String {
        let relation = self.relation(block, at);
        let mut text = String::new();
        if let Some(alias) = &source.alias {
            text = format!("{} = ", alias.text);
        }
        text += &match &source.origin {
            Origin::Table(names) => dotted(names),
            Origin::Derived(_) => "query".into(),
            Origin::Function => "function".into(),
            Origin::NewRow => "new row".into(),
            Origin::Excluded => "excluded row".into(),
        };
        match relation {
            Relation::Missing => text += " missing",
            Relation::Unknown => text += " unknown",
            _ => text = format!("{text} {}", output(&self.columns(relation))),
        }
        text
    }
}

fn dotted(parts: &[Name<'_>]) -> String {
    parts.iter().map(|n| &*n.text).collect::<Vec<_>>().join(".")
}

fn names(columns: &[Column]) -> String {
    columns.iter().map(|c| &*c.name).collect::<Vec<_>>().join(", ")
}

/// `(a, b)`, or `(a, b, …)` if there may be more.
fn output(output: &Output) -> String {
    let mut text = names(&output.columns);
    if !output.complete {
        text += if text.is_empty() { "…" } else { ", …" };
    }
    format!("({text})")
}

fn clause(clause: Clause) -> &'static str {
    match clause {
        Clause::Select => "select list",
        Clause::From => "FROM",
        Clause::On { .. } => "ON",
        Clause::Where => "WHERE",
        Clause::GroupBy => "GROUP BY",
        Clause::Having => "HAVING",
        Clause::Window => "WINDOW",
        Clause::OrderBy => "ORDER BY",
        Clause::Limit => "LIMIT",
        Clause::Set => "SET",
        Clause::Values => "VALUES",
        Clause::Other => "statement",
    }
}

pub(super) fn position(position: &Position<'_>) -> String {
    let text = match position {
        Position::Nothing => "nothing",
        Position::NewName => "new name",
        Position::TooLarge => "too large",
        Position::Unknown => "unknown",
        Position::StatementStart => "statement start",
        Position::QueryStart => "query start",
        Position::MainStatement => "statement after WITH",
        Position::AfterQuery => "after query",
        Position::Table { usage, or_query } => {
            let text = match usage {
                TableUse::From => "table",
                TableUse::Join => "joined table",
                TableUse::Target => "target table",
            };
            return format!("{text}{}", if *or_query { " or query" } else { "" });
        }
        Position::AfterTable { aliased, awaits_condition } => {
            let alias = if *aliased { "alias" } else { "table" };
            let condition = if *awaits_condition { " without condition" } else { "" };
            return format!("after {alias}{condition}");
        }
        Position::JoinWord => "join word",
        Position::By => "BY",
        Position::Value { clause: at, first, compared, or_query } => {
            let mut text = format!("value in {}", clause(*at));
            if *first {
                text += ", first";
            }
            if let Some(column) = compared {
                text += &format!(", for {}", dotted(column));
            }
            if *or_query {
                text += ", or query";
            }
            return text;
        }
        Position::AfterValue(at) => return format!("after value in {}", clause(*at)),
        Position::AfterItem(at) => return format!("after item in {}", clause(*at)),
        Position::Star => "star",
        Position::InsertColumn => "column to insert",
        Position::InsertSource => "after columns to insert",
        Position::AssignedColumn => "column to set",
        Position::UsingColumn(_) => "common column",
        Position::DeleteTarget => "table to delete from",
        Position::Schema => "schema",
        Position::Routine => "routine",
        Position::Type => "type",
    };
    text.into()
}
