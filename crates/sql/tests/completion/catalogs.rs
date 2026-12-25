//! The schemas that cases run against. `README.md` lists them for case authors.

use std::sync::LazyLock;

use raptor_catalog::{
    CatalogDelta, CatalogSnapshot, ForeignKeyDef, NameCase, ObjectDef, ObjectKind, ParameterDef,
    SchemaChange, SchemaDef, SchemaNames, ServerSettings, ServerVersion,
    test_support::{large, shop_and_billing, snapshot, table},
};

use crate::format::Case;

/// What a case may write after `catalog:`.
pub const NAMES: [&str; 8] =
    ["postgres", "shop", "extended", "cased", "names only", "billing loading", "empty", "large"];

/// The catalog a case asks for, with its server settings.
pub fn for_case(case: &Case) -> CatalogSnapshot {
    let base = match case.catalog.as_str() {
        "shop" => snapshot(shop_and_billing()),
        "extended" => extended(),
        "postgres" => postgres(),
        "cased" => cased(),
        "names only" => names_only(&["shop", "billing"]),
        "billing loading" => names_only(&["billing"]),
        "empty" => CatalogSnapshot::default(),
        "large" => {
            static LARGE: LazyLock<CatalogSnapshot> = LazyLock::new(|| snapshot(large()));
            LARGE.clone()
        }
        other => panic!("no catalog is called `{other}`"),
    };
    let settings = ServerSettings {
        version: case.server.unwrap_or(if case.postgres {
            ServerVersion::new(18, 0, 0)
        } else {
            ServerVersion::new(8, 4, 0)
        }),
        name_case: if case.ignore_case { NameCase::ComparedLower } else { NameCase::Sensitive },
        sql_modes: case.modes.clone(),
    };
    base.apply(CatalogDelta { settings: Some(settings), changes: vec![] })
}

fn structure(name: &str, objects: Vec<ObjectDef>) -> SchemaChange {
    SchemaChange::Structure(SchemaDef { name: name.into(), objects, ..SchemaDef::default() })
}

/// The PRD's schemas, where those in `loading` have only their names so far.
fn names_only(loading: &[&str]) -> CatalogSnapshot {
    let mut delta = shop_and_billing();
    let mut names = Vec::new();
    delta.changes.retain(|change| {
        let SchemaChange::Structure(schema) = change else { return true };
        let objects = schema.objects.iter().map(ObjectDef::object_name).collect();
        names.push(SchemaNames { name: schema.name.clone(), objects });
        !loading.contains(&schema.name.as_str())
    });
    delta.changes.insert(0, SchemaChange::Names(names));
    snapshot(delta)
}

/// The PRD's schemas as PostgreSQL has them, with `public` and `pg_catalog`.
fn postgres() -> CatalogSnapshot {
    let function = |name: &str, types: &[&str]| {
        let mut function = ObjectDef::new(ObjectKind::Function, name);
        function.variant = types.join(", ");
        function.parameters = types
            .iter()
            .map(|&t| ParameterDef { type_name: t.into(), ..ParameterDef::default() })
            .collect();
        function
    };
    let odd = table("odd", &[("id", "bigint"), ("Mixed Case", "text"), ("Name", "text")]);
    let public = vec![
        table("settings", &[("id", "bigint"), ("value", "text")]),
        table("orders", &[("id", "bigint"), ("old", "text")]),
        function("slugify", &["text"]),
    ];
    let built_in = vec![
        table("pg_class", &[("oid", "oid"), ("relname", "name")]),
        function("count", &["any"]),
        function("lower", &["text"]),
        function("now", &[]),
        function("jsonb_agg", &["anyelement"]),
        function("jsonb_typeof", &["jsonb"]),
    ];
    let mut delta = shop_and_billing();
    for change in &mut delta.changes {
        if let SchemaChange::Structure(schema) = change
            && schema.name == "shop"
        {
            schema.objects.push(odd.clone());
            schema.objects.push(function("label", &["bigint"]));
            schema.objects.push(function("label", &["text", "text"]));
        }
    }
    delta.changes.push(structure("public", public));
    delta.changes.push(structure("pg_catalog", built_in));
    snapshot(delta)
}

