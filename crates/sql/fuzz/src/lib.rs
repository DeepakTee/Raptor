//! What the fuzz targets share.

use std::sync::LazyLock;

use raptor_catalog::{
    CatalogSnapshot, ServerSettings, ServerVersion,
    test_support::{shop_and_billing, snapshot},
};
use raptor_sql::mysql::MySql;

pub static SHOP: LazyLock<CatalogSnapshot> = LazyLock::new(|| snapshot(shop_and_billing()));

/// Reads three bytes as settings and a cursor, and the rest as the text.
pub fn read(data: &[u8]) -> Option<(MySql, usize, &str)> {
    let (&[modes, high, low], rest) = data.split_first_chunk::<3>()?;
    let text = std::str::from_utf8(rest).ok()?;
    let names = ["ANSI_QUOTES", "NO_BACKSLASH_ESCAPES", "IGNORE_SPACE"];
    let chosen = names.iter().enumerate().filter(|(bit, _)| modes & (1 << bit) != 0);
    let settings = ServerSettings {
        version: if modes & 8 == 0 {
            ServerVersion::new(8, 0, 36)
        } else {
            ServerVersion::new(9, 7, 0)
        },
        sql_modes: chosen.map(|(_, name)| (*name).into()).collect(),
        ..ServerSettings::default()
    };
    // Often past the end, which must be harmless as well.
    let cursor = usize::from(u16::from_be_bytes([high, low])) % (text.len() + 2);
    Some((MySql::new(&settings), cursor, text))
}
