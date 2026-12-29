use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use notes_core::disk::{Disk, RealDisk};
use notes_core::files::{FileKind, FileRef, is_web_link_file, kind_of};
use notes_core::model::sanitize_note;
use notes_core::store::{FileText, LinkOpts, ListOpts, NoteInput, NotePatch, Store, StoreError};
use serde_json::json;
use tempfile::TempDir;

#[path = "support/library.rs"]
mod library;
use library::Bench;
#[path = "support/office.rs"]
mod office;

#[path = "linked/documents.rs"]
mod documents;
#[path = "linked/properties.rs"]
mod properties;

fn temp(prefix: &str) -> TempDir {
    tempfile::Builder::new().prefix(prefix).tempdir().expect("a temp dir")
}

fn s(path: impl AsRef<Path>) -> String {
    path.as_ref().to_string_lossy().into_owned()
}

fn text(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).expect("file text")
}

fn later(path: impl AsRef<Path>, secs: u64) {
    let file = fs::OpenOptions::new().write(true).open(path).expect("open");
    file.set_modified(SystemTime::now() + Duration::from_secs(secs)).expect("set mtime");
}

fn link(store: &mut Store, path: impl AsRef<Path>) -> Arc<notes_core::model::Note> {
    store.link_file(&s(path), LinkOpts::default()).expect("link")
}

fn rebody(body: &str) -> NotePatch {
    NotePatch { body: Some(body.to_owned()), ..NotePatch::default() }
}

fn expect_err<T: std::fmt::Debug>(r: Result<T, StoreError>, code: &str, words: &str) {
    let err = r.expect_err(code);
    assert_eq!(err.code, code, "{err}");
    assert!(err.message.contains(words), "{err}");
}

struct Upper;

impl FileText for Upper {
    fn read(&self, _kind: FileKind, file: &Path) -> io::Result<Option<String>> {
        Ok(Some(fs::read_to_string(file)?.to_uppercase()))
    }
}

struct Damaged;

impl FileText for Damaged {
    fn read(&self, _kind: FileKind, _file: &Path) -> io::Result<Option<String>> {
        Err(io::Error::new(io::ErrorKind::InvalidData, "this document is damaged"))
    }
}

fn reading(bench: &Bench, file_text: impl FileText + 'static) -> Store {
    bench.open().with_file_text(Arc::new(file_text))
}

fn home_store(bench: &Bench) -> (Store, TempDir, String) {
    let mut store = bench.open();
    let dir = temp("notes-web-home-");
    let home = store.add_home_vault(&s(dir.path())).expect("home").id;
    (store, dir, home)
}

#[test]
fn kind_of_extensions_sniffing_pdf_and_docx() {
    let dir = temp("notes-files-");
    let at = |name: &str, bytes: &[u8]| {
        let p = dir.path().join(name);
        fs::write(&p, bytes).expect("write");
        s(p)
    };
    assert_eq!(kind_of(&RealDisk, &at("a.md", b"# hi")), FileKind::Text);
    assert_eq!(kind_of(&RealDisk, &at("Makefile", b"all:\n\techo")), FileKind::Text);
    assert_eq!(kind_of(&RealDisk, &at("blob.dat", &[1, 2, 0, 4])), FileKind::Binary);
    assert_eq!(kind_of(&RealDisk, &at("x.pdf", b"%PDF-1.4")), FileKind::Pdf);
    assert_eq!(kind_of(&RealDisk, &at("x.docx", b"PK")), FileKind::Docx);
    assert_eq!(notes_core::files::ext_of("C:\\x\\notes.TXT"), "txt");
}

