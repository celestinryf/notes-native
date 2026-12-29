use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use notes_core::attachments::{
    ATTACHMENT_SCHEME, ATTACHMENTS_DIR, Attached, IS_A_FOLDER, NO_LONGER_THERE, NOT_AN_ATTACHMENT, append_links, attach_file, attached_name_parts, attachment_missing,
    attachment_name, find_attachment, insert_links, is_attachment_link, numbered, place_links,
};
use notes_core::disk::{ASIDE_PREFIX, RealDisk};
use notes_core::front_matter::split_front_matter;
use notes_core::history::MAX_PICTURE_BYTES;
use notes_core::markdown::{Block, BlockKind, Inline, InlineKind, parse};
use notes_core::store::Store;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde::Deserialize;

#[path = "support/faulty_disk.rs"]
mod faulty_disk;

use faulty_disk::{Faults, FaultyDisk};

#[derive(Deserialize)]
struct Fixture {
    attached: Vec<AttachedCase>,
    opened: Vec<OpenedCase>,
}

#[derive(Deserialize)]
struct AttachedCase {
    file: String,
    copies: Vec<Copy>,
}

#[derive(Deserialize)]
struct Copy {
    name: String,
    href: String,
    label: String,
    opens: bool,
}

#[derive(Deserialize)]
struct OpenedCase {
    href: String,
    name: Option<String>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/attachments.json")).expect("the fixture")
}

fn shown(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|i| match &i.kind {
            InlineKind::Text { text } => text.clone(),
            InlineKind::EscapedDollar => "$".to_owned(),
            other => panic!("{other:?} in a label"),
        })
        .collect()
}

fn links_in(markdown: &str) -> Vec<(String, String)> {
    fn walk(blocks: &[Block], out: &mut Vec<(String, String)>) {
        for block in blocks {
            for inline in &block.inlines {
                inline.walk(&mut |i| {
                    if let InlineKind::Link { href, .. } = &i.kind {
                        out.push((href.clone(), shown(&i.children)));
                    }
                });
            }
            walk(&block.children, out);
        }
    }
    let mut out = Vec::new();
    walk(&parse(markdown), &mut out);
    out
}

#[test]
fn both_apps_give_the_same_file_the_same_name_and_link() {
    let fixture = fixture();
    assert_eq!(fixture.attached.len(), 600);
    for case in &fixture.attached {
        let (stem, dot_ext) = attached_name_parts(&case.file);
        for (n, theirs) in case.copies.iter().enumerate() {
            let ours = Attached::named(numbered(&stem, dot_ext, n + 1));
            assert_eq!((&ours.name, &ours.href), (&theirs.name, &theirs.href), "{:?}", case.file);
            assert_eq!(links_in(&ours.link()), [(theirs.href.clone(), theirs.label.clone())], "{:?} is written as {}", case.file, ours.link());
            let backslash = theirs.name.contains('\\');
            assert_eq!(attachment_name(&ours.href).is_some(), theirs.opens && !backslash, "{:?}", ours.href);
        }
    }
    assert!(fixture.attached.iter().any(|case| case.copies.iter().any(|c| !c.opens)), "some names make a link that notes-app itself refuses to open");
}

#[test]
fn both_apps_read_the_same_name_from_a_link_except_for_names_that_are_unsafe_on_windows() {
    let mut refused_here = Vec::new();
    for case in fixture().opened {
        let ours = attachment_name(&case.href);
        if ours != case.name {
            assert_eq!(ours, None, "{}", case.href);
            refused_here.push(case.href);
        }
    }
    assert_eq!(
        refused_here,
        ["attachment://..%5Cnotes.json", "attachment://a%5Cb.pdf", "attachment://CON.txt", "attachment://nul"],
        "a backslash is a separator and CON a device on Windows"
    );
}

