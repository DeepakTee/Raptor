//! What is read of a server's schema (M2-6).

use raptor_catalog::{
    CatalogDelta, CatalogSnapshot, ColumnDef, LoadStage, ObjectDef, ObjectKind, ObjectName,
    ParameterMode, SchemaChange,
};
use raptor_db::{IntrospectScope, IntrospectStep, Session, block_on};

use crate::{
    lab,
    sessions::{VERSIONS, connect, login, run, spec, value},
};

fn read(session: &mut dyn Session, step: IntrospectStep, scope: IntrospectScope) -> CatalogDelta {
    block_on(session.introspect(step, scope)).unwrap()
}

fn schema(name: &str) -> IntrospectScope {
    IntrospectScope::Schema(name.into())
}

fn object(schema: &str, kind: ObjectKind, name: &str) -> IntrospectScope {
    let object = ObjectName { kind, name: name.into() };
    IntrospectScope::Object { schema: schema.into(), object }
}

/// Names, then the structure of some schemas.
fn load(session: &mut dyn Session, schemas: &[&str]) -> CatalogSnapshot {
    let names = read(session, IntrospectStep::Names, IntrospectScope::AllSchemas);
    let mut catalog = CatalogSnapshot::default().apply(names);
    for name in schemas {
        catalog = catalog.apply(read(session, IntrospectStep::Structure, schema(name)));
    }
    catalog
}

fn find(catalog: &CatalogSnapshot, schema: &str, kind: ObjectKind, name: &str) -> ObjectDef {
    let schema = catalog.schema(schema).unwrap_or_else(|| panic!("no schema {schema}"));
    let found = schema.object(&ObjectName { kind, name: name.into() });
    found.unwrap_or_else(|| panic!("no {name}")).def()
}

fn column<'a>(table: &'a ObjectDef, name: &str) -> &'a ColumnDef {
    table.columns.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no column {name}"))
}

#[test]
fn the_known_schemas_on_every_version() {
    use ObjectKind::*;
    for server in VERSIONS {
        let mut session = connect(server, &spec()).unwrap();
        let catalog = load(&mut *session, &["shop", "billing", "lab"]);
        assert_eq!(catalog.settings(), &session.server().settings);

        let orders = find(&catalog, "shop", Table, "orders");
        let names: Vec<_> = orders.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["id", "customer_id", "status", "total", "created_at"]);
        assert_eq!(column(&orders, "status").type_name, "enum('new','paid','sent')");
        assert_eq!(column(&orders, "status").allowed_values, ["new", "paid", "sent"]);
        assert_eq!(column(&orders, "status").default.as_deref(), Some("new"));
        assert_eq!(column(&orders, "total").type_name, "decimal(10,2)");
        assert!(column(&orders, "total").nullable && !column(&orders, "id").nullable);
        assert_eq!(column(&orders, "id").extra["Attributes"], "auto_increment");
        assert!(column(&orders, "created_at").extra.is_empty());
        let index = |table: &ObjectDef, name: &str| {
            let found = table.indexes.iter().find(|i| i.name == name).unwrap().clone();
            (found.primary, found.unique, found.columns)
        };
        assert_eq!(index(&orders, "PRIMARY"), (true, true, vec!["id".into()]));
        let expected = vec!["status".into(), "created_at".into()];
        assert_eq!(index(&orders, "by_status"), (false, false, expected));

        let customers = find(&catalog, "shop", Table, "customers");
        assert_eq!(customers.comment, "People who buy");
        assert_eq!(column(&customers, "name").comment, "Full name");
        assert_eq!(customers.extra["Engine"], "InnoDB");

        // A key to another schema.
        let invoices = find(&catalog, "billing", Table, "invoices");
        let key = &invoices.foreign_keys[0];
        assert_eq!((&*key.referenced_schema, &*key.referenced_table), ("shop", "orders"));

        let moves = find(&catalog, "lab", Table, "stock_moves");
        let key = &moves.foreign_keys[0];
        assert_eq!(key.columns, ["product_id", "warehouse_id"]);
        assert_eq!(key.referenced_columns, ["product_id", "warehouse_id"]);
        assert_eq!(column(&moves, "mood").allowed_values, ["ok", "it's bad", r"back\slash", "a,b"]);
        assert_eq!(column(&moves, "doubled").extra["Generated as"], "(`delta` * 2)");
        assert_eq!(column(&moves, "hidden").extra["Attributes"], "invisible");
        assert_eq!(index(&moves, "by_expression").2, Vec::<String>::new());
        let mixed = find(&catalog, "lab", Table, "MixedCase");
        assert!(column(&mixed, "two words").nullable && column(&mixed, "größe").nullable);

        let view = find(&catalog, "lab", View, "paid_orders");
        assert_eq!((view.columns.len(), &*view.comment), (2, ""));
        let procedure = find(&catalog, "lab", Procedure, "refresh_totals");
        assert_eq!(procedure.comment, "Adds up a day");
        let parameters: Vec<_> =
            procedure.parameters.iter().map(|p| (&*p.name, &*p.type_name, p.mode)).collect();
        assert_eq!(
            parameters,
            [("day", "date", ParameterMode::In), ("done", "int", ParameterMode::InOut)]
        );
        let function = find(&catalog, "lab", Function, "order_total");
        assert_eq!(function.returns.as_deref(), Some("decimal(10,2)"));
        let trigger = find(&catalog, "shop", Trigger, "orders_audit");
        assert_eq!(trigger.parent.as_deref(), Some("orders"));
        assert_eq!(trigger.extra["Runs"], "after insert");

        // The server's own schemas are built in, and complete without a query.
        let own = catalog.schema("INFORMATION_SCHEMA").unwrap();
        assert_eq!(own.stage(), LoadStage::Structure);
        assert!(own.relation("columns").is_some());
    }
}

