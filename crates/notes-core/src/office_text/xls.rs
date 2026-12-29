use std::io::{Cursor, Read, Write};
use std::ops::Range;

use cfb::CompoundFile;

use super::sheet::MAX_SHEET_TEXT;
use super::{OfficeError, OfficeResult};

const MAX_CONTINUED: usize = 20_000;
const MAX_REPEATED_TEXT: usize = 4 * MAX_SHEET_TEXT;
const LONGEST_STRING: usize = 0xffff;
const FORMULA_LENGTH: Range<usize> = 20..22;
const STRING_INDEX: Range<usize> = 6..10;
const SHEET_START: Range<usize> = 0..4;
const SHEET_KIND: Range<usize> = 5..6;
const WORKSHEET: u8 = 0;
const LABEL_LENGTH: Range<usize> = 6..8;
const RESULT_LENGTH: Range<usize> = 0..2;

const END: u16 = 0x000a;
const START: u16 = 0x0809;
const CONTINUED: u16 = 0x003c;
const SHEET_AT: u16 = 0x0085;
const STRINGS: u16 = 0x00fc;
const STRING_CELL: u16 = 0x00fd;
const LABEL: u16 = 0x0204;
const RICH_LABEL: u16 = 0x00d6;
const FORMULA: u16 = 0x0006;
const FORMULA_RESULT: u16 = 0x0207;
const DEFINED_NAME: u16 = 0x0018;
const OTHER_SHEETS: u16 = 0x0017;
const SHARED_FORMULA: u16 = 0x04bc;
const ARRAY_FORMULA: u16 = 0x0221;
const NOT_READ: u16 = 0x005c;

struct Records(Vec<u8>);

struct Record {
    at: usize,
    kind: u16,
    data: Range<usize>,
}

impl Records {
    fn u16(&self, at: usize) -> Option<u16> {
        Some(u16::from_le_bytes(self.0.get(at..at + 2)?.try_into().ok()?))
    }

    fn u32(&self, at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.0.get(at..at + 4)?.try_into().ok()?))
    }

    fn at(&self, at: usize) -> Option<Record> {
        let data = at + 4..at + 4 + usize::from(self.u16(at + 2)?);
        (data.end <= self.0.len()).then_some(Record { at, kind: self.u16(at)?, data })
    }

    fn skip(&mut self, record: &Record) {
        self.0[record.at..record.at + 2].copy_from_slice(&NOT_READ.to_le_bytes());
    }

    fn within(&self, record: &Record, field: &Range<usize>) -> Option<usize> {
        (field.end <= record.data.len()).then_some(record.data.start + field.start)
    }

    fn hold_length(&mut self, record: &Record, field: &Range<usize>) {
        let Some(at) = self.within(record, field) else { return };
        let held = u16::try_from(record.data.len() - field.end).unwrap_or(u16::MAX);
        if self.u16(at).is_some_and(|told| told > held) {
            self.0[at..at + field.len()].copy_from_slice(&held.to_le_bytes());
        }
    }

    fn continued(&self, record: &Record) -> Vec<&[u8]> {
        let mut parts = vec![&self.0[record.data.clone()]];
        let mut at = record.data.end;
        while let Some(next) = self.at(at).filter(|r| r.kind == CONTINUED) {
            at = next.data.end;
            parts.push(&self.0[next.data]);
        }
        parts
    }
}

struct Strings<'a> {
    now: &'a [u8],
    later: std::vec::IntoIter<&'a [u8]>,
}

impl<'a> Strings<'a> {
    fn next_part(&mut self) -> Option<()> {
        self.now = self.later.next()?;
        Some(())
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.now.split_at_checked(count)?;
        self.now = rest;
        Some(taken)
    }

    fn skip(&mut self, mut count: usize) -> Option<()> {
        while count > 0 {
            if self.now.is_empty() {
                self.next_part()?;
            }
            count -= self.take(count.min(self.now.len()))?.len();
        }
        Some(())
    }

    fn length(&mut self) -> Option<usize> {
        if self.now.is_empty() {
            self.next_part()?;
        }
        let head = self.take(3)?;
        let length = usize::from(u16::from_le_bytes([head[0], head[1]]));
        let (is_rich, is_extended) = (head[2] & 8 != 0, head[2] & 4 != 0);
        let runs = if is_rich { usize::from(u16::from_le_bytes(self.take(2)?.try_into().ok()?)) } else { 0 };
        let extra = if is_extended { u32::from_le_bytes(self.take(4)?.try_into().ok()?) as usize } else { 0 };
        let mut width = 1 + usize::from(head[2] & 1);
        let mut left = length;
        loop {
            let here = left.min(self.now.len() / width);
            self.take(here * width)?;
            left -= here;
            if left == 0 {
                break;
            }
            self.next_part()?;
            width = 1 + usize::from(self.take(1)?[0] & 1);
        }
        self.skip(runs * 4)?;
        self.skip(extra)?;
        Some(length)
    }
}

