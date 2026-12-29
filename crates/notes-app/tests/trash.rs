use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{
    Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext, VisualTestContext, point, px, size,
};
use notes_app::band::Os;
use notes_app::commands::{self, Facts};
use notes_app::library::{OpenLibrary, open, open_read_only};
use notes_app::note_menu::{DELETE_FOREVER, DELETED, EMPTY_TRASH, NO_UNDO, QUESTION_TITLE_LIMIT, RESTORED, TRASH_EMPTIED, destroy_question, emptied_message, empty_question};
use notes_app::sidebar::View;
use notes_app::window::NotesWindow;
use notes_core::model::Note;
use notes_core::recycle_bin::{Bin, Recycled};
use notes_core::store::{LinkOpts, NoteInput, Store};
use proptest::prelude::*;
use proptest::strategy::ValueTree as _;
use proptest::test_runner::{Config, RngSeed, TestRunner};

#[path = "../../notes-core/tests/support/faulty_disk.rs"]
mod faulty_disk;

use faulty_disk::{Faults, FaultyDisk};

type Way = fn(&mut VisualTestContext);

const NOW: i64 = 1_797_724_800_000;
const PRIMARY: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

struct KeepBin;

impl Bin for KeepBin {
    fn recycle(&self, _: &str) -> Recycled {
        Recycled::Kept
    }

    fn name(&self) -> &'static str {
        "Recycle Bin"
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    faults: Arc<Faults>,
}

impl Fixture {
    fn library() -> Self {
        Self { dir: tempfile::tempdir().expect("a temp dir"), faults: Arc::default() }
    }

    fn home() -> Self {
        let f = Self::library();
        f.with(|store| store.add_home_vault(&f.notes().to_string_lossy()).map(|_| ()).expect("a home folder"));
        f
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn notes(&self) -> PathBuf {
        self.dir.path().join("Notes")
    }

    fn trash_folder(&self) -> PathBuf {
        self.notes().join(".trash")
    }

    fn with<T>(&self, change: impl FnOnce(&mut Store) -> T) -> T {
        change(&mut Store::new(self.data()).load().with_clock(Arc::new(|| NOW)).with_bin(Arc::new(KeepBin)))
    }

    fn note(&self, title: &str) -> String {
        self.with(|store| add(store, title))
    }

    fn trashed(&self, title: &str) -> String {
        self.with(|store| {
            let id = add(store, title);
            store.trash(&id).expect("trashed");
            id
        })
    }

    fn open(&self) -> OpenLibrary {
        let mut opened = open(self.data(), false);
        let store = std::mem::replace(&mut opened.store, Store::new(self.data()));
        opened.store = store.with_clock(Arc::new(|| NOW)).with_bin(Arc::new(KeepBin)).with_disk(Arc::new(FaultyDisk(self.faults.clone())));
        opened
    }

    fn saved(&self) -> Vec<Arc<Note>> {
        Store::new(self.data()).load().library.notes.clone()
    }

    fn refuse_moves(&self, part: Option<&'static str>) {
        *self.faults.refused_moves.lock().expect("faults") = part;
    }
}

fn add(store: &mut Store, title: &str) -> String {
    store.create(NoteInput { title: Some(title.into()), body: Some(format!("{title} text.")), ..NoteInput::default() }).expect("a note").id.clone()
}

type Win = Entity<NotesWindow>;

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Win) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx).for_os(Os::Windows));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view)
}

fn on_trash(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Win) {
    let (cx, window) = window_on(cx, opened);
    window.update(cx, |w, cx| w.sidebar().update(cx, |sidebar, cx| sidebar.set_view(View::Trash, cx)));
    cx.run_until_parked();
    (cx, window)
}

fn open_note(cx: &mut VisualTestContext, window: &Win, id: &str, new_tab: bool) {
    window.update_in(cx, |w, window, cx| w.open_note(id, new_tab, window, cx));
    cx.run_until_parked();
}

fn filter(cx: &mut VisualTestContext, window: &Win, text: &str) {
    let list = window.read_with(cx, |w, _| w.note_list().clone());
    let field = list.read_with(cx, |list, _| list.filter().clone());
    field.update_in(cx, |field, window, cx| field.set_value(text.to_owned(), window, cx));
    list.update(cx, |list, cx| list.apply_query(cx));
    cx.run_until_parked();
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

fn click_as(cx: &mut VisualTestContext, position: Point<Pixels>, click_count: usize) {
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position, modifiers: Modifiers::none(), click_count, first_mouse: false });
    cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position, modifiers: Modifiers::none(), click_count });
    cx.run_until_parked();
}

fn real_window(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Win) {
    cx.update(gpui_kit::init);
    let opening = cx.update(|cx| notes_app::window::open(opened, notes_app::window::window_options(cx), cx));
    cx.run_until_parked();
    let (handle, window) = cx.foreground_executor().block_test(opening).expect("the window opens");
    let cx = VisualTestContext::from_window(handle, cx).into_mut();
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    (cx, window)
}

