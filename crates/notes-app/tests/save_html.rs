use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::commands::commands;
use notes_app::library::{OpenLibrary, open, open_read_only};
use notes_app::read_only::ReadOnlyDisk;
use notes_app::window::{NotesWindow, has_text_to_share, html_failed_message, saved_html_message, with_html_ending};
use notes_core::attachments::ATTACHMENTS_DIR;
use notes_core::disk::RealDisk;
use notes_core::store::{LinkOpts, NoteInput, Store};
use serde_json::json;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\npicture one";
const PNG_URL: &str = "data:image/png;base64,iVBORw0KGgpwaWN0dXJlIG9uZQ==";

struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::create_dir_all(dir.path().join("files")).expect("a folder for files");
        std::fs::create_dir_all(dir.path().join("out")).expect("a folder to save in");
        Self { dir }
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join("files").join(name)
    }

    fn out(&self, name: &str) -> PathBuf {
        self.dir.path().join("out").join(name)
    }

    fn saved(&self) -> Vec<String> {
        let mut names: Vec<String> =
            std::fs::read_dir(self.dir.path().join("out")).expect("the folder").map(|e| e.expect("an entry").file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    fn note(&self, title: &str, body: &str) -> String {
        let mut store = Store::new(self.data()).load();
        store.create(NoteInput { title: Some(title.into()), body: Some(body.into()), ..NoteInput::default() }).expect("a note").id.clone()
    }

    fn linked(&self, name: &str, bytes: &[u8]) -> String {
        std::fs::write(self.file(name), bytes).expect("the file");
        let mut store = Store::new(self.data()).load();
        store.link_file(&self.file(name).to_string_lossy(), LinkOpts::default()).expect("a linked note").id.clone()
    }

    fn change(&self, id: &str, field: &str, value: serde_json::Value) {
        let file = self.data().join("notes.json");
        let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("the library")).expect("json");
        for note in doc["notes"].as_array_mut().expect("notes") {
            if note["id"] == id {
                note[field] = value.clone();
            }
        }
        std::fs::write(&file, doc.to_string()).expect("write");
    }
}

