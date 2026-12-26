//! Collects what fits at the cursor, ranks it, and finds the inline text.

pub(super) mod keywords;
mod rank;

use std::collections::{HashMap, HashSet};

use raptor_catalog::{
    CatalogSnapshot, ColumnView, ForeignKeyView, NameMatch, ObjectId, ObjectKind, ObjectView,
    SchemaView, match_name,
};

use self::rank::{Candidate, LIMIT};
use super::{
    Dialect, Grammar,
    parser::{self, BlockKind, Clause, Name, Origin, Position, Source, Sources, TableUse, View},
    scope::{self, Column, Relation, Scope},
};
use crate::{
    CompletionItem, CompletionList, CompletionRequest, CompletionTrigger, ItemKind, Span, ValueHint,
};

/// Distances (ranking step 3). Those of columns count the levels between queries.
const HERE: u32 = 0;
const CURRENT_SCHEMA: u32 = 100;
const OTHER_SCHEMA: u32 = 200;

/// Groups in an expression.
const VALUES: u8 = 0;
const COLUMNS: u8 = 1;
const ALIASES: u8 = 2;
const FUNCTIONS: u8 = 3;
const KEYWORDS: u8 = 4;

pub(crate) fn complete(
    request: &CompletionRequest<'_>,
    catalog: &CatalogSnapshot,
    dialect: &dyn Dialect,
) -> CompletionList {
    let text = request.text;
    let cursor = text.floor_char_boundary(request.cursor);
    let mut list = CompletionList {
        document_version: request.document_version,
        catalog_version: catalog.version(),
        replace: Span::new(cursor, cursor),
        ..CompletionList::default()
    };
    let Some(input) = parser::at_cursor(text, cursor, dialect) else { return list };
    let Some(scope) =
        scope::analyze(text, &input, request.current_schema, catalog, dialect, request.cancelled)
    else {
        return list;
    };
    list.replace = input.typed.replace;
    let mut finder = Finder { request, cursor, catalog, dialect, scope: &scope, found: Vec::new() };
    if let Some((span, item)) = finder.expanded_star() {
        if request.trigger == CompletionTrigger::Invoked {
            list.replace = span;
            list.items.push(item);
        }
        return list;
    }
    finder.collect();
    if (request.cancelled)() {
        return list;
    }
    list.inline = finder.inline();
    if finder.may_open() {
        list.items = rank::best(finder.found);
    }
    list
}

/// What is known about the value at a placeholder: what completion would know with
/// the cursor in its place.
pub(crate) fn value_hint(
    text: &str,
    placeholder: Span,
    current_schema: Option<&str>,
    catalog: &CatalogSnapshot,
    dialect: &dyn Dialect,
) -> ValueHint {
    let (Some(before), Some(after)) = (text.get(..placeholder.start), text.get(placeholder.end..))
    else {
        return ValueHint::default();
    };
    let text = format!("{before}  {after}");
    let cursor = before.len() + 1;
    let request = CompletionRequest {
        text: &text,
        cursor,
        document_version: 0,
        catalog_version: catalog.version(),
        server_version: catalog.settings().version,
        current_schema,
        recent: &[],
        favorites: &[],
        trigger: CompletionTrigger::Invoked,
        cancelled: &|| false,
    };
    let Some(input) = parser::at_cursor(&text, cursor, dialect) else {
        return ValueHint::default();
    };
    let Some(scope) =
        scope::analyze(&text, &input, current_schema, catalog, dialect, request.cancelled)
    else {
        return ValueHint::default();
    };
    let finder =
        Finder { request: &request, cursor, catalog, dialect, scope: &scope, found: Vec::new() };
    let Position::Value { clause, compared, .. } = scope.position() else {
        return ValueHint::default();
    };
    if *clause == Clause::Limit {
        return ValueHint { number: true, ..ValueHint::default() };
    }
    let column = compared.as_deref().and_then(|names| finder.resolve(names));
    column.map_or_else(ValueHint::default, |column| ValueHint {
        column: Some(column.name().into()),
        type_name: Some(column.type_name().into()),
        number: is_number_type(column.type_name()),
        choices: column.allowed_values().map(Into::into).collect(),
    })
}

/// Whether the values of a type are written without quotes.
fn is_number_type(name: &str) -> bool {
    const NUMBERS: &[&str] = &[
        "bigint",
        "bigserial",
        "dec",
        "decimal",
        "double",
        "float",
        "float4",
        "float8",
        "int",
        "int2",
        "int4",
        "int8",
        "integer",
        "mediumint",
        "numeric",
        "oid",
        "real",
        "serial",
        "smallint",
        "smallserial",
        "tinyint",
        "year",
    ];
    let word = name.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default();
    !name.contains('[') && NUMBERS.iter().any(|number| number.eq_ignore_ascii_case(word))
}

/// A source whose columns can be used at the cursor.
struct Visible<'a> {
    level: usize,
    /// Its number within its block.
    at: usize,
    /// What to write before the dot, with quotes. None if it cannot be named.
    qualifier: Option<String>,
    table: Option<ObjectView<'a>>,
    columns: Vec<Column>,
}

