use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use jiff::tz::TimeZone;
use notes_core::attachments::{
    ATTACHMENTS_DIR, DATA_URI_EXT, MAX_DATA_URI_BYTES, NOT_A_PICTURE, NOT_SHOWN_IN_NOTE, PictureSource, TOO_LARGE_FOR_NOTE, data_uri, insert_line, is_picture_file, pasted_name,
    picture_dest, picture_line,
};
use notes_core::files::IMAGE_EXT;
use notes_core::history::MAX_PICTURE_BYTES;
use notes_core::markdown::{InlineKind, parse};
use notes_core::pictures::{ImageSrc, resolve_image_src};
use notes_core::store::{NoteInput, ScanOpts, Store};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::json;
use tempfile::TempDir;

#[path = "support/faulty_disk.rs"]
mod faulty_disk;

use faulty_disk::{Faults, FaultyDisk};

const NOON: i64 = 1_766_577_600_000;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot really a picture";

struct Vault {
    store: Store,
    faults: Arc<Faults>,
    root: PathBuf,
    note: String,
    dir: TempDir,
}

fn vault() -> Vault {
    let dir = tempfile::Builder::new().prefix("notes-pictures-").tempdir().expect("a temp dir");
    let root = dir.path().join("vault");
    fs::create_dir_all(root.join("Projects")).expect("dirs");
    fs::write(root.join("Projects").join("Plan.md"), "plan\n").expect("plan");
    let faults = Arc::<Faults>::default();
    let mut store = Store::new(dir.path().join("data")).with_disk(Arc::new(FaultyDisk(Arc::clone(&faults)))).with_clock(Arc::new(|| NOON)).load();
    let id = store.add_vault(&json!({ "path": root })).expect("vault").id;
    store.scan_vault(&id, &ScanOpts::default()).expect("scan");
    let note = store.library.notes.iter().find(|n| n.title == "Plan").map(|n| n.id.clone()).expect("Plan");
    Vault { store, faults, root, note, dir }
}

fn utc() -> TimeZone {
    TimeZone::UTC
}

fn pasted(bytes: &[u8]) -> PictureSource {
    PictureSource::Pasted { bytes: bytes.to_vec(), ext: "png".to_owned() }
}

fn attachments(v: &Vault) -> PathBuf {
    v.root.join("Projects").join(ATTACHMENTS_DIR)
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).map(|d| d.filter_map(Result::ok).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    names.sort();
    names
}

fn image_src(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    for b in parse(line) {
        b.walk(&mut |b| {
            for i in &b.inlines {
                i.walk(&mut |i| {
                    if let InlineKind::Image { src, .. } = &i.kind {
                        out.push(src.clone());
                    }
                });
            }
        });
    }
    out
}

#[test]
fn a_pasted_picture_is_saved_in_attachments_beside_the_note_and_its_line_goes_in_at_the_caret() {
    let mut v = vault();
    let inserted = v.store.insert_picture_in(&v.note, pasted(PNG), "plan\n", 5..5, &utc()).expect("inserted").expect("the note");
    let file = attachments(&v).join("Pasted image 20251224120000.png");
    assert_eq!(inserted.file.as_deref(), Some(file.as_path()));
    assert_eq!(fs::read(&file).expect("saved"), PNG);
    assert_eq!(inserted.note.body, "plan\n![](attachments/Pasted image 20251224120000.png)");
    assert_eq!(fs::read_to_string(v.root.join("Projects").join("Plan.md")).expect("note file"), inserted.note.body);
    assert!(!inserted.not_backed_up);
    let again = v.store.insert_picture_in(&v.note, pasted(b"second"), &inserted.note.body, 0..0, &utc()).expect("again").expect("the note");
    assert_eq!(names_in(&attachments(&v)), ["Pasted image 20251224120000 2.png", "Pasted image 20251224120000.png"]);
    assert!(again.note.body.starts_with("![](attachments/Pasted image 20251224120000 2.png)\nplan\n"), "{}", again.note.body);
    assert_eq!(names_in(&v.root.join("Projects")), ["Plan.md", ATTACHMENTS_DIR], "one folder, made once");
    let vault = v.store.vaults()[0].id.clone();
    v.store.scan_vault(&vault, &ScanOpts::default()).expect("rescan");
    assert_eq!(v.store.library.notes.len(), 1, "a picture is not a note");
}

