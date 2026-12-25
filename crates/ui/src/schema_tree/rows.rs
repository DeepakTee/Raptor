//! What the tree lists, as a flat list of rows. A row points into a snapshot,
//! so a list for thousands of tables holds no text.

use std::collections::{HashMap, HashSet};

use raptor_app::catalog::{
    CatalogSnapshot, LoadStage, ObjectId, ObjectKind, ObjectName, ObjectView, SchemaId, SchemaView,
};

/// The parts of a schema.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Tables,
    Views,
    Routines,
    Triggers,
}

impl Group {
    pub const ALL: [Self; 4] = [Self::Tables, Self::Views, Self::Routines, Self::Triggers];

    pub fn of(kind: ObjectKind) -> Self {
        match kind {
            ObjectKind::Table => Self::Tables,
            ObjectKind::View => Self::Views,
            ObjectKind::Procedure | ObjectKind::Function => Self::Routines,
            ObjectKind::Trigger => Self::Triggers,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Tables => "Tables",
            Self::Views => "Views",
            Self::Routines => "Routines",
            Self::Triggers => "Triggers",
        }
    }
}

/// The parts of an object that are closed at first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Indexes,
    ForeignKeys,
    Triggers,
    Extra,
}

impl Section {
    const ALL: [Self; 4] = [Self::Indexes, Self::ForeignKeys, Self::Triggers, Self::Extra];

    pub fn label(self) -> &'static str {
        match self {
            Self::Indexes => "Keys and indexes",
            Self::ForeignKeys => "Foreign keys",
            Self::Triggers => "Triggers",
            Self::Extra => "More details",
        }
    }

    pub fn count(self, object: ObjectView<'_>) -> usize {
        match self {
            Self::Indexes => object.indexes().len(),
            Self::ForeignKeys => object.foreign_keys().len(),
            Self::Triggers if object.kind() == ObjectKind::Table => triggers(object).count(),
            Self::Triggers => 0,
            Self::Extra => object.extra().map_or(0, |extra| extra.len()),
        }
    }
}

/// The triggers of a table.
pub fn triggers<'a>(table: ObjectView<'a>) -> impl Iterator<Item = ObjectView<'a>> {
    let own = move |object: &ObjectView<'a>| {
        object.kind() == ObjectKind::Trigger && object.parent() == Some(table.name())
    };
    table.schema().objects().filter(own)
}

/// One row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Row {
    Schema(SchemaId),
    Group(SchemaId, Group),
    Object(ObjectId),
    /// Stands where the columns will be.
    Unloaded(ObjectId),
    Column(ObjectId, u32),
    Parameter(ObjectId, u32),
    Section(ObjectId, Section),
    /// One line of a section.
    Entry(ObjectId, Section, u32),
}

impl Row {
    /// How far it is moved to the right.
    pub fn depth(self) -> usize {
        match self {
            Self::Schema(_) => 0,
            Self::Group(..) => 1,
            Self::Object(_) => 2,
            Self::Unloaded(_) | Self::Column(..) | Self::Parameter(..) | Self::Section(..) => 3,
            Self::Entry(..) => 4,
        }
    }

    /// The object that it belongs to.
    pub fn object(self) -> Option<ObjectId> {
        match self {
            Self::Schema(_) | Self::Group(..) => None,
            Self::Object(id)
            | Self::Unloaded(id)
            | Self::Column(id, _)
            | Self::Parameter(id, _)
            | Self::Section(id, _)
            | Self::Entry(id, ..) => Some(id),
        }
    }

    pub fn schema(self) -> SchemaId {
        match self {
            Self::Schema(id) | Self::Group(id, _) => id,
            _ => self.object().map_or(SchemaId(0), |id| id.schema),
        }
    }

    /// Whether something is inside.
    pub fn opens(self) -> bool {
        matches!(self, Self::Schema(_) | Self::Group(..) | Self::Object(_) | Self::Section(..))
    }
}

/// A row by its names, which are the same in the next snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    pub schema: String,
    pub object: Option<ObjectName>,
    pub part: Part,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Whole,
    Group(Group),
    Column(u32),
    Parameter(u32),
    Section(Section),
    Entry(Section, u32),
}

impl Place {
    pub fn schema(name: &str) -> Self {
        Self { schema: name.into(), object: None, part: Part::Whole }
    }

    pub fn group(name: &str, group: Group) -> Self {
        Self { schema: name.into(), object: None, part: Part::Group(group) }
    }

    pub fn object(schema: &str, object: ObjectName) -> Self {
        Self { schema: schema.into(), object: Some(object), part: Part::Whole }
    }