/// Two tables whose names differ only in case.
fn cased() -> CatalogSnapshot {
    let tables = vec![
        table("Orders", &[("id", "bigint"), ("old_total", "int")]),
        table("orders", &[("id", "bigint"), ("total", "int")]),
    ];
    snapshot(CatalogDelta { settings: None, changes: vec![structure("shop", tables)] })
}

/// The PRD's schemas plus what they lack: views, routines, odd names, and keys
/// that are doubled, composite or point to their own table.
fn extended() -> CatalogSnapshot {
    let mut employees = table(
        "employees",
        &[
            ("id", "bigint"),
            ("manager_id", "-> shop.employees"),
            ("name", "varchar(100)"),
            ("size", "enum('small','medium','large')"),
            ("mood", "enum('x')"),
        ],
    );
    employees.columns[1].comment = "Who they report to".into();
    employees.columns[4].type_name = "enum('ok','it''s bad')".into();
    employees.columns[4].allowed_values = vec!["ok".into(), "it's bad".into()];

    let mut stock =
        table("stock", &[("product_id", "bigint"), ("warehouse_id", "bigint"), ("qty", "int")]);
    stock.indexes[0].columns = vec!["product_id".into(), "warehouse_id".into()];
    let mut stock_moves = table(
        "stock_moves",
        &[("id", "bigint"), ("product_id", "bigint"), ("warehouse_id", "bigint"), ("delta", "int")],
    );
    stock_moves.foreign_keys.push(ForeignKeyDef {
        name: "fk_stock".into(),
        columns: vec!["product_id".into(), "warehouse_id".into()],
        referenced_schema: "shop".into(),
        referenced_table: "stock".into(),
        referenced_columns: vec!["product_id".into(), "warehouse_id".into()],
    });

    let mut paid_orders = table("paid_orders", &[("id", "bigint"), ("total", "decimal(10,2)")]);
    paid_orders.kind = ObjectKind::View;
    paid_orders.indexes.clear();

    let mut refresh_totals = ObjectDef::new(ObjectKind::Procedure, "refresh_totals");
    refresh_totals.parameters.push(ParameterDef {
        name: "day".into(),
        type_name: "date".into(),
        ..ParameterDef::default()
    });
    let mut order_total = ObjectDef::new(ObjectKind::Function, "order_total");
    order_total.returns = Some("decimal(10,2)".into());
    let mut trigger = ObjectDef::new(ObjectKind::Trigger, "orders_audit");
    trigger.parent = Some("orders".into());

    let added = [
        employees,
        stock,
        stock_moves,
        paid_orders,
        refresh_totals,
        order_total,
        trigger,
        table("addresses", &[("id", "bigint"), ("city", "varchar(100)")]),
        table(
            "shipments",
            &[
                ("id", "bigint"),
                ("order_id", "-> shop.orders"),
                ("from_address_id", "-> shop.addresses"),
                ("to_address_id", "-> shop.addresses"),
            ],
        ),
        table(
            "odd",
            &[
                ("id", "bigint"),
                ("key", "int"),
                ("two words", "int"),
                ("2fa", "int"),
                ("tick`s", "int"),
                ("größe", "int"),
                ("qualify", "int"),
                ("library", "int"),
            ],
        ),
        // For the word `cd`: worst match first, so that only ranking can sort them.
        table(
            "grades",
            &[
                ("id", "bigint"),
                ("cardinal", "int"),
                ("cost_day", "int"),
                ("cd_rate", "int"),
                ("cd", "int"),
            ],
        ),
        table("daily report", &[("id", "bigint"), ("day", "date")]),
    ];
    let mut delta = shop_and_billing();
    for change in &mut delta.changes {
        if let SchemaChange::Structure(schema) = change
            && schema.name == "shop"
        {
            schema.objects.extend(added.clone());
        }
    }
    let archive = table("orders", &[("id", "bigint"), ("archived_on", "date")]);
    delta.changes.push(structure("old-archive", vec![archive]));
    snapshot(delta)
}
