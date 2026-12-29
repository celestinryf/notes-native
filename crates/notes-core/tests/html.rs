use std::fs;
use std::path::Path;
use std::sync::Arc;

use notes_core::disk::RealDisk;
use notes_core::html::{NoteHtml, Picture, body_html, export_file_name, html_document, note_html, save_html};
use notes_core::markdown::parse;
use notes_core::math_engine::MathEngine;
use notes_core::model::{Note, note_from};
use proptest::prelude::*;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

#[path = "support/faulty_disk.rs"]
mod faulty_disk;

use faulty_disk::{Faults, FaultyDisk};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\npicture one";
const PNG_URL: &str = "data:image/png;base64,iVBORw0KGgpwaWN0dXJlIG9uZQ==";
const JPG: &[u8] = b"\xff\xd8\xffpicture two";
const JPG_URL: &str = "data:image/jpeg;base64,/9j/cGljdHVyZSB0d28=";

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<(String, String)>,
    documents: Vec<Document>,
}

#[derive(Deserialize)]
struct Document {
    title: String,
    body: String,
    css: String,
    start: String,
    length: usize,
    sha256: String,
}

fn fixture() -> Fixture {
    #[derive(Deserialize)]
    struct WithSource {
        #[serde(flatten)]
        fixture: Fixture,
    }
    serde_json::from_str::<WithSource>(include_str!("fixtures/html.json")).expect("the HTML fixture reads").fixture
}

fn drawn(markdown: &str) -> String {
    body_html(&parse(markdown), MathEngine::shared(), &mut |_| None)
}

fn note(title: &str, body: &str, file: Option<&Path>) -> Note {
    let raw = json!({
        "id": "n",
        "title": title,
        "body": body,
        "filePath": file.map(|f| f.to_string_lossy().into_owned()),
        "fileKind": file.map(|_| "text"),
    });
    note_from(raw.as_object().expect("an object"), 0)
}

fn exported(note: &Note, vault_root: Option<&Path>) -> NoteHtml {
    note_html(note, vault_root, Path::new(""), &RealDisk, MathEngine::shared())
}

fn sources(html: &str) -> Vec<&str> {
    html.split("<img src=\"").skip(1).filter_map(|rest| rest.split('"').next()).collect()
}

fn first_difference(theirs: &str, ours: &str) -> Option<String> {
    if theirs == ours {
        return None;
    }
    let same = theirs.chars().zip(ours.chars()).take_while(|(a, b)| a == b).count();
    let around = |html: &str| html.chars().skip(same.saturating_sub(40)).take(160).collect::<String>();
    Some(format!("  notes-app: {:?}\n  port:      {:?}", around(theirs), around(ours)))
}

#[test]
fn the_writer_gives_the_html_notes_app_renders() {
    let fixture = fixture();
    assert!(fixture.cases.len() > 1000, "{} cases", fixture.cases.len());
    let wrong: Vec<String> = fixture.cases.iter().filter_map(|(text, html)| first_difference(html, &drawn(text)).map(|at| format!("{text:?}\n{at}"))).collect();
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), fixture.cases.len(), wrong[..wrong.len().min(8)].join("\n"));
}

#[test]
fn the_page_around_the_note_is_notes_apps_with_formula_styles_only_when_needed() {
    for d in fixture().documents {
        let page = html_document(&d.title, &d.body, &d.css);
        assert_eq!(page.get(..d.start.len()), Some(d.start.as_str()), "{}", d.title);
        assert_eq!(page.len(), d.length, "{}", d.title);
        let sha256: String = Sha256::digest(page.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(sha256, d.sha256, "{}", d.title);
    }
}

#[test]
fn alt_text_keeps_the_entities_code_and_formulas_that_notes_app_drops_so_a_screen_reader_reads_every_word() {
    for (label, alt) in [
        ("a *b* `c` d", "a b c d"),
        ("&copy; 2026", "© 2026"),
        ("\\*star\\*", "*star*"),
        ("half $x^2$ and \\$5", "half $x^2$ and $5"),
        ("[a](u) ![b](v.png)", "a b"),
        ("- not a list", "- not a list"),
        ("\"quoted\"", "&quot;quoted&quot;"),
    ] {
        assert_eq!(drawn(&format!("![{label}](p.png)")), format!("<p><img src=\"p.png\" alt=\"{alt}\"></p>\n"), "{label}");
    }
}

struct Trip {
    dir: TempDir,
}

impl Trip {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a folder");
        fs::create_dir_all(dir.path().join("vault/trips/attachments")).expect("folders");
        fs::write(dir.path().join("vault/trips/one.png"), PNG).expect("a picture");
        fs::write(dir.path().join("vault/trips/attachments/two words.jpg"), JPG).expect("a picture");
        fs::write(dir.path().join("vault/map.png"), PNG).expect("a picture");
        Self { dir }
    }

    fn vault(&self) -> std::path::PathBuf {
        self.dir.path().join("vault")
    }

    fn note(&self, body: &str) -> Note {
        note("Trip", body, Some(&self.vault().join("trips/Trip.md")))
    }

    fn html(&self, body: &str) -> NoteHtml {
        exported(&self.note(body), Some(&self.vault()))
    }
}

