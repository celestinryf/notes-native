use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use notes_core::files::FileKind;
use notes_core::model::{Note, NoteLock};
use notes_core::office_text::OfficeText;
use notes_core::store::{DocumentRead, FileText, LinkedDocument, Store};

use crate::library::{Bench, FaultyDisk};
use crate::office::{self, cell, docx, ods, paragraph, xlsx};
use crate::{disk_mtime as mtime, link};

struct Files {
    bench: Bench,
    dir: tempfile::TempDir,
}

impl Files {
    fn new() -> Self {
        Self { bench: Bench::new(), dir: tempfile::tempdir().expect("a scratch folder") }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn put(&self, name: &str, bytes: &[u8], second: u64) -> PathBuf {
        let file = self.at(name);
        fs::write(&file, bytes).expect("the file is written");
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + second);
        fs::OpenOptions::new().write(true).open(&file).expect("the file opens").set_modified(time).expect("a time");
        file
    }

    fn port(&self) -> Store {
        self.bench.open().with_file_text(Arc::new(OfficeText::new(Arc::new(FaultyDisk(Arc::clone(&self.bench.faults))))))
    }

    fn saved_by_notes_app(&self, name: &str, text: &str) -> (Store, String) {
        let mut store = self.bench.open().with_file_text(Arc::new(NotesApp(text.to_owned())));
        let id = link(&mut store, self.at(name)).id.clone();
        assert_eq!(store.get(&id).expect("the note").body, text);
        (self.port(), id)
    }
}

struct NotesApp(String);

impl FileText for NotesApp {
    fn read(&self, _: FileKind, _: &Path) -> io::Result<Option<String>> {
        Ok(Some(self.0.clone()))
    }
}

fn body(store: &Store, id: &str) -> (String, Option<f64>) {
    let note = store.get(id).expect("the note");
    (note.body.clone(), note.file_mtime)
}

fn only(store: &Store) -> LinkedDocument {
    let mut documents = store.linked_documents();
    assert_eq!(documents.len(), 1);
    documents.remove(0)
}

fn failed(read: DocumentRead) -> (f64, &'static str, String) {
    match read {
        DocumentRead::Failed { mtime, error } => (mtime, error.code, error.message),
        other => panic!("{other:?} is not a failure"),
    }
}

fn read_and_keep(store: &mut Store) -> bool {
    let document = only(store);
    match store.document_reader().read(&document, None) {
        DocumentRead::Text(text) => store.take_document_text(&document, text).expect("the text is saved"),
        other => panic!("{other:?} is not text"),
    }
}

#[test]
fn a_document_that_changed_is_read_away_from_the_library_and_then_saved_with_its_time() {
    let files = Files::new();
    files.put("report.docx", &docx(&paragraph("old words")), 0);
    let (mut store, id) = files.saved_by_notes_app("report.docx", "old words\n\n");
    assert_eq!(store.document_reader().read(&only(&store), None), DocumentRead::UpToDate, "notes-app already read this version");
    let file = files.put("report.docx", &docx(&paragraph("new words")), 60);
    assert!(read_and_keep(&mut store));
    assert_eq!(body(&store, &id), ("new words\n\n".to_owned(), Some(mtime(&file))));
    assert_eq!(body(&files.bench.open(), &id), ("new words\n\n".to_owned(), Some(mtime(&file))), "the library file holds it");
    assert_eq!(store.document_reader().read(&only(&store), None), DocumentRead::UpToDate);
}

