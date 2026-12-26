//! Rows as text for other programs.

use std::{
    collections::HashSet,
    io::{self, Write},
    ops::Range,
    path::Path,
    sync::Arc,
};

use raptor_db::{ColumnMeta, ValueKind};
use raptor_sql::Language;
use serde::{Deserialize, Serialize, de::IgnoredAny};

use super::{Made, Rows, StoredResult, View};
use crate::ServiceError;

/// Rows in one `INSERT` statement.
const ROWS_PER_INSERT: u64 = 500;

/// How to write rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CopyFormat {
    /// Values with tabs between them, for spreadsheets. A single value is copied
    /// as it is.
    Tabs,
    /// CSV.
    Csv,
    /// An array with an object for each row.
    Json,
    /// A table in Markdown.
    Markdown,
    /// `INSERT` statements.
    Insert,
}

/// The cells that the user has selected, by the positions where they are shown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    /// Rows, in order.
    pub rows: Vec<Range<u64>>,
    /// Columns, in the order to write them.
    pub columns: Vec<usize>,
    /// The view that the positions belong to, as `Arranged` names it. Sorting and
    /// filtering make a new one, and then the command fails instead of taking
    /// other rows. `None` takes the view of now.
    pub view: Option<u64>,
}

impl Selection {
    /// Everything that a result shows now.
    pub fn all(result: &StoredResult) -> Self {
        let columns = (0..result.columns().len()).collect();
        // The writer stops at the last one.
        let all = 0..u64::MAX;
        Self { rows: vec![all], columns, view: None }
    }

    fn positions(&self, total: u64) -> impl Iterator<Item = u64> + '_ {
        self.rows.iter().flat_map(move |range| range.start..range.end.min(total))
    }
}

/// The table that a result's columns come from, if it is only one.
pub(crate) fn table_of(columns: &[ColumnMeta], selected: &[usize]) -> Option<String> {
    let mut tables = selected.iter().filter_map(|ix| columns.get(*ix)?.table.as_ref());
    let first = tables.next()?;
    tables.all(|table| table == first).then(|| first.clone())
}

/// Writes rows in a format.
pub(crate) struct Writer<'a> {
    columns: &'a [ColumnMeta],
    made: &'a Made,
    rows: Rows,
    view: Arc<View>,
    /// How many rows are shown.
    total: u64,
    selection: Selection,
}

impl<'a> Writer<'a> {
    /// Writes what the result shows now, whatever happens to it later. Fails if
    /// the selection is from another view.
    pub fn new(result: &'a StoredResult, mut selection: Selection) -> Result<Self, ServiceError> {
        let columns = result.columns();
        selection.columns.retain(|ix| *ix < columns.len());
        let view = result.view();
        if selection.view.is_some_and(|number| number != view.number()) {
            return Err(ServiceError::Rearranged);
        }
        let total = view.len(result);
        // After the view, which knows only rows that are there.
        Ok(Self { columns, made: &result.made, rows: result.snapshot(), view, total, selection })
    }

    /// How many rows the filter leaves out.
    pub fn hidden(&self) -> u64 {
        if self.view.is_filtered() { self.rows.total - self.total } else { 0 }
    }

    fn bytes(&self, position: u64, column: usize) -> Option<&[u8]> {
        self.rows.bytes(self.view.row(position)?, column)
    }

    /// Writes the rows, and says how many. `names` puts the columns' names before
    /// tabs and CSV. `stopped` is asked now and then.
    pub fn write(
        &self,
        format: CopyFormat,
        names: bool,
        out: &mut dyn Write,
        stopped: &dyn Fn() -> bool,
    ) -> io::Result<u64> {
        match format {
            CopyFormat::Tabs if !names && self.is_single() => {
                let position = self.selection.positions(self.total).next();
                let column = self.selection.columns.first().copied();
                if let (Some(position), Some(column)) = (position, column) {
                    let text = self.text(position, column);
                    out.write_all(text.as_deref().unwrap_or("NULL").as_bytes())?;
                }
                Ok(1)
            }
            CopyFormat::Tabs => self.separated(b'\t', names, out, stopped),
            CopyFormat::Csv => self.separated(b',', names, out, stopped),
            CopyFormat::Json => self.json(out, stopped),
            CopyFormat::Markdown => self.markdown(out, stopped),
            CopyFormat::Insert => self.inserts(out, stopped),
        }
    }