#[test]
fn two_local_pictures_go_into_the_file_and_a_missing_one_stays_a_link_and_is_named() {
    let trip = Trip::new();
    let html = trip.html("![one](one.png \"First\")\n\n![two](attachments/two%20words.jpg) ![again](one.png)\n\n![gone](attachments/gone.png) ![gone](attachments/gone.png)");
    assert_eq!(sources(&html.text), [PNG_URL, JPG_URL, PNG_URL, "attachments/gone.png", "attachments/gone.png"]);
    assert!(html.text.contains("alt=\"one\" title=\"First\">"), "{}", html.text);
    assert_eq!(html.left_out, ["gone.png"]);
}

#[test]
fn a_picture_with_spaces_in_its_path_and_a_raw_img_tag_go_into_the_file_too() {
    let trip = Trip::new();
    let html = trip.html("![two](attachments/two words.jpg) <img src=\"one.png\" width=\"300\" onerror=\"x()\"> <img alt=\"no source\">\n\n<img src='map.png'>");
    assert_eq!(sources(&html.text), [JPG_URL, PNG_URL, "map.png"]);
    assert!(html.text.contains(&format!("<img src=\"{PNG_URL}\" width=\"300\">")), "{}", html.text);
    assert_eq!(html.left_out, ["map.png"], "a relative path starts at the note's folder");
}

#[test]
fn embedded_pictures_are_found_in_the_vault_with_their_size_and_a_missing_one_stays_a_wiki_link() {
    let trip = Trip::new();
    let html = trip.html("![[map.png|300x200]] ![[two words.jpg|The bay]] ![[nowhere.png]] ![[Other note]]");
    assert!(html.text.contains(&format!("<img src=\"{PNG_URL}\" alt=\"map.png\" width=\"300\" height=\"200\">")), "{}", html.text);
    assert!(html.text.contains(&format!("<img src=\"{JPG_URL}\" alt=\"The bay\">")), "{}", html.text);
    assert!(html.text.contains("<a data-wikilink=\"nowhere.png\" data-embed=\"\">nowhere.png</a>"), "{}", html.text);
    assert_eq!(html.left_out, ["nowhere.png"], "an embedded note is no picture");
}

#[test]
fn web_pictures_stay_links_and_are_not_reported() {
    let trip = Trip::new();
    let html = trip.html("![w](https://example.com/a.png) ![d](data:image/png;base64,AA==)");
    assert_eq!(sources(&html.text), ["https://example.com/a.png", "data:image/png;base64,AA=="]);
    assert!(html.left_out.is_empty(), "{:?}", html.left_out);
}

#[test]
fn an_attached_picture_goes_into_the_file_and_a_missing_one_is_named() {
    let dir = tempfile::tempdir().expect("a folder");
    fs::write(dir.path().join("two words.jpg"), JPG).expect("a picture");
    fs::write(dir.path().join("secret.txt"), "text").expect("a file");
    let body = "![](attachment://two%20words.jpg) ![](attachment://gone.png) ![](attachment://secret.txt) ![](attachment://..%2Fout.png)";
    let html = note_html(&note("Trip", body, None), None, dir.path(), &RealDisk, MathEngine::shared());
    assert!(html.text.contains(JPG_URL), "{}", html.text);
    assert_eq!(html.left_out, ["gone.png", "secret.txt", "attachment://..%2Fout.png"]);
}