fn palette_opens(cx: &mut VisualTestContext, window: &Win) -> bool {
    press(cx, "primary-p");
    let open = window.read_with(cx, |w, cx| w.palette().read(cx).is_open());
    press(cx, "primary-p");
    open
}

fn run_from_palette(cx: &mut VisualTestContext, window: &Win, query: &str) {
    press(cx, "primary-p");
    let palette = window.read_with(cx, |w, _| w.palette().clone());
    palette.update_in(cx, |palette, window, cx| palette.set_query(query, window, cx));
    cx.run_until_parked();
    press(cx, "enter");
}

fn press(cx: &mut VisualTestContext, key: &str) {
    let keystroke = Keystroke::parse(leak(key.replace("primary", PRIMARY))).expect("a keystroke");
    cx.simulate_event(KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false });
    cx.simulate_event(KeyUpEvent { keystroke });
    cx.run_until_parked();
}

fn toast(cx: &mut VisualTestContext, window: &Win) -> Option<String> {
    window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

fn note(cx: &mut VisualTestContext, window: &Win, id: &str) -> Option<Arc<Note>> {
    window.read_with(cx, |w, _| w.library().store.get(id).cloned())
}

fn is_trashed(cx: &mut VisualTestContext, window: &Win, id: &str) -> bool {
    note(cx, window, id).is_some_and(|n| n.is_trashed())
}

fn tabs(cx: &mut VisualTestContext, window: &Win) -> Vec<Option<String>> {
    window.read_with(cx, |w, _| w.tabs().ids().to_vec())
}

fn cards(cx: &mut VisualTestContext, window: &Win) -> HashSet<String> {
    window.read_with(cx, |w, cx| w.note_list().read(cx).card_ids().iter().cloned().collect())
}

fn trash_count(cx: &mut VisualTestContext, window: &Win) -> usize {
    window.read_with(cx, |w, _| w.library().store.counts().trash)
}

fn asked(cx: &mut VisualTestContext, window: &Win) -> Option<(String, &'static str)> {
    window.read_with(cx, |w, cx| w.confirm().read(cx).question().map(|q| (format!("{} {}", q.title, q.detail), q.confirm)))
}

fn set(ids: &[&String]) -> HashSet<String> {
    ids.iter().map(|id| (*id).clone()).collect()
}

#[test]
fn the_questions_and_messages_say_what_notes_app_says() {
    let q = destroy_question("Plan");
    assert_eq!((format!("{} {}", q.title, q.detail), q.confirm), ("Delete \"Plan\" forever? This cannot be undone.".to_owned(), "Delete forever"));
    let all = |n| {
        let q = empty_question(n, false);
        format!("{} {}", q.title, q.detail)
    };
    assert_eq!(all(1), "Permanently delete 1 note in the trash? This cannot be undone.");
    assert_eq!(all(12), "Permanently delete 12 notes in the trash? This cannot be undone.");
    assert_eq!(empty_question(2, true).title, "Permanently delete 2 notes matching your search?");
    assert_eq!(
        (empty_question(2, false).confirm, empty_question(2, true).confirm),
        (EMPTY_TRASH, DELETE_FOREVER),
        "a filter does not empty the trash, so its button does not say so"
    );
    assert_eq!(emptied_message(3, false, 0), "Trash emptied");
    assert_eq!(emptied_message(1, true, 0), "Deleted 1 note");
    assert_eq!(emptied_message(2, true, 4), "Deleted 2 notes");
    assert_eq!(emptied_message(2, false, 1), "Deleted 2 notes", "a note trashed meanwhile is still there, so the trash is not empty");
}

#[test]
fn a_very_long_title_is_cut_so_the_buttons_stay_in_view() {
    let q = destroy_question(&"long ".repeat(200));
    assert!(q.title.chars().count() <= QUESTION_TITLE_LIMIT + "Delete \"\" forever?".len(), "{}", q.title);
    assert!(q.title.ends_with("…\" forever?"), "{}", q.title);
}

#[test]
fn the_two_commands_are_offered_only_for_a_note_in_the_trash() {
    let ids = |facts: &Facts| -> Vec<(String, String)> {
        commands::commands(facts).into_iter().filter(|c| ["restoreBtn", "destroyBtn"].contains(&c.id.as_str())).map(|c| (c.id, c.title)).collect()
    };
    assert!(ids(&Facts::default()).is_empty());
    assert_eq!(
        ids(&Facts { in_trash: true, ..Facts::default() }),
        [("restoreBtn".to_owned(), "Restore from trash".to_owned()), ("destroyBtn".to_owned(), "Delete forever".to_owned())]
    );
}

#[gpui_kit::test]
fn a_trashed_note_shows_restore_and_delete_forever_in_the_band_in_place_of_star_and_more(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let gone = f.trashed("Old");
    let live = f.note("Plan");
    let (cx, window) = window_on(cx, f.open());
    open_note(cx, &window, &live, false);
    assert!(!drawn(cx, "restore-button") && !drawn(cx, "destroy-button"));
    open_note(cx, &window, &gone, false);
    assert!(!drawn(cx, "pin-button") && !drawn(cx, "more-button"));
    let [restore, destroy, source] = ["restore-button", "destroy-button", "source-button"].map(|id| cx.debug_bounds(id).expect("the band button"));
    assert_eq!((restore.size, destroy.size), (size(px(32.0), px(27.0)), size(px(32.0), px(27.0))));
    assert_eq!((destroy.left() - restore.right(), source.left() - destroy.right()), (px(4.0), px(4.0)), "band buttons sit 4 apart");
}

#[gpui_kit::test]
fn a_folder_page_hides_the_buttons_of_the_trashed_note_behind_it_and_keeps_the_keyboard(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let folder = f.with(|store| store.create_folder("Garden", None).expect("a folder").id);
    let trashed = f.trashed("Plan");
    let live = f.note("Live");
    let (cx, window) = window_on(cx, f.open());
    let in_trash = |cx: &mut VisualTestContext| window.update_in(cx, |w, window, cx| w.facts(window, cx).in_trash);
    open_note(cx, &window, &trashed, false);
    assert!(in_trash(cx) && drawn(cx, "restore-button"));
    window.update_in(cx, |w, window, cx| w.open_dashboard(&folder, window, cx));
    cx.run_until_parked();
    assert!(!in_trash(cx) && !drawn(cx, "restore-button") && !drawn(cx, "destroy-button"));
    open_note(cx, &window, &live, false);
    window.update_in(cx, |w, window, cx| {
        w.open_dashboard(&folder, window, cx);
        w.dashboard().update(cx, |page, cx| page.focus(window, cx));
        w.note_action("deleteBtn", &live, window, cx);
    });
    cx.run_until_parked();
    assert!(is_trashed(cx, &window, &live));
    assert!(window.update_in(cx, |w, window, cx| w.dashboard().read(cx).is_open() && w.dashboard().read(cx).has_focus(window, cx)));
}

#[gpui_kit::test]
fn a_read_only_library_offers_no_way_to_change_the_trash(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let gone = f.trashed("Old");
    let (cx, window) = on_trash(cx, open_read_only(f.data()));
    open_note(cx, &window, &gone, false);
    assert!(!drawn(cx, "restore-button") && !drawn(cx, "destroy-button") && !drawn(cx, "empty-trash"));
    window.update_in(cx, |w, window, cx| {
        w.note_action("restoreBtn", &gone, window, cx);
        w.note_action("destroyBtn", &gone, window, cx);
        w.ask_empty_trash(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(asked(cx, &window), None);
    assert!(is_trashed(cx, &window, &gone));
}

#[gpui_kit::test]
fn restore_puts_the_note_back_in_its_folder_and_shows_the_next_one_in_the_trash(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let next = f.trashed("Next");
    let (id, folder) = f.with(|store| {
        let folder = store.create_folder("Garden", None).expect("a folder").id;
        let id = store.create(NoteInput { title: Some("Plan".into()), folder_id: Some(folder.clone()), ..NoteInput::default() }).expect("a note").id.clone();
        store.trash(&id).expect("trashed");
        (id, folder)
    });
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &id, false);
    click(cx, "restore-button");
    let back = note(cx, &window, &id).expect("the note");
    assert!(!back.is_trashed());
    assert_eq!(back.folder_id, Some(folder));
    assert_eq!(toast(cx, &window).as_deref(), Some(RESTORED));
    assert_eq!(tabs(cx, &window), [Some(next.clone())], "the first note left in the list takes the tab, as in notes-app");
    assert_eq!(cards(cx, &window), set(&[&next]));
    assert!(f.saved().iter().any(|n| n.id == id && !n.is_trashed()), "the library on disk says so too");
}

#[gpui_kit::test]
fn a_note_whose_folder_is_gone_comes_back_to_no_folder(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.with(|store| {
        let folder = store.create_folder("Garden", None).expect("a folder").id;
        let id = store.create(NoteInput { title: Some("Plan".into()), folder_id: Some(folder.clone()), ..NoteInput::default() }).expect("a note").id.clone();
        store.trash(&id).expect("trashed");
        store.library.folders.clear();
        store.save().expect("the folder is gone");
        id
    });
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &id, false);
    click(cx, "restore-button");
    assert!(note(cx, &window, &id).is_some_and(|n| !n.is_trashed() && n.folder_id.is_none()));
}

#[gpui_kit::test]
fn a_note_whose_file_name_is_taken_comes_back_beside_the_other_file(cx: &mut TestAppContext) {
    let f = Fixture::home();
    let id = f.trashed("Plan");
    std::fs::write(f.notes().join("Plan.md"), "someone else's plan").expect("the name is taken");
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &id, false);
    click(cx, "restore-button");
    let file = note(cx, &window, &id).and_then(|n| n.file_path.clone()).expect("a file");
    assert_eq!(Path::new(&file), f.notes().join("Plan 2.md"));
    assert!(std::fs::read_to_string(&file).expect("the note's file").contains("Plan text."));
    assert_eq!(std::fs::read_to_string(f.notes().join("Plan.md")).expect("the other file"), "someone else's plan");
}

#[gpui_kit::test]
fn when_the_file_cannot_come_back_the_note_stays_in_the_trash_and_the_reason_shows(cx: &mut TestAppContext) {
    let f = Fixture::home();
    let id = f.trashed("Plan");
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &id, false);
    f.refuse_moves(Some("Plan"));
    click(cx, "restore-button");
    assert!(is_trashed(cx, &window, &id));
    assert!(f.trash_folder().join("Plan.md").exists() && !f.notes().join("Plan.md").exists());
    let message = toast(cx, &window).expect("a toast");
    assert!(message.starts_with("Could not restore: ") && message.contains("locked"), "{message}");
    assert_eq!(tabs(cx, &window), [Some(id)]);
}