#[test]
fn store_link_file_loads_text_edits_write_through_external_edits_are_picked_up_same_file_links_once() {
    let dir = temp("notes-files-");
    let file = dir.path().join("notes.md");
    fs::write(&file, "# Title\n\nbody\n").expect("file");
    let bench = Bench::new();
    let mut store = bench.open();
    let n = link(&mut store, &file);
    assert_eq!(n.file_path.as_deref(), Some(s(&file).as_str()));
    assert_eq!(n.file_kind.as_deref(), Some("text"));
    assert_eq!(n.title, "notes.md");
    assert_eq!(n.body, "# Title\n\nbody\n");
    store.update(&n.id, rebody("# Title\n\nedited\n")).expect("edit");
    assert_eq!(text(&file), "# Title\n\nedited\n", "edit written to the file");
    let upper = s(&file).to_uppercase();
    if fs::metadata(&upper).is_ok() {
        assert_eq!(store.link_file(&upper, LinkOpts::default()).expect("again").id, n.id, "case-insensitive dedupe");
    } else {
        expect_err(store.link_file(&upper, LinkOpts::default()), "ENOENT", "File not found");
    }
    assert_eq!(store.list(&ListOpts::default(), None).len(), 1);
    fs::write(&file, "changed outside\n").expect("outside");
    later(&file, 5);
    assert_eq!(store.refresh_file_note(&n.id).expect("refresh"), (true, false));
    assert_eq!(store.get(&n.id).expect("n").body, "changed outside\n");
    assert_eq!(store.refresh_file_note(&n.id).expect("refresh"), (false, false));
    store.trash(&n.id).expect("trash");
    assert!(file.exists(), "trash does not touch the file");
    assert_eq!(link(&mut store, &file).id, n.id);
    assert_eq!(store.get(&n.id).expect("n").trashed_at, None, "linking a trashed file note restores it");
    store.destroy(&n.id).expect("destroy");
    assert!(file.exists(), "destroy only removes the link");
    assert_eq!(store.refresh_file_note(&n.id).expect("refresh"), (false, false), "unknown id is a no-op");
    let other = dir.path().join("other.md");
    fs::write(&other, "temp").expect("other");
    let o = link(&mut store, &other);
    fs::remove_file(&other).expect("rm");
    assert_eq!(store.refresh_file_note(&o.id).expect("refresh"), (false, true), "deleted file is reported missing, note kept");
    assert_eq!(store.get(&o.id).expect("o").body, "temp");
}

#[test]
fn non_utf_8_text_is_linked_read_only_instead_of_being_transcoded_bom_is_preserved() {
    let dir = temp("notes-files-");
    let latin1 = dir.path().join("latin1.txt");
    fs::write(&latin1, [0x63, 0x61, 0x66, 0xe9]).expect("latin1");
    let utf16 = dir.path().join("wide.txt");
    fs::write(&utf16, "\u{feff}hello".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()).expect("utf16");
    let bom = dir.path().join("bom.md");
    fs::write(&bom, "\u{feff}# Title\n").expect("bom");
    let bench = Bench::new();
    let mut store = bench.open();
    let a = link(&mut store, &latin1);
    assert_eq!(a.file_kind.as_deref(), Some("binary"), "Latin-1 is not rewritten as UTF-8");
    expect_err(store.update(&a.id, rebody("x")), "EREADONLY", "read-only");
    assert_eq!(fs::read(&latin1).expect("bytes"), [0x63, 0x61, 0x66, 0xe9], "bytes untouched");
    assert_eq!(link(&mut store, &utf16).file_kind.as_deref(), Some("binary"));
    let b = link(&mut store, &bom);
    assert_eq!(b.file_kind.as_deref(), Some("text"));
    assert_eq!(b.body, "# Title\n", "BOM not part of the text");
    store.update(&b.id, rebody("# Title\n\nmore\n")).expect("edit");
    let bytes = fs::read(&bom).expect("bytes");
    assert_eq!(bytes[..3], [0xef, 0xbb, 0xbf], "BOM kept on write");
    assert_eq!(String::from_utf8_lossy(&bytes[3..]), "# Title\n\nmore\n");
}