#[test]
fn a_dropped_picture_keeps_its_name_and_a_clash_adds_a_number() {
    let mut v = vault();
    let outside = v.dir.path().join("photo (1).PNG");
    fs::write(&outside, PNG).expect("photo");
    let first = v.store.insert_picture_in(&v.note, PictureSource::File(outside.clone()), "plan\n", 5..5, &utc()).expect("first").expect("the note");
    let second = v.store.insert_picture_in(&v.note, PictureSource::File(outside.clone()), &first.note.body, 0..0, &utc()).expect("second").expect("the note");
    assert_eq!(names_in(&attachments(&v)), ["photo (1) 2.PNG", "photo (1).PNG"]);
    assert_eq!(second.edit.text, "![](attachments/photo (1) 2.PNG)\n");
    assert_eq!(fs::read(&outside).expect("still there"), PNG, "the dropped file is copied, not moved");
}

#[test]
fn a_name_already_taken_moves_on_to_the_next_number_and_leaves_the_old_files_alone() {
    let mut v = vault();
    fs::create_dir_all(attachments(&v)).expect("folder");
    fs::write(attachments(&v).join("map.png"), "first").expect("first");
    fs::write(attachments(&v).join("map 2.png"), "second").expect("second");
    let map = v.dir.path().join("map.png");
    fs::write(&map, PNG).expect("map");
    let inserted = v.store.insert_picture_in(&v.note, PictureSource::File(map), "plan\n", 5..5, &utc()).expect("inserted").expect("the note");
    assert_eq!(inserted.file, Some(attachments(&v).join("map 3.png")));
    assert_eq!(fs::read_to_string(attachments(&v).join("map.png")).expect("first"), "first");
    assert_eq!(fs::read_to_string(attachments(&v).join("map 2.png")).expect("second"), "second");
    assert_eq!(fs::read(attachments(&v).join("map 3.png")).expect("new"), PNG);
}

#[test]
fn a_journal_write_that_fails_after_the_picture_is_saved_puts_everything_back() {
    let mut v = vault();
    v.faults.writes.store(true, Ordering::SeqCst);
    v.store.insert_picture_in(&v.note, pasted(PNG), "plan\n", 5..5, &utc()).expect_err("the library write fails");
    v.faults.writes.store(false, Ordering::SeqCst);
    assert!(!attachments(&v).exists(), "the picture and its folder are gone");
    assert_eq!(fs::read_to_string(v.root.join("Projects").join("Plan.md")).expect("note file"), "plan\n");
    assert_eq!(v.store.get(&v.note).expect("note").body, "plan\n");
}

#[test]
fn a_big_dropped_file_is_refused_for_a_note_with_no_file_before_it_is_read() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let faults = Arc::<Faults>::default();
    let mut store = Store::new(dir.path().join("data")).with_disk(Arc::new(FaultyDisk(Arc::clone(&faults)))).load();
    let note = store.create(NoteInput { body: Some(String::new()), ..NoteInput::default() }).expect("note");
    let big = dir.path().join("big.png");
    fs::write(&big, vec![0; MAX_DATA_URI_BYTES + 1]).expect("big");
    faults.byte_reads.store(true, Ordering::SeqCst);
    let err = store.insert_picture_in(&note.id, PictureSource::File(big), "", 0..0, &utc()).expect_err("too large");
    assert_eq!(err.code, "ETOOBIG");
}

#[test]
fn a_failed_picture_write_leaves_no_folder_no_file_and_the_note_as_it_was() {
    let mut v = vault();
    v.faults.file_writes.store(true, Ordering::SeqCst);
    let err = v.store.insert_picture_in(&v.note, pasted(PNG), "plan\n", 5..5, &utc()).expect_err("the write fails");
    assert_eq!(err.code, "EPERM");
    assert!(!attachments(&v).exists());
    assert_eq!(v.store.get(&v.note).expect("note").body, "plan\n");
}

