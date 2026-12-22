use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::editor::{LINK_HINT, NoteView, SAVE_PAUSE};
use notes_app::library::{LIBRARY_FILE, OpenLibrary, open};
use notes_app::live::{LiveNote, NO_LINK_AT_CARET};
use notes_app::pictures::decode;
use notes_app::rendered::LinkTarget;
use notes_app::toast::{AFTER_HOVER, LONGEST, SHORTEST, duration_for};
use notes_app::window::{CREATE_NOTE, NOTE_GONE, NotesWindow};
use notes_core::store::Store;
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;
#[path = "support/sample_png.rs"]
mod sample_png;

use libraries::{open_at, write};
use sample_png::{sample_png, write_sample_png};

const NOW: i64 = 1_797_724_800_000;
const MINUTE: i64 = 60_000;

fn note(id: &str, title: &str, body: &str) -> Value {
    json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60 * MINUTE, "updatedAt": NOW - 5 * MINUTE })
}

struct Vault {
    dir: tempfile::TempDir,
}

impl Vault {
    fn root(&self) -> std::path::PathBuf {
        self.dir.path().join("Garden vault")
    }

    fn file(&self, id: &str, rel: &str, body: &str) -> Value {
        let path = self.root().join(rel);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
        std::fs::write(&path, body).expect("the note file");
        let title = Path::new(rel).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": "f-vault", "pinned": false, "vaultId": "v-garden", "filePath": path.to_string_lossy(), "fileKind": "text", "createdAt": NOW - 60 * MINUTE, "updatedAt": NOW - 5 * MINUTE })
    }

    fn library(&self, notes: Vec<Value>) -> Value {
        json!({
            "schemaVersion": 2,
            "settings": {},
            "folders": [{ "id": "f-vault", "name": "Garden vault", "parentId": null, "vaultId": "v-garden", "dirPath": self.root().to_string_lossy(), "createdAt": NOW - 60 * MINUTE }],
            "vaults": [{ "id": "v-garden", "name": "Garden vault", "path": self.root().to_string_lossy(), "remote": "", "autoSync": false, "syncMinutes": 5, "createdAt": NOW - 60 * MINUTE }],
            "notes": notes
        })
    }
}

fn vault() -> Vault {
    Vault { dir: tempfile::tempdir().expect("a scratch folder") }
}

fn writable(dir: &Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view)
}