#[gpui_kit::test]
fn undoing_a_move_to_trash_from_the_trash_view_gives_back_a_note_that_can_be_edited(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.note("Plan");
    let (cx, window) = window_on(cx, f.open());
    open_note(cx, &window, &id, false);
    window.update(cx, |w, cx| w.sidebar().update(cx, |sidebar, cx| sidebar.set_view(View::Trash, cx)));
    cx.run_until_parked();
    window.update_in(cx, |w, window, cx| w.note_action("deleteBtn", &id, window, cx));
    cx.run_until_parked();
    assert!(window.read_with(cx, |w, cx| !w.note_view().read(cx).is_editable()), "the note shows as the first one in the trash");
    click(cx, "toast-action");
    assert!(note(cx, &window, &id).is_some_and(|n| !n.is_trashed()));
    assert!(window.read_with(cx, |w, cx| w.note_view().read(cx).is_editable()));
}

#[gpui_kit::test]
fn enter_in_the_filter_of_the_trash_opens_the_first_match(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.trashed("Garden plan");
    f.trashed("Groceries");
    let (cx, window) = on_trash(cx, f.open());
    filter(cx, &window, "garden");
    window.update_in(cx, |w, window, cx| w.search_list(window, cx));
    press(cx, "enter");
    assert_eq!(tabs(cx, &window), [Some(id)]);
}