struct Place {
    dir: tempfile::TempDir,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a scratch folder");
        fs::create_dir_all(dir.path().join("Downloads")).expect("the downloads");
        fs::write(dir.path().join("notes.json"), "{}").expect("the library");
        Self { dir }
    }

    fn attachments(&self) -> PathBuf {
        self.dir.path().join(ATTACHMENTS_DIR)
    }

    fn outside(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join("Downloads").join(name);
        fs::write(&path, bytes).expect("the file");
        path
    }

    fn attach(&self, source: &Path) -> std::io::Result<Attached> {
        attach_file(&RealDisk, &self.attachments(), source)
    }

    fn find(&self, href: &str) -> Result<PathBuf, String> {
        find_attachment(&RealDisk, &self.attachments(), href)
    }

    fn kept(&self) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(self.attachments()).map(|d| d.filter_map(Result::ok).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        names.sort();
        names
    }
}

#[test]
fn the_folder_for_attached_files_is_in_the_library_folder() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let attachments = Store::new(dir.path()).attachments();
    assert_eq!(attachments.dir, dir.path().join("attachments"));
    let source = dir.path().join("a.pdf");
    fs::write(&source, "%PDF-1.7").expect("the file");
    let attached = attachments.attach(&source).expect("attached");
    assert_eq!(attachments.find(&attached.href), Ok(dir.path().join("attachments").join("a.pdf")));
}

#[test]
fn a_file_is_copied_whole_and_a_taken_name_gets_a_number() {
    let place = Place::new();
    let first = place.outside("Plan 🎉.pdf", b"%PDF-1.7 first");
    let attached = place.attach(&first).expect("attached");
    assert_eq!(attached, Attached { name: "Plan 🎉.pdf".to_owned(), href: "attachment://Plan%20%F0%9F%8E%89.pdf".to_owned() });
    fs::write(&first, b"%PDF-1.7 second").expect("a newer file");
    let again = place.attach(&first).expect("attached again");
    assert_eq!(again.name, "Plan 🎉 2.pdf");
    assert_eq!(fs::read(place.find(&attached.href).expect("the first")).expect("bytes"), b"%PDF-1.7 first");
    assert_eq!(fs::read(place.find(&again.href).expect("the second")).expect("bytes"), b"%PDF-1.7 second");
    assert_eq!(fs::read(&first).expect("the original"), b"%PDF-1.7 second", "the original stays where it was");
}

#[test]
fn an_empty_file_and_a_file_larger_than_any_picture_are_attached_as_notes_app_does() {
    let place = Place::new();
    let empty = place.attach(&place.outside("empty.txt", b"")).expect("an empty file");
    assert_eq!(fs::metadata(place.find(&empty.href).expect("the copy")).expect("metadata").len(), 0);
    let big = place.outside("film.mkv", b"");
    fs::File::options().write(true).open(&big).expect("the file").set_len(MAX_PICTURE_BYTES + 1).expect("a large file");
    let film = place.attach(&big).expect("notes-app has no size limit for attached files");
    assert_eq!(fs::metadata(place.find(&film.href).expect("the copy")).expect("metadata").len(), MAX_PICTURE_BYTES + 1);
}

#[test]
fn a_folder_a_file_that_is_gone_and_a_name_no_link_can_hold_are_refused_before_anything_is_written() {
    let place = Place::new();
    let folder = place.dir.path().join("Downloads");
    assert_eq!(place.attach(&folder).expect_err("a folder").to_string(), IS_A_FOLDER);
    assert_eq!(place.attach(&folder.join("gone.pdf")).expect_err("no file").to_string(), NO_LONGER_THERE);
    assert!(!place.attachments().exists());
}

#[cfg(unix)]
#[test]
fn a_name_whose_link_neither_app_would_open_is_refused() {
    let place = Place::new();
    for name in ["scan.pdf ", "scan.", "scan.a:b"] {
        assert_eq!(place.attach(&place.outside(name, b"x")).expect_err("no link").to_string(), notes_core::attachments::NAME_CANNOT_BE_LINKED, "{name:?}");
    }
    assert!(!place.attachments().exists());
}