#[test]
fn names_and_structure_agree() {
    // Otherwise each refresh of the names would forget the structure.
    let mut session = connect("MYSQL84", &spec()).unwrap();
    let catalog = load(&mut *session, &["shop", "billing", "lab"]);
    let names = read(&mut *session, IntrospectStep::Names, IntrospectScope::AllSchemas);
    let again = catalog.apply(names);
    for name in ["shop", "billing", "lab", "information_schema"] {
        assert_eq!(again.schema(name).unwrap().stage(), LoadStage::Structure, "{name}");
    }
}

#[test]
fn a_user_with_few_privileges_sees_less() {
    for server in VERSIONS {
        let mut session = connect(server, &login(lab::READER)).unwrap();
        let catalog = load(&mut *session, &["shop"]);
        assert!(catalog.schema("billing").is_none() && catalog.schema("lab").is_none());
        let shop = catalog.schema("shop").unwrap();
        let tables: Vec<_> = shop.objects().map(|o| o.name().to_owned()).collect();
        assert_eq!(tables, ["customers", "orders"], "{server}");
        let orders = find(&catalog, "shop", ObjectKind::Table, "orders");
        let names: Vec<_> = orders.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["id", "status"]);
        let gone = read(&mut *session, IntrospectStep::Structure, schema("billing"));
        assert!(matches!(&gone.changes[..], [SchemaChange::Structure(s)] if s.objects.is_empty()));
    }
}

#[test]
fn a_server_that_stores_names_in_small_letters() {
    let mut session = connect("LOWERCASE", &spec()).unwrap();
    let catalog = load(&mut *session, &["shop", "lab"]);
    let lab = catalog.schema("LAB").unwrap();
    assert!(lab.relation("MixedCase").is_some());
    assert_eq!(find(&catalog, "SHOP", ObjectKind::Table, "ORDERS").columns.len(), 5);
}

#[test]
fn one_object_and_its_definition() {
    use ObjectKind::*;
    lab::run(&[
        "mysql",
        "mysql84",
        "CREATE DATABASE lab_objects; GRANT ALL ON lab_objects.* TO app",
    ]);
    let mut session = connect("MYSQL84", &spec()).unwrap();
    let session = &mut *session;
    let mut catalog = load(session, &["shop", "lab_objects"]);
    let mut refresh = |session: &mut dyn Session, kind, name: &str| {
        let scope = object("lab_objects", kind, name);
        catalog = catalog.apply(read(session, IntrospectStep::Structure, scope));
        let schema = catalog.schema("lab_objects").unwrap();
        let names: Vec<_> = schema.objects().map(|o| (o.kind(), o.name().to_owned())).collect();
        names
    };
    run(session, "CREATE TABLE lab_objects.`odd ' \\ name` (a INT)").unwrap();
    let odd = "odd ' \\ name";
    assert_eq!(refresh(session, Table, odd), [(Table, odd.into())]);
    run(session, "CREATE TABLE lab_objects.t (a INT)").unwrap();
    assert_eq!(refresh(session, Table, "t").len(), 2);
    run(session, "DROP TABLE lab_objects.t").unwrap();
    run(session, "CREATE VIEW lab_objects.t AS SELECT 1 AS a").unwrap();
    assert!(refresh(session, Table, "t").contains(&(View, "t".into())));
    run(session, "DROP VIEW lab_objects.t").unwrap();
    assert_eq!(refresh(session, View, "t"), [(Table, odd.into())]);
    lab::run(&["mysql", "mysql84", "DROP DATABASE lab_objects"]);

    for (schema, kind, name, expected) in [
        ("shop", Table, "orders", "CREATE TABLE `orders`"),
        ("lab", View, "paid_orders", "VIEW `lab`.`paid_orders`"),
        ("lab", Procedure, "refresh_totals", "PROCEDURE `refresh_totals`"),
        ("lab", Function, "order_total", "FUNCTION `order_total`"),
        ("shop", Trigger, "orders_audit", "TRIGGER `orders_audit`"),
    ] {
        let scope = object(schema, kind, name);
        let result = block_on(session.introspect(IntrospectStep::Source, scope));
        match result {
            Ok(delta) => match &delta.changes[..] {
                [SchemaChange::Source { text, .. }] => assert!(text.contains(expected), "{text}"),
                other => panic!("{other:?}"),
            },
            // `app` did not create the routines, so the server keeps their text.
            Err(error) => {
                assert!(matches!(kind, Procedure | Function), "{error}");
                assert!(error.message.contains("may not read"), "{error}");
            }
        }
    }
}

fn queries_for(session: &mut dyn Session, name: &str) -> u64 {
    let count = |session: &mut dyn Session| -> u64 {
        value(
            session,
            "SELECT VARIABLE_VALUE FROM performance_schema.session_status WHERE VARIABLE_NAME = 'Questions'",
        )
        .parse()
        .unwrap()
    };
    let before = count(session);
    read(session, IntrospectStep::Structure, schema(name));
    count(session) - before - 1
}

#[test]
fn the_number_of_queries_does_not_grow() {
    if value(
        &mut *connect("MYSQL84", &spec()).unwrap(),
        "SELECT COUNT(*) FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = 'large_0'",
    ) == "0"
    {
        lab::run(&["load-large", "mysql84"]);
    }
    let mut session = connect("MYSQL84", &spec()).unwrap();
    let session = &mut *session;
    let small = queries_for(session, "billing");
    assert_eq!(small, 8);
    // 250 and 4,000 tables.
    assert_eq!(queries_for(session, "large_1"), small);
    assert_eq!(queries_for(session, "large_0"), small);
}