#[gpui_kit::test]
fn when_a_failed_delete_cannot_be_put_back_no_tab_points_at_a_note_the_store_has_dropped(cx: &mut TestAppContext) {
    let f = Fixture::home();
    let id = f.trashed("Plan");
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &id, false);
    *f.faults.refused_writes.lock().expect("faults") = Some(("notes.json", 0));
    f.refuse_moves(Some(leak(format!("{}Plan.md", std::path::MAIN_SEPARATOR))));
    click(cx, "destroy-button");
    click(cx, "confirm-run");
    assert!(toast(cx, &window).is_some_and(|m| m.starts_with("Could not delete: ")));
    assert!(note(cx, &window, &id).is_none(), "the store keeps the delete it could not take back");
    assert_eq!(tabs(cx, &window), [None]);
    assert!(cards(cx, &window).is_empty());
}

#[gpui_kit::test]
fn a_double_click_on_a_button_that_asks_leaves_the_question_open(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.trashed("Plan");
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &id, false);
    let at = cx.debug_bounds("empty-trash").expect("the button").center();
    click_as(cx, at, 1);
    click_as(cx, at, 2);
    assert!(asked(cx, &window).is_some());
    let run = cx.debug_bounds("confirm-run").expect("the button").center();
    click_as(cx, run, 2);
    assert!(asked(cx, &window).is_some(), "the second half of a double click never answers the question");
    assert!(is_trashed(cx, &window, &id));
    click_as(cx, run, 1);
    assert!(note(cx, &window, &id).is_none());
}

#[gpui_kit::test]
fn in_a_real_window_tab_reaches_both_buttons_and_the_shortcuts_survive_the_note(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.trashed("Plan");
    let code = f.with(|store| {
        let file = f.dir.path().join("trail.js");
        std::fs::write(&file, "const a = 1;").expect("a file");
        let id = store.link_file(&file.to_string_lossy(), LinkOpts::default()).expect("a linked note").id.clone();
        let index = store.library.notes.iter().position(|n| n.id == id).expect("the note");
        Arc::make_mut(&mut store.library.notes[index]).trashed_at = Some(NOW);
        store.save().expect("a trashed file");
        id
    });
    let (cx, window) = real_window(cx, f.open());
    open_note(cx, &window, &id, false);
    click(cx, "destroy-button");
    for ring in ["confirm-run-ring", "confirm-cancel-ring", "confirm-run-ring"] {
        press(cx, "tab");
        assert!(drawn(cx, ring), "{ring}");
    }
    press(cx, "enter");
    assert!(note(cx, &window, &id).is_none());
    assert!(palette_opens(cx, &window));
    open_note(cx, &window, &code, false);
    click(cx, "note-body");
    click(cx, "restore-button");
    assert!(note(cx, &window, &code).is_some_and(|n| !n.is_trashed()));
    assert!(palette_opens(cx, &window), "the text that had the focus is gone, and the shortcuts still work");
}