#[test]
fn a_metadata_save_failure_after_a_successful_file_write_keeps_the_cache_equal_to_the_file() {
    let dir = temp("notes-files-");
    let file = dir.path().join("n.md");
    fs::write(&file, "one\n").expect("file");
    let bench = Bench::new();
    let mut store = bench.open();
    let n = link(&mut store, &file);
    bench.fail_writes(true);
    let failed = store.update(&n.id, NotePatch { title: Some("renamed".to_owned()), ..rebody("two\n") });
    assert_eq!(failed.expect_err("save fails").code, "EPERM");
    assert_eq!(
        (text(&file), store.get(&n.id).expect("n").body.as_str()),
        ("one\n".to_owned(), "one\n"),
        "deliberate difference: notes-app keeps the file write and moves the cache to it; the port undoes the write, so file and cache still agree"
    );
    assert_eq!(store.get(&n.id).expect("n").title, "n.md", "title rolled back (not persisted)");
    bench.fail_writes(false);
    assert_eq!(store.refresh_file_note(&n.id).expect("refresh"), (false, false), "no spurious change detected");
}

#[test]
fn store_link_file_binary_and_pdf_are_read_only_missing_files_are_rejected() {
    let dir = temp("notes-files-");
    let pdf = dir.path().join("doc.pdf");
    fs::write(&pdf, "%PDF-1.4 fake").expect("pdf");
    let bench = Bench::new();
    let mut store = bench.open();
    let n = link(&mut store, &pdf);
    assert_eq!(n.file_kind.as_deref(), Some("pdf"));
    assert_eq!(n.body, "");
    expect_err(store.update(&n.id, rebody("nope")), "EREADONLY", "read-only");
    assert_eq!(text(&pdf), "%PDF-1.4 fake");
    store.update(&n.id, NotePatch { title: Some("My PDF".to_owned()), tags: Some(["docs"].into()), ..NotePatch::default() }).expect("title");
    assert_eq!(store.get(&n.id).expect("n").title, "My PDF");
    expect_err(store.link_file(&s(dir.path().join("missing.md")), LinkOpts::default()), "ENOENT", "not found");
}

#[test]
fn url_files_are_read_as_text_notes_and_picked_up_by_vault_scans() {
    let dir = temp("notes-url-kind-");
    let file = dir.path().join("dev.url");
    fs::write(&file, notes_core::links::web_link_file_text("http://localhost:5173/")).expect("url");
    assert_eq!(kind_of(&RealDisk, &s(&file)), FileKind::Text);
    assert_eq!(kind_of(&RealDisk, &s(dir.path().join("page.html"))), FileKind::Text);
}

#[test]
fn create_web_link_writes_a_url_shortcut_at_the_top_of_the_notes_folder_and_makes_it_a_note() {
    let bench = Bench::new();
    let (mut store, dir, home) = home_store(&bench);
    let n = store.create_web_link("http://localhost:5173/", None).expect("link");
    let path = n.file_path.clone().expect("path");
    assert_eq!(path, s(dir.path().join("localhost 5173.url")));
    assert_eq!(text(&path), "[InternetShortcut]\r\nURL=http://localhost:5173/\r\n");
    assert_eq!(n.body, "[InternetShortcut]\r\nURL=http://localhost:5173/\r\n");
    assert_eq!(n.title, "localhost 5173");
    assert_eq!(n.file_kind.as_deref(), Some("text"));
    assert_eq!(n.vault_id.as_deref(), Some(home.as_str()));
    assert_eq!(n.folder_id, None);
    assert!(is_web_link_file(FileRef::new(&path, FileKind::Text)));
    let again = store.create_web_link("http://localhost:5173/", None).expect("again");
    assert_eq!(again.file_path.as_deref(), Some(s(dir.path().join("localhost 5173 2.url")).as_str()), "a second shortcut to the same place gets its own file");
}

