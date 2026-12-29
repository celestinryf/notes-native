use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use std::sync::OnceLock;

use notes_core::files::FileKind;
use notes_core::office_text::{Format, MAX_SHEET_TEXT, OfficeError, text_of};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

#[path = "office_text/hostile.rs"]
mod hostile;
#[path = "office_text/markdown.rs"]
mod markdown;
#[path = "support/office.rs"]
mod office;
#[path = "office_text/parity.rs"]
mod parity;
use office::{cell, document, docx, ods, paragraph, spreadsheet, workbook_parts, xlsx, zipped};

const FORMATS: [Format; 4] = [Format::Word, Format::Xlsx, Format::Xls, Format::Ods];
const ZIPPED: [Format; 3] = [Format::Word, Format::Xlsx, Format::Ods];
const COMPOUND_FILE: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
const PASSWORD: &str = "This document has a password, so Notes cannot read its text.";
const READER_STOPPED: &str = "Notes could not read the text of this spreadsheet.";
const MB: usize = 1024 * 1024;

fn word(body: &str) -> String {
    text_of(Format::Word, &docx(body)).expect("the document reads")
}

fn sheet(rows: &str) -> String {
    text_of(Format::Xlsx, &xlsx(rows)).expect("the workbook reads")
}

fn open_sheet(tables: &str) -> String {
    text_of(Format::Ods, &ods(tables)).expect("the workbook reads")
}

fn refused(format: Format, bytes: &[u8]) -> OfficeError {
    match text_of(format, bytes) {
        Ok(text) => panic!("{format:?} was read as {:?}", text.chars().take(80).collect::<String>()),
        Err(err) => err,
    }
}

fn damaged() -> OfficeError {
    OfficeError { code: "EZIP", message: "This file is damaged or is not a real Office document.".into() }
}

fn xls() -> Vec<u8> {
    parity::old_workbook(&parity::fixture()["xls"][1])
}

fn good(format: Format) -> &'static [u8] {
    static GOOD: OnceLock<[Vec<u8>; 4]> = OnceLock::new();
    let files = GOOD.get_or_init(|| {
        [
            docx(&format!("{}<w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>", paragraph("First &amp; last"), paragraph("In a table"))),
            xlsx(&format!("<row r=\"1\">{}{}</row>", cell("A1", "Rent"), cell("B1", "1200"))),
            xls(),
            ods(r#"<table:table table:name="Budget"><table:table-row><table:table-cell table:number-columns-repeated="2"><text:p>Rent</text:p></table:table-cell></table:table-row></table:table>"#),
        ]
    });
    &files[FORMATS.iter().position(|f| *f == format).expect("a format")]
}

fn main_part(format: Format, bytes: &[u8]) -> Vec<u8> {
    match format {
        Format::Word => zipped([("word/document.xml", bytes)]),
        Format::Ods => zipped([("content.xml", bytes)]),
        Format::Xlsx | Format::Xls => {
            let mut parts = workbook_parts("");
            parts.pop();
            zipped(parts.iter().map(|(name, text)| (*name, text.as_bytes())).chain([("xl/worksheets/sheet1.xml", bytes)]))
        }
    }
}

#[test]
fn only_the_file_types_notes_reads_have_a_format() {
    for ext in ["docx", "docm", "dotx", "dotm"] {
        assert_eq!(Format::of(FileKind::Docx, ext), Some(Format::Word), "{ext}");
    }
    assert_eq!(["xlsx", "xlsm", "xls", "ods"].map(|ext| Format::of(FileKind::Sheet, ext)), [Some(Format::Xlsx), Some(Format::Xlsx), Some(Format::Xls), Some(Format::Ods)]);
    for ext in ["doc", "rtf", "odt"] {
        assert_eq!(Format::of(FileKind::Docx, ext), None, "{ext}");
    }
    for ext in ["xlsb", "csv"] {
        assert_eq!(Format::of(FileKind::Sheet, ext), None, "{ext}");
    }
    assert_eq!(Format::of(FileKind::Text, "docx"), None);
}

