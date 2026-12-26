//! Applying deltas: what changes, what is shared, and what readers see.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use raptor_catalog::{
    test_support::{shop_and_billing, snapshot, table},
    *,
};

fn one(change: SchemaChange) -> CatalogDelta {
    CatalogDelta { settings: None, changes: vec![change] }
}

fn table_name(name: &str) -> ObjectName {
    ObjectName::new(ObjectKind::Table, name)
}

/// Names live inside a schema's part, so the same address means the same part.
fn address(catalog: &CatalogSnapshot, schema: &str) -> *const u8 {
    catalog.schema(schema).unwrap().objects().next().unwrap().name().as_ptr()
}

fn all_names(catalog: &CatalogSnapshot) -> Vec<SchemaNames> {
    let names = |s: SchemaView<'_>| s.objects().map(|o| o.def().object_name()).collect();
    catalog.schemas().map(|s| SchemaNames { name: s.name().into(), objects: names(s) }).collect()
}

#[test]
fn refreshing_one_schema_shares_the_others() {
    let before = snapshot(shop_and_billing());
    let mut shop = before.schema("shop").unwrap().def();
    shop.objects.push(table("returns", &[("id", "bigint")]));
    let after = before.apply(one(SchemaChange::Structure(shop)));
    assert_eq!(address(&before, "billing"), address(&after, "billing"));
    assert_ne!(address(&before, "shop"), address(&after, "shop"));
    assert!(before.schema("shop").unwrap().relation("returns").is_none(), "old one is unchanged");
    assert!(after.schema("shop").unwrap().relation("returns").is_some());
    assert!(after.version() > before.version());
}

#[test]
fn a_refresh_that_finds_nothing_new_shares_everything() {
    let before = snapshot(shop_and_billing());
    let mut shop = before.schema("shop").unwrap().def();
    shop.objects.reverse(); // the server's order does not matter
    let after = before
        .apply(one(SchemaChange::Structure(shop)))
        .apply(one(SchemaChange::Names(all_names(&before))));
    for schema in ["shop", "billing"] {
        assert_eq!(address(&before, schema), address(&after, schema));
        assert_eq!(after.schema(schema).unwrap().stage(), LoadStage::Structure);
    }
}

#[test]
fn stage_one_adds_and_removes_names_and_keeps_known_columns() {
    let before = snapshot(shop_and_billing());
    let mut names = all_names(&before);
    names.retain(|s| s.name == "shop");
    names[0].objects.retain(|o| o.name != "group");
    names[0].objects.push(table_name("returns"));
    let after = before.apply(one(SchemaChange::Names(names)));
    assert!(after.schema("billing").is_none());
    let shop = after.schema("shop").unwrap();
    assert_eq!(shop.stage(), LoadStage::Names, "the new table's columns are unknown");
    assert!(shop.relation("group").is_none());
    assert_eq!(shop.relation("returns").unwrap().columns().len(), 0);
    assert_eq!(shop.relation("orders").unwrap().columns().len(), 5);
}

#[test]
fn single_objects_change_in_place() {
    let before = snapshot(shop_and_billing());
    let object = table("orders", &[("id", "bigint"), ("note", "text")]);
    let after = before.apply(CatalogDelta {
        settings: None,
        changes: vec![
            SchemaChange::Object { schema: "shop".into(), object },
            SchemaChange::ObjectRemoved { schema: "shop".into(), object: table_name("group") },
            SchemaChange::Source {
                schema: "shop".into(),
                object: table_name("products"),
                text: "CREATE TABLE products (...)".into(),
            },
        ],
    });
    let shop = after.schema("shop").unwrap();
    assert_eq!(shop.stage(), LoadStage::Structure);
    assert!(shop.relation("orders").unwrap().column("note").is_some());
    assert!(shop.relation("group").is_none());
    assert!(shop.relation("products").unwrap().source().is_some());
    assert_eq!(address(&before, "billing"), address(&after, "billing"));
}

#[test]
fn changes_to_things_that_are_not_there_do_no_harm() {
    let before = snapshot(shop_and_billing());
    let gone = |schema: &str| SchemaChange::ObjectRemoved {
        schema: schema.into(),
        object: table_name("nothing"),
    };
    let after =
        before.apply(CatalogDelta { settings: None, changes: vec![gone("shop"), gone("x")] });
    assert_eq!(address(&before, "shop"), address(&after, "shop"));
    assert!(after.schema("x").is_none());
}

