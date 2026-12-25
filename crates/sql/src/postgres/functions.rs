//! Built-in functions with descriptions of our own.

use raptor_catalog::{CatalogSnapshot, LoadStage, ObjectKind, ServerVersion};

use super::words::{is_column_keyword, reading_functions};
use crate::query::Function;

/// The schema that holds them.
pub(super) const SCHEMA: &str = "pg_catalog";

/// Every function that people call. If the server's own list has loaded, only
/// those in it.
pub(super) fn all(version: ServerVersion, catalog: &CatalogSnapshot) -> Vec<Function> {
    let described = COMMON
        .iter()
        .map(|f| (f, true))
        .chain(OTHERS.iter().map(|f| (f, false)))
        .map(|(&(name, arguments, about), common)| Function { name, arguments, about, common });
    let rest = reading_functions()
        .iter()
        .filter(|name| !COMMON.iter().chain(OTHERS).any(|f| f.0 == **name))
        .map(|name| Function { name, arguments: "…", about: "", common: false });
    let all = described.chain(rest);
    let built_in = catalog.schema(SCHEMA).filter(|s| s.stage() == LoadStage::Structure);
    let Some(schema) = built_in else {
        return all.filter(|f| since(f.name) <= version).collect();
    };
    let mut known: Vec<&str> =
        schema.objects().filter(|o| o.kind() == ObjectKind::Function).map(|o| o.name()).collect();
    known.sort_unstable();
    all.filter(|f| known.binary_search(&f.name).is_ok() || is_grammar(f.name)).collect()
}

/// Functions that the server's parser knows, and its catalog does not.
fn is_grammar(name: &str) -> bool {
    is_column_keyword(name) || name == "cast"
}

/// The version that brought one of the functions with a description.
fn since(name: &str) -> ServerVersion {
    let (major, minor) = match name {
        "concat" | "concat_ws" | "format" | "left" | "right" => (9, 1),
        "row_to_json" => (9, 2),
        "json_agg" | "to_json" => (9, 3),
        "json_build_object" | "make_date" | "percentile_cont" => (9, 4),
        "jsonb_agg" | "jsonb_array_elements" | "jsonb_build_object" | "jsonb_set" | "to_jsonb" => {
            (9, 5)
        }
        "regexp_match" => (10, 0),
        "gen_random_uuid" => (13, 0),
        _ => (9, 0),
    };
    ServerVersion::new(major, minor, 0)
}

type Entry = (&'static str, &'static str, &'static str);

const COMMON: &[Entry] = &[
    ("count", "expression", "How many rows, or how many values that are not NULL"),
    ("sum", "number", "The total of a group"),
    ("avg", "number", "The mean of a group"),
    ("min", "value", "The smallest value of a group"),
    ("max", "value", "The largest value of a group"),
    ("string_agg", "text, separator", "The texts of a group joined into one"),
    ("array_agg", "value", "The values of a group as an array"),
    ("coalesce", "value, …", "The first value that is not NULL"),
    ("nullif", "a, b", "NULL if both are equal, otherwise a"),
    ("concat", "value, …", "Values joined into one text. Skips NULL"),
    ("upper", "text", "The text in capitals"),
    ("lower", "text", "The text in small letters"),
    ("trim", "text", "The text without spaces around it"),
    ("substring", "text, start, length", "Part of a text. Counts from 1"),
    ("length", "text", "How many characters a text has"),
    ("replace", "text, from, to", "The text with one part replaced by another"),
    ("round", "number, digits", "The number rounded"),
    ("now", "", "When this transaction began"),
    ("date_trunc", "unit, time", "The time cut to an hour, day, month and so on"),
    ("extract", "field FROM time", "One part of a time, such as the year"),
    ("to_char", "value, format", "A time or number as text"),
    ("greatest", "value, …", "The largest of several values"),
    ("least", "value, …", "The smallest of several values"),
    ("row_number", "", "The number of the row in its window"),
];

const OTHERS: &[Entry] = &[
    ("abs", "number", "The number without its sign"),
    ("age", "time, time", "The time between two times, in years, months and days"),
    ("array_length", "array, dimension", "How many elements an array has"),
    ("array_to_string", "array, separator", "The elements of an array joined into one text"),
    ("bool_and", "condition", "Whether it is true for the whole group"),
    ("bool_or", "condition", "Whether it is true for any of the group"),
    ("cast", "value AS type", "The value converted to a type"),
    ("ceil", "number", "The next whole number above"),
    ("clock_timestamp", "", "The time right now"),
    ("concat_ws", "separator, value, …", "Values joined with a separator. Skips NULL"),
    ("currval", "sequence", "The last value that this session took from a sequence"),
    ("date_part", "field, time", "One part of a time, such as the year"),
    ("dense_rank", "", "The rank in the window, without gaps"),
    ("exists", "query", "Whether a query has any row"),
    ("first_value", "value", "The value in the first row of the window"),
    ("floor", "number", "The next whole number below"),
    ("format", "format, value, …", "Text with values put in"),
    ("gen_random_uuid", "", "A random UUID"),
    ("generate_series", "start, stop, step", "A row for each step between two values"),
    ("json_agg", "value", "The values of a group as a JSON array"),
    ("json_build_object", "key, value, …", "A JSON object from keys and values"),
    ("jsonb_agg", "value", "The values of a group as a JSON array"),
    ("jsonb_array_elements", "array", "A row for each element of a JSON array"),
    ("jsonb_build_object", "key, value, …", "A JSON object from keys and values"),
    ("jsonb_set", "target, path, value", "The JSON with one value replaced"),
    ("lag", "value, rows, fallback", "The value in an earlier row of the window"),
    ("last_value", "value", "The value in the last row of the window frame"),
    ("lead", "value, rows, fallback", "The value in a later row of the window"),
    ("left", "text, count", "The first characters of a text"),
    ("lpad", "text, length, fill", "The text filled up on the left"),
    ("make_date", "year, month, day", "A date from its parts"),
    ("nextval", "sequence", "Takes the next value from a sequence"),
    ("ntile", "count", "The number of the row's share of the window"),
    ("percentile_cont", "fraction", "A percentile between values. Needs WITHIN GROUP"),
    ("position", "part IN text", "Where a text begins in another. Counts from 1"),
    ("random", "", "A random number from 0 to 1"),
    ("rank", "", "The rank in the window, with gaps"),
    ("regexp_match", "text, pattern", "The first match of a pattern"),
    ("regexp_replace", "text, pattern, to, flags", "The text with matches of a pattern replaced"),
    ("right", "text, count", "The last characters of a text"),
    ("row_to_json", "row", "A row as a JSON object"),
    ("rpad", "text, length, fill", "The text filled up on the right"),
    ("split_part", "text, separator, number", "One part of a text that is cut at a separator"),
    ("strpos", "text, part", "Where a text begins in another. Counts from 1"),
    ("to_date", "text, format", "A date read from text"),
    ("to_json", "value", "The value as JSON"),
    ("to_jsonb", "value", "The value as JSON"),
    ("to_number", "text, format", "A number read from text"),
    ("to_timestamp", "seconds", "A time from seconds since 1970"),
    ("translate", "text, from, to", "The text with single characters replaced"),
    ("trunc", "number, digits", "The number cut off, not rounded"),
    ("unnest", "array", "A row for each element of an array"),
];
