use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use gpui_kit::{Entity, ListOffset, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::library::{OpenLibrary, open, open_read_only};
use notes_app::note_menu::{MenuFacts, menu_groups, saved_as_markdown_message};
use notes_app::window::{FileCall, NotesWindow};
use notes_app::word_view::{LOOK_EVERY, LOOKS_BEFORE_GONE, WITHOUT_LAYOUT, WordState, WordView, broken_text};
use notes_core::markdown::{Block, BlockKind, InlineKind};
use notes_core::model::Note;
use notes_core::office_text::OfficeText;
use notes_core::store::{LinkOpts, Store};
use serde_json::json;

#[path = "support/docx.rs"]
mod docx;
#[path = "../../notes-core/tests/support/faulty_disk.rs"]
mod faulty_disk;
#[path = "support/sample_png.rs"]
mod sample_png;
#[path = "support/word_report.rs"]
mod word_report;

use docx::docx;
use faulty_disk::{Faults, FaultyDisk};
use sample_png::{sample_png, write_sample_png};
use word_report::word_report;

const NOW: i64 = 1_797_724_800_000;
const DAMAGED: &str = "This file is damaged or is not a real Office document.";
const NOT_ALLOWED: &str = "Notes is not allowed to open it.";
const MARKDOWN: &str = "# Trail guide\n\nThe north loop is **open** from May. Read [the park rules](https://example.com/rules) before you set out, *above all* the part on fires.\n\n## What to bring\n\n-   Water, two litres each\n-   Warm clothes\n    -   A hat\n    -   Dry socks\n\n## The way up\n\n1.  Leave the car at the lower gate\n2.  Follow the stream to the bridge\n3.  Turn left at the old mill\n\n## Loops\n\n| **Loop** | **Length** | **Climb** |\n| --- | --- | --- |\n| North | 6.2 km | 640 m |\n| Ridge | 11.8 km | 910 m |\n\n";

type Files = Rc<RefCell<Vec<FileCall>>>;

struct Library {
    dir: tempfile::TempDir,
}

impl Library {
    fn with(files: &[(&str, Vec<u8>)]) -> Self {
        let library = Self { dir: tempfile::tempdir().expect("a scratch folder") };
        let mut notes: Vec<_> = files
            .iter()
            .map(|(name, bytes)| {
                let file = library.put(name, bytes, 0);
                json!({ "id": name, "title": name, "body": "text saved before", "tags": ["trips"], "folderId": null, "pinned": false, "filePath": file.to_string_lossy(), "fileKind": "docx", "fileMtime": 1, "createdAt": NOW, "updatedAt": NOW })
            })
            .collect();
        notes.push(json!({ "id": "plain", "title": "Plain", "body": "words", "tags": [], "folderId": null, "pinned": false, "createdAt": NOW, "updatedAt": NOW }));
        let saved = json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": notes });
        std::fs::write(library.data().join("notes.json"), saved.to_string()).expect("the library is written");
        library
    }

    fn report() -> Self {
        Self::with(&[("Guide.docx", report("Trail guide"))])
    }

    fn data(&self) -> &Path {
        self.dir.path()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.data().join(name)
    }

    fn put(&self, name: &str, bytes: &[u8], second: u64) -> PathBuf {
        let file = self.file(name);
        std::fs::write(&file, bytes).expect("the file is written");
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + second);
        std::fs::OpenOptions::new().write(true).open(&file).expect("the file opens").set_modified(time).expect("a time");
        file
    }

    fn on_faulty_disk(&self, faults: &Arc<Faults>) -> OpenLibrary {
        let mut opened = open(self.data(), false);
        let disk = Arc::new(FaultyDisk(Arc::clone(faults)));
        opened.store = Store::new(self.data()).with_disk(disk.clone()).with_file_text(Arc::new(OfficeText::new(disk))).load();
        opened
    }
}