    fn is_single(&self) -> bool {
        self.selection.columns.len() == 1
            && self.selection.positions(self.total).take(2).count() == 1
    }

    /// A value as text, with bytes as hex. `None` for `NULL`.
    fn text(&self, position: u64, column: usize) -> Option<std::borrow::Cow<'_, str>> {
        let bytes = self.bytes(position, column)?;
        if self.columns[column].kind != ValueKind::Binary
            && let Ok(text) = std::str::from_utf8(bytes)
        {
            return Some(text.into());
        }
        let mut hex = String::with_capacity(bytes.len() * 2 + 2);
        hex.push_str("0x");
        for byte in bytes {
            let _ = std::fmt::Write::write_fmt(&mut hex, format_args!("{byte:02X}"));
        }
        Some(hex.into())
    }

    /// `NULL` is an empty field and an empty text is `""` (RES-4).
    fn separated(
        &self,
        separator: u8,
        names: bool,
        out: &mut dyn Write,
        stopped: &dyn Fn() -> bool,
    ) -> io::Result<u64> {
        let columns = &self.selection.columns;
        let between = |out: &mut dyn Write, ix: usize| {
            if ix > 0 { out.write_all(&[separator]) } else { Ok(()) }
        };
        if names {
            for (ix, column) in columns.iter().enumerate() {
                between(out, ix)?;
                field(&self.columns[*column].name, separator, out)?;
            }
            out.write_all(b"\n")?;
        }
        let mut count = 0;
        for position in self.selection.positions(self.total) {
            check(count, stopped)?;
            for (ix, column) in columns.iter().enumerate() {
                between(out, ix)?;
                if let Some(text) = self.text(position, *column) {
                    field(&text, separator, out)?;
                }
            }
            out.write_all(b"\n")?;
            count += 1;
        }
        Ok(count)
    }

    fn is_number(&self, column: usize) -> bool {
        let kind = self.columns[column].kind;
        matches!(kind, ValueKind::Integer | ValueKind::Decimal | ValueKind::Float)
    }

    /// The names of the selected columns. A result may have a name twice, but an
    /// object in JSON would lose one of the values.
    fn unique_names(&self) -> Vec<String> {
        let names = self.selection.columns.iter().map(|ix| &*self.columns[*ix].name);
        let taken: HashSet<&str> = names.clone().collect();
        let mut used = HashSet::new();
        names
            .map(|name| {
                let others = (2..).map(|n| format!("{name}_{n}"));
                let others = others.filter(|other| !taken.contains(&**other));
                let mut all = std::iter::once(name.to_owned()).chain(others);
                // There is always another number.
                all.find(|name| used.insert(name.clone())).unwrap_or_default()
            })
            .collect()
    }

    /// Numbers keep every digit (API-4), and JSON stays JSON.
    fn json(&self, out: &mut dyn Write, stopped: &dyn Fn() -> bool) -> io::Result<u64> {
        let names = self.unique_names().into_iter().map(|name| serde_json::to_string(&name));
        let names = names.collect::<Result<Vec<_>, _>>()?;
        let mut count = 0;
        out.write_all(b"[")?;
        for position in self.selection.positions(self.total) {
            check(count, stopped)?;
            out.write_all(if count > 0 { b",\n  {" } else { b"\n  {" })?;
            for (ix, column) in self.selection.columns.iter().enumerate() {
                write!(out, "{}{}: ", if ix > 0 { ", " } else { "" }, names[ix])?;
                let Some(text) = self.text(position, *column) else {
                    out.write_all(b"null")?;
                    continue;
                };
                let raw = self.is_number(*column) || self.columns[*column].kind == ValueKind::Json;
                // Such as `007` from a column with ZEROFILL, which is no number.
                if raw && serde_json::from_str::<IgnoredAny>(&text).is_ok() {
                    out.write_all(text.as_bytes())?;
                } else {
                    serde_json::to_writer(&mut *out, &*text)?;
                }
            }
            out.write_all(b"}")?;
            count += 1;
        }
        out.write_all(if count > 0 { b"\n]\n" } else { b"]\n" })?;
        Ok(count)
    }

    /// `NULL` is that word, to differ from an empty text.
    fn markdown(&self, out: &mut dyn Write, stopped: &dyn Fn() -> bool) -> io::Result<u64> {
        let columns = &self.selection.columns;
        for column in columns {
            write!(out, "| {} ", in_a_table(&self.columns[*column].name))?;
        }
        out.write_all(b"|\n")?;
        for column in columns {
            write!(out, "| {} ", if self.is_number(*column) { "---:" } else { "---" })?;
        }
        out.write_all(b"|\n")?;
        let mut count = 0;
        for position in self.selection.positions(self.total) {
            check(count, stopped)?;
            for column in columns {
                let text = self.text(position, *column);
                write!(out, "| {} ", in_a_table(text.as_deref().unwrap_or("NULL")))?;
            }
            out.write_all(b"|\n")?;
            count += 1;
        }
        Ok(count)
    }

    fn inserts(&self, out: &mut dyn Write, stopped: &dyn Fn() -> bool) -> io::Result<u64> {
        // Of the server that the rows are from, because it knows their names.
        let language = &*self.made.language;
        let columns = &self.selection.columns;
        let table = table_of(self.columns, columns);
        let table = language.quote_name(table.as_deref().unwrap_or("table_name"));
        let names: Vec<_> =
            columns.iter().map(|ix| language.quote_name(&self.columns[*ix].name)).collect();
        let start = format!("INSERT INTO {table} ({}) VALUES\n", names.join(", "));
        let mut count = 0;
        for position in self.selection.positions(self.total) {
            check(count, stopped)?;
            match count % ROWS_PER_INSERT {
                0 if count == 0 => out.write_all(start.as_bytes())?,
                0 => {
                    out.write_all(b";\n")?;
                    out.write_all(start.as_bytes())?;
                }
                _ => out.write_all(b",\n")?,
            }
            let values: Vec<_> =
                columns.iter().map(|ix| self.literal(position, *ix, language)).collect();
            write!(out, "  ({})", values.join(", "))?;
            count += 1;
        }
        if count > 0 {
            out.write_all(b";\n")?;
        }
        Ok(count)
    }

    fn literal(&self, position: u64, column: usize, language: &dyn Language) -> String {
        let Some(bytes) = self.bytes(position, column) else { return "NULL".into() };
        let kind = self.columns[column].kind;
        match std::str::from_utf8(bytes) {
            Ok(text) if kind != ValueKind::Binary => match kind {
                ValueKind::Integer | ValueKind::Decimal | ValueKind::Float if is_number(text) => {
                    text.into()
                }
                _ => language.quote_text(text),
            },
            _ => language.quote_bytes(bytes),
        }
    }
}