#[test]
fn an_attach_that_fails_leaves_no_file_and_no_new_folder_behind() {
    let place = Place::new();
    let faults = Arc::<Faults>::default();
    let disk = FaultyDisk(Arc::clone(&faults));
    let source = place.outside("report.pdf", b"%PDF-1.7");
    faults.file_writes.store(true, Ordering::SeqCst);
    attach_file(&disk, &place.attachments(), &source).expect_err("the copy fails");
    assert!(!place.attachments().exists(), "a folder made for the copy goes again");
    faults.file_writes.store(false, Ordering::SeqCst);
    *faults.refused_moves.lock().expect("faults") = Some("report");
    attach_file(&disk, &place.attachments(), &source).expect_err("the copy cannot take its name");
    assert!(!place.attachments().exists(), "the copy is removed with its folder");
    fs::create_dir(place.attachments()).expect("the folder");
    attach_file(&disk, &place.attachments(), &source).expect_err("the copy cannot take its name");
    assert_eq!((place.attachments().is_dir(), place.kept()), (true, Vec::new()));
    *faults.refused_moves.lock().expect("faults") = None;
    assert_eq!(attach_file(&disk, &place.attachments(), &source).expect("attached").name, "report.pdf");
}

#[test]
fn a_copy_that_an_earlier_run_never_finished_is_cleared_away() {
    let place = Place::new();
    fs::create_dir(place.attachments()).expect("the folder");
    let earlier = format!("{ASIDE_PREFIX}{}-1-0", std::process::id() + 1);
    let running = format!("{ASIDE_PREFIX}{}-1-0", std::process::id());
    for name in [&earlier, &running] {
        fs::write(place.attachments().join(name), "%PDF").expect("half a copy");
    }
    place.attach(&place.outside("a.pdf", b"%PDF-1.7")).expect("attached");
    assert_eq!(place.kept(), [running, "a.pdf".to_owned()]);
}

