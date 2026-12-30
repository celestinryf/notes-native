use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{Entity, ExternalPaths, FileDropEvent, Modifiers, Pixels, PlatformInput, Point, TestAppContext, VisualTestContext, point, px, size};
use notes_app::band::Os;
use notes_app::commands::commands;
use notes_app::editor::{CANNOT_ATTACH_HERE, KEPT_WITHOUT_LINK, SAVE_PAUSE, SAVE_RETRY};
use notes_app::library::{OpenLibrary, open};
use notes_app::live::LiveNote;
use notes_app::note_menu::shown_in_folder;
use notes_app::rendered::LinkTarget;
use notes_app::window::{FileCall, NotesWindow};
use notes_core::attachments::{ATTACHMENTS_DIR, IS_A_FOLDER, MAX_DATA_URI_BYTES, NOT_AN_ATTACHMENT, TOO_LARGE_FOR_NOTE};
use notes_core::store::Store;
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;
#[path = "support/sample_png.rs"]
mod sample_png;

use libraries::{open_at, write};
use sample_png::{sample_png, write_sample_png};

const NOW: i64 = 1_797_724_800_000;

struct Place {
    dir: tempfile::TempDir,
}

impl Place {
    fn new(body: &str) -> Self {
        let place = Self { dir: tempfile::tempdir().expect("a scratch folder") };
        place.library(&[("n-plan", "Plan", body), ("n-other", "Other", "Other text")], json!({}));
        place
    }

    fn library(&self, notes: &[(&str, &str, &str)], settings: Value) {
        let mut notes: Vec<Value> = notes
            .iter()
            .map(|(id, title, body)| json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60_000, "updatedAt": NOW - 60_000 }))
            .collect();
        let script = self.dir.path().join("script.py");
        std::fs::write(&script, "print(1)\n").expect("the script");
        notes.push(json!({ "id": "n-script", "title": "script", "body": "print(1)\n", "tags": [], "folderId": null, "pinned": false, "filePath": script.to_string_lossy(), "fileKind": "text", "createdAt": NOW - 60_000, "updatedAt": NOW - 60_000 }));
        let page = self.file_note();
        std::fs::create_dir_all(page.parent().expect("a folder")).expect("the folder");
        std::fs::write(&page, "File text\n").expect("the note file");
        notes.push(json!({ "id": "n-file", "title": "Page", "body": "File text\n", "tags": [], "folderId": null, "pinned": false, "filePath": page.to_string_lossy(), "fileKind": "text", "createdAt": NOW - 60_000, "updatedAt": NOW - 60_000 }));
        write(&self.data(), &json!({ "schemaVersion": 2, "settings": settings, "folders": [], "vaults": [], "notes": notes }));
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn file_note(&self) -> PathBuf {
        self.dir.path().join("Pages").join("Page.md")
    }

    fn change_file_note(&self, text: &str) {
        std::fs::write(self.file_note(), text).expect("the note file changes");
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        std::fs::File::options().write(true).open(self.file_note()).expect("the note file").set_modified(later).expect("a later time");
    }

    fn attachments(&self) -> PathBuf {
        self.data().join(ATTACHMENTS_DIR)
    }

    fn outside(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join("Downloads").join(name);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
        std::fs::write(&path, bytes).expect("the file");
        path
    }

    fn kept(&self, name: &str, bytes: &[u8]) -> PathBuf {
        std::fs::create_dir_all(self.attachments()).expect("the attachment folder");
        let path = self.attachments().join(name);
        std::fs::write(&path, bytes).expect("the attached file");
        path
    }

    fn attached(&self) -> Vec<String> {
        let mut names: Vec<String> =
            std::fs::read_dir(self.attachments()).map(|d| d.filter_map(Result::ok).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        names.sort();
        names
    }

    fn writable(&self) -> OpenLibrary {
        let mut opened = open(self.data(), false);
        let store = std::mem::replace(&mut opened.store, Store::new(self.data()));
        opened.store = store.with_clock(Arc::new(|| NOW));
        opened
    }
}

struct Opened<'a> {
    cx: &'a mut VisualTestContext,
    window: Entity<NotesWindow>,
    files: Rc<RefCell<Vec<FileCall>>>,
}