#[test]
fn a_failed_note_save_after_the_picture_write_removes_the_picture_and_its_folder() {
    let mut v = vault();
    fs::write(v.root.join("Projects").join("Plan.md"), "changed by another program\n").expect("outside edit");
    let err = v.store.insert_picture_in(&v.note, pasted(PNG), "plan\n", 5..5, &utc()).expect_err("the save fails");
    assert_eq!(err.code, "ECONFLICT");
    assert!(!attachments(&v).exists());
    assert_eq!(fs::read_to_string(v.root.join("Projects").join("Plan.md")).expect("note file"), "changed by another program\n");
}

#[test]
fn a_file_where_the_attachments_folder_would_go_fails_the_insert_and_is_left_alone() {
    let mut v = vault();
    fs::write(attachments(&v), "in the way").expect("a file");
    v.store.insert_picture_in(&v.note, pasted(PNG), "plan\n", 5..5, &utc()).expect_err("no folder can be made");
    assert_eq!(fs::read_to_string(attachments(&v)).expect("still a file"), "in the way");
    assert_eq!(v.store.get(&v.note).expect("note").body, "plan\n");
}

#[test]
fn a_picture_beside_pictures_already_kept_does_not_remove_the_folder_when_the_save_fails() {
    let mut v = vault();
    fs::create_dir_all(attachments(&v)).expect("folder");
    fs::write(attachments(&v).join("old.png"), PNG).expect("old");
    fs::write(v.root.join("Projects").join("Plan.md"), "changed\n").expect("outside edit");
    v.store.insert_picture_in(&v.note, pasted(PNG), "plan\n", 5..5, &utc()).expect_err("the save fails");
    assert_eq!(names_in(&attachments(&v)), ["old.png"]);
}

#[test]
fn a_note_with_no_file_gets_the_picture_as_a_data_address_and_nothing_on_disk() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut store = Store::new(dir.path().join("data")).with_clock(Arc::new(|| NOON)).load();
    let note = store.create(NoteInput { title: Some("Loose".to_owned()), body: Some("text".to_owned()), ..NoteInput::default() }).expect("note");
    assert!(note.file_path.is_none());
    let inserted = store.insert_picture_in(&note.id, pasted(PNG), "text", 4..4, &utc()).expect("inserted").expect("the note");
    let uri = data_uri(PNG, "png").expect("png");
    assert_eq!(inserted.note.body, format!("text\n![]({uri})"));
    assert_eq!(inserted.file, None);
    assert_eq!(image_src(&inserted.note.body), [uri]);
    assert!(!dir.path().join("data").join(ATTACHMENTS_DIR).exists());
}

#[test]
fn a_picture_over_two_megabytes_is_refused_for_a_note_with_no_file() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut store = Store::new(dir.path().join("data")).load();
    let note = store.create(NoteInput { body: Some("text".to_owned()), ..NoteInput::default() }).expect("note");
    let at_limit = store.insert_picture_in(&note.id, pasted(&vec![7; MAX_DATA_URI_BYTES]), "text", 0..0, &utc()).expect("at the limit");
    assert!(at_limit.is_some());
    let body = store.get(&note.id).expect("note").body.clone();
    let err = store.insert_picture_in(&note.id, pasted(&vec![7; MAX_DATA_URI_BYTES + 1]), &body, 0..0, &utc()).expect_err("too large");
    assert_eq!((err.code, err.message.as_str()), ("ETOOBIG", TOO_LARGE_FOR_NOTE));
    assert_eq!(store.get(&note.id).expect("note").body, body);
}