    pub fn of(row: Row, catalog: &CatalogSnapshot) -> Option<Self> {
        let schema = catalog.schema_by_id(row.schema())?.name().to_owned();
        let object = match row.object() {
            Some(id) => Some(name_of(catalog.object_by_id(id)?)),
            None => None,
        };
        let part = match row {
            Row::Schema(_) | Row::Object(_) | Row::Unloaded(_) => Part::Whole,
            Row::Group(_, group) => Part::Group(group),
            Row::Column(_, ix) => Part::Column(ix),
            Row::Parameter(_, ix) => Part::Parameter(ix),
            Row::Section(_, section) => Part::Section(section),
            Row::Entry(_, section, ix) => Part::Entry(section, ix),
        };
        Some(Self { schema, object, part })
    }

    pub fn find(&self, catalog: &CatalogSnapshot) -> Option<Row> {
        let schema = catalog.schema(&self.schema)?;
        let Some(name) = &self.object else {
            return Some(match self.part {
                Part::Group(group) => Row::Group(schema.id(), group),
                _ => Row::Schema(schema.id()),
            });
        };
        let id = schema.object(name)?.id();
        Some(match self.part {
            Part::Whole | Part::Group(_) => Row::Object(id),
            Part::Column(ix) => Row::Column(id, ix),
            Part::Parameter(ix) => Row::Parameter(id, ix),
            Part::Section(section) => Row::Section(id, section),
            Part::Entry(section, ix) => Row::Entry(id, section, ix),
        })
    }
}

pub fn name_of(object: ObjectView<'_>) -> ObjectName {
    ObjectName { kind: object.kind(), name: object.name().into() }
}

/// What the user has opened and closed. Groups are open unless closed; the rest
/// is closed unless opened.
#[derive(Clone, Debug, Default)]
pub struct Opened(HashSet<Place>);

impl Opened {
    fn is_group(place: &Place) -> bool {
        matches!(place.part, Part::Group(_))
    }

    pub fn set(&mut self, place: Place, open: bool) {
        if open == Self::is_group(&place) {
            self.0.remove(&place);
        } else {
            self.0.insert(place);
        }
    }
}

/// The rows of a snapshot.
#[derive(Default)]
pub struct Rows {
    pub list: Vec<Row>,
    /// Those of the list that are open.
    pub open: HashSet<Row>,
    /// How many objects each group has, after the filter.
    pub counts: HashMap<(SchemaId, Group), usize>,
}

impl Rows {
    /// Lists what is open. With a filter, only objects whose names have every
    /// word of it, and everything above them.
    pub fn new(catalog: &CatalogSnapshot, opened: &Opened, filter: &str) -> Self {
        let filter = filter.to_lowercase();
        let words: Vec<&str> = filter.split_whitespace().collect();
        // The other way round for groups, see `Opened`.
        let marked: HashSet<Row> = opened.0.iter().filter_map(|p| p.find(catalog)).collect();
        let mut rows = Self::default();
        for schema in catalog.schemas() {
            rows.add_schema(schema, &marked, &words);
        }
        rows
    }

