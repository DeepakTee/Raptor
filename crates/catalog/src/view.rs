//! Read access to a snapshot. Views are small and cheap to copy.

use crate::{
    CatalogSnapshot, ColumnId, ExtraDetails, LoadStage, ObjectDef, ObjectId, ObjectKind,
    ObjectName, ParameterDef, SchemaDef, SchemaId,
    name::fold,
    part::{Column, ForeignKey, Index, Object, SchemaPart},
};

/// A schema.
#[derive(Clone, Copy, Debug)]
pub struct SchemaView<'a> {
    snapshot: &'a CatalogSnapshot,
    id: SchemaId,
    pub(crate) part: &'a SchemaPart,
}

impl<'a> SchemaView<'a> {
    pub(crate) fn new(snapshot: &'a CatalogSnapshot, id: SchemaId, part: &'a SchemaPart) -> Self {
        Self { snapshot, id, part }
    }

    /// Its id in this snapshot.
    pub fn id(self) -> SchemaId {
        self.id
    }

    /// Its name, without quotes.
    pub fn name(self) -> &'a str {
        &self.part.name
    }

    /// How much of it has loaded.
    pub fn stage(self) -> LoadStage {
        self.part.stage
    }

    /// Anything else worth showing.
    pub fn extra(self) -> &'a ExtraDetails {
        &self.part.extra
    }

    /// Its full definition, as the disk cache stores it.
    pub fn def(self) -> SchemaDef {
        self.part.def()
    }

    /// Everything in it, ordered by kind, then name.
    pub fn objects(self) -> impl ExactSizeIterator<Item = ObjectView<'a>> {
        self.part.objects.iter().enumerate().map(move |(index, object)| ObjectView {
            schema: self,
            index: index as u32,
            object,
        })
    }

    /// Finds a table or view by name, comparing case the way the server does.
    pub fn relation(self, name: &str) -> Option<ObjectView<'a>> {
        self.named(name, |o| o.kind().is_relation())
    }

    /// Finds an object by kind and name, comparing case the way the server does.
    pub fn object(self, name: &ObjectName) -> Option<ObjectView<'a>> {
        self.named(&name.name, |o| o.kind() == name.kind && o.variant() == name.variant)
    }

    /// Objects whose name starts with `prefix`, ignoring case, in name order.
    pub fn objects_with_prefix(self, prefix: &str) -> impl Iterator<Item = ObjectView<'a>> {
        let found = self.part.object_names.prefix(prefix, &self.part.texts);
        found.iter().filter_map(move |&index| self.object_at(index))
    }

    /// Objects with words that start with parts of `typed`, in name order.
    pub fn objects_with_word_start(self, typed: &str) -> impl Iterator<Item = ObjectView<'a>> {
        let part = self.part;
        part.object_names
            .word_start(typed, &part.texts, |i| part.texts.get(part.objects[i as usize].name))
            .filter_map(move |index| self.object_at(index))
    }

    /// Columns anywhere in the schema whose name equals `name`, ignoring case.
    pub fn columns_named(self, name: &str) -> impl Iterator<Item = ColumnView<'a>> {
        let found = self.part.column_names.exact(name, &self.part.texts);
        found.iter().filter_map(move |&index| self.column_at(index))
    }

    /// Columns anywhere in the schema whose name starts with `prefix`, ignoring
    /// case, in name order.
    pub fn columns_with_prefix(self, prefix: &str) -> impl Iterator<Item = ColumnView<'a>> {
        let found = self.part.column_names.prefix(prefix, &self.part.texts);
        found.iter().filter_map(move |&index| self.column_at(index))
    }

    /// Columns anywhere in the schema with words that start with parts of
    /// `typed`, in name order.
    pub fn columns_with_word_start(self, typed: &str) -> impl Iterator<Item = ColumnView<'a>> {
        let part = self.part;
        part.column_names
            .word_start(typed, &part.texts, |i| part.texts.get(part.columns[i as usize].name))
            .filter_map(move |index| self.column_at(index))
    }

    pub(crate) fn object_at(self, index: u32) -> Option<ObjectView<'a>> {
        let object = self.part.objects.get(index as usize)?;
        Some(ObjectView { schema: self, index, object })
    }

    fn column_at(self, index: u32) -> Option<ColumnView<'a>> {
        let column = self.part.columns.get(index as usize)?;
        Some(ColumnView { object: self.object_at(column.object)?, position: index, column })
    }

    fn named(self, name: &str, wanted: impl Fn(ObjectView<'a>) -> bool) -> Option<ObjectView<'a>> {
        let case_matters = |kind| {
            !matches!(kind, ObjectKind::Procedure | ObjectKind::Function)
                && !self.snapshot.settings().name_case.ignores_case()
                && !self.part.ignores_case
        };
        let found = self.part.object_names.exact(name, &self.part.texts);
        found
            .iter()
            .filter_map(|&index| self.object_at(index))
            .find(|&o| wanted(o) && (o.name() == name || !case_matters(o.kind())))
    }
}

/// A table, view, routine or trigger.
#[derive(Clone, Copy, Debug)]
pub struct ObjectView<'a> {
    schema: SchemaView<'a>,
    index: u32,
    object: &'a Object,
}