#[test]
fn a_picture_that_cannot_be_read_stays_a_link() {
    let trip = Trip::new();
    let faults = Arc::new(Faults::default());
    faults.byte_reads.store(true, std::sync::atomic::Ordering::SeqCst);
    let html = note_html(&trip.note("![one](one.png)"), None, Path::new(""), &FaultyDisk(faults), MathEngine::shared());
    assert_eq!(sources(&html.text), ["one.png"]);
    assert_eq!(html.left_out, ["one.png"]);
}

#[test]
fn a_file_that_is_no_picture_never_goes_into_the_page() {
    let trip = Trip::new();
    fs::write(trip.vault().join("trips/secret.txt"), "a private key").expect("a file");
    fs::create_dir(trip.vault().join("trips/folder.png")).expect("a folder");
    let html = trip.html("![k](secret.txt) ![f](folder.png) ![s](//server/share/a.png)\n\n<img src=\"secret.txt\">");
    assert_eq!(sources(&html.text), ["secret.txt", "folder.png", "secret.txt"]);
    assert!(html.text.contains("<img alt=\"s\">"), "{}", html.text);
    assert!(!html.text.contains("YSBwcml2YXRl"), "the text of the file is not in the page");
    assert_eq!(html.left_out, ["secret.txt", "folder.png", "//server/share/a.png"]);
}

#[test]
fn a_note_without_a_file_has_no_folder_to_look_in() {
    let html = exported(&note("Loose", "![one](one.png) ![[one.png]] ![d](data:image/png;base64,AA==)", None), None);
    assert_eq!(sources(&html.text), ["one.png", "data:image/png;base64,AA=="]);
    assert_eq!(html.left_out, ["one.png"]);
}

#[test]
fn the_saved_file_keeps_its_pictures_after_it_moves_to_another_folder() {
    let trip = Trip::new();
    let html = trip.html("---\ntags: [a]\n---\n# Bay\n\n![one](one.png) ![[map.png]] [[Plan]] $x$");
    assert!(html.left_out.is_empty(), "{:?}", html.left_out);
    let saved = trip.dir.path().join("Trip.html");
    save_html(&RealDisk, &saved, &html.text).expect("saved");
    let elsewhere = tempfile::tempdir().expect("another folder");
    let moved = elsewhere.path().join("Trip.html");
    fs::rename(&saved, &moved).or_else(|_| fs::copy(&saved, &moved).map(drop)).expect("moved");
    let trip_folder = trip.dir.path().to_string_lossy().into_owned();
    drop(trip);
    let page = fs::read_to_string(&moved).expect("the page");
    assert_eq!(sources(&page), [PNG_URL, PNG_URL]);
    assert!(!page.contains(&trip_folder) && !page.contains("file:") && !page.contains("url(fonts/"), "nothing in the page points at this computer's files");
    assert!(page.contains("<title>Trip</title>") && page.contains("<body><h1>Trip</h1>\n<h1>Bay</h1>\n"), "{page}");
}

#[test]
fn a_note_with_a_formula_brings_the_formula_styles_and_one_without_does_not() {
    let with = exported(&note("Physics", "Energy $E = mc^2$", None), None).text;
    assert!(with.contains("<span class=\"katex\">") && with.contains("@font-face") && with.contains("url(data:font/woff2;base64,"));
    let without = exported(&note("Plain", "It costs \\$5", None), None).text;
    assert!(!without.contains("katex") && !without.contains("@font-face"), "{without}");
}

#[test]
fn a_formula_the_engine_gives_up_on_stays_as_its_source() {
    let stopped = MathEngine::with_limits(notes_core::math_engine::Limits { memory: 1, ..Default::default() });
    let html = body_html(&parse("$a < b$\n\n$$\nc\n$$"), &stopped, &mut |_| None);
    assert_eq!(html, "<p><code>$a &lt; b$</code></p>\n<div class=\"math-block\"><code>$$\nc\n$$</code></div>\n");
}

#[test]
fn a_text_file_keeps_its_lines_and_its_tags_as_text() {
    let file = note("page.html", "<b>one</b>\n  two *three*", Some(Path::new("/notes/page.html")));
    let page = exported(&file, None).text;
    assert!(page.contains("<pre><code>&lt;b&gt;one&lt;/b&gt;\n  two *three*</code></pre>"), "{page}");
}