#[gpui_kit::test]
fn in_a_real_window_a_question_asked_from_the_palette_gives_the_keyboard_back(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.trashed("Plan");
    let (cx, window) = real_window(cx, f.open());
    open_note(cx, &window, &id, false);
    run_from_palette(cx, &window, "> delete forever");
    assert!(asked(cx, &window).is_some());
    press(cx, "escape");
    assert!(asked(cx, &window).is_none() && is_trashed(cx, &window, &id));
    assert!(palette_opens(cx, &window));
}

#[gpui_kit::test]
fn a_restored_note_that_opens_again_can_be_edited(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.trashed("Plan");
    let (cx, window) = window_on(cx, f.open());
    open_note(cx, &window, &id, false);
    assert!(window.read_with(cx, |w, cx| !w.note_view().read(cx).is_editable()));
    click(cx, "restore-button");
    assert_eq!(tabs(cx, &window), [Some(id)], "in All notes the restored note is the first in the list");
    assert!(window.read_with(cx, |w, cx| w.note_view().read(cx).is_editable()));
}

#[gpui_kit::test]
fn delete_forever_asks_by_name_and_then_deletes_the_note(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let next = f.trashed("Next");
    let live = f.note("Live");
    let id = f.trashed("Plan");
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &id, false);
    click(cx, "destroy-button");
    assert_eq!(asked(cx, &window), Some(("Delete \"Plan\" forever? This cannot be undone.".to_owned(), DELETE_FOREVER)));
    assert!(is_trashed(cx, &window, &id), "asking deletes nothing");
    click(cx, "confirm-run");
    assert_eq!(asked(cx, &window), None);
    assert!(note(cx, &window, &id).is_none());
    assert_eq!(toast(cx, &window).as_deref(), Some(DELETED));
    assert_eq!(tabs(cx, &window), [Some(next.clone())]);
    assert_eq!(cards(cx, &window), set(&[&next]));
    assert_eq!(f.saved().iter().map(|n| n.id.clone()).collect::<HashSet<_>>(), set(&[&next, &live]));
    press(cx, "primary-p");
    assert!(window.read_with(cx, |w, cx| w.palette().read(cx).is_open()), "the shortcuts still work once the note is gone");
}

#[gpui_kit::test]
fn deleting_a_home_note_removes_its_file_from_the_vault_trash_and_a_missing_file_is_no_obstacle(cx: &mut TestAppContext) {
    let f = Fixture::home();
    let id = f.trashed("Plan");
    let missing = f.trashed("Missing");
    std::fs::remove_file(f.trash_folder().join("Missing.md")).expect("someone else removed the file");
    let (cx, window) = on_trash(cx, f.open());
    for id in [&id, &missing] {
        open_note(cx, &window, id, false);
        click(cx, "destroy-button");
        click(cx, "confirm-run");
        assert!(note(cx, &window, id).is_none());
        assert_eq!(toast(cx, &window).as_deref(), Some(DELETED));
    }
    assert_eq!(std::fs::read_dir(f.trash_folder()).expect("the trash folder").count(), 0);
    assert!(!drawn(cx, "empty-trash"));
}

#[gpui_kit::test]
fn cancel_escape_and_a_click_outside_delete_nothing(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.trashed("Plan");
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &id, false);
    let ways: [(&str, Way); 3] = [
        ("Cancel", |cx| click(cx, "confirm-cancel")),
        ("Escape", |cx| press(cx, "escape")),
        ("a click outside", |cx| {
            cx.simulate_click(point(px(20.0), px(700.0)), Modifiers::none());
            cx.run_until_parked();
        }),
    ];
    for (name, way) in ways {
        for ask in ["destroy-button", "empty-trash"] {
            click(cx, ask);
            assert!(asked(cx, &window).is_some(), "{name}, {ask}");
            click(cx, "confirm-title");
            assert!(asked(cx, &window).is_some(), "a click inside the question leaves it open");
            way(cx);
            assert_eq!(asked(cx, &window), None, "{name}, {ask}");
            assert!(is_trashed(cx, &window, &id), "{name}, {ask}");
            assert_eq!(toast(cx, &window), None, "{name}, {ask}");
        }
    }
}

#[gpui_kit::test]
fn enter_on_open_cancels_and_only_moving_to_the_other_button_deletes(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.trashed("Plan");
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &id, false);
    for key in ["enter", "space"] {
        click(cx, "destroy-button");
        press(cx, key);
        assert_eq!(asked(cx, &window), None, "{key} presses Cancel");
        assert!(is_trashed(cx, &window, &id), "{key}");
    }
    click(cx, "destroy-button");
    press(cx, "tab");
    assert!(drawn(cx, "confirm-run-ring") && !drawn(cx, "confirm-cancel-ring"), "the ring shows where the focus is");
    press(cx, "tab");
    assert!(drawn(cx, "confirm-cancel-ring") && !drawn(cx, "confirm-run-ring"));
    press(cx, "shift-tab");
    press(cx, "enter");
    assert!(note(cx, &window, &id).is_none());
}

