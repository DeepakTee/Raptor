use std::{collections::HashMap, sync::Arc};

use serde::{Deserialize, Serialize};

use crate::{
    CatalogDelta, ColumnId, ColumnView, LoadStage, ObjectDef, ObjectId, ObjectName, ObjectView,
    SchemaChange, SchemaDef, SchemaId, SchemaNames, SchemaView, ServerSettings, name::fold,
    part::SchemaPart,
};

/// Grows by one with every published snapshot.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct CatalogVersion(pub u64);

/// Everything known about a server's schemas at one moment. Never changes.
///
/// The default is an empty catalog, which is what a tab without a connection uses.
#[derive(Clone, Debug, Default)]
pub struct CatalogSnapshot {
    version: CatalogVersion,
    settings: ServerSettings,
    /// Ordered by folded name, then name. Shared between snapshots (CAT-3).
    schemas: Vec<Arc<SchemaPart>>,
}

impl CatalogSnapshot {
    /// This snapshot's version.
    pub fn version(&self) -> CatalogVersion {
        self.version
    }

    /// The settings of the server it describes.
    pub fn settings(&self) -> &ServerSettings {
        &self.settings
    }

    /// Every schema, in name order.
    pub fn schemas(&self) -> impl ExactSizeIterator<Item = SchemaView<'_>> {
        self.schemas
            .iter()
            .enumerate()
            .map(|(id, part)| SchemaView::new(self, SchemaId(id as u32), part))
    }

    /// Finds a schema by name, comparing case the way the server does.
    pub fn schema(&self, name: &str) -> Option<SchemaView<'_>> {
        let folded = fold(name);
        let start = self.schemas.partition_point(|part| *part.folded < *folded);
        self.schemas().skip(start).take_while(|schema| schema.part.folded[..] == folded).find(
            |schema| {
                let ignores = self.settings.name_case.ignores_case() || schema.part.ignores_case;
                ignores || schema.name() == name
            },
        )
    }

    /// The schema with an id from this snapshot.
    pub fn schema_by_id(&self, id: SchemaId) -> Option<SchemaView<'_>> {
        self.schemas.get(id.0 as usize).map(|part| SchemaView::new(self, id, part))
    }

    /// The object with an id from this snapshot.
    pub fn object_by_id(&self, id: ObjectId) -> Option<ObjectView<'_>> {
        self.schema_by_id(id.schema)?.object_at(id.index)
    }

    /// The column with an id from this snapshot.
    pub fn column_by_id(&self, id: ColumnId) -> Option<ColumnView<'_>> {
        self.object_by_id(id.object)?.columns().nth(id.index as usize)
    }

    /// The column that a server means by these names. `None` if it is not known, or
    /// if several fit.
    pub fn column(&self, schema: &str, table: &str, column: &str) -> Option<ColumnView<'_>> {
        let table = self.schema(schema)?.relation(table)?;
        if let Some(exact) = table.columns().find(|c| c.name() == column) {
            return Some(exact);
        }
        // Only MySQL ignores case here, and there no two columns differ just by it.
        let folded = fold(column);
        let mut found = table.columns().filter(|c| fold(c.name()) == folded);
        found.next().filter(|_| found.next().is_none())
    }

    /// The next snapshot, with `delta` applied. Schemas that do not change are
    /// shared with this one, not copied.
    pub fn apply(&self, delta: CatalogDelta) -> Self {
        let mut next = self.clone();
        next.version.0 += 1;
        if let Some(settings) = delta.settings {
            next.settings = settings;
        }
        for change in delta.changes {
            next.change(change);
        }
        next
    }

    fn change(&mut self, change: SchemaChange) {
        match change {
            SchemaChange::Names(schemas) => {
                let mut old: HashMap<_, _> =
                    self.schemas.drain(..).map(|part| (part.name.clone(), part)).collect();
                for names in schemas {
                    let part = old.remove(names.name.as_str());
                    self.put(with_names(part, names));
                }
            }
            SchemaChange::Structure(def) => {
                let part = SchemaPart::build(def, LoadStage::Structure);
                // Keep sharing the old part if the refresh found nothing new.
                if self.part(&part.name).is_none_or(|old| **old != part) {
                    self.put(Arc::new(part));
                }
            }
            SchemaChange::Object { schema, object } => self.edit(schema, |objects| {
                match position(objects, &object.object_name()) {
                    Some(at) => objects[at] = object,
                    None => objects.push(object),
                }
                true
            }),
            SchemaChange::ObjectRemoved { schema, object } => {
                self.edit(schema, |objects| match position(objects, &object) {
                    Some(at) => {
                        objects.swap_remove(at);
                        true
                    }
                    None => false,
                });
            }
            SchemaChange::Source { schema, object, text } => {
                self.edit(schema, |objects| match position(objects, &object) {
                    Some(at) => {
                        objects[at].source = Some(text);
                        true
                    }
                    None => false,
                });
            }
        }
    }

    fn part(&self, name: &str) -> Option<&Arc<SchemaPart>> {
        self.schemas.iter().find(|part| *part.name == *name)
    }

    /// Adds a part, or replaces the one with the same name.
    fn put(&mut self, part: Arc<SchemaPart>) {
        let key = |p: &SchemaPart| (p.folded.clone(), p.name.clone());
        match self.schemas.binary_search_by_key(&key(&part), |p| key(p)) {
            Ok(at) => self.schemas[at] = part,
            Err(at) => self.schemas.insert(at, part),
        }
    }

    /// Changes one schema's objects. `edit` returns whether it changed anything.
    fn edit(&mut self, schema: String, edit: impl FnOnce(&mut Vec<ObjectDef>) -> bool) {
        let old = self.part(&schema);
        let stage = old.map_or(LoadStage::Names, |part| part.stage);
        let mut def =
            old.map_or_else(|| SchemaDef { name: schema, ..SchemaDef::default() }, |p| p.def());
        if edit(&mut def.objects) {
            self.put(Arc::new(SchemaPart::build(def, stage)));
        }
    }
}

fn position(objects: &[ObjectDef], name: &ObjectName) -> Option<usize> {
    objects
        .iter()
        .position(|o| o.kind == name.kind && o.name == name.name && o.variant == name.variant)
}

/// A schema after stage 1. Objects that are still there keep what was known.
fn with_names(old: Option<Arc<SchemaPart>>, names: SchemaNames) -> Arc<SchemaPart> {
    let SchemaNames { name, objects: mut wanted } = names;
    wanted.sort();
    wanted.dedup();
    let old_def = old.as_ref().map(|part| part.def());
    if let (Some(part), Some(def)) = (&old, &old_def) {
        // Both are ordered by kind, then name.
        if def.objects.iter().map(ObjectDef::object_name).eq(wanted.iter().cloned()) {
            return part.clone();
        }
    }
    let SchemaDef { objects, ignores_case, extra, .. } = old_def.unwrap_or_default();
    let mut known: HashMap<_, _> = objects.into_iter().map(|o| (o.object_name(), o)).collect();
    let objects = wanted
        .into_iter()
        .map(|n| {
            known.remove(&n).unwrap_or_else(|| ObjectDef {
                variant: n.variant,
                ..ObjectDef::new(n.kind, n.name)
            })
        })
        .collect();
    Arc::new(SchemaPart::build(SchemaDef { name, objects, ignores_case, extra }, LoadStage::Names))
}