#[test]
fn a_note_with_no_file_takes_only_the_picture_types_a_data_address_can_show() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut store = Store::new(dir.path().join("data")).load();
    let note = store.create(NoteInput { body: Some(String::new()), ..NoteInput::default() }).expect("note");
    for ext in IMAGE_EXT {
        let picture = PictureSource::Pasted { bytes: b"x".to_vec(), ext: ext.to_owned() };
        let result = store.insert_picture_in(&note.id, picture, "", 0..0, &utc());
        if DATA_URI_EXT.contains(&ext) {
            let body = result.expect("shown").expect("the note").note.body.clone();
            assert_eq!(image_src(&body).len(), 1, "{ext}");
        } else {
            let err = result.expect_err("not shown");
            assert_eq!((err.code, err.message.as_str()), ("ETYPE", NOT_SHOWN_IN_NOTE), "{ext}");
        }
    }
}

#[test]
fn a_picture_over_the_backup_cap_is_saved_and_marked_as_not_backed_up() {
    let mut v = vault();
    let cap = usize::try_from(MAX_PICTURE_BYTES).expect("fits");
    let at_cap = v.store.insert_picture_in(&v.note, pasted(&vec![1; cap]), "plan\n", 5..5, &utc()).expect("at the cap").expect("the note");
    assert!(!at_cap.not_backed_up);
    let over = v.store.insert_picture_in(&v.note, pasted(&vec![1; cap + 1]), &at_cap.note.body, 0..0, &utc()).expect("over the cap").expect("the note");
    assert!(over.not_backed_up);
    assert_eq!(fs::metadata(over.file.expect("file")).expect("saved").len(), MAX_PICTURE_BYTES + 1);
}

#[test]
fn only_pictures_go_in_and_a_missing_note_is_none() {
    let mut v = vault();
    let pdf = v.dir.path().join("report.pdf");
    fs::write(&pdf, b"%PDF").expect("pdf");
    let err = v.store.insert_picture_in(&v.note, PictureSource::File(pdf.clone()), "plan\n", 0..0, &utc()).expect_err("not a picture");
    assert_eq!((err.code, err.message.as_str()), ("ENOTPICTURE", NOT_A_PICTURE));
    assert!(!is_picture_file(&pdf));
    assert!(is_picture_file(Path::new("a.JPeG")));
    assert!(v.store.insert_picture_in("missing", pasted(PNG), "", 0..0, &utc()).expect("no error").is_none());
    assert!(!attachments(&v).exists());
}

#[test]
fn a_missing_dropped_file_fails_before_anything_is_written() {
    let mut v = vault();
    let gone = v.dir.path().join("gone.png");
    v.store.insert_picture_in(&v.note, PictureSource::File(gone), "plan\n", 0..0, &utc()).expect_err("cannot read it");
    assert!(!attachments(&v).exists());
}

#[test]
fn the_picture_line_goes_on_its_own_line() {
    let line = "![](attachments/a.png)";
    let cases = [
        ("", 0..0, "![](attachments/a.png)", 22..22),
        ("one\n\ntwo", 4..4, "one\n![](attachments/a.png)\ntwo", 26..26),
        ("one two", 3..3, "one\n![](attachments/a.png)\n two", 26..26),
        ("one", 3..3, "one\n![](attachments/a.png)", 26..26),
        ("one", 0..0, "![](attachments/a.png)\none", 22..22),
        ("one two three", 4..8, "one \n![](attachments/a.png)\nthree", 27..27),
        ("one two three", Range { start: 8, end: 4 }, "one \n![](attachments/a.png)\nthree", 27..27),
        ("a\r\nb", 1..1, "a\n![](attachments/a.png)\r\nb", 24..24),
    ];
    for (text, at, want, caret) in cases {
        let edit = insert_line(text, at.clone(), line);
        assert_eq!((edit.apply(text).as_str(), edit.selection), (want, caret), "{text:?} at {at:?}");
    }
}

#[test]
fn a_pasted_name_reads_the_local_time_to_the_second() {
    assert_eq!(pasted_name(NOON, &TimeZone::UTC, "png"), "Pasted image 20251224120000.png");
    let tokyo = TimeZone::get("Asia/Tokyo").expect("zone");
    assert_eq!(pasted_name(NOON + 59_999, &tokyo, "jpg"), "Pasted image 20251224210059.jpg");
}