fn opened<'a>(cx: &'a mut TestAppContext, library: OpenLibrary) -> Opened<'a> {
    cx.update(gpui_kit::init);
    let files = Rc::<RefCell<Vec<FileCall>>>::default();
    let seen = Rc::clone(&files);
    let (window, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(library, window, cx).with_file_calls(move |call, _| seen.borrow_mut().push(call)));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    Opened { cx, window, files }
}

impl Opened<'_> {
    fn show(&mut self, id: &str) {
        self.window.update_in(self.cx, |w, window, cx| w.open_note(id, false, window, cx));
        self.cx.run_until_parked();
        let view = self.window.read_with(self.cx, |w, _| w.note_view().clone());
        view.update_in(self.cx, |v, window, cx| v.focus_body(window, cx));
        self.cx.run_until_parked();
    }

    fn live(&mut self) -> Entity<LiveNote> {
        self.window.read_with(self.cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("a writable Markdown note opens rendered")
    }

    fn caret(&mut self, at: usize) {
        self.live().update(self.cx, |live, cx| live.set_selection(at..at, cx));
        self.cx.run_until_parked();
    }

    fn text(&mut self) -> String {
        self.window.read_with(self.cx, |w, cx| {
            let view = w.note_view().read(cx);
            view.live_note().map_or_else(|| view.source().read(cx).value().to_string(), |live| live.read(cx).text().to_owned())
        })
    }

    fn stored(&mut self, id: &str) -> String {
        self.cx.executor().advance_clock(SAVE_PAUSE);
        self.cx.run_until_parked();
        self.window.read_with(self.cx, |w, _| w.library().store.get(id).map(|n| n.body.clone())).expect("the note")
    }

    fn toast(&mut self) -> Option<String> {
        self.window.read_with(self.cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
    }

    fn attach_key(&mut self) {
        let key = self.cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd-shift-o" } else { "ctrl-shift-o" });
        self.cx.simulate_keystrokes(key);
        self.cx.run_until_parked();
    }

    fn choose(&mut self, files: Vec<PathBuf>) {
        assert!(self.cx.did_prompt_for_paths(), "the file picker opens");
        self.cx.simulate_path_prompt_response(move |options| {
            assert!(options.files && !options.directories && options.multiple);
            Some(files)
        });
        self.cx.run_until_parked();
    }

    fn drop_at(&mut self, at: Point<Pixels>, files: Vec<PathBuf>) {
        self.cx.simulate_event(FileDropEvent::Entered { position: at, paths: ExternalPaths(files.into()) });
        self.cx.simulate_event(FileDropEvent::Pending { position: at });
        self.cx.simulate_event(FileDropEvent::Submit { position: at });
        self.cx.run_until_parked();
    }

    fn follow(&mut self, href: &str) {
        self.window.update_in(self.cx, |w, window, cx| w.follow_link(LinkTarget::Href(href.to_owned()), window, cx));
        self.cx.run_until_parked();
    }

    fn offers_attaching(&mut self) -> bool {
        self.window.update_in(self.cx, |w, window, cx| commands(&w.facts(window, cx)).iter().any(|c| c.id == "attachBtn" && c.title == "Attach files…"))
    }
}

#[gpui_kit::test]
fn a_click_on_an_attachment_link_opens_a_document_and_shows_anything_else_in_its_folder(cx: &mut TestAppContext) {
    let place = Place::new("[📎 Plan 🎉.PDF](attachment://Plan%20%F0%9F%8E%89.PDF)");
    let pdf = place.kept("Plan 🎉.PDF", b"%PDF-1.7");
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    let live = o.live();
    let at = live.read_with(o.cx, |l, _| l.point_for("[📎 Pl".len())).expect("the link is drawn");
    let modifiers = o.cx.update(|_, cx| Modifiers::secondary_key(cx));
    o.cx.simulate_click(at, modifiers);
    o.cx.run_until_parked();
    assert_eq!(*o.files.borrow(), [FileCall::Open(pdf)]);
    assert_eq!(o.toast(), None);
    for name in ["setup.exe", "run.sh", "page.html", "Makefile", "macro.docm", "link.lnk"] {
        let file = place.kept(name, b"x");
        o.follow(&format!("attachment://{name}"));
        assert_eq!(o.files.borrow().last(), Some(&FileCall::Reveal(file)), "{name}");
        assert_eq!(o.toast(), Some(shown_in_folder(Os::CURRENT)), "{name}");
    }
}

#[gpui_kit::test]
fn a_link_to_a_missing_file_says_its_name_and_a_link_out_of_the_folder_opens_nothing(cx: &mut TestAppContext) {
    let place = Place::new("text");
    let mut o = opened(cx, place.writable());
    o.follow("attachment://Tax%20return.pdf");
    assert_eq!(o.toast().as_deref(), Some("Attachment not found: Tax return.pdf"));
    for href in ["attachment://../notes.json", "ATTACHMENT://..%2Fnotes.json", "attachment://CON.txt"] {
        o.follow(href);
        assert_eq!(o.toast().as_deref(), Some(NOT_AN_ATTACHMENT), "{href}");
    }
    assert!(o.files.borrow().is_empty());
}

#[gpui_kit::test]
fn a_read_only_library_opens_attached_files_and_attaches_none(cx: &mut TestAppContext) {
    let place = Place::new("[📎 a.pdf](attachment://a.pdf)");
    let pdf = place.kept("a.pdf", b"%PDF-1.7");
    let mut o = opened(cx, open_at(&place.data(), NOW));
    o.show("n-plan");
    o.follow("attachment://a.pdf");
    assert_eq!(*o.files.borrow(), [FileCall::Open(pdf)]);
    assert!(!o.offers_attaching());
    o.attach_key();
    assert_eq!(o.toast().as_deref(), Some(CANNOT_ATTACH_HERE));
    assert!(!o.cx.did_prompt_for_paths());
    let other = place.outside("b.pdf", b"%PDF-1.7");
    let body = o.cx.debug_bounds("note-body").expect("the note is drawn");
    o.drop_at(body.center(), vec![other]);
    assert_eq!(place.attached(), ["a.pdf"]);
}

#[gpui_kit::test]
fn the_shortcut_attaches_the_chosen_files_at_the_caret_in_one_undo_step(cx: &mut TestAppContext) {
    let place = Place::new("Before after");
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    assert!(o.offers_attaching());
    o.caret("Before".len());
    o.attach_key();
    let files = vec![place.outside("a.pdf", b"%PDF-1.7"), place.outside("Budget (final.xlsx", b"PK")];
    o.choose(files);
    let linked = "Before [📎 a.pdf](attachment://a.pdf) [📎 Budget (final.xlsx](<attachment://Budget%20(final.xlsx>)  after";
    assert_eq!(o.text(), linked);
    assert_eq!(o.toast().as_deref(), Some("Attached 2 files"));
    assert_eq!(place.attached(), ["Budget (final.xlsx", "a.pdf"]);
    assert_eq!(o.stored("n-plan"), linked);
    let undo = o.cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd-z" } else { "ctrl-z" });
    o.cx.simulate_keystrokes(undo);
    o.cx.run_until_parked();
    assert_eq!(o.text(), "Before after");
}

#[gpui_kit::test]
fn the_slash_menu_attaches_a_file_and_closing_the_picker_attaches_nothing(cx: &mut TestAppContext) {
    let place = Place::new("Plan\n\n");
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    o.caret(6);
    o.cx.simulate_input("/attach a");
    o.cx.run_until_parked();
    let shown = o.live().read_with(o.cx, |l, _| l.menu().map(|m| (m.items[0].title.to_string(), m.items[0].icon.to_string())));
    assert_eq!(shown, Some(("Attach files…".to_owned(), "icons/paperclip.svg".to_owned())));
    o.cx.simulate_keystrokes("enter");
    o.cx.run_until_parked();
    assert_eq!(o.text(), "Plan\n\n", "the typed query is gone");
    o.cx.simulate_path_prompt_response(|_| None);
    o.cx.run_until_parked();
    assert_eq!((o.text().as_str(), o.toast()), ("Plan\n\n", None));
    assert!(!place.attachments().exists());
    o.cx.simulate_input("/attach");
    o.cx.run_until_parked();
    o.cx.simulate_keystrokes("enter");
    o.cx.run_until_parked();
    o.choose(vec![place.outside("empty.txt", b"")]);
    assert_eq!(o.text(), "Plan\n\n[📎 empty.txt](attachment://empty.txt) ");
    assert_eq!(o.toast().as_deref(), Some("Attached empty.txt"));
}

#[gpui_kit::test]
fn files_that_cannot_be_copied_leave_no_link_and_are_named(cx: &mut TestAppContext) {
    let place = Place::new("Plan");
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    o.caret(4);
    let folder = place.outside("Photos/one.txt", b"x").parent().expect("the folder").to_path_buf();
    o.attach_key();
    o.choose(vec![folder.clone()]);
    assert_eq!(o.text(), "Plan");
    assert_eq!(o.toast(), Some(format!("Could not attach Photos: {IS_A_FOLDER}")));
    assert!(!place.attachments().exists());
    o.attach_key();
    o.choose(vec![place.outside("a.pdf", b"%PDF-1.7"), folder]);
    assert_eq!(o.text(), "Plan [📎 a.pdf](attachment://a.pdf) ");
    assert_eq!(o.toast(), Some(format!("Attached a.pdf. Could not attach Photos: {IS_A_FOLDER}")));
}

#[gpui_kit::test]
fn a_copy_that_cannot_be_written_leaves_the_note_and_the_folder_as_they_were(cx: &mut TestAppContext) {
    let place = Place::new("Plan");
    let mut o = opened(cx, place.writable());
    std::fs::write(place.attachments(), "a file where the folder should go").expect("a file");
    o.show("n-plan");
    o.attach_key();
    o.choose(vec![place.outside("a.pdf", b"%PDF-1.7")]);
    assert_eq!(o.text(), "Plan");
    assert!(o.toast().is_some_and(|t| t.starts_with("Could not attach a.pdf: ")), "{:?}", o.toast());
    assert_eq!(std::fs::read_to_string(place.attachments()).expect("the file"), "a file where the folder should go");
}

#[gpui_kit::test]
fn files_dropped_on_the_text_go_in_where_they_were_dropped_beside_dropped_pictures(cx: &mut TestAppContext) {
    let place = Place::new("First line\n\nSecond line");
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    o.caret(0);
    let end = o.live().read_with(o.cx, |l, _| l.point_for("First line\n\nSecond line".len())).expect("the end is drawn");
    let past_end = point(end.x + px(60.0), end.y);
    o.drop_at(past_end, vec![place.outside("notes.zip", b"PK")]);
    assert_eq!(o.text(), "First line\n\nSecond line [📎 notes.zip](attachment://notes.zip) ");
    let photo = place.dir.path().join("Downloads").join("dot.png");
    write_sample_png(&photo, 4, 4);
    let first_end = o.live().read_with(o.cx, |l, _| l.point_for("First line".len())).expect("the end of the first line is drawn");
    o.drop_at(point(first_end.x + px(60.0), first_end.y), vec![place.outside("b.pdf", b"%PDF-1.7"), photo]);
    let text = o.text();
    assert!(text.starts_with("First line\n![](data:image/png;base64,"), "{text}");
    assert!(text.ends_with(") [📎 b.pdf](attachment://b.pdf) \n\nSecond line [📎 notes.zip](attachment://notes.zip) "), "{text}");
    assert_eq!(place.attached(), ["b.pdf", "notes.zip"]);
}

#[gpui_kit::test]
fn a_file_dropped_on_a_link_goes_in_after_it(cx: &mut TestAppContext) {
    let place = Place::new("See [the plan](https://a.b) now");
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    o.caret(0);
    let on_link = o.live().read_with(o.cx, |l, _| l.point_for("See [the".len())).expect("the link is drawn");
    o.drop_at(on_link, vec![place.outside("a.pdf", b"%PDF-1.7")]);
    assert_eq!(o.text(), "See [the plan](https://a.b) [📎 a.pdf](attachment://a.pdf)  now");
}

#[gpui_kit::test]
fn the_source_view_takes_links_at_its_caret_and_a_code_file_takes_no_drop(cx: &mut TestAppContext) {
    let place = Place::new("");
    place.library(&[("n-plan", "Plan", "Plan")], json!({ "editorMode": "source" }));
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    let source = o.window.read_with(o.cx, |w, cx| w.note_view().read(cx).source().clone());
    source.update(o.cx, |source, cx| source.set_selected_range(4..4, cx));
    o.attach_key();
    o.choose(vec![place.outside("a.pdf", b"%PDF-1.7")]);
    assert_eq!(o.text(), "Plan [📎 a.pdf](attachment://a.pdf) ");
    assert_eq!(o.stored("n-plan"), "Plan [📎 a.pdf](attachment://a.pdf) ");
    o.show("n-script");
    let body = o.cx.debug_bounds("note-body").expect("the note is drawn");
    o.drop_at(body.center(), vec![place.outside("b.pdf", b"%PDF-1.7")]);
    assert_eq!(o.text(), "print(1)\n");
    assert_eq!(place.attached(), ["a.pdf"]);
}

#[gpui_kit::test]
fn a_just_opened_note_keeps_its_front_matter_and_its_heading(cx: &mut TestAppContext) {
    let body = "---\ntags: [x]\n---\n# Lease";
    let place = Place::new(body);
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    o.attach_key();
    o.choose(vec![place.outside("a.pdf", b"%PDF-1.7")]);
    assert_eq!(o.text(), "---\ntags: [x]\n---\n# [📎 a.pdf](attachment://a.pdf) Lease");
}

#[gpui_kit::test]
fn attaching_never_replaces_selected_text_whichever_way_it_was_selected(cx: &mut TestAppContext) {
    let place = Place::new("one two three");
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    let file = place.outside("a.pdf", b"%PDF-1.7");
    for selection in [4..7, std::ops::Range { start: 7, end: 4 }] {
        o.live().update(o.cx, |live, cx| live.set_selection(selection, cx));
        o.attach_key();
        o.choose(vec![file.clone()]);
        let text = o.text();
        assert!(text.starts_with("one two [📎 a") && text.ends_with("three"), "{text}");
    }
}

#[gpui_kit::test]
fn a_link_goes_where_the_file_was_dropped_when_the_person_moved_on_during_the_copy(cx: &mut TestAppContext) {
    let place = Place::new("First\n\nSecond");
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    let end = o.live().read_with(o.cx, |l, _| l.point_for("First".len())).expect("drawn");
    let file = place.outside("a.pdf", b"%PDF-1.7");
    let at = point(end.x + px(60.0), end.y);
    o.cx.simulate_event(FileDropEvent::Entered { position: at, paths: ExternalPaths(vec![file].into()) });
    let live = o.live();
    o.cx.update(|window, cx| {
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Submit { position: at }), cx);
        live.update(cx, |live, cx| {
            assert_eq!(live.text(), "First\n\nSecond", "the copy has not ended yet");
            let end = live.text().len();
            live.set_selection(end..end, cx);
            live.type_text(" line", cx);
            let end = live.text().len();
            live.set_selection(end - 4..end, cx);
        });
    });
    o.cx.run_until_parked();
    let want = "First [📎 a.pdf](attachment://a.pdf) \n\nSecond line";
    assert_eq!(o.text(), want);
    assert_eq!(o.live().read_with(o.cx, |l, _| l.selection()), want.len() - 4..want.len(), "the selection stays on the same word");
}

