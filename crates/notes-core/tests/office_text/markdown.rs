use std::io::{Cursor, Read as _};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use notes_core::markdown::{Block, BlockKind, InlineKind, parse};
use notes_core::office_text::{OfficeError, WordMarkdown, WordPicture, docx_to_markdown};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::Value;
use zip::ZipArchive;

use super::{COMPOUND_FILE, PASSWORD, damaged};
use crate::office::{WORD, document, docx, paragraph, zipped};

const SMALL_STACK: usize = 1024 * 1024;

fn fixture() -> Value {
    serde_json::from_str(include_str!("../fixtures/word.json")).expect("the fixture parses")
}

fn made(case: &Value) -> Vec<u8> {
    let part = |(name, text): (&String, &Value)| (name.clone(), text.as_str().expect("a part").as_bytes().to_vec());
    let media = |(name, data): (&String, &Value)| (name.clone(), STANDARD.decode(data.as_str().expect("data")).expect("base64"));
    let parts: Vec<(String, Vec<u8>)> = case["parts"].as_object().expect("parts").iter().map(part).chain(case["media"].as_object().expect("media").iter().map(media)).collect();
    zipped(parts.iter().map(|(name, bytes)| (name.as_str(), bytes.as_slice())))
}

fn read(case: &Value) -> WordMarkdown {
    docx_to_markdown(&made(case)).expect("the document reads")
}

fn notes_app(case: &Value) -> String {
    case["markdown"].as_str().expect("markdown").replace("](pictures/", "](")
}

#[test]
fn random_documents_give_the_markdown_notes_app_makes_of_them() {
    let fixture = fixture();
    let cases = fixture["random"].as_array().expect("cases");
    assert!(cases.len() >= 150, "{}", cases.len());
    for (i, case) in cases.iter().enumerate() {
        assert_eq!(read(case).markdown, notes_app(case), "case {i}: {}", case["parts"]["word/document.xml"]);
    }
}

struct Difference {
    document: &'static str,
    reason: &'static str,
    ours: &'static str,
    notes_app: &'static str,
}

const SAME: [&str; 7] =
    ["a linked picture", "a list that starts at its third level", "a report", "a text box", "lists inside lists", "raised and lowered letters", "tracked changes"];