#[test]
fn create_web_link_saves_into_the_chosen_folder_and_into_the_top_of_the_notes_folder_for_a_folder_that_is_not_on_disk() {
    let bench = Bench::new();
    let (mut store, dir, _) = home_store(&bench);
    let work = store.create_folder("Work", None).expect("work");
    let in_work = store.create_web_link("http://127.0.0.1:8000/", Some(&work.id)).expect("in work");
    assert_eq!(in_work.file_path.as_deref(), Some(s(dir.path().join("Work").join("127.0.0.1 8000.url")).as_str()));
    assert_eq!(in_work.folder_id.as_deref(), Some(work.id.as_str()));
    let unknown = store.create_web_link("http://127.0.0.1:9000/", Some("no-such-folder")).expect("unknown");
    assert_eq!(Path::new(unknown.file_path.as_deref().expect("path")).parent(), Some(dir.path()));
    assert_eq!(unknown.folder_id, None);
}

#[test]
fn create_web_link_refuses_addresses_that_are_not_on_this_computer_and_writes_nothing() {
    let bench = Bench::new();
    let (mut store, dir, _) = home_store(&bench);
    for bad in ["https://example.com/", "file:///C:/Windows/win.ini", "localhost:5173", ""] {
        assert_eq!(store.create_web_link(bad, None).expect_err(bad).code, "EBADURL", "{bad}");
    }
    let shortcuts: Vec<String> =
        fs::read_dir(dir.path()).expect("dir").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".url")).collect();
    assert!(shortcuts.is_empty(), "{shortcuts:?}");
}

#[test]
fn create_web_link_without_a_notes_folder_says_so() {
    let bench = Bench::new();
    let mut store = bench.open();
    expect_err(store.create_web_link("http://localhost:5173/", None), "ENOENT", "no notes folder");
}

#[test]
fn linking_the_same_path_twice_returns_the_existing_note_even_when_its_letters_differ_in_case() {
    let dir = temp("notes-files-");
    let lower = dir.path().join("plan.md");
    let upper = dir.path().join("PLAN.md");
    fs::write(&lower, "lower\n").expect("lower");
    let bench = Bench::new();
    let mut store = bench.open();
    let first = link(&mut store, &lower);
    assert_eq!(link(&mut store, &lower).id, first.id);
    fs::write(&upper, "upper\n").expect("upper");
    assert_eq!(link(&mut store, &upper).id, first.id, "notes-app keys paths without case on every system, so a second spelling is the same note");
    assert_eq!(store.library.notes.len(), 1);
    assert_eq!(bench.open().library.notes.len(), 1, "and only one row is saved");
}

#[test]
fn a_link_whose_save_fails_leaves_no_row_behind() {
    let dir = temp("notes-files-");
    let file = dir.path().join("a.md");
    fs::write(&file, "a\n").expect("file");
    let bench = Bench::new();
    let mut store = bench.open();
    bench.fail_writes(true);
    assert_eq!(store.link_file(&s(&file), LinkOpts::default()).expect_err("save fails").code, "EPERM");
    assert!(store.library.notes.is_empty());
    bench.fail_writes(false);
    assert!(bench.open().library.notes.is_empty(), "nothing was saved either");
    assert_eq!(text(&file), "a\n", "linking never writes the file");
}

#[test]
fn a_web_link_whose_save_fails_leaves_no_row_and_no_shortcut_behind() {
    let bench = Bench::new();
    let (mut store, dir, _) = home_store(&bench);
    bench.fail_writes(true);
    assert_eq!(store.create_web_link("http://localhost:5173/", None).expect_err("save fails").code, "EPERM");
    assert!(store.library.notes.is_empty());
    assert!(!dir.path().join("localhost 5173.url").exists(), "the shortcut file is taken back");
}