#[test]
fn each_type_the_port_reads_is_read_when_it_is_linked_and_the_others_wait_for_notes_app() {
    let files = Files::new();
    let mut store = files.port();
    let sheet = r#"<table:table table:name="A"><table:table-row><table:table-cell><text:p>pears</text:p></table:table-cell></table:table-row></table:table>"#;
    for (name, bytes, text) in [
        ("a.dotm", docx(&paragraph("apples")), "apples\n\n"),
        ("b.xlsm", xlsx(&format!("<row r=\"1\">{}</row>", cell("A1", "plums"))), "## Budget\n| plums |\n| --- |"),
        ("c.ods", ods(sheet), "## A\n| pears |\n| --- |"),
    ] {
        let file = files.put(name, &bytes, 0);
        let note = link(&mut store, &file);
        assert_eq!((note.body.as_str(), note.file_mtime), (text, Some(mtime(&file))), "{name}");
    }
    assert_eq!(store.linked_documents().len(), 3);
    for name in ["d.doc", "e.rtf", "f.odt", "g.xlsb"] {
        let file = files.put(name, b"anything", 0);
        let note = link(&mut store, &file);
        assert_eq!((note.body.as_str(), note.file_mtime), ("", None), "{name}: with no time, notes-app reads it on its next look");
    }
    assert_eq!(store.linked_documents().len(), 3, "the port does not try the types it cannot read");
}

#[test]
fn the_text_notes_app_saved_stays_when_the_port_cannot_read_the_type_and_notes_app_reads_it_later() {
    let files = Files::new();
    for (name, no_reader) in [("old.rtf", false), ("old.docx", true)] {
        let file = files.put(name, b"one", 0);
        let (mut store, id) = files.saved_by_notes_app(name, "what notes-app read");
        if no_reader {
            store = files.bench.open();
        }
        let before = body(&store, &id);
        files.put(name, b"two", 60);
        assert_eq!(store.refresh_file_note(&id).expect("a refresh"), (false, false), "{name}");
        assert_eq!(body(&store, &id), before, "{name}: the text and the time it was read at stay together");
        assert_ne!(before.1, Some(mtime(&file)), "{name}: notes-app sees a newer file");
        let mut notes_app = files.bench.open().with_file_text(Arc::new(NotesApp("read again".to_owned())));
        assert_eq!(notes_app.refresh_file_note(&id).expect("a refresh"), (true, false), "{name}");
        assert_eq!(body(&notes_app, &id).0, "read again", "{name}");
    }
}

#[test]
fn a_file_that_became_a_document_the_port_cannot_read_keeps_its_text_and_gives_up_its_time() {
    let files = Files::new();
    files.put("note.rtf", b"{\\rtf1}", 0);
    let (mut store, id) = files.saved_by_notes_app("note.rtf", "kept");
    let mut row = (**store.get(&id).expect("the note")).clone();
    row.file_kind = Some("text".to_owned());
    store.library.notes[0] = Arc::new(row);
    assert_eq!(store.refresh_file_note(&id).expect("a refresh"), (true, false));
    assert_eq!(body(&store, &id), ("kept".to_owned(), None));
    assert_eq!(store.get(&id).expect("the note").file_kind.as_deref(), Some("docx"));
}

#[test]
fn a_file_that_cannot_be_read_keeps_the_text_and_time_it_had_and_says_why() {
    let whole = docx(&paragraph("whole"));
    let damaged = "This file is damaged or is not a real Office document.";
    for bytes in [&b""[..], &whole[..whole.len() / 2], &[0xd0, 0xcf, 0x11, 0xe0]] {
        let files = Files::new();
        files.put("report.docx", &whole, 0);
        let (mut store, id) = files.saved_by_notes_app("report.docx", "what notes-app read");
        let before = body(&store, &id);
        let file = files.put("report.docx", bytes, 60);
        let read = store.document_reader().read(&only(&store), None);
        assert_eq!(failed(read), (mtime(&file), "EZIP", damaged.to_owned()));
        assert_eq!(store.document_reader().read(&only(&store), Some(mtime(&file))), DocumentRead::NotReadAgain, "the same version is not tried twice");
        assert_eq!(store.refresh_file_note(&id).expect_err("a refresh fails").code, "EZIP");
        assert_eq!(body(&store, &id), before);
        assert_eq!(body(&files.bench.open(), &id), before, "nothing was saved over it");
    }
}

