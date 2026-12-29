use std::io::{Cursor, Write as _};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const NAMES: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#;
const KIND: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn run(look: &str, text: &str) -> String {
    format!(r#"<w:r><w:rPr>{look}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn paragraph(look: &str, runs: &[String]) -> String {
    format!("<w:p><w:pPr>{look}</w:pPr>{}</w:p>", runs.concat())
}

fn heading(level: u8, text: &str) -> String {
    paragraph(&format!(r#"<w:pStyle w:val="Heading{level}"/>"#), &[run("", text)])
}

fn item(list: u8, level: u8, text: &str) -> String {
    paragraph(&format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{list}"/></w:numPr>"#), &[run("", text)])
}

fn row(cells: [&str; 3], look: &str) -> String {
    let cells: String = cells.iter().map(|cell| format!("<w:tc>{}</w:tc>", paragraph("", &[run(look, cell)]))).collect();
    format!("<w:tr>{cells}</w:tr>")
}

fn body(title: &str) -> String {
    [
        heading(1, title),
        paragraph(
            "",
            &[
                run("", "The north loop is "),
                run("<w:b/>", "open"),
                run("", " from May. Read "),
                format!(r#"<w:hyperlink r:id="link">{}</w:hyperlink>"#, run("", "the park rules")),
                run("", " before you set out, "),
                run("<w:i/>", "above all"),
                run("", " the part on fires."),
            ],
        ),
        heading(2, "What to bring"),
        item(1, 0, "Water, two litres each"),
        item(1, 0, "Warm clothes"),
        item(1, 1, "A hat"),
        item(1, 1, "Dry socks"),
        heading(2, "The way up"),
        item(2, 0, "Leave the car at the lower gate"),
        item(2, 0, "Follow the stream to the bridge"),
        item(2, 0, "Turn left at the old mill"),
        heading(2, "Loops"),
        format!(
            "<w:tbl>{}{}{}</w:tbl>",
            row(["Loop", "Length", "Climb"], "<w:b/>").replacen("<w:tr>", "<w:tr><w:trPr><w:tblHeader/></w:trPr>", 1),
            row(["North", "6.2 km", "640 m"], ""),
            row(["Ridge", "11.8 km", "910 m"], "")
        ),
        paragraph(
            "",
            &[r#"<w:r><w:drawing><wp:inline><wp:docPr id="1" name="Map" descr="The ridge in October"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="map"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#.to_owned()],
        ),
    ]
    .concat()
}

fn level(at: u8, format: &str) -> String {
    format!(r#"<w:lvl w:ilvl="{at}"><w:start w:val="1"/><w:numFmt w:val="{format}"/></w:lvl>"#)
}

pub fn word_report(title: &str, picture: &[u8]) -> Vec<u8> {
    let list = |id: u8, format: &str| format!(r#"<w:abstractNum w:abstractNumId="{id}">{}{}</w:abstractNum>"#, level(0, format), level(1, format));
    let used = |id: u8| format!(r#"<w:num w:numId="{id}"><w:abstractNumId w:val="{id}"/></w:num>"#);
    let relationship = |id: &str, kind: &str, target: &str, mode: &str| format!(r#"<Relationship Id="{id}" Type="{KIND}/{kind}" Target="{target}"{mode}/>"#);
    let parts: [(&str, Vec<u8>); 4] = [
        ("word/document.xml", format!("<w:document {NAMES}><w:body>{}</w:body></w:document>", body(title)).into_bytes()),
        ("word/numbering.xml", format!("<w:numbering {NAMES}>{}{}{}{}</w:numbering>", list(1, "bullet"), list(2, "decimal"), used(1), used(2)).into_bytes()),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{}{}{}</Relationships>"#,
                relationship("numbers", "numbering", "numbering.xml", ""),
                relationship("link", "hyperlink", "https://example.com/rules", r#" TargetMode="External""#),
                relationship("map", "image", "media/map.png", "")
            )
            .into_bytes(),
        ),
        ("word/media/map.png", picture.to_vec()),
    ];
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in parts {
        zip.start_file(name, SimpleFileOptions::default()).expect("a part starts");
        zip.write_all(&bytes).expect("a part is written");
    }
    zip.finish().expect("the file is finished").into_inner()
}