#[test]
fn a_relink_whose_save_fails_points_back_at_the_old_path() {
    let dir = temp("notes-files-");
    let old = dir.path().join("old.txt");
    let new = dir.path().join("new.pdf");
    fs::write(&old, "old\n").expect("old");
    fs::write(&new, "%PDF").expect("new");
    let bench = Bench::new();
    let mut store = bench.open();
    let n = link(&mut store, &old);
    bench.fail_writes(true);
    assert_eq!(store.relink_file_note(&n.id, &s(&new), Some("new body")).expect_err("save fails").code, "EPERM");
    let kept = store.get(&n.id).expect("n");
    assert_eq!((kept.file_path.as_deref(), kept.file_kind.as_deref(), kept.title.as_str(), kept.body.as_str()), (Some(s(&old).as_str()), Some("text"), "old.txt", "old\n"));
    bench.fail_writes(false);
    let moved = store.relink_file_note(&n.id, &s(&new), None).expect("relink").expect("found");
    assert_eq!((moved.file_path.as_deref(), moved.file_kind.as_deref(), moved.title.as_str(), moved.body.as_str()), (Some(s(&new).as_str()), Some("pdf"), "new.pdf", "old\n"));
    assert_eq!(store.relink_file_note("nobody", &s(&new), None).expect("unknown"), None);
}

#[test]
fn a_relink_keeps_a_title_the_person_chose_and_reads_a_missing_target_as_binary_without_a_time() {
    let dir = temp("notes-files-");
    let old = dir.path().join("old.txt");
    fs::write(&old, "old\n").expect("old");
    let bench = Bench::new();
    let mut store = bench.open();
    let n = store.link_file(&s(&old), LinkOpts { title: Some("Mine".to_owned()), ..LinkOpts::default() }).expect("link");
    let gone = dir.path().join("gone.bin");
    let moved = store.relink_file_note(&n.id, &s(&gone), None).expect("relink").expect("found");
    assert_eq!((moved.title.as_str(), moved.file_kind.as_deref(), moved.file_mtime), ("Mine", Some("binary"), None));
}

#[test]
fn link_options_set_the_title_tags_and_a_known_folder_and_an_empty_title_falls_back_to_the_file_name() {
    let dir = temp("notes-files-");
    let file = dir.path().join("a.md");
    fs::write(&file, "a\n").expect("file");
    let other = dir.path().join("b.md");
    fs::write(&other, "b\n").expect("file");
    let bench = Bench::new();
    let mut store = bench.open();
    let folder = store.create_folder("Plain", None).expect("folder");
    let opts = LinkOpts { title: Some("Chosen".to_owned()), tags: Some("x, y".into()), folder_id: Some(folder.id.clone()) };
    let n = store.link_file(&s(&file), opts).expect("link");
    assert_eq!((n.title.as_str(), n.tags.as_slice(), n.folder_id.as_deref()), ("Chosen", ["x".to_owned(), "y".to_owned()].as_slice(), Some(folder.id.as_str())));
    let m = store.link_file(&s(&other), LinkOpts { title: Some(String::new()), folder_id: Some("gone".to_owned()), ..LinkOpts::default() }).expect("link");
    assert_eq!((m.title.as_str(), m.folder_id.as_deref()), ("b.md", None));
}

#[test]
fn a_linked_document_takes_its_text_from_the_text_reader_and_a_failed_read_refuses_the_link() {
    let dir = temp("notes-files-");
    let doc = dir.path().join("report.rtf");
    fs::write(&doc, "hello").expect("doc");
    let bench = Bench::new();
    let mut store = reading(&bench, Upper);
    let n = link(&mut store, &doc);
    assert_eq!((n.file_kind.as_deref(), n.body.as_str()), (Some("docx"), "HELLO"));
    let other = dir.path().join("other.doc");
    fs::write(&other, "x").expect("other");
    let mut damaged = reading(&bench, Damaged);
    expect_err(damaged.link_file(&s(&other), LinkOpts::default()), "EIO", "damaged");
    assert!(damaged.find_by_path(&s(&other)).is_none());
}