#[gpui_kit::test]
fn a_question_opened_from_the_menu_with_enter_does_not_answer_itself(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.trashed("Plan");
    let (cx, window) = on_trash(cx, f.open());
    window.update_in(cx, |w, window, cx| w.open_note_menu(&id, notes_app::menu::Place::At(point(px(300.0), px(200.0))), window, cx));
    cx.run_until_parked();
    press(cx, "end");
    press(cx, "enter");
    assert!(asked(cx, &window).is_some(), "the key that chose the row is not an answer");
    assert!(is_trashed(cx, &window, &id));
}

#[gpui_kit::test]
fn shortcuts_and_menu_commands_wait_while_the_question_is_open(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.trashed("Plan");
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &id, false);
    click(cx, "destroy-button");
    press(cx, "primary-p");
    press(cx, "primary-w");
    cx.dispatch_action(notes_app::app_menu::RunCommand { id: "settings".into() });
    cx.run_until_parked();
    assert!(window.read_with(cx, |w, cx| !w.palette().read(cx).is_open() && !w.settings_dialog().read(cx).is_open()));
    assert_eq!(tabs(cx, &window), [Some(id)]);
    assert!(asked(cx, &window).is_some());
}

#[gpui_kit::test]
fn a_right_click_on_a_trashed_row_acts_on_that_note(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let open_id = f.trashed("Open");
    let other = f.trashed("Other");
    let third = f.trashed("Third");
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &open_id, false);
    let choose = |cx: &mut VisualTestContext, id: &str, row: &'static str| {
        let bounds = cx.debug_bounds(leak(format!("card-{id}"))).expect("the row");
        cx.simulate_mouse_down(bounds.center(), MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(bounds.center(), MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        click(cx, row);
    };
    choose(cx, &other, "menu-item-destroyBtn");
    assert_eq!(asked(cx, &window).map(|(q, _)| q), Some("Delete \"Other\" forever? This cannot be undone.".to_owned()));
    click(cx, "confirm-run");
    assert!(note(cx, &window, &other).is_none());
    choose(cx, &third, "menu-item-restoreBtn");
    assert!(note(cx, &window, &third).is_some_and(|n| !n.is_trashed()));
    assert_eq!(tabs(cx, &window), [Some(open_id.clone())], "the open note stays open");
    assert_eq!(cards(cx, &window), set(&[&open_id]));
}

#[gpui_kit::test]
fn the_palette_restores_and_asks_before_it_deletes(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.trashed("Plan");
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &id, false);
    run_from_palette(cx, &window, "> delete forever");
    assert!(asked(cx, &window).is_some());
    press(cx, "escape");
    assert!(is_trashed(cx, &window, &id));
    window.update_in(cx, |w, window, cx| w.run_command("restoreBtn", window, cx));
    cx.run_until_parked();
    assert!(note(cx, &window, &id).is_some_and(|n| !n.is_trashed()));
}

#[gpui_kit::test]
fn an_empty_trash_has_no_button_and_nothing_to_ask(cx: &mut TestAppContext) {
    let f = Fixture::library();
    f.note("Live");
    let (cx, window) = on_trash(cx, f.open());
    assert!(!drawn(cx, "empty-trash"));
    window.update_in(cx, |w, window, cx| w.ask_empty_trash(window, cx));
    assert_eq!(asked(cx, &window), None);
}

#[gpui_kit::test]
fn emptying_one_note_and_many_asks_with_the_count_and_keeps_live_notes(cx: &mut TestAppContext) {
    let f = Fixture::home();
    let live = f.note("Live");
    let more = ["Two", "Three", "Four"].map(|title| f.note(title));
    f.trashed("One");
    let (cx, window) = window_on(cx, f.open());
    assert!(!drawn(cx, "empty-trash"), "only the Trash view has the button");
    window.update(cx, |w, cx| w.sidebar().update(cx, |sidebar, cx| sidebar.set_view(View::Trash, cx)));
    cx.run_until_parked();
    click(cx, "empty-trash");
    assert_eq!(asked(cx, &window), Some((format!("Permanently delete 1 note in the trash? {NO_UNDO}"), EMPTY_TRASH)));
    click(cx, "confirm-run");
    assert_eq!(toast(cx, &window).as_deref(), Some(TRASH_EMPTIED));
    for id in &more {
        window.update_in(cx, |w, window, cx| w.note_action("deleteBtn", id, window, cx));
    }
    cx.run_until_parked();
    click(cx, "empty-trash");
    assert_eq!(asked(cx, &window).map(|(q, _)| q), Some(format!("Permanently delete 3 notes in the trash? {NO_UNDO}")));
    click(cx, "confirm-run");
    assert_eq!(trash_count(cx, &window), 0);
    assert!(note(cx, &window, &live).is_some());
    assert!(!drawn(cx, "empty-trash"));
    assert_eq!(std::fs::read_dir(f.trash_folder()).expect("the trash folder").count(), 0);
}