/// Writes rows to a file, which appears only once it is complete. Says how many
/// rows it has. Fails with `Interrupted` if it was stopped.
pub(crate) fn export(
    writer: &Writer<'_>,
    format: CopyFormat,
    names: bool,
    path: &Path,
    stopped: &dyn Fn() -> bool,
) -> io::Result<u64> {
    let mut count = 0;
    raptor_store::export(path, |out| {
        count = writer.write(format, names, out, stopped)?;
        Ok(())
    })?;
    Ok(count)
}

/// Whether it can stand in SQL without quotes. `NaN` and `Infinity` cannot.
fn is_number(text: &str) -> bool {
    let known = |b: u8| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E');
    text.bytes().any(|b| b.is_ascii_digit()) && text.bytes().all(known)
}

/// Ends the work now and then if nobody wants it any more.
fn check(count: u64, stopped: &dyn Fn() -> bool) -> io::Result<()> {
    if count.is_multiple_of(1000) && stopped() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok(())
}

/// A text for a cell of a Markdown table, which has to stay on one line.
fn in_a_table(text: &str) -> String {
    let text = text.replace('|', "\\|").replace("\r\n", "<br>");
    text.replace(['\n', '\r'], "<br>")
}

/// Writes a field, with quotes if it needs them.
fn field(text: &str, separator: u8, out: &mut dyn Write) -> io::Result<()> {
    let needs = text.is_empty()
        || text.starts_with(' ')
        || text.ends_with(' ')
        || text.bytes().any(|b| b == separator || matches!(b, b'"' | b'\n' | b'\r'));
    if !needs {
        return out.write_all(text.as_bytes());
    }
    out.write_all(b"\"")?;
    out.write_all(text.replace('"', "\"\"").as_bytes())?;
    out.write_all(b"\"")
}
