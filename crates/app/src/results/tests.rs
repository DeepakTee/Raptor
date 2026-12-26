use std::time::{Duration, Instant};

use raptor_db::ValueKind;
use raptor_sql::mysql::MySql;

use super::*;

const NEVER: &dyn Fn() -> bool = &|| false;

type Row<'a> = &'a [Option<&'a [u8]>];

fn column(name: &str, kind: ValueKind) -> ColumnMeta {
    ColumnMeta { name: name.into(), kind, table: Some("t".into()), ..ColumnMeta::default() }
}

fn batch(rows: &[Row<'_>]) -> RowBatch {
    let mut batch = RowBatch::new(rows.first().map_or(0, |row| row.len()));
    rows.iter().for_each(|row| batch.push(row.iter().copied()));
    batch
}

fn result(kinds: &[ValueKind], rows: &[Row<'_>]) -> Arc<StoredResult> {
    let results = Results::new(u64::MAX);
    let names = ["a", "b", "c", "d"];
    let columns = kinds.iter().zip(names).map(|(kind, name)| column(name, *kind)).collect();
    let (_, result) = results.open(columns);
    results.push(&result, batch(rows));
    results.end(&result, End::Done(StopReason::Complete));
    result
}

fn one(kind: ValueKind, value: Option<&[u8]>) -> Arc<StoredResult> {
    result(&[kind], &[&[value]])
}

/// With names, except for tabs.
fn write(result: &StoredResult, format: CopyFormat) -> String {
    write_with(result, format, format != CopyFormat::Tabs)
}

fn write_with(result: &StoredResult, format: CopyFormat, names: bool) -> String {
    let mut out = Vec::new();
    let writer = Writer::new(result, Selection::all(result));
    writer.write(format, names, &MySql::default(), &mut out, NEVER).unwrap();
    String::from_utf8(out).unwrap()
}

/// Reads CSV back. `None` is a field without quotes and without text.
fn parse_csv(text: &str) -> Vec<Vec<Option<String>>> {
    let (mut rows, mut row, mut field) = (Vec::new(), Vec::new(), String::new());
    let (mut quoted, mut inside) = (false, false);
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '"' if inside && letters.next_if_eq(&'"').is_some() => field.push('"'),
            '"' => (inside, quoted) = (!inside, true),
            ',' | '\n' if !inside => {
                let text = std::mem::take(&mut field);
                row.push((quoted || !text.is_empty()).then_some(text));
                quoted = false;
                if letter == '\n' {
                    rows.push(std::mem::take(&mut row));
                }
            }
            letter => field.push(letter),
        }
    }
    assert!(!inside && row.is_empty() && field.is_empty(), "complete lines only");
    rows
}

const TEXTS: [&str; 18] = [
    "",
    "NULL",
    "9223372036854775807",
    "18446744073709551615",
    "-99999999999999999999999999999999999.999999999999999999999999999999",
    "0000-00-00",
    "0000-00-00 00:00:00.000000",
    "-838:59:59",
    "a,b",
    "a\tb",
    "\"",
    "\"\"a\"\"",
    "it's",
    "two\nlines",
    "two\r\nlines",
    " spaces ",
    "back\\slash\\",
    "é😀\u{feff}",
];

#[test]
fn every_text_comes_back_from_the_store_and_from_csv() {
    for text in TEXTS {
        let result = one(ValueKind::Text, Some(text.as_bytes()));
        assert_eq!(result.value(0, 0), Some(CellValue::Text(text.into())));
        let csv = parse_csv(&write(&result, CopyFormat::Csv));
        assert_eq!(csv, [vec![Some("a".into())], vec![Some(text.into())]], "{text:?}");
        // A single value is copied as it is.
        assert_eq!(write(&result, CopyFormat::Tabs), text);
    }
}

#[test]
fn null_is_never_an_empty_text() {
    let rows: [Row<'_>; 2] = [&[None, Some(b"")], &[Some(b""), None]];
    let result = result(&[ValueKind::Text, ValueKind::Text], &rows);
    let empty = CellValue::Text(String::new());
    let expected = [vec![CellValue::Null, empty.clone()], vec![empty, CellValue::Null]];
    assert_eq!(result.rows(0..9), expected);
    assert_eq!(write(&result, CopyFormat::Csv), "a,b\n,\"\"\n\"\",\n");
    assert_eq!(write(&result, CopyFormat::Tabs), "\t\"\"\n\"\"\t\n");
    assert_eq!(
        write(&result, CopyFormat::Insert),
        "INSERT INTO t (a, b) VALUES\n  (NULL, ''),\n  ('', NULL);\n"
    );
    assert_eq!(result.shown(0, 0, 9), Some(Shown::Null));
    assert_eq!(result.shown(0, 1, 9), Some(Shown::Text { text: String::new(), cut: false }));
    assert_eq!((result.value(2, 0), result.value(0, 2)), (None, None));
}

#[test]
fn bytes_are_shown_as_hex_with_their_size() {
    let binary = one(ValueKind::Binary, Some(&[0, 255, 0x41]));
    assert_eq!(binary.value(0, 0), Some(CellValue::Binary(vec![0, 255, 0x41])));
    assert_eq!(binary.shown(0, 0, 80), Some(Shown::Binary("0x00FF41 (3 bytes)".into())));
    assert_eq!(binary.shown(0, 0, 4), Some(Shown::Binary("0x00FF… (3 bytes)".into())));
    assert_eq!(write(&binary, CopyFormat::Csv), "a\n0x00FF41\n");
    assert_eq!(write(&binary, CopyFormat::Insert), "INSERT INTO t (a) VALUES\n  (X'00FF41');\n");
    // Bytes in a text column that are no text lose nothing either.
    let broken = one(ValueKind::Text, Some(b"ab\xff"));
    assert_eq!(broken.value(0, 0), Some(CellValue::Binary(b"ab\xff".into())));
    assert_eq!(broken.shown(0, 0, 80), Some(Shown::Binary("0x6162FF (3 bytes)".into())));
    assert_eq!(write(&broken, CopyFormat::Insert), "INSERT INTO t (a) VALUES\n  (X'6162FF');\n");
}

#[test]
fn a_long_value_shows_its_start() {
    let shown = |text: &str, letters| match one(ValueKind::Text, Some(text.as_bytes()))
        .shown(0, 0, letters)
    {
        Some(Shown::Text { text, cut }) => (text, cut),
        other => panic!("{other:?}"),
    };
    assert_eq!(shown("abc", 3), ("abc".into(), false));
    assert_eq!(shown("abcd", 3), ("abc".into(), true));
    assert_eq!(shown("a\nb", 9), ("a␊b".into(), true));
    // The bytes looked at may end inside a letter.
    for letters in 1..12 {
        for text in ["😀".repeat(50), format!("a{}", "é".repeat(50))] {
            let (start, cut) = shown(&text, letters);
            assert!(cut && text.starts_with(&start) && start.chars().count() == letters);
        }
    }
    let long = "x".repeat(50_000_000);
    let long = one(ValueKind::Text, Some(long.as_bytes()));
    let start = Instant::now();
    long.shown(0, 0, 200).unwrap();
    assert!(start.elapsed() < Duration::from_millis(5));
}

#[test]
fn inserts_quote_what_needs_it() {
    let kinds = [ValueKind::Decimal, ValueKind::Text, ValueKind::Temporal];
    let rows: [Row<'_>; 1] = [&[Some(b"-0.10"), Some(b"it's \\ \n"), Some(b"2026-01-01 00:00:00")]];
    let result = result(&kinds, &rows);
    assert_eq!(
        write(&result, CopyFormat::Insert),
        "INSERT INTO t (a, b, c) VALUES\n  (-0.10, 'it''s \\\\ \n', '2026-01-01 00:00:00');\n"
    );
    // Names too, and a result of no table or of several gets a stand-in.
    let columns = vec![ColumnMeta { name: "count(*)".into(), ..ColumnMeta::default() }];
    let (_, result) = Results::new(0).open(columns);
    result.change(|rows| rows.push(batch(&[&[Some(b"1")]])));
    let insert = write(&result, CopyFormat::Insert);
    assert!(insert.starts_with("INSERT INTO table_name (`count(*)`) VALUES\n"), "{insert}");
}

#[test]
fn names_can_be_left_out_or_added() {
    let rows: [Row<'_>; 1] = [&[Some(b"1"), None]];
    let two = result(&[ValueKind::Integer, ValueKind::Text], &rows);
    assert_eq!(write_with(&two, CopyFormat::Csv, true), "a,b\n1,\n");
    assert_eq!(write_with(&two, CopyFormat::Csv, false), "1,\n");
    assert_eq!(write_with(&two, CopyFormat::Tabs, true), "a\tb\n1\t\n");
    assert_eq!(write_with(&two, CopyFormat::Tabs, false), "1\t\n");
    let single = one(ValueKind::Integer, Some(b"1"));
    assert_eq!(write_with(&single, CopyFormat::Tabs, true), "a\n1\n");
}

#[test]
fn json_loses_nothing() {
    use ValueKind::{Binary, Decimal, Integer, Json};
    let rows: [Row<'_>; 2] = [
        &[Some(b"18446744073709551615"), Some(b"-0.10"), Some(b"{\"x\": [1.0]}"), Some(b"\0\xff")],
        &[Some(b"007"), None, None, None],
    ];
    let text = write(&result(&[Integer, Decimal, Json, Binary], &rows), CopyFormat::Json);
    assert_eq!(
        text,
        "[\n  {\"a\": 18446744073709551615, \"b\": -0.10, \"c\": {\"x\": [1.0]}, \"d\": \"0x00FF\"},\n  \
         {\"a\": \"007\", \"b\": null, \"c\": null, \"d\": null}\n]\n"
    );
    for text in TEXTS {
        let json = write(&one(ValueKind::Text, Some(text.as_bytes())), CopyFormat::Json);
        let read: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(read[0]["a"], text, "{json}");
    }
    assert_eq!(write(&result(&[Integer], &[]), CopyFormat::Json), "[]\n");
    // Two tables in a join often have the same names.
    let columns = ["id", "id", "id_2"].map(|name| column(name, Integer));
    let (_, joined) = Results::new(0).open(columns.into());
    joined.change(|rows| rows.push(batch(&[&[Some(b"1"), Some(b"2"), Some(b"3")]])));
    let text = write(&joined, CopyFormat::Json);
    assert_eq!(text, "[\n  {\"id\": 1, \"id_3\": 2, \"id_2\": 3}\n]\n");
}

#[test]
fn markdown_keeps_every_row_on_a_line() {
    let rows: [Row<'_>; 2] = [&[Some(b"1"), Some(b"x|y\r\nz")], &[None, Some(b"")]];
    let result = result(&[ValueKind::Integer, ValueKind::Text], &rows);
    assert_eq!(
        write(&result, CopyFormat::Markdown),
        "| a | b |\n| ---: | --- |\n| 1 | x\\|y<br>z |\n| NULL |  |\n"
    );
}

#[test]
fn many_rows_become_several_inserts() {
    let rows: Vec<Row<'_>> = vec![&[Some(b"1")]; 1001];
    let insert = write(&result(&[ValueKind::Integer], &rows), CopyFormat::Insert);
    assert_eq!(insert.matches("INSERT INTO").count(), 3);
    assert_eq!((insert.matches("(1)").count(), insert.matches(";\n").count()), (1001, 3));
}

#[test]
fn a_selection_is_copied_in_its_order() {
    let rows: [Row<'_>; 3] =
        [&[Some(b"1"), Some(b"x")], &[Some(b"2"), Some(b"y")], &[Some(b"3"), Some(b"z")]];
    let result = result(&[ValueKind::Integer, ValueKind::Text], &rows);
    result.sort(Some(SortBy { column: 0, descending: true }));
    let selection = Selection { rows: vec![0..1, 2..9], columns: vec![1, 0, 7], view: None };
    let mut out = Vec::new();
    let writer = Writer::new(&result, selection);
    let count = writer.write(CopyFormat::Tabs, false, &MySql::default(), &mut out, NEVER).unwrap();
    assert_eq!((count, out.as_slice()), (2, &b"z\t3\nx\t1\n"[..]));
}

fn sorted(kind: ValueKind, values: &[Option<&str>], descending: bool) -> Vec<Option<String>> {
    let values: Vec<_> = values.iter().map(|value| [value.map(str::as_bytes)]).collect();
    let rows: Vec<Row<'_>> = values.iter().map(|row| &row[..]).collect();
    let result = result(&[kind], &rows);
    result.sort(Some(SortBy { column: 0, descending }));
    let text = |value| match value {
        CellValue::Text(text) => Some(text),
        CellValue::Null => None,
        CellValue::Binary(_) => panic!("no text"),
    };
    result.rows(0..99).into_iter().map(|mut row| text(row.remove(0))).collect()
}

#[test]
fn sorting_knows_numbers_and_nulls() {
    let some = |text: &str| Some(text.to_owned());
    let values = [Some("10"), None, Some("9"), Some("-1"), Some("18446744073709551615"), Some("")];
    assert_eq!(
        sorted(ValueKind::Integer, &values[..5], false),
        [None, some("-1"), some("9"), some("10"), some("18446744073709551615")]
    );
    assert_eq!(
        sorted(ValueKind::Integer, &values[..5], true),
        [some("18446744073709551615"), some("10"), some("9"), some("-1"), None]
    );
    assert_eq!(sorted(ValueKind::Text, &[Some(""), None], false), [None, some("")]);
}

#[test]
fn equal_rows_stay_in_order_and_the_order_can_be_undone() {
    let rows: [Row<'_>; 3] =
        [&[Some(b"1"), Some(b"x")], &[Some(b"0"), Some(b"y")], &[Some(b"1"), Some(b"z")]];
    let result = result(&[ValueKind::Integer, ValueKind::Text], &rows);
    let second = || -> Vec<_> { (0..3).map(|row| result.value(row, 1).unwrap()).collect() };
    let texts = |all: [&str; 3]| all.map(|text| CellValue::Text(text.into())).to_vec();
    let before = second();
    result.sort(Some(SortBy { column: 0, descending: true }));
    assert_eq!(second(), texts(["x", "z", "y"]));
    assert_eq!(result.sorted_by(), Some(SortBy { column: 0, descending: true }));
    result.sort(None);
    assert_eq!((second(), result.sorted_by()), (before, None));
}

#[test]
fn small_groups_become_full_blocks() {
    let results = Results::new(u64::MAX);
    let (handle, result) = results.open(vec![column("a", ValueKind::Integer)]);
    for number in 0..3000 {
        let text = number.to_string();
        let total = results.push(&result, batch(&[&[Some(text.as_bytes())]]));
        assert_eq!(total, number + 1);
    }
    assert_eq!(result.read(|rows| rows.blocks.len()), 3);
    for row in [0, 1023, 1024, 2047, 2048, 2999] {
        assert_eq!(result.value(row, 0), Some(CellValue::Text(row.to_string())));
    }
    let counted: usize = result.read(|rows| rows.blocks.iter().map(|b| b.memory()).sum());
    assert_eq!(result.memory(), counted as u64);
    assert_eq!(result.end(), None);
    results.end(&result, End::Broken);
    results.end(&result, End::Done(StopReason::Complete));
    assert_eq!((result.end(), result.is_complete()), (Some(End::Broken), false));
    results.close(handle);
    assert!(results.get(handle).is_none());
    assert_eq!((results.memory(), result.len()), (0, 3000), "a reader keeps it");
}

#[test]
fn the_total_is_counted_and_nothing_is_freed() {
    let results = Results::new(1_000_000);
    let text = vec![b'x'; 400_000];
    let mut handles = Vec::new();
    for full in [false, false, true] {
        let (handle, result) = results.open(vec![column("a", ValueKind::Text)]);
        results.push(&result, batch(&[&[Some(&text)]]));
        assert_eq!(results.is_full(), full);
        handles.push(handle);
    }
    results.allow(500_000);
    assert!(!results.is_full());
    assert!(handles.iter().all(|handle| results.get(*handle).unwrap().len() == 1));
    results.allow(0);
    assert!(results.is_full());
    results.close(handles[0]);
    assert!(!results.is_full());
}

#[test]
fn json_is_indented_and_keeps_every_letter() {
    assert_eq!(
        indent_json(r#"{"a": [1, 2.50, {}], "b": "x, {y}: \"[\\", "c": [ ]}"#),
        "{\n  \"a\": [\n    1,\n    2.50,\n    {}\n  ],\n  \"b\": \"x, {y}: \\\"[\\\\\",\n  \"c\": []\n}"
    );
    assert_eq!(indent_json("123456789012345678901234567890"), "123456789012345678901234567890");
    assert_eq!(indent_json("\"a  b\""), "\"a  b\"");
}

/// 100,000 rows with eight columns.
fn large(results: &Results) -> Arc<StoredResult> {
    let kinds = [ValueKind::Integer, ValueKind::Decimal, ValueKind::Text, ValueKind::Temporal];
    let columns = (0..8).map(|ix| column(&format!("c{ix}"), kinds[ix % 4])).collect();
    let (_, result) = results.open(columns);
    for first in (0..100_000_u64).step_by(1024) {
        let mut rows = RowBatch::new(8);
        for row in first..(first + 1024).min(100_000) {
            let mixed = row.wrapping_mul(2_654_435_761) % 1_000_003;
            let values = [
                mixed.to_string(),
                format!("{}.{:02}", mixed / 100, mixed % 100),
                format!("Some text, number {mixed}"),
                format!("2026-01-{:02} 10:00:00", mixed % 28 + 1),
            ];
            rows.push((0..8).map(|ix| Some(values[ix % 4].as_bytes())));
        }
        results.push(&result, rows);
    }
    result
}

#[test]
fn sorting_and_exporting_do_not_hold_up_readers() {
    let results = Results::new(u64::MAX);
    let result = large(&results);
    println!("memory: {:.1} MB", result.memory() as f64 / 1e6);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.csv");
    let working = {
        let (result, path) = (result.clone(), path.clone());
        std::thread::spawn(move || {
            for column in 0..4 {
                let start = Instant::now();
                result.sort(Some(SortBy { column, descending: false }));
                println!("sort by {:?}: {:?}", result.columns()[column].kind, start.elapsed());
            }
            let start = Instant::now();
            let all = Selection::all(&result);
            let format = CopyFormat::Csv;
            let count = export(&result, all, format, &MySql::default(), &path, NEVER).unwrap();
            println!("export: {:?}", start.elapsed());
            count
        })
    };
    let mut slowest = Duration::ZERO;
    let mut reads = 0;
    while !working.is_finished() {
        let start = Instant::now();
        // What one frame draws.
        for row in 0..50 {
            for column in 0..8 {
                assert!(result.shown(50_000 + row, column, 100).is_some());
            }
        }
        slowest = slowest.max(start.elapsed());
        reads += 1;
        std::thread::sleep(Duration::from_millis(1));
    }
    println!("{reads} screens read meanwhile, slowest {slowest:?}");
    assert_eq!(working.join().unwrap(), 100_000);
    assert!(slowest < Duration::from_millis(100), "{slowest:?}");
    println!("memory of the order: {} KB", (result.memory() - result.read(|r| r.bytes)) / 1000);
    let csv = parse_csv(&std::fs::read_to_string(path).unwrap());
    assert_eq!(csv.len(), 100_001);
    assert!(csv.iter().all(|row| row.len() == 8));
}

#[test]
fn a_stopped_export_leaves_no_file() {
    let results = Results::new(u64::MAX);
    let result = large(&results);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.csv");
    let all = Selection::all(&result);
    let stopped = export(&result, all, CopyFormat::Csv, &MySql::default(), &path, &|| true);
    assert_eq!(stopped.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
}
