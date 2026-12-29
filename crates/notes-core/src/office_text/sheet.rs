use std::collections::BTreeMap;
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};

use calamine::{Data, DataRef, ExcelDateTime, Reader, SheetType, Xls, XlsError, XlsOptions, Xlsx, XlsxError};
use serde_json::json;

use super::package::Package;
use super::xls;
use super::{HAS_A_PASSWORD, OfficeError, OfficeResult};
use crate::{js, value};

pub const MAX_SHEET_TEXT: usize = 1024 * 1024;

const MAX_XLS_CELLS: usize = 5_000_000;
const TOO_SLOW: &str = "This spreadsheet takes too long to read, so Notes stopped.";
const CELL_MARKS: usize = 3;
const MOST_BYTES_PER_UNIT: usize = 3;
const DAY_SECONDS: f64 = 86_400.0;
const READER_STOPPED: &str = "Notes could not read the text of this spreadsheet.";

#[derive(Default)]
pub struct Table {
    cells: BTreeMap<(u32, u32), String>,
}

pub struct Workbook {
    text: String,
    left: usize,
}

impl Default for Workbook {
    fn default() -> Self {
        Self { text: String::new(), left: MAX_SHEET_TEXT }
    }
}

impl Workbook {
    pub fn is_full(&self) -> bool {
        self.left == 0 || !self.has_room()
    }

    fn has_room(&self) -> bool {
        self.text.len() <= MAX_SHEET_TEXT * MOST_BYTES_PER_UNIT
    }

    pub fn put(&mut self, table: &mut Table, at: (u32, u32), text: String) {
        if !text.is_empty() && !self.is_full() {
            self.left = self.left.saturating_sub(js::len16(&text) + CELL_MARKS);
            table.cells.insert(at, text);
        }
    }

    pub fn add(&mut self, name: &str, table: Table) {
        if !self.text.is_empty() {
            self.text.push_str("\n\n");
        }
        self.text.push_str("## ");
        self.text.push_str(name);
        let mut columns: Vec<u32> = table.cells.keys().map(|(_, column)| *column).collect();
        columns.sort_unstable();
        columns.dedup();
        let mut row_at = None;
        let mut filled = columns.len();
        let mut rows = 0;
        for ((row, column), text) in table.cells {
            if row_at != Some(row) {
                self.end_row(rows, filled, columns.len());
                if !self.has_room() {
                    return;
                }
                row_at = Some(row);
                rows += 1;
                filled = 0;
                self.text.push_str("\n|");
            }
            while filled < columns.len() && columns[filled] < column {
                self.text.push_str("  |");
                filled += 1;
            }
            self.text.push(' ');
            self.text.push_str(&text);
            self.text.push_str(" |");
            filled += 1;
        }
        self.end_row(rows, filled, columns.len());
    }

    fn end_row(&mut self, rows: usize, filled: usize, columns: usize) {
        for _ in filled..columns {
            self.text.push_str("  |");
        }
        if rows == 1 {
            self.text.push_str("\n|");
            for _ in 0..columns {
                self.text.push_str(" --- |");
            }
        }
    }

    pub fn finish(self) -> OfficeResult<String> {
        if self.text.is_empty() { Err(OfficeError::damaged(())) } else { Ok(js::prefix16(&self.text, MAX_SHEET_TEXT).to_owned()) }
    }
}

pub fn one_line(text: &str) -> String {
    js::words(text).collect::<Vec<_>>().join(" ")
}

fn number(n: f64) -> String {
    value::text(&json!(n))
}