fn show(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> Entity<NoteView> {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    view.update_in(cx, |v, window, cx| v.focus_body(window, cx));
    cx.run_until_parked();
    cx.run_until_parked();
    view
}

fn live(cx: &mut VisualTestContext, view: &Entity<NoteView>) -> Entity<LiveNote> {
    view.read_with(cx, |v, _| v.live_note().cloned()).expect("the note is editable in the rendered view")
}

fn put_caret(cx: &mut VisualTestContext, live: &Entity<LiveNote>, at: usize) {
    live.update(cx, |live, cx| live.set_selection(at..at, cx));
    cx.run_until_parked();
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<(String, Option<String>)> {
    window.read_with(cx, |w, cx| {
        let toast = w.toast().read(cx);
        toast.message().map(|m| (m.to_owned(), toast.action_label().map(str::to_owned)))
    })
}

fn current(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.note_view().read(cx).note().map(|n| n.id.clone()))
}

fn alt_enter(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("alt-enter");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_vault_embed_draws_at_its_natural_size_and_a_missing_one_reads_as_an_unresolved_link(cx: &mut TestAppContext) {
    let v = vault();
    write_sample_png(&v.root().join("attachments/ridge.png"), 480, 300);
    let body = "The ridge:\n\n![[ridge.png]]\n\nStill to scan: ![[summit.png]]\n";
    write(v.dir.path(), &v.library(vec![v.file("n-trail", "Trail photos.md", body)]));
    let (cx, window) = window_on(cx, writable(v.dir.path()));
    let view = show(cx, &window, "n-trail");
    let picture = cx.debug_bounds("rendered-picture").expect("ridge.png is drawn");
    assert_eq!((picture.size.width, picture.size.height), (px(480.0), px(300.0)));
    assert!(cx.debug_bounds("rendered-missing-picture").is_some(), "summit.png reads as an unresolved link");
    assert_eq!(view.read_with(cx, |v, _| v.pictures().loaded()), 1);
    window.update_in(cx, |w, window, cx| w.new_tab(window, cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.pictures().loaded()), 0, "leaving the note drops its pictures");
}

#[gpui_kit::test]
fn a_width_alias_sets_the_drawn_width_and_keeps_the_shape(cx: &mut TestAppContext) {
    let v = vault();
    write_sample_png(&v.root().join("attachments/ridge.png"), 480, 300);
    write(v.dir.path(), &v.library(vec![v.file("n-trail", "Trail photos.md", "Small: ![[ridge.png|200]] inline.\n")]));
    let (cx, window) = window_on(cx, writable(v.dir.path()));
    show(cx, &window, "n-trail");
    let picture = cx.debug_bounds("rendered-picture").expect("the embed is drawn");
    assert_eq!((picture.size.width, picture.size.height), (px(200.0), px(125.0)));
}

#[gpui_kit::test]
fn a_markdown_picture_beside_the_note_file_is_drawn_in_a_read_only_library(cx: &mut TestAppContext) {
    let v = vault();
    write_sample_png(&v.root().join("my trip/ridge photo.png"), 120, 60);
    write(v.dir.path(), &v.library(vec![v.file("n1", "Pictures.md", "![the ridge](my%20trip/ridge%20photo.png)\n")]));
    let (cx, window) = window_on(cx, open_at(v.dir.path(), NOW));
    show(cx, &window, "n1");
    let picture = cx.debug_bounds("rendered-picture").expect("the picture is drawn");
    assert_eq!((picture.size.width, picture.size.height), (px(120.0), px(60.0)));
}

#[gpui_kit::test]
fn a_file_that_is_no_picture_shows_its_alt_text(cx: &mut TestAppContext) {
    let v = vault();
    std::fs::create_dir_all(v.root()).expect("the vault folder");
    std::fs::write(v.root().join("notes.txt"), "not a picture").expect("the file");
    write(v.dir.path(), &v.library(vec![v.file("n1", "Pictures.md", "Broken: ![shown instead](notes.txt)\n")]));
    let (cx, window) = window_on(cx, open_at(v.dir.path(), NOW));
    let view = show(cx, &window, "n1");
    assert!(cx.debug_bounds("rendered-picture").is_none());
    assert_eq!(view.read_with(cx, |v, _| v.pictures().loaded()), 0);
    assert!(cx.debug_bounds("rendered-missing-picture").is_none(), "a Markdown picture is not an embed");
}

#[test]
fn only_picture_bytes_decode_and_wide_ones_are_scaled_to_the_drawn_width() {
    assert!(decode(b"not a picture", 1600).is_none());
    let decoded = decode(&sample_png(480, 300), 200).expect("a picture");
    assert_eq!((decoded.width, decoded.height), (480, 300), "the natural size is kept for layout");
    assert_eq!(decoded.image.dimensions(), (200, 125), "the pixels are scaled down to what is drawn");
}

#[gpui_kit::test]
fn a_click_on_a_task_box_toggles_one_byte_and_saves(cx: &mut TestAppContext) {
    let v = vault();
    write(v.dir.path(), &v.library(vec![note("n1", "One", "Before.\n\n- [ ] one\n")]));
    let (cx, window) = window_on(cx, writable(v.dir.path()));
    let view = show(cx, &window, "n1");
    let live = live(cx, &view);
    put_caret(cx, &live, 0);
    let task_box = cx.debug_bounds("rendered-task-box").expect("the box is drawn");
    cx.simulate_click(task_box.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(live.read_with(cx, |l, _| l.text().to_owned()), "Before.\n\n- [x] one\n");
    cx.executor().advance_clock(SAVE_PAUSE);
    cx.run_until_parked();
    let stored = window.read_with(cx, |w, _| w.library().store.get("n1").map(|n| n.body.clone()));
    assert_eq!(stored.as_deref(), Some("Before.\n\n- [x] one\n"));
    put_caret(cx, &live, 0);
    let task_box = cx.debug_bounds("rendered-task-box").expect("the box is drawn");
    cx.simulate_click(task_box.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(live.read_with(cx, |l, _| l.text().to_owned()), "Before.\n\n- [ ] one\n");
}

#[gpui_kit::test]
fn a_click_on_a_task_box_in_a_read_only_library_does_nothing(cx: &mut TestAppContext) {
    let v = vault();
    write(v.dir.path(), &v.library(vec![note("n1", "One", "- [ ] one\n")]));
    let before = std::fs::read(v.dir.path().join(LIBRARY_FILE)).expect("the library file");
    let (cx, window) = window_on(cx, open_at(v.dir.path(), NOW));
    show(cx, &window, "n1");
    assert!(cx.debug_bounds("rendered-task-box").is_none(), "no clickable box");
    let open_box = cx.debug_bounds("rendered-task-open").expect("the box is drawn");
    cx.simulate_click(open_box.center(), Modifiers::default());
    cx.executor().advance_clock(SAVE_PAUSE * 2);
    cx.run_until_parked();
    assert!(cx.debug_bounds("rendered-task-open").is_some());
    assert_eq!(std::fs::read(v.dir.path().join(LIBRARY_FILE)).expect("the library file"), before);
}

#[gpui_kit::test]
fn alt_enter_on_a_note_link_opens_the_note_and_a_link_to_a_deleted_note_says_so(cx: &mut TestAppContext) {
    let v = vault();
    let id_two = "0b8e7c2a-1111-4c3d-9e1f-222233334444";
    let body = format!("Go [two](note://{id_two}) or [gone](note://0b8e7c2a-9999-4c3d-9e1f-222233334444) now.");
    write(v.dir.path(), &v.library(vec![note("n1", "One", &body), note(id_two, "Two", "second")]));
    let (cx, window) = window_on(cx, writable(v.dir.path()));
    let view = show(cx, &window, "n1");
    let live = live(cx, &view);
    put_caret(cx, &live, body.find("two").expect("the link") + 1);
    assert_eq!(view.read_with(cx, |v, cx| v.hint(cx)).as_deref(), Some(if cfg!(target_os = "macos") { "Option+Enter opens the link" } else { LINK_HINT }));
    assert!(cx.debug_bounds("status-hint").is_some());
    put_caret(cx, &live, body.find("gone").expect("the link") + 1);
    alt_enter(cx);
    assert_eq!(toast(cx, &window), Some((NOTE_GONE.to_owned(), None)));
    put_caret(cx, &live, 0);
    alt_enter(cx);
    assert_eq!(toast(cx, &window), Some((NO_LINK_AT_CARET.to_owned(), None)));
    put_caret(cx, &live, body.find("two").expect("the link") + 1);
    alt_enter(cx);
    assert_eq!(current(cx, &window).as_deref(), Some(id_two));
}

#[gpui_kit::test]
fn ctrl_click_on_a_wikilink_opens_its_note(cx: &mut TestAppContext) {
    let v = vault();
    let body = "See [[Garden ideas]] soon.";
    let notes = vec![v.file("n-home", "Garden home.md", body), v.file("n-ideas", "Garden ideas.md", "# Garden ideas\n")];
    write(v.dir.path(), &v.library(notes));
    let (cx, window) = window_on(cx, writable(v.dir.path()));
    let view = show(cx, &window, "n-home");
    let live = live(cx, &view);
    let at = live.read_with(cx, |l, _| l.point_for(body.find("Garden").expect("the link") + 3)).expect("the link is drawn");
    let modifiers = cx.update(|_, cx| Modifiers::secondary_key(cx));
    cx.simulate_click(at, modifiers);
    cx.run_until_parked();
    assert_eq!(current(cx, &window).as_deref(), Some("n-ideas"));
}

#[gpui_kit::test]
fn an_unresolved_wikilink_offers_to_create_the_note_in_the_same_folder(cx: &mut TestAppContext) {
    let v = vault();
    let body = "The [[Compost]] note and [[sub/Deep]] are still to write.";
    write(v.dir.path(), &v.library(vec![v.file("n-home", "Garden home.md", body)]));
    let (cx, window) = window_on(cx, writable(v.dir.path()));
    let view = show(cx, &window, "n-home");
    let live = live(cx, &view);
    put_caret(cx, &live, body.find("sub/Deep").expect("the link") + 2);
    alt_enter(cx);
    assert_eq!(toast(cx, &window), Some(("No note named \"sub/Deep\" in this vault.".to_owned(), None)), "a path is not offered");
    put_caret(cx, &live, body.find("Compost").expect("the link") + 2);
    alt_enter(cx);
    assert_eq!(toast(cx, &window), Some(("No note named \"Compost\" in this vault.".to_owned(), Some(CREATE_NOTE.to_owned()))));
    let action = cx.debug_bounds("toast-action").expect("the Create note button");
    cx.simulate_click(action.center(), Modifiers::default());
    cx.run_until_parked();
    let created = current(cx, &window).expect("a note is open");
    let note = window.read_with(cx, |w, _| w.library().store.get(&created).map(|n| (**n).clone())).expect("the new note");
    assert_eq!((note.title.as_str(), note.folder_id.as_deref()), ("Compost", Some("f-vault")));
    assert!(note.file_path.as_deref().is_some_and(|p| p.ends_with("Compost.md")), "{:?}", note.file_path);
    assert_eq!(toast(cx, &window), None);
}

#[gpui_kit::test]
fn a_read_only_library_does_not_offer_to_create_a_missing_note(cx: &mut TestAppContext) {
    let v = vault();
    let body = "The [[Compost]] note is still to write.";
    write(v.dir.path(), &v.library(vec![v.file("n-home", "Garden home.md", body)]));
    let (cx, window) = window_on(cx, open_at(v.dir.path(), NOW));
    show(cx, &window, "n-home");
    window.update_in(cx, |w, window, cx| w.follow_link(LinkTarget::Wiki("Compost".to_owned()), window, cx));
    cx.run_until_parked();
    assert_eq!(toast(cx, &window), Some(("No note named \"Compost\" in this vault.".to_owned(), None)));
}

#[gpui_kit::test]
fn the_toast_stays_by_its_word_count_and_waits_while_hovered(cx: &mut TestAppContext) {
    assert_eq!(duration_for("Short one.", false), SHORTEST);
    assert_eq!(duration_for(&"word ".repeat(20), false), Duration::from_millis(5000));
    assert_eq!(duration_for(&"word ".repeat(40), false), LONGEST);
    assert_eq!(duration_for("Short one.", true), LONGEST, "a toast with a button stays longest");
    let v = vault();
    write(v.dir.path(), &v.library(vec![note("n1", "One", "text")]));
    let (cx, window) = window_on(cx, writable(v.dir.path()));
    window.update(cx, |w, cx| w.show_toast("Short one.", None, cx));
    cx.run_until_parked();
    cx.executor().advance_clock(SHORTEST - Duration::from_millis(1));
    cx.run_until_parked();
    assert!(toast(cx, &window).is_some());
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert!(toast(cx, &window).is_none());
    window.update(cx, |w, cx| w.show_toast("Short one.", None, cx));
    cx.run_until_parked();
    let toast_entity = window.read_with(cx, |w, _| w.toast().clone());
    toast_entity.update(cx, |t, cx| t.hover(true, cx));
    cx.executor().advance_clock(LONGEST * 2);
    cx.run_until_parked();
    assert!(toast(cx, &window).is_some(), "hovering keeps it");
    toast_entity.update(cx, |t, cx| t.hover(false, cx));
    cx.executor().advance_clock(AFTER_HOVER - Duration::from_millis(1));
    cx.run_until_parked();
    assert!(toast(cx, &window).is_some());
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert!(toast(cx, &window).is_none());
}