const DIFFERENCES: [Difference; 30] = [
    Difference {
        document: "a bookmark in bold text",
        reason: "a bookmark no longer splits the bold text, which shows as stray stars",
        ours: "**before**\n",
        notes_app: "**be****fore**\n",
    },
    Difference {
        document: "a field link with a tip",
        reason: "the tip of a field link is not part of its address",
        ours: "[here](https://example.test/a)\n",
        notes_app: "[here](<https://example.test/a\" \\o \"A tip>)\n",
    },
    Difference {
        document: "a heading style of my own",
        reason: "a style that is based on a heading is a heading, as Word shows it",
        ours: "# Chapter\n\n# Pages heading\n",
        notes_app: "Chapter\n\n# Pages heading\n",
    },
    Difference {
        document: "a line break at the end of bold text",
        reason: "bold text closes before its last line break, and a bold line break alone is kept",
        ours: "**Note:**  \nread this  \ntwice\n",
        notes_app: "**Note:  \n**read thistwice\n",
    },
    Difference {
        document: "a line break at the start of a list item",
        reason: "a list item starts with its text, or Markdown can read the item as something else",
        ours: "1.  one\n2.  two\n",
        notes_app: "1.  one\n2.    \n    two\n",
    },
    Difference { document: "a line break in a heading", reason: "a heading stays on one line, or its second line is no heading", ours: "# One Two\n", notes_app: "# One  \nTwo\n" },
    Difference {
        document: "a list seven levels deep",
        reason: "levels six to nine stay in the list",
        ours: "-   level 1\n    -   level 2\n        -   level 3\n            -   level 4\n                -   level 5\n                    -   level 6\n                        -   level 7\n",
        notes_app: "-   level 1\n    -   level 2\n        -   level 3\n            -   level 4\n                -   level 5\n\nlevel 6\n\nlevel 7\n",
    },
    Difference { document: "a list that starts at five", reason: "a list starts at the number Word shows", ours: "5.  five\n6.  six\n", notes_app: "1.  five\n2.  six\n" },
    Difference {
        document: "a second list right after the first",
        reason: "a list that starts again is a list of its own",
        ours: "1.  one\n2.  two\n\n1)  one again\n",
        notes_app: "1.  one\n2.  two\n3.  one again\n",
    },
    Difference {
        document: "a short first row",
        reason: "the first row is as wide as the table, or Markdown drops the cells beyond it",
        ours: "| Costs |  |\n| --- | --- |\n| Rent | 1200 |\n",
        notes_app: "| Costs |\n| --- |\n| Rent | 1200 |\n",
    },
    Difference {
        document: "a table in a table",
        reason: "a table inside a cell becomes lines of that cell, where notes-app leaves HTML",
        ours: "| in \\| side | out |\n| --- | --- |\n",
        notes_app: "<table><tbody><tr><td><table><tbody><tr><td><p>in</p></td><td><p>side</p></td></tr></tbody></table></td><td><p>out</p></td></tr></tbody></table>\n",
    },
    Difference {
        document: "a heading that ends in a number sign",
        reason: "a number sign at the end of a heading is not read as its closing",
        ours: "# Learn C \\#\n",
        notes_app: "# Learn C #\n",
    },
    Difference {
        document: "a picture described on two lines",
        reason: "a description stays on one line, so the picture still reads once its address has a space",
        ours: "![A dog Description automatically generated](image1.png)\n",
        notes_app: "![A dog\nDescription automatically generated](image1.png)\n",
    },
    Difference {
        document: "a simple field",
        reason: "the text of a simple field and a plain line break are kept",
        ours: "Figure 3: the bridge  \nbelow\n",
        notes_app: "Figure : the bridgebelow\n",
    },
    Difference {
        document: "an empty line in a list",
        reason: "an empty line in a numbered list has its number, as in Word",
        ours: "1.  one\n2.\n3.  two\n",
        notes_app: "1.  one\n\n3.  two\n",
    },
    Difference {
        document: "an empty line inside bold text",
        reason: "bold text ends before an empty line and starts again after it",
        ours: "**above**  \n  \n**below**\n",
        notes_app: "**above  \n  \nbelow**\n",
    },
    Difference {
        document: "an empty numbered line",
        reason: "an empty line in a numbered list has its number, as in Word",
        ours: "1.  one\n2.\n3.  three\n4.\n",
        notes_app: "1.  one\n2.  three\n",
    },
    Difference {
        document: "an exclamation mark before a link",
        reason: "an exclamation mark before a link does not make it a picture",
        ours: "Wow\\![here](https://example.test/)\n",
        notes_app: "Wow![here](https://example.test/)\n",
    },
    Difference {
        document: "bars and dashes on lines",
        reason: "lines of bars and dashes are not read as a table",
        ours: "a|b  \n\\|--|--|  \nc|d\n",
        notes_app: "a|b  \n|--|--|  \nc|d\n",
    },
    Difference {
        document: "checkboxes",
        reason: "a checkbox outside a list keeps its state",
        ours: "☑ Paid\n\n☐ Sent\n\n-   [x] Packed\n",
        notes_app: "Paid\n\n Sent\n\n-   [x] Packed\n",
    },
    Difference {
        document: "footnotes",
        reason: "notes keep their number and lose the links, which lead nowhere",
        ours: "Rain\\[1\\] and wind\\[2\\].\n\n\\[1\\] First, with **weight**.\n\nMore.\n\n\\[2\\] Second.\n",
        notes_app: "Rain[\\[1\\]](#footnote-2) and wind[\\[2\\]](#footnote-1).\n\n1.  First, with **weight**.\n    \n    More. [↑](#footnote-ref-2)\n    \n2.  Second. [↑](#footnote-ref-1)\n",
    },
    Difference {
        document: "full cells",
        reason: "lines, headings, lists and bars inside a cell do not break the table",
        ours: "| two<br>lines | Big |\n| --- | --- |\n| 1. one<br>1. inner<br>2. two | a\\|b<br>c |\n",
        notes_app: "| two  \nlines | \n# Big\n\n |\n| --- | --- |\n| \n\n1.  one\n    1.  inner\n2.  two\n\n | a|b  \nc |\n",
    },
    Difference {
        document: "joined cells",
        reason: "the place of a joined cell stays empty, so the columns below it stay in line",
        ours: "| Name |  | Age |\n| --- | --- | --- |\n| Ana | Lopez |  |\n| Bo | Berg | 41 |\n",
        notes_app: "| Name | Age |\n| --- | --- |\n| Ana | Lopez |\n| Bo | Berg | 41 |\n",
    },
    Difference {
        document: "links inside the document",
        reason: "only http, https and mailto links are kept",
        ours: "See chapter 2 and chapter 3.\n\nChapter 2\n",
        notes_app: "See [chapter 2](#ch2) and [chapter 3](#ch3).\n\nChapter 2\n",
    },
    Difference {
        document: "marks beside letters",
        reason: "a sign between a mark and a letter moves out of the mark, or the mark shows as stars",
        ours: "**Total**:5 euros, see(*this)* and ~~gone~~.kept\n\n**Read** [**it**](https://example.test/)now\n",
        notes_app: "**Total:**5 euros, see*(this)* and ~gone.~kept\n\n**Read** [**it**](https://example.test/)now\n",
    },
    Difference {
        document: "numbers go on after a paragraph",
        reason: "a list goes on counting after a paragraph, as in Word",
        ours: "1.  one\n2.  two\n\nA word between.\n\n3.  three\n",
        notes_app: "1.  one\n2.  two\n\nA word between.\n\n1.  three\n",
    },
    Difference {
        document: "one picture used twice",
        reason: "one picture is one file",
        ours: "![](image1.png)\n\n![](image1.png)\n",
        notes_app: "![](image1.png)\n\n![](image2.png)\n",
    },
    Difference {
        document: "signs that Markdown reads",
        reason: "signs that Markdown would read stay the text they are",
        ours: "\\<b>not bold\\</b> \\&amp; \\~\\~kept\\~\\~ costs $5 or $6\n\n1\\) not a list\n",
        notes_app: "<b>not bold</b> &amp; ~~kept~~ costs $5 or $6\n\n1) not a list\n",
    },
    Difference { document: "struck text", reason: "one tilde strikes nothing in this app", ours: "~~old~~ new\n", notes_app: "~old~ new\n" },
    Difference {
        document: "two heading rows",
        reason: "only the first row is the head of the table",
        ours: "| a |\n| --- |\n| b |\n| c |\n",
        notes_app: "| a |\n| --- |\n| b |\n| --- |\n| c |\n",
    },
];

