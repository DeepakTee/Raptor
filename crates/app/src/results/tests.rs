use std::time::{Duration, Instant};

use raptor_db::ValueKind;
use raptor_sql::mysql::MySql;

use super::*;

const NEVER: &dyn Fn() -> bool = &|| false;

type Row<'a> = &'a [Option<&'a [u8]>];

fn column(name: &str, kind: ValueKind) -> ColumnMeta {
    ColumnMeta { name: name.into(), kind, table: Some("t".into()), ..ColumnMeta::default() }
}

fn made() -> Made {
    Made {
        tab: TabId(1),
        profile: ProfileId("p".into()),
        place: Arc::new(Profile::new("p", "mysql", "localhost", 3306)),
        session: 1,
        kept: false,
        language: Arc::new(MySql::default()),
        schema: None,
        statement: "SELECT * FROM t".into(),
    }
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
    let (_, result) = results.open(columns, made());
    results.push(&result, batch(rows));
    results.end(&result, End::Done(StopReason::Complete));
    result
}

fn one(kind: ValueKind, value: Option<&[u8]>) -> Arc<StoredResult> {
    result(&[kind], &[&[value]])
}

fn arrange(result: &StoredResult, wish: Wish) -> Arc<View> {
    static JOBS: AtomicU64 = AtomicU64::new(0);
    let (job, stop) = (JobId(JOBS.fetch_add(1, Ordering::Relaxed)), Stop::default());
    result.ask(wish, job, stop.clone());
    result.arrange(job, &stop).unwrap()
}

fn sort(result: &StoredResult, by: Option<SortBy>) {
    arrange(result, Wish::Sort(by));
}

/// With names, except for tabs.
fn write(result: &StoredResult, format: CopyFormat) -> String {
    write_with(result, format, format != CopyFormat::Tabs)
}

fn write_with(result: &StoredResult, format: CopyFormat, names: bool) -> String {
    let mut out = Vec::new();
    let writer = Writer::new(result, Selection::all(result)).unwrap();
    writer.write(format, names, &mut out, NEVER).unwrap();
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
    let (_, result) = Results::new(0).open(columns, made());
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
    let (_, joined) = Results::new(0).open(columns.into(), made());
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
    sort(&result, Some(SortBy { column: 0, descending: true }));
    let selection = Selection { rows: vec![0..1, 2..9], columns: vec![1, 0, 7], view: None };
    let mut out = Vec::new();
    let writer = Writer::new(&result, selection).unwrap();
    let count = writer.write(CopyFormat::Tabs, false, &mut out, NEVER).unwrap();
    assert_eq!((count, out.as_slice()), (2, &b"z\t3\nx\t1\n"[..]));
}

fn sorted(kind: ValueKind, values: &[Option<&str>], descending: bool) -> Vec<Option<String>> {
    let values: Vec<_> = values.iter().map(|value| [value.map(str::as_bytes)]).collect();
    let rows: Vec<Row<'_>> = values.iter().map(|row| &row[..]).collect();
    let result = result(&[kind], &rows);
    sort(&result, Some(SortBy { column: 0, descending }));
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
    let second =
        || -> Vec<_> { result.rows(0..3).into_iter().map(|mut row| row.remove(1)).collect() };
    let texts = |all: [&str; 3]| all.map(|text| CellValue::Text(text.into())).to_vec();
    let before = second();
    sort(&result, Some(SortBy { column: 0, descending: true }));
    assert_eq!(second(), texts(["x", "z", "y"]));
    assert_eq!(result.view().sorted_by(), Some(SortBy { column: 0, descending: true }));
    sort(&result, None);
    assert_eq!((second(), result.view().sorted_by()), (before, None));
}

#[test]
fn small_groups_become_full_blocks() {
    let results = Results::new(u64::MAX);
    let (handle, result) = results.open(vec![column("a", ValueKind::Integer)], made());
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
        let (handle, result) = results.open(vec![column("a", ValueKind::Text)], made());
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
    let (_, result) = results.open(columns, made());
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
                sort(&result, Some(SortBy { column, descending: false }));
                println!("sort by {:?}: {:?}", result.columns()[column].kind, start.elapsed());
            }
            let start = Instant::now();
            let writer = Writer::new(&result, Selection::all(&result)).unwrap();
            let format = CopyFormat::Csv;
            let count = export(&writer, format, true, &path, NEVER).unwrap();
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

const FORMATS: [CopyFormat; 5] =
    [CopyFormat::Csv, CopyFormat::Tabs, CopyFormat::Json, CopyFormat::Markdown, CopyFormat::Insert];

#[test]
fn a_file_gets_the_same_bytes_as_the_clipboard() {
    let long = "x\"y, ".repeat(300_000);
    let large = [Some(&b"4"[..]), Some(long.as_bytes()), Some(b""), Some(b"[]")];
    let rows: [Row<'_>; 4] = [
        &[Some(b"2"), Some(b"pear"), Some(b"\0\xff"), None],
        &[Some(b"1"), None, None, Some(b"{\"a\": 1.0}")],
        &large,
        &[None, Some(b""), Some(b"\xff"), None],
    ];
    let kinds = [ValueKind::Integer, ValueKind::Text, ValueKind::Binary, ValueKind::Json];
    let result = result(&kinds, &rows);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("out");
    let wishes = [
        Wish::Sort(None),
        Wish::Sort(Some(SortBy { column: 0, descending: true })),
        Wish::Filter(text("x")),
        Wish::Filter(text("nothing has this")),
    ];
    for wish in wishes {
        arrange(&result, wish);
        for (format, names) in FORMATS.into_iter().flat_map(|f| [(f, true), (f, false)]) {
            let writer = Writer::new(&result, Selection::all(&result)).unwrap();
            let count = export(&writer, format, names, &path, NEVER).unwrap();
            assert_eq!(count, result.view().len(&result), "{format:?}");
            let file = std::fs::read(&path).unwrap();
            assert!(file == write_with(&result, format, names).as_bytes(), "{format:?} {names}");
        }
    }
}

#[test]
fn a_stopped_or_failed_export_leaves_the_older_file() {
    let results = Results::new(u64::MAX);
    let result = large(&results);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a");
    std::fs::write(&path, "older").unwrap();
    let writer = Writer::new(&result, Selection::all(&result)).unwrap();
    let files = || std::fs::read_dir(folder.path()).unwrap().count();
    for format in FORMATS {
        // Halfway, when much of it is written.
        let asked = std::cell::Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            asked.get() == 50
        };
        let stopped = export(&writer, format, true, &path, &stop);
        assert_eq!(stopped.unwrap_err().kind(), std::io::ErrorKind::Interrupted, "{format:?}");
        assert_eq!((std::fs::read_to_string(&path).unwrap(), files()), ("older".into(), 1));
    }
    // A folder is there under that name, so it cannot be replaced.
    let folder_there = folder.path().join("b");
    std::fs::create_dir(&folder_there).unwrap();
    assert!(export(&writer, CopyFormat::Json, true, &folder_there, NEVER).is_err());
    assert_eq!(files(), 2);
}