impl<'a> ObjectView<'a> {
    /// Its id in this snapshot.
    pub fn id(self) -> ObjectId {
        ObjectId { schema: self.schema.id, index: self.index }
    }

    /// The schema that holds it.
    pub fn schema(self) -> SchemaView<'a> {
        self.schema
    }

    /// What it is.
    pub fn kind(self) -> ObjectKind {
        self.object.kind
    }

    /// Its name, without quotes.
    pub fn name(self) -> &'a str {
        self.part().texts.get(self.object.name)
    }

    /// See [`ObjectName::variant`].
    pub fn variant(self) -> &'a str {
        self.part().texts.get(self.object.variant)
    }

    /// Its kind, name and variant.
    pub fn object_name(self) -> ObjectName {
        ObjectName { kind: self.kind(), name: self.name().into(), variant: self.variant().into() }
    }

    /// The table a trigger belongs to.
    pub fn parent(self) -> Option<&'a str> {
        self.object.parent.map(|text| self.part().texts.get(text))
    }

    /// The comment stored with it. Untrusted text.
    pub fn comment(self) -> &'a str {
        self.part().texts.get(self.object.comment)
    }

    /// A function's return type.
    pub fn returns(self) -> Option<&'a str> {
        self.object.returns.map(|text| self.part().texts.get(text))
    }

    /// The definition, once loaded.
    pub fn source(self) -> Option<&'a str> {
        self.object.source.as_deref()
    }

    /// Anything else worth showing.
    pub fn extra(self) -> Option<&'a ExtraDetails> {
        self.part().object_extra.get(&self.index)
    }

    /// Its columns in table order. Empty also when they have not loaded: see
    /// [`SchemaView::stage`].
    pub fn columns(self) -> impl ExactSizeIterator<Item = ColumnView<'a>> + Clone {
        let range = self.object.columns.range();
        let start = range.start;
        self.part().columns[range].iter().enumerate().map(move |(at, column)| ColumnView {
            object: self,
            position: (start + at) as u32,
            column,
        })
    }

    /// Finds a column by name. Column names always ignore case.
    pub fn column(self, name: &str) -> Option<ColumnView<'a>> {
        let folded = fold(name);
        self.columns().find(|c| c.name() == name || fold(c.name()) == folded)
    }

    /// Its indexes, including the primary key.
    pub fn indexes(self) -> impl ExactSizeIterator<Item = IndexView<'a>> {
        self.part().indexes[self.object.indexes.range()]
            .iter()
            .map(move |index| IndexView { part: self.part(), index })
    }

    /// Its primary key.
    pub fn primary_key(self) -> Option<IndexView<'a>> {
        self.indexes().find(|index| index.is_primary())
    }

    /// Foreign keys declared on it.
    pub fn foreign_keys(self) -> impl ExactSizeIterator<Item = ForeignKeyView<'a>> {
        self.part().foreign_keys[self.object.foreign_keys.range()]
            .iter()
            .map(move |key| ForeignKeyView { schema: self.schema, key })
    }

    /// Foreign keys in any schema that point to it, ordered by schema.
    pub fn referenced_by(self) -> impl Iterator<Item = ForeignKeyView<'a>> {
        let (schema, table) = (&self.part().folded, fold(self.name()));
        self.schema.snapshot.schemas().flat_map(move |other| {
            other
                .part
                .keys_to(schema, &table)
                .map(|key| ForeignKeyView { schema: other, key })
                .filter(|key| key.points_to(self))
                .collect::<Vec<_>>()
        })
    }

    /// Routine parameters in order.
    pub fn parameters(self) -> impl ExactSizeIterator<Item = ParameterDef> + 'a {
        let part = self.part();
        part.parameters[self.object.parameters.range()].iter().map(|parameter| ParameterDef {
            name: part.texts.get(parameter.name).to_owned(),
            type_name: part.texts.get(parameter.type_name).to_owned(),
            mode: parameter.mode,
        })
    }

    /// Its full definition.
    pub fn def(self) -> ObjectDef {
        self.part().object_def(self.index as usize)
    }

    fn part(self) -> &'a SchemaPart {
        self.schema.part
    }
}