#[test]
fn a_failed_write_leaves_the_old_file_and_no_partial_one() {
    let dir = tempfile::tempdir().expect("a folder");
    let file = dir.path().join("Plan.html");
    fs::write(&file, "the earlier page").expect("an earlier page");
    let faults = Arc::new(Faults::default());
    faults.writes.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(save_html(&FaultyDisk(faults), &file, "the new page").is_err());
    assert_eq!(fs::read_to_string(&file).expect("still there"), "the earlier page");

    let taken = dir.path().join("Folder.html");
    fs::create_dir(&taken).expect("a folder with that name");
    fs::write(taken.join("inside.txt"), "kept").expect("a file in it");
    assert!(save_html(&RealDisk, &taken, "the new page").is_err(), "a folder is not replaced");
    let mut names: Vec<String> = fs::read_dir(dir.path()).expect("the folder").map(|e| e.expect("an entry").file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["Folder.html", "Plan.html"]);
    assert!(save_html(&RealDisk, &dir.path().join("no/such/folder/Plan.html"), "x").is_err());

    save_html(&RealDisk, &file, "the new page").expect("saved");
    assert_eq!(fs::read_to_string(&file).expect("the page"), "the new page");
}

#[test]
fn the_file_is_named_after_the_note() {
    assert_eq!(export_file_name(&note("Plan: a/b?", "", None)), "Plan ab.html");
    assert_eq!(export_file_name(&note("", "# First line\ntext", None)), "First line.html");
    assert_eq!(export_file_name(&note("", "", None)), "Untitled.html");
}

#[test]
fn raw_tags_that_only_shape_text_are_kept_bare_and_the_rest_leave_their_text() {
    for (markdown, html) in [
        ("a <u>b</u> <MARK class=\"x\">c</MARK><br/>d", "<p>a <u>b</u> <mark>c</mark><br>d</p>\n"),
        ("<span style=\"color:red\">red</span> <font size=7>big</font>", "<p>red big</p>\n"),
        ("<b>never closed", "<p>never closed</p>\n"),
        ("closed only</b> <b><i>crossed</b></i>", "<p>closed only <b>crossed</b></p>\n"),
        ("*in <b>one* out</b>", "<p><em>in one</em> out</p>\n"),
        ("<div>in a line</div> x", "<div>in a line</div> x"),
        ("x<div>in a line</div>y", "<p>x in a line y</p>\n"),
        ("<!-- hidden --> shown", " shown"),
        ("a <!-- hidden --> b", "<p>a  b</p>\n"),
        ("<a href=\"https://example.com/?a=1&amp;b=2\" target=_blank>site</a>", "<p><a href=\"https://example.com/?a=1&amp;b=2\">site</a></p>\n"),
        ("<details open>\n<summary>More</summary>\n\ntext **bold**\n\n</details>", "<details open=\"\">\n<summary>More</summary>\n<p>text <strong>bold</strong></p>\n</details>"),
        ("<table><tr><td colspan=\"2\" onclick=\"x\">a & b</td></tr></table>", "<table><tr><td colspan=\"2\">a & b</td></tr></table>"),
        ("- <b>one</b>\n- two", "<ul>\n<li><b>one</b></li>\n<li>two</li>\n</ul>\n"),
        ("[go](#later)\n\n<h2 id=\"later\" class=\"x\">Later</h2>", "<p><a href=\"#later\">go</a></p>\n<h2 id=\"later\">Later</h2>"),
    ] {
        assert_eq!(drawn(markdown), html, "{markdown}");
    }
}

#[test]
fn raw_tags_whose_end_html_lets_people_leave_out_are_ended_so_no_words_run_together() {
    for (markdown, html) in [
        ("<table>\n<tr><td>Rent<td>900\n<tr><td>Food\n</table>", "<table>\n<tr><td>Rent</td><td>900\n</td></tr><tr><td>Food\n</td></tr></table>"),
        ("<ul><li>milk<li>eggs<ul><li>six</ul><li>tea</ul>", "<ul><li>milk</li><li>eggs<ul><li>six</li></ul></li><li>tea</li></ul>"),
        ("<p>one<p>two", "<p>one</p><p>two</p>"),
        ("<p>one<div>two</div>", "<p>one</p><div>two</div>"),
        ("<dl><dt>a<dd><b>b<dt>c</dl>", "<dl><dt>a</dt><dd>b</dd><dt>c</dt></dl>"),
        ("<center>one</center><center>two</center>", "<center>one</center><center>two</center>"),
        ("<form><option>one</option><option>two</option></form>", "  one  two  "),
        ("<table><tr><td>Rent</td><td>900</td></tr>", "<table><tr><td>Rent</td><td>900</td></tr></table>"),
        ("<tr><td>Rent</td><td>900</td></tr>", "  Rent  900  "),
        ("x Rent</br>Food", "<p>x Rent<br>Food</p>\n"),
        ("<p align=\"center\"><a href=\"https://example.com\"><h1>Title</h1></a></p>", "<p><a href=\"https://example.com\"><h1>Title</h1></a></p>"),
        ("<dialog>one</dialog><dialog>two</dialog>", " one  two "),
        ("<div>if a <? b>then words</div>", "<div>if a then words</div>"),
        ("<script>if (a<b) go()</script>\n\n<table><tr><td>Rent</td></tr></table>", "\n<table><tr><td>Rent</td></tr></table>"),
        ("<div><li>one<script>\"<li>\"</script></div>", "<div><li>one</li></div>"),
    ] {
        assert_eq!(drawn(markdown), html, "{markdown}");
    }
}