#[test]
fn every_named_document_is_the_same_as_in_notes_app_or_differs_for_a_reason() {
    let fixture = fixture();
    let named = fixture["named"].as_object().expect("named documents");
    for name in SAME {
        assert_eq!(read(&named[name]).markdown, notes_app(&named[name]), "{name}");
    }
    for d in &DIFFERENCES {
        let case = &named[d.document];
        assert_eq!((read(case).markdown.as_str(), notes_app(case).as_str()), (d.ours, d.notes_app), "{}: {}", d.document, d.reason);
        assert_ne!(d.ours, d.notes_app, "{}", d.document);
    }
    let mut told: Vec<&str> = SAME.into_iter().chain(DIFFERENCES.iter().map(|d| d.document)).collect();
    told.sort_unstable();
    let mut made: Vec<&str> = named.keys().map(String::as_str).collect();
    made.sort_unstable();
    assert_eq!(told, made);
}

fn markdown(body: &str) -> String {
    docx_to_markdown(&docx(body)).expect("the document reads").markdown
}

fn refused(bytes: &[u8]) -> OfficeError {
    match docx_to_markdown(bytes) {
        Ok(read) => panic!("read as {:?}", read.markdown.chars().take(80).collect::<String>()),
        Err(err) => err,
    }
}

fn locked_document() -> Vec<u8> {
    let mut file = COMPOUND_FILE.to_vec();
    file.resize(1024, 0);
    file.extend("EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes));
    file
}

#[test]
fn a_document_that_cannot_be_read_gives_the_reason() {
    for bytes in [b"".as_slice(), b"half a file", &docx(&paragraph("text"))[..200]] {
        assert_eq!(refused(bytes), damaged());
    }
    assert_eq!(refused(&locked_document()).message, PASSWORD);
    assert_eq!(refused(&vec![0; 50 * 1024 * 1024 + 1]).code, "ETOOBIG");
    let long = paragraph(&"many words ".repeat(400_000));
    assert_eq!(refused(&docx(&long)).message, "This document has more text than Notes can show.");
}

#[test]
fn damaged_styles_are_not_passed_over() {
    let body = document(&paragraph("text"));
    let parts = [("word/document.xml", body.as_bytes()), ("word/styles.xml", b"<w:styles".as_slice())];
    assert_eq!(refused(&zipped(parts)), damaged());
}

fn with_pictures(count: usize, part: impl Fn(usize) -> usize, bytes: impl Fn(usize) -> Option<Vec<u8>>) -> Vec<u8> {
    let shown: String = (0..count).map(|i| format!(r#"<w:p><w:r><w:drawing><wp:inline><wp:docPr descr="Picture {i}"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="p{}"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#, part(i))).collect();
    let spaces = r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#;
    let main = document(&shown).replacen("<w:document ", &format!("<w:document {spaces} "), 1);
    let mut kept: Vec<usize> = (0..count).map(part).collect();
    kept.dedup();
    let links: String = kept.iter().map(|i| format!(r#"<Relationship Id="p{i}" Type="t" Target="media/p{i}.jpeg"/>"#)).collect();
    let links = format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{links}</Relationships>"#);
    let mut parts = vec![("word/document.xml".to_owned(), main.into_bytes()), ("word/_rels/document.xml.rels".to_owned(), links.into_bytes())];
    parts.extend(kept.iter().filter_map(|i| Some((format!("word/media/p{i}.jpeg"), bytes(*i)?))));
    zipped(parts.iter().map(|(name, bytes)| (name.as_str(), bytes.as_slice())))
}

#[test]
fn two_hundred_pictures_come_out_in_the_order_they_are_shown() {
    let read = docx_to_markdown(&with_pictures(200, |i| i, |i| Some(vec![u8::try_from(i).expect("a small number"); 9]))).expect("the document reads");
    assert_eq!(read.pictures.len(), 200);
    for (i, picture) in read.pictures.iter().enumerate() {
        assert_eq!((picture.name.clone(), picture.bytes[0]), (format!("image{}.jpg", i + 1), u8::try_from(i).expect("a small number")));
        assert!(read.markdown.contains(&format!("![Picture {i}](image{}.jpg)", i + 1)));
    }
}

#[test]
fn a_picture_shown_ten_thousand_times_is_held_once() {
    let read = docx_to_markdown(&with_pictures(10_000, |_| 7, |_| Some(vec![1; 1024]))).expect("the document reads");
    assert_eq!((read.pictures.len(), read.markdown.matches("](image1.jpg)").count()), (1, 10_000));
}

#[test]
fn a_picture_that_is_not_in_the_file_is_left_out() {
    let read = docx_to_markdown(&with_pictures(2, |i| i, |i| (i == 1).then(|| vec![1]))).expect("the document reads");
    assert_eq!((read.markdown.as_str(), read.pictures.len()), ("![Picture 1](image1.jpg)\n", 1));
}

#[test]
fn pictures_take_the_places_they_are_given() {
    let picture = |name: &str| WordPicture { name: name.to_owned(), bytes: vec![1].into() };
    let read = WordMarkdown {
        markdown: "![A \\[cat\\]](image1.png) ![gone](image2.png) \\!\\[x\\](image1.png) ![](image1.png)\n".to_owned(),
        pictures: vec![picture("image1.png"), picture("image2.png")],
    };
    assert_eq!(
        read.with_pictures_at(&[Some("attachments/My cat.png".to_owned()), None]),
        "![A \\[cat\\]](attachments/My cat.png) gone \\!\\[x\\](image1.png) ![](attachments/My cat.png)\n"
    );
    assert_eq!(read.times_shown(), [2, 1]);
}

#[test]
fn cells_that_claim_a_million_columns_take_no_room_for_them() {
    let cell = format!(r#"<w:tc><w:tcPr><w:gridSpan w:val="1000000000"/></w:tcPr>{}</w:tc>"#, paragraph("wide"));
    let read = markdown(&format!("<w:tbl><w:tr>{}</w:tr></w:tbl>", cell.repeat(3)));
    assert_eq!((read.matches("wide").count(), read.matches("---").count()), (3, 65));
}

#[test]
fn a_cell_that_claims_less_than_no_columns_is_one_cell() {
    let cell = format!(r#"<w:tc><w:tcPr><w:gridSpan w:val="-9223372036854775808"/></w:tcPr>{}</w:tc>"#, paragraph("one"));
    assert_eq!(markdown(&format!("<w:tbl><w:tr>{cell}</w:tr></w:tbl>")), "| one |\n| --- |\n");
}

#[test]
fn a_table_that_unpacks_to_millions_of_cells_is_refused() {
    let row = format!(r#"<w:tr><w:tc><w:tcPr><w:gridSpan w:val="99"/></w:tcPr>{}</w:tc></w:tr>"#, paragraph("wide"));
    assert_eq!(refused(&docx(&format!("<w:tbl>{}</w:tbl>", row.repeat(20_000)))).code, "ETOOBIG");
}

#[test]
fn a_table_with_no_cells_shows_nothing() {
    assert_eq!(markdown(&format!("<w:tbl><w:tr></w:tr><w:tr></w:tr></w:tbl>{}", paragraph("after"))), "after\n");
}

const LIST: &str = r#"<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl><w:lvl w:ilvl="8"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>"#;

fn deep_item(depth: u8, inside: &str) -> String {
    format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{depth}"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>text</w:t></w:r>{inside}</w:p>"#)
}

fn with_list(body: &str) -> Vec<u8> {
    let numbering = format!(r#"<w:numbering xmlns:w="{WORD}">{LIST}</w:numbering>"#);
    zipped([("word/document.xml", document(body).as_bytes()), ("word/numbering.xml", numbering.as_bytes())])
}

#[test]
fn paragraphs_inside_paragraphs_do_not_use_up_the_stack() {
    let nested = with_list(&(0..248).fold(String::new(), |inside, _| deep_item(8, &inside)));
    let small = std::thread::Builder::new().stack_size(SMALL_STACK);
    let read = small.spawn(move || docx_to_markdown(&nested).map(|read| (parse(&read.markdown).is_empty(), read.markdown.matches("text").count()))).expect("a thread").join();
    assert_eq!(read.expect("the stack is large enough"), Ok((false, 248)));
}

#[test]
fn a_list_in_a_text_box_in_a_list_is_still_a_list() {
    let read = docx_to_markdown(&with_list(&deep_item(0, &deep_item(0, "")))).expect("the document reads");
    assert_eq!(read.markdown, "-   text\n    -   text\n");
}

const NUMBERED: &str = r#"<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>"#;

fn item(depth: u8, runs: &str) -> String {
    format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{depth}"/><w:numId w:val="1"/></w:numPr></w:pPr>{runs}</w:p>"#)
}

fn numbered(body: &str) -> String {
    let numbering = format!(r#"<w:numbering xmlns:w="{WORD}">{NUMBERED}</w:numbering>"#);
    docx_to_markdown(&zipped([("word/document.xml", document(body).as_bytes()), ("word/numbering.xml", numbering.as_bytes())])).expect("the document reads").markdown
}

#[test]
fn an_empty_first_item_does_not_break_the_list_inside() {
    let read = numbered(&[item(0, "<w:r><w:t>Buy</w:t></w:r>"), item(1, ""), item(1, "<w:r><w:t>milk</w:t></w:r>")].concat());
    let blocks = parse(&read);
    let BlockKind::OrderedList { .. } = blocks[0].kind else { panic!("a list: {read}") };
    let inside = &blocks[0].children[0].children;
    assert!(matches!(inside[1].kind, BlockKind::OrderedList { .. }) && inside[1].children.len() == 2, "{read}");
}

#[test]
fn a_line_that_holds_only_a_break_is_an_empty_line() {
    let heading = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:br/></w:r></w:p>"#;
    assert_eq!(markdown(&format!("{heading}{}", paragraph("after"))), "after\n");
    assert_eq!(numbered(&[item(0, "<w:r><w:br/></w:r>"), item(0, "<w:r><w:t>two</w:t></w:r>")].concat()), "1.\n2.  two\n");
}

#[test]
fn a_held_space_before_a_sign_does_not_make_a_list() {
    assert_eq!(markdown(&paragraph("\u{a0}- one")), "\\- one\n");
}

#[test]
fn a_space_after_a_picture_in_bold_stays_after_it() {
    let made = with_pictures(1, |_| 1, |_| Some(vec![1]));
    let parts: Vec<(String, Vec<u8>)> = unzipped(&made)
        .into_iter()
        .map(|(name, bytes)| {
            let text = String::from_utf8_lossy(&bytes).replace("<w:r><w:drawing>", "<w:r><w:rPr><w:b/></w:rPr><w:drawing>");
            let text = text.replace("</w:drawing></w:r>", r#"</w:drawing><w:t xml:space="preserve"> </w:t></w:r><w:r><w:t>Figure 1</w:t></w:r>"#);
            (name.clone(), if name == "word/document.xml" { text.into_bytes() } else { bytes })
        })
        .collect();
    let read = docx_to_markdown(&zipped(parts.iter().map(|(name, bytes)| (name.as_str(), bytes.as_slice())))).expect("the document reads");
    assert_eq!(read.markdown, "**![Picture 0](image1.jpg)** Figure 1\n");
}

fn with_link(address: &str, body: &str) -> Vec<u8> {
    let main = document(body).replacen("<w:document ", r#"<w:document xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" "#, 1);
    let links =
        format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="l" Type="t" Target="{address}"/></Relationships>"#);
    zipped([("word/document.xml", main.as_bytes()), ("word/_rels/document.xml.rels", links.as_bytes())])
}

#[test]
fn a_small_file_cannot_ask_for_gigabytes_of_addresses_or_marks() {
    let link = |inside: &str| format!(r#"<w:hyperlink r:id="l">{inside}</w:hyperlink>"#);
    let text = "<w:r><w:t>x</w:t></w:r>";
    let long = format!("https://example.test/{}", "a".repeat(200_000));
    let read = docx_to_markdown(&with_link(&long, &format!("<w:p>{}</w:p>", link(text).repeat(60_000)))).expect("the document reads");
    assert_eq!((read.markdown.matches('x').count(), read.markdown.contains("](")), (60_000, false), "the text stays without an address that long");
    let short = format!("https://example.test/{}", "a".repeat(8_000));
    let lines = "<w:r><w:t>x</w:t><w:br/><w:br/></w:r>".repeat(20_000);
    let stays_small = |bytes: &[u8]| docx_to_markdown(bytes).map_or_else(|err| err.code == "ETOOBIG", |read| read.markdown.len() <= 4 * 1024 * 1024);
    assert!(stays_small(&with_link(&short, &format!("<w:p>{}</w:p>", link(&lines)))));
    let marks =
        (0..100).fold("<w:r><w:t>a</w:t><w:br/><w:br/></w:r>".repeat(20_000), |inside, i| format!("<w:r><w:rPr><w:{}/></w:rPr>{inside}</w:r>", if i % 2 == 0 { "b" } else { "i" }));
    assert!(stays_small(&docx(&format!("<w:p>{marks}</w:p>"))));
}

#[test]
fn a_long_chain_of_styles_takes_no_longer_than_a_short_one() {
    let style = |i: usize| format!(r#"<w:style w:type="paragraph" w:styleId="S{i}"><w:basedOn w:val="S{}"/></w:style>"#, i + 1);
    let styles = format!(r#"<w:styles xmlns:w="{WORD}">{}</w:styles>"#, (0..20_000).map(style).collect::<String>());
    let body = document(&r#"<w:p><w:pPr><w:pStyle w:val="S0"/></w:pPr><w:r><w:t>text</w:t></w:r></w:p>"#.repeat(20_000));
    let parts = [("word/document.xml", body.as_bytes()), ("word/styles.xml", styles.as_bytes())];
    let started = Instant::now();
    assert_eq!(docx_to_markdown(&zipped(parts)).expect("the document reads").markdown.matches("text").count(), 20_000);
    assert!(started.elapsed() < Duration::from_secs(30), "{:?}", started.elapsed());
}

#[test]
fn a_picture_with_an_odd_name_gets_the_ending_of_what_it_is() {
    for (start, ending) in
        [(b"\x89PNG\r\n".as_slice(), "png"), (b"\xff\xd8\xff\xe0", "jpg"), (b"GIF89a", "gif"), (b"BM1234", "bmp"), (b"RIFF1234WEBPVP8", "webp"), (b"unknown", "tmp")]
    {
        assert_eq!(named_picture("p1.tmp", start), format!("image1.{ending}"));
    }
    assert_eq!(named_picture("p1.jpeg", b"anything"), "image1.jpg");
    assert_eq!(named_picture("p1.gif", b"\x89PNG"), "image1.gif");
}

fn named_picture(name: &str, bytes: &[u8]) -> String {
    let made = with_pictures(1, |_| 1, |_| Some(bytes.to_vec()));
    let mut parts = unzipped(&made);
    for (part, text) in &mut parts {
        *part = part.replace("p1.jpeg", name);
        if part.ends_with(".rels") {
            *text = String::from_utf8_lossy(text).replace("p1.jpeg", name).into_bytes();
        }
    }
    let read = docx_to_markdown(&zipped(parts.iter().map(|(name, bytes)| (name.as_str(), bytes.as_slice())))).expect("the document reads");
    read.pictures[0].name.clone()
}

fn unzipped(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).expect("a zip");
    (0..zip.len())
        .map(|i| {
            let mut part = zip.by_index(i).expect("a part");
            let mut bytes = Vec::new();
            part.read_to_end(&mut bytes).expect("the part is read");
            (part.name().expect("a name").into_owned(), bytes)
        })
        .collect()
}

#[test]
fn a_style_based_on_itself_and_a_list_that_points_at_itself_end() {
    let styles = format!(
        r#"<w:styles xmlns:w="{WORD}"><w:style w:type="paragraph" w:styleId="A"><w:basedOn w:val="B"/></w:style><w:style w:type="paragraph" w:styleId="B"><w:basedOn w:val="A"/></w:style><w:style w:type="numbering" w:styleId="L"><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style></w:styles>"#
    );
    let numbering = format!(
        r#"<w:numbering xmlns:w="{WORD}"><w:abstractNum w:abstractNumId="1"><w:numStyleLink w:val="L"/></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#
    );
    let body = document(r#"<w:p><w:pPr><w:pStyle w:val="A"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>text</w:t></w:r></w:p>"#);
    let parts = [("word/document.xml", body.as_bytes()), ("word/styles.xml", styles.as_bytes()), ("word/numbering.xml", numbering.as_bytes())];
    assert_eq!(docx_to_markdown(&zipped(parts)).expect("the document reads").markdown, "text\n");
}

fn shown(blocks: &[Block]) -> Vec<String> {
    let mut all = Vec::new();
    for block in blocks {
        let mut text = String::new();
        block.walk(&mut |b| {
            for inline in &b.inlines {
                inline.walk(&mut |i| match &i.kind {
                    InlineKind::Text { text: t } => text.push_str(t),
                    InlineKind::EscapedDollar => text.push('$'),
                    InlineKind::Html { html } if b.kind != BlockKind::Paragraph => text.push_str(if html == "<br>" { "\n" } else { "HTML" }),
                    other => text.push_str(&format!("{other:?}")),
                });
            }
        });
        all.push(if matches!(block.kind, BlockKind::Paragraph | BlockKind::Table) { text } else { format!("{:?}: {text}", block.kind) });
    }
    all
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

proptest! {
    #![proptest_config(Config { cases: 3000, rng_seed: RngSeed::Fixed(20_261_229), failure_persistence: None, ..Config::default() })]

    #[test]
    fn any_line_reads_back_as_the_text_it_was(lines in prop::collection::vec("[a-z0-9 *_`~\\[\\]()<>&;#+.=|!$/:\"'{}@%^\\\\-]{1,24}", 1..4)) {
        let clean = |line: &String| line.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
        let wanted: Vec<String> = lines.iter().map(clean).filter(|l| !l.is_empty()).collect();
        let body: String = lines.iter().map(|l| paragraph(&escaped(l))).collect();
        let read = markdown(&body);
        prop_assert_eq!(shown(&parse(&read)), wanted.clone(), "{}", read);
        let cells = markdown(&format!("<w:tbl><w:tr><w:tc>{body}</w:tc></w:tr></w:tbl>"));
        let wanted = if wanted.is_empty() { vec![String::new()] } else { vec![wanted.join("\n")] };
        prop_assert_eq!(shown(&parse(&cells)), wanted, "{}", cells);
    }
}

fn plain(blocks: &[Block]) -> String {
    let mut text = String::new();
    for block in blocks {
        block.walk(&mut |b| {
            for inline in &b.inlines {
                inline.walk(&mut |i| match &i.kind {
                    InlineKind::Text { text: t } => text.push_str(t),
                    InlineKind::EscapedDollar => text.push('$'),
                    InlineKind::Strong | InlineKind::Emphasis | InlineKind::Strike | InlineKind::Link { .. } => {}
                    InlineKind::HardBreak | InlineKind::SoftBreak => text.push(' '),
                    other => text.push_str(&format!("{other:?}")),
                });
            }
            text.push(' ');
        });
    }
    words(&text)
}

fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn any_run() -> impl Strategy<Value = (String, String)> {
    let look = prop::sample::select(vec!["", "", "", "<w:b/>", "<w:i/>", "<w:strike/>", "<w:b/><w:strike/>"]);
    let text = "[a-zé漢0-9 *_`~\\[\\]()<&#+.:|!$-]{1,8}";
    (look, prop::option::weighted(0.2, 0..3_usize), text, prop::option::weighted(0.2, 0..3_usize), prop::bool::weighted(0.15)).prop_map(|(look, before, text, after, is_link)| {
        let (before, after) = (before.unwrap_or(0), after.unwrap_or(0));
        let shown = format!("{}{text}{}", "\n".repeat(before), "\n".repeat(after));
        let breaks = |count: usize| "<w:br/>".repeat(count);
        let run = format!(r#"<w:r><w:rPr>{look}</w:rPr>{}<w:t xml:space="preserve">{}</w:t>{}</w:r>"#, breaks(before), escaped(&text), breaks(after));
        let run = if is_link { format!(r#"<w:fldSimple w:instr=' HYPERLINK "https://example.test/" '>{run}</w:fldSimple>"#) } else { run };
        (shown, run)
    })
}

proptest! {
    #![proptest_config(Config { cases: 3000, rng_seed: RngSeed::Fixed(20_261_229), failure_persistence: None, ..Config::default() })]

    #[test]
    fn marked_runs_and_broken_lines_read_back_as_their_text(lines in prop::collection::vec(prop::collection::vec(any_run(), 1..5), 1..3)) {
        let wanted: Vec<String> = lines.iter().map(|runs| words(&runs.iter().map(|(text, _)| text.as_str()).collect::<String>())).collect();
        let body: String = lines.iter().map(|runs| format!("<w:p>{}</w:p>", runs.iter().map(|(_, run)| run.as_str()).collect::<String>())).collect();
        let read = markdown(&body);
        prop_assert_eq!(plain(&parse(&read)), words(&wanted.join(" ")), "{}", read);
    }
}

fn any_document() -> impl Strategy<Value = String> {
    let tag = prop::sample::select(vec![
        "w:p",
        "w:r",
        "w:t",
        "w:tbl",
        "w:tr",
        "w:tc",
        "w:hyperlink",
        "w:pPr",
        "w:rPr",
        "w:b/",
        "w:i/",
        "w:strike/",
        "w:br/",
        "w:tab/",
        "w:numPr",
        "w:ilvl w:val=\"1\"/",
        "w:numId w:val=\"1\"/",
        "w:tcPr",
        "w:gridSpan w:val=\"3\"/",
        "w:vMerge/",
        "w:sdt",
        "w:sdtContent",
        "w:ins",
        "w:del",
        "w:fldChar w:fldCharType=\"begin\"/",
        "w:fldChar w:fldCharType=\"end\"/",
        "w:instrText",
        "w:pStyle w:val=\"Heading1\"/",
        "w:footnoteReference w:id=\"1\"/",
    ]);
    let node = prop_oneof![3 => tag.prop_map(|t| if t.ends_with('/') { format!("<{t}>") } else { format!("<{t}>\u{0}</{t}>") }), 1 => "[a-z*_#|1. -]{0,6}"];
    prop::collection::vec((node, any::<prop::sample::Index>()), 0..40).prop_map(|nodes| {
        let mut out = "\u{0}".to_owned();
        for (node, at) in nodes {
            let holes: Vec<usize> = out.match_indices('\u{0}').map(|(i, _)| i).collect();
            let hole = holes[at.index(holes.len())];
            out.insert_str(hole, &node);
        }
        out.replace('\u{0}', "")
    })
}

proptest! {
    #![proptest_config(Config { cases: 2000, rng_seed: RngSeed::Fixed(177), failure_persistence: None, ..Config::default() })]

    #[test]
    fn tags_in_any_order_never_stop_the_reader(body in any_document()) {
        if let Ok(read) = docx_to_markdown(&docx(&body)) {
            parse(&read.markdown);
        }
    }
}