/// A column of a table or view.
#[derive(Clone, Copy, Debug)]
pub struct ColumnView<'a> {
    object: ObjectView<'a>,
    /// Its place in the schema's array of columns.
    position: u32,
    column: &'a Column,
}

impl<'a> ColumnView<'a> {
    /// Its id in this snapshot.
    pub fn id(self) -> ColumnId {
        let first = self.object.object.columns.range().start as u32;
        ColumnId { object: self.object.id(), index: self.position - first }
    }

    /// The table or view that holds it.
    pub fn object(self) -> ObjectView<'a> {
        self.object
    }

    /// Its name, without quotes.
    pub fn name(self) -> &'a str {
        self.part().texts.get(self.column.name)
    }

    /// The full type as the server writes it.
    pub fn type_name(self) -> &'a str {
        self.part().texts.get(self.column.type_name)
    }

    /// The comment stored with it. Untrusted text.
    pub fn comment(self) -> &'a str {
        self.part().texts.get(self.column.comment)
    }

    /// The default, as the server writes it.
    pub fn default(self) -> Option<&'a str> {
        self.column.default.map(|text| self.part().texts.get(text))
    }

    /// Whether it accepts `NULL`.
    pub fn is_nullable(self) -> bool {
        self.column.nullable
    }

    /// Whether it is part of the primary key.
    pub fn is_primary_key(self) -> bool {
        self.column.primary
    }

    /// Whether it is part of a foreign key.
    pub fn is_foreign_key(self) -> bool {
        self.column.foreign
    }

    /// The allowed values of an enumerated type, without quotes.
    pub fn allowed_values(self) -> impl ExactSizeIterator<Item = &'a str> + Clone {
        self.part().list(self.column.allowed_values)
    }

    /// Anything else worth showing.
    pub fn extra(self) -> Option<&'a ExtraDetails> {
        self.part().column_extra.get(&self.position)
    }

    fn part(self) -> &'a SchemaPart {
        self.object.schema.part
    }
}

/// An index or key.
#[derive(Clone, Copy, Debug)]
pub struct IndexView<'a> {
    part: &'a SchemaPart,
    index: &'a Index,
}

impl<'a> IndexView<'a> {
    /// Its name.
    pub fn name(self) -> &'a str {
        self.part.texts.get(self.index.name)
    }

    /// Whether it is the primary key.
    pub fn is_primary(self) -> bool {
        self.index.primary
    }

    /// Whether it rejects duplicates.
    pub fn is_unique(self) -> bool {
        self.index.unique
    }

    /// Its columns in index order. Leaves out expressions.
    pub fn columns(self) -> impl ExactSizeIterator<Item = &'a str> + Clone {
        self.part.list(self.index.columns)
    }
}

/// A foreign key.
#[derive(Clone, Copy, Debug)]
pub struct ForeignKeyView<'a> {
    schema: SchemaView<'a>,
    key: &'a ForeignKey,
}

impl<'a> ForeignKeyView<'a> {
    /// The constraint's name.
    pub fn name(self) -> &'a str {
        self.schema.part.texts.get(self.key.name)
    }

    /// The table that declares it.
    pub fn table(self) -> ObjectView<'a> {
        let object = &self.schema.part.objects[self.key.object as usize];
        ObjectView { schema: self.schema, index: self.key.object, object }
    }

    /// The schema and name of the table it points to.
    pub fn target_name(self) -> (&'a str, &'a str) {
        let texts = &self.schema.part.texts;
        (texts.get(self.key.referenced_schema), texts.get(self.key.referenced_table))
    }

    /// The table it points to, if the catalog has it.
    pub fn target(self) -> Option<ObjectView<'a>> {
        let (schema, table) = self.target_name();
        self.schema.snapshot.schema(schema)?.relation(table)
    }

    /// Pairs of its own column and the column it points to.
    pub fn column_pairs(self) -> impl ExactSizeIterator<Item = (&'a str, &'a str)> + Clone {
        let part = self.schema.part;
        part.list(self.key.columns).zip(part.list(self.key.referenced_columns))
    }

    fn points_to(self, table: ObjectView<'_>) -> bool {
        let same =
            |a: &str, b: &str| a == b || self.schema.snapshot.settings().name_case.ignores_case();
        let (schema, name) = self.target_name();
        table.kind().is_relation() && same(schema, table.schema.name()) && same(name, table.name())
    }
}