#[test]
fn every_picture_type_makes_a_data_address_and_others_none() {
    for ext in IMAGE_EXT {
        assert!(data_uri(b"x", ext).is_some_and(|u| u.starts_with("data:image/")), "{ext}");
        assert!(data_uri(b"x", &ext.to_uppercase()).is_some(), "{ext}");
    }
    assert_eq!(data_uri(b"x", "pdf"), None);
}

#[test]
fn awkward_names_are_written_so_they_read_back_to_the_saved_file() {
    let note = std::env::temp_dir().join("vault").join("Plan.md");
    let note_path = note.to_string_lossy().into_owned();
    for name in [
        "Pasted image 20251224120000.png",
        "a [b].png",
        "100% sure #1?.png",
        "x)(y.png",
        "a&amp;b.png",
        "tick`s.png",
        "a ((b)).png",
        "a (b (c)).png",
        "x (1) (2).png",
        "é ü 日本.png",
        "plain.png",
    ] {
        let src = image_src(&picture_line(&picture_dest(name)));
        assert_eq!(src.len(), 1, "{name}");
        assert_eq!(resolve_image_src(&src[0], Some(&note_path)), Some(ImageSrc::File(note.parent().expect("dir").join(ATTACHMENTS_DIR).join(name))), "{name}");
    }
}

fn name_strategy() -> impl Strategy<Value = String> {
    let chars = prop::sample::select(vec![
        'a', 'Z', '0', ' ', ' ', '[', ']', '(', ')', '(', ')', '(', ')', '#', '%', '&', '!', '\'', ',', '-', '_', '.', 'é', 'ß', 'ж', '日', '😀', '`', ';', '@', '+', '=', '~',
        '$', '{', '}',
    ]);
    (prop::collection::vec(chars, 1..24), prop::sample::select(IMAGE_EXT.to_vec())).prop_map(|(stem, ext)| format!("{}.{ext}", stem.into_iter().collect::<String>()))
}

fn line_text() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(vec!["a", "é", "日", " ", "\n", "\r\n", "![](x.png)"]), 0..16).prop_map(|parts| parts.concat())
}

fn boundary(text: &str, pick: usize) -> usize {
    let bounds: Vec<usize> = (0..=text.len()).filter(|i| text.is_char_boundary(*i)).collect();
    bounds[pick % bounds.len()]
}

proptest! {
    #![proptest_config(Config { cases: 512, rng_seed: RngSeed::Fixed(0x2026_1224), failure_persistence: None, ..Config::default() })]

    #[test]
    fn the_picture_line_always_stands_alone_and_replaces_only_the_selection(text in line_text(), a in 0usize..64, b in 0usize..64) {
        let line = "![](attachments/p.png)";
        let (a, b) = (boundary(&text, a), boundary(&text, b));
        let edit = insert_line(&text, Range { start: a, end: b }, line);
        let out = edit.apply(&text);
        let (start, end) = (a.min(b), a.max(b));
        prop_assert_eq!(edit.range.clone(), start..end);
        prop_assert_eq!(format!("{}{}", &out[..start], &out[start + edit.text.len()..]), format!("{}{}", &text[..start], &text[end..]));
        let at = start + edit.text.find(line).expect("the line is in the inserted text");
        prop_assert!(at == 0 || out[..at].ends_with('\n'));
        let after = &out[at + line.len()..];
        prop_assert!(after.is_empty() || after.starts_with('\n') || after.starts_with("\r\n"));
        prop_assert_eq!(edit.selection, at + line.len()..at + line.len());
    }

    #[test]
    fn an_inserted_picture_line_always_parses_back_to_the_saved_file(name in name_strategy(), before in "[a-z \n]{0,12}") {
        let note = std::env::temp_dir().join("vault").join("Plan.md");
        let note_path = note.to_string_lossy().into_owned();
        let edit = insert_line(&before, before.len()..before.len(), &picture_line(&picture_dest(&name)));
        let src = image_src(&edit.apply(&before));
        prop_assert_eq!(src.len(), 1);
        prop_assert_eq!(resolve_image_src(&src[0], Some(&note_path)), Some(ImageSrc::File(note.parent().expect("dir").join(ATTACHMENTS_DIR).join(&name))));
    }
}