fn clock(seconds: f64) -> String {
    let seconds = seconds.round() as u64;
    format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

fn date(at: &ExcelDateTime) -> String {
    let serial = at.as_f64();
    if serial < 0.0 {
        return number(serial);
    }
    if at.is_duration() || serial < 1.0 {
        return clock(serial * DAY_SECONDS);
    }
    let (year, month, day, hour, minute, second, _) = at.to_ymd_hms_milli();
    let day = format!("{year:04}-{month:02}-{day:02}");
    if (hour, minute, second) == (0, 0, 0) { day } else { format!("{day} {hour:02}:{minute:02}:{second:02}") }
}

fn cell_text(cell: &DataRef<'_>) -> String {
    match cell {
        DataRef::Empty => String::new(),
        DataRef::Int(n) => n.to_string(),
        DataRef::Float(n) => number(*n),
        DataRef::String(s) | DataRef::DateTimeIso(s) | DataRef::DurationIso(s) => s.clone(),
        DataRef::SharedString(s) => (*s).to_owned(),
        DataRef::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_owned(),
        DataRef::DateTime(at) => date(at),
        DataRef::Error(err) => err.to_string(),
    }
}

fn guarded<T>(read: impl FnOnce() -> OfficeResult<T>) -> OfficeResult<T> {
    catch_unwind(AssertUnwindSafe(read)).unwrap_or_else(|_| Err(OfficeError::zip(READER_STOPPED)))
}

fn xlsx_error(err: XlsxError) -> OfficeError {
    match err {
        XlsxError::Password => OfficeError::zip(HAS_A_PASSWORD),
        err => OfficeError::damaged(err),
    }
}

fn xls_error(err: XlsError) -> OfficeError {
    match err {
        XlsError::Password => OfficeError::zip(HAS_A_PASSWORD),
        err => OfficeError::damaged(err),
    }
}

fn worksheets<R, S: Reader<R>>(book: &S) -> Vec<String>
where
    R: std::io::Read + std::io::Seek,
{
    book.sheets_metadata().iter().filter(|s| s.typ == SheetType::WorkSheet).map(|s| s.name.clone()).collect()
}

pub fn xlsx_text(bytes: &[u8], is_late: &dyn Fn() -> bool) -> OfficeResult<String> {
    Package::open(bytes)?.check_xml_parts()?;
    guarded(|| {
        let mut book = Xlsx::new(Cursor::new(bytes)).map_err(xlsx_error)?;
        let mut workbook = Workbook::default();
        for name in worksheets(&book) {
            if is_late() {
                return Err(OfficeError::zip(TOO_SLOW));
            }
            let mut table = Table::default();
            let mut cells = match book.worksheet_cells_reader(&name) {
                Ok(cells) => cells,
                Err(XlsxError::NotAWorksheet(_)) => continue,
                Err(err) => return Err(xlsx_error(err)),
            };
            while !workbook.is_full()
                && let Some(cell) = cells.next_cell().map_err(xlsx_error)?
            {
                if is_late() {
                    return Err(OfficeError::zip(TOO_SLOW));
                }
                workbook.put(&mut table, cell.get_position(), one_line(&cell_text(cell.get_value())));
            }
            workbook.add(&name, table);
            if workbook.is_full() {
                break;
            }
        }
        workbook.finish()
    })
}

pub fn xls_text(bytes: &[u8]) -> OfficeResult<String> {
    guarded(|| {
        let mut options = XlsOptions::default();
        options.max_cells = MAX_XLS_CELLS;
        let mut book = Xls::new_with_options(Cursor::new(xls::without_repeats(bytes)?), options).map_err(xls_error)?;
        let mut workbook = Workbook::default();
        for name in worksheets(&book) {
            let range = book.worksheet_range(&name).map_err(xls_error)?;
            let (top, left) = range.start().unwrap_or_default();
            let mut table = Table::default();
            for (row, column, cell) in range.used_cells() {
                workbook.put(&mut table, (top + row as u32, left + column as u32), one_line(&cell_text(&as_ref(cell))));
            }
            workbook.add(&name, table);
            if workbook.is_full() {
                break;
            }
        }
        workbook.finish()
    })
}

fn as_ref(cell: &Data) -> DataRef<'_> {
    match cell {
        Data::Int(n) => DataRef::Int(*n),
        Data::Float(n) => DataRef::Float(*n),
        Data::String(s) => DataRef::SharedString(s),
        Data::Bool(b) => DataRef::Bool(*b),
        Data::DateTime(at) => DataRef::DateTime(*at),
        Data::DateTimeIso(s) => DataRef::DateTimeIso(s.clone()),
        Data::DurationIso(s) => DataRef::DurationIso(s.clone()),
        Data::Error(err) => DataRef::Error(err.clone()),
        Data::Empty => DataRef::Empty,
    }
}