struct Finder<'a> {
    request: &'a CompletionRequest<'a>,
    cursor: usize,
    catalog: &'a CatalogSnapshot,
    dialect: &'a dyn Dialect,
    scope: &'a Scope<'a>,
    found: Vec<Candidate<'a>>,
}

impl<'a> Finder<'a> {
    // Small questions.

    fn typed(&self) -> &'a str {
        &self.scope.typed.prefix
    }

    fn matches(&self, name: &str) -> Option<NameMatch> {
        match_name(self.typed(), name)
    }

    /// Words of the language must start with what was typed: a fuzzy match among
    /// a few hundred of them is noise.
    fn matches_word(&self, word: &str) -> Option<NameMatch> {
        let found = self.matches(word).filter(|&m| m < NameMatch::Fuzzy);
        found.filter(|_| !self.scope.typed.quoted)
    }

    fn recent(&self, label: &str) -> usize {
        self.request.recent.iter().position(|r| r == label).unwrap_or(usize::MAX)
    }

    /// Quotes a name if it needs it, or if the user began with a quote.
    fn quote(&self, name: &str) -> String {
        if self.scope.typed.quoted {
            self.dialect.quote_always(name)
        } else {
            self.dialect.quote_name(name)
        }
    }

    fn view(&self) -> Option<View> {
        self.scope.levels().next()
    }

    fn block_kind(&self) -> Option<BlockKind> {
        self.view().map(|view| self.scope.tree.blocks[view.block].kind)
    }

    fn is_current(&self, schema: SchemaView<'_>) -> bool {
        self.request
            .current_schema
            .and_then(|name| self.catalog.schema(name))
            .is_some_and(|current| current.id() == schema.id())
    }

    /// Whether the text after the word at the cursor starts a call already.
    fn before_parenthesis(&self) -> bool {
        self.request.text[self.scope.typed.replace.end..].starts_with('(')
    }

    // When the popup appears.

    /// Whether to show a popup that the user did not ask for.
    fn may_open(&self) -> bool {
        if self.request.trigger == CompletionTrigger::Invoked {
            return true;
        }
        let typed = &self.scope.typed;
        let position = self.scope.position();
        if typed.quoted || self.has_qualifier() {
            return true;
        }
        if !typed.prefix.is_empty() {
            // The user may be writing an alias, and Enter would replace it.
            let may_be_new_name = matches!(
                position,
                Position::AfterTable { aliased: false, .. }
                    | Position::AfterValue(Clause::Select)
                    | Position::AfterItem(Clause::Select)
                    | Position::Unknown
            );
            return !may_be_new_name || typed.prefix.chars().count() > 1;
        }
        // Right after a word that a table's name follows (DECISIONS.md entry 31).
        let before = &self.request.text[..self.cursor];
        let word = before.trim_end();
        let start = word.rfind(|c: char| !c.is_ascii_alphabetic()).map_or(0, |at| at + 1);
        // `start` may be inside a character that is not ASCII.
        let word = word.get(start..).unwrap_or_default();
        matches!(position, Position::Table { .. })
            && before.ends_with(char::is_whitespace)
            && ["FROM", "JOIN", "STRAIGHT_JOIN", "UPDATE", "INTO"]
                .iter()
                .any(|w| w.rsplit('_').next().is_some_and(|w| w.eq_ignore_ascii_case(word)))
    }

    fn qualifier(&self) -> &'a [Name<'a>] {
        self.scope.tree.cursor.as_ref().map_or(&[], |c| &c.qualifier)
    }

    fn has_qualifier(&self) -> bool {
        !self.qualifier().is_empty()
    }

    // What fits.

    fn collect(&mut self) {
        if self.has_qualifier() {
            return self.after_dot();
        }
        self.favorites();
        let block = self.block_kind();
        let words = self.dialect.keywords();
        match self.scope.position().clone() {
            Position::Nothing | Position::NewName | Position::Star => {}
            Position::TooLarge => self.keywords(0, words.anywhere),
            Position::Unknown => {
                if !self.typed().is_empty() {
                    self.keywords(0, words.anywhere);
                }
            }
            Position::StatementStart => {
                self.keywords(0, words.statements);
                self.snippets();
            }
            Position::QueryStart => self.keywords(0, words.query_start),
            Position::MainStatement => self.keywords(0, words.main_statement),
            Position::AfterQuery => self.keywords(0, &words.after_query()),
            Position::Table { usage, or_query } => {
                self.tables(usage);
                if or_query {
                    self.keywords(3, &["SELECT"]);
                }
                if usage != TableUse::Target {
                    self.keywords(3, &["LATERAL"]);
                }
            }
            Position::AfterTable { aliased, awaits_condition } => {
                self.keywords(0, &words.after_table(aliased, awaits_condition, block));
            }
            Position::JoinWord => self.keywords(0, &["JOIN", "OUTER JOIN"]),
            Position::By => self.keywords(0, &["BY"]),
            Position::Value { clause, first, compared, or_query } => {
                self.value(clause, first, compared.as_deref(), or_query);
            }
            Position::AfterValue(clause) => self.keywords(0, &words.after_value(clause, block)),
            Position::AfterItem(clause) => {
                let mut found = Vec::new();
                if clause == Clause::Other && block.is_none() {
                    found.extend(["WHERE", "LIKE"]);
                }
                found.extend(words.after_clause(clause, block));
                self.keywords(0, &found);
            }
            Position::InsertColumn => self.insert_columns(),
            Position::InsertSource => self.keywords(0, words.insert_source),
            Position::AssignedColumn => self.assigned_columns(),
            Position::UsingColumn(merge) => self.using_columns(merge),
            Position::DeleteTarget => {
                self.keywords(0, &["FROM"]);
                self.source_names();
            }
            Position::Schema => self.schemas(0),
            Position::Type => self.types(),
            Position::Routine => {
                self.routines(0, ObjectKind::Procedure, None);
                self.schemas(1);
            }
        }
    }

    /// After `alias.`, `table.` or `schema.`.
    fn after_dot(&mut self) {
        let names = self.qualifier();
        let position = self.scope.position().clone();
        let schema = match names {
            [schema] => self.catalog.schema(&schema.text),
            _ => None,
        };
        match position {
            Position::Table { .. } => {
                if let Some(schema) = schema {
                    let relations = schema.objects().filter(|o| o.kind().is_relation());
                    relations.for_each(|table| self.table(0, HERE, false, table, true));
                }
            }
            Position::Routine => {
                if schema.is_some() {
                    self.routines(0, ObjectKind::Procedure, schema);
                }
            }
            Position::Value { .. }
            | Position::AssignedColumn
            | Position::InsertColumn
            | Position::Star => {
                let env = self.scope.tree.cursor.as_ref().and_then(|c| c.env.view);
                if let Some((block, at)) = self.scope.qualified_source(env, names) {
                    let relation = self.scope.relation(block, at);
                    let columns = self.scope.columns(relation).columns;
                    for (order, column) in columns.into_iter().enumerate() {
                        let insert = self.quote(&column.name);
                        self.column(COLUMNS, HERE, (0, order), column, insert, None);
                    }
                } else if let Some(schema) = schema {
                    self.routines(0, ObjectKind::Function, Some(schema));
                    let relations = schema.objects().filter(|o| o.kind().is_relation());
                    relations.for_each(|table| self.table(1, HERE, false, table, true));
                }
            }
            _ => {}
        }
    }

    fn value(
        &mut self,
        clause: Clause,
        first: bool,
        compared: Option<&[Name<'a>]>,
        or_query: bool,
    ) {
        if let Some(column) = compared.and_then(|names| self.resolve(names)) {
            self.allowed_values(column);
        }
        if let Clause::On { right } = clause
            && first
        {
            for (order, text) in self.conditions(right).into_iter().enumerate() {
                self.condition(order, text);
            }
        }
        if !matches!(clause, Clause::Limit | Clause::Values | Clause::Other) {
            let visible = self.visible();
            let missing_from = self.view().is_some_and(|view| {
                let block = &self.scope.tree.blocks[view.block];
                block.kind == BlockKind::Select && block.sources.is_empty()
            });
            self.columns_of(COLUMNS, visible);
            if missing_from {
                self.loose_columns();
            }
            for alias in self.scope.select_aliases() {
                let (label, insert) = (alias.to_string(), self.quote(&alias));
                self.ready(ALIASES, HERE, 0, true, item(label, insert, ItemKind::Alias));
            }
        }
        if clause != Clause::Limit {
            self.functions();
            self.routines(FUNCTIONS, ObjectKind::Function, None);
        }
        self.keywords(KEYWORDS, &self.dialect.keywords().before_value(clause, first, or_query));
    }

    // Tables, schemas and routines.

    fn tables(&mut self, usage: TableUse) {
        let linked = self.linked_tables();
        let ctes: Vec<_> = if usage == TableUse::Target {
            Vec::new()
        } else {
            let names = self.scope.visible_ctes().into_iter();
            names.map(|id| self.scope.tree.ctes[id].name.text.to_string()).collect()
        };
        // After JOIN, linked tables are a group of their own.
        let others = u8::from(usage == TableUse::Join);
        for schema in self.catalog.schemas() {
            let distance = if self.is_current(schema) { CURRENT_SCHEMA } else { OTHER_SCHEMA };
            for table in schema.objects().filter(|o| o.kind().is_relation()) {
                let linked = linked.contains(&table.id());
                let hidden = ctes.iter().any(|cte| cte.eq_ignore_ascii_case(table.name()));
                let bare = !hidden && (distance == CURRENT_SCHEMA || self.is_searched(table));
                self.table(if linked { 0 } else { others }, distance, linked, table, bare);
            }
        }
        for name in ctes {
            let insert = self.quote(&name);
            let mut entry = item(name, insert, ItemKind::QueryTable);
            entry.detail = Some("this query".into());
            self.ready(others, HERE, 0, true, entry);
        }
        self.schemas(others + 1);
    }

    /// Whether the server finds a table of another schema by its name alone.
    fn is_searched(&self, table: ObjectView<'a>) -> bool {
        self.dialect.implicit_schemas().contains(&table.schema().name())
            && self.current_schema().is_none_or(|current| current.relation(table.name()).is_none())
    }

    fn current_schema(&self) -> Option<SchemaView<'a>> {
        self.request.current_schema.and_then(|name| self.catalog.schema(name))
    }

    fn types(&mut self) {
        self.keywords(0, self.dialect.keywords().types);
    }

    /// `bare` leaves out the schema's name.
    fn table(&mut self, group: u8, distance: u32, linked: bool, table: ObjectView<'a>, bare: bool) {
        let Some(matched) = self.matches(table.name()) else { return };
        let quoted = self.scope.typed.quoted;
        let dialect = self.dialect;
        let is_current = distance != OTHER_SCHEMA;
        self.found.push(Candidate {
            matched,
            group,
            distance,
            unlinked: !linked,
            recent: self.recent(table.name()),
            order: (0, 0),
            label: table.name(),
            is_name: true,
            item: Box::new(move || {
                let name = if quoted {
                    dialect.quote_always(table.name())
                } else {
                    dialect.quote_name(table.name())
                };
                let schema = table.schema().name();
                CompletionItem {
                    label: table.name().into(),
                    insert: if bare {
                        name
                    } else {
                        format!("{}.{name}", dialect.quote_name(schema))
                    },
                    cursor: None,
                    kind: match table.kind() {
                        ObjectKind::View => ItemKind::View,
                        _ => ItemKind::Table,
                    },
                    detail: (!is_current).then(|| schema.into()),
                    comment: comment(table.comment()),
                }
            }),
        });
    }

    /// Tables with a foreign key to or from one that the query names already.
    fn linked_tables(&self) -> HashSet<ObjectId> {
        let mut linked = HashSet::new();
        let Some(view) = self.view() else { return linked };
        for (at, _) in self.scope.sources(View { sees: Sources::ALL, ..view }) {
            let Some(table) = self.table_of(view.block, at) else { continue };
            linked.extend(table.foreign_keys().filter_map(|k| k.target()).map(|t| t.id()));
            linked.extend(table.referenced_by().map(|k| k.table().id()));
        }
        linked
    }

    fn table_of(&self, block: usize, at: usize) -> Option<ObjectView<'a>> {
        match self.scope.relation(block, at) {
            Relation::Table(id) => self.catalog.object_by_id(*id),
            _ => None,
        }
    }

    fn schemas(&mut self, group: u8) {
        for schema in self.catalog.schemas() {
            let name = schema.name();
            let entry = item(name.into(), self.quote(name), ItemKind::Schema);
            self.ready(group, OTHER_SCHEMA, 0, true, entry);
        }
    }

    /// Stored procedures or functions of `schema`, or of those that need no name.
    fn routines(&mut self, group: u8, kind: ObjectKind, schema: Option<SchemaView<'a>>) {
        if let Some(schema) = schema.or_else(|| self.current_schema()) {
            self.routines_of(group, kind, schema);
        }
        if schema.is_some() {
            return;
        }
        // Built-in functions come from a list, with descriptions.
        for name in self.dialect.implicit_schemas() {
            if self.dialect.built_in_schema() == Some(*name) {
                continue;
            }
            if Some(*name) != self.request.current_schema
                && let Some(schema) = self.catalog.schema(name)
            {
                self.routines_of(group, kind, schema);
            }
        }
    }

    fn routines_of(&mut self, group: u8, kind: ObjectKind, schema: SchemaView<'a>) {
        for routine in schema.objects().filter(|o| o.kind() == kind) {
            if self.matches(routine.name()).is_none() {
                continue;
            }
            let mut entry =
                item(routine.name().into(), self.quote(routine.name()), ItemKind::Routine);
            let parameters: Vec<_> = routine
                .parameters()
                .map(|p| format!("{} {}", p.name, p.type_name).trim().to_owned())
                .collect();
            let returns = routine.returns().map(|r| format!(" → {r}")).unwrap_or_default();
            entry.detail = Some(format!("({}){returns}", parameters.join(", ")));
            entry.comment = comment(routine.comment());
            self.add_call(&mut entry, !parameters.is_empty());
            self.ready(group, CURRENT_SCHEMA, 0, true, entry);
        }
    }

    /// Adds the parentheses of a call, with the cursor between them if it takes
    /// arguments.
    fn add_call(&self, entry: &mut CompletionItem, takes_arguments: bool) {
        if !self.before_parenthesis() {
            entry.insert.push_str("()");
            entry.cursor = takes_arguments.then(|| entry.insert.len() - 1);
        }
    }

    // Columns.

    /// Every source that can be used at the cursor, nearest level first.
    fn visible(&self) -> Vec<Visible<'a>> {
        let mut found: Vec<Visible<'a>> = Vec::new();
        for (level, view) in self.scope.levels().enumerate() {
            let sources: Vec<_> = self.scope.sources(view).collect();
            for &(at, source) in &sources {
                let twice = sources
                    .iter()
                    .any(|&(other, s)| other != at && same_name(short_name(s), short_name(source)));
                let qualifier = self.qualifier_of(source, twice);
                // A nearer source of the same name hides this one.
                let hidden = found.iter().any(|v| v.level < level && v.qualifier == qualifier);
                found.push(Visible {
                    level,
                    at,
                    qualifier: qualifier.filter(|_| !hidden),
                    table: self.table_of(view.block, at),
                    columns: self.scope.columns(self.scope.relation(view.block, at)).columns,
                });
            }
        }
        found
    }

    fn qualifier_of(&self, source: &Source<'_>, with_schema: bool) -> Option<String> {
        let quote = |name: &Name<'_>| self.dialect.quote_name(&name.text);
        if let Some(alias) = &source.alias {
            return Some(quote(alias));
        }
        let Origin::Table(names) = &source.origin else { return None };
        let names = if with_schema { &names[..] } else { &names[names.len().checked_sub(1)?..] };
        Some(names.iter().map(quote).collect::<Vec<_>>().join("."))
    }

    fn columns_of(&mut self, group: u8, visible: Vec<Visible<'a>>) {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for column in visible.iter().flat_map(|v| &v.columns) {
            *counts.entry(column.name.to_lowercase()).or_default() += 1;
        }
        let several = visible.len() > 1;
        for source in visible {
            for (order, column) in source.columns.into_iter().enumerate() {
                if self.matches(&column.name).is_none() {
                    continue;
                }
                let mut insert = self.quote(&column.name);
                if counts[&column.name.to_lowercase()] > 1 {
                    match &source.qualifier {
                        Some(qualifier) => insert = format!("{qualifier}.{insert}"),
                        // Nothing that could be written means this column.
                        None => continue,
                    }
                }
                let owner = source.qualifier.as_deref().filter(|_| several);
                let distance = source.level as u32;
                self.column(group, distance, (source.at, order), column, insert, owner);
            }
        }
    }

    fn column(
        &mut self,
        group: u8,
        distance: u32,
        order: (usize, usize),
        column: Column,
        insert: String,
        owner: Option<&str>,
    ) {
        let origin = column.origin.and_then(|id| self.catalog.column_by_id(id));
        let mut entry = item(column.name.to_string(), insert, ItemKind::Column);
        if let Some(origin) = origin {
            entry.kind = column_kind(origin);
            entry.comment = comment(origin.comment());
        }
        let parts = [origin.map(|c| c.type_name()), owner];
        let detail = parts.into_iter().flatten().collect::<Vec<_>>().join(" · ");
        entry.detail = Some(detail).filter(|d| !d.is_empty());
        let recent = self.recent(&entry.label);
        self.push_ready(group, distance, recent, order, true, entry);
    }

    /// Columns of the current schema, for a query without `FROM` so far.
    fn loose_columns(&mut self) {
        let Some(schema) = self.request.current_schema.and_then(|name| self.catalog.schema(name))
        else {
            return;
        };
        let typed = self.typed();
        // Those that sort first are enough, because each step sorts by name. The
        // ones accepted before can come from further down.
        let mut seen = HashSet::new();
        let mut add = |finder: &mut Self, column: ColumnView<'a>, matched| {
            if seen.insert(column.id()) {
                finder.loose_column(column, matched);
            }
            seen.len()
        };
        for label in self.request.recent.iter().take(LIMIT) {
            if let Some(matched) = self.matches(label) {
                for column in schema.columns_named(label).take(LIMIT) {
                    add(self, column, matched);
                }
            }
        }
        let mut count = 0;
        for column in schema.columns_with_prefix(typed).take(LIMIT) {
            let exact = column.name().to_lowercase() == typed.to_lowercase();
            let matched = if exact { NameMatch::Exact } else { NameMatch::Prefix };
            count = add(self, column, matched);
        }
        if typed.is_empty() || count >= LIMIT {
            return;
        }
        for column in schema.columns_with_word_start(typed).take(LIMIT) {
            count = add(self, column, NameMatch::WordStart);
        }
        // One or two letters are in almost every name.
        if count >= LIMIT || typed.chars().count() < 3 {
            return;
        }
        for (number, table) in schema.objects().enumerate() {
            if number % 256 == 0 && (self.request.cancelled)() {
                return;
            }
            for column in table.columns().filter(|c| has_letters(typed, c.name())) {
                add(self, column, NameMatch::Fuzzy);
            }
        }
    }

    fn loose_column(&mut self, column: ColumnView<'a>, matched: NameMatch) {
        let quoted = self.scope.typed.quoted;
        let dialect = self.dialect;
        self.found.push(Candidate {
            matched,
            group: COLUMNS,
            distance: CURRENT_SCHEMA,
            unlinked: true,
            recent: self.recent(column.name()),
            order: (0, 0),
            label: column.name(),
            is_name: true,
            item: Box::new(move || {
                let name = column.name();
                let insert =
                    if quoted { dialect.quote_always(name) } else { dialect.quote_name(name) };
                let table = column.object().name();
                CompletionItem {
                    detail: Some(format!("{table} · {}", column.type_name())),
                    comment: comment(column.comment()),
                    ..item(name.into(), insert, column_kind(column))
                }
            }),
        });
    }

    /// The columns of an `INSERT`'s table that it does not list yet.
    fn insert_columns(&mut self) {
        let Some(view) = self.view() else { return };
        let block = &self.scope.tree.blocks[view.block];
        if block.sources.is_empty() {
            return;
        }
        let output = self.scope.columns(self.scope.relation(view.block, 0));
        let listed: HashSet<_> = block.listed.iter().map(|n| n.text.to_lowercase()).collect();
        let left: Vec<_> = output
            .columns
            .into_iter()
            .filter(|c| !listed.contains(&c.name.to_lowercase()))
            .collect();
        if left.len() > 1 && output.complete && self.typed().is_empty() && !self.scope.typed.quoted
        {
            let all: Vec<_> = left.iter().map(|c| self.quote(&c.name)).collect();
            let label = if listed.is_empty() { "All columns" } else { "All remaining columns" };
            let mut entry = item(label.into(), all.join(", "), ItemKind::AllColumns);
            entry.detail = Some(format!("{} columns", left.len()));
            self.ready(1, HERE, 0, false, entry);
        }
        for (order, column) in left.into_iter().enumerate() {
            let insert = self.quote(&column.name);
            self.column(0, HERE, (0, order), column, insert, None);
        }
    }

    fn assigned_columns(&mut self) {
        let mut visible = self.visible();
        // After INSERT only its own table can change, not the row's alias.
        let postgres = self.dialect.grammar() == Grammar::Postgres;
        let only_first = postgres || self.block_kind() == Some(BlockKind::Insert);
        visible.retain(|v| v.level == 0 && (v.at == 0 || !only_first));
        self.columns_of(0, visible);
    }

    fn using_columns(&mut self, merge: usize) {
        let Some(view) = self.view() else { return };
        let Some(merge) = self.scope.tree.blocks[view.block].merges.get(merge) else { return };
        let common = self.scope.common_columns(view.block, merge.left, merge.right);
        for (order, column) in common.into_iter().enumerate() {
            let insert = self.quote(&column.name);
            self.column(0, HERE, (0, order), column, insert, None);
        }
    }

    /// The aliases and tables that a multi-table `DELETE` can name.
    fn source_names(&mut self) {
        for source in self.visible() {
            if let Some(name) = source.qualifier {
                let kind =
                    if source.table.is_some() { ItemKind::Table } else { ItemKind::QueryTable };
                self.ready(1, HERE, source.at, true, item(name.clone(), name, kind));
            }
        }
    }

    /// The entry that replaces a `*`, and what it replaces.
    fn expanded_star(&self) -> Option<(Span, CompletionItem)> {
        if *self.scope.position() != Position::Star {
            return None;
        }
        let view = self.view()?;
        let qualifier = self.qualifier();
        let star = self.scope.star(view.block, qualifier);
        if !star.complete || star.columns.is_empty() {
            return None;
        }
        let mut counts: HashMap<String, usize> = HashMap::new();
        for (_, column) in &star.columns {
            *counts.entry(column.name.to_lowercase()).or_default() += 1;
        }
        let sources = &self.scope.tree.blocks[view.block].sources;
        let names = star.columns.iter().map(|(at, column)| {
            let name = self.dialect.quote_name(&column.name);
            if qualifier.is_empty() && counts[&column.name.to_lowercase()] == 1 {
                return Some(name);
            }
            let written = qualifier.iter().map(|n| self.dialect.quote_name(&n.text));
            let owner = if qualifier.is_empty() {
                self.qualifier_of(&sources[*at], false)?
            } else {
                written.collect::<Vec<_>>().join(".")
            };
            Some(format!("{owner}.{name}"))
        });
        let names = names.collect::<Option<Vec<_>>>()?;
        let star_at = self.request.text[..self.cursor].rfind('*')?;
        let start = qualifier.first().map_or(star_at, |name| name.span.start);
        let mut entry =
            item("Expand to all columns".into(), names.join(", "), ItemKind::AllColumns);
        entry.detail = Some(format!("{} columns", names.len()));
        Some((Span::new(start, self.cursor), entry))
    }

    /// The table's column that a name in an expression stands for.
    fn resolve(&self, names: &[Name<'_>]) -> Option<ColumnView<'a>> {
        let (column, qualifier) = names.split_last()?;
        let in_source = |block, at| {
            let columns = self.scope.columns(self.scope.relation(block, at)).columns;
            let found = columns.into_iter().find(|c| same_name(Some(&c.name), Some(&column.text)));
            found.map(|c| c.origin.and_then(|id| self.catalog.column_by_id(id)))
        };
        let view = self.scope.tree.cursor.as_ref().and_then(|c| c.env.view);
        if !qualifier.is_empty() {
            let (block, at) = self.scope.qualified_source(view, qualifier)?;
            return in_source(block, at)?;
        }
        self.scope
            .levels()
            .find_map(|l| self.scope.sources(l).find_map(|(at, _)| in_source(l.block, at)))?
    }

    // Values and conditions.

    fn allowed_values(&mut self, column: ColumnView<'a>) {
        if self.scope.typed.quoted {
            return;
        }
        for (order, value) in column.allowed_values().enumerate() {
            let Some(matched) = self.matches(value) else { continue };
            let text = self.dialect.quote_text(value);
            let mut entry = item(text.clone(), text, ItemKind::Value);
            entry.detail = Some(column.name().into());
            self.found.push(Candidate {
                matched,
                group: VALUES,
                distance: HERE,
                unlinked: true,
                recent: usize::MAX,
                order: (0, order),
                label: value,
                is_name: false,
                item: Box::new(move || entry.clone()),
            });
        }
    }

    /// Conditions that join the sources from `right` on with those before, one for
    /// each foreign key between them.
    fn conditions(&self, right: usize) -> Vec<String> {
        let Some(view) = self.view() else { return Vec::new() };
        let sources: Vec<_> = self.scope.sources(view).collect();
        let tables: Vec<_> = sources
            .iter()
            .filter_map(|&(at, source)| {
                let twice = sources
                    .iter()
                    .any(|&(o, s)| o != at && same_name(short_name(s), short_name(source)));
                Some((at, self.qualifier_of(source, twice)?, self.table_of(view.block, at)?))
            })
            .collect();
        let write = |key: ForeignKeyView<'_>, from: &str, to: &str| {
            let quote = |name| self.dialect.quote_name(name);
            let pairs = key.column_pairs();
            let pairs = pairs.map(|(a, b)| format!("{from}.{} = {to}.{}", quote(a), quote(b)));
            pairs.collect::<Vec<_>>().join(" AND ")
        };
        let mut found: Vec<String> = Vec::new();
        for (_, left_name, left) in tables.iter().filter(|t| t.0 < right) {
            for (_, right_name, right) in tables.iter().filter(|t| t.0 >= right) {
                let mut keys = Vec::new();
                for (from, from_name, to, to_name) in
                    [(left, left_name, right, right_name), (right, right_name, left, left_name)]
                {
                    let links = from.foreign_keys();
                    let links = links.filter(|k| k.target().is_some_and(|t| t.id() == to.id()));
                    keys.extend(links.map(|key| write(key, from_name, to_name)));
                }
                for condition in keys {
                    if !condition.is_empty() && !found.contains(&condition) {
                        found.push(condition);
                    }
                }
            }
        }
        found
    }

    fn condition(&mut self, order: usize, text: String) {
        if self.scope.typed.quoted || !text.to_lowercase().starts_with(&self.typed().to_lowercase())
        {
            return;
        }
        let mut entry = item(text.clone(), text, ItemKind::JoinCondition);
        entry.detail = Some("foreign key".into());
        self.push_ready(VALUES, HERE, usize::MAX, (0, order), false, entry);
    }

    // Words of the language.

    fn functions(&mut self) {
        if self.scope.typed.quoted {
            return;
        }
        let everything = !self.typed().is_empty();
        for function in self.dialect.functions(self.catalog) {
            if !(everything || function.common) || self.matches_word(function.name).is_none() {
                continue;
            }
            let mut entry = item(function.name.into(), function.name.into(), ItemKind::Function);
            entry.detail = Some(format!("({})", function.arguments));
            entry.comment = comment(function.about);
            self.add_call(&mut entry, !function.arguments.is_empty());
            self.ready(FUNCTIONS, OTHER_SCHEMA, 0, false, entry);
        }
    }

    fn keywords(&mut self, group: u8, words: &[&'static str]) {
        for (order, &word) in words.iter().enumerate() {
            if self.matches_word(word).is_some() {
                self.ready(
                    group,
                    HERE,
                    order,
                    false,
                    item(word.into(), word.into(), ItemKind::Keyword),
                );
            }
        }
    }

    fn snippets(&mut self) {
        for (order, &(label, text)) in self.dialect.keywords().snippets.iter().enumerate() {
            if self.matches_word(label).is_some() {
                let mut entry = item(label.into(), text.replace('|', ""), ItemKind::Snippet);
                entry.cursor = text.find('|');
                self.ready(2, HERE, order, false, entry);
            }
        }
    }

    /// The user's own queries, found by their alias, where a statement begins.
    fn favorites(&mut self) {
        let group = match self.scope.position() {
            Position::Nothing => return,
            Position::StatementStart => 1,
            // Whoever leaves an empty line begins something new, although the
            // `;` before it is missing. What fits the grammar comes first.
            _ if !self.typed().is_empty() && self.after_empty_line() => u8::MAX,
            _ => return,
        };
        for (order, favorite) in self.request.favorites.iter().enumerate() {
            let Some(matched) = self.matches_word(favorite.alias) else { continue };
            let entry = move || CompletionItem {
                detail: Some(favorite.alias.into()),
                comment: comment(favorite.text),
                ..item(favorite.name.into(), favorite.text.into(), ItemKind::Favorite)
            };
            self.found.push(Candidate {
                matched,
                group,
                distance: HERE,
                unlinked: true,
                recent: usize::MAX,
                order: (0, order),
                label: favorite.name,
                is_name: false,
                item: Box::new(entry),
            });
        }
    }

    /// Whether the word at the cursor is the first after an empty line.
    fn after_empty_line(&self) -> bool {
        let before = &self.request.text[..self.scope.typed.replace.start];
        before[before.trim_end().len()..].matches('\n').count() > 1
    }

    // Adding.

    fn ready(
        &mut self,
        group: u8,
        distance: u32,
        order: usize,
        is_name: bool,
        item: CompletionItem,
    ) {
        let recent = self.recent(&item.label);
        self.push_ready(group, distance, recent, (0, order), is_name, item);
    }

    fn push_ready(
        &mut self,
        group: u8,
        distance: u32,
        recent: usize,
        order: (usize, usize),
        is_name: bool,
        item: CompletionItem,
    ) {
        // A condition is matched as a whole by its caller.
        let matched = if item.kind == ItemKind::JoinCondition {
            Some(NameMatch::Prefix)
        } else {
            self.matches(&item.label)
        };
        let Some(matched) = matched else { return };
        self.found.push(Candidate {
            matched,
            group,
            distance,
            unlinked: true,
            recent,
            // What has a place of its own is listed before it is sorted by name.
            order,
            label: "",
            is_name,
            item: Box::new(move || item.clone()),
        });
    }

    // Inline text.

    /// The gray text after the cursor, if there is exactly one way to go on.
    fn inline(&self) -> Option<String> {
        let typed = &self.scope.typed;
        if typed.quoted {
            return None;
        }
        if typed.prefix.is_empty() {
            if self.has_qualifier() || !self.nothing_follows() {
                return None;
            }
            let Position::Value { clause: Clause::On { right }, first: true, .. } =
                self.scope.position()
            else {
                return None;
            };
            let mut conditions = self.conditions(*right);
            return conditions.pop().filter(|_| conditions.is_empty());
        }
        if typed.replace.end != self.cursor {
            return None;
        }
        // An exact match with a word of the language is finished too.
        if self.found.iter().any(|c| c.matched == NameMatch::Exact) {
            return None;
        }
        let mut names = self.found.iter().filter(|c| c.is_name && c.matched == NameMatch::Prefix);
        let (only, None) = (names.next()?, names.next()) else { return None };
        // Empty if the name needs quotes or a schema, or has other capitals.
        let insert = (only.item)();
        let name = if insert.cursor.is_some() { insert.label } else { insert.insert };
        let rest = name.strip_prefix(&typed.prefix)?;
        Some(rest.to_owned()).filter(|r| !r.is_empty())
    }

    /// Whether the condition at the cursor is still to be written.
    fn nothing_follows(&self) -> bool {
        let tokens = &self.scope.tokens;
        let next = tokens.iter().find(|t| t.span.start >= self.cursor && !t.span.is_empty());
        next.is_none_or(|t| {
            let piece = &self.request.text[t.span.range()];
            piece == ")" || piece == ";" || parser::is_clause_word(piece)
        })
    }
}

fn item(label: String, insert: String, kind: ItemKind) -> CompletionItem {
    CompletionItem { label, insert, cursor: None, kind, detail: None, comment: None }
}

fn comment(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

fn column_kind(column: ColumnView<'_>) -> ItemKind {
    if column.is_primary_key() || column.is_foreign_key() {
        ItemKind::KeyColumn
    } else {
        ItemKind::Column
    }
}

/// What a source is called without its schema.
fn short_name<'s>(source: &'s Source<'_>) -> Option<&'s str> {
    match (&source.alias, &source.origin) {
        (Some(alias), _) => Some(&alias.text),
        (None, Origin::Table(names)) => names.last().map(|n| &*n.text),
        _ => None,
    }
}

fn same_name(a: Option<&str>, b: Option<&str>) -> bool {
    a.zip(b).is_some_and(|(a, b)| a == b || a.to_lowercase() == b.to_lowercase())
}

/// Whether the letters of `typed` appear in `name` in order, ignoring ASCII case.
fn has_letters(typed: &str, name: &str) -> bool {
    let mut letters = name.chars();
    typed.chars().all(|t| letters.any(|l| l.eq_ignore_ascii_case(&t)))
}
