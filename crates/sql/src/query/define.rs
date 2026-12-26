//! Finds what a name stands for (DEF-1). Any doubt means `None`: a jump to a wrong
//! place is worse than none (DEF-2).

#[cfg(test)]
mod tests;

use std::{cell::Cell, collections::HashSet};

use raptor_catalog::{CatalogSnapshot, LoadStage, ObjectKind, ObjectView, SchemaView};

use super::{
    Dialect, Grammar,
    diagnose::{Words, in_programs, sets_search_path},
    parser::{self, Asked, BlockId, BlockKind, Clause, CteId, Env, Input, Item, Name, Origin},
    parser::{Position, Source, TableUse, View, unquote},
    scope::{self, Column, Output, Relation, Scope},
};
use crate::{Definition, Span, Token, TokenKind, split::split_tokens};

/// The most names compared for one answer. Far more than a real statement needs.
const MAX_WORK: usize = 1_000_000;

pub(crate) fn define(
    text: &str,
    cursor: usize,
    current_schema: Option<&str>,
    catalog: &CatalogSnapshot,
    dialect: &dyn Dialect,
) -> Option<Definition> {
    let tokens = dialect.tokens(text);
    let asked = name_at(&tokens, cursor)?.start;
    let extents = split_tokens(text.len(), tokens.iter().copied());
    let mut statements: Vec<_> =
        extents.iter().map(|s| parser::whole(text, &tokens, s.extent, dialect.grammar())).collect();
    let at = extents.iter().position(|s| s.extent.range().contains(&asked))?;
    let in_program = in_programs(text, &statements)[at] || creates_program(text, &statements[at]);
    let temporary = temporary_tables(text, &statements);
    let moved = match dialect.grammar() {
        Grammar::MySql => uses_another(text, &statements[..at], current_schema),
        Grammar::Postgres => statements.iter().any(|s| sets_search_path(text, s)),
    };
    statements[at].asked = Some(asked);
    let scope = scope::analyze(text, &statements[at], current_schema, catalog, dialect, &|| false)?;
    // Something was not understood, so the rest may be wrong as well.
    if scope.tree.gaps > 0 {
        return None;
    }
    let work = Cell::new(MAX_WORK);
    let finder = Finder {
        scope: &scope,
        catalog,
        dialect,
        current_schema,
        moved,
        temporary,
        in_program,
        work,
    };
    let found = match &scope.tree.asked {
        Some(asked) => finder.used(asked),
        None => introduced(&scope, asked).map(Definition::Place),
    };
    found.filter(|_| finder.work.get() > 0)
}

/// The name that the cursor is in, before or right behind.
fn name_at(tokens: &[Token], cursor: usize) -> Option<Span> {
    let next = tokens.partition_point(|t| t.span.end <= cursor);
    let is_name = |token: &&Token| {
        matches!(token.kind, TokenKind::Word | TokenKind::QuotedName)
            && token.closed
            && (token.span.start..=token.span.end).contains(&cursor)
    };
    let before = next.checked_sub(1).and_then(|at| tokens.get(at));
    let token = tokens.get(next).filter(is_name).or_else(|| before.filter(is_name));
    token.map(|token| token.span)
}

/// Whether the names of parameters and variables can stand where columns do.
fn creates_program(text: &str, input: &Input) -> bool {
    let words = Words { text, tokens: &input.tokens };
    words.is(0, &["CREATE", "ALTER"])
        && (1..input.tokens.len().min(12))
            .any(|at| words.is(at, &["PROCEDURE", "FUNCTION", "TRIGGER", "EVENT"]))
}

/// The tables that only a session knows, in small letters. They hide those of the
/// catalog.
fn temporary_tables(text: &str, statements: &[Input]) -> HashSet<String> {
    const BEFORE_NAME: &[&str] =
        &["TEMP", "TEMPORARY", "TABLE", "VIEW", "RECURSIVE", "IF", "NOT", "EXISTS"];
    let mut found = HashSet::new();
    for input in statements {
        let words = Words { text, tokens: &input.tokens };
        let creates = words.is(0, &["CREATE"]);
        for at in 1..input.tokens.len() {
            let temporary =
                words.is(at, &["TEMP", "TEMPORARY"]) && (creates || words.is(at - 1, &["INTO"]));
            if !temporary {
                continue;
            }
            let mut name = at;
            while words.is(name, BEFORE_NAME) || words.piece(name + 1) == "." {
                name += if words.piece(name + 1) == "." { 2 } else { 1 };
            }
            found.insert(unquote(words.piece(name)).to_lowercase());
        }
    }
    found
}