#[test]
fn a_file_the_disk_refuses_keeps_its_text_and_is_read_once_it_is_free() {
    let files = Files::new();
    files.put("report.docx", &docx(&paragraph("old")), 0);
    let (mut store, id) = files.saved_by_notes_app("report.docx", "old\n\n");
    files.put("report.docx", &docx(&paragraph("new")), 60);
    files.bench.faults.byte_reads.store(true, Ordering::SeqCst);
    assert_eq!(failed(store.document_reader().read(&only(&store), None)).1, "EPERM");
    assert_eq!(body(&store, &id).0, "old\n\n");
    files.bench.faults.byte_reads.store(false, Ordering::SeqCst);
    assert!(read_and_keep(&mut store));
    assert_eq!(body(&store, &id).0, "new\n\n");
}

#[cfg(windows)]
#[test]
fn a_file_word_has_open_keeps_its_text_and_is_read_once_word_closes_it() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let files = Files::new();
    files.put("report.docx", &docx(&paragraph("old")), 0);
    let (mut store, id) = files.saved_by_notes_app("report.docx", "old\n\n");
    let file = files.put("report.docx", &docx(&paragraph("new")), 60);
    let word = fs::OpenOptions::new().read(true).share_mode(0).open(&file).expect("Word opens it");
    assert_eq!(failed(store.document_reader().read(&only(&store), None)).1, "EBUSY");
    assert_eq!(body(&store, &id).0, "old\n\n");
    drop(word);
    assert!(read_and_keep(&mut store));
    assert_eq!(body(&store, &id).0, "new\n\n");
}

#[test]
fn a_file_over_fifty_megabytes_is_refused_by_its_size_without_being_read() {
    let files = Files::new();
    let file = files.put("report.docx", b"", 0);
    fs::OpenOptions::new().write(true).open(&file).expect("the file opens").set_len(50 * 1024 * 1024 + 1).expect("a size");
    let mut store = files.bench.open();
    link(&mut store, &file);
    files.bench.faults.byte_reads.store(true, Ordering::SeqCst);
    let store = files.port();
    assert_eq!(failed(store.document_reader().read(&only(&store), None)).1, "ETOOBIG");
}

struct SavedWhileRead(PathBuf);

impl FileText for SavedWhileRead {
    fn read(&self, _: FileKind, _: &Path) -> io::Result<Option<String>> {
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        fs::OpenOptions::new().write(true).open(&self.0)?.set_modified(time)?;
        Ok(Some("half of each".to_owned()))
    }
}

#[test]
fn a_file_saved_while_it_is_read_gives_no_text_until_the_next_look() {
    let files = Files::new();
    let file = files.put("report.docx", &docx(&paragraph("old")), 0);
    files.saved_by_notes_app("report.docx", "old\n\n");
    files.put("report.docx", &docx(&paragraph("new")), 60);
    let store = files.bench.open().with_file_text(Arc::new(SavedWhileRead(file.clone())));
    assert_eq!(store.document_reader().read(&only(&store), None), DocumentRead::NotReadAgain);
    fs::remove_file(&file).expect("the file goes");
    assert_eq!(store.document_reader().read(&only(&store), None), DocumentRead::Missing);
}