#[test]
fn a_link_never_leads_out_of_the_attachment_folder() {
    let place = Place::new();
    fs::create_dir_all(place.attachments().join("sub")).expect("the folder");
    fs::write(place.attachments().join("sub").join("deep.pdf"), "x").expect("a file in a subfolder");
    let absolute = place.dir.path().join("notes.json").to_string_lossy().into_owned();
    let encoded = notes_core::js::encode_uri_component(&absolute);
    for href in [
        "attachment://../notes.json",
        "attachment://..%2Fnotes.json",
        "attachment://%2e%2e%2Fnotes.json",
        "attachment://%2e%2e%5Cnotes.json",
        "attachment://..",
        "attachment://sub/deep.pdf",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain([format!("{ATTACHMENT_SCHEME}{absolute}"), format!("{ATTACHMENT_SCHEME}{encoded}"), "attachment://CON.txt".to_owned(), "attachment://".to_owned()])
    {
        assert_eq!(place.find(&href), Err(NOT_AN_ATTACHMENT.to_owned()), "{href}");
    }
    assert_eq!(place.find("attachment://sub"), Err(attachment_missing("sub")), "a folder is not an attached file");
    assert_eq!(place.find("attachment://Plan%20%F0%9F%8E%89.pdf"), Err("Attachment not found: Plan 🎉.pdf".to_owned()));
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_in_the_folder_that_leads_out_of_it_is_not_followed_unlike_notes_app() {
    let place = Place::new();
    fs::create_dir_all(place.attachments()).expect("the folder");
    std::os::unix::fs::symlink(place.dir.path().join("notes.json"), place.attachments().join("report.json")).expect("a symlink");
    assert!(place.attachments().join("report.json").exists());
    assert_eq!(place.find("attachment://report.json"), Err(attachment_missing("report.json")));
}

#[test]
fn only_the_attachment_scheme_is_an_attachment_link() {
    assert!(is_attachment_link("attachment://a.pdf") && is_attachment_link("ATTACHMENT://a.pdf"));
    assert!(!is_attachment_link("attachment:a.pdf") && !is_attachment_link("https://attachment://a.pdf") && !is_attachment_link("attachments/a.pdf"));
}

fn attached(names: &[&str]) -> Vec<Attached> {
    names.iter().map(|n| Attached::named((*n).to_owned())).collect()
}

const A: &str = "[📎 a.pdf](attachment://a.pdf)";

fn placed(marked: &str) -> String {
    let at = marked.find('|').expect("a caret");
    let text = marked.replacen('|', "", 1);
    place_links(&text, at, &attached(&["a.pdf"])).apply(&text).replace(A, "@")
}

#[test]
fn links_go_in_at_the_caret_with_a_space_on_either_side() {
    let files = attached(&["a.pdf", "b c.zip"]);
    let links = format!("{A} [📎 b c.zip](attachment://b%20c.zip) ");
    let edit = insert_links("See", 3, &files);
    assert_eq!(edit.apply("See"), format!("See {links}"));
    assert_eq!(edit.selection, "See ".len() + links.len().."See ".len() + links.len());
    assert_eq!(place_links("See", 3, &files), edit);
    assert_eq!(placed("|"), "@ ");
    assert_eq!(placed("one\n|two"), "one\n@ two");
    assert_eq!(placed("- one\n- |"), "- one\n- @ ");
}

#[test]
fn links_stay_out_of_links_pictures_code_formulas_and_marks() {
    for (at, want) in [
        ("[|see](https://a.b) now", "@ [see](https://a.b) now"),
        ("[se|e](https://a.b) now", "[see](https://a.b) @  now"),
        ("[[Pla|n]] now", "[[Plan]] @  now"),
        ("![x](y.p|ng) now", "![x](y.png) @  now"),
        ("`cod|e` now", "`code` @  now"),
        ("$x^2|$ now", "$x^2$ @  now"),
        ("Read **this|**", "Read **this** @ "),
        ("**|this** now", "@ **this** now"),
        ("**[see](u|)**", "**[see](u)** @ "),
        ("***this|*** now", "***this*** @  now"),
        ("**two |words**", "**two @ words**"),
        ("one  |\ntwo", "one @   \ntwo"),
    ] {
        assert_eq!(placed(at), want, "{at:?}");
    }
}

#[test]
fn links_leave_the_front_matter_and_the_marks_that_open_a_block_in_front() {
    for (at, want) in [
        ("|---\ntags: [x]\n---\nText", "---\ntags: [x]\n---\n@ Text"),
        ("---\ntags: |[x]\n---\n# Text", "---\ntags: [x]\n---\n# @ Text"),
        ("|---\ntags: [x]\n---", "---\ntags: [x]\n---\n\n@"),
        ("|# Title", "# @ Title"),
        ("|- [ ] one\n- two", "- [ ] @  one\n- two"),
        ("|> quote", "> @ quote"),
    ] {
        assert_eq!(placed(at), want, "{at:?}");
    }
}

#[test]
fn links_go_in_a_paragraph_of_their_own_beside_blocks_that_hold_no_links() {
    for (at, want) in [
        ("```\nco|de\n```\nText", "```\ncode\n```\n\n@\n\nText"),
        ("```\ncode\n```|", "```\ncode\n```\n\n@"),
        ("Text\n\n```\nnever clo|sed", "Text\n\n@\n\n```\nnever closed"),
        ("$$\nx^|2\n$$", "$$\nx^2\n$$\n\n@"),
        ("    ind|ented", "    indented\n\n@"),
        ("One\n\n---|\n\nTwo", "One\n\n---\n\n@\n\nTwo"),
        ("One\n\n|\n\nTwo", "One\n\n@ \n\nTwo"),
    ] {
        assert_eq!(placed(at), want, "{at:?}");
    }
}

#[test]
fn links_for_a_note_that_is_no_longer_open_go_below_its_text() {
    let files = attached(&["a.pdf", "b.zip"]);
    let links = "[📎 a.pdf](attachment://a.pdf)\n[📎 b.zip](attachment://b.zip)\n";
    assert_eq!(append_links("Plan\n\n\n", &files), format!("Plan\n\n{links}"));
    assert_eq!(append_links(" \n", &files), links);
}

fn file_name() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![
            4 => "[a-zA-Z0-9 ]{1,6}",
            4 => "[ -.0-~]",
            1 => Just("🎉".to_owned()),
            1 => Just("é".to_owned()),
            1 => Just("&amp;".to_owned()),
            1 => Just("www.x.com".to_owned()),
        ],
        1..8,
    )
    .prop_map(|parts| parts.concat())
}

