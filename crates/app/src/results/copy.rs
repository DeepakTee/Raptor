//! Rows as text for other programs.

use std::{
    io::{self, Write},
    ops::Range,
    path::Path,
};

use raptor_db::{ColumnMeta, ValueKind};
use raptor_sql::Language;
use serde::{Deserialize, Serialize};

use super::{Rows, StoredResult};

/// Rows in one `INSERT` statement.
const ROWS_PER_INSERT: u64 = 500;

/// How to write rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CopyFormat {
    /// Values with tabs between them, for spreadsheets. A single value is copied
    /// as it is.
    Tabs,
    /// CSV with a line of names.
    Csv,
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
}

impl Selection {
    /// Everything that a result holds now.
    pub fn all(result: &StoredResult) -> Self {
        let all = 0..result.len();
        Self { rows: vec![all], columns: (0..result.columns().len()).collect() }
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
    rows: Rows,
    selection: Selection,
}

impl<'a> Writer<'a> {
    /// Writes what the result holds now, whatever happens to it later.
    pub fn new(result: &'a StoredResult, mut selection: Selection) -> Self {
        let columns = result.columns();
        selection.columns.retain(|ix| *ix < columns.len());
        Self { columns, rows: result.snapshot(), selection }
    }

    /// Writes the rows, and says how many. `stopped` is asked now and then.
    pub fn write(
        &self,
        format: CopyFormat,
        language: &dyn Language,
        out: &mut dyn Write,
        stopped: &dyn Fn() -> bool,
    ) -> io::Result<u64> {
        match format {
            CopyFormat::Tabs if self.is_single() => {
                let position = self.selection.positions(self.rows.total).next();
                let column = self.selection.columns.first().copied();
                if let (Some(position), Some(column)) = (position, column) {
                    let text = self.text(position, column);
                    out.write_all(text.as_deref().unwrap_or("NULL").as_bytes())?;
                }
                Ok(1)
            }
            CopyFormat::Tabs => self.separated(b'\t', false, out, stopped),
            CopyFormat::Csv => self.separated(b',', true, out, stopped),
            CopyFormat::Insert => self.inserts(language, out, stopped),
        }
    }

    fn is_single(&self) -> bool {
        self.selection.columns.len() == 1
            && self.selection.positions(self.rows.total).take(2).count() == 1
    }

    /// A value as text, with bytes as hex. `None` for `NULL`.
    fn text(&self, position: u64, column: usize) -> Option<std::borrow::Cow<'_, str>> {
        let bytes = self.rows.shown(position, column)?;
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
        for position in self.selection.positions(self.rows.total) {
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

    fn inserts(
        &self,
        language: &dyn Language,
        out: &mut dyn Write,
        stopped: &dyn Fn() -> bool,
    ) -> io::Result<u64> {
        let columns = &self.selection.columns;
        let table = table_of(self.columns, columns);
        let table = language.quote_name(table.as_deref().unwrap_or("table_name"));
        let names: Vec<_> =
            columns.iter().map(|ix| language.quote_name(&self.columns[*ix].name)).collect();
        let start = format!("INSERT INTO {table} ({}) VALUES\n", names.join(", "));
        let mut count = 0;
        for position in self.selection.positions(self.rows.total) {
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
        let Some(bytes) = self.rows.shown(position, column) else { return "NULL".into() };
        let kind = self.columns[column].kind;
        match std::str::from_utf8(bytes) {
            Ok(text) if kind != ValueKind::Binary => match kind {
                ValueKind::Integer | ValueKind::Decimal | ValueKind::Float => text.into(),
                _ => language.quote_text(text),
            },
            _ => language.quote_bytes(bytes),
        }
    }
}

/// Writes rows to a file, which appears only once it is complete. Says how many
/// rows it has. Fails with `Interrupted` if it was stopped.
pub(crate) fn export(
    result: &StoredResult,
    selection: Selection,
    format: CopyFormat,
    language: &dyn Language,
    path: &Path,
    stopped: &dyn Fn() -> bool,
) -> io::Result<u64> {
    let writer = Writer::new(result, selection);
    let mut count = 0;
    raptor_store::export(path, |out| {
        count = writer.write(format, language, out, stopped)?;
        Ok(())
    })?;
    Ok(count)
}

/// Ends the work now and then if nobody wants it any more.
fn check(count: u64, stopped: &dyn Fn() -> bool) -> io::Result<()> {
    if count.is_multiple_of(1000) && stopped() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok(())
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