#[gpui_kit::test]
fn undo_takes_the_link_away_and_leaves_what_was_typed_before_it(cx: &mut TestAppContext) {
    let place = Place::new("");
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    o.cx.simulate_input("typed");
    o.attach_key();
    o.choose(vec![place.outside("a.pdf", b"%PDF-1.7")]);
    o.cx.simulate_input("more");
    o.cx.run_until_parked();
    let undo = o.cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd-z" } else { "ctrl-z" });
    let mut seen = Vec::new();
    for _ in 0..3 {
        seen.push(o.text());
        o.cx.simulate_keystrokes(undo);
        o.cx.run_until_parked();
    }
    assert_eq!(seen, ["typed [📎 a.pdf](attachment://a.pdf) more", "typed [📎 a.pdf](attachment://a.pdf) ", "typed"]);
}

#[gpui_kit::test]
fn a_refused_picture_does_not_move_the_other_dropped_files(cx: &mut TestAppContext) {
    let place = Place::new("First\n\nSecond");
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    let end = o.live().read_with(o.cx, |l, _| l.point_for("First".len())).expect("drawn");
    o.live().update(o.cx, |live, cx| live.set_selection(7..13, cx));
    let huge = place.outside("huge.png", &vec![0; MAX_DATA_URI_BYTES + 1]);
    o.drop_at(point(end.x + px(60.0), end.y), vec![huge, place.outside("b.pdf", b"%PDF-1.7")]);
    assert_eq!(o.text(), "First [📎 b.pdf](attachment://b.pdf) \n\nSecond");
    assert_eq!(o.toast().as_deref(), Some(TOO_LARGE_FOR_NOTE), "the refusal is not covered up");
}

