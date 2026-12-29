use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use super::package::Package;
use super::sheet::{Table, Workbook};
use super::xml::reference;
use super::{HAS_A_PASSWORD, OfficeError, OfficeResult};

const MAX_ROWS: u32 = 1_048_576;
const MAX_COLUMNS: u32 = 16_384;
const NO_CONTENT: &str = "This is not a valid document (no content).";

#[derive(Default)]
struct Cell {
    repeat: u32,
    value: Option<String>,
    paragraphs: Vec<String>,
}

impl Cell {
    fn text(self) -> String {
        let shown = self.paragraphs.join(" ");
        if shown.trim().is_empty() { self.value.unwrap_or_default() } else { shown }
    }
}

#[derive(Default)]
struct Row {
    repeat: u32,
    cells: Vec<(u32, u32, String)>,
    next: u32,
}

struct OpenTable {
    name: String,
    table: Table,
    next: u32,
}

#[derive(Default)]
struct Sheets {
    workbook: Workbook,
    table: Option<OpenTable>,
    row: Option<Row>,
    cell: Option<Cell>,
    in_paragraph: usize,
    skipping: usize,
}

fn attr(start: &BytesStart<'_>, local: &str) -> OfficeResult<Option<String>> {
    let mut attributes = start.attributes();
    attributes.with_checks(false);
    for a in attributes {
        let a = a.map_err(OfficeError::damaged)?;
        if a.key.local_name().as_ref() == local {
            return a.normalized_value(XmlVersion::Implicit1_0).map(|v| Some(v.into_owned())).map_err(OfficeError::damaged);
        }
    }
    Ok(None)
}

fn repeats(start: &BytesStart<'_>, local: &str) -> OfficeResult<u32> {
    Ok(attr(start, local)?.and_then(|n| n.parse().ok()).unwrap_or(1).max(1))
}

fn value_of(start: &BytesStart<'_>) -> OfficeResult<Option<String>> {
    for local in ["string-value", "date-value", "time-value", "boolean-value", "value"] {
        if let Some(value) = attr(start, local)? {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

fn is_left_out(local: &str) -> bool {
    matches!(local, "annotation" | "tracked-changes")
}

impl Sheets {
    fn open(&mut self, start: &BytesStart<'_>) -> OfficeResult<()> {
        let name = start.local_name();
        let local = name.as_ref();
        if self.skipping > 0 || is_left_out(local) {
            self.skipping += 1;
            return Ok(());
        }
        match local {
            "table" if self.table.is_none() => self.table = Some(OpenTable { name: attr(start, "name")?.unwrap_or_default(), table: Table::default(), next: 0 }),
            "table-row" if self.table.is_some() && self.row.is_none() => self.row = Some(Row { repeat: repeats(start, "number-rows-repeated")?, ..Row::default() }),
            "table-cell" | "covered-table-cell" if self.row.is_some() && self.cell.is_none() => {
                self.cell = Some(Cell { repeat: repeats(start, "number-columns-repeated")?, value: value_of(start)?, paragraphs: Vec::new() });
            }
            "p" => {
                if let Some(cell) = &mut self.cell {
                    self.in_paragraph += 1;
                    cell.paragraphs.push(String::new());
                }
            }
            "s" | "tab" | "line-break" => self.text(" "),
            _ => {}
        }
        Ok(())
    }

    fn text(&mut self, text: &str) {
        if self.skipping == 0
            && self.in_paragraph > 0
            && let Some(paragraph) = self.cell.as_mut().and_then(|c| c.paragraphs.last_mut())
        {
            paragraph.push_str(text);
        }
    }

    fn close(&mut self, local: &str) {
        if self.skipping > 0 {
            self.skipping -= 1;
            return;
        }
        match local {
            "p" => self.in_paragraph = self.in_paragraph.saturating_sub(1),
            "table-cell" | "covered-table-cell" => {
                self.in_paragraph = 0;
                if let (Some(cell), Some(row)) = (self.cell.take(), &mut self.row) {
                    let (from, repeat) = (row.next, cell.repeat);
                    row.next = row.next.saturating_add(repeat);
                    let text = cell.text();
                    if !text.trim().is_empty() {
                        row.cells.push((from, repeat, text));
                    }
                }
            }
            "table-row" => {
                if let (Some(row), Some(open)) = (self.row.take(), &mut self.table) {
                    let from = open.next;
                    open.next = open.next.saturating_add(row.repeat);
                    if !row.cells.is_empty() {
                        for at in from..open.next.min(MAX_ROWS) {
                            for (column, repeat, text) in &row.cells {
                                for column in *column..column.saturating_add(*repeat).min(MAX_COLUMNS) {
                                    self.workbook.put(&mut open.table, (at, column), text);
                                }
                            }
                            if self.workbook.is_full() {
                                break;
                            }
                        }
                    }
                }
            }
            "table" if self.row.is_none() => {
                if let Some(open) = self.table.take() {
                    self.workbook.add(&open.name, open.table);
                }
            }
            _ => {}
        }
    }
}

fn needs_a_password(package: &mut Package<'_>) -> OfficeResult<bool> {
    let Some(manifest) = package.read("META-INF/manifest.xml")? else { return Ok(false) };
    Ok(manifest.contains(":encryption-data"))
}

pub fn text(bytes: &[u8]) -> OfficeResult<String> {
    let mut package = Package::open(bytes)?;
    if needs_a_password(&mut package)? {
        return Err(OfficeError::zip(HAS_A_PASSWORD));
    }
    let content = package.read("content.xml")?.ok_or_else(|| OfficeError::zip(NO_CONTENT))?;
    let mut reader = Reader::from_str(&content);
    reader.config_mut().expand_empty_elements = true;
    let mut sheets = Sheets::default();
    let mut depth = 0_usize;
    while !sheets.workbook.is_full() {
        match reader.read_event().map_err(OfficeError::damaged)? {
            Event::Start(start) => {
                depth += 1;
                sheets.open(&start)?;
            }
            Event::End(end) => {
                depth -= 1;
                sheets.close(end.local_name().as_ref());
            }
            Event::Text(t) => sheets.text(&t.into_inner()),
            Event::CData(t) => sheets.text(&t.into_inner()),
            Event::GeneralRef(entity) => sheets.text(&reference(&entity)?),
            Event::Eof if depth == 0 => break,
            Event::Eof => return Err(OfficeError::damaged("it ends too early")),
            Event::Empty(_) | Event::Comment(_) | Event::Decl(_) | Event::PI(_) | Event::DocType(_) => {}
        }
    }
    if let Some(open) = sheets.table.take() {
        sheets.workbook.add(&open.name, open.table);
    }
    Ok(sheets.workbook.finish())
}
