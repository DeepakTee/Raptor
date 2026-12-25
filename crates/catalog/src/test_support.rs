//! Sample catalogs for tests and benchmarks.

use crate::{
    CatalogDelta, CatalogSnapshot, ColumnDef, ForeignKeyDef, IndexDef, ObjectDef, ObjectKind,
    SchemaChange, SchemaDef, ServerSettings, ServerVersion,
};

/// A table with a primary key on its first column.
///
/// `columns` are (name, type). A type of `-> schema.table` makes a foreign key
/// to that table's `id`. The values of an `enum('a','b')` become allowed values.
pub fn table(name: &str, columns: &[(&str, &str)]) -> ObjectDef {
    let mut def = ObjectDef::new(ObjectKind::Table, name);
    for (at, &(column, type_name)) in columns.iter().enumerate() {
        let mut type_name = type_name.to_owned();
        if let Some(target) = type_name.strip_prefix("-> ") {
            let (schema, table) = target.split_once('.').expect("a target is `schema.table`");
            def.foreign_keys.push(ForeignKeyDef {
                name: format!("fk_{name}_{column}"),
                columns: vec![column.into()],
                referenced_schema: schema.into(),
                referenced_table: table.into(),
                referenced_columns: vec!["id".into()],
            });
            type_name = "bigint".into();
        }
        let values = type_name.strip_prefix("enum('").and_then(|t| t.strip_suffix("')"));
        def.columns.push(ColumnDef {
            name: column.into(),
            allowed_values: values
                .map(|v| v.split("','").map(Into::into).collect())
                .unwrap_or_default(),
            nullable: at > 0,
            type_name,
            ..ColumnDef::default()
        });
    }
    def.indexes.push(IndexDef {
        name: "PRIMARY".into(),
        primary: true,
        unique: true,
        columns: columns.iter().take(1).map(|c| c.0.into()).collect(),
    });
    def
}

/// The PRD's `shop` and `billing` schemas, fully loaded, on MySQL 8.4.
pub fn shop_and_billing() -> CatalogDelta {
    let shop = vec![
        table(
            "customers",
            &[("id", "bigint"), ("name", "varchar(100)"), ("email", "varchar(255)")],
        ),
        table(
            "orders",
            &[
                ("id", "bigint"),
                ("customer_id", "-> shop.customers"),
                ("status", "enum('new','paid','sent')"),
                ("total", "decimal(10,2)"),
                ("created_at", "datetime"),
            ],
        ),
        table(
            "order_items",
            &[
                ("id", "bigint"),
                ("order_id", "-> shop.orders"),
                ("product_id", "-> shop.products"),
                ("qty", "int"),
            ],
        ),
        table("products", &[("id", "bigint"), ("sku", "varchar(40)"), ("name", "varchar(100)")]),
        table("group", &[("id", "bigint"), ("name", "varchar(100)")]),
    ];
    let invoices = [("id", "bigint"), ("order_id", "-> shop.orders"), ("amount", "decimal(10,2)")];
    let schema = |name: &str, objects| {
        SchemaChange::Structure(SchemaDef { name: name.into(), objects, ..SchemaDef::default() })
    };
    CatalogDelta {
        settings: Some(ServerSettings {
            version: ServerVersion::new(8, 4, 0),
            ..ServerSettings::default()
        }),
        changes: vec![schema("shop", shop), schema("billing", vec![table("invoices", &invoices)])],
    }
}

/// How many tables [`large`] has.
pub const LARGE_TABLES: usize = 5_000;
/// How many columns [`large`] has.
pub const LARGE_COLUMNS: usize = 100_000;

/// 5,000 tables and 100,000 columns, the same on every call (PRF-3). One schema,
/// `app_0`, holds 4,000 of the tables and four others 250 each.
pub fn large() -> CatalogDelta {
    const WORDS: [&str; 40] = [
        "account",
        "address",
        "audit",
        "batch",
        "billing",
        "campaign",
        "cart",
        "category",
        "channel",
        "city",
        "contact",
        "contract",
        "country",
        "coupon",
        "customer",
        "delivery",
        "device",
        "discount",
        "event",
        "group",
        "inventory",
        "invoice",
        "item",
        "ledger",
        "location",
        "message",
        "order",
        "partner",
        "payment",
        "price",
        "product",
        "profile",
        "refund",
        "region",
        "report",
        "session",
        "shipment",
        "supplier",
        "ticket",
        "vendor",
    ];
    const ENDINGS: [&str; 12] = [
        "name",
        "type",
        "status",
        "code",
        "total",
        "count",
        "created_at",
        "updated_at",
        "note",
        "amount",
        "url",
        "hash",
    ];
    const TYPES: [&str; 6] =
        ["bigint", "varchar(255)", "datetime", "decimal(12,4)", "int", "enum('new','open','done')"];
    // xorshift64: small, and the same everywhere.
    let mut state = 0x5eed_u64;
    let mut pick = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let schema_of = |number: usize| if number < 4_000 { 0 } else { 1 + (number - 4_000) / 250 };
    let mut names = Vec::with_capacity(LARGE_TABLES);
    for number in 0..LARGE_TABLES {
        names.push(format!("{}_{}_{number:04}", WORDS[pick(40)], WORDS[pick(40)]));
    }
    let mut schemas = vec![Vec::new(); 5];
    for number in 0..LARGE_TABLES {
        // 10 to 30 columns, 20 on average, in pairs that add up exactly.
        let count = if number % 2 == 0 { 10 + number / 2 % 21 } else { 30 - number / 2 % 21 };
        let mut columns = vec![("id".to_owned(), "bigint".to_owned())];
        for at in 1..count {
            columns.push(if at <= 2 {
                let target = pick(LARGE_TABLES);
                let word = names[target].split('_').next().unwrap_or_default();
                let link = format!("-> app_{}.{}", schema_of(target), names[target]);
                (format!("{word}_{at}_id"), link)
            } else {
                let name = format!("{}_{}_{at}", WORDS[pick(40)], ENDINGS[pick(12)]);
                (name, TYPES[pick(6)].to_owned())
            });
        }
        let columns: Vec<_> = columns.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
        schemas[schema_of(number)].push(table(&names[number], &columns));
    }
    let schemas = schemas.into_iter().enumerate().map(|(number, objects)| {
        let name = format!("app_{number}");
        SchemaChange::Structure(SchemaDef { name, objects, ..SchemaDef::default() })
    });
    CatalogDelta {
        settings: Some(ServerSettings {
            version: ServerVersion::new(8, 4, 0),
            ..ServerSettings::default()
        }),
        changes: schemas.collect(),
    }
}

/// A snapshot with only `delta` in it.
pub fn snapshot(delta: CatalogDelta) -> CatalogSnapshot {
    CatalogSnapshot::default().apply(delta)
}
