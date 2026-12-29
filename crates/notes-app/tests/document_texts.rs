use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use gpui_kit::{AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::document_texts::DocumentTexts;
use notes_app::library::{OpenLibrary, open, open_read_only};
use notes_app::window::NotesWindow;
use notes_core::office_text::OfficeText;
use notes_core::store::Store;
use serde_json::json;

#[path = "support/docx.rs"]
mod docx;
#[path = "../../notes-core/tests/support/faulty_disk.rs"]
mod faulty_disk;

use docx::docx;
use faulty_disk::{Faults, FaultyDisk};

const NOW: i64 = 1_797_724_800_000;
const READ_BY_NOTES_APP: &str = "what notes-app read";
const DAMAGED: &str = "Notes could not read this file, so the text here may be out of date. This file is damaged or is not a real Office document.";
const TIP_WAIT: Duration = Duration::from_secs(1);

struct Library {
    dir: tempfile::TempDir,
}

impl Library {
    fn with(files: &[(&str, Vec<u8>)]) -> Self {
        let library = Self { dir: tempfile::tempdir().expect("a scratch folder") };
        let notes: Vec<_> = files
            .iter()
            .map(|(name, bytes)| {
                let file = library.put(name, bytes, 0);
                json!({ "id": name, "title": name, "body": READ_BY_NOTES_APP, "tags": [], "folderId": null, "pinned": false, "filePath": file.to_string_lossy(), "fileKind": "docx", "fileMtime": 1, "createdAt": NOW, "updatedAt": NOW })
            })
            .collect();
        let saved = json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": notes });
        std::fs::write(library.data().join("notes.json"), saved.to_string()).expect("the library is written");
        library
    }

    fn data(&self) -> &Path {
        self.dir.path()
    }

    fn put(&self, name: &str, bytes: &[u8], second: u64) -> PathBuf {
        let file = self.dir.path().join(name);
        std::fs::write(&file, bytes).expect("the file is written");
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + second);
        std::fs::OpenOptions::new().write(true).open(&file).expect("the file opens").set_modified(time).expect("a time");
        file
    }

    fn saved(&self, id: &str) -> String {
        Store::new(self.data()).load().get(id).expect("the note").body.clone()
    }

    fn on_faulty_disk(&self, faults: &Arc<Faults>) -> OpenLibrary {
        let mut opened = open(self.data(), false);
        let disk = Arc::new(FaultyDisk(Arc::clone(faults)));
        opened.store = Store::new(self.data()).with_disk(disk.clone()).with_file_text(Arc::new(OfficeText::new(disk))).load();
        opened
    }
}

fn window(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1280.0), px(800.0)));
    cx.run_until_parked();
    (cx, view)
}