#[test]
fn definitions_survive_a_round_trip() {
    let mut object = table("t", &[("id", "bigint"), ("s", "enum('a','b')"), ("o", "-> shop.t")]);
    object.comment = "A table".into();
    object.extra.insert("Engine".into(), "InnoDB".into());
    object.columns[1].extra.insert("Collation".into(), "utf8mb4_bin".into());
    object.columns[1].default = Some("a".into());
    let mut trigger = ObjectDef::new(ObjectKind::Trigger, "t_insert");
    trigger.parent = Some("t".into());
    trigger.source = Some("BEGIN END".into());
    let mut function = ObjectDef::new(ObjectKind::Function, "f");
    function.returns = Some("int".into());
    let def = SchemaDef {
        name: "shop".into(),
        objects: vec![object, function, trigger],
        ignores_case: true,
        extra: ExtraDetails::from([("Collation".into(), "utf8mb4_0900_ai_ci".into())]),
    };
    let catalog = snapshot(one(SchemaChange::Structure(def.clone())));
    assert_eq!(catalog.schema("shop").unwrap().def(), def);
}

#[test]
fn readers_see_whole_snapshots_while_a_writer_works() {
    let catalog = Arc::new(Catalog::new(snapshot(shop_and_billing())));
    let done = Arc::new(AtomicBool::new(false));
    let readers: Vec<_> = (0..4)
        .map(|_| {
            let (catalog, done) = (catalog.clone(), done.clone());
            std::thread::spawn(move || {
                let mut last = CatalogVersion::default();
                while !done.load(Ordering::Relaxed) {
                    let now = catalog.snapshot();
                    assert!(now.version() >= last);
                    last = now.version();
                    // Both tables always change together.
                    let shop = now.schema("shop").unwrap();
                    let count = |name| shop.relation(name).map(|t| t.columns().len());
                    assert_eq!(count("a"), count("b"));
                }
            })
        })
        .collect();
    let held = catalog.snapshot();
    for round in 1..200 {
        let columns: Vec<_> = (0..round % 7 + 1).map(|n| format!("c{n}")).collect();
        let columns: Vec<_> = columns.iter().map(|c| (c.as_str(), "int")).collect();
        let change =
            |name| SchemaChange::Object { schema: "shop".into(), object: table(name, &columns) };
        catalog.apply(CatalogDelta { settings: None, changes: vec![change("a"), change("b")] });
    }
    done.store(true, Ordering::Relaxed);
    for reader in readers {
        reader.join().unwrap();
    }
    assert!(held.schema("shop").unwrap().relation("a").is_none());
    assert_eq!(catalog.snapshot().version().0, held.version().0 + 199);
}

#[test]
fn a_schema_can_ignore_case_on_its_own() {
    let def = |name: &str, ignores_case| SchemaDef {
        name: name.into(),
        objects: vec![ObjectDef::new(ObjectKind::View, "TABLES")],
        ignores_case,
        ..SchemaDef::default()
    };
    let changes = [def("information_schema", true), def("shop", false)];
    let catalog = snapshot(CatalogDelta {
        settings: None,
        changes: changes.map(SchemaChange::Structure).into(),
    });
    let found = catalog.schema("INFORMATION_SCHEMA").unwrap();
    assert!(found.relation("tables").is_some());
    assert!(catalog.schema("SHOP").is_none());
    assert!(catalog.schema("shop").unwrap().relation("tables").is_none());
}

#[test]
fn a_column_is_found_by_the_names_that_a_server_sends() {
    let two = |name: &str| table(name, &[("id", "int"), ("ID", "int"), ("Note", "text")]);
    let shop = SchemaDef { name: "shop".into(), objects: vec![two("t")], ..Default::default() };
    let catalog = CatalogSnapshot::default().apply(one(SchemaChange::Structure(shop)));
    let name = |column| catalog.column("shop", "t", column).map(|c| c.name());
    assert_eq!((name("id"), name("ID")), (Some("id"), Some("ID")));
    assert_eq!(name("note"), Some("Note"));
    assert_eq!(name("Id"), None, "two fit");
    assert_eq!(name("nothing"), None);
    assert!(catalog.column("shop", "u", "id").is_none());
    assert!(catalog.column("other", "t", "id").is_none());
}