fn window_on<'a>(cx: &'a mut TestAppContext, opened: OpenLibrary, id: &str) -> (&'a mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    let (window, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    (cx, window)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

fn run(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) {
    window.update_in(cx, |w, window, cx| w.run_command("share-html", window, cx));
    cx.run_until_parked();
}

fn choose(cx: &mut VisualTestContext, path: Option<PathBuf>) {
    cx.simulate_new_path_selection(move |_| path);
    cx.run_until_parked();
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

fn offered(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> bool {
    window.update_in(cx, |w, window, cx| commands(&w.facts(window, cx)).iter().any(|c| c.id == "share-html"))
}

#[gpui_kit::test]
fn the_menu_row_asks_where_and_saves_the_note_with_its_pictures(cx: &mut TestAppContext) {
    let f = Fixture::new();
    std::fs::write(f.file("one.png"), PNG).expect("a picture");
    let id = f.linked("Trip.md", b"The bay\n\n![one](one.png)");
    let (cx, window) = window_on(cx, open(f.data(), false), &id);
    click(cx, "more-button");
    click(cx, "menu-item-share-html");
    assert!(cx.did_prompt_for_new_path(), "the save dialog opens");
    let to = f.out("Trip.html");
    choose(cx, Some(to.clone()));
    let page = std::fs::read_to_string(&to).expect("the page");
    assert!(page.starts_with("<!doctype html>") && page.contains("<p>The bay</p>") && page.contains(PNG_URL), "{page}");
    assert_eq!(f.saved(), ["Trip.html"]);
    assert_eq!(toast(cx, &window), Some(format!("Saved HTML to {}", to.display())));
}

#[gpui_kit::test]
fn a_picture_attached_to_the_note_is_in_the_page(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let id = f.note("Plan", "![](attachment://one.png)");
    std::fs::create_dir_all(f.data().join(ATTACHMENTS_DIR)).expect("the attachment folder");
    std::fs::write(f.data().join(ATTACHMENTS_DIR).join("one.png"), PNG).expect("a picture");
    let (cx, window) = window_on(cx, open(f.data(), false), &id);
    run(cx, &window);
    let to = f.out("Plan.html");
    choose(cx, Some(to.clone()));
    assert!(std::fs::read_to_string(&to).expect("the page").contains(PNG_URL));
    assert_eq!(toast(cx, &window), Some(format!("Saved HTML to {}", to.display())));
}

#[gpui_kit::test]
fn a_closed_dialog_saves_nothing_and_says_nothing(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let id = f.note("Plan", "Four beds.");
    let (cx, window) = window_on(cx, open(f.data(), false), &id);
    run(cx, &window);
    choose(cx, None);
    assert!(f.saved().is_empty());
    assert_eq!(toast(cx, &window), None);
}

#[gpui_kit::test]
fn text_typed_a_moment_ago_is_in_the_page(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let id = f.note("Plan", "Four beds.");
    let (cx, window) = window_on(cx, open(f.data(), false), &id);
    click(cx, "note-body");
    cx.simulate_input("Quickly: ");
    assert!(window.read_with(cx, |w, cx| w.note_view().read(cx).has_unsaved()), "the typing is not saved yet");
    run(cx, &window);
    choose(cx, Some(f.out("Plan.html")));
    let page = std::fs::read_to_string(f.out("Plan.html")).expect("the page");
    assert!(page.contains("Four beds.Quickly:"), "{page}");
}

#[gpui_kit::test]
fn typing_that_could_not_be_saved_is_in_the_page_of_an_open_note_and_of_one_left_since(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let id = f.note("Plan", "Four beds.");
    let other = f.note("Groceries", "Milk.");
    let mut opened = open(f.data(), false);
    opened.store = std::mem::replace(&mut opened.store, Store::new(f.data())).with_disk(Arc::new(ReadOnlyDisk::default()));
    let (cx, window) = window_on(cx, opened, &id);
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    live.update(cx, |live, cx| live.type_text(" More.", cx));
    window.update_in(cx, |w, window, cx| w.note_view().clone().update(cx, |view, cx| view.focus_title(window, cx)));
    cx.simulate_input("Garden ");
    cx.run_until_parked();
    run(cx, &window);
    choose(cx, Some(f.out("Open.html")));
    window.update_in(cx, |w, window, cx| w.open_note(&other, false, window, cx));
    cx.run_until_parked();
    assert_eq!(window.read_with(cx, |w, _| w.library().store.get(&id).map(|n| n.body.clone())), Some("Four beds.".to_owned()), "the library never got the typing");
    let typed = window.read_with(cx, |w, cx| w.note_view().read(cx).shown_title(&id, cx)).expect("the note is there");
    assert!(typed.contains("Garden"), "{typed}");
    window.update_in(cx, |w, window, cx| w.note_action("share-html", &id, window, cx));
    cx.run_until_parked();
    choose(cx, Some(f.out("Left.html")));
    for name in ["Open.html", "Left.html"] {
        let page = std::fs::read_to_string(f.out(name)).expect("the page");
        assert!(page.contains("More.Four beds."), "{name}: {page}");
        assert!(page.contains(&format!("<title>{typed}</title>")) && page.contains(&format!("<h1>{typed}</h1>")), "{name}: {page}");
    }
}

#[gpui_kit::test]
fn a_missing_picture_is_named_in_the_toast(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let id = f.linked("Trip.md", b"![gone](gone.png) ![web](https://example.com/a.png)");
    let (cx, window) = window_on(cx, open(f.data(), false), &id);
    run(cx, &window);
    choose(cx, Some(f.out("Trip.html")));
    assert_eq!(toast(cx, &window), Some(format!("Saved HTML to {}. 1 picture could not be read and is missing in it: gone.png", f.out("Trip.html").display())));
}

#[gpui_kit::test]
fn a_page_that_cannot_be_written_says_so_and_leaves_nothing(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let id = f.note("Plan", "Four beds.");
    let (cx, window) = window_on(cx, open(f.data(), false), &id);
    run(cx, &window);
    choose(cx, Some(f.out("no/such/folder/Plan.html")));
    let message = toast(cx, &window).expect("a message");
    assert!(message.starts_with("Could not save HTML: "), "{message}");
    assert!(f.saved().is_empty());
}

#[gpui_kit::test]
fn a_read_only_library_can_still_save_a_page(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let id = f.note("Plan", "Four beds.");
    let (cx, window) = window_on(cx, open_read_only(f.data()), &id);
    assert!(offered(cx, &window));
    run(cx, &window);
    choose(cx, Some(f.out("Plan.html")));
    assert_eq!(f.saved(), ["Plan.html"]);
}

#[gpui_kit::test]
fn a_locked_note_a_note_in_the_trash_and_a_picture_have_no_text_to_save(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let locked = f.note("Secret", "");
    let gone = f.note("Old", "Gone.");
    let picture = f.linked("photo.png", PNG);
    f.change(&locked, "lock", json!({ "salt": "s", "iv": "i", "tag": "t", "ct": "c" }));
    f.change(&gone, "trashedAt", json!(5));
    let (cx, window) = window_on(cx, open(f.data(), false), &locked);
    for id in [&locked, &gone, &picture] {
        window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
        cx.run_until_parked();
        assert_eq!(window.read_with(cx, |w, _| w.library().store.get(id).map(|n| has_text_to_share(n))), Some(false), "{id}");
        assert!(!offered(cx, &window));
        window.update_in(cx, |w, window, cx| w.note_action("share-html", id, window, cx));
        cx.run_until_parked();
        assert!(!cx.did_prompt_for_new_path());
    }
}

#[test]
fn the_toast_names_three_pictures_and_counts_the_rest() {
    let names = |n: usize| (1..=n).map(|i| format!("{i}.png")).collect::<Vec<_>>();
    let to = Path::new("Trip.html");
    assert_eq!(saved_html_message(to, &[]), "Saved HTML to Trip.html");
    assert_eq!(saved_html_message(to, &names(1)), "Saved HTML to Trip.html. 1 picture could not be read and is missing in it: 1.png");
    assert_eq!(saved_html_message(to, &names(3)), "Saved HTML to Trip.html. 3 pictures could not be read and are missing in it: 1.png, 2.png, 3.png");
    assert_eq!(saved_html_message(to, &names(5)), "Saved HTML to Trip.html. 5 pictures could not be read and are missing in it: 1.png, 2.png, 3.png and 2 more");
    assert_eq!(html_failed_message("disk full"), "Could not save HTML: disk full");
}

#[test]
fn a_name_typed_without_html_gets_it_unless_that_file_is_there_already() {
    let f = Fixture::new();
    for (typed, saved) in [("Plan.html", "Plan.html"), ("Plan.HTM", "Plan.HTM"), ("Plan", "Plan.html"), ("Plan v1.2", "Plan v1.2.html")] {
        assert_eq!(with_html_ending(f.out(typed), &RealDisk), f.out(saved), "{typed}");
    }
    std::fs::write(f.out("Taken.html"), "someone else's page").expect("a file");
    assert_eq!(with_html_ending(f.out("Taken"), &RealDisk), f.out("Taken"), "the dialog never asked about replacing Taken.html");
}