fn text(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> String {
    window.read_with(cx, |w, _| w.library().store.get(id).expect("the note").body.clone())
}

fn error(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> Option<String> {
    window.read_with(cx, |w, _| w.library().file_errors.get(id).cloned())
}

fn look_again(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) {
    cx.deactivate_window();
    window.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
}

fn found(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, query: &str) -> Vec<String> {
    window.update_in(cx, |w, window, cx| w.search_list(window, cx));
    cx.run_until_parked();
    cx.simulate_input(query);
    cx.executor().advance_clock(TIP_WAIT);
    cx.run_until_parked();
    window.read_with(cx, |w, cx| w.note_list().read(cx).card_ids().to_vec())
}

fn tip_over(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    let at = cx.debug_bounds(selector).expect("the badge is drawn").center();
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.executor().advance_clock(TIP_WAIT);
    cx.run_until_parked();
    cx.debug_bounds("tooltip").is_some()
}

#[gpui_kit::test]
fn a_search_finds_a_word_that_is_only_in_a_word_file(cx: &mut TestAppContext) {
    let library = Library::with(&[("Lease.docx", docx("The marmalade clause")), ("Other.docx", docx("Nothing here"))]);
    let (cx, window) = window(cx, open(library.data(), false));
    assert_eq!(text(cx, &window, "Lease.docx"), "The marmalade clause\n\n");
    assert_eq!(library.saved("Lease.docx"), "The marmalade clause\n\n", "the library file holds it for notes-app too");
    assert_eq!(found(cx, &window, "marmalade"), ["Lease.docx"]);
}

#[gpui_kit::test]
fn a_document_saved_in_word_is_read_again_when_the_window_comes_back(cx: &mut TestAppContext) {
    let library = Library::with(&[("Lease.docx", docx("until May"))]);
    let (cx, window) = window(cx, open(library.data(), false));
    window.update_in(cx, |w, window, cx| w.open_note("Lease.docx", false, window, cx));
    cx.run_until_parked();
    library.put("Lease.docx", &docx("until June"), 60);
    assert_eq!(text(cx, &window, "Lease.docx"), "until May\n\n");
    look_again(cx, &window);
    assert_eq!(text(cx, &window, "Lease.docx"), "until June\n\n");
    let shown = window.read_with(cx, |w, cx| w.note_view().read(cx).note().map(|n| n.body.clone()));
    assert_eq!(shown.as_deref(), Some("until June\n\n"), "the open note shows the new text");
}

#[gpui_kit::test]
fn a_file_that_cannot_be_read_keeps_the_text_notes_app_saved_and_its_badge_says_why(cx: &mut TestAppContext) {
    let library = Library::with(&[("Broken.docx", b"half a file".to_vec()), ("Good.docx", docx("fine"))]);
    let before = std::fs::read(library.data().join("notes.json")).expect("the library");
    let (cx, window) = window(cx, open(library.data(), false));
    assert_eq!(text(cx, &window, "Broken.docx"), READ_BY_NOTES_APP);
    assert_eq!(library.saved("Broken.docx"), READ_BY_NOTES_APP);
    assert_ne!(std::fs::read(library.data().join("notes.json")).expect("the library"), before, "the good file next to it was saved");
    assert_eq!(error(cx, &window, "Broken.docx").as_deref(), Some(DAMAGED));
    assert_eq!(error(cx, &window, "Good.docx"), None);
    assert!(!tip_over(cx, "file-Good.docx"), "a file that was read has no tooltip");
    assert!(tip_over(cx, "file-Broken.docx"));
    let tip = cx.debug_bounds("tooltip").expect("the tooltip").size;
    assert!(tip.width <= px(320.0) && tip.height > px(30.0), "a long reason wraps: {tip:?}");
    assert_eq!((cx.debug_bounds("unread-Broken.docx").is_some(), cx.debug_bounds("unread-Good.docx").is_some()), (true, false), "the mark is more than a colour");
    library.put("Broken.docx", &docx("mended"), 60);
    look_again(cx, &window);
    assert_eq!((text(cx, &window, "Broken.docx").as_str(), error(cx, &window, "Broken.docx")), ("mended\n\n", None));
    assert!(!tip_over(cx, "file-Broken.docx"), "the mark goes once the file is read");
    assert!(cx.debug_bounds("unread-Broken.docx").is_none());
}

#[gpui_kit::test]
fn a_file_another_program_has_open_is_read_once_it_is_free(cx: &mut TestAppContext) {
    let library = Library::with(&[("Lease.docx", docx("until June"))]);
    let faults = Arc::new(Faults::default());
    faults.byte_reads.store(true, Ordering::SeqCst);
    let (cx, window) = window(cx, library.on_faulty_disk(&faults));
    assert_eq!(text(cx, &window, "Lease.docx"), READ_BY_NOTES_APP);
    assert_eq!(error(cx, &window, "Lease.docx").as_deref(), Some("Notes could not read this file, so the text here may be out of date. Notes is not allowed to open it."));
    faults.byte_reads.store(false, Ordering::SeqCst);
    look_again(cx, &window);
    assert_eq!((text(cx, &window, "Lease.docx").as_str(), error(cx, &window, "Lease.docx")), ("until June\n\n", None), "the same version of the file is tried again");
}

#[gpui_kit::test]
fn text_that_cannot_be_saved_says_so_and_changes_nothing(cx: &mut TestAppContext) {
    let library = Library::with(&[("Lease.docx", docx("until June"))]);
    let faults = Arc::new(Faults::default());
    let opened = library.on_faulty_disk(&faults);
    faults.writes.store(true, Ordering::SeqCst);
    let (cx, window) = window(cx, opened);
    assert_eq!(text(cx, &window, "Lease.docx"), READ_BY_NOTES_APP);
    let toast = window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned));
    assert_eq!(toast.as_deref(), Some("Could not save the text of a file: EPERM: locked"));
    faults.writes.store(false, Ordering::SeqCst);
    look_again(cx, &window);
    assert_eq!(library.saved("Lease.docx"), "until June\n\n");
}

#[gpui_kit::test]
fn a_file_that_is_gone_keeps_its_text_and_loses_its_mark(cx: &mut TestAppContext) {
    let library = Library::with(&[("Broken.docx", b"half a file".to_vec())]);
    let (cx, window) = window(cx, open(library.data(), false));
    assert!(error(cx, &window, "Broken.docx").is_some());
    std::fs::remove_file(library.data().join("Broken.docx")).expect("the file goes");
    look_again(cx, &window);
    assert_eq!((text(cx, &window, "Broken.docx").as_str(), error(cx, &window, "Broken.docx")), (READ_BY_NOTES_APP, None));
}