#[test]
fn text_is_not_taken_by_a_note_that_changed_while_its_file_was_read() {
    let files = Files::new();
    files.put("report.docx", &docx(&paragraph("old")), 0);
    let (mut store, id) = files.saved_by_notes_app("report.docx", "old\n\n");
    files.put("report.docx", &docx(&paragraph("new")), 60);
    let document = only(&store);
    let DocumentRead::Text(text) = store.document_reader().read(&document, None) else { panic!("the file has text") };
    let before = store.library.clone();
    let changes: [fn(&mut Note); 4] = [
        |n| n.file_path = Some("/elsewhere/report.docx".to_owned()),
        |n| n.file_mtime = Some(5.0),
        |n| n.trashed_at = Some(1),
        |n| n.lock = Some(NoteLock { v: 1, kdf: "scrypt", n: 1.0, salt: String::new(), iv: String::new(), tag: String::new(), ct: String::new() }),
    ];
    for (i, change) in changes.into_iter().enumerate() {
        let mut row = (**store.get(&id).expect("the note")).clone();
        change(&mut row);
        store.library.notes[0] = Arc::new(row);
        assert!(!store.take_document_text(&document, text.clone()).expect("no save"), "change {i}");
        assert_eq!(store.get(&id).expect("the note").body, "old\n\n", "change {i}");
        store.library = before.clone();
    }
    assert!(store.take_document_text(&document, text.clone()).expect("a save"));
    assert!(!store.take_document_text(&document, text.clone()).expect("no save"), "the same text is not taken twice");
    store.destroy(&id).expect("the note goes");
    assert!(!store.take_document_text(&document, text).expect("no save"));
}

#[test]
fn trashed_and_locked_notes_and_other_files_are_not_read() {
    let files = Files::new();
    let mut store = files.port();
    let shown = link(&mut store, files.put("a.docx", &docx(&paragraph("a")), 0)).id.clone();
    let trashed = link(&mut store, files.put("b.docx", &docx(&paragraph("b")), 0)).id.clone();
    link(&mut store, files.put("c.md", b"c", 0));
    link(&mut store, files.put("d.pdf", b"%PDF-1.4", 0));
    store.trash(&trashed).expect("a trip to the trash");
    assert_eq!(only(&store).id, shown);
}

#[test]
fn text_that_cannot_be_saved_leaves_the_note_as_it_was() {
    let files = Files::new();
    files.put("report.docx", &docx(&paragraph("old")), 0);
    let (mut store, id) = files.saved_by_notes_app("report.docx", "old\n\n");
    files.put("report.docx", &docx(&paragraph("new")), 60);
    let document = only(&store);
    let before = body(&store, &id);
    let DocumentRead::Text(text) = store.document_reader().read(&document, None) else { panic!("the file has text") };
    files.bench.fail_writes(true);
    assert_eq!(store.take_document_text(&document, text).expect_err("the save fails").code, "EPERM");
    assert_eq!(body(&store, &id), before);
    files.bench.fail_writes(false);
    assert_eq!(body(&files.bench.open(), &id), before);
}

#[test]
fn an_empty_document_is_saved_as_empty_because_that_is_what_it_says() {
    let files = Files::new();
    files.put("report.docx", &docx(&paragraph("old")), 0);
    let (mut store, id) = files.saved_by_notes_app("report.docx", "old\n\n");
    let file = files.put("report.docx", &docx(""), 60);
    assert!(read_and_keep(&mut store));
    assert_eq!(body(&store, &id), (String::new(), Some(mtime(&file))));
    assert_eq!(store.document_reader().read(&only(&store), Some(mtime(&file))), DocumentRead::NotReadAgain);
}

#[test]
fn an_unreadable_spreadsheet_never_empties_the_text_notes_app_saved() {
    for (name, bytes) in
        [("a.ods", office::zipped([("content.xml", &b""[..])])), ("b.ods", office::zipped([("content.xml", &b"<a/>"[..])])), ("c.xlsx", office::without_its_workbook())]
    {
        let files = Files::new();
        files.put(name, b"", 0);
        let (store, id) = files.saved_by_notes_app(name, "what notes-app read");
        let before = body(&store, &id);
        files.put(name, &bytes, 60);
        assert_eq!(failed(store.document_reader().read(&only(&store), None)).1, "EZIP", "{name}");
        assert_eq!(body(&store, &id), before, "{name}");
    }
}