#[test]
fn a_linked_sheet_is_linked_first_and_its_text_filled_in_after_and_a_failed_read_still_links_it() {
    let dir = temp("notes-files-");
    let sheet = dir.path().join("budget.xlsx");
    fs::write(&sheet, "cells").expect("sheet");
    let bench = Bench::new();
    let mut store = reading(&bench, Upper);
    let n = link(&mut store, &sheet);
    assert_eq!((n.file_kind.as_deref(), n.body.as_str()), (Some("sheet"), "CELLS"));
    assert_eq!(bench.open().get(&n.id).expect("saved").body, "CELLS");
    let other = dir.path().join("other.ods");
    fs::write(&other, "x").expect("other");
    let mut damaged = reading(&bench, Damaged);
    let m = link(&mut damaged, &other);
    assert_eq!((m.file_kind.as_deref(), m.body.as_str()), (Some("sheet"), ""));
}

#[test]
fn the_default_text_reader_reads_nothing_so_a_document_links_with_no_text() {
    let dir = temp("notes-files-");
    let doc = dir.path().join("report.docx");
    fs::write(&doc, "PK").expect("doc");
    let bench = Bench::new();
    let mut store = bench.open();
    let n = link(&mut store, &doc);
    assert_eq!((n.file_kind.as_deref(), n.body.as_str()), (Some("docx"), ""));
    assert_eq!(store.fill_file_text(&n.id).expect("fill"), None);
}

#[test]
fn filling_file_text_changes_only_a_body_that_differs_and_ignores_reads_that_fail() {
    let dir = temp("notes-files-");
    let doc = dir.path().join("report.rtf");
    fs::write(&doc, "first").expect("doc");
    let bench = Bench::new();
    let mut store = reading(&bench, Upper);
    let n = link(&mut store, &doc);
    assert_eq!(store.fill_file_text(&n.id).expect("same"), None, "the same text is no change");
    fs::write(&doc, "second").expect("doc");
    assert_eq!(store.fill_file_text(&n.id).expect("fill").expect("changed").body, "SECOND");
    assert_eq!(bench.open().get(&n.id).expect("saved").body, "SECOND");
    fs::remove_file(&doc).expect("rm");
    assert_eq!(store.fill_file_text(&n.id).expect("gone"), None, "a file that cannot be read leaves the note alone");
    assert_eq!(store.get(&n.id).expect("n").body, "SECOND");
    assert_eq!(store.fill_file_text("nobody").expect("unknown"), None);
}

#[test]
fn a_fill_whose_save_fails_keeps_the_old_text() {
    let dir = temp("notes-files-");
    let doc = dir.path().join("report.rtf");
    fs::write(&doc, "first").expect("doc");
    let bench = Bench::new();
    let mut store = reading(&bench, Upper);
    let n = link(&mut store, &doc);
    fs::write(&doc, "second").expect("doc");
    bench.fail_writes(true);
    assert_eq!(store.fill_file_text(&n.id).expect_err("save fails").code, "EPERM");
    assert_eq!(store.get(&n.id).expect("n").body, "FIRST");
}

#[test]
fn marking_a_file_written_takes_its_new_time_once_and_a_missing_file_has_none() {
    let dir = temp("notes-files-");
    let file = dir.path().join("a.md");
    fs::write(&file, "a\n").expect("file");
    let bench = Bench::new();
    let mut store = bench.open();
    let n = link(&mut store, &file);
    later(&file, 7);
    let mtime = disk_mtime(&file);
    assert_eq!(store.mark_file_written(&n.id).expect("mark"), Some(mtime));
    assert_eq!(store.get(&n.id).expect("n").file_mtime, Some(mtime));
    assert_eq!(bench.open().get(&n.id).expect("saved").file_mtime, Some(mtime));
    assert_eq!(store.refresh_file_note(&n.id).expect("refresh"), (false, false), "a time Notes wrote itself is no outside change");
    fs::remove_file(&file).expect("rm");
    assert_eq!(store.mark_file_written(&n.id).expect("gone"), None);
    assert_eq!(store.get(&n.id).expect("n").file_mtime, None);
    assert_eq!(store.mark_file_written("nobody").expect("unknown"), None);
}