#[gpui_kit::test]
fn with_a_filter_typed_only_the_listed_notes_go(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let a = f.trashed("Garden plan");
    let b = f.trashed("Garden tools");
    let other = f.trashed("Groceries");
    let live = f.note("Garden diary");
    let (cx, window) = on_trash(cx, f.open());
    filter(cx, &window, "garden");
    assert_eq!(cards(cx, &window), set(&[&a, &b]));
    click(cx, "empty-trash");
    assert_eq!(asked(cx, &window), Some((format!("Permanently delete 2 notes matching your search? {NO_UNDO}"), DELETE_FOREVER)));
    click(cx, "confirm-run");
    assert_eq!(toast(cx, &window).as_deref(), Some("Deleted 2 notes"));
    assert_eq!(f.saved().iter().map(|n| n.id.clone()).collect::<HashSet<_>>(), set(&[&other, &live]));
    assert!(!drawn(cx, "empty-trash"), "nothing is listed any more, so there is nothing to delete");
    filter(cx, &window, "");
    assert_eq!(cards(cx, &window), set(&[&other]));
}

#[gpui_kit::test]
fn a_filter_typed_a_moment_ago_counts_even_before_the_list_shows_it(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let a = f.trashed("Garden plan");
    let other = f.trashed("Groceries");
    let (cx, window) = on_trash(cx, f.open());
    let field = window.read_with(cx, |w, cx| w.note_list().read(cx).filter().clone());
    field.update_in(cx, |field, window, cx| field.set_value("garden".to_owned(), window, cx));
    cx.run_until_parked();
    assert_eq!(cards(cx, &window), set(&[&a, &other]), "the list has not caught up");
    click(cx, "empty-trash");
    assert_eq!(asked(cx, &window).map(|(q, _)| q), Some(format!("Permanently delete 1 note matching your search? {NO_UNDO}")));
    click(cx, "confirm-run");
    assert!(note(cx, &window, &a).is_none() && is_trashed(cx, &window, &other));
}

#[gpui_kit::test]
fn a_filter_that_matches_nothing_offers_nothing_to_delete(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.trashed("Plan");
    let (cx, window) = on_trash(cx, f.open());
    filter(cx, &window, "zebra");
    assert!(!drawn(cx, "empty-trash"));
    window.update_in(cx, |w, window, cx| w.ask_empty_trash(window, cx));
    assert_eq!(asked(cx, &window), None);
    assert!(is_trashed(cx, &window, &id));
}

#[gpui_kit::test]
fn when_emptying_fails_halfway_the_list_and_the_counts_match_the_store(cx: &mut TestAppContext) {
    let f = Fixture::home();
    let ids = ["Alpha", "Beta", "Gamma"].map(|title| f.trashed(title));
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &ids[0], false);
    f.refuse_moves(Some(".Beta.md"));
    click(cx, "empty-trash");
    click(cx, "confirm-run");
    let message = toast(cx, &window).expect("a toast");
    assert!(message.starts_with("Could not delete: ") && message.contains("locked"), "{message}");
    assert!(ids.iter().all(|id| is_trashed(cx, &window, id)));
    assert_eq!(cards(cx, &window), set(&[&ids[0], &ids[1], &ids[2]]));
    assert_eq!(trash_count(cx, &window), 3);
    assert_eq!(window.read_with(cx, |w, cx| w.sidebar().read(cx).counts().trash), 3);
    assert_eq!(tabs(cx, &window), [Some(ids[0].clone())]);
    assert!(["Alpha.md", "Beta.md", "Gamma.md"].iter().all(|name| f.trash_folder().join(name).exists()));
    f.refuse_moves(None);
    click(cx, "empty-trash");
    click(cx, "confirm-run");
    assert_eq!(window.read_with(cx, |w, cx| w.sidebar().read(cx).counts().trash), 0);
    assert!(cards(cx, &window).is_empty());
}