/// Whether a `USE` above leads to another schema than that of the session. Nobody
/// knows if the user has run it.
fn uses_another(text: &str, before: &[Input], current: Option<&str>) -> bool {
    let schema = before.iter().rev().find_map(|input| {
        let words = Words { text, tokens: &input.tokens };
        words.is(0, &["USE"]).then(|| unquote(words.piece(1)).into_owned())
    });
    schema.is_some_and(|schema| Some(&*schema) != current)
}

/// The name itself, if this is where it is introduced.
fn introduced(scope: &Scope<'_>, start: usize) -> Option<Span> {
    let blocks = scope.tree.blocks.iter();
    let sources = blocks.clone().flat_map(|b| &b.sources);
    let ctes = scope.tree.ctes.iter();
    let names = sources
        .filter(|s| !matches!(s.origin, Origin::Excluded))
        .flat_map(|s| s.alias.iter().chain(&s.columns))
        .chain(ctes.flat_map(|c| std::iter::once(&c.name).chain(&c.columns)));
    let items = blocks.flat_map(|b| &b.items).filter_map(|item| match item {
        Item::Value { aliased: true, span, .. } => Some(*span),
        _ => None,
    });
    names.map(|name| name.span).chain(items).find(|span| span.start == start)
}

/// What a source turned out to be.
enum Table<'a> {
    Cte(CteId),
    Known(ObjectView<'a>),
}

/// Whether a source has a column.
enum Has {
    No,
    Yes(Definition),
    /// It has one of this name, or may have one, and more is not known.
    Unknown,
}

struct Finder<'a> {
    scope: &'a Scope<'a>,
    catalog: &'a CatalogSnapshot,
    dialect: &'a dyn Dialect,
    current_schema: Option<&'a str>,
    /// Names without a schema may be looked up somewhere else.
    moved: bool,
    temporary: HashSet<String>,
    in_program: bool,
    /// How much may still be compared. At zero there is no answer.
    work: Cell<usize>,
}

impl<'a> Finder<'a> {
    fn is_postgres(&self) -> bool {
        self.dialect.grammar() == Grammar::Postgres
    }

    /// False if there is nothing left.
    fn spend(&self, work: usize) -> bool {
        self.work.set(self.work.get().saturating_sub(work));
        self.work.get() > 0
    }

    /// Compares names of columns the way the server does.
    fn same_column(&self, a: &str, b: &str) -> bool {
        a == b || (!self.is_postgres() && a.to_lowercase() == b.to_lowercase())
    }

    /// What a name stands for in the place where it is used.
    fn used(&self, asked: &Asked<'a>) -> Option<Definition> {
        let Asked { position, names, at, next, env } = asked;
        let (names, at) = (&names[..], *at);
        let last = at + 1 == names.len();
        let block = env.view.map(|view| view.block);
        match position {
            Position::Table { usage, .. } if last => {
                // MySQL's `DELETE FROM alias USING …`.
                if *usage == TableUse::Target
                    && let Some(block) = block
                    && self.scope.tree.blocks[block].kind == BlockKind::Delete
                    && !self.is_source(block, &names[at])
                {
                    return self.source_named(env.view, names);
                }
                let ctes = env.ctes.filter(|_| *usage != TableUse::Target);
                self.table_named(names, ctes)
            }
            Position::DeleteTarget if last => self.source_named(env.view, names),
            Position::Routine if last => self.routine(names, ObjectKind::Procedure),
            Position::InsertColumn | Position::AssignedColumn => {
                let any = self.scope.tree.blocks[block?].kind == BlockKind::Update;
                if !self.is_postgres() && (any || names.len() > 1) {
                    return self.value(names, at, env, Clause::Set);
                }
                // The rest are parts of a value, as in `address.city`.
                self.target_column(block?, &names[0]).filter(|_| at == 0)
            }
            Position::Value { .. } if *next == "(" => {
                self.routine(names, ObjectKind::Function).filter(|_| last)
            }
            // `t.*`, or `t.` with nothing behind it yet.
            Position::Value { .. } if *next == "." => {
                self.source_named(env.view, names).filter(|_| last)
            }
            Position::Value { clause, .. } => self.value(names, at, env, *clause),
            _ => None,
        }
    }

