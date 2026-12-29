use std::io::{Cursor, Write};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

pub fn zipped<'a>(parts: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in parts {
        zip.start_file(name, SimpleFileOptions::default()).expect("a part starts");
        zip.write_all(bytes).expect("a part is written");
    }
    zip.finish().expect("the file is finished").into_inner()
}

pub const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const SHEET: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const KIND: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

pub fn document(body: &str) -> String {
    format!(r#"<w:document xmlns:w="{WORD}"><w:body>{body}</w:body></w:document>"#)
}

pub fn paragraph(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

pub fn docx(body: &str) -> Vec<u8> {
    zipped([("word/document.xml", document(body).as_bytes())])
}

pub fn workbook_parts(rows: &str) -> Vec<(&'static str, String)> {
    let relationship =
        |kind: &str, target: &str| format!(r#"<Relationships xmlns="{RELATIONSHIPS}"><Relationship Id="r1" Type="{KIND}/{kind}" Target="{target}"/></Relationships>"#);
    vec![
        ("_rels/.rels", relationship("officeDocument", "xl/workbook.xml")),
        ("xl/workbook.xml", format!(r#"<workbook xmlns="{SHEET}" xmlns:r="{KIND}"><sheets><sheet name="Budget" sheetId="1" r:id="r1"/></sheets></workbook>"#)),
        ("xl/_rels/workbook.xml.rels", relationship("worksheet", "worksheets/sheet1.xml")),
        ("xl/worksheets/sheet1.xml", format!(r#"<worksheet xmlns="{SHEET}"><sheetData>{rows}</sheetData></worksheet>"#)),
    ]
}

pub fn without_its_workbook() -> Vec<u8> {
    let parts = workbook_parts("");
    zipped(parts.iter().filter(|(name, _)| *name != "xl/workbook.xml").map(|(name, text)| (*name, text.as_bytes())))
}

pub fn cell(at: &str, text: &str) -> String {
    format!(r#"<c r="{at}" t="inlineStr"><is><t>{text}</t></is></c>"#)
}

pub fn xlsx(rows: &str) -> Vec<u8> {
    let parts = workbook_parts(rows);
    zipped(parts.iter().map(|(name, text)| (*name, text.as_bytes())))
}

pub fn spreadsheet(tables: &str) -> String {
    format!(
        r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:spreadsheet>{tables}</office:spreadsheet></office:body></office:document-content>"#
    )
}

pub fn ods(tables: &str) -> Vec<u8> {
    zipped([("content.xml", spreadsheet(tables).as_bytes())])
}