#[gpui_kit::test]
fn a_file_dropped_on_a_code_block_is_linked_below_it(cx: &mut TestAppContext) {
    let place = Place::new("```\nlet x = 1;\n```\n\nAfter");
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    let end = o.text().len();
    o.caret(end);
    let code = o.live().read_with(o.cx, |l, _| l.point_for("```\nlet x".len())).expect("drawn");
    o.drop_at(code, vec![place.outside("a.pdf", b"%PDF-1.7")]);
    assert_eq!(o.text(), "```\nlet x = 1;\n```\n\n[📎 a.pdf](attachment://a.pdf)\n\nAfter");
}

#[gpui_kit::test]
fn a_note_file_that_changed_since_takes_the_link_and_keeps_the_change(cx: &mut TestAppContext) {
    let place = Place::new("Plan");
    let mut o = opened(cx, place.writable());
    o.show("n-file");
    o.attach_key();
    o.show("n-other");
    place.change_file_note("Changed outside");
    o.choose(vec![place.outside("a.pdf", b"%PDF-1.7")]);
    assert_eq!(std::fs::read_to_string(place.file_note()).expect("the note file"), "Changed outside\n\n[📎 a.pdf](attachment://a.pdf)\n");
    assert!(o.toast().is_some_and(|t| t.starts_with("Attached to ")), "{:?}", o.toast());
}