/// Looks at the file while it is written: all but a little of the text is there.
#[test]
fn a_file_is_written_in_pieces() {
    const WAITING: u64 = 1024 * 1024;
    let results = Results::new(u64::MAX);
    let result = large(&results);
    let folder = tempfile::tempdir().unwrap();
    let writer = Writer::new(&result, Selection::all(&result)).unwrap();
    for format in FORMATS {
        let path = folder.path().join("a");
        let sizes = std::cell::RefCell::new(Vec::new());
        let look = || {
            let files = std::fs::read_dir(folder.path()).unwrap().map(|f| f.unwrap());
            let new = files.filter(|f| f.file_name() != "a").map(|f| f.metadata().unwrap().len());
            sizes.borrow_mut().push(new.sum::<u64>());
            false
        };
        export(&writer, format, true, &path, &look).unwrap();
        let (sizes, whole) = (sizes.take(), std::fs::metadata(&path).unwrap().len());
        assert!(whole > 10 * WAITING, "{format:?} {whole}");
        assert!(sizes.len() == 100, "{}", sizes.len());
        for (at, size) in sizes.iter().enumerate() {
            let written = whole * at as u64 / 100;
            assert!(size + WAITING > written, "{format:?}: {size} of {written} after {at}");
        }
    }
}

fn text(text: &str) -> Option<Find> {
    Some(Find::Text(text.into()))
}

