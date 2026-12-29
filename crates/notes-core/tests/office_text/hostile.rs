use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use std::time::{Duration, Instant};

use notes_core::office_text::{Format, MAX_SHEET_TEXT, OfficeError, text_of, text_within};

use crate::office::{self, WORD, ods, paragraph, workbook_parts, xlsx, zipped};
use crate::{damaged, refused};

const SOON: Duration = Duration::from_secs(20);
const STACK: usize = 2 * 1024 * 1024;

fn soon<T>(work: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let done = work();
    assert!(started.elapsed() < SOON, "it took {:?}", started.elapsed());
    done
}

fn record(kind: u16, data: &[u8]) -> Vec<u8> {
    let length = u16::try_from(data.len()).expect("a record is short");
    [&kind.to_le_bytes()[..], &length.to_le_bytes(), data].concat()
}

fn units(all: &[u16]) -> Vec<u8> {
    all.iter().flat_map(|n| n.to_le_bytes()).collect()
}

fn opening(kind: u16) -> Vec<u8> {
    record(0x809, &units(&[0x600, kind, 0x0dbb, 0x07cc, 0, 0, 6, 0]))
}

fn closing() -> Vec<u8> {
    record(0x0a, &[])
}

fn strings(all: &[&str]) -> Vec<u8> {
    const MOST: usize = 8000;
    let mut parts = vec![vec![0_u8; 8]];
    for text in all {
        parts.last_mut().expect("a part").extend([&u16::try_from(text.len()).expect("a length").to_le_bytes()[..], &[0]].concat());
        for (i, some) in text.as_bytes().chunks(MOST).enumerate() {
            if i > 0 {
                parts.push(vec![0]);
            }
            parts.last_mut().expect("a part").extend(some);
        }
    }
    parts.iter().enumerate().flat_map(|(i, part)| record(if i == 0 { 0xfc } else { 0x3c }, part)).collect()
}

fn shared(row: u16, column: u16, index: u16) -> Vec<u8> {
    record(0xfd, &units(&[row, column, 0, index, 0]))
}

fn old_workbook(table: &[u8], sheets: &[Vec<u8>], offsets: impl Fn(usize, &[usize]) -> usize) -> Vec<u8> {
    let head = |offsets: &[usize]| {
        let names = offsets.iter().enumerate().map(|(i, at)| {
            let name = format!("S{i:04}");
            record(0x85, &[&u32::try_from(*at).expect("an offset").to_le_bytes()[..], &[0, 0, 5, 0], name.as_bytes()].concat())
        });
        [opening(5), record(0xe0, &[0; 20]), names.collect::<Vec<_>>().concat(), table.to_vec(), closing()].concat()
    };
    let start = head(&vec![0; sheets.len()]).len();
    let real: Vec<usize> = sheets
        .iter()
        .scan(start, |at, sheet| {
            let here = *at;
            *at += sheet.len();
            Some(here)
        })
        .collect();
    let told: Vec<usize> = (0..sheets.len()).map(|i| offsets(i, &real)).collect();
    let stream = [head(&told), sheets.concat()].concat();
    let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).expect("a compound file");
    file.create_stream("Workbook").expect("a stream").write_all(&stream).expect("the stream is written");
    file.into_inner().into_inner()
}

fn old_sheet(cells: Vec<Vec<u8>>) -> Vec<u8> {
    [opening(0x10), cells.concat(), closing()].concat()
}

