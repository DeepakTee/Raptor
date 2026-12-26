#![no_main]

use raptor_catalog::CatalogVersion;
use raptor_sql::{CompletionRequest, CompletionTrigger, Definition};
use raptor_sql_fuzz::SHOP;

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let Some((dialect, cursor, text)) = raptor_sql_fuzz::read(data) else { return };
    let request = CompletionRequest {
        text,
        cursor,
        document_version: 1,
        catalog_version: CatalogVersion(1),
        server_version: SHOP.settings().version,
        current_schema: Some("shop"),
        recent: &[],
        favorites: &[],
        trigger: if data[0] & 16 == 0 {
            CompletionTrigger::Invoked
        } else {
            CompletionTrigger::Typed
        },
        cancelled: &|| false,
    };
    let list = dialect.complete(&request, &SHOP);
    assert!(list.items.len() <= 200);
    // Accepting must never touch text that is not at the cursor.
    let cursor = text.floor_char_boundary(cursor);
    assert!(text.get(list.replace.range()).is_some());
    assert!(list.replace.start <= cursor && cursor <= list.replace.end);
    for item in &list.items {
        assert!(item.insert.is_char_boundary(item.cursor.unwrap_or(0)));
    }
    for problem in dialect.diagnose(text, Some("shop"), &SHOP) {
        assert!(text.get(problem.span.range()).is_some());
    }
    if let Some(Definition::Place(place)) = dialect.define(text, cursor, Some("shop"), &SHOP) {
        assert!(text.get(place.range()).is_some_and(|name| !name.is_empty()));
    }
    for alias in [None, Some("o"), Some("orders")] {
        let _ = dialect.row_source(text, "orders", alias);
    }
});