fn look(result: &StoredResult, find: Option<Find>) -> (u64, u64) {
    let (job, stop) = (JobId(u64::MAX), Stop::default());
    result.ask(Wish::Search(find), job, stop.clone());
    let tally = result.look(job, &stop).unwrap();
    (tally.cells, tally.rows)
}

/// The first column of what is shown.
fn first(result: &StoredResult) -> Vec<String> {
    let text = |mut row: Vec<CellValue>| match row.swap_remove(0) {
        CellValue::Text(text) => text,
        CellValue::Null => "NULL".into(),
        CellValue::Binary(bytes) => format!("{bytes:?}"),
    };
    result.rows(0..u64::MAX).into_iter().map(text).collect()
}

#[test]
fn a_search_ignores_case_and_sees_the_whole_value() {
    let long = format!("{}Needle", "x".repeat(100_000));
    for (value, find, found) in [
        ("Example", "AMP", true),
        ("Example", "example", true),
        ("Example", "examples", false),
        ("Example", "xx", false),
        ("aab", "ab", true),
        ("a", "a", true),
        ("", "a", false),
        ("NULL", "null", true),
        ("it is 10%_", "%_", true),
        ("-12.50", "2.5", true),
        ("2026-12-26 10:00:00", "26 10", true),
        ("two\nlines", "o\nl", true),
        (long.as_str(), "nEEdle", true),
        // Letters beyond ASCII, in the text or in the search.
        ("Größe ÄPFEL", "äpfel", true),
        ("Größe ÄPFEL", "GRÖSSE", false),
        ("naïve café", "CAFÉ", true),
        ("naïve cafe", "CAFE", true),
        ("cafe", "é", false),
        ("ΟΔΟΣ", "οδος", true),
        ("οδος", "ΟΔΟΣ", true),
        ("300 \u{212a}", "300 k", true),
        ("日本語テキスト", "本語", true),
        ("😀", "😀", true),
    ] {
        for kind in [ValueKind::Text, ValueKind::Json] {
            let result = one(kind, Some(value.as_bytes()));
            assert_eq!(look(&result, text(find)).0 == 1, found, "{find:?}");
        }
    }
    let null = one(ValueKind::Text, None);
    for find in ["NULL", "null", "n"] {
        assert_eq!(look(&null, text(find)), (0, 0), "NULL is no text");
    }
    assert_eq!(look(&one(ValueKind::Text, Some(b"")), text("")), (0, 0), "no search at all");
}

#[test]
fn bytes_are_found_as_they_are_shown() {
    let found = |kind, bytes: &[u8], find| look(&one(kind, Some(bytes)), text(find)).0 == 1;
    let bytes = [0x00, 0xff, 0x41];
    for (find, expected) in [
        ("0x00FF41", true),
        ("0x00ff", true),
        ("ff4", true),
        ("0ff4", true),
        ("x00", true),
        ("0xff", false),
        ("A", false),
        ("bytes", false),
        ("NULL", false),
    ] {
        assert_eq!(found(ValueKind::Binary, &bytes, find), expected, "{find}");
    }
    // Text that is not valid is shown as hex, too.
    assert!(found(ValueKind::Text, b"ab\xff", "0x6162FF"));
    // Beyond the first piece, and over the edge between two.
    let mut long = vec![0; 10_000];
    (long[4095], long[4096], long[9999]) = (0xab, 0xcd, 0xef);
    assert!(found(ValueKind::Binary, &long, "0abcd0"));
    assert!(found(ValueKind::Binary, &long, "00ef"));
    assert!(!found(ValueKind::Binary, &long, "ef0"));
}

fn fruit() -> Arc<StoredResult> {
    let rows: [Row<'_>; 5] = [
        &[Some(b"3"), Some(b"apple")],
        &[Some(b"1"), None],
        &[Some(b"5"), Some(b"Pineapple 1")],
        &[Some(b"2"), Some(b"pear")],
        &[Some(b"4"), Some(b"")],
    ];
    result(&[ValueKind::Integer, ValueKind::Text], &rows)
}