#[test]
fn text_notes_app_emptied_because_it_reads_no_xlsm_or_ods_is_read_again_by_the_port() {
    let files = Files::new();
    for (name, bytes) in [
        ("a.xlsm", xlsx(&format!("<row r=\"1\">{}</row>", cell("A1", "plums")))),
        ("b.ods", ods(r#"<table:table table:name="A"><table:table-row><table:table-cell><text:p>plums</text:p></table:table-cell></table:table-row></table:table>"#)),
    ] {
        let file = files.put(name, &bytes, 0);
        let (mut store, id) = files.saved_by_notes_app(name, "");
        assert_eq!(body(&store, &id).1, Some(mtime(&file)), "{name}: notes-app saved no text with this version of the file");
        assert!(read_and_keep(&mut store), "{name}");
        assert!(body(&store, &id).0.contains("plums"), "{name}");
        store.destroy(&id).expect("the note goes");
    }
}

#[test]
fn a_linked_text_file_that_changed_is_read_away_from_the_library_and_kept_with_its_time() {
    let files = Files::new();
    files.put("todo.txt", b"milk\r\n", 0);
    let mut store = files.port();
    let id = link(&mut store, files.at("todo.txt")).id.clone();
    let watched = store.linked_text_file(&id).expect("a linked text file");
    assert_eq!(store.document_reader().read(&watched, None), DocumentRead::UpToDate, "nothing changed since it was opened");
    let file = files.put("todo.txt", b"milk\r\neggs\r\n", 60);
    match store.document_reader().read(&watched, None) {
        DocumentRead::Text(text) => assert!(store.take_document_text(&watched, text).expect("kept")),
        other => panic!("{other:?} is not text"),
    }
    assert_eq!(body(&store, &id), ("milk\neggs\n".to_owned(), Some(mtime(&file))));
    assert_eq!(fs::read(&file).expect("the file"), b"milk\r\neggs\r\n", "reading never writes the file");
    let watched = store.linked_text_file(&id).expect("still linked");
    assert_eq!(store.document_reader().read(&watched, None), DocumentRead::UpToDate);
}

#[test]
fn a_linked_text_file_that_went_away_or_became_unreadable_says_so() {
    let files = Files::new();
    files.put("todo.txt", b"milk\n", 0);
    let mut store = files.port();
    let id = link(&mut store, files.at("todo.txt")).id.clone();
    let watched = store.linked_text_file(&id).expect("a linked text file");
    files.put("todo.txt", b"\xff\xfe not text", 30);
    let (_, code, _) = failed(store.document_reader().read(&watched, None));
    assert_eq!(code, "EENCODING");
    fs::remove_file(files.at("todo.txt")).expect("removed");
    assert_eq!(store.document_reader().read(&watched, None), DocumentRead::Missing);
    assert_eq!(body(&store, &id).0, "milk\n", "the last text is kept");
}

#[test]
fn only_a_linked_text_note_that_can_be_edited_is_watched_and_a_stale_read_is_not_taken() {
    let files = Files::new();
    files.put("todo.txt", b"milk\n", 0);
    files.put("report.docx", &docx(&paragraph("words")), 0);
    let mut store = files.port();
    let text = link(&mut store, files.at("todo.txt")).id.clone();
    let report = link(&mut store, files.at("report.docx")).id.clone();
    assert!(store.linked_text_file(&report).is_none(), "documents are read by their own reader");
    assert!(store.linked_text_file("no-such-note").is_none());
    let watched = store.linked_text_file(&text).expect("a linked text file");
    files.put("todo.txt", b"milk\nbread\n", 60);
    let DocumentRead::Text(read) = store.document_reader().read(&watched, None) else { panic!("text") };
    store.update(&text, notes_core::store::NotePatch { body: Some("milk\ntea\n".to_owned()), force: true, ..Default::default() }).expect("saved");
    assert!(!store.take_document_text(&watched, read).expect("no error"), "the note changed while the file was read");
    assert_eq!(body(&store, &text).0, "milk\ntea\n");
    store.trash(&text).expect("trashed");
    assert!(store.linked_text_file(&text).is_none(), "a trashed note is not watched");
}