#[gpui_kit::test]
fn a_link_that_cannot_be_saved_yet_says_so_and_is_saved_by_the_retry(cx: &mut TestAppContext) {
    let place = Place::new("Plan");
    let mut o = opened(cx, place.writable());
    o.show("n-file");
    o.attach_key();
    o.show("n-other");
    let away = place.dir.path().join("away");
    std::fs::rename(place.file_note().parent().expect("a folder"), &away).expect("the folder is gone");
    o.choose(vec![place.outside("a.pdf", b"%PDF-1.7")]);
    assert!(o.toast().is_some_and(|t| t.starts_with("Could not save: ") && t.ends_with("Retrying.")), "{:?}", o.toast());
    std::fs::rename(&away, place.file_note().parent().expect("a folder")).expect("the folder is back");
    o.cx.executor().advance_clock(SAVE_RETRY);
    o.cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(place.file_note()).expect("the note file"), "File text\n\n[📎 a.pdf](attachment://a.pdf)\n");
}

#[gpui_kit::test]
fn a_title_that_could_not_be_saved_stays_when_a_link_joins_the_text(cx: &mut TestAppContext) {
    let place = Place::new("Plan");
    let mut o = opened(cx, place.writable());
    o.show("n-file");
    o.caret(0);
    o.cx.simulate_input("My ");
    let view = o.window.read_with(o.cx, |w, _| w.note_view().clone());
    view.update_in(o.cx, |v, window, cx| v.focus_title(window, cx));
    o.cx.simulate_input("New ");
    o.cx.run_until_parked();
    let typed = view.read_with(o.cx, |v, cx| v.title_now(cx));
    assert_ne!(typed, "Page");
    let folder = place.file_note().parent().expect("a folder").to_path_buf();
    let away = place.dir.path().join("away");
    std::fs::rename(&folder, &away).expect("the folder is gone");
    o.attach_key();
    o.show("n-other");
    let title = |o: &mut Opened| o.window.read_with(o.cx, |w, _| w.library().store.get("n-file").map(|n| n.title.clone()));
    assert_eq!(title(&mut o).as_deref(), Some("Page"), "the title waits with the text");
    o.choose(vec![place.outside("a.pdf", b"%PDF-1.7")]);
    std::fs::rename(&away, &folder).expect("the folder is back");
    o.cx.executor().advance_clock(SAVE_RETRY);
    o.cx.run_until_parked();
    assert_eq!(title(&mut o), Some(typed));
    assert_eq!(o.stored("n-file"), "My File text\n\n[📎 a.pdf](attachment://a.pdf)\n");
}