#[gpui_kit::test]
fn twenty_documents_are_all_read(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..20).map(|i| format!("{i}.docx")).collect();
    let files: Vec<(&str, Vec<u8>)> = names.iter().map(|n| (n.as_str(), docx(&format!("text of {n}")))).collect();
    let library = Library::with(&files);
    let (cx, window) = window(cx, open(library.data(), false));
    for name in &names {
        assert_eq!(text(cx, &window, name), format!("text of {name}\n\n"));
    }
}

#[gpui_kit::test]
fn a_library_open_to_look_at_reads_no_documents(cx: &mut TestAppContext) {
    let library = Library::with(&[("Lease.docx", docx("until June"))]);
    let before = std::fs::read(library.data().join("notes.json")).expect("the library");
    let (cx, window) = window(cx, open_read_only(library.data()));
    look_again(cx, &window);
    assert_eq!(text(cx, &window, "Lease.docx"), READ_BY_NOTES_APP);
    assert_eq!(std::fs::read(library.data().join("notes.json")).expect("the library"), before);
}

#[gpui_kit::test]
fn a_document_is_never_read_on_the_thread_that_draws_the_window(cx: &mut TestAppContext) {
    let library = Library::with(&[("Lease.docx", docx("until June"))]);
    let shared = std::rc::Rc::new(std::cell::RefCell::new(open(library.data(), false)));
    let texts = cx.new(|_| DocumentTexts::new(shared.clone()));
    texts.update(cx, |texts, cx| {
        texts.read(cx);
        assert!(texts.is_reading());
    });
    assert_eq!(shared.borrow().store.get("Lease.docx").expect("the note").body, READ_BY_NOTES_APP, "the call returns before the file is read");
    cx.run_until_parked();
    assert!(!texts.read_with(cx, |texts, _| texts.is_reading()));
    assert_eq!(shared.borrow().store.get("Lease.docx").expect("the note").body, "until June\n\n");
}

#[gpui_kit::test]
fn a_look_asked_for_while_another_runs_happens_after_it(cx: &mut TestAppContext) {
    let library = Library::with(&[("First.docx", docx("first")), ("Second.docx", docx("second"))]);
    let shared = std::rc::Rc::new(std::cell::RefCell::new(open(library.data(), false)));
    shared.borrow_mut().store.trash("Second.docx").expect("a trip to the trash");
    let texts = cx.new(|_| DocumentTexts::new(shared.clone()));
    texts.update(cx, |texts, cx| texts.read(cx));
    shared.borrow_mut().store.restore("Second.docx").expect("a way back");
    texts.update(cx, |texts, cx| texts.read(cx));
    cx.run_until_parked();
    assert!(!texts.read_with(cx, |texts, _| texts.is_reading()));
    let body = |id: &str| shared.borrow().store.get(id).expect("the note").body.clone();
    assert_eq!((body("First.docx").as_str(), body("Second.docx").as_str()), ("first\n\n", "second\n\n"));
}

#[gpui_kit::test]
fn a_file_put_back_as_it_was_loses_its_mark(cx: &mut TestAppContext) {
    let library = Library::with(&[("Lease.docx", docx("until June"))]);
    let (cx, window) = window(cx, open(library.data(), false));
    library.put("Lease.docx", b"half a file", 60);
    look_again(cx, &window);
    assert!(error(cx, &window, "Lease.docx").is_some());
    library.put("Lease.docx", &docx("until June"), 0);
    look_again(cx, &window);
    assert_eq!((text(cx, &window, "Lease.docx").as_str(), error(cx, &window, "Lease.docx")), ("until June\n\n", None));
}

#[gpui_kit::test]
fn a_note_whose_time_was_cleared_by_a_merge_is_read_again(cx: &mut TestAppContext) {
    let library = Library::with(&[("Lease.docx", docx("until June"))]);
    let shared = std::rc::Rc::new(std::cell::RefCell::new(open(library.data(), false)));
    let texts = cx.new(|_| DocumentTexts::new(shared.clone()));
    texts.update(cx, |texts, cx| texts.read(cx));
    cx.run_until_parked();
    let mut merged = (**shared.borrow().store.get("Lease.docx").expect("the note")).clone();
    (merged.body, merged.file_mtime) = ("text from the other computer".to_owned(), None);
    shared.borrow_mut().store.library.notes[0] = Arc::new(merged);
    texts.update(cx, |texts, cx| texts.read(cx));
    cx.run_until_parked();
    assert_eq!(shared.borrow().store.get("Lease.docx").expect("the note").body, "until June\n\n");
}
