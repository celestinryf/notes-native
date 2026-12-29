use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use notes_core::office_text::{Format, text_of};
use serde_json::Value;

use crate::office::zipped;

pub fn fixture() -> Value {
    serde_json::from_str(include_str!("../fixtures/office.json")).expect("the fixture parses")
}

pub fn old_workbook(case: &Value) -> Vec<u8> {
    STANDARD.decode(text(&case["file"])).expect("base64")
}

fn made(case: &Value) -> Vec<u8> {
    let parts = case["parts"].as_object().expect("parts");
    zipped(parts.iter().map(|(name, text)| (name.as_str(), text.as_str().expect("a part").as_bytes())))
}

fn cases<'a>(fixture: &'a Value, kind: &str) -> &'a [Value] {
    let cases = fixture[kind].as_array().expect("cases");
    assert!(cases.len() >= 24, "{kind}: {}", cases.len());
    cases
}

fn text(v: &Value) -> &str {
    v.as_str().expect("text")
}

#[test]
fn word_text_is_what_notes_app_reads_with_the_footnotes_it_leaves_out_added_at_the_end() {
    let fixture = fixture();
    let mut with_notes = 0;
    for (i, case) in cases(&fixture, "word").iter().enumerate() {
        let read = text_of(Format::Word, &made(case)).unwrap_or_else(|err| panic!("case {i}: {err}"));
        assert_eq!(read, format!("{}{}", text(&case["body"]), text(&case["notes"])), "case {i}: {}", case["parts"]);
        with_notes += usize::from(!text(&case["notes"]).is_empty());
    }
    assert!(with_notes >= 10, "{with_notes} cases have notes");
}

#[derive(Debug, Clone, PartialEq)]
struct Sheet {
    name: String,
    rows: Vec<Vec<String>>,
}

fn sheets(markdown: &str) -> Vec<Sheet> {
    let mut all: Vec<Sheet> = Vec::new();
    for line in markdown.lines() {
        if let Some(name) = line.strip_prefix("## ") {
            all.push(Sheet { name: name.to_owned(), rows: Vec::new() });
        } else if let Some(row) = line.strip_prefix("| ") {
            let cells = row.trim_end_matches('|').split(" |").map(str::trim).map(str::to_owned).collect();
            all.last_mut().expect("a sheet comes first").rows.push(cells);
        }
    }
    for sheet in &mut all {
        sheet.rows.retain(|row| !row.iter().all(|c| c == "---" || c.is_empty()));
    }
    all
}

fn is_pandas_filler(cell: &str) -> bool {
    matches!(cell, "NaN" | "NaT") || cell.strip_prefix("Unnamed: ").is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
}

fn without_notes_app_marks(cell: &str) -> String {
    let cell = cell.replace("\\n", " ").replace("\\_", "_").replace("\\*", "*");
    cell.strip_suffix(" 00:00:00").map(str::to_owned).unwrap_or(cell).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cleaned(sheet: Sheet) -> Sheet {
    let rows = sheet.rows.into_iter().map(|row| row.iter().filter(|c| !is_pandas_filler(c)).map(|c| without_notes_app_marks(c)).filter(|c| !c.is_empty()).collect::<Vec<_>>());
    Sheet { name: sheet.name, rows: rows.filter(|row| !row.is_empty()).collect() }
}

fn same_cell(ours: &str, theirs: &str) -> bool {
    let ours = match ours {
        "TRUE" if theirs != "True" => "1",
        "FALSE" if theirs != "False" => "0",
        "TRUE" => "True",
        "FALSE" => "False",
        other => other,
    };
    let number = |s: &str| s.parse::<f64>().ok();
    ours == theirs || number(ours).zip(number(theirs)).is_some_and(|(a, b)| (a - b).abs() <= 1e-5 * a.abs().max(1.0))
}

fn check_sheets(format: Format, i: usize, bytes: &[u8], notes_app: &str) {
    let read = text_of(format, bytes).unwrap_or_else(|err| panic!("{format:?} case {i}: {err}"));
    let ours: Vec<Sheet> = sheets(&read).into_iter().map(cleaned).collect();
    let theirs: Vec<Sheet> = sheets(notes_app).into_iter().map(cleaned).collect();
    let shape = |all: &[Sheet]| all.iter().map(|s| (s.name.clone(), s.rows.iter().map(Vec::len).collect::<Vec<_>>())).collect::<Vec<_>>();
    assert_eq!(shape(&ours), shape(&theirs), "{format:?} case {i}\n{read}\n{notes_app}");
    for (a, b) in ours.iter().zip(&theirs) {
        for (a, b) in a.rows.iter().flatten().zip(b.rows.iter().flatten()) {
            assert!(same_cell(a, b), "{format:?} case {i}: {a:?} is not {b:?}\n{read}\n{notes_app}");
        }
    }
}

#[test]
fn xlsx_text_holds_every_cell_notes_app_reads_in_the_same_order() {
    let fixture = fixture();
    for (i, case) in cases(&fixture, "xlsx").iter().enumerate() {
        check_sheets(Format::Xlsx, i, &made(case), text(&case["body"]));
    }
}

#[test]
fn xls_text_holds_every_cell_notes_app_reads_in_the_same_order() {
    let fixture = fixture();
    for (i, case) in cases(&fixture, "xls").iter().enumerate() {
        check_sheets(Format::Xls, i, &old_workbook(case), text(&case["body"]));
    }
}
