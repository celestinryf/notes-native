use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use gpui_kit::{Entity, Focusable, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::commands::{Facts, commands, lookup};
use notes_app::editor::{NoteView, SAVE_PAUSE};
use notes_app::library::{OpenLibrary, open, open_read_only};
use notes_app::note_menu::not_created_message;
use notes_app::palette::{CREATE_GROUP, CREATE_ID, Item, NoteItem, create_title, ranked_items};
use notes_app::sidebar::View;
use notes_app::window::NotesWindow;
use notes_core::model::Note;
use notes_core::store::{NoteInput, Store};
use serde_json::json;

#[path = "../../notes-core/tests/support/faulty_disk.rs"]
mod faulty_disk;

use faulty_disk::{Faults, FaultyDisk};

const NOW: i64 = 1_797_724_800_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Home,
    Library,
}

struct Fixture {
    dir: tempfile::TempDir,
    data: PathBuf,
    faults: Arc<Faults>,
}

impl Fixture {
    fn new(kind: Kind) -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let data = dir.path().join("data");
        let mut store = Store::new(&data).load();
        if kind == Kind::Home {
            store.add_home_vault(&dir.path().join("Notes").to_string_lossy()).expect("a notes folder");
        }
        drop(store);
        Self { dir, data, faults: Arc::default() }
    }

    fn with<T>(&self, change: impl FnOnce(&mut Store) -> T) -> T {
        let mut store = Store::new(&self.data).load().with_clock(Arc::new(|| NOW));
        change(&mut store)
    }

    fn note(&self, title: &str, body: &str) -> String {
        self.with(|store| store.create(NoteInput { title: Some(title.into()), body: Some(body.into()), ..NoteInput::default() }).expect("a note").id.clone())
    }

    fn folder(&self, name: &str) -> String {
        self.with(|store| store.create_folder(name, None).expect("a folder").id)
    }

    fn vault_folder(&self) -> String {
        let dir = self.dir.path().join("Work");
        std::fs::create_dir_all(&dir).expect("the vault folder");
        self.with(|store| {
            let vault = store.add_vault(&json!({ "path": dir.to_string_lossy(), "name": "Work" })).expect("a vault");
            store.vault_root_folder(&vault.id).expect("its folder").id.clone()
        })
    }

    fn opened(&self) -> OpenLibrary {
        let mut opened = open(&self.data, false);
        opened.store = Store::new(&self.data).with_disk(Arc::new(FaultyDisk(Arc::clone(&self.faults)))).with_clock(Arc::new(|| NOW)).load();
        opened
    }
}

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view)
}

fn keys(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

fn secondary(cx: &mut VisualTestContext) -> &'static str {
    if cx.update(|_, cx| cx.platform_info().is_mac()) { "cmd" } else { "ctrl" }
}

fn new_note(cx: &mut VisualTestContext) {
    let key = secondary(cx);
    keys(cx, &format!("{key}-n"));
}