#[test]
fn a_mark_whose_save_fails_keeps_the_old_time() {
    let dir = temp("notes-files-");
    let file = dir.path().join("a.md");
    fs::write(&file, "a\n").expect("file");
    let bench = Bench::new();
    let mut store = bench.open();
    let n = link(&mut store, &file);
    later(&file, 7);
    bench.fail_writes(true);
    assert_eq!(store.mark_file_written(&n.id).expect_err("save fails").code, "EPERM");
    assert_eq!(store.get(&n.id).expect("n").file_mtime, n.file_mtime);
}

fn disk_mtime(file: &Path) -> f64 {
    RealDisk.stamp(file).expect("stamp").mtime_ms
}

#[test]
fn a_refresh_reads_a_file_whose_kind_changed_to_a_document_sheet_or_image_and_keeps_other_kinds() {
    let dir = temp("notes-files-");
    let file = dir.path().join("a.md");
    fs::write(&file, "a\n").expect("file");
    let bench = Bench::new();
    let mut store = reading(&bench, Upper);
    let n = link(&mut store, &file);
    let mut row = (**store.get(&n.id).expect("n")).clone();
    row.file_path = Some(s(dir.path().join("a.rtf")));
    fs::write(dir.path().join("a.rtf"), "doc text").expect("doc");
    store.library.notes[0] = Arc::new(row);
    assert_eq!(store.refresh_file_note(&n.id).expect("refresh"), (true, false), "a document is read as one even at the same time");
    let doc = store.get(&n.id).expect("n");
    assert_eq!((doc.file_kind.as_deref(), doc.body.as_str()), (Some("docx"), "DOC TEXT"));
    assert_eq!(store.refresh_file_note(&n.id).expect("again"), (false, false));
    later(dir.path().join("a.rtf"), 9);
    assert_eq!(store.refresh_file_note(&n.id).expect("newer"), (true, false), "a document with the same text but a newer time still counts as changed");
}

#[test]
fn a_refresh_of_a_document_whose_text_cannot_be_read_fails_and_keeps_the_note() {
    let dir = temp("notes-files-");
    let doc = dir.path().join("report.rtf");
    fs::write(&doc, "first").expect("doc");
    let bench = Bench::new();
    let mut store = reading(&bench, Upper);
    let n = link(&mut store, &doc);
    let mut damaged = reading(&bench, Damaged);
    later(&doc, 9);
    expect_err(damaged.refresh_file_note(&n.id), "EIO", "damaged");
    assert_eq!(damaged.get(&n.id).expect("n").body, "FIRST");
}

#[test]
fn a_refresh_of_text_that_is_no_longer_utf_8_fails_and_keeps_the_old_text() {
    let dir = temp("notes-files-");
    let file = dir.path().join("a.txt");
    fs::write(&file, "fine\n").expect("file");
    let bench = Bench::new();
    let mut store = bench.open();
    let n = link(&mut store, &file);
    fs::write(&file, [0x63, 0xe9]).expect("latin1");
    later(&file, 9);
    expect_err(store.refresh_file_note(&n.id), "EENCODING", "UTF-8");
    assert_eq!(store.get(&n.id).expect("n").body, "fine\n");
}