#[test]
fn a_filter_hides_rows_and_keeps_the_order() {
    let result = fruit();
    let down = Some(SortBy { column: 0, descending: true });
    assert_eq!(look(&result, text("1")), (2, 2));
    assert_eq!(first(&result).len(), 5, "a search hides nothing");

    let old = arrange(&result, Wish::Filter(text("APPLE")));
    assert_eq!(first(&result), ["3", "5"]);
    assert_eq!((result.len(), old.len(&result), old.is_filtered()), (5, 2, true));
    assert_eq!((old.position(2), old.position(1), old.row(2)), (Some(1), None, None));
    sort(&result, down);
    assert_eq!(first(&result), ["5", "3"], "a filter stays when sorting");
    assert_eq!((old.row(0), result.view().row(0)), (Some(0), Some(2)), "a view never changes");
    arrange(&result, Wish::Filter(text("p")));
    assert_eq!(first(&result), ["5", "3", "2"], "an order stays when filtering");
    assert_eq!(result.view().sorted_by(), down);
    sort(&result, None);
    assert_eq!(first(&result), ["3", "5", "2"]);
    assert_eq!(look(&result, text("1")), (1, 1), "counts what is shown");
    arrange(&result, Wish::Filter(text("nothing like it")));
    assert_eq!(first(&result), [""; 0]);
    arrange(&result, Wish::Filter(None));
    assert_eq!(first(&result), ["3", "1", "5", "2", "4"]);
}

#[test]
fn a_filter_by_a_value_wants_exactly_that_value() {
    let rows: [Row<'_>; 6] = [
        &[Some(b"1"), Some(b"a"), Some(b"x")],
        &[Some(b"2"), Some(b"A"), None],
        &[Some(b"3"), Some(b"ab"), Some(b"a")],
        &[Some(b"4"), None, Some(b"a")],
        &[Some(b"5"), Some(b""), None],
        &[Some(b"6"), Some(b"a"), None],
    ];
    let result = result(&[ValueKind::Integer, ValueKind::Text, ValueKind::Binary], &rows);
    // Also when the cell itself is somewhere else by now.
    sort(&result, Some(SortBy { column: 0, descending: true }));
    for (row, column, expected) in [
        (0, 1, &["6", "1"][..]),
        (3, 1, &["4"]),
        (4, 1, &["5"]),
        (1, 2, &["6", "5", "2"]),
        (2, 2, &["4", "3"]),
    ] {
        arrange(&result, Wish::Filter(Some(Find::Same { row, column })));
        assert_eq!(first(&result), expected, "{row} {column}");
    }
    let (job, stop) = (JobId(u64::MAX), Stop::default());
    for (row, column) in [(6, 0), (0, 3)] {
        result.ask(Wish::Filter(Some(Find::Same { row, column })), job, stop.clone());
        assert_eq!(result.arrange(job, &stop).err(), Some(ServiceError::NotFound));
        assert_eq!(first(&result), ["4", "3"], "stays as it was");
    }
}

#[test]
fn a_copy_never_takes_other_rows_than_those_shown() {
    let result = fruit();
    let copy = |selection| -> Result<String, ServiceError> {
        let writer = Writer::new(&result, selection)?;
        let mut out = Vec::new();
        writer.write(CopyFormat::Tabs, false, &mut out, NEVER).unwrap();
        Ok(String::from_utf8(out).unwrap())
    };
    let one = 1..2;
    let second = |view: &View| Selection {
        rows: vec![one.clone()],
        columns: vec![0],
        view: Some(view.number()),
    };
    let before = second(&result.view());
    assert_eq!(copy(before.clone()).unwrap(), "1");
    let filtered = second(&arrange(&result, Wish::Filter(text("apple"))));
    assert_eq!(copy(before), Err(ServiceError::Rearranged));
    assert_eq!(copy(filtered.clone()).unwrap(), "5");
    let writer = Writer::new(&result, Selection::all(&result)).unwrap();
    sort(&result, Some(SortBy { column: 0, descending: true }));
    assert_eq!(copy(filtered), Err(ServiceError::Rearranged));
    assert_eq!(copy(second(&result.view())).unwrap(), "3");
    // A copy that has begun goes on with what was shown then.
    let mut out = Vec::new();
    let count = writer.write(CopyFormat::Csv, false, &mut out, NEVER).unwrap();
    assert_eq!((count, writer.hidden()), (2, 3));
    assert_eq!(out, b"3,apple\n5,Pineapple 1\n");
}

