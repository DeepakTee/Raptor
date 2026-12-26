//! Finds the tables, aliases and columns visible at the cursor.

#[cfg(test)]
mod postgres_tests;
mod print;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use raptor_catalog::{CatalogSnapshot, ColumnId, LoadStage, ObjectId};

use super::{
    Dialect, Grammar,
    parser::{
        self, BlockId, BlockKind, CteId, Input, Item, Name, Origin, Position, QueryId, Source,
        Sources, Step, Tree, Typed, View,
    },
};
use crate::{Span, Token};

/// The most columns a table can have, and so a query's result.
const MAX_COLUMNS: usize = 4_096;
/// The most names compared or copied for one statement. Far more than a real one
/// needs; it keeps a hostile one from taking forever.
const MAX_WORK: usize = 500_000;

/// A column that a source offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Column {
    pub name: Rc<str>,
    /// The table's column it comes from, for its type and allowed values.
    pub origin: Option<ColumnId>,
    /// Where the text introduces its name. None if that is the table.
    pub place: Option<Span>,
}

/// The columns of a query's result.
#[derive(Clone, Debug, Default)]
pub(super) struct Output {
    pub columns: Vec<Column>,
    /// False if there may be more that could not be worked out.
    pub complete: bool,
}

/// What a source turned out to be.
#[derive(Clone, Debug)]
pub(super) enum Relation {
    /// A table or view in the catalog, under its own column names.
    Table(ObjectId),
    /// A CTE, a derived table or a new row.
    Query(Rc<Output>),
    /// Its schema's names have loaded, and it is not among them.
    Missing,
    /// Cannot be told, for example without a current schema.
    Unknown,
}

/// A statement and everything its names refer to.
pub(super) struct Scope<'a> {
    pub tree: Tree<'a>,
    pub typed: &'a Typed,
    /// The statement's tokens that matter.
    pub tokens: &'a [Token],
    catalog: &'a CatalogSnapshot,
    current_schema: Option<&'a str>,
    dialect: &'a dyn Dialect,
    /// For each block, what its sources are.
    relations: Vec<Vec<Relation>>,
    /// For each block, its result.
    outputs: Vec<Option<Rc<Output>>>,
    work: usize,
}

/// Parses a prepared statement and resolves its names. None if cancelled (CNC-3).
pub(super) fn analyze<'a>(
    text: &'a str,
    input: &'a Input,
    current_schema: Option<&'a str>,
    catalog: &'a CatalogSnapshot,
    dialect: &'a dyn Dialect,
    cancelled: &dyn Fn() -> bool,
) -> Option<Scope<'a>> {
    if cancelled() {
        return None;
    }
    let tree = parser::parse(text, input);
    let mut scope = Scope {
        relations: tree.blocks.iter().map(|b| vec![Relation::Unknown; b.sources.len()]).collect(),
        outputs: vec![None; tree.blocks.len()],
        tree,
        typed: &input.typed,
        tokens: &input.tokens,
        catalog,
        current_schema,
        dialect,
        work: MAX_WORK,
    };
    for at in 0..scope.tree.steps.len() {
        if at % 256 == 0 && cancelled() {
            return None;
        }
        match scope.tree.steps[at] {
            Step::Source(block, source) => {
                scope.relations[block][source] = scope.resolve(block, source);
            }
            Step::Output(block) => {
                scope.outputs[block] = Some(Rc::new(scope.output(block)));
            }
        }
    }
    Some(scope)
}

impl<'a> Scope<'a> {
    // What completion and diagnostics ask.