#[test]
fn an_empty_file_is_refused_not_read_as_no_text() {
    for format in FORMATS {
        assert_eq!(refused(format, b""), damaged(), "{format:?}");
    }
}

#[test]
fn half_a_file_is_refused() {
    for format in FORMATS {
        let whole = good(format);
        assert!(!text_of(format, whole).expect("the whole file reads").is_empty(), "{format:?}");
        assert_eq!(refused(format, &whole[..whole.len() / 2]).code, "EZIP", "{format:?}");
    }
}

#[test]
fn a_document_that_ends_in_the_middle_of_its_text_is_refused() {
    for (format, xml) in [(Format::Word, document(&paragraph("Half"))), (Format::Ods, spreadsheet("<table:table/>"))] {
        let cut = &xml[..xml.len() - 20];
        assert_eq!(refused(format, &main_part(format, cut.as_bytes())).code, "EZIP", "{format:?}");
    }
}

#[test]
fn a_file_with_a_password_says_so() {
    let mut encrypted = COMPOUND_FILE.to_vec();
    encrypted.resize(1024, 0);
    encrypted.extend("EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes));
    encrypted.resize(4096, 0);
    for format in ZIPPED {
        assert_eq!(refused(format, &encrypted), OfficeError { code: "EZIP", message: PASSWORD.into() }, "{format:?}");
    }
    let mut old = xls();
    let date_system = [0x22, 0, 2, 0, 0, 0];
    let at = old.windows(date_system.len()).position(|w| w == date_system).expect("the date system record");
    old[at..at + 6].copy_from_slice(&[0x2f, 0, 2, 0, 1, 0]);
    assert_eq!(refused(Format::Xls, &old).message, PASSWORD);
    let manifest = r#"<!DOCTYPE manifest:manifest PUBLIC "-//OpenOffice.org//DTD Manifest 1.0//EN" "Manifest.dtd"><manifest:manifest xmlns:manifest="m"><manifest:file-entry manifest:full-path="content.xml"><manifest:encryption-data/></manifest:file-entry></manifest:manifest>"#;
    let locked = zipped([("META-INF/manifest.xml", manifest.as_bytes()), ("content.xml", b"\x01\x02\x03")]);
    assert_eq!(refused(Format::Ods, &locked).message, PASSWORD);
}

fn unpacking_to_ten_gigabytes() -> Vec<u8> {
    const PART: usize = 99 * MB;
    let mut one = ZipWriter::new(Cursor::new(Vec::new()));
    one.start_file("one", SimpleFileOptions::default()).expect("a part starts");
    let zeros = vec![0; MB];
    for _ in 0..PART / MB {
        one.write_all(&zeros).expect("a part is written");
    }
    let mut one = ZipArchive::new(one.finish().expect("the part is finished")).expect("the part opens");
    let mut bomb = ZipWriter::new(Cursor::new(Vec::new()));
    let mut unpacked = 0;
    for i in 0..105 {
        bomb.raw_copy_file_rename(one.by_index(0).expect("the part"), format!("word/media/{i}.bin")).expect("a copy");
        unpacked += PART;
    }
    assert!(unpacked > 10_000 * MB);
    bomb.finish().expect("the file is finished").into_inner()
}

#[test]
fn a_zip_that_unpacks_to_ten_gigabytes_is_refused_after_a_hundred_megabytes() {
    let bomb = unpacking_to_ten_gigabytes();
    assert!(bomb.len() < 50 * MB, "{} bytes pass the limit on the file itself", bomb.len());
    for format in ZIPPED {
        assert_eq!(refused(format, &bomb).message, "This document unpacks to more than 100 MB, so Notes will not open it.", "{format:?}");
    }
}

#[test]
fn a_zip_that_lies_about_its_size_is_refused() {
    let mut bytes = zipped([("word/document.xml", document(&paragraph(&"long ".repeat(1000))).as_bytes())]);
    let directory = bytes.windows(4).rposition(|w| w == b"PK\x01\x02").expect("the directory");
    bytes[directory + 24..directory + 28].copy_from_slice(&10_u32.to_le_bytes());
    bytes[22..26].copy_from_slice(&10_u32.to_le_bytes());
    assert_eq!(refused(Format::Word, &bytes).code, "EZIP");
}

#[test]
fn a_file_over_fifty_megabytes_is_refused_before_it_is_opened() {
    for format in FORMATS {
        let err = refused(format, &vec![0; 50 * MB + 1]);
        assert_eq!((err.code, &*err.message), ("ETOOBIG", "This document is larger than 50 MB; use \"Open with\u{2026}\" for it."), "{format:?}");
        assert_eq!(refused(format, &vec![0; 50 * MB]).code, "EZIP", "{format:?}");
    }
}

#[test]
fn more_than_twenty_thousand_parts_are_refused() {
    let names: Vec<String> = (0..20_000).map(|i| format!("word/{i}.txt")).collect();
    let with = |main: &[(&str, &[u8])]| zipped(names.iter().map(|n| (n.as_str(), &b""[..])).chain(main.iter().copied()));
    assert_eq!(refused(Format::Word, &with(&[("word/document.xml", b"")])).message, "This document has too many parts to open safely.");
}

#[test]
fn xml_nested_a_hundred_thousand_levels_deep_is_refused() {
    const LEVELS: usize = 100_000;
    let nested = |tag: &str, inside: &str| format!("{}{inside}{}", format!("<{tag}>").repeat(LEVELS), format!("</{tag}>").repeat(LEVELS));
    let too_deep = "This document nests its parts too deeply for Notes to read its text.";
    assert_eq!(refused(Format::Word, &docx(&nested("w:smartTag", &paragraph("Deep")))).message, too_deep);
    assert_eq!(refused(Format::Word, &docx(&nested("other", ""))).message, too_deep);
    assert_eq!(refused(Format::Word, &docx(&"<w:tbl>".repeat(LEVELS))).message, too_deep, "levels that never close");
    assert_eq!(refused(Format::Xlsx, &xlsx(&nested("row", ""))).message, too_deep);
    assert_eq!(refused(Format::Ods, &ods(&nested("table:table", ""))).message, too_deep);
    let after_a_bad_byte = [b"<!--\xff-->", document(&"<w:p>".repeat(LEVELS)).as_bytes()].concat();
    assert_eq!(refused(Format::Word, &main_part(Format::Word, &after_a_bad_byte)).message, too_deep, "a byte that is not text hides nothing");
}

#[test]
fn a_document_may_nest_two_hundred_levels() {
    let deep = format!("{}{}{}", "<w:smartTag>".repeat(200), paragraph("Deep"), "</w:smartTag>".repeat(200));
    assert_eq!(word(&deep), "Deep\n\n");
}

#[test]
fn five_million_elements_are_too_many() {
    let many = "<w:r/>".repeat(5_000_001);
    assert_eq!(refused(Format::Word, &docx(&many)).message, "This document has too many pieces for Notes to read its text.");
}

#[test]
fn a_picture_or_a_web_page_inside_the_file_is_not_held_to_the_limits_of_its_text() {
    let page = "<p>one<br>".repeat(1000);
    let main = document(&paragraph("Report"));
    let file = zipped([("word/afchunk.htm", page.as_bytes()), ("word/media/image1.png", &[b'<'; 5000][..]), ("word/document.xml", main.as_bytes())]);
    assert_eq!(text_of(Format::Word, &file).expect("it reads"), "Report\n\n");
}

#[test]
fn text_kept_outside_the_file_is_never_fetched() {
    for body in ["&secret;", "&#0;x&secret;"] {
        let xml = format!(r#"<!DOCTYPE w:document [<!ENTITY secret SYSTEM "file:///etc/passwd">]>{}"#, document(&paragraph(body)));
        assert_eq!(refused(Format::Word, &main_part(Format::Word, xml.as_bytes())).code, "EZIP", "{body}");
    }
    let laughs = format!(r#"<!DOCTYPE d [<!ENTITY a "ha"><!ENTITY b "&a;&a;&a;&a;">]>{}"#, document(&paragraph("&b;")));
    assert_eq!(refused(Format::Word, &main_part(Format::Word, laughs.as_bytes())).message, "This document refers to text kept outside it, which Notes does not open.");
    let table = r#"<table:table table:name="A"><table:table-row><table:table-cell><text:p>&secret;</text:p></table:table-cell></table:table-row></table:table>"#;
    assert_eq!(refused(Format::Ods, &ods(table)).code, "EZIP");
}

#[test]
fn a_zip_with_no_document_in_it_is_refused() {
    let empty = zipped([("readme.txt", &b"hello"[..])]);
    for format in ZIPPED {
        assert_eq!(refused(format, &empty), damaged(), "{format:?}");
    }
    let no_body = main_part(Format::Word, br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#);
    assert_eq!(refused(Format::Word, &no_body), damaged());
}

#[test]
fn text_a_reviewer_deleted_is_left_out_and_text_a_reviewer_added_is_kept() {
    let body = "<w:p><w:r><w:t xml:space=\"preserve\">Pay </w:t></w:r><w:del><w:r><w:delText>200</w:delText></w:r><w:r><w:t>two hundred</w:t></w:r></w:del><w:ins><w:r><w:t>300</w:t></w:r></w:ins></w:p>";
    assert_eq!(word(body), "Pay 300\n\n");
}

#[test]
fn symbols_from_word_s_symbol_fonts_are_read_as_the_characters_they_show() {
    let sym = |font: &str, char: &str| format!("<w:r><w:sym w:font=\"{font}\" w:char=\"{char}\"/></w:r>");
    let body = [
        sym("Symbol", "F061"),
        sym("Symbol", "57"),
        sym("symbol", "F0B7"),
        sym("Wingdings", "F0E0"),
        sym("Wingdings", "F0FC"),
        sym("Webdings", "F0FF"),
        sym("Arial", "F041"),
        sym("Symbol", "1F"),
    ]
    .concat();
    assert_eq!(word(&format!("<w:p>{body}</w:p>")), "αΩ•🡪✓🕊\n\n");
}

#[test]
fn footnotes_and_endnotes_follow_the_text_in_the_order_it_names_them() {
    let note = |tag: &str, id: &str, text: &str| format!("<w:{tag} w:id=\"{id}\">{}</w:{tag}>", paragraph(text));
    let notes = |root: &str, all: &str| format!("<w:{root} xmlns:w=\"{}\">{all}</w:{root}>", office::WORD);
    let refer = |tag: &str, id: &str| format!("<w:r><w:{tag} w:id=\"{id}\"/></w:r>");
    let main = document(&format!(
        "<w:p><w:r><w:t>Body</w:t></w:r>{}{}{}{}</w:p>",
        refer("endnoteReference", "1"),
        refer("footnoteReference", "3"),
        refer("footnoteReference", "2"),
        refer("footnoteReference", "3")
    ));
    let feet = notes("footnotes", &[note("footnote", "-1", "separator"), note("footnote", "2", "Second"), note("footnote", "3", "First")].concat());
    let ends = notes("endnotes", &note("endnote", "1", "Last"));
    let file = zipped([("word/document.xml", main.as_bytes()), ("word/footnotes.xml", feet.as_bytes()), ("word/endnotes.xml", ends.as_bytes())]);
    assert_eq!(text_of(Format::Word, &file).expect("it reads"), "Body\n\nFirst\n\nSecond\n\nLast\n\n");
}

#[test]
fn an_unused_part_that_is_damaged_does_not_keep_the_text_away() {
    let main = document(&paragraph("Report"));
    let file = zipped([("word/styles.xml", &b"<w:styles"[..]), ("word/numbering.xml", b"no xml"), ("word/document.xml", main.as_bytes())]);
    assert_eq!(text_of(Format::Word, &file).expect("it reads"), "Report\n\n");
}

#[test]
fn a_sheet_is_a_table_with_its_empty_rows_and_columns_left_out() {
    let rows = format!("<row r=\"2\">{}{}</row><row r=\"4\">{}{}</row>", cell("B2", "snake_case * two\nlines"), cell("D2", "N/A"), cell("B4", "  "), cell("D4", "Rent"));
    assert_eq!(sheet(&rows), "## Budget\n| snake_case * two lines | N/A |\n| --- | --- |\n|  | Rent |");
    assert_eq!(sheet(""), "## Budget");
}

#[test]
fn cells_at_the_far_corners_of_a_sheet_take_no_more_room_than_near_ones() {
    let rows = format!("<row r=\"1\">{}</row><row r=\"1048576\">{}</row>", cell("A1", "near"), cell("XFD1048576", "far"));
    assert_eq!(sheet(&rows), "## Budget\n| near |  |\n| --- | --- |\n|  | far |");
    let all_of_it = r#"<table:table table:name="A"><table:table-row table:number-rows-repeated="4294967295"><table:table-cell table:number-columns-repeated="4294967295"/></table:table-row><table:table-row><table:table-cell><text:p>lost</text:p></table:table-cell></table:table-row></table:table>"#;
    assert_eq!(open_sheet(all_of_it), "## A");
}

#[test]
fn a_sheets_text_stops_at_a_million_letters() {
    let mut rows = String::new();
    for row in 1..=3 {
        write!(rows, "<row r=\"{row}\">{}</row>", cell(&format!("A{row}"), &format!("{row}").repeat(MAX_SHEET_TEXT / 2))).expect("a row");
    }
    let text = sheet(&rows);
    assert_eq!(text.len(), MAX_SHEET_TEXT);
    assert!(text.starts_with("## Budget\n| 111") && text.contains("222"));
    let repeated = r#"<table:table table:name="A"><table:table-row table:number-rows-repeated="1000000"><table:table-cell table:number-columns-repeated="16000"><text:p>again</text:p></table:table-cell></table:table-row></table:table>"#;
    let text = open_sheet(repeated);
    assert_eq!(text.len(), MAX_SHEET_TEXT);
    assert!(text.starts_with("## A\n| again | again |"));
}

#[test]
fn an_open_document_sheet_gives_what_its_cells_show_with_repeats_and_without_comments() {
    let tables = r#"<table:tracked-changes><text:p>old</text:p></table:tracked-changes><table:table table:name="Plan &amp; cost"><table:table-column/><table:table-row><table:table-cell office:value-type="float" office:value="12.5"><text:p>12.50 €</text:p></table:table-cell><table:table-cell table:number-columns-repeated="2"><text:p>two<text:s text:c="3"/><text:span>words</text:span></text:p><text:p>below</text:p><office:annotation><text:p>a comment</text:p></office:annotation></table:table-cell><table:table-cell office:value-type="date" office:date-value="2026-12-29"/></table:table-row><table:table-row table:number-rows-repeated="3"><table:table-cell/></table:table-row><table:table-row table:number-rows-repeated="2"><table:table-cell table:number-columns-repeated="3"/><table:covered-table-cell><text:p>x</text:p></table:covered-table-cell></table:table-row></table:table><table:table table:name="Empty"/>"#;
    assert_eq!(
        open_sheet(tables),
        "## Plan & cost\n| 12.50 € | two words below | two words below | 2026-12-29 |\n| --- | --- | --- | --- |\n|  |  |  | x |\n|  |  |  | x |\n\n## Empty"
    );
}

fn any_format() -> impl Strategy<Value = Format> {
    prop::sample::select(FORMATS.to_vec())
}

fn never_stops(format: Format, bytes: &[u8]) -> Result<(), TestCaseError> {
    match text_of(format, bytes) {
        Ok(_) => Ok(()),
        Err(err) => {
            prop_assert_ne!(&*err.message, READER_STOPPED);
            prop_assert_eq!(err.code, "EZIP");
            Ok(())
        }
    }
}

fn shuffled(mut bytes: Vec<u8>, edits: &[(prop::sample::Index, u8)]) -> Vec<u8> {
    for (at, value) in edits {
        let at = at.index(bytes.len());
        bytes[at] = *value;
    }
    bytes
}

fn piece() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec![
        "<w:p>",
        "</w:p>",
        "<w:r>",
        "</w:r>",
        "<w:t>",
        "</w:t>",
        "text",
        "&amp;",
        "&#8232;",
        "&nope;",
        "<w:tbl>",
        "</w:tbl>",
        "<w:tr>",
        "</w:tr>",
        "<w:tc>",
        "</w:tc>",
        "<w:tcPr><w:gridSpan w:val=\"99999999999\"/><w:vMerge/></w:tcPr>",
        "<w:sym w:font=\"Symbol\" w:char=\"F061\"/>",
        "<w:sym w:font=\"Symbol\" w:char=\"é\"/>",
        "<w:pict>",
        "</w:pict>",
        "<w:footnoteReference w:id=\"1\"/>",
        "<!-- - -->",
        "<![CDATA[x]]>",
        "<?x?>",
        "<table:table table:name=\"é\">",
        "</table:table>",
        "<table:table-row table:number-rows-repeated=\"4294967295\">",
        "</table:table-row>",
        "<table:table-cell table:number-columns-repeated=\"4294967295\">",
        "</table:table-cell>",
        "<text:p>",
        "</text:p>",
        "<office:annotation>",
        "</office:annotation>",
        "<row r=\"1048577\">",
        "<row>",
        "</row>",
        "<c r=\"XFD9\" t=\"s\">",
        "<c r=\"\" t=\"inlineStr\">",
        "<c r=\"ZZZZZZZZ99999999999\">",
        "</c>",
        "<v>",
        "</v>",
        "<is>",
        "</is>",
        "99999999999999999999",
        "é\u{2028}\u{85}",
    ])
}

proptest! {
    #![proptest_config(Config { cases: 1500, rng_seed: RngSeed::Fixed(0x2026_1229), failure_persistence: None, ..Config::default() })]

    #[test]
    fn random_bytes_never_stop_the_reader(format in any_format(), bytes in prop::collection::vec(any::<u8>(), 0..2048), is_compound in any::<bool>()) {
        let bytes = if is_compound { [&COMPOUND_FILE[..], &bytes].concat() } else { bytes };
        never_stops(format, &bytes)?;
        if format != Format::Xls {
            never_stops(format, &main_part(format, &bytes))?;
        }
    }

    #[test]
    fn a_file_cut_anywhere_or_with_changed_bytes_never_stops_the_reader(
        format in any_format(),
        cut in any::<prop::sample::Index>(),
        edits in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..6),
        is_cut in any::<bool>(),
    ) {
        let whole = good(format);
        let bytes = if is_cut { &whole[..cut.index(whole.len()).max(1)] } else { whole };
        never_stops(format, &shuffled(bytes.to_vec(), &edits))?;
    }

    #[test]
    fn tags_in_any_order_never_stop_the_reader(pieces in prop::collection::vec(piece(), 0..40), cut in any::<prop::sample::Index>(), is_cut in any::<bool>()) {
        let inside = pieces.concat();
        for (format, xml) in [(Format::Word, document(&inside)), (Format::Ods, spreadsheet(&inside)), (Format::Xlsx, workbook_parts(&inside).pop().expect("the sheet").1)] {
            let end = if is_cut { cut.index(xml.len()) } else { xml.len() };
            never_stops(format, &main_part(format, &xml.as_bytes()[..end]))?;
        }
    }
}