fn report(title: &str) -> Vec<u8> {
    word_report(title, &sample_png(48, 20))
}

fn window(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>, Files) {
    cx.update(gpui_kit::init);
    let files: Files = Rc::default();
    let seen = Rc::clone(&files);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx).with_file_calls(move |call, _| seen.borrow_mut().push(call)));
    cx.simulate_resize(size(px(1280.0), px(1200.0)));
    cx.run_until_parked();
    (cx, view, files)
}

fn show(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
}

fn opened<'a>(cx: &'a mut TestAppContext, library: &Library, id: &str) -> (&'a mut VisualTestContext, Entity<NotesWindow>, Files) {
    let (cx, window, files) = window(cx, open(library.data(), false));
    show(cx, &window, id);
    (cx, window, files)
}

fn word_view(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<Entity<WordView>> {
    window.read_with(cx, |w, cx| w.note_view().read(cx).word_view().cloned())
}

fn state(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> WordState {
    word_view(cx, window).expect("the Word view").read_with(cx, |word, _| word.state().clone())
}

fn shown(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    match state(cx, window) {
        WordState::Shown(note) => Some(note.text.clone()),
        WordState::Reading | WordState::Broken { .. } => None,
    }
}

fn broken(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    match state(cx, window) {
        WordState::Broken { reason, .. } => Some(reason),
        WordState::Reading | WordState::Shown(_) => None,
    }
}

fn wait_for_a_look(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(LOOK_EVERY + Duration::from_millis(1));
    cx.run_until_parked();
}

fn pictures_ready(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> usize {
    word_view(cx, window).expect("the Word view").read_with(cx, |word, _| word.pictures().loaded())
}

fn is_drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn press(cx: &mut VisualTestContext, selector: &'static str) {
    let at = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn")).center();
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

fn current(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<Arc<Note>> {
    window.read_with(cx, |w, cx| w.note_view().read(cx).note().cloned())
}

fn notes(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> usize {
    window.read_with(cx, |w, _| w.library().store.library.notes.len())
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).expect("the folder").map(|e| e.expect("an entry").file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn links(blocks: &[Block]) -> Vec<String> {
    let mut found = Vec::new();
    for block in blocks {
        block.walk(&mut |b| {
            for inline in &b.inlines {
                inline.walk(&mut |i| {
                    if let InlineKind::Link { href, .. } = &i.kind {
                        found.push(href.clone());
                    }
                });
            }
        });
    }
    found
}

#[gpui_kit::test]
fn a_word_note_shows_its_headings_lists_table_link_and_picture(cx: &mut TestAppContext) {
    let library = Library::report();
    let (cx, window, _) = opened(cx, &library, "Guide.docx");
    let WordState::Shown(note) = state(cx, &window) else { panic!("the document is shown") };
    assert_eq!(note.text, format!("{MARKDOWN}![The ridge in October](image1.png)\n"));
    let kinds: Vec<&BlockKind> = note.blocks.iter().map(|b| &b.kind).collect();
    assert!(matches!(kinds[0], BlockKind::Heading { level: 1, .. }), "{:?}", kinds[0]);
    assert!(kinds.iter().any(|k| matches!(k, BlockKind::BulletList { .. })) && kinds.iter().any(|k| matches!(k, BlockKind::OrderedList { .. })), "{kinds:?}");
    assert_eq!(links(&note.blocks), ["https://example.com/rules"]);
    for part in ["file-row", "file-kind", "file-path", "file-banner", "file-banner-open", "rendered-view", "rendered-table", "rendered-row-0"] {
        assert!(is_drawn(cx, part), "{part}");
    }
    assert_eq!(pictures_ready(cx, &window), 1);
    let (editable, live) = window.read_with(cx, |w, cx| (w.note_view().read(cx).is_editable(), w.note_view().read(cx).live_note().is_some()));
    assert!(!editable && !live, "the text cannot be typed in");
    assert_eq!(current(cx, &window).map(|n| n.body.contains("Dry socks")), Some(true), "the text for the search is still kept");
}

#[gpui_kit::test]
fn the_line_above_the_text_opens_the_file_in_its_own_app(cx: &mut TestAppContext) {
    assert_eq!(WITHOUT_LAYOUT, "Shown without its page layout.");
    let library = Library::report();
    let (cx, _, files) = opened(cx, &library, "Guide.docx");
    press(cx, "file-banner-open");
    assert_eq!(*files.borrow(), [FileCall::Open(library.file("Guide.docx"))]);
}

#[gpui_kit::test]
fn a_file_changed_on_disk_is_read_again_and_keeps_its_place(cx: &mut TestAppContext) {
    let library = Library::report();
    let (cx, window, _) = opened(cx, &library, "Guide.docx");
    let word = word_view(cx, &window).expect("the Word view");
    let place = ListOffset { item_ix: 4, offset_in_item: px(3.0) };
    cx.simulate_resize(size(px(1280.0), px(320.0)));
    word.update(cx, |word, cx| {
        word.list().scroll_to(place);
        cx.notify();
    });
    cx.run_until_parked();
    library.put("Guide.docx", &report("Trail guide, second edition"), 60);
    cx.run_until_parked();
    assert!(shown(cx, &window).expect("text").starts_with("# Trail guide\n"));
    wait_for_a_look(cx);
    assert!(shown(cx, &window).expect("text").starts_with("# Trail guide, second edition\n"), "no window change is needed");
    let now = word.read_with(cx, |word, _| word.list().logical_scroll_top());
    assert_eq!((now.item_ix, now.offset_in_item), (place.item_ix, place.offset_in_item));
    library.put("Guide.docx", &docx("one line"), 120);
    cx.deactivate_window();
    window.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(shown(cx, &window).as_deref(), Some("one line\n"), "coming back to the window looks at once");
    assert_eq!(word_view(cx, &window), Some(word), "the same view reads the new text");
}

#[gpui_kit::test]
fn a_file_that_did_not_change_is_not_read_again(cx: &mut TestAppContext) {
    let library = Library::report();
    let faults = Arc::<Faults>::default();
    let (cx, window, _) = window(cx, library.on_faulty_disk(&faults));
    show(cx, &window, "Guide.docx");
    let WordState::Shown(before) = state(cx, &window) else { panic!("the document is shown") };
    faults.byte_reads.store(true, Ordering::SeqCst);
    wait_for_a_look(cx);
    let WordState::Shown(after) = state(cx, &window) else { panic!("the document is still shown") };
    assert!(Rc::ptr_eq(&before, &after));
}

#[gpui_kit::test]
fn a_damaged_file_says_why_and_offers_the_default_app(cx: &mut TestAppContext) {
    let library = Library::with(&[("Broken.docx", b"half a file".to_vec())]);
    let (cx, window, files) = opened(cx, &library, "Broken.docx");
    assert_eq!(broken(cx, &window).as_deref(), Some(DAMAGED));
    assert_eq!(broken_text(DAMAGED), "Could not show this Word document. This file is damaged or is not a real Office document.");
    assert!(is_drawn(cx, "file-row") && is_drawn(cx, "file-banner-text") && !is_drawn(cx, "rendered-view"));
    assert!(!is_drawn(cx, "status-count") && !is_drawn(cx, "status-characters"), "text that is not shown is not counted");
    press(cx, "file-banner-open");
    assert_eq!(*files.borrow(), [FileCall::Open(library.file("Broken.docx"))]);
    library.put("Broken.docx", &docx("mended"), 60);
    wait_for_a_look(cx);
    assert_eq!(shown(cx, &window).as_deref(), Some("mended\n"));
    assert!(is_drawn(cx, "status-count"));
    library.put("Broken.docx", b"half a file again", 120);
    wait_for_a_look(cx);
    assert_eq!(broken(cx, &window).as_deref(), Some(DAMAGED), "text that is no longer in the file is not shown as if it were");
}

#[gpui_kit::test]
fn a_file_in_use_keeps_the_text_that_was_read_until_it_is_free(cx: &mut TestAppContext) {
    let library = Library::with(&[("Lease.docx", docx("until May"))]);
    let faults = Arc::<Faults>::default();
    let (cx, window, _) = window(cx, library.on_faulty_disk(&faults));
    faults.byte_reads.store(true, Ordering::SeqCst);
    show(cx, &window, "Lease.docx");
    assert_eq!(broken(cx, &window).as_deref(), Some(NOT_ALLOWED), "with nothing read before, the reason is shown");
    faults.byte_reads.store(false, Ordering::SeqCst);
    wait_for_a_look(cx);
    assert_eq!(shown(cx, &window).as_deref(), Some("until May\n"));
    faults.byte_reads.store(true, Ordering::SeqCst);
    library.put("Lease.docx", &docx("until June"), 60);
    wait_for_a_look(cx);
    assert_eq!(shown(cx, &window).as_deref(), Some("until May\n"));
    faults.byte_reads.store(false, Ordering::SeqCst);
    wait_for_a_look(cx);
    assert_eq!(shown(cx, &window).as_deref(), Some("until June\n"));
}

#[gpui_kit::test]
fn a_file_that_is_gone_says_so_and_offers_no_app(cx: &mut TestAppContext) {
    let library = Library::with(&[("Lease.docx", docx("until May")), ("Gone.docx", docx("gone"))]);
    std::fs::remove_file(library.file("Gone.docx")).expect("the file goes");
    let (cx, window, _) = opened(cx, &library, "Gone.docx");
    assert_eq!(broken(cx, &window).as_deref(), Some("The file is not there any more."));
    assert!(is_drawn(cx, "file-banner") && !is_drawn(cx, "file-banner-open"));
    show(cx, &window, "Lease.docx");
    std::fs::remove_file(library.file("Lease.docx")).expect("the file goes");
    for _ in 1..LOOKS_BEFORE_GONE {
        wait_for_a_look(cx);
        assert_eq!(shown(cx, &window).as_deref(), Some("until May\n"), "text that was read stays while Word swaps the file");
    }
    wait_for_a_look(cx);
    assert_eq!(broken(cx, &window).as_deref(), Some("The file is not there any more."));
    library.put("Lease.docx", &docx("until May"), 0);
    wait_for_a_look(cx);
    assert_eq!(shown(cx, &window).as_deref(), Some("until May\n"), "the same file is shown once it is back");
}

#[gpui_kit::test]
fn the_document_is_read_away_from_the_thread_that_draws(cx: &mut TestAppContext) {
    let library = Library::report();
    let (cx, window, _) = window(cx, open(library.data(), false));
    window.update_in(cx, |w, window, cx| {
        w.open_note("Guide.docx", false, window, cx);
        let word = w.note_view().read(cx).word_view().cloned().expect("the Word view");
        assert!(matches!(word.read(cx).state(), WordState::Reading));
    });
    cx.run_until_parked();
    assert!(shown(cx, &window).is_some());
}

#[gpui_kit::test]
fn pictures_come_from_the_file_and_are_freed_with_the_note(cx: &mut TestAppContext) {
    let library = Library::report();
    write_sample_png(&library.file("image1.png"), 300, 300);
    let (cx, window, _) = opened(cx, &library, "Guide.docx");
    let word = word_view(cx, &window).expect("the Word view");
    let context = word.read_with(cx, |word, _| word.pictures().context());
    assert_eq!((context.note_path.as_deref(), context.vault_root.as_deref()), (None, None), "a document cannot name a file on this computer");
    let bytes = context.in_file.get("image1.png").map(Arc::downgrade).expect("the picture");
    drop(context);
    assert_eq!(bytes.upgrade().as_deref(), Some(sample_png(48, 20).as_slice()));
    assert_eq!(pictures_ready(cx, &window), 1);
    let pictures = word.read_with(cx, |word, _| Rc::downgrade(word.pictures()));
    let view = word.downgrade();
    let kept = pictures.upgrade().expect("the pictures");
    drop(word);
    show(cx, &window, "plain");
    assert_eq!((view.upgrade().is_none(), kept.loaded(), kept.context().in_file.len()), (true, 0, 0), "closing the note empties its pictures, also out of the window");
    drop(kept);
    assert!(pictures.upgrade().is_none() && bytes.upgrade().is_none());
    assert_eq!(names_in(library.data()).iter().filter(|n| n.as_str() == "attachments").count(), 0);
}

#[gpui_kit::test]
fn a_new_version_of_the_file_brings_its_own_pictures(cx: &mut TestAppContext) {
    let library = Library::report();
    let (cx, window, _) = opened(cx, &library, "Guide.docx");
    let word = word_view(cx, &window).expect("the Word view");
    let picture = |cx: &mut VisualTestContext| word.read_with(cx, |word, _| word.pictures().context().in_file.get("image1.png").map(|b| b.to_vec()));
    assert_eq!(picture(cx), Some(sample_png(48, 20)));
    library.put("Guide.docx", &word_report("Trail guide", &sample_png(20, 48)), 60);
    wait_for_a_look(cx);
    assert_eq!(picture(cx), Some(sample_png(20, 48)));
    assert_eq!(pictures_ready(cx, &window), 1);
    library.put("Guide.docx", b"half a file", 120);
    wait_for_a_look(cx);
    assert_eq!((picture(cx), pictures_ready(cx, &window)), (None, 0));
}

#[gpui_kit::test]
fn nothing_ever_writes_to_the_word_file(cx: &mut TestAppContext) {
    let library = Library::report();
    let file = library.file("Guide.docx");
    let before = (std::fs::read(&file).expect("the file"), std::fs::metadata(&file).and_then(|m| m.modified()).expect("a time"));
    let (cx, window, _) = opened(cx, &library, "Guide.docx");
    cx.simulate_input("typed over");
    cx.simulate_keystrokes("backspace enter ctrl-b");
    window.update_in(cx, |w, window, cx| w.run_command("sourceBtn", window, cx));
    window.update_in(cx, |w, window, cx| w.run_command("saveMarkdownBtn", window, cx));
    cx.run_until_parked();
    show(cx, &window, "Guide.docx");
    window.update_in(cx, |w, window, cx| w.run_command("duplicateBtn", window, cx));
    window.update_in(cx, |w, window, cx| w.note_action("deleteBtn", "Guide.docx", window, cx));
    cx.run_until_parked();
    window.update_in(cx, |w, window, cx| w.close_tab(0, window, cx));
    cx.run_until_parked();
    assert_eq!((std::fs::read(&file).expect("the file"), std::fs::metadata(&file).and_then(|m| m.modified()).expect("a time")), before);
}

#[gpui_kit::test]
fn a_library_open_to_look_at_shows_the_document_and_offers_no_copy(cx: &mut TestAppContext) {
    let library = Library::report();
    let before = names_in(library.data());
    let (cx, window, _) = window(cx, open_read_only(library.data()));
    let refused = |cx: &mut VisualTestContext| window.read_with(cx, |w, _| w.library().disk.as_ref().map(|disk| disk.refused()));
    let at_start = refused(cx);
    show(cx, &window, "Guide.docx");
    assert!(shown(cx, &window).is_some_and(|text| text.starts_with(MARKDOWN)));
    window.update_in(cx, |w, window, cx| w.note_action("saveMarkdownBtn", "Guide.docx", window, cx));
    cx.run_until_parked();
    assert_eq!(names_in(library.data()), before);
    assert!(at_start.is_some());
    assert_eq!(refused(cx), at_start, "no write was even tried");
}

#[gpui_kit::test]
fn a_word_note_in_the_trash_is_shown_without_the_button(cx: &mut TestAppContext) {
    let library = Library::report();
    let (cx, window, _) = opened(cx, &library, "Guide.docx");
    window.update_in(cx, |w, window, cx| w.note_action("deleteBtn", "Guide.docx", window, cx));
    cx.run_until_parked();
    show(cx, &window, "Guide.docx");
    assert!(shown(cx, &window).is_some());
    assert!(is_drawn(cx, "file-banner") && !is_drawn(cx, "file-banner-open"));
}

#[gpui_kit::test]
fn older_word_files_still_show_the_text_notes_app_read(cx: &mut TestAppContext) {
    let library = Library::with(&[("Old.doc", b"an old Word file".to_vec()), ("Letter.odt", b"another kind".to_vec())]);
    let (cx, window, _) = window(cx, open(library.data(), false));
    for name in ["Old.doc", "Letter.odt"] {
        show(cx, &window, name);
        assert_eq!(word_view(cx, &window), None, "{name}");
        let text = window.read_with(cx, |w, cx| w.note_view().read(cx).body().read(cx).value().to_string());
        assert_eq!(text, "text saved before", "{name}");
    }
}

#[test]
fn the_menu_offers_the_copy_only_on_a_word_note_that_can_be_written_beside() {
    let word = MenuFacts { writable: true, word: true, file_path: Some("/notes/Guide.docx".into()), ..MenuFacts::default() };
    let ids = |facts: &MenuFacts| -> Vec<&str> { menu_groups(facts, notes_app::band::Os::Windows).into_iter().flatten().map(|item| item.id).collect() };
    assert_eq!(ids(&word), ["pinBtn", "duplicateBtn", "saveMarkdownBtn", "copyNameBtn", "copyPathBtn", "fileRevealBtn", "fileOpenBtn", "deleteBtn"]);
    for other in [MenuFacts { word: false, ..word.clone() }, MenuFacts { writable: false, ..word.clone() }, MenuFacts { trashed: true, ..word }] {
        assert!(!ids(&other).contains(&"saveMarkdownBtn"), "{other:?}");
    }
}

#[test]
fn the_toast_says_what_the_copy_left_out() {
    assert_eq!(saved_as_markdown_message(0, false), "Saved as a Markdown note");
    assert_eq!(saved_as_markdown_message(1, false), "Saved as a Markdown note. 1 picture could not be kept");
    assert_eq!(saved_as_markdown_message(3, true), "Saved as a Markdown note. 3 pictures could not be kept. Pictures over 25 MB stay on this computer and are not backed up.");
}

fn with_notes_folder() -> (Library, String) {
    let library = Library::with(&[]);
    let mut store = Store::new(library.data()).load();
    let home = library.file("Notes");
    store.add_home_vault(&home.to_string_lossy()).expect("the notes folder");
    let file = library.put("Guide.docx", &report("Trail guide"), 0);
    let id = store.link_file(&file.to_string_lossy(), LinkOpts::default()).expect("linked").id.clone();
    (library, id)
}

#[gpui_kit::test]
fn the_menu_saves_a_markdown_note_with_its_pictures_and_opens_it(cx: &mut TestAppContext) {
    let (library, id) = with_notes_folder();
    let (cx, window, _) = opened(cx, &library, &id);
    press(cx, "more-button");
    press(cx, "menu-item-saveMarkdownBtn");
    let copy = current(cx, &window).expect("the new note");
    assert_eq!((copy.title.as_str(), copy.body.clone()), ("Guide", format!("{MARKDOWN}![The ridge in October](attachments/Guide picture 1.png)\n")));
    assert_eq!(names_in(&library.file("Notes").join("attachments")), ["Guide picture 1.png"]);
    assert_eq!(std::fs::read(library.file("Notes").join("attachments").join("Guide picture 1.png")).expect("the picture"), sample_png(48, 20));
    assert_eq!(toast(cx, &window).as_deref(), Some("Saved as a Markdown note"));
    let editable = window.read_with(cx, |w, cx| w.note_view().read(cx).is_editable());
    assert!(editable, "the new note is an ordinary note");
}

#[gpui_kit::test]
fn the_palette_saves_the_file_as_it_is_now(cx: &mut TestAppContext) {
    let library = Library::with(&[("Lease.docx", docx("until May"))]);
    let (cx, window, _) = opened(cx, &library, "Lease.docx");
    library.put("Lease.docx", &docx("until June"), 60);
    window.update_in(cx, |w, window, cx| assert!(w.run_command("saveMarkdownBtn", window, cx)));
    window.update_in(cx, |w, window, cx| assert!(w.run_command("saveMarkdownBtn", window, cx), "a second press while the first runs"));
    cx.run_until_parked();
    let copy = current(cx, &window).expect("the new note");
    assert_eq!((copy.title.as_str(), copy.body.as_str(), copy.file_path.as_deref()), ("Lease", "until June\n", None));
    assert_eq!(copy.tags, ["trips"]);
    assert_eq!(notes(cx, &window), 3, "two presses make one note");
}

#[gpui_kit::test]
fn a_copy_that_is_ready_after_the_user_moved_on_does_not_take_them_back(cx: &mut TestAppContext) {
    let library = Library::with(&[("Lease.docx", docx("until May")), ("Quote.docx", docx("4,200"))]);
    let (cx, window, _) = opened(cx, &library, "Lease.docx");
    window.update_in(cx, |w, window, cx| {
        w.note_action("saveMarkdownBtn", "Lease.docx", window, cx);
        w.note_action("saveMarkdownBtn", "Quote.docx", window, cx);
        w.open_note("plain", false, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(current(cx, &window).map(|n| n.id.clone()).as_deref(), Some("plain"));
    let titles = window.read_with(cx, |w, _| w.library().store.library.notes.iter().map(|n| n.title.clone()).collect::<Vec<_>>());
    assert!(titles.contains(&"Lease".to_owned()) && titles.contains(&"Quote".to_owned()), "both are saved: {titles:?}");
    assert_eq!(toast(cx, &window).as_deref(), Some("Saved as a Markdown note"));
}

#[gpui_kit::test]
fn a_copy_that_cannot_be_written_leaves_nothing_and_says_why(cx: &mut TestAppContext) {
    let (library, id) = with_notes_folder();
    let faults = Arc::<Faults>::default();
    let (cx, window, _) = window(cx, library.on_faulty_disk(&faults));
    show(cx, &window, &id);
    let count = notes(cx, &window);
    for before_failure in 0..2 {
        *faults.new_files_before_failure.lock().expect("faults") = Some(before_failure);
        window.update_in(cx, |w, window, cx| w.note_action("saveMarkdownBtn", &id, window, cx));
        cx.run_until_parked();
        assert_eq!(toast(cx, &window).as_deref(), Some("Could not save as a Markdown note: EPERM: locked"));
        assert_eq!((names_in(&library.file("Notes")), notes(cx, &window)), (Vec::new(), count), "after {before_failure} files");
        assert_eq!(current(cx, &window).map(|n| n.id.clone()), Some(id.clone()), "the Word note stays open");
    }
}

#[gpui_kit::test]
fn a_damaged_file_cannot_be_saved_as_a_note(cx: &mut TestAppContext) {
    let library = Library::with(&[("Broken.docx", b"half a file".to_vec())]);
    let (cx, window, _) = opened(cx, &library, "Broken.docx");
    window.update_in(cx, |w, window, cx| w.run_command("saveMarkdownBtn", window, cx));
    cx.run_until_parked();
    assert_eq!(toast(cx, &window), Some(format!("Could not save as a Markdown note: {DAMAGED}")));
    assert_eq!(notes(cx, &window), 2);
}