    /// A column, or a table in front of one.
    fn value(
        &self,
        names: &[Name<'_>],
        at: usize,
        env: &Env,
        clause: Clause,
    ) -> Option<Definition> {
        let (column, qualifier) = names.split_last()?;
        if at < qualifier.len() {
            // The part before the table is a schema.
            return self.source_named(env.view, qualifier).filter(|_| at + 1 == qualifier.len());
        }
        if !qualifier.is_empty() {
            let (block, source) = self.source(env.view, qualifier)?;
            return match self.has(block, source, &column.text) {
                Has::Yes(found) => Some(found),
                Has::No | Has::Unknown => None,
            };
        }
        if self.in_program || matches!(clause, Clause::Limit | Clause::Other | Clause::From) {
            return None; // it may be a variable
        }
        self.column(&column.text, env.view, clause)
    }

    // Tables

    fn is_source(&self, block: BlockId, name: &Name<'_>) -> bool {
        let is = |source: &Source<'_>| matches!(&source.origin, Origin::Table(names) if names.last().is_some_and(|n| n.span == name.span));
        self.scope.tree.blocks[block].sources.iter().any(is)
    }

    fn table_named(&self, names: &[Name<'_>], ctes: Option<CteId>) -> Option<Definition> {
        Some(match self.table(names, ctes)? {
            Table::Cte(id) => Definition::Place(self.scope.tree.ctes[id].name.span),
            Table::Known(table) => object(table, None),
        })
    }

    fn table(&self, names: &[Name<'_>], ctes: Option<CteId>) -> Option<Table<'a>> {
        let (name, schema) = match names {
            [name] => (name, None),
            [schema, name] => (name, Some(schema)),
            _ => return None,
        };
        if schema.is_none() {
            for (id, cte) in self.scope.tree.ctes_from(ctes) {
                if !self.spend(1) {
                    return None;
                }
                if self.scope.same_table(&cte.name.text, &name.text) {
                    return Some(Table::Cte(id));
                }
            }
        }
        if self.temporary.contains(&name.text.to_lowercase()) {
            return None;
        }
        let find = |schema: SchemaView<'a>| schema.relation(&name.text).into_iter().collect();
        self.lookup(schema, &find).map(Table::Known)
    }

    /// Finds an object in a schema, or where the server looks without one.
    fn lookup(
        &self,
        schema: Option<&Name<'_>>,
        find: &dyn Fn(SchemaView<'a>) -> Vec<ObjectView<'a>>,
    ) -> Option<ObjectView<'a>> {
        let one = |found: Vec<ObjectView<'a>>| match found[..] {
            [found] => Some(found),
            _ => None,
        };
        if let Some(schema) = schema {
            return one(find(self.catalog.schema(&schema.text)?));
        }
        let current = self.current_schema.and_then(|name| self.catalog.schema(name))?;
        if self.moved || !self.spend(self.catalog.schemas().len()) {
            return None;
        }
        let implicit = self.dialect.implicit_schemas();
        if implicit.is_empty() {
            return one(find(current));
        }
        // PostgreSQL looks here before anything else.
        let built_in = match self.dialect.built_in_schema() {
            Some(name) => find(self.catalog.schema(name)?),
            None => Vec::new(),
        };
        let own = find(current);
        if !built_in.is_empty() || !own.is_empty() {
            let own = own.into_iter().filter(|o| built_in.iter().all(|b| b.id() != o.id()));
            return one(own.chain(built_in.iter().copied()).collect());
        }
        // The search path may hold any other schema.
        let mut schemas = self.catalog.schemas();
        if schemas.any(|schema| schema.stage() != LoadStage::Structure) {
            return None;
        }
        let found = one(self.catalog.schemas().flat_map(find).collect())?;
        implicit.contains(&found.schema().name()).then_some(found)
    }

    /// The source that a qualifier names.
    fn source(&self, view: Option<View>, names: &[Name<'_>]) -> Option<(BlockId, usize)> {
        for level in self.scope.levels_from(view) {
            let mut found = None;
            for (at, source) in self.scope.sources(level) {
                if !self.spend(1) {
                    return None;
                }
                if self.scope.is_called(level.block, at, source, names)
                    && found.replace((level.block, at)).is_some()
                {
                    return None;
                }
            }
            if found.is_some() {
                return found;
            }
        }
        None
    }

    fn source_named(&self, view: Option<View>, names: &[Name<'_>]) -> Option<Definition> {
        let (block, at) = self.source(view, names)?;
        let source = &self.scope.tree.blocks[block].sources[at];
        match (&source.origin, &source.alias) {
            // The user did not write what this stands for.
            (Origin::Excluded, _) => None,
            (_, Some(alias)) => Some(Definition::Place(alias.span)),
            (Origin::Table(names), None) => self.table_named(names, source.ctes),
            _ => None,
        }
    }

    // Columns

    /// Whether a source has a column, and where that comes from.
    fn has(&self, block: BlockId, at: usize, name: &str) -> Has {
        let source = &self.scope.tree.blocks[block].sources[at];
        if let Origin::Table(names) = &source.origin {
            let table = match self.table(names, source.ctes) {
                Some(table) if !self.hides_cte(source) => table,
                _ => return Has::Unknown,
            };
            if let Table::Known(table) = table
                && source.columns.is_empty()
            {
                return self.table_has(table, name);
            }
        }
        match self.scope.relation(block, at) {
            Relation::Query(output) => self.output_has(output, name),
            _ => Has::Unknown,
        }
    }

    fn lacks(&self, block: BlockId, at: usize, name: &str) -> bool {
        matches!(self.has(block, at, name), Has::No)
    }

    /// MySQL can read the first table of an `UPDATE` as a CTE, and the scope does not.
    fn hides_cte(&self, source: &Source<'_>) -> bool {
        let Origin::Table(names) = &source.origin else { return false };
        let [name] = &names[..] else { return false };
        let ctes = &self.scope.tree.ctes;
        !self.is_postgres()
            && source.ctes.is_none()
            && self.spend(ctes.len())
            && ctes.iter().any(|cte| self.scope.same_table(&cte.name.text, &name.text))
    }

    fn table_has(&self, table: ObjectView<'a>, name: &str) -> Has {
        if table.schema().stage() != LoadStage::Structure || !self.spend(table.columns().len()) {
            return Has::Unknown;
        }
        let mut found = table.columns().filter(|c| self.same_column(c.name(), name));
        match (found.next(), found.next()) {
            (None, _) => Has::No,
            (Some(column), None) => Has::Yes(object(table, Some(column.name()))),
            _ => Has::Unknown,
        }
    }

    fn output_has(&self, output: &Output, name: &str) -> Has {
        if !self.spend(output.columns.len()) {
            return Has::Unknown;
        }
        let mut found = output.columns.iter().filter(|c| self.same_column(&c.name, name));
        match (found.next(), found.next()) {
            (None, _) if output.complete => Has::No,
            (Some(column), None) => self.introduction(column).map_or(Has::Unknown, Has::Yes),
            _ => Has::Unknown,
        }
    }

    /// Where the text names a column of a query, or the table that it comes from if a
    /// `*` has brought it along.
    fn introduction(&self, column: &Column) -> Option<Definition> {
        if let Some(place) = column.place {
            return Some(Definition::Place(place));
        }
        let column = self.catalog.column_by_id(column.origin?)?;
        self.sources_are_certain().then(|| object(column.object(), Some(column.name())))
    }

    /// Whether the scope found the same tables as we do. It also takes those that only
    /// probably are the right ones.
    fn sources_are_certain(&self) -> bool {
        let blocks = &self.scope.tree.blocks;
        blocks.iter().enumerate().all(|(block, b)| {
            b.sources.iter().enumerate().all(|(at, source)| {
                let Origin::Table(names) = &source.origin else { return true };
                let Relation::Table(id) = self.scope.relation(block, at) else { return true };
                let table = self.table(names, source.ctes);
                matches!(table, Some(Table::Known(table)) if table.id() == *id)
                    && !self.hides_cte(source)
            })
        })
    }

    /// A column of the table that a statement changes.
    fn target_column(&self, block: BlockId, name: &Name<'_>) -> Option<Definition> {
        let target = self.scope.tree.blocks[block].sources.first()?;
        let Origin::Table(names) = &target.origin else { return None };
        match self.table(names, None)? {
            Table::Known(table) => match self.table_has(table, &name.text) {
                Has::Yes(found) => Some(found),
                Has::No | Has::Unknown => None,
            },
            Table::Cte(_) => None,
        }
    }

    /// A column without a qualifier: that of the nearest query that has it.
    fn column(&self, name: &str, view: Option<View>, clause: Clause) -> Option<Definition> {
        for (depth, level) in self.scope.levels_from(view).enumerate() {
            let block = &self.scope.tree.blocks[level.block];
            if let BlockKind::Tail(query) = block.kind {
                let output = self.scope.query_output(query).filter(|_| depth == 0)?;
                return match self.output_has(&output, name) {
                    Has::Yes(found) => Some(found),
                    Has::No | Has::Unknown => None,
                };
            }
            let mut found = None;
            for (at, _) in self.scope.sources(level) {
                match self.has(level.block, at, name) {
                    Has::No => {}
                    Has::Yes(column) if found.is_none() => found = Some(column),
                    Has::Yes(_) | Has::Unknown => return None,
                }
            }
            // `ON DUPLICATE KEY UPDATE` also sees the tables that the rows come from.
            if let Some(from) = block.outer
                && block.kind == BlockKind::Insert
                && self.scope.sources(from).any(|(at, _)| !self.lacks(from.block, at, name))
            {
                return None;
            }
            let sees_results = match clause {
                Clause::GroupBy | Clause::OrderBy => true,
                Clause::Having => !self.is_postgres(),
                _ => false,
            };
            if depth == 0 && sees_results {
                found = self.or_result(name, level, found)?;
            } else if depth > 0 && !self.is_postgres() && self.has_alias(level.block, name) {
                return None; // MySQL may mean that
            }
            if found.is_some() {
                return found;
            }
        }
        // PostgreSQL also has the whole row of a table, as in `count(o)`.
        let row = Name { text: name.into(), span: Span::default() };
        self.is_postgres().then(|| self.source_named(view, &[row]))?
    }

    /// Chooses between a column and the entries of the select list that have its name.
    /// The outer `None` means that both fit.
    fn or_result(
        &self,
        name: &str,
        level: View,
        column: Option<Definition>,
    ) -> Option<Option<Definition>> {
        let items = &self.scope.tree.blocks[level.block].items;
        if !self.spend(items.len()) {
            return None;
        }
        let mut found = None;
        for item in items {
            let Item::Value { name: own, aliased, span, column: names } = item else { continue };
            if !self.same_column(own, name) {
                continue;
            }
            let source = names.as_ref().and_then(|names| {
                let env = Env { view: Some(level), ..Env::default() };
                self.value(names, names.len() - 1, &env, Clause::Select)
            });
            // The same column under the same name is no second thing.
            let agrees = column.is_none() || source == column;
            let meant = if *aliased { Some(Definition::Place(*span)) } else { source };
            if !agrees || found.is_some() {
                return None;
            }
            found = Some(meant?);
        }
        Some(found.or(column))
    }

    fn has_alias(&self, block: BlockId, name: &str) -> bool {
        let items = &self.scope.tree.blocks[block].items;
        self.spend(items.len());
        items.iter().any(|item| {
            matches!(item, Item::Value { name: own, aliased: true, .. } if self.same_column(own, name))
        })
    }

    // Routines

    fn routine(&self, names: &[Name<'_>], kind: ObjectKind) -> Option<Definition> {
        let (name, schema) = match names {
            [name] => (name, None),
            [schema, name] => (name, Some(schema)),
            _ => return None,
        };
        let same = |own: &str| {
            own == name.text
                || (!self.is_postgres() && own.to_lowercase() == name.text.to_lowercase())
        };
        if schema.is_none()
            && kind == ObjectKind::Function
            && self
                .dialect
                .functions(self.catalog)
                .iter()
                .any(|f| f.name.eq_ignore_ascii_case(&name.text))
        {
            return None; // the server's own
        }
        let find = |schema: SchemaView<'a>| {
            let found = schema.objects_with_prefix(&name.text);
            found.filter(|o| o.kind() == kind && same(o.name())).collect()
        };
        self.lookup(schema, &find).map(|routine| object(routine, None))
    }
}

fn object(object: ObjectView<'_>, column: Option<&str>) -> Definition {
    Definition::Object {
        schema: object.schema().name().into(),
        object: object.object_name(),
        column: column.map(Into::into),
    }
}