fn type_text(cx: &mut VisualTestContext, text: &str) {
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn notes(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Vec<Arc<Note>> {
    window.read_with(cx, |w, _| w.library().store.library.notes.iter().filter(|n| !n.is_trashed()).cloned().collect())
}

fn view_of(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Entity<NoteView> {
    window.read_with(cx, |w, _| w.note_view().clone())
}

fn tab_count(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> usize {
    window.read_with(cx, |w, _| w.tabs().len())
}

fn current(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, _| w.tabs().current().map(str::to_owned))
}

fn title_focused(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> bool {
    let view = view_of(cx, window);
    let handle = view.read_with(cx, |v, cx| v.title_field().read(cx).focus_handle(cx));
    cx.update(|window, _| handle.is_focused(window))
}

fn title_field(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> String {
    let view = view_of(cx, window);
    view.read_with(cx, |v, cx| v.title_field().read(cx).value().to_string())
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

fn set_view(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, view: View) {
    window.update(cx, |w, cx| w.sidebar().update(cx, |s, cx| s.set_view(view, cx)));
    cx.run_until_parked();
}

fn the_new_one(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, before: &[Arc<Note>]) -> Arc<Note> {
    let after = notes(cx, window);
    let made: Vec<_> = after.into_iter().filter(|n| !before.iter().any(|b| b.id == n.id)).collect();
    assert_eq!(made.len(), 1, "exactly one note is made");
    made.into_iter().next().expect("the new note")
}

#[gpui_kit::test]
fn ctrl_n_in_an_empty_library_opens_one_note_in_a_tab_with_the_caret_in_the_title(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let (cx, window) = window_on(cx, f.opened());
    new_note(cx);
    let made = notes(cx, &window);
    assert_eq!(made.len(), 1);
    assert_eq!(tab_count(cx, &window), 1);
    assert_eq!(current(cx, &window).as_deref(), Some(made[0].id.as_str()));
    assert!(title_focused(cx, &window), "the caret is in the title");
    type_text(cx, "Groceries");
    assert_eq!(title_field(cx, &window), "Groceries");
    cx.executor().advance_clock(SAVE_PAUSE);
    cx.run_until_parked();
    assert_eq!(notes(cx, &window)[0].title, "Groceries");
}

#[gpui_kit::test]
fn a_new_note_takes_on_the_view_it_was_made_in(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let folder = f.folder("Recipes");
    let vault_folder = f.vault_folder();
    f.note("Seed", "#work\nseed");
    let (cx, window) = window_on(cx, f.opened());

    let before = notes(cx, &window);
    new_note(cx);
    let all = the_new_one(cx, &window, &before);
    assert!(!all.pinned && all.folder_id.is_none() && all.tags.is_empty(), "All makes a plain note");

    set_view(cx, &window, View::Pinned);
    let before = notes(cx, &window);
    new_note(cx);
    assert!(the_new_one(cx, &window, &before).pinned, "Pinned makes a pinned note");

    set_view(cx, &window, View::Tag("work".into()));
    let before = notes(cx, &window);
    new_note(cx);
    assert_eq!(the_new_one(cx, &window, &before).tags, vec!["work".to_owned()], "a tag view tags the note");

    set_view(cx, &window, View::Folder(folder.clone()));
    let before = notes(cx, &window);
    new_note(cx);
    assert_eq!(the_new_one(cx, &window, &before).folder_id.as_deref(), Some(folder.as_str()), "a folder view files the note there");

    set_view(cx, &window, View::Folder(vault_folder.clone()));
    let before = notes(cx, &window);
    new_note(cx);
    let in_vault = the_new_one(cx, &window, &before);
    assert_eq!(in_vault.folder_id.as_deref(), Some(vault_folder.as_str()));
    let path = in_vault.file_path.clone().expect("a vault note has a file");
    assert!(path.starts_with(&f.dir.path().join("Work").to_string_lossy().into_owned()), "the file is in that folder: {path}");
    assert!(std::path::Path::new(&path).exists());

    set_view(cx, &window, View::Reminders);
    let before = notes(cx, &window);
    new_note(cx);
    let reminder = the_new_one(cx, &window, &before);
    assert!(reminder.remind_at.is_none() && !reminder.pinned && reminder.folder_id.is_none());

    set_view(cx, &window, View::Trash);
    let before = notes(cx, &window);
    new_note(cx);
    let from_trash = the_new_one(cx, &window, &before);
    assert!(!from_trash.is_trashed());
    assert_eq!(window.read_with(cx, |w, cx| w.sidebar().read(cx).view().clone()), View::All, "the Trash view switches to All");
}

#[gpui_kit::test]
fn ctrl_n_on_a_folder_dashboard_opens_the_note_in_that_folder(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let work = f.folder("Work");
    let (cx, window) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_dashboard(&work, window, cx));
    cx.run_until_parked();
    assert!(window.read_with(cx, |w, cx| w.dashboard().read(cx).is_open()), "the dashboard shows");
    new_note(cx);
    let made = notes(cx, &window).into_iter().next().expect("a note");
    assert_eq!(made.folder_id.as_deref(), Some(work.as_str()));
    assert!(!window.read_with(cx, |w, cx| w.dashboard().read(cx).is_open()), "the dashboard gives way");
    assert_eq!(current(cx, &window).as_deref(), Some(made.id.as_str()));
    assert!(title_focused(cx, &window), "the caret is in the title");
}

#[gpui_kit::test]
fn a_new_note_in_a_home_library_gets_its_file_in_the_notes_folder(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let (cx, window) = window_on(cx, f.opened());
    new_note(cx);
    let made = notes(cx, &window).into_iter().next().expect("a note");
    let file = PathBuf::from(made.file_path.clone().expect("a home note has a file"));
    assert!(file.starts_with(f.dir.path().join("Notes")), "{}", file.display());
    assert!(file.is_file(), "written to disk");
    assert!(title_focused(cx, &window));
}

#[gpui_kit::test]
fn a_typed_filter_is_cleared_so_the_new_row_shows(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    f.note("Plan", "flights");
    let (cx, window) = window_on(cx, f.opened());
    let list = window.read_with(cx, |w, _| w.note_list().clone());
    list.update_in(cx, |l, window, cx| l.search_list(window, cx));
    cx.run_until_parked();
    type_text(cx, "zzz");
    let listed = list.update(cx, |l, cx| l.listed(cx));
    assert!(listed.is_empty(), "the filter hides every note");
    let before = notes(cx, &window);
    new_note(cx);
    let made = the_new_one(cx, &window, &before);
    assert_eq!(list.read_with(cx, |l, cx| l.filter().read(cx).value().to_string()), "");
    assert!(list.update(cx, |l, cx| l.listed(cx)).contains(&made.id), "the new row shows");
}

#[gpui_kit::test]
fn ctrl_n_twice_makes_two_notes_in_two_tabs(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let (cx, window) = window_on(cx, f.opened());
    new_note(cx);
    new_note(cx);
    let made = notes(cx, &window);
    assert_eq!(made.len(), 2);
    assert_eq!(tab_count(cx, &window), 2);
    let ids: Vec<Option<String>> = window.read_with(cx, |w, _| w.tabs().ids().to_vec());
    for note in &made {
        assert!(ids.contains(&Some(note.id.clone())), "each note has its own tab");
    }
}

type Show = fn(&mut NotesWindow, &mut gpui_kit::Window, &mut gpui_kit::Context<NotesWindow>);

fn menu_new_note(cx: &mut VisualTestContext) {
    cx.dispatch_action(notes_app::app_menu::RunCommand { id: "new-note".into() });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn ctrl_n_and_the_menu_do_nothing_while_the_palette_or_a_dialog_is_open(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let plan = f.note("Plan", "flights");
    let (cx, window) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    let opens: [(&str, Show); 5] = [
        ("the palette", |w, window, cx| w.open_palette(window, cx)),
        ("Settings", |w, window, cx| w.open_settings(window, cx)),
        ("the Library dialog", |w, window, cx| w.open_library(window, cx)),
        ("Note history", |w, window, cx| w.open_note_history(window, cx)),
        ("the More menu", |w, window, cx| w.toggle_more(window, cx)),
    ];
    for (name, show) in opens {
        window.update_in(cx, show);
        cx.run_until_parked();
        new_note(cx);
        menu_new_note(cx);
        assert_eq!(notes(cx, &window).len(), 1, "no note behind {name}");
        keys(cx, "escape");
    }
    new_note(cx);
    assert_eq!(notes(cx, &window).len(), 2, "Ctrl+N works once they are closed");
    menu_new_note(cx);
    assert_eq!(notes(cx, &window).len(), 3, "and so does the menu item");
}

#[gpui_kit::test]
fn the_open_notes_typing_is_saved_when_a_new_note_opens(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let plan = f.note("Plan", "flights");
    let (cx, window) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    let view = view_of(cx, &window);
    view.update_in(cx, |v, window, cx| v.focus_body(window, cx));
    cx.run_until_parked();
    keys(cx, "end");
    type_text(cx, " and a car");
    new_note(cx);
    let saved = notes(cx, &window).into_iter().find(|n| n.id == plan).expect("the note");
    assert!(saved.body.ends_with("flights and a car"), "saved before the new note opened: {:?}", saved.body);
}

#[gpui_kit::test]
fn a_save_that_fails_keeps_the_text_and_the_new_note_still_opens(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let folder = f.vault_folder();
    let plan = f.with(|store| {
        store.create_vault_note(&folder, NoteInput { title: Some("Plan".into()), body: Some("flights".into()), ..NoteInput::default() }).expect("a vault note").id.clone()
    });
    let (cx, window) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    let view = view_of(cx, &window);
    view.update_in(cx, |v, window, cx| v.focus_body(window, cx));
    cx.run_until_parked();
    f.faults.file_writes.store(true, Ordering::SeqCst);
    keys(cx, "end");
    type_text(cx, " and a car");
    let before = notes(cx, &window);
    new_note(cx);
    let made = the_new_one(cx, &window, &before);
    assert_eq!(current(cx, &window).as_deref(), Some(made.id.as_str()), "the new note opens");
    assert_eq!(toast(cx, &window).as_deref(), Some("Your typing could not be saved yet. It is still in the note."), "the failed save is told");
    let file = before.iter().find(|n| n.id == plan).and_then(|n| n.file_path.clone()).expect("a vault note has a file");
    assert_eq!(std::fs::read_to_string(&file).expect("the file"), "flights", "the save was refused");
    f.faults.file_writes.store(false, Ordering::SeqCst);
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    let body = view.read_with(cx, |v, cx| v.text_now(cx));
    assert!(body.ends_with("flights and a car"), "the typed text is still there: {body:?}");
}

#[gpui_kit::test]
fn a_create_that_fails_names_the_reason_and_leaves_no_empty_tab(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let plan = f.note("Plan", "flights");
    let (cx, window) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    f.faults.writes.store(true, Ordering::SeqCst);
    new_note(cx);
    f.faults.writes.store(false, Ordering::SeqCst);
    assert_eq!(notes(cx, &window).len(), 1, "no note is made");
    assert_eq!(tab_count(cx, &window), 1, "no empty tab is left behind");
    assert_eq!(current(cx, &window).as_deref(), Some(plan.as_str()));
    assert_eq!(toast(cx, &window), Some(not_created_message("EPERM: locked")), "the toast gives the reason");
}

#[gpui_kit::test]
fn the_new_note_button_makes_a_note(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let (cx, window) = window_on(cx, f.opened());
    let button = cx.debug_bounds("new-note").expect("the New note button");
    cx.simulate_click(button.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(notes(cx, &window).len(), 1);
    assert!(title_focused(cx, &window));
}

#[gpui_kit::test]
fn a_read_only_library_offers_neither_the_button_nor_the_command(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    f.note("Plan", "flights");
    let (cx, window) = window_on(cx, open_read_only(&f.data));
    assert!(cx.debug_bounds("new-note").is_none(), "no New note button");
    let facts = window.update_in(cx, |w, window, cx| w.facts(window, cx));
    assert!(!commands(&facts).iter().any(|c| c.id == "new-note"), "not in the palette");
    assert_eq!(lookup("new-note", &facts).map(|(_, ok)| ok), Some(false));
    new_note(cx);
    assert_eq!(notes(cx, &window).len(), 1, "Ctrl+N does nothing");
    window.update_in(cx, |w, window, cx| w.new_note(Some("Trip"), window, cx));
    cx.run_until_parked();
    assert_eq!(notes(cx, &window).len(), 1, "nor does a direct call");
    assert_eq!(toast(cx, &window), None, "and it says nothing");
}

fn command_facts() -> Facts {
    Facts { writable: true, ..Facts::default() }
}

fn create_rows(query: &str, facts: &Facts) -> Vec<Item> {
    let notes = vec![NoteItem { id: "n1".into(), title: "Plan".into(), icon: "icons/file-text.svg", hint: String::new(), locked: false }];
    ranked_items(query, &commands(facts), &notes, &Default::default())
}

#[test]
fn the_palette_offers_a_new_note_last_for_any_typed_text() {
    let facts = command_facts();
    let rows = create_rows("Plan", &facts);
    let last = rows.last().expect("rows");
    assert_eq!(last.id(), CREATE_ID);
    assert_eq!(last.group(), CREATE_GROUP);
    assert_eq!(last.title(), "New note \"Plan\"", "also when a note has that title");
    assert_eq!(create_rows("  Trip to Lisbon ", &facts).last().map(Item::title), Some("New note \"Trip to Lisbon\""));
    for none in ["", "   ", ">", "> new", " >note"] {
        assert!(!create_rows(none, &facts).iter().any(|r| r.id() == CREATE_ID), "no create row for {none:?}");
    }
    let long = "a".repeat(80);
    let title = create_title(&long);
    assert_eq!(title.chars().count(), "New note \"\"".chars().count() + 60, "cut at 60 characters");
    assert!(title.ends_with("…\""));
}

#[test]
fn the_palette_offers_no_new_note_in_a_read_only_library() {
    let facts = Facts { writable: false, ..Facts::default() };
    assert!(!create_rows("Plan", &facts).iter().any(|r| r.id() == CREATE_ID));
}

#[gpui_kit::test]
fn enter_on_the_create_row_opens_the_note_titled_with_the_caret_in_the_body(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let plan = f.note("Plan", "flights");
    let (cx, window) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    cx.run_until_parked();
    window.update_in(cx, |w, window, cx| w.open_palette(window, cx));
    cx.run_until_parked();
    type_text(cx, "Trip to Lisbon");
    let palette = window.read_with(cx, |w, _| w.palette().clone());
    assert_eq!(palette.read_with(cx, |p, _| p.items().iter().map(Item::id).collect::<Vec<_>>()), [CREATE_ID], "the only row, so Enter takes it");
    keys(cx, "enter");
    let made = notes(cx, &window).into_iter().find(|n| n.title == "Trip to Lisbon").expect("the note is titled");
    assert_eq!(current(cx, &window).as_deref(), Some(made.id.as_str()));
    assert_eq!(tab_count(cx, &window), 2, "in a new tab beside Plan");
    let view = view_of(cx, &window);
    let body = view.read_with(cx, |v, cx| v.live_note().map(|live| live.read(cx).focus_handle(cx)));
    let body = body.expect("the body opens to edit");
    assert!(cx.update(|window, _| body.is_focused(window)), "the caret is in the body");
    assert_eq!(title_field(cx, &window), "Trip to Lisbon");
}

#[gpui_kit::test]
fn enter_before_the_search_answers_uses_the_whole_typed_text(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    f.note("Plan", "flights");
    let (cx, window) = window_on(cx, f.opened());
    window.update_in(cx, |w, window, cx| w.open_palette(window, cx));
    cx.run_until_parked();
    type_text(cx, "Trip to Lisbo");
    let palette = window.read_with(cx, |w, _| w.palette().clone());
    let before = notes(cx, &window);
    palette.update_in(cx, |p, window, cx| p.set_query("Trip to Lisbon", window, cx));
    assert!(palette.read_with(cx, |p, _| p.is_asking()), "the search has not answered yet");
    keys(cx, "enter");
    let made = the_new_one(cx, &window, &before);
    assert_eq!(made.title, "Trip to Lisbon");
    assert_eq!(notes(cx, &window).len(), before.len() + 1, "one note");
}