    /// What fits at the cursor.
    pub fn position(&self) -> &Position<'a> {
        self.tree.cursor.as_ref().map_or(&Position::Unknown, |c| &c.position)
    }

    /// The surrounding queries whose columns can be used at the cursor, nearest
    /// first.
    pub fn levels(&self) -> impl Iterator<Item = View> {
        self.levels_from(self.tree.cursor.as_ref().and_then(|c| c.env.view))
    }

    pub fn levels_from(&self, view: Option<View>) -> impl Iterator<Item = View> {
        std::iter::successors(view, |view| self.tree.blocks[view.block].outer)
    }

    /// The sources that can be used at one level, by their number in the block.
    pub fn sources(&self, view: View) -> impl Iterator<Item = (usize, &Source<'a>)> {
        let Sources { from, to } = view.sees;
        let sources = &self.tree.blocks[view.block].sources;
        sources.iter().enumerate().take(to).skip(from)
    }

    /// The source that a qualifier at the cursor names: an alias, or a table with
    /// or without its schema.
    pub fn qualified_source(
        &self,
        view: Option<View>,
        names: &[Name<'_>],
    ) -> Option<(BlockId, usize)> {
        self.levels_from(view).find_map(|level| {
            self.sources(level)
                .find(|(at, source)| self.is_called(level.block, *at, source, names))
                .map(|(at, _)| (level.block, at))
        })
    }

    pub fn relation(&self, block: BlockId, source: usize) -> &Relation {
        &self.relations[block][source]
    }

    /// The columns of a source, and whether those are all.
    pub fn columns(&self, relation: &Relation) -> Output {
        match relation {
            Relation::Table(id) => {
                let Some(table) = self.catalog.object_by_id(*id) else { return Output::default() };
                Output {
                    columns: table
                        .columns()
                        .map(|c| Column {
                            name: c.name().into(),
                            origin: Some(c.id()),
                            place: None,
                        })
                        .collect(),
                    complete: table.schema().stage() == LoadStage::Structure,
                }
            }
            Relation::Query(output) => (**output).clone(),
            Relation::Missing | Relation::Unknown => Output::default(),
        }
    }

    /// Whether a table's columns have loaded.
    pub fn is_loaded(&self, relation: &Relation) -> bool {
        let Relation::Table(id) = relation else { return false };
        let table = self.catalog.object_by_id(*id);
        table.is_some_and(|t| t.schema().stage() == LoadStage::Structure)
    }

    /// Names from the select list that the clause at the cursor can use.
    pub fn select_aliases(&self) -> Vec<Rc<str>> {
        let Some(level) = self.levels().next() else { return Vec::new() };
        let block = &self.tree.blocks[level.block];
        if let BlockKind::Tail(query) = block.kind {
            let first = self.tree.first_block(query).and_then(|b| self.outputs[b].as_ref());
            return first.map_or_else(Vec::new, |output| {
                output.columns.iter().map(|c| c.name.clone()).collect()
            });
        }
        let clause = match self.position() {
            Position::Value { clause, .. } => *clause,
            _ => return Vec::new(),
        };
        if !matches!(
            clause,
            parser::Clause::GroupBy | parser::Clause::Having | parser::Clause::OrderBy
        ) || (clause == parser::Clause::Having && self.dialect.grammar() == Grammar::Postgres)
        {
            return Vec::new();
        }
        let aliases = block.items.iter().filter_map(|item| match item {
            Item::Value { name, aliased: true, .. } => Some(Rc::from(&**name)),
            _ => None,
        });
        aliases.collect()
    }

    /// The CTEs that can be used at the cursor, nearest first. Leaves out those
    /// hidden by another of the same name.
    pub fn visible_ctes(&self) -> Vec<CteId> {
        let mut found: Vec<CteId> = Vec::new();
        let nearest = self.tree.cursor.as_ref().and_then(|c| c.env.ctes);
        for (id, cte) in self.tree.ctes_from(nearest).take(MAX_COLUMNS) {
            if !found.iter().any(|&f| self.same_table(&self.tree.ctes[f].name.text, &cte.name.text))
            {
                found.push(id);
            }
        }
        found
    }

    /// The result of a CTE, with the names from its own list.
    pub fn cte_output(&self, id: CteId) -> Option<Rc<Output>> {
        let cte = &self.tree.ctes[id];
        Some(renamed(self.query_output(cte.query?)?, &cte.columns))
    }

    /// The result of a query.
    pub fn query_output(&self, query: QueryId) -> Option<Rc<Output>> {
        self.outputs[self.tree.first_block(query)?].clone()
    }

    // Comparing.

    /// Compares names of tables, aliases and CTEs the way the server does.
    pub fn same_table(&self, a: &str, b: &str) -> bool {
        a == b || (self.catalog.settings().name_case.ignores_case() && same_ignoring_case(a, b))
    }

    pub fn is_called(
        &self,
        block: BlockId,
        at: usize,
        source: &Source<'_>,
        names: &[Name<'_>],
    ) -> bool {
        let (table, schema) = match names {
            [table] => (table, None),
            [schema, table] => (table, Some(schema)),
            _ => return false,
        };
        if let Some(alias) = &source.alias {
            return schema.is_none() && self.same_table(&alias.text, &table.text);
        }
        let Origin::Table(own) = &source.origin else { return false };
        if !own.last().is_some_and(|name| self.same_table(&name.text, &table.text)) {
            return false;
        }
        let Some(schema) = schema else { return true };
        match &own[..] {
            [own, _] => self.same_table(&own.text, &schema.text),
            _ => {
                if let Relation::Table(id) = self.relations[block][at] {
                    let table = self.catalog.object_by_id(id);
                    return table.is_some_and(|t| self.same_table(t.schema().name(), &schema.text));
                }
                matches!(self.relations[block][at], Relation::Missing)
                    && self.current_schema.is_some_and(|s| self.same_table(s, &schema.text))
            }
        }
    }

    // Resolving, in the order of the parser's steps.

    fn resolve(&mut self, block: BlockId, at: usize) -> Relation {
        let source = &self.tree.blocks[block].sources[at];
        let postgres = self.dialect.grammar() == Grammar::Postgres;
        let output = match &source.origin {
            Origin::Function if source.columns.is_empty() => return Relation::Unknown,
            // Its list names them all.
            Origin::Function => return Relation::Query(renamed(Rc::default(), &source.columns)),
            Origin::Excluded => Some(Rc::new(
                self.relations[block].first().map(|r| self.columns(r)).unwrap_or_default(),
            )),
            Origin::Table(names) => {
                let relation = if let [name] = &names[..] {
                    let hops = MAX_WORK.min(self.work);
                    let mut looked = 0;
                    let cte = self
                        .tree
                        .ctes_from(source.ctes)
                        .take(hops)
                        .inspect(|_| looked += 1)
                        .find(|(_, cte)| self.same_table(&cte.name.text, &name.text));
                    let found = cte.map(|(id, _)| id);
                    self.work = self.work.saturating_sub(looked);
                    match found {
                        Some(id) => self.cte_output(id).map_or(Relation::Unknown, Relation::Query),
                        None if looked == hops && hops > 0 => Relation::Unknown,
                        None => self.table(names),
                    }
                } else {
                    self.table(names)
                };
                if source.columns.is_empty()
                    || matches!(relation, Relation::Missing | Relation::Unknown)
                {
                    return relation;
                }
                Some(Rc::new(self.columns(&relation)))
            }
            Origin::Derived(query) => self.query_output(*query),
            Origin::NewRow => {
                let listed = &self.tree.blocks[block].listed;
                let own = |name: &Name<'_>| Column {
                    name: (*name.text).into(),
                    origin: None,
                    place: Some(name.span),
                };
                Some(Rc::new(if listed.is_empty() {
                    self.relations[block].first().map(|r| self.columns(r)).unwrap_or_default()
                } else {
                    Output { columns: listed.iter().map(own).collect(), complete: true }
                }))
            }
        };
        let names = &source.columns;
        output.map_or(Relation::Unknown, |output| {
            // PostgreSQL accepts fewer names than columns. The others keep theirs.
            let rest = postgres && !names.is_empty() && names.len() < output.columns.len();
            let (left, complete) = (output.clone(), output.complete || names.is_empty());
            let mut renamed = renamed(output, names);
            if rest || (postgres && !complete) {
                let all = Rc::make_mut(&mut renamed);
                all.columns.extend(left.columns.iter().skip(names.len()).cloned());
                all.complete = complete;
            }
            Relation::Query(renamed)
        })
    }

    fn table(&self, names: &[Name<'_>]) -> Relation {
        let (schema, table) = match names {
            [table] => (self.current_schema, table),
            [schema, table] => (Some(&*schema.text), table),
            _ => return Relation::Unknown,
        };
        if names.len() == 1 && !self.dialect.implicit_schemas().is_empty() {
            return self.searched(&table.text);
        }
        let Some(schema) = schema.and_then(|name| self.catalog.schema(name)) else {
            return Relation::Unknown;
        };
        match schema.relation(&table.text) {
            Some(found) => Relation::Table(found.id()),
            None if schema.stage() == LoadStage::Structure => Relation::Missing,
            None => Relation::Unknown,
        }
    }

    /// Finds a table without a schema's name, where the server looks in several.
    fn searched(&self, table: &str) -> Relation {
        let names = self.dialect.implicit_schemas().iter().copied();
        let known = self.current_schema.into_iter().chain(names);
        let mut found = known.filter_map(|name| self.catalog.schema(name)?.relation(table));
        if let Some(found) = found.next() {
            return Relation::Table(found.id());
        }
        // The search path may hold any other schema too.
        let mut schemas = self.catalog.schemas();
        let certain = schemas.len() > 0
            && self.current_schema.is_some_and(|name| self.catalog.schema(name).is_some())
            && schemas.all(|s| s.stage() == LoadStage::Structure && s.relation(table).is_none());
        if certain { Relation::Missing } else { Relation::Unknown }
    }

    fn output(&mut self, block: BlockId) -> Output {
        let mut output = Output { columns: Vec::new(), complete: true };
        for at in 0..self.tree.blocks[block].items.len() {
            match &self.tree.blocks[block].items[at] {
                Item::Star(qualifier) => {
                    let star = self.star(block, qualifier);
                    self.work = self.work.saturating_sub(star.columns.len());
                    output.columns.extend(star.columns.into_iter().map(|(_, column)| column));
                    output.complete &= star.complete;
                }
                Item::Value { name, column, span, .. } => {
                    let (name, place) = (Rc::from(&**name), Some(*span));
                    let column = column.clone();
                    let origin = column.and_then(|names| self.origin(block, &names));
                    output.columns.push(Column { name, origin, place });
                }
            }
            if output.columns.len() > MAX_COLUMNS || self.work == 0 {
                output.columns.truncate(MAX_COLUMNS);
                output.complete = false;
                break;
            }
        }
        output
    }

    /// The table's column that a name in the select list stands for.
    fn origin(&mut self, block: BlockId, names: &[Name<'_>]) -> Option<ColumnId> {
        let (column, qualifier) = names.split_last()?;
        let view = Some(View { block, sees: Sources::ALL });
        if !qualifier.is_empty() {
            let (block, at) = self.qualified_source(view, qualifier)?;
            return self.column(block, at, &column.text)?.origin;
        }
        let count = self.tree.blocks[block].sources.len();
        (0..count).find_map(|at| self.column(block, at, &column.text))?.origin
    }

    fn column(&mut self, block: BlockId, at: usize, name: &str) -> Option<Column> {
        if self.work == 0 {
            return None;
        }
        let (looked, found) = match &self.relations[block][at] {
            Relation::Table(id) => {
                let table = self.catalog.object_by_id(*id)?;
                let mut columns = table.columns();
                let looked = columns.len();
                let found = columns.find(|c| same_ignoring_case(c.name(), name));
                (
                    looked,
                    found.map(|c| Column {
                        name: c.name().into(),
                        origin: Some(c.id()),
                        place: None,
                    }),
                )
            }
            Relation::Query(output) => {
                let found = output.columns.iter().find(|c| same_ignoring_case(&c.name, name));
                (output.columns.len(), found.cloned())
            }
            Relation::Missing | Relation::Unknown => (0, None),
        };
        self.work = self.work.saturating_sub(looked + 1);
        found
    }

    /// What `*` or `t.*` stands for in a block, in the server's order.
    pub fn star(&self, block: BlockId, qualifier: &[Name<'_>]) -> Star {
        let mut star = Star { columns: Vec::new(), complete: true };
        if !qualifier.is_empty() {
            let view = Some(View { block, sees: Sources::ALL });
            let Some((block, at)) = self.qualified_source(view, qualifier) else {
                star.complete = false;
                return star;
            };
            star.add(at, self.columns(&self.relations[block][at]));
            return star;
        }
        for at in 0..self.relations[block].len() {
            if matches!(self.tree.blocks[block].sources[at].origin, Origin::Excluded) {
                continue;
            }
            star.add(at, self.columns(&self.relations[block][at]));
            if star.columns.len() > MAX_COLUMNS {
                star.complete = false;
                return star;
            }
        }
        // More than the server can join, and slow to work out.
        if self.tree.blocks[block].merges.len() > 100 {
            star.complete = false;
            return star;
        }
        for merge in &self.tree.blocks[block].merges {
            star.merge(merge);
        }
        star
    }

    /// The columns that both sides of a `USING` have, in the order of the left.
    pub fn common_columns(&self, block: BlockId, left: Sources, right: Sources) -> Vec<Column> {
        let all = |range: Sources| {
            let count = self.relations[block].len();
            let relations = &self.relations[block][range.from.min(count)..range.to.min(count)];
            relations.iter().flat_map(|r| self.columns(r).columns).collect::<Vec<_>>()
        };
        let right = all(right);
        let mut found: Vec<Column> = Vec::new();
        for column in all(left) {
            let is = |other: &Column| same_ignoring_case(&other.name, &column.name);
            if right.iter().any(is) && !found.iter().any(is) {
                found.push(column);
            }
        }
        found
    }
}

/// The columns behind a `*`, each with the number of its source.
pub(super) struct Star {
    pub columns: Vec<(usize, Column)>,
    pub complete: bool,
}

impl Star {
    fn add(&mut self, source: usize, output: Output) {
        self.columns.extend(output.columns.into_iter().map(|column| (source, column)));
        self.complete &= output.complete;
    }

    /// Applies `USING` or `NATURAL`: shared columns come first, and once.
    fn merge(&mut self, merge: &parser::Merge<'_>) {
        let within = |range: Sources, at: usize| (range.from..range.to).contains(&at);
        let start = self.columns.partition_point(|(at, _)| *at < merge.left.from);
        let end = start
            + self.columns[start..]
                .iter()
                .take_while(|(at, _)| within(merge.left, *at) || within(merge.right, *at))
                .count();
        let part: Vec<_> = self.columns.drain(start..end).collect();
        let (left, right): (Vec<_>, Vec<_>) =
            part.into_iter().partition(|(at, _)| within(merge.left, *at));
        let has = |side: &[(usize, Column)], name: &str| {
            side.iter().any(|(_, c)| same_ignoring_case(&c.name, name))
        };
        let shared = |name: &str| match &merge.columns {
            Some(names) => names.iter().any(|n| same_ignoring_case(&n.text, name)),
            None => has(&left, name) && has(&right, name),
        };
        let (mut merged, rest): (Vec<_>, Vec<_>) =
            left.iter().cloned().partition(|(_, c)| shared(&c.name));
        merged.extend(rest);
        merged.extend(right.iter().filter(|(_, c)| !shared(&c.name)).cloned());
        self.columns.splice(start..start, merged);
    }
}

/// Applies a list of new column names.
fn renamed(output: Rc<Output>, names: &[Name<'_>]) -> Rc<Output> {
    if names.is_empty() {
        return output;
    }
    let columns = names.iter().enumerate().map(|(at, name)| Column {
        name: (*name.text).into(),
        // Without all columns, the positions say nothing.
        origin: output.columns.get(at).filter(|_| output.complete).and_then(|c| c.origin),
        place: Some(name.span),
    });
    Rc::new(Output { columns: columns.collect(), complete: true })
}

fn same_ignoring_case(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(b)
    } else {
        a.to_lowercase() == b.to_lowercase()
    }
}

/// Describes the statement at the cursor, for debugging.
pub(crate) fn describe(
    text: &str,
    cursor: usize,
    dialect: &dyn Dialect,
    current_schema: Option<&str>,
    catalog: &CatalogSnapshot,
) -> String {
    let Some(input) = parser::at_cursor(text, cursor, dialect) else {
        return format!("at: {}\n", print::position(&Position::Nothing));
    };
    analyze(text, &input, current_schema, catalog, dialect, &|| false)
        .map(|scope| scope.to_string())
        .unwrap_or_default()
}