    fn add_schema(&mut self, schema: SchemaView<'_>, marked: &HashSet<Row>, words: &[&str]) {
        let row = Row::Schema(schema.id());
        let fits = |name: &str| {
            let name = name.to_lowercase();
            words.iter().all(|word| name.contains(word))
        };
        // A schema that is searched for by its own name shows everything.
        let whole = words.is_empty() || fits(schema.name());
        let open = marked.contains(&row) || !whole;
        if whole && !open {
            self.list.push(row);
            return;
        }
        let mut found: [Vec<ObjectView<'_>>; 4] = Default::default();
        for object in schema.objects().filter(|object| whole || fits(object.name())) {
            found[Group::of(object.kind()) as usize].push(object);
        }
        if !whole && found.iter().all(Vec::is_empty) {
            return;
        }
        self.list.push(row);
        self.open.insert(row);
        for group in Group::ALL {
            let objects = &found[group as usize];
            if objects.is_empty() {
                continue;
            }
            let row = Row::Group(schema.id(), group);
            self.list.push(row);
            self.counts.insert((schema.id(), group), objects.len());
            if whole && marked.contains(&row) {
                continue;
            }
            self.open.insert(row);
            for object in objects {
                self.add_object(*object, marked);
            }
        }
    }

    fn add_object(&mut self, object: ObjectView<'_>, marked: &HashSet<Row>) {
        let id = object.id();
        let row = Row::Object(id);
        self.list.push(row);
        if !marked.contains(&row) {
            return;
        }
        self.open.insert(row);
        if object.schema().stage() == LoadStage::Names {
            self.list.push(Row::Unloaded(id));
            return;
        }
        let count = |count: usize| 0..u32::try_from(count).unwrap_or(u32::MAX);
        self.list.extend(count(object.columns().len()).map(|ix| Row::Column(id, ix)));
        self.list.extend(count(object.parameters().len()).map(|ix| Row::Parameter(id, ix)));
        for section in Section::ALL {
            let entries = section.count(object);
            if entries == 0 {
                continue;
            }
            let row = Row::Section(id, section);
            self.list.push(row);
            if marked.contains(&row) {
                self.open.insert(row);
                self.list.extend(count(entries).map(|ix| Row::Entry(id, section, ix)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use raptor_app::catalog::{SchemaChange, SchemaNames, test_support};

    use super::*;

    fn shop() -> CatalogSnapshot {
        CatalogSnapshot::default().apply(test_support::shop_and_billing())
    }

    fn shown(catalog: &CatalogSnapshot, opened: &Opened, filter: &str) -> Vec<String> {
        let rows = Rows::new(catalog, opened, filter);
        let name = |row: &Row| {
            let place = Place::of(*row, catalog).unwrap();
            let name = match (place.object, place.part) {
                (Some(object), Part::Whole) => object.name,
                (None, Part::Whole) => place.schema,
                (_, Part::Group(group)) => group.label().into(),
                (_, Part::Section(section)) => section.label().into(),
                (_, part) => format!("{part:?}"),
            };
            format!("{}{name}", " ".repeat(row.depth()))
        };
        rows.list.iter().map(name).collect()
    }

    fn table(name: &str) -> Place {
        Place::object("shop", ObjectName { kind: ObjectKind::Table, name: name.into() })
    }

    #[test]
    fn schemas_open_down_to_their_columns() {
        let (catalog, mut opened) = (shop(), Opened::default());
        assert_eq!(shown(&catalog, &opened, ""), ["billing", "shop"]);
        opened.set(Place::schema("shop"), true);
        let tables = ["  customers", "  group", "  order_items", "  orders", "  products"];
        let mut expected = vec!["billing", "shop", " Tables"];
        expected.extend(tables);
        assert_eq!(shown(&catalog, &opened, ""), expected);
        opened.set(table("group"), true);
        let rows = shown(&catalog, &opened, "");
        assert_eq!(rows[5..7], ["   Column(0)", "   Column(1)"]);
        opened.set(Place::group("shop", Group::Tables), false);
        assert_eq!(shown(&catalog, &opened, ""), ["billing", "shop", " Tables"]);
    }

    #[test]
    fn a_filter_opens_what_it_finds() {
        let (catalog, mut opened) = (shop(), Opened::default());
        opened.set(Place::group("shop", Group::Tables), false);
        assert_eq!(
            shown(&catalog, &opened, "ORDER"),
            ["shop", " Tables", "  order_items", "  orders"]
        );
        assert_eq!(shown(&catalog, &opened, "it ord"), ["shop", " Tables", "  order_items"]);
        assert_eq!(shown(&catalog, &opened, "bill"), ["billing"]);
        assert!(shown(&catalog, &opened, "nothing").is_empty());
    }

    #[test]
    fn places_outlive_a_snapshot_and_unknown_columns_say_so() {
        let mut opened = Opened::default();
        opened.set(Place::schema("shop"), true);
        opened.set(table("orders"), true);
        let names =
            SchemaNames { name: "shop".into(), objects: vec![table("orders").object.unwrap()] };
        let early = CatalogSnapshot::default().apply(raptor_app::catalog::CatalogDelta {
            settings: None,
            changes: vec![SchemaChange::Names(vec![names])],
        });
        let rows = Rows::new(&early, &opened, "");
        assert!(matches!(rows.list[3], Row::Unloaded(_)), "{:?}", rows.list);
        let late = shop();
        let rows = Rows::new(&late, &opened, "");
        let row = table("orders").find(&late).unwrap();
        assert!(rows.open.contains(&row));
        for row in rows.list {
            assert_eq!(Place::of(row, &late).unwrap().find(&late), Some(row));
        }
    }

    #[test]
    fn five_thousand_tables_are_listed_quickly() {
        let catalog = CatalogSnapshot::default().apply(test_support::large());
        let mut opened = Opened::default();
        for schema in catalog.schemas() {
            opened.set(Place::schema(schema.name()), true);
        }
        let start = std::time::Instant::now();
        let rows = Rows::new(&catalog, &opened, "");
        assert!(rows.list.len() > test_support::LARGE_TABLES);
        // Generous, because this also runs without optimization.
        assert!(start.elapsed() < std::time::Duration::from_millis(200));
    }
}