#[gpui_kit::test]
fn a_note_trashed_or_restored_while_the_question_is_open_is_not_deleted(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let doomed = f.trashed("Doomed");
    let back = f.trashed("Back");
    let late = f.note("Late");
    let (cx, window) = on_trash(cx, f.open());
    click(cx, "empty-trash");
    window.update_in(cx, |w, window, cx| {
        w.note_action("deleteBtn", &late, window, cx);
        w.note_action("restoreBtn", &back, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(asked(cx, &window).map(|(q, _)| q), Some(format!("Permanently delete 2 notes in the trash? {NO_UNDO}")));
    click(cx, "confirm-run");
    assert!(note(cx, &window, &doomed).is_none());
    assert!(is_trashed(cx, &window, &late), "it was not part of the question");
    assert!(note(cx, &window, &back).is_some_and(|n| !n.is_trashed()), "it is no longer in the trash");
    assert_eq!(toast(cx, &window).as_deref(), Some("Deleted 1 note"));
}

#[gpui_kit::test]
fn a_note_restored_while_it_is_asked_about_stays_open_and_no_deletion_is_claimed(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.trashed("Plan");
    let (cx, window) = window_on(cx, f.open());
    open_note(cx, &window, &id, false);
    click(cx, "destroy-button");
    window.update_in(cx, |w, window, cx| w.note_action("restoreBtn", &id, window, cx));
    cx.run_until_parked();
    click(cx, "confirm-run");
    assert!(note(cx, &window, &id).is_some_and(|n| !n.is_trashed()));
    assert_eq!(tabs(cx, &window), [Some(id)]);
    assert_eq!(toast(cx, &window).as_deref(), Some(RESTORED));
}

#[gpui_kit::test]
fn every_tab_of_a_deleted_note_closes_and_a_live_note_in_view_keeps_its_place(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let a = f.trashed("A");
    let b = f.trashed("B");
    let live = f.note("Live");
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &a, false);
    open_note(cx, &window, &live, true);
    open_note(cx, &window, &b, true);
    window.update_in(cx, |w, window, cx| w.show_tab(1, window, cx));
    cx.run_until_parked();
    click(cx, "empty-trash");
    click(cx, "confirm-run");
    assert_eq!(tabs(cx, &window), [Some(live.clone())]);
    assert_eq!(window.read_with(cx, |w, _| w.tabs().current().map(str::to_owned)), Some(live.clone()));
    assert_eq!(window.read_with(cx, |w, cx| w.note_view().read(cx).note().map(|n| n.id.clone())), Some(live));
}

#[gpui_kit::test]
fn deleting_the_last_note_leaves_the_editor_empty(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.trashed("Plan");
    let (cx, window) = on_trash(cx, f.open());
    open_note(cx, &window, &id, false);
    click(cx, "empty-trash");
    click(cx, "confirm-run");
    assert_eq!(tabs(cx, &window), [None]);
    assert!(drawn(cx, "editor-empty") && drawn(cx, "list-empty"));
}

#[gpui_kit::test]
fn text_waiting_to_be_saved_goes_with_the_deleted_note(cx: &mut TestAppContext) {
    let f = Fixture::library();
    let id = f.note("Plan");
    let other = f.note("Other");
    let (cx, window) = window_on(cx, f.open());
    open_note(cx, &window, &id, false);
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    live.update(cx, |live, cx| live.type_text(" More.", cx));
    f.faults.writes.store(true, std::sync::atomic::Ordering::SeqCst);
    open_note(cx, &window, &other, false);
    let unsaved = |cx: &mut VisualTestContext| window.read_with(cx, |w, cx| (w.note_view().read(cx).has_unsaved(), w.note_view().read(cx).save_error().is_some()));
    assert_eq!(unsaved(cx), (true, true), "the save failed, so the text waits");
    f.faults.writes.store(false, std::sync::atomic::Ordering::SeqCst);
    window.update_in(cx, |w, window, cx| w.note_action("deleteBtn", &id, window, cx));
    window.update_in(cx, |w, window, cx| w.ask_destroy(&id, window, cx));
    cx.run_until_parked();
    assert_eq!(unsaved(cx), (true, true), "asking drops nothing");
    click(cx, "confirm-run");
    assert!(note(cx, &window, &id).is_none());
    assert_eq!(unsaved(cx), (false, false));
    cx.executor().advance_clock(notes_app::editor::SAVE_RETRY * 2);
    cx.run_until_parked();
    assert!(f.saved().iter().all(|n| n.id != id), "a later retry does not bring it back");
}

const WORDS: [&str; 4] = ["Garden plan", "Milk and eggs", "Garden milk", "Something else"];
const FILTERS: [&str; 5] = ["", "garden", "milk", "garden milk", "zebra"];
const CASES: usize = 24;

#[test]
fn a_random_filter_deletes_the_listed_trashed_notes_and_leaves_every_other_note_as_it_was() {
    let mut runner = TestRunner::new(Config { rng_seed: RngSeed::Fixed(122), ..Config::default() });
    let strategy = (proptest::collection::vec((0..WORDS.len(), any::<bool>()), 0..10), 0..FILTERS.len());
    for case in 0..CASES {
        let (mix, query) = strategy.new_tree(&mut runner).expect("a case").current();
        let f = Fixture::library();
        f.with(|store| {
            for (word, in_trash) in &mix {
                let id = add(store, WORDS[*word]);
                if *in_trash {
                    store.trash(&id).expect("trashed");
                }
            }
        });
        let before = f.saved();
        let mut cx = TestAppContext::single();
        let (cx, window) = on_trash(&mut cx, f.open());
        filter(cx, &window, FILTERS[query]);
        let listed = cards(cx, &window);
        assert!(before.iter().filter(|n| listed.contains(&n.id)).all(|n| n.is_trashed()));
        assert_eq!(drawn(cx, "empty-trash"), !listed.is_empty(), "case {case}: {mix:?} {:?}", FILTERS[query]);
        if !listed.is_empty() {
            click(cx, "empty-trash");
            click(cx, "confirm-run");
        }
        let kept: Vec<Arc<Note>> = before.into_iter().filter(|n| !listed.contains(&n.id)).collect();
        assert_eq!(f.saved(), kept, "case {case}: {mix:?} {:?}", FILTERS[query]);
        assert_eq!(trash_count(cx, &window), kept.iter().filter(|n| n.is_trashed()).count());
        assert!(cards(cx, &window).is_empty());
    }
}