#[test]
fn a_file_that_cannot_be_read_to_sniff_its_kind_counts_as_binary() {
    let dir = temp("notes-files-");
    let file = dir.path().join("mystery");
    fs::write(&file, "plain words").expect("file");
    let bench = Bench::new();
    let mut store = bench.open();
    bench.faults.byte_reads.store(true, Ordering::SeqCst);
    assert_eq!(link(&mut store, &file).file_kind.as_deref(), Some("binary"));
    bench.faults.byte_reads.store(false, Ordering::SeqCst);
    assert_eq!(kind_of(&RealDisk, &s(&file)), FileKind::Text);
    assert_eq!(kind_of(&RealDisk, &s(dir.path().join("missing"))), FileKind::Binary);
    assert_eq!(kind_of(&RealDisk, &s(dir.path())), FileKind::Binary, "a folder is not text");
}

#[test]
fn file_notes_and_text_files_outside_home_leave_out_what_notes_app_leaves_out() {
    let dir = temp("notes-files-");
    let bench = Bench::new();
    let (mut store, _home_dir, _) = home_store(&bench);
    let at = |name: &str, body: &str| {
        let p = dir.path().join(name);
        fs::write(&p, body).expect("write");
        p
    };
    let text_file = link(&mut store, at("a.md", "a\n"));
    let pdf = link(&mut store, at("b.pdf", "%PDF"));
    let quiet = link(&mut store, at("c.md", "c\n"));
    let trashed = link(&mut store, at("d.md", "d\n"));
    store.trash(&trashed.id).expect("trash");
    let in_home = store.create(NoteInput { body: Some("home\n".to_owned()), ..NoteInput::default() }).expect("home note");
    let quiet_at = store.library.notes.iter().position(|n| n.id == quiet.id).expect("quiet");
    Arc::make_mut(&mut store.library.notes[quiet_at]).keep_out_of_history = true;
    let locked = json!({ "id": "locked", "title": "Locked", "filePath": s(at("e.md", "")), "fileKind": "text", "lock": { "salt": "s", "iv": "i", "tag": "t", "ct": "c" } });
    store.library.notes.push(Arc::new(sanitize_note(&locked, 0).expect("locked")));
    let files: Vec<String> = store.file_notes().iter().map(|n| n.id.clone()).collect();
    assert_eq!(files, [in_home.id.as_str(), &quiet.id, &pdf.id, &text_file.id, "locked"], "every file note but the trashed one");
    let outside: Vec<String> = store.text_files_outside_home().into_iter().map(|r| r.id).collect();
    assert_eq!(outside, [trashed.id.as_str(), &text_file.id], "linked text only, trashed or not: no pdf, nothing kept out of history, nothing in the notes folder, nothing locked");
    assert!(store.is_text_outside_home(store.get(&text_file.id).expect("a")));
    assert!(!store.is_text_outside_home(store.get("locked").expect("locked")));
    assert!(!store.is_text_outside_home(store.get(&in_home.id).expect("home")));
}

#[test]
fn trashing_and_restoring_a_linked_note_never_moves_its_file() {
    let dir = temp("notes-files-");
    let file = dir.path().join("a.md");
    fs::write(&file, "a\n").expect("file");
    let bench = Bench::new();
    let mut store = bench.open();
    let n = link(&mut store, &file);
    bench.refuse_moves_to(Some(""));
    assert!(store.trash(&n.id).expect("trash").expect("found").is_trashed());
    assert!(!store.restore(&n.id).expect("restore").expect("found").is_trashed());
    assert_eq!(text(&file), "a\n");
}

#[test]
fn a_linked_note_is_stamped_with_the_time_it_was_linked_and_a_later_link_of_the_same_path_keeps_it() {
    let dir = temp("notes-files-");
    let file = dir.path().join("a.md");
    fs::write(&file, "a\n").expect("file");
    let bench = Bench::new();
    let mut store = bench.open();
    bench.clock.tick(5_000);
    let n = link(&mut store, &file);
    assert_eq!((n.created_at, n.updated_at), (1_005_000, 1_005_000));
    bench.clock.tick(5_000);
    let again = link(&mut store, &file);
    assert_eq!((again.created_at, again.updated_at), (1_005_000, 1_005_000), "nothing changed, so nothing is touched");
}