#[test]
fn rows_that_arrive_later_are_searched_too() {
    let results = Results::new(u64::MAX);
    let kinds = [ValueKind::Integer, ValueKind::Text, ValueKind::Text];
    let columns = kinds.iter().map(|kind| column("a", *kind)).collect();
    let (_, result) = results.open(columns, made());
    let is_match = |row: u64| row.is_multiple_of(7) || row.is_multiple_of(64);
    let push = |from: u64, to: u64| {
        let mut rows = RowBatch::new(3);
        for row in from..to {
            let (number, hit) = (row.to_string(), if is_match(row) { "a HIT" } else { "a miss" });
            rows.push([Some(number.as_bytes()), None, Some(hit.as_bytes())]);
        }
        results.push(&result, rows)
    };
    push(0, 100);
    sort(&result, Some(SortBy { column: 0, descending: true }));
    look(&result, text("hit"));
    let view = arrange(&result, Wish::Filter(text("hit")));
    let mut expected: Vec<u64> = (0..100).rev().filter(|row| is_match(*row)).collect();
    let mut from = 100;
    // Sizes that end inside a word of bits, at one, and in later blocks.
    for size in [1, 27, 64, 3, 125, 1000, 1, 5000, 90_000, 63] {
        let place = view.row(3);
        push(from, from + size);
        expected.extend((from..from + size).filter(|row| is_match(*row)));
        from += size;
        assert_eq!((view.row(3), view.len(&result)), (place, expected.len() as u64));
        let (search, wrong) = (result.search().unwrap(), from + 1);
        assert!((0..wrong).all(|row| search.contains(row, 2) == (row < from && is_match(row))));
        assert_eq!(
            view.tally(&search),
            Tally { cells: view.len(&result), rows: view.len(&result) }
        );
    }
    let shown: Vec<u64> = (0..view.len(&result)).filter_map(|at| view.row(at)).collect();
    assert_eq!(shown, expected);
    // Sorting again takes the later ones along.
    sort(&result, Some(SortBy { column: 0, descending: true }));
    let shown = first(&result);
    assert_eq!(shown.len(), expected.len());
    assert!(shown.is_sorted_by_key(|text| std::cmp::Reverse(text.parse::<u64>().unwrap())));
}

#[test]
fn the_next_match_follows_what_is_shown() {
    let rows: [Row<'_>; 4] = [
        &[Some(b"a1"), Some(b"a2"), None],
        &[Some(b"b"), None, Some(b"b")],
        &[Some(b"b"), Some(b"a3"), None],
        &[None, None, Some(b"a4")],
    ];
    let result = result(&[ValueKind::Text; 3], &rows);
    look(&result, text("a"));
    let next = |from, forward, here| {
        let (view, search) = (result.view(), result.search().unwrap());
        result.next_match(&view, &search, from, forward, here)
    };
    let walk = |forward: bool| {
        let mut at = None;
        let mut step = || {
            at = next(at, forward, false);
            at.unwrap()
        };
        [step(), step(), step(), step(), step()]
    };
    assert_eq!(walk(true), [(0, 0), (0, 1), (2, 1), (3, 2), (0, 0)]);
    assert_eq!(walk(false), [(3, 2), (2, 1), (0, 1), (0, 0), (3, 2)]);
    assert_eq!(next(Some((2, 1)), true, true), Some((2, 1)));
    assert_eq!(next(Some((2, 1)), false, true), Some((2, 1)));
    assert_eq!(next(Some((9, 1)), true, false), Some((0, 0)), "beyond the end");
    sort(&result, Some(SortBy { column: 0, descending: true }));
    assert_eq!(walk(true), [(1, 1), (2, 0), (2, 1), (3, 2), (1, 1)]);
    arrange(&result, Wish::Filter(text("a4")));
    assert_eq!(walk(true), [(0, 2); 5]);
    arrange(&result, Wish::Filter(text("b")));
    look(&result, text("a4"));
    assert_eq!(next(None, true, false), None);
}

