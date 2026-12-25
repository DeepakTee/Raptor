//! One schema's data: names stored once, objects in flat arrays, and indexes
//! over them (CAT-1 to CAT-3).

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::Range,
    sync::Arc,
};

use crate::{
    ColumnDef, ExtraDetails, ForeignKeyDef, IndexDef, LoadStage, ObjectDef, ObjectKind,
    ParameterDef, ParameterMode, SchemaDef,
    name::{fold, matches_word_starts, word_starts},
};

/// A text in a schema's [`Texts`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Text(u32);

/// Every distinct text of a schema, one after another.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Texts {
    joined: String,
    ends: Vec<u32>,
}

impl Texts {
    pub(crate) fn get(&self, text: Text) -> &str {
        let index = text.0 as usize;
        let start = index.checked_sub(1).map_or(0, |i| self.ends[i] as usize);
        &self.joined[start..self.ends[index] as usize]
    }
}

/// Positions in one of the flat arrays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Run {
    start: u32,
    len: u32,
}

impl Run {
    pub(crate) fn range(self) -> Range<usize> {
        self.start as usize..(self.start + self.len) as usize
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Object {
    pub kind: ObjectKind,
    pub name: Text,
    pub variant: Text,
    pub parent: Option<Text>,
    pub comment: Text,
    pub returns: Option<Text>,
    pub columns: Run,
    pub indexes: Run,
    pub foreign_keys: Run,
    pub parameters: Run,
    pub source: Option<Arc<str>>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Column {
    pub object: u32,
    pub name: Text,
    pub type_name: Text,
    pub comment: Text,
    pub default: Option<Text>,
    pub allowed_values: Run,
    pub nullable: bool,
    pub primary: bool,
    pub foreign: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Index {
    pub name: Text,
    pub primary: bool,
    pub unique: bool,
    pub columns: Run,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ForeignKey {
    pub object: u32,
    pub name: Text,
    pub columns: Run,
    pub referenced_schema: Text,
    pub referenced_table: Text,
    pub referenced_columns: Run,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Parameter {
    pub name: Text,
    pub type_name: Text,
    pub mode: ParameterMode,
}

/// Finds names by exact text, prefix and word start, ignoring case.
///
/// `items` are positions in the array being indexed. Items with the same folded
/// name sit together, so each distinct name is compared once.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct NameIndex {
    /// Distinct folded names in order, and where their items end.
    names: Vec<(Text, u32)>,
    items: Vec<u32>,
    /// Every word of every distinct name: the word's first letter, and the
    /// name's position in `names`. In order, without repeats.
    words: Vec<(char, u32)>,
}

impl NameIndex {
    /// `entries` are (name, item).
    fn build(entries: impl Iterator<Item = (Text, u32)>, texts: &mut TextsBuilder) -> Self {
        let mut groups = BTreeMap::<String, (Vec<u32>, HashSet<char>)>::new();
        for (name, item) in entries {
            let name = texts.texts.get(name);
            let folded = fold(name);
            let letters: Vec<char> =
                word_starts(name).iter().filter_map(|&at| folded[at..].chars().next()).collect();
            let group = groups.entry(folded).or_default();
            group.0.push(item);
            group.1.extend(letters);
        }
        let mut index = Self::default();
        for (folded, (items, letters)) in groups {
            let position = as_u32(index.names.len());
            index.words.extend(letters.into_iter().map(|letter| (letter, position)));
            index.items.extend(items);
            index.names.push((texts.add(&folded), as_u32(index.items.len())));
        }
        index.words.sort_unstable();
        index.words.shrink_to_fit();
        index
    }

    fn items_of(&self, names: Range<usize>) -> &[u32] {
        let end_of = |i: usize| self.names[i].1 as usize;
        let start = names.start.checked_sub(1).map_or(0, end_of);
        &self.items[start..names.end.checked_sub(1).map_or(0, end_of).max(start)]
    }

    /// Items whose name equals `name`, ignoring case.
    pub(crate) fn exact(&self, name: &str, texts: &Texts) -> &[u32] {
        let folded = fold(name);
        match self.names.binary_search_by(|&(text, _)| texts.get(text).cmp(&folded)) {
            Ok(at) => self.items_of(at..at + 1),
            Err(_) => &[],
        }
    }

    /// Items whose name starts with `prefix`, ignoring case, in name order.
    pub(crate) fn prefix(&self, prefix: &str, texts: &Texts) -> &[u32] {
        let folded = fold(prefix);
        let start = self.names.partition_point(|&(text, _)| texts.get(text) < folded.as_str());
        let len =
            self.names[start..].partition_point(|&(text, _)| texts.get(text).starts_with(&folded));
        self.items_of(start..start + len)
    }

    /// Items with words that start with parts of `typed`, in name order.
    /// `original` returns an item's name as written, which shows where words are.
    pub(crate) fn word_start<'a>(
        &'a self,
        typed: &str,
        texts: &'a Texts,
        original: impl Fn(u32) -> &'a str + 'a,
    ) -> impl Iterator<Item = u32> + 'a {
        let typed = fold(typed);
        let first = typed.chars().find(|c| c.is_alphanumeric());
        let words = first.map_or(&[][..], |first| {
            let start = self.words.partition_point(|&(letter, _)| letter < first);
            let len = self.words[start..].partition_point(|&(letter, _)| letter == first);
            &self.words[start..start + len]
        });
        words.iter().flat_map(move |&(_, name)| {
            let name = name as usize;
            let folded = texts.get(self.names[name].0);
            // Two spellings of one name may have different words: orderId, orderid.
            let mut previous = None::<(&str, bool)>;
            let mut matching = Vec::new();
            for &item in self.items_of(name..name + 1) {
                let written = original(item);
                let matches = match previous {
                    Some((same, matches)) if same == written => matches,
                    _ => matches_word_starts(&typed, folded, &word_starts(written)),
                };
                previous = Some((written, matches));
                if matches {
                    matching.push(item);
                }
            }
            matching
        })
    }
}

/// One schema. Never changes, and is shared by every snapshot that includes it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SchemaPart {
    pub name: Box<str>,
    pub folded: Box<str>,
    /// Names ignore case here, whatever the server's setting.
    pub ignores_case: bool,
    pub stage: LoadStage,
    pub texts: Texts,
    /// Ordered by kind, then name, then variant.
    pub objects: Vec<Object>,
    /// Grouped by object, in table order.
    pub columns: Vec<Column>,
    pub indexes: Vec<Index>,
    pub foreign_keys: Vec<ForeignKey>,
    pub parameters: Vec<Parameter>,
    /// Texts that indexes, keys and value lists point into.
    pub lists: Vec<Text>,
    pub object_names: NameIndex,
    pub column_names: NameIndex,
    /// Folded schema and table that foreign keys point to, in order.
    pub referenced: Vec<(Text, Text, u32)>,
    pub extra: ExtraDetails,
    /// Kept apart because few objects have any.
    pub object_extra: BTreeMap<u32, ExtraDetails>,
    pub column_extra: BTreeMap<u32, ExtraDetails>,
}

#[derive(Default)]
struct TextsBuilder {
    texts: Texts,
    known: HashMap<Box<str>, Text>,
}

impl TextsBuilder {
    fn add(&mut self, text: &str) -> Text {
        if let Some(&known) = self.known.get(text) {
            return known;
        }
        let new = Text(as_u32(self.texts.ends.len()));
        self.texts.joined.push_str(text);
        self.texts.ends.push(as_u32(self.texts.joined.len()));
        self.known.insert(text.into(), new);
        new
    }
}

fn as_u32(n: usize) -> u32 {
    u32::try_from(n).expect("one schema's names and comments stay under 4 GB")
}

fn run(start: usize, end: usize) -> Run {
    Run { start: as_u32(start), len: as_u32(end - start) }
}

impl SchemaPart {
    /// Builds a part. The order of `def.objects` does not matter; if two have the
    /// same kind, name and variant, the first one counts.
    pub(crate) fn build(def: SchemaDef, stage: LoadStage) -> Self {
        let SchemaDef { name, objects: mut defs, ignores_case, extra } = def;
        fn key(def: &ObjectDef) -> (ObjectKind, &str, &str) {
            (def.kind, &def.name, &def.variant)
        }
        defs.sort_by(|a, b| key(a).cmp(&key(b)));
        defs.dedup_by(|a, b| key(a) == key(b));

        let mut texts = TextsBuilder::default();
        let mut lists = Vec::new();
        let mut objects = Vec::with_capacity(defs.len());
        let mut columns = Vec::with_capacity(defs.iter().map(|d| d.columns.len()).sum());
        let (mut indexes, mut foreign_keys, mut parameters) = (Vec::new(), Vec::new(), Vec::new());
        let mut referenced = Vec::new();
        let (mut object_extra, mut column_extra) = (BTreeMap::new(), BTreeMap::new());

        fn list(texts: &mut TextsBuilder, lists: &mut Vec<Text>, items: &[String]) -> Run {
            let start = lists.len();
            lists.extend(items.iter().map(|item| texts.add(item)));
            run(start, lists.len())
        }

        for (number, def) in defs.into_iter().enumerate() {
            let number = as_u32(number);
            let folded = |names: &[String]| names.iter().map(|n| fold(n)).collect::<Vec<_>>();
            let primary: Vec<_> =
                def.indexes.iter().filter(|i| i.primary).flat_map(|i| folded(&i.columns)).collect();
            let foreign: Vec<_> =
                def.foreign_keys.iter().flat_map(|k| folded(&k.columns)).collect();
            let first_column = columns.len();
            for column in def.columns {
                let name = fold(&column.name);
                if !column.extra.is_empty() {
                    column_extra.insert(as_u32(columns.len()), column.extra);
                }
                columns.push(Column {
                    object: number,
                    name: texts.add(&column.name),
                    type_name: texts.add(&column.type_name),
                    comment: texts.add(&column.comment),
                    default: column.default.as_deref().map(|d| texts.add(d)),
                    allowed_values: list(&mut texts, &mut lists, &column.allowed_values),
                    nullable: column.nullable,
                    primary: primary.contains(&name),
                    foreign: foreign.contains(&name),
                });
            }
            let first_index = indexes.len();
            for index in &def.indexes {
                indexes.push(Index {
                    name: texts.add(&index.name),
                    primary: index.primary,
                    unique: index.unique,
                    columns: list(&mut texts, &mut lists, &index.columns),
                });
            }
            let first_key = foreign_keys.len();
            for key in &def.foreign_keys {
                referenced.push((
                    texts.add(&fold(&key.referenced_schema)),
                    texts.add(&fold(&key.referenced_table)),
                    as_u32(foreign_keys.len()),
                ));
                foreign_keys.push(ForeignKey {
                    object: number,
                    name: texts.add(&key.name),
                    columns: list(&mut texts, &mut lists, &key.columns),
                    referenced_schema: texts.add(&key.referenced_schema),
                    referenced_table: texts.add(&key.referenced_table),
                    referenced_columns: list(&mut texts, &mut lists, &key.referenced_columns),
                });
            }
            let first_parameter = parameters.len();
            for parameter in &def.parameters {
                parameters.push(Parameter {
                    name: texts.add(&parameter.name),
                    type_name: texts.add(&parameter.type_name),
                    mode: parameter.mode,
                });
            }
            if !def.extra.is_empty() {
                object_extra.insert(number, def.extra);
            }
            objects.push(Object {
                kind: def.kind,
                name: texts.add(&def.name),
                variant: texts.add(&def.variant),
                parent: def.parent.as_deref().map(|p| texts.add(p)),
                comment: texts.add(&def.comment),
                returns: def.returns.as_deref().map(|r| texts.add(r)),
                columns: run(first_column, columns.len()),
                indexes: run(first_index, indexes.len()),
                foreign_keys: run(first_key, foreign_keys.len()),
                parameters: run(first_parameter, parameters.len()),
                source: def.source.map(Into::into),
            });
        }

        let object_names = NameIndex::build(objects.iter().map(|o| o.name).zip(0..), &mut texts);
        let column_names = NameIndex::build(columns.iter().map(|c| c.name).zip(0..), &mut texts);
        let mut texts = texts.texts;
        referenced.sort_by(|a, b| {
            let key = |r: &(Text, Text, u32)| (texts.get(r.0), texts.get(r.1), r.2);
            key(a).cmp(&key(b))
        });
        texts.joined.shrink_to_fit();
        texts.ends.shrink_to_fit();
        lists.shrink_to_fit();
        Self {
            folded: fold(&name).into(),
            name: name.into(),
            ignores_case,
            stage,
            texts,
            objects,
            columns,
            indexes,
            foreign_keys,
            parameters,
            lists,
            object_names,
            column_names,
            referenced,
            extra,
            object_extra,
            column_extra,
        }
    }

    pub(crate) fn list(&self, items: Run) -> impl ExactSizeIterator<Item = &str> + Clone {
        self.lists[items.range()].iter().map(|&text| self.texts.get(text))
    }

    /// Foreign keys that point to a table, whose folded names are given.
    pub(crate) fn keys_to(&self, schema: &str, table: &str) -> impl Iterator<Item = &ForeignKey> {
        let key = |&(s, t, _): &(Text, Text, u32)| (self.texts.get(s), self.texts.get(t));
        let start = self.referenced.partition_point(|r| key(r) < (schema, table));
        let len = self.referenced[start..].partition_point(|r| key(r) == (schema, table));
        self.referenced[start..start + len].iter().map(|r| &self.foreign_keys[r.2 as usize])
    }

    /// The definition of one object, equal to what it was built from.
    pub(crate) fn object_def(&self, number: usize) -> ObjectDef {
        let text = |t: Text| self.texts.get(t).to_owned();
        let texts = |items: Run| self.list(items).map(str::to_owned).collect::<Vec<_>>();
        let object = &self.objects[number];
        ObjectDef {
            kind: object.kind,
            name: text(object.name),
            variant: text(object.variant),
            parent: object.parent.map(text),
            comment: text(object.comment),
            columns: object
                .columns
                .range()
                .map(|at| {
                    let column = &self.columns[at];
                    ColumnDef {
                        name: text(column.name),
                        type_name: text(column.type_name),
                        nullable: column.nullable,
                        default: column.default.map(text),
                        allowed_values: texts(column.allowed_values),
                        comment: text(column.comment),
                        extra: self.column_extra.get(&as_u32(at)).cloned().unwrap_or_default(),
                    }
                })
                .collect(),
            indexes: self.indexes[object.indexes.range()]
                .iter()
                .map(|index| IndexDef {
                    name: text(index.name),
                    primary: index.primary,
                    unique: index.unique,
                    columns: texts(index.columns),
                })
                .collect(),
            foreign_keys: self.foreign_keys[object.foreign_keys.range()]
                .iter()
                .map(|key| ForeignKeyDef {
                    name: text(key.name),
                    columns: texts(key.columns),
                    referenced_schema: text(key.referenced_schema),
                    referenced_table: text(key.referenced_table),
                    referenced_columns: texts(key.referenced_columns),
                })
                .collect(),
            parameters: self.parameters[object.parameters.range()]
                .iter()
                .map(|parameter| ParameterDef {
                    name: text(parameter.name),
                    type_name: text(parameter.type_name),
                    mode: parameter.mode,
                })
                .collect(),
            returns: object.returns.map(text),
            source: object.source.as_deref().map(str::to_owned),
            extra: self.object_extra.get(&as_u32(number)).cloned().unwrap_or_default(),
        }
    }

    /// The whole schema's definition.
    pub(crate) fn def(&self) -> SchemaDef {
        SchemaDef {
            name: self.name.to_string(),
            objects: (0..self.objects.len()).map(|number| self.object_def(number)).collect(),
            ignores_case: self.ignores_case,
            extra: self.extra.clone(),
        }
    }
}