fn string_lengths(parts: Vec<&[u8]>) -> Vec<usize> {
    let mut later = parts.into_iter();
    let now = later.next().and_then(|first| first.get(8..)).unwrap_or_default();
    let mut strings = Strings { now, later };
    std::iter::from_fn(|| strings.length()).collect()
}

struct Contents {
    sheets: Vec<usize>,
    strings: Vec<usize>,
    end: usize,
}

fn read_contents(records: &mut Records) -> OfficeResult<Contents> {
    let mut contents = Contents { sheets: Vec::new(), strings: Vec::new(), end: 0 };
    let mut continued = 0;
    let mut at = 0;
    while let Some(record) = records.at(at).filter(|r| r.kind != END) {
        at = record.data.end;
        match record.kind {
            CONTINUED => continued += 1,
            SHEET_AT => match records.within(&record, &SHEET_KIND).map(|at| records.0[at]) {
                Some(WORKSHEET) => contents.sheets.extend(records.within(&record, &SHEET_START).and_then(|at| records.u32(at)).map(|at| at as usize)),
                _ => records.skip(&record),
            },
            STRINGS => contents.strings = string_lengths(records.continued(&record)),
            DEFINED_NAME | OTHER_SHEETS => records.skip(&record),
            _ => {}
        }
        if continued > MAX_CONTINUED {
            return Err(OfficeError::damaged(()));
        }
    }
    contents.end = at;
    Ok(contents)
}

fn trim_sheet(records: &mut Records, sheet: Range<usize>, strings: &[usize], text_left: &mut usize) -> bool {
    let mut at = sheet.start;
    let mut open = 0_usize;
    while at < sheet.end
        && let Some(record) = records.at(at)
    {
        at = record.data.end;
        match record.kind {
            START => open += 1,
            END if open <= 1 => return at <= sheet.end,
            END => open -= 1,
            _ if open > 1 => {}
            STRING_CELL => {
                let index = records.within(&record, &STRING_INDEX).and_then(|at| records.u32(at)).unwrap_or_default();
                match text_left.checked_sub(strings.get(index as usize).copied().unwrap_or(LONGEST_STRING)) {
                    Some(left) => *text_left = left,
                    None => records.skip(&record),
                }
            }
            LABEL | RICH_LABEL => records.hold_length(&record, &LABEL_LENGTH),
            FORMULA_RESULT => records.hold_length(&record, &RESULT_LENGTH),
            FORMULA => {
                if let Some(at) = records.within(&record, &FORMULA_LENGTH) {
                    records.0[at..at + FORMULA_LENGTH.len()].fill(0);
                }
            }
            SHARED_FORMULA | ARRAY_FORMULA => records.skip(&record),
            _ => {}
        }
    }
    sheet.end == records.0.len()
}

pub fn without_repeats(bytes: &[u8]) -> OfficeResult<Vec<u8>> {
    let mut file = CompoundFile::open(Cursor::new(bytes)).map_err(OfficeError::damaged)?;
    let mut records = Records(Vec::new());
    let mut stream = file.open_stream("Workbook").or_else(|_| file.open_stream("Book")).map_err(OfficeError::damaged)?;
    stream.read_to_end(&mut records.0).map_err(OfficeError::damaged)?;
    let Contents { mut sheets, strings, end } = read_contents(&mut records)?;
    sheets.sort_unstable();
    let mut text_left = MAX_REPEATED_TEXT;
    let mut earlier = end;
    for (i, from) in sheets.iter().enumerate() {
        let to = sheets.get(i + 1).copied().unwrap_or(records.0.len());
        if *from < earlier || *from >= to || !trim_sheet(&mut records, *from..to, &strings, &mut text_left) {
            return Err(OfficeError::damaged(()));
        }
        earlier = to;
    }
    let mut trimmed = CompoundFile::create(Cursor::new(Vec::new())).map_err(OfficeError::damaged)?;
    trimmed.create_stream("Workbook").and_then(|mut stream| stream.write_all(&records.0)).map_err(OfficeError::damaged)?;
    Ok(trimmed.into_inner().into_inner())
}