proptest! {
    #![proptest_config(Config { cases: 2000, rng_seed: RngSeed::Fixed(20_261_228), failure_persistence: None, ..Config::default() })]

    #[test]
    fn any_file_name_makes_one_link_that_shows_the_name_and_leads_back_to_it(file in file_name(), before in "[a-z]{0,8}", after in "[a-z ]{0,8}") {
        let (stem, dot_ext) = attached_name_parts(&file);
        let made = Attached::named(numbered(&stem, dot_ext, 1));
        prop_assume!(attachment_name(&made.href).is_some());
        prop_assert_eq!(attachment_name(&made.href), Some(made.name.clone()));
        let text = format!("{before}{after}");
        let written = insert_links(&text, before.len(), std::slice::from_ref(&made)).apply(&text);
        prop_assert_eq!(links_in(&written), vec![(made.href.clone(), format!("📎 {}", made.name))], "{}", written);
    }

    #[test]
    fn numbered_names_never_repeat(file in file_name()) {
        let (stem, dot_ext) = attached_name_parts(&file);
        let names: HashSet<String> = (1..=20).map(|n| numbered(&stem, dot_ext, n)).collect();
        prop_assert_eq!(names.len(), 20);
    }

    #[test]
    fn links_placed_anywhere_in_any_note_work_and_change_nothing_else(text in note(), at in any::<prop::sample::Index>()) {
        let at = at.index(text.len() + 1);
        let files = attached(&["a.pdf", "b (1.zip"]);
        let edit = place_links(&text, at, &files);
        let after = edit.apply(&text);
        prop_assert!(edit.range.is_empty(), "no text is replaced");
        prop_assert_eq!(edit.selection.clone(), edit.selection.end..edit.selection.end);
        let (was, now) = (links_with_any_label(&text), links_with_any_label(&after));
        let added: Vec<&String> = now.iter().filter(|href| href.starts_with(ATTACHMENT_SCHEME)).collect();
        prop_assert_eq!(added, vec!["attachment://a.pdf", "attachment://b%20(1.zip"], "{:?} at {} became {:?}", text, at, after);
        let kept: Vec<&String> = now.iter().filter(|href| !href.starts_with(ATTACHMENT_SCHEME)).collect();
        prop_assert_eq!(kept, was.iter().collect::<Vec<_>>());
        prop_assert_eq!(split_front_matter(&after).front.trim_end(), split_front_matter(&text).front.trim_end());
        prop_assert_eq!(marks_in(&after), marks_in(&text), "{:?} at {} became {:?}", text, at, after);
    }
}

fn note() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        Just("word "),
        Just("é"),
        Just("**bold**"),
        Just("_it_ "),
        Just("~~gone~~"),
        Just("`code`"),
        Just("[see](https://a.b)"),
        Just("[[Plan]]"),
        Just("![p](q.png)"),
        Just("$x^2$"),
        Just("\n"),
        Just("\n\n"),
        Just("- one\n"),
        Just("- [ ] do\n"),
        Just("1. first\n"),
        Just("> quote\n"),
        Just("# Head\n"),
        Just("```\ncode\n```\n"),
        Just("```\n"),
        Just("$$\ny\n$$\n"),
        Just("---\n"),
        Just("| a | b |\n| - | - |\n| c | d |\n"),
        Just("    indented\n"),
        Just("<b>raw</b>"),
        Just("<div>\nraw\n</div>\n"),
        Just("  \n"),
        Just("\\"),
        Just("*"),
    ];
    (any::<bool>(), proptest::collection::vec(piece, 0..9)).prop_map(|(front, parts)| format!("{}{}", if front { "---\ntags: [x]\n---\n" } else { "" }, parts.concat()))
}

fn links_with_any_label(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    for block in parse(markdown) {
        block.walk(&mut |b| {
            for i in &b.inlines {
                i.walk(&mut |i| {
                    if let InlineKind::Link { href, .. } = &i.kind {
                        out.push(href.clone());
                    }
                });
            }
        });
    }
    out
}

fn marks_in(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    for block in parse(markdown) {
        block.walk(&mut |b| {
            if !matches!(b.kind, BlockKind::Paragraph | BlockKind::BulletList { .. } | BlockKind::OrderedList { .. }) {
                out.push(format!("{:?}", b.kind));
            }
            for i in &b.inlines {
                i.walk(&mut |i| {
                    if !matches!(i.kind, InlineKind::Text { .. } | InlineKind::SoftBreak | InlineKind::Link { .. }) {
                        out.push(format!("{:?}", i.kind));
                    }
                });
            }
        });
    }
    out
}