#[test]
fn work_that_is_out_of_date_changes_nothing() {
    let result = fruit();
    let by = |column| Some(SortBy { column, descending: false });
    let ask = |job, wish| {
        let stop = Stop::default();
        result.ask(wish, JobId(job), stop.clone());
        stop
    };
    let first_stop = ask(1, Wish::Filter(text("apple")));
    let second_stop = ask(2, Wish::Sort(by(0)));
    assert!(first_stop.is_set() && !second_stop.is_set());
    // In the wrong order, as two threads may have it.
    result.arrange(JobId(2), &second_stop).unwrap();
    assert_eq!(result.arrange(JobId(1), &first_stop).err(), Some(CANCELLED));
    assert_eq!(first(&result), ["3", "5"], "the last one does both");
    // One that the user stops leaves nothing for the next.
    let stop = ask(3, Wish::Filter(text("pear")));
    stop.set();
    assert_eq!(result.arrange(JobId(3), &stop).err(), Some(CANCELLED));
    let stop = ask(4, Wish::Sort(None));
    result.arrange(JobId(4), &stop).unwrap();
    assert_eq!(first(&result), ["3", "5"]);
    // A search is no reason to stop a filter.
    let (filter, search) = (ask(5, Wish::Filter(None)), ask(6, Wish::Search(text("1"))));
    let later = ask(7, Wish::Search(text("5")));
    assert!(!filter.is_set() && search.is_set() && !later.is_set());
    assert_eq!(result.look(JobId(6), &search).err(), Some(CANCELLED));
    assert_eq!(result.look(JobId(7), &later), Ok(Tally { cells: 1, rows: 1 }));
}

#[test]
fn a_stopped_search_keeps_nothing_and_can_begin_again() {
    let result = large(&Results::new(u64::MAX));
    let kinds = result.columns().iter().map(|column| column.kind).collect();
    let find = Find::Text("number 7".into());
    let matches = Matches::new(find, &result.snapshot(), kinds).unwrap();
    let asked = AtomicU64::new(0);
    let soon = || asked.fetch_add(1, Ordering::Relaxed) > 40;
    assert!(!matches.search(|| result.snapshot(), &soon));
    assert!(asked.load(Ordering::Relaxed) < 100, "it stops at once");
    assert_eq!((matches.searched(), matches.tally()), (0, Tally::default()));
    assert!(matches.search(|| result.snapshot(), &|| false));
    assert_eq!(matches.searched(), 100_000);
    assert!(matches.tally().rows > 10_000 && matches.tally().cells == 2 * matches.tally().rows);
}

#[test]
fn numbers_that_are_words_get_quotes_in_inserts() {
    for (kind, value, expected) in [
        (ValueKind::Float, "NaN", "'NaN'"),
        (ValueKind::Float, "-Infinity", "'-Infinity'"),
        (ValueKind::Decimal, "Infinity", "'Infinity'"),
        (ValueKind::Float, "1.5e-07", "1.5e-07"),
        (ValueKind::Float, "-1e+300", "-1e+300"),
        (ValueKind::Decimal, "-0.10", "-0.10"),
        (ValueKind::Integer, "18446744073709551615", "18446744073709551615"),
    ] {
        let text = write(&one(kind, Some(value.as_bytes())), CopyFormat::Insert);
        assert!(text.ends_with(&format!("  ({expected});\n")), "{text}");
    }
}

#[test]
fn sorting_puts_what_is_no_number_last() {
    // Enough rows for the sort to notice an order that contradicts itself.
    let numbers: Vec<_> = (0..200).map(|n| ((n * 37) % 200).to_string()).collect();
    let mut values = Vec::new();
    for (ix, number) in numbers.iter().enumerate() {
        values.push(Some(number.as_str()));
        if ix % 7 == 0 {
            values.push(Some("NaN"));
        }
    }
    values.extend([Some("Infinity"), Some("-Infinity")]);
    let mut expected = vec![Some("-Infinity".to_owned())];
    expected.extend((0..200).map(|n: i32| Some(n.to_string())));
    expected.push(Some("Infinity".into()));
    expected.extend(vec![Some("NaN".to_owned()); values.len() - 202]);
    for kind in [ValueKind::Float, ValueKind::Decimal] {
        // The helper reads 99 rows.
        assert_eq!(sorted(kind, &values, false), expected[..99], "{kind:?}");
        expected.reverse();
        assert_eq!(sorted(kind, &values, true), expected[..99], "{kind:?}");
        expected.reverse();
    }
}