#[test]
fn only_a_script_or_style_block_loses_its_text_because_notes_app_would_drop_words_a_person_wrote() {
    for (markdown, html) in [
        ("<div><script>let a = 1;</script><style>b{}</style>kept</div>", "<div>kept</div>"),
        ("The <title> tag names a page, and **this matters** until </title>.", "<p>The   tag names a page, and <strong>this matters</strong> until  .</p>\n"),
        ("Put <script> first and </script> last", "<p>Put  first and  last</p>\n"),
        ("<textarea>kept words</textarea> <svg><text>Label</text></svg>", "kept words  Label "),
        ("<iframe src=\"https://example.com\">fallback</iframe>", "fallback"),
    ] {
        assert_eq!(drawn(markdown), html, "{markdown}");
    }
}

#[test]
fn a_picture_address_that_reaches_another_program_or_computer_is_left_out() {
    for (markdown, html) in [
        ("![s](//server/share/a.png)", "<p><img alt=\"s\"></p>\n"),
        ("x <img src=\"javascript:alert(1)\" alt=\"j\">", "<p>x <img alt=\"j\"></p>\n"),
        ("x <img src=\"java\tscript:alert(1)\">", "<p>x <img></p>\n"),
        ("x <img src=\"\\\\server\\share\\a.png\">", "<p>x <img></p>\n"),
        ("x <img src=\"/&#9;/server/a.png\">", "<p>x <img></p>\n"),
        ("x <img src=\"file://server/share/a.png\">", "<p>x <img></p>\n"),
        ("x <img src=\"data:text/html,y\">", "<p>x <img></p>\n"),
        ("![w](https://example.com/a.png) ![r](../a.png)", "<p><img src=\"https://example.com/a.png\" alt=\"w\"> <img src=\"../a.png\" alt=\"r\"></p>\n"),
    ] {
        assert_eq!(drawn(markdown), html, "{markdown}");
    }
}

#[test]
fn nothing_in_a_note_can_run_when_the_page_opens() {
    for markdown in [
        "<script>alert(1)</script>",
        "text <script>alert(1)</script> text",
        "<script src=\"https://example.com/x.js\"></script>",
        "<SCRIPT\n>alert(1)</SCRIPT\n>",
        "<script>alert(1)",
        "<div><script>alert(1)</script></div>",
        "<img src=\"x.png\" onerror=\"alert(1)\">",
        "<img src=x.png onerror=alert(1)//",
        "<img src=\"x.png\"onload='alert(1)'>",
        "<iframe src=\"https://example.com\"></iframe>",
        "<svg onload=\"alert(1)\"><script>alert(1)</script></svg>",
        "<a href=\"javascript:alert(1)\">x</a>",
        "<a href=\"&#106;avascript:alert(1)\">x</a>",
        "<a href=\" java\nscript:alert(1)\">x</a>",
        "<a href='data:text/html,<script>alert(1)</script>'>x</a>",
        "[x](javascript:alert(1)) <javascript:alert(1)>",
        "[x](&#x6A;avascript:alert(1))",
        "<b title='\"><script>alert(1)</script>'>x</b>",
        "<abbr title='\"><script>alert(1)</script>'>x</abbr>",
        "<style>@import url(https://example.com/x.css);</style>",
        "<meta http-equiv=\"refresh\" content=\"0;url=https://example.com\"><base href=\"https://example.com\"><link rel=stylesheet href=x.css>",
        "<form action=\"https://example.com\"><input name=a><button>go</button></form>",
        "$\\href{javascript:alert(1)}{x}$ $\\htmlData{x=y}{z}$",
        "[[\"><script>alert(1)</script>]] ![[\"onerror=alert(1) x.png]]",
        "```\"><script>\nx\n```",
    ] {
        check_safe(markdown);
    }
}

