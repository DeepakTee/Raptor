//! Lookups on the PRD's `shop` and `billing` schemas.

use raptor_catalog::{
    test_support::{shop_and_billing, snapshot, table},
    *,
};

fn names<'a>(objects: impl Iterator<Item = ObjectView<'a>>) -> Vec<&'a str> {
    objects.map(ObjectView::name).collect()
}

fn with_case(name_case: NameCase) -> CatalogSnapshot {
    let settings = Some(ServerSettings { name_case, ..ServerSettings::default() });
    snapshot(shop_and_billing()).apply(CatalogDelta { settings, changes: vec![] })
}

#[test]
fn columns_keys_and_enum_values() {
    let catalog = snapshot(shop_and_billing());
    let orders = catalog.schema("shop").unwrap().relation("orders").unwrap();
    let columns: Vec<_> = orders.columns().map(ColumnView::name).collect();
    assert_eq!(columns, ["id", "customer_id", "status", "total", "created_at"]);
    let status = orders.column("STATUS").unwrap();
    assert_eq!(status.allowed_values().collect::<Vec<_>>(), ["new", "paid", "sent"]);
    assert!(orders.column("id").unwrap().is_primary_key());
    assert!(orders.column("customer_id").unwrap().is_foreign_key());
    assert!(!status.is_primary_key() && !status.is_foreign_key());
    assert_eq!(orders.primary_key().unwrap().columns().collect::<Vec<_>>(), ["id"]);
    assert!(orders.column("amount").is_none());
}

#[test]
fn foreign_keys_work_both_ways_and_across_schemas() {
    let catalog = snapshot(shop_and_billing());
    let orders = catalog.schema("shop").unwrap().relation("orders").unwrap();
    let key = orders.foreign_keys().next().unwrap();
    assert_eq!(key.target().unwrap().name(), "customers");
    assert_eq!(key.column_pairs().collect::<Vec<_>>(), [("customer_id", "id")]);
    let users: Vec<_> = orders
        .referenced_by()
        .map(|key| (key.table().schema().name(), key.table().name()))
        .collect();
    assert_eq!(users, [("billing", "invoices"), ("shop", "order_items")]);

    let invoices = catalog.schema("billing").unwrap().relation("invoices").unwrap();
    assert_eq!(invoices.foreign_keys().next().unwrap().target().unwrap().id(), orders.id());
}

#[test]
fn a_key_to_an_unknown_table_has_a_name_but_no_target() {
    let hidden = table("a", &[("id", "bigint"), ("x_id", "-> secret.x")]);
    let schema = SchemaDef { name: "s".into(), objects: vec![hidden], ..SchemaDef::default() };
    let changes = vec![SchemaChange::Structure(schema)];
    let catalog = snapshot(CatalogDelta { settings: None, changes });
    let key = catalog.schema("s").unwrap().relation("a").unwrap().foreign_keys().next().unwrap();
    assert_eq!(key.target_name(), ("secret", "x"));
    assert!(key.target().is_none());
}

#[test]
fn names_match_by_prefix_and_word_start() {
    let catalog = snapshot(shop_and_billing());
    let shop = catalog.schema("shop").unwrap();
    assert_eq!(names(shop.objects_with_prefix("ORD")), ["order_items", "orders"]);
    assert_eq!(names(shop.objects_with_word_start("oi")), ["order_items"]);
    assert_eq!(names(shop.objects_with_word_start("it")), ["order_items"]);
    let found: Vec<_> = shop.columns_with_word_start("cid").map(ColumnView::name).collect();
    assert_eq!(found, ["customer_id"]);
    let tables: Vec<_> = shop.columns_named("name").map(|c| c.object().name()).collect();
    assert_eq!(tables, ["customers", "group", "products"]);
}

#[test]
fn name_case_follows_the_server() {
    let sensitive = with_case(NameCase::Sensitive);
    assert!(sensitive.schema("SHOP").is_none());
    assert!(sensitive.schema("shop").unwrap().relation("Orders").is_none());
    for case in [NameCase::StoredLower, NameCase::ComparedLower] {
        let catalog = with_case(case);
        let orders = catalog.schema("SHOP").unwrap().relation("Orders").unwrap();
        assert_eq!(orders.name(), "orders");
        assert_eq!(orders.referenced_by().count(), 2);
    }
}

#[test]
fn two_tables_that_differ_in_case_stay_apart_on_a_sensitive_server() {
    let upper = table("Orders", &[("id", "bigint")]);
    let lower = table("orders", &[("id", "bigint"), ("Orders_id", "-> s.Orders")]);
    let schema =
        SchemaDef { name: "s".into(), objects: vec![upper, lower], ..SchemaDef::default() };
    let changes = vec![SchemaChange::Structure(schema)];
    let catalog = snapshot(CatalogDelta { settings: None, changes });
    let schema = catalog.schema("s").unwrap();
    assert_eq!(schema.relation("Orders").unwrap().columns().len(), 1);
    assert_eq!(schema.relation("orders").unwrap().columns().len(), 2);
    assert_eq!(schema.relation("Orders").unwrap().referenced_by().count(), 1);
    assert_eq!(schema.relation("orders").unwrap().referenced_by().count(), 0);
}

#[test]
fn routine_names_ignore_case_and_kinds_do_not_collide() {
    let mut objects = vec![table("refresh", &[("id", "bigint")])];
    let mut routine = ObjectDef::new(ObjectKind::Procedure, "Refresh");
    routine.parameters.push(ParameterDef { name: "n".into(), ..ParameterDef::default() });
    objects.push(routine);
    objects.push(ObjectDef::new(ObjectKind::Function, "Refresh"));
    let schema = SchemaDef { name: "s".into(), objects, ..SchemaDef::default() };
    let changes = vec![SchemaChange::Structure(schema)];
    let catalog = snapshot(CatalogDelta { settings: None, changes });
    let schema = catalog.schema("s").unwrap();
    let find = |kind| schema.object(&ObjectName { kind, name: "refresh".into() }).unwrap();
    assert_eq!(find(ObjectKind::Procedure).parameters().len(), 1);
    assert_eq!(find(ObjectKind::Function).name(), "Refresh");
    assert_eq!(schema.relation("refresh").unwrap().kind(), ObjectKind::Table);
}

#[test]
fn ids_lead_back_to_what_they_name() {
    let catalog = snapshot(shop_and_billing());
    for object in catalog.schemas().flat_map(SchemaView::objects) {
        assert_eq!(catalog.object_by_id(object.id()).unwrap().name(), object.name());
        for column in object.columns() {
            let found = catalog.column_by_id(column.id()).unwrap();
            assert_eq!((found.name(), found.object().id()), (column.name(), object.id()));
        }
    }
    let nothing = ObjectId { schema: SchemaId(9), index: 0 };
    assert!(catalog.object_by_id(nothing).is_none());
}