#[gpui_kit::test]
fn files_chosen_after_moving_to_another_note_are_linked_from_the_note_that_was_open(cx: &mut TestAppContext) {
    let place = Place::new("Plan\n\n\n");
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    o.attach_key();
    o.show("n-other");
    o.choose(vec![place.outside("a.pdf", b"%PDF-1.7")]);
    assert_eq!(o.text(), "Other text");
    assert_eq!(o.stored("n-plan"), "Plan\n\n[📎 a.pdf](attachment://a.pdf)\n");
    assert_eq!(o.toast().as_deref(), Some("Attached to \"Plan\", the note that was open when you chose the files."));
}

#[gpui_kit::test]
fn files_chosen_for_a_note_that_went_to_the_trash_are_kept_without_a_link(cx: &mut TestAppContext) {
    let place = Place::new("Plan");
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    o.attach_key();
    o.window.update_in(o.cx, |w, window, cx| w.trash_note("n-plan", window, cx));
    o.cx.run_until_parked();
    let folder = place.outside("Photos/one.txt", b"x").parent().expect("the folder").to_path_buf();
    o.choose(vec![place.outside("a.pdf", b"%PDF-1.7"), folder]);
    assert_eq!(o.stored("n-plan"), "Plan");
    assert_eq!(o.toast(), Some(format!("{KEPT_WITHOUT_LINK} Could not attach Photos: {IS_A_FOLDER}")));
    assert_eq!(place.attached(), ["a.pdf"]);
}