fn check_safe(markdown: &str) {
    let html = drawn(markdown);
    let mut open: Vec<String> = Vec::new();
    let mut rest = html.as_str();
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        let mut quoted = false;
        let end = rest.find(|c| {
            quoted ^= c == '"';
            c == '>' && !quoted
        });
        let tag = &rest[..end.unwrap_or_else(|| panic!("a tag with no end in {html:?} from {markdown:?}"))];
        rest = &rest[tag.len() + 1..];
        let mut parts = tag.split('"');
        let outside: String = parts.by_ref().step_by(2).collect();
        let name = outside.split_whitespace().next().unwrap_or("").to_owned();
        assert!(!["script", "iframe", "style", "meta", "base", "link", "form", "object", "embed"].contains(&name.trim_start_matches('/')), "<{tag}> in {html:?} from {markdown:?}");
        assert!(!outside.split_whitespace().skip(1).any(|attribute| attribute.starts_with("on")), "<{tag}> in {html:?} from {markdown:?}");
        if name == "img" {
            assert!(!tag.contains("src=\"javascript:") && !tag.contains("src=\"//"), "<{tag}> from {markdown:?}");
        }
        if name == "a" {
            assert!(!tag.to_lowercase().replace(char::is_whitespace, "").contains("href=\"javascript:") && !tag.contains("href=\"data:"), "<{tag}> from {markdown:?}");
        }
        if let Some(closed) = name.strip_prefix('/') {
            assert_eq!(open.pop().as_deref(), Some(closed), "crossed tags in {html:?} from {markdown:?}");
        } else if !["br", "hr", "img", "input", "wbr"].contains(&name.as_str()) && !tag.ends_with('/') {
            open.push(name);
        }
    }
    assert!(open.is_empty(), "{open:?} stay open in {html:?} from {markdown:?}");
}

const RAW: &[&str] = &[
    "<b>",
    "</b>",
    "<i>",
    "</i>",
    "<div>",
    "<ul>",
    "</ul>",
    "<li>",
    "<td>",
    "<tr>",
    "</tr>",
    "<dd>",
    "<img src=\"//h/a.png\">",
    "<img src=\"javascript:x\">",
    "</div>",
    "<p>",
    "</p>",
    "<script>",
    "</script>",
    "<style>",
    "</style>",
    "<table>",
    "</table>",
    "<img src=\"a.png\" onload=\"x\">",
    "<br>",
    "<a href=\"javascript:x\">",
    "<a href='https://example.com'>",
    "</a>",
    "<!--",
    "-->",
    "<",
    ">",
    "\"",
    "'",
    "&lt;",
    "&#60;",
    "\n",
    "\n\n",
    " ",
    "word",
    "*",
    "**",
    "- ",
    "> ",
    "`",
    "```\n",
    "# ",
    "[x](y)",
    "[[\"a>b\"]]",
    "| a | b |\n| - | - |\n",
    "$x$",
    "<details>",
    "</details>",
    "<svg onload=x>",
    "</svg>",
    "<B",
    "=",
    "/",
    "on",
];

proptest! {
    #![proptest_config(ProptestConfig { cases: 600, ..ProptestConfig::default() })]

    #[test]
    fn any_mix_of_tags_and_marks_gives_well_formed_html_that_runs_nothing(picks in proptest::collection::vec(0..RAW.len(), 0..24)) {
        let markdown: String = picks.into_iter().map(|i| RAW[i]).collect();
        check_safe(&markdown);
    }
}

#[test]
fn the_writer_asks_for_each_picture_once_in_reading_order() {
    let mut asked = Vec::new();
    let html = body_html(&parse("![a](a.png) ![[b.png]] ![[Plan]] <img src=\"c.png\">"), MathEngine::shared(), &mut |picture| {
        let (kind, name) = match picture {
            Picture::Src(src) => ("src", src),
            Picture::Embed(name) => ("embed", name),
        };
        asked.push(format!("{kind} {name}"));
        Some(format!("found:{name}"))
    });
    assert_eq!(asked, ["src a.png", "embed b.png", "src c.png"]);
    assert_eq!(sources(&html), ["found:a.png", "found:b.png", "found:c.png"]);
}