#[test]
fn a_spreadsheet_with_no_sheet_in_it_is_refused_not_read_as_no_text() {
    for content in ["", "<a/>", &office::spreadsheet("")] {
        assert_eq!(refused(Format::Ods, &zipped([("content.xml", content.as_bytes())])), damaged(), "{content}");
    }
    assert_eq!(refused(Format::Xlsx, &office::without_its_workbook()), damaged());
    let mut parts = workbook_parts("");
    parts[1].1 = parts[1].1.replace(r#"<sheet name="Budget" sheetId="1" r:id="r1"/>"#, "");
    assert_eq!(refused(Format::Xlsx, &zipped(parts.iter().map(|(name, text)| (*name, text.as_bytes())))), damaged());
    assert_eq!(refused(Format::Xls, &old_workbook(&[], &[], |_, _| 0)), damaged());
}

fn deleted_paragraphs(levels: usize) -> Vec<u8> {
    let mut nested = String::new();
    for level in 1..=levels {
        nested = format!(r#"<w:p><w:pPr><w:rPr><w:del/></w:rPr></w:pPr>{nested}</w:p>{}<w:p/>{}"#, "<w:smartTag>".repeat(level), "</w:smartTag>".repeat(level));
    }
    let xml = format!(r#"<w:document xmlns:w="{WORD}"><w:body>{nested}</w:body></w:document>"#);
    zipped([("word/document.xml", xml.as_bytes())])
}

#[test]
fn deleted_paragraphs_that_pile_up_their_levels_are_refused_before_the_stack_runs_out() {
    let read = |file: Vec<u8>| std::thread::Builder::new().stack_size(STACK).spawn(move || text_of(Format::Word, &file)).expect("a thread").join().expect("the reader never stops");
    assert_eq!(read(deleted_paragraphs(200)), Err(OfficeError { code: "EZIP", message: "This document nests its parts too deeply for Notes to read its text.".into() }));
    let one = format!("<w:p><w:pPr><w:rPr><w:del/></w:rPr></w:pPr><w:r><w:t>kept </w:t></w:r></w:p>{}", paragraph("together"));
    assert_eq!(read(office::docx(&one)), Ok("kept together\n\n".to_owned()));
}

#[test]
fn cells_on_a_long_diagonal_take_no_more_room_than_the_text_allows() {
    let mut rows = String::new();
    for row in 1..=300_000_u32 {
        let mut column = String::new();
        let mut left = (row - 1) % 16_384 + 1;
        while left > 0 {
            column.insert(0, char::from(b'A' + u8::try_from((left - 1) % 26).expect("a letter")));
            left = (left - 1) / 26;
        }
        write!(rows, "<row r=\"{row}\"><c r=\"{column}{row}\"><v>1</v></c></row>").expect("a row");
    }
    let text = soon(|| text_of(Format::Xlsx, &xlsx(&rows)).expect("it reads"));
    assert_eq!(text.len(), MAX_SHEET_TEXT);
}

#[test]
fn a_long_open_document_cell_repeated_across_a_sheet_is_read_once() {
    let long = "word ".repeat(200_000);
    let table = |text: &str, rows: u32| {
        format!(
            r#"<table:table table:name="A"><table:table-row table:number-rows-repeated="{rows}"><table:table-cell table:number-columns-repeated="16384"><text:p>{text}</text:p></table:table-cell></table:table-row></table:table>"#
        )
    };
    assert_eq!(soon(|| text_of(Format::Ods, &ods(&table(&long, 1_048_576))).expect("it reads")).len(), MAX_SHEET_TEXT);
    let nothing = table("\u{feff}\u{a0}", 1_048_576).repeat(50);
    assert!(soon(|| text_of(Format::Ods, &ods(&nothing)).expect("it reads")).starts_with("## A\n\n## A"));
    let spaces = format!(
        r#"<table:table table:name="A"><table:table-row><table:table-cell><text:p>a{}b</text:p></table:table-cell></table:table-row></table:table>"#,
        r#"<text:s text:c="4000000000"/>"#.repeat(1000)
    );
    assert_eq!(soon(|| text_of(Format::Ods, &ods(&spaces)).expect("it reads")), "## A\n| a b |\n| --- |");
}

#[test]
fn a_spreadsheet_that_takes_too_long_is_left_alone() {
    let mut parts = workbook_parts("");
    let sheets: String = (0..400).map(|i| format!(r#"<sheet name="S{i}" sheetId="{i}" r:id="r1"/>"#)).collect();
    parts[1].1 = parts[1].1.replace(r#"<sheet name="Budget" sheetId="1" r:id="r1"/>"#, &sheets);
    parts[3].1 = parts[3].1.replace("<sheetData>", &format!("<sheetData>{}", " ".repeat(60_000_000)));
    let file = zipped(parts.iter().map(|(name, text)| (*name, text.as_bytes())));
    let slow = soon(|| text_within(Duration::from_millis(200), Format::Xlsx, &file));
    assert_eq!(slow, Err(OfficeError { code: "EZIP", message: "This spreadsheet takes too long to read, so Notes stopped.".into() }));
}

#[test]
fn an_old_spreadsheet_reads_its_shared_strings_and_the_results_of_its_formulas() {
    let long = "x".repeat(20_000);
    let table = strings(&["Rent", &long, "after"]);
    let formula = record(6, &[&units(&[1, 0, 0])[..], &12.5_f64.to_le_bytes(), &[0; 6], &[3, 0, 0x1e, 7, 0]].concat());
    let words = record(6, &[&units(&[1, 1, 0])[..], &[0, 0, 0, 0, 0, 0, 0xff, 0xff], &[0; 6], &[0, 0]].concat());
    let result = record(0x207, &[&[5, 0, 0][..], b"total"].concat());
    let chart = [opening(0x20), shared(0, 5, 2), closing()].concat();
    let sheet = old_sheet(vec![shared(0, 0, 0), shared(0, 1, 2), chart, formula, words, result, shared(2, 0, 1)]);
    let read = text_of(Format::Xls, &old_workbook(&table, &[sheet], |i, real| real[i])).expect("it reads");
    assert_eq!(read, format!("## S0000\n| Rent | after |\n| --- | --- |\n| 12.5 | total |\n| {long} |  |"));
}

#[test]
fn one_long_string_in_every_cell_of_an_old_spreadsheet_is_not_copied_for_each() {
    let table = strings(&[&"long ".repeat(13_000)]);
    let cells = (0..200_000_u32).map(|i| shared(u16::try_from(i / 200).expect("a row"), u16::try_from(i % 200).expect("a column"), 0)).collect();
    let file = old_workbook(&table, &[old_sheet(cells)], |i, real| real[i]);
    assert_eq!(soon(|| text_of(Format::Xls, &file).expect("it reads")).len(), MAX_SHEET_TEXT);
}

#[test]
fn old_sheets_that_share_the_same_cells_are_refused() {
    let sheets: Vec<Vec<u8>> = (0..500).map(|_| old_sheet(vec![shared(0, 0, 0)])).collect();
    let table = strings(&["Rent"]);
    assert!(text_of(Format::Xls, &old_workbook(&table, &sheets, |i, real| real[i])).expect("it reads").ends_with("## S0499\n| Rent |\n| --- |"));
    assert_eq!(refused(Format::Xls, &old_workbook(&table, &sheets, |_, real| real[0])), damaged(), "every sheet is the first one");
    assert_eq!(refused(Format::Xls, &old_workbook(&table, &sheets, |i, real| if i == 1 { real[0] + 20 } else { real[i] })), damaged(), "one starts inside another");
    assert_eq!(refused(Format::Xls, &old_workbook(&table, &sheets, |i, real| if i == 0 { 0 } else { real[i] })), damaged(), "one starts at the workbook itself");
}

#[test]
fn an_old_spreadsheet_cut_into_countless_pieces_is_refused() {
    let table = [strings(&["Rent"]), record(0x3c, &[]).repeat(30_000)].concat();
    assert_eq!(refused(Format::Xls, &old_workbook(&table, &[old_sheet(vec![shared(0, 0, 0)])], |i, real| real[i])), damaged());
}

#[test]
fn forty_thousand_old_sheets_on_the_same_records_are_refused_at_once() {
    let padding = record(1, &[]).repeat(400_000);
    let sheet = old_sheet(vec![padding, shared(0, 0, 0)]);
    let start = opening(0x10).len();
    for apart in [0, 4] {
        let told = |i: usize, real: &[usize]| if i == 0 { real[0] } else { real[0] + start + i * apart };
        let file = old_workbook(&[], &std::iter::once(sheet.clone()).chain((1..40_000).map(|_| Vec::new())).collect::<Vec<_>>(), told);
        assert_eq!(soon(|| refused(Format::Xls, &file)), damaged(), "{apart} bytes apart");
    }
}

#[test]
fn a_cell_that_claims_more_letters_than_it_has_takes_no_room_for_them() {
    let told_long = |kind: u16, before: &[u16], text: &[u8]| record(kind, &[&units(before)[..], &[0xff, 0xff, 0], text].concat());
    for (kind, before) in [(0x204, &[0, 0, 0][..]), (0xd6, &[0, 0, 0]), (0x207, &[])] {
        let cells = [vec![told_long(kind, before, b"Rent")], vec![told_long(kind, before, b""); 600_000], vec![told_long(kind, before, b"last")]].concat();
        let file = old_workbook(&[], &[old_sheet(cells)], |i, real| real[i]);
        assert_eq!(soon(|| text_of(Format::Xls, &file).expect("it reads")), "## S0000\n| last |\n| --- |", "{kind:#x}");
    }
}

#[test]
fn a_part_of_an_old_workbook_that_is_not_a_worksheet_does_not_keep_the_others_away() {
    let mut file = old_workbook(&strings(&["Rent"]), &[old_sheet(vec![shared(0, 0, 0)]), old_sheet(Vec::new())], |i, real| if i == 1 { 0 } else { real[i] });
    let macros = [&[0, 0, 0, 0, 0, 0, 5, 0][..], b"S0001"].concat();
    let at = file.windows(macros.len()).position(|w| w == macros).expect("the second sheet");
    file[at + 5] = 6;
    assert_eq!(text_of(Format::Xls, &file).expect("it reads"), "## S0000\n| Rent |\n| --- |");
}