#[gpui_kit::test]
fn nothing_can_be_attached_without_an_editable_note(cx: &mut TestAppContext) {
    let place = Place::new("Plan");
    let mut o = opened(cx, place.writable());
    o.window.update_in(o.cx, |w, window, cx| w.new_tab(window, cx));
    o.cx.run_until_parked();
    assert!(!o.offers_attaching());
    o.attach_key();
    assert_eq!(o.toast().as_deref(), Some(CANNOT_ATTACH_HERE));
    assert!(!o.cx.did_prompt_for_paths());
}

fn drawn_picture(cx: &mut TestAppContext, body: &str, keep: impl FnOnce(&Place)) -> (Option<(Pixels, Pixels)>, bool) {
    let place = Place::new(body);
    keep(&place);
    let mut o = opened(cx, place.writable());
    o.show("n-plan");
    let end = o.text().len();
    o.caret(end);
    let picture = o.cx.debug_bounds("rendered-picture").map(|b| (b.size.width, b.size.height));
    (picture, o.cx.debug_bounds("rendered-missing-picture").is_some())
}

#[gpui_kit::test]
fn an_attached_picture_is_drawn(cx: &mut TestAppContext) {
    let drawn = drawn_picture(cx, "![](attachment://my%20x.png)\n\nend", |p| drop(p.kept("my x.png", &sample_png(120, 60))));
    assert_eq!(drawn, (Some((px(120.0), px(60.0))), false));
}

#[gpui_kit::test]
fn an_attached_picture_that_is_gone_reads_as_missing(cx: &mut TestAppContext) {
    assert_eq!(drawn_picture(cx, "![](attachment://gone.png)\n\nend", |_| {}), (None, true));
}

#[gpui_kit::test]
fn a_picture_address_that_leads_out_of_the_attachment_folder_draws_nothing(cx: &mut TestAppContext) {
    let keep = |p: &Place| write_sample_png(&p.data().join("secret.png"), 8, 8);
    assert_eq!(drawn_picture(cx, "![](attachment://../secret.png) ![](attachment://..%2Fsecret.png)\n\nend", keep), (None, false));
}
