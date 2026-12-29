use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::editor::{NoteView, SAVE_PAUSE, SAVE_RETRY, SaveState, edit_between, one_line};
use notes_app::library::{OpenLibrary, open, open_read_only};
use notes_app::note_rows::RowKind;
use notes_app::window::NotesWindow;
use notes_core::model::Note;
use notes_core::store::{NoteInput, Store};
use proptest::prop_oneof;
use proptest::strategy::Just;
use proptest::strategy::{Strategy, ValueTree};
use proptest::test_runner::{Config, RngSeed, TestRunner};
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

    fn vault_note(&self, title: &str, body: &str) -> String {
        let dir = self.dir.path().join("Work");
        std::fs::create_dir_all(&dir).expect("the vault folder");
        self.with(|store| {
            let vault = store.add_vault(&json!({ "path": dir.to_string_lossy(), "name": "Work" })).expect("a vault");
            let folder = store.vault_root_folder(&vault.id).expect("its folder").id.clone();
            store.create_vault_note(&folder, NoteInput { title: Some(title.into()), body: Some(body.into()), ..NoteInput::default() }).expect("a vault note").id.clone()
        })
    }

    fn lock(&self, id: &str) {
        let file = self.data.join("notes.json");
        let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("the library")).expect("json");
        for note in doc["notes"].as_array_mut().expect("notes") {
            if note["id"] == id {
                note["lock"] = json!({ "salt": "s", "iv": "i", "tag": "t", "ct": "c" });
            }
        }
        std::fs::write(&file, doc.to_string()).expect("write");
    }

    fn opened(&self) -> OpenLibrary {
        let mut opened = open(&self.data, false);
        opened.store = Store::new(&self.data).with_disk(Arc::new(FaultyDisk(Arc::clone(&self.faults)))).with_clock(Arc::new(|| NOW)).load();
        opened
    }

    fn refuse_moves(&self, part: Option<&'static str>) {
        *self.faults.refused_moves.lock().expect("faults") = part;
    }
}

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view)
}

fn wait(cx: &mut VisualTestContext, time: Duration) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
}

fn open_note(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> Entity<NoteView> {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    window.read_with(cx, |w, _| w.note_view().clone())
}

fn secondary(cx: &mut VisualTestContext) -> &'static str {
    cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd" } else { "ctrl" })
}

fn keys(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

fn type_text(cx: &mut VisualTestContext, text: &str) {
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn focus_title(cx: &mut VisualTestContext, view: &Entity<NoteView>) {
    view.update_in(cx, |v, window, cx| v.focus_title(window, cx));
    cx.run_until_parked();
}

fn focus_tags(cx: &mut VisualTestContext, view: &Entity<NoteView>) {
    view.update_in(cx, |v, window, cx| v.focus_tags(window, cx));
    cx.run_until_parked();
}

fn replace_title(cx: &mut VisualTestContext, view: &Entity<NoteView>, text: &str) {
    focus_title(cx, view);
    let key = secondary(cx);
    keys(cx, &format!("{key}-a"));
    if text.is_empty() {
        keys(cx, "backspace");
    } else {
        type_text(cx, text);
    }
}

fn replace_tags(cx: &mut VisualTestContext, view: &Entity<NoteView>, text: &str) {
    focus_tags(cx, view);
    let key = secondary(cx);
    keys(cx, &format!("{key}-a"));
    if text.is_empty() {
        keys(cx, "backspace");
    } else {
        type_text(cx, text);
    }
}

fn title_field(cx: &mut VisualTestContext, view: &Entity<NoteView>) -> String {
    view.read_with(cx, |v, cx| v.title_now(cx))
}

fn tags_field(cx: &mut VisualTestContext, view: &Entity<NoteView>) -> String {
    view.read_with(cx, |v, cx| v.tags_now(cx))
}

fn body(cx: &mut VisualTestContext, view: &Entity<NoteView>) -> String {
    view.read_with(cx, |v, cx| v.text_now(cx))
}

fn note_of(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> Arc<Note> {
    window.read_with(cx, |w, _| w.library().store.get(id).cloned()).expect("the note")
}

fn file_of(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> PathBuf {
    PathBuf::from(note_of(cx, window, id).file_path.as_deref().expect("a file"))
}

fn name_of(path: &Path) -> String {
    path.file_name().expect("a name").to_string_lossy().into_owned()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).expect("the file")
}

fn row_title(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> Option<String> {
    window.read_with(cx, |w, cx| {
        w.note_list().read(cx).rows().iter().find_map(|row| match &row.kind {
            RowKind::Note { note, .. } if note.id == id => Some(note.title.clone()),
            _ => None,
        })
    })
}

fn type_in_body(cx: &mut VisualTestContext, view: &Entity<NoteView>, text: &str) {
    let live = view.read_with(cx, |v, _| v.live_note().cloned()).expect("the note opens to edit");
    live.update(cx, |live, cx| {
        let end = live.text().len();
        live.set_selection(end..end, cx);
        live.type_text(text, cx);
    });
    cx.run_until_parked();
}

#[test]
fn a_title_never_holds_a_line_break() {
    assert_eq!(one_line("a\nb"), "a b");
    assert_eq!(one_line("a\r\nb\rc"), "a b c");
    assert_eq!(one_line("plain"), "plain");
}

#[test]
fn a_saved_text_reaches_the_editor_as_one_small_edit_that_keeps_the_caret() {
    let edit = edit_between("---\ntags: [a]\n---\nhello", "---\ntags: [a, b]\n---\nhello", &(21..21));
    assert_eq!(edit.range, 12..12);
    assert_eq!(edit.text, ", b");
    assert_eq!(edit.selection, 24..24, "a caret after the change moves with the text");
    let before = edit_between("abc", "abXc", &(1..1));
    assert_eq!(before.selection, 1..1, "a caret before the change stays");
    let emoji = edit_between("a🙂b", "a🙂🙂b", &(0..0));
    assert_eq!((emoji.range, emoji.text.as_str()), (5..5, "🙂"));
}

#[gpui_kit::test]
fn typing_a_new_title_renames_the_file_and_the_row_tab_and_window_follow(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let plan = f.note("Plan", "Plan\nflights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    let old = file_of(cx, &window, &plan);
    replace_title(cx, &view, "Trip");
    assert_eq!(window.read_with(cx, |w, cx| w.tab_title(0, cx)), Some("Trip".to_owned()), "the tab follows every key");
    assert_eq!(cx.window_title().as_deref(), Some("Trip - Notes"));
    assert!(old.exists(), "nothing is renamed before the pause");
    wait(cx, SAVE_PAUSE);
    let new = file_of(cx, &window, &plan);
    assert_eq!(name_of(&new), "Trip.md");
    assert!(!old.exists());
    assert_eq!(read(&new), "Plan\nflights");
    assert_eq!(note_of(cx, &window, &plan).title, "Trip");
    assert_eq!(row_title(cx, &window, &plan).as_deref(), Some("Trip"));
    assert_eq!(cx.window_title().as_deref(), Some("Trip - Notes"));
    assert_eq!(title_field(cx, &view), "Trip");
}

#[gpui_kit::test]
fn clearing_the_title_names_a_home_note_from_its_first_line(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let plan = f.note("Plan", "Groceries\nmilk");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    replace_title(cx, &view, "");
    wait(cx, SAVE_PAUSE);
    assert_eq!(note_of(cx, &window, &plan).title, "");
    assert_eq!(name_of(&file_of(cx, &window, &plan)), "Groceries.md");
    assert_eq!(title_field(cx, &view), "", "the field shows its placeholder");
    assert_eq!(window.read_with(cx, |w, cx| w.tab_title(0, cx)), Some("Groceries".to_owned()));
}

#[gpui_kit::test]
fn a_name_that_is_taken_or_refused_shows_the_title_the_vault_gave(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    f.vault_note("Taken", "x");
    let plan = f.vault_note("Plan", "y");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    replace_title(cx, &view, "Taken");
    wait(cx, SAVE_PAUSE);
    let saved = note_of(cx, &window, &plan).title.clone();
    assert_ne!(saved, "Taken", "the file name was taken");
    assert_eq!(title_field(cx, &view), saved, "the field shows the saved title");
    replace_title(cx, &view, "a/b:c");
    wait(cx, SAVE_PAUSE);
    let saved = note_of(cx, &window, &plan).title.clone();
    assert!(!saved.contains('/') && !saved.contains(':'), "{saved}");
    assert_eq!(title_field(cx, &view), saved);
    assert_eq!(name_of(&file_of(cx, &window, &plan)), format!("{saved}.md"));
}

#[gpui_kit::test]
fn capitals_long_titles_and_emoji_are_saved_as_typed(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let plan = f.note("Plan", "y");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    replace_title(cx, &view, "PLAN");
    wait(cx, SAVE_PAUSE);
    assert_eq!(note_of(cx, &window, &plan).title, "PLAN");
    assert_eq!(name_of(&file_of(cx, &window, &plan)), "PLAN.md");
    let long = format!("{}x", "word ".repeat(60).trim_end());
    assert_eq!(long.chars().count(), 300);
    replace_title(cx, &view, &long);
    wait(cx, SAVE_PAUSE);
    assert_eq!(title_field(cx, &view), note_of(cx, &window, &plan).title);
    assert!(file_of(cx, &window, &plan).exists());
    replace_title(cx, &view, "Trip 🌴 plan");
    wait(cx, SAVE_PAUSE);
    assert_eq!(note_of(cx, &window, &plan).title, "Trip 🌴 plan");
    assert_eq!(name_of(&file_of(cx, &window, &plan)), "Trip 🌴 plan.md");
}

#[gpui_kit::test]
fn typing_on_while_the_saved_title_comes_back_different_loses_no_key(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    f.vault_note("Taken", "x");
    let plan = f.vault_note("Plan", "y");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    replace_title(cx, &view, "Taken");
    view.update(cx, |v, cx| v.flush(cx));
    cx.simulate_input("!");
    cx.run_until_parked();
    assert!(title_field(cx, &view).ends_with('!'), "{}", title_field(cx, &view));
    wait(cx, SAVE_PAUSE);
    assert!(note_of(cx, &window, &plan).title.ends_with('!'));
    assert_eq!(title_field(cx, &view), note_of(cx, &window, &plan).title);
}

#[gpui_kit::test]
fn tags_are_added_removed_cleaned_and_saved_into_the_front_matter(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let plan = f.note("Plan", "Plan\nflights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    replace_tags(cx, &view, "work, travel");
    wait(cx, SAVE_PAUSE);
    assert_eq!(note_of(cx, &window, &plan).tags, vec!["work".to_owned(), "travel".to_owned()]);
    let file = file_of(cx, &window, &plan);
    assert!(read(&file).starts_with("---\ntags:"), "{}", read(&file));
    assert_eq!(body(cx, &view), read(&file), "the body shows the front matter the save wrote");
    replace_tags(cx, &view, "  work ,, work , home ");
    wait(cx, SAVE_PAUSE);
    assert_eq!(note_of(cx, &window, &plan).tags, vec!["work".to_owned(), "home".to_owned()]);
    replace_tags(cx, &view, "");
    wait(cx, SAVE_PAUSE);
    assert!(note_of(cx, &window, &plan).tags.is_empty());
    assert_eq!(body(cx, &view), read(&file));
    assert!(read(&file).ends_with("Plan\nflights"));
}

#[gpui_kit::test]
fn tags_typed_in_the_front_matter_reach_the_field(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let plan = f.note("Plan", "---\ntags: [a]\n---\nflights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    assert_eq!(tags_field(cx, &view), "a");
    let live = view.read_with(cx, |v, _| v.live_note().cloned()).expect("the note opens to edit");
    live.update(cx, |live, cx| {
        let at = live.text().find(']').expect("the tag list");
        live.set_selection(at..at, cx);
        live.type_text(", b", cx);
    });
    wait(cx, SAVE_PAUSE);
    assert_eq!(note_of(cx, &window, &plan).tags, vec!["a".to_owned(), "b".to_owned()]);
    assert_eq!(tags_field(cx, &view), "a, b");
}

#[gpui_kit::test]
fn a_library_note_without_a_file_keeps_its_tags_in_the_library(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let plan = f.note("Plan", "flights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    replace_tags(cx, &view, "work, travel");
    replace_title(cx, &view, "Trip");
    wait(cx, SAVE_PAUSE);
    let note = note_of(cx, &window, &plan);
    assert_eq!((note.title.as_str(), note.tags.clone(), note.body.as_str()), ("Trip", vec!["work".to_owned(), "travel".to_owned()], "flights"));
}

#[gpui_kit::test]
fn editing_tags_while_the_body_waits_to_save_saves_both(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let plan = f.note("Plan", "Plan\nflights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    type_in_body(cx, &view, " and a car");
    replace_tags(cx, &view, "travel");
    wait(cx, SAVE_PAUSE);
    let note = note_of(cx, &window, &plan);
    assert_eq!(note.tags, vec!["travel".to_owned()]);
    assert!(note.body.ends_with("Plan\nflights and a car"), "{}", note.body);
    assert_eq!(read(&file_of(cx, &window, &plan)), note.body);
}

#[gpui_kit::test]
fn leaving_the_tags_field_saves_at_once(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let plan = f.note("Plan", "flights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    replace_tags(cx, &view, "travel");
    keys(cx, "shift-tab");
    assert_eq!(note_of(cx, &window, &plan).tags, vec!["travel".to_owned()], "saved before the pause");
}

#[gpui_kit::test]
fn clicking_away_from_the_tags_field_saves_at_once(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let plan = f.note("Plan", "flights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    replace_tags(cx, &view, "travel");
    let title = cx.debug_bounds("note-title").expect("the title");
    cx.simulate_click(title.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(note_of(cx, &window, &plan).tags, vec!["travel".to_owned()], "saved before the pause");
}

#[gpui_kit::test]
fn a_rename_the_disk_refuses_keeps_the_old_file_and_the_typed_title(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let plan = f.note("Plan", "Plan\nflights");
    let other = f.note("Other", "Other");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    let old = file_of(cx, &window, &plan);
    f.refuse_moves(Some("Trip"));
    replace_title(cx, &view, "Trip");
    wait(cx, SAVE_PAUSE);
    assert!(old.exists());
    assert_eq!(note_of(cx, &window, &plan).title, "Plan");
    assert_eq!(view.read_with(cx, |v, _| v.save_state()), SaveState::Failed);
    assert!(view.read_with(cx, |v, _| v.save_error().map(str::to_owned)).is_some_and(|e| e.starts_with("Could not save: ")));
    assert_eq!(title_field(cx, &view), "Trip");
    open_note(cx, &window, &other);
    open_note(cx, &window, &plan);
    assert_eq!(title_field(cx, &view), "Trip", "the typed title comes back with the note");
    f.refuse_moves(None);
    wait(cx, SAVE_RETRY);
    assert_eq!(note_of(cx, &window, &plan).title, "Trip");
    assert_eq!(name_of(&file_of(cx, &window, &plan)), "Trip.md");
}

#[gpui_kit::test]
fn a_waiting_title_and_tags_reopen_with_the_note(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let plan = f.note("Plan", "flights");
    let other = f.note("Other", "x");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    f.faults.writes.store(true, Ordering::SeqCst);
    f.faults.appends.store(true, Ordering::SeqCst);
    replace_title(cx, &view, "Trip");
    replace_tags(cx, &view, "travel");
    wait(cx, SAVE_PAUSE);
    open_note(cx, &window, &other);
    open_note(cx, &window, &plan);
    assert_eq!((title_field(cx, &view), tags_field(cx, &view)), ("Trip".to_owned(), "travel".to_owned()));
    assert!(view.read_with(cx, |v, _| v.has_unsaved()));
    f.faults.writes.store(false, Ordering::SeqCst);
    f.faults.appends.store(false, Ordering::SeqCst);
    wait(cx, SAVE_RETRY);
    let note = note_of(cx, &window, &plan);
    assert_eq!((note.title.as_str(), note.tags.clone()), ("Trip", vec!["travel".to_owned()]));
}

#[gpui_kit::test]
fn a_trashed_locked_or_read_only_note_takes_no_title_or_tags(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let trashed = f.note("Gone", "x");
    let locked = f.note("Secret", "x");
    f.with(|store| store.trash(&trashed).expect("trash"));
    f.lock(&locked);
    let (cx, window) = window_on(cx, f.opened());
    for id in [&trashed, &locked] {
        let view = open_note(cx, &window, id);
        let before = (title_field(cx, &view), tags_field(cx, &view));
        focus_title(cx, &view);
        type_text(cx, "zz");
        focus_tags(cx, &view);
        type_text(cx, "zz");
        assert_eq!(
            (title_field(cx, &view), tags_field(cx, &view)),
            before,
            "notes-app lets a locked note's title change; the ticket keeps both fields read only, since a locked note's file must not be renamed while its text is sealed"
        );
    }
}

#[gpui_kit::test]
fn a_read_only_library_takes_no_title_or_tags(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let plan = f.note("Plan", "x");
    let (cx, window) = window_on(cx, open_read_only(&f.data));
    let view = open_note(cx, &window, &plan);
    focus_title(cx, &view);
    type_text(cx, "zz");
    focus_tags(cx, &view);
    type_text(cx, "zz");
    assert_eq!((title_field(cx, &view), tags_field(cx, &view)), ("Plan".to_owned(), String::new()));
}

#[gpui_kit::test]
fn a_pasted_line_break_becomes_a_space_and_the_title_still_saves(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let plan = f.note("Plan", "flights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    focus_title(cx, &view);
    let key = secondary(cx);
    keys(cx, &format!("{key}-a"));
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("Trip\nto Lisbon".to_owned()));
    keys(cx, &format!("{key}-v"));
    assert_eq!(title_field(cx, &view), "Trip to Lisbon");
    wait(cx, SAVE_PAUSE);
    assert_eq!(note_of(cx, &window, &plan).title, "Trip to Lisbon", "the paste alone saves");
    type_text(cx, "!");
    assert_eq!(title_field(cx, &view), "Trip to Lisbon!", "the caret stays at the end");
    wait(cx, SAVE_PAUSE);
    assert_eq!(note_of(cx, &window, &plan).title, "Trip to Lisbon!");
    focus_title(cx, &view);
    keys(cx, "shift-enter");
    assert_eq!(title_field(cx, &view), "Trip to Lisbon!", "Shift+Enter adds no line either");
}

#[gpui_kit::test]
fn a_title_saved_under_another_name_never_reaches_the_next_note(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let taken = f.vault_note("Taken", "x");
    let plan = f.vault_note("Plan", "y");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    replace_title(cx, &view, "Taken");
    open_note(cx, &window, &taken);
    assert_eq!(title_field(cx, &view), "Taken", "the other note keeps its own title");
    assert_ne!(note_of(cx, &window, &plan).title, "Taken");
    assert_eq!(note_of(cx, &window, &taken).title, "Taken");
}

#[gpui_kit::test]
fn tags_typed_and_then_body_typing_at_once_keep_both(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let plan = f.note("Plan", "Plan\nflights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    replace_tags(cx, &view, "travel");
    assert!(body(cx, &view).starts_with("---\ntags:"), "the tags go into the front matter at once: {}", body(cx, &view));
    type_in_body(cx, &view, " and a car");
    wait(cx, SAVE_PAUSE);
    let note = note_of(cx, &window, &plan);
    assert_eq!(note.tags, vec!["travel".to_owned()]);
    assert!(note.body.ends_with("Plan\nflights and a car"), "{}", note.body);
    assert_eq!(tags_field(cx, &view), "travel");
}

#[gpui_kit::test]
fn a_waiting_body_reopens_with_the_tags_of_its_front_matter(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let plan = f.note("Plan", "---\ntags: [a]\n---\nflights");
    let other = f.note("Other", "x");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    f.faults.file_writes.store(true, Ordering::SeqCst);
    let live = view.read_with(cx, |v, _| v.live_note().cloned()).expect("the note opens to edit");
    live.update(cx, |live, cx| {
        let at = live.text().find(']').expect("the tag list");
        live.set_selection(at..at, cx);
        live.type_text(", b", cx);
    });
    wait(cx, SAVE_PAUSE);
    open_note(cx, &window, &other);
    open_note(cx, &window, &plan);
    assert_eq!(tags_field(cx, &view), "a, b", "the field agrees with the waiting body");
    f.faults.file_writes.store(false, Ordering::SeqCst);
    wait(cx, SAVE_RETRY);
    assert_eq!(note_of(cx, &window, &plan).tags, vec!["a".to_owned(), "b".to_owned()]);
}

#[gpui_kit::test]
fn the_tags_field_is_left_alone_while_it_has_focus(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let plan = f.note("Plan", "---\ntags: [idea, work]\n---\nflights #idea");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    assert_eq!(tags_field(cx, &view), "idea, work");
    focus_tags(cx, &view);
    let key = secondary(cx);
    keys(cx, &format!("{key}-a"));
    type_text(cx, "work");
    wait(cx, SAVE_PAUSE);
    assert_eq!(tags_field(cx, &view), "work", "no reset under the caret while typing");
    type_text(cx, ", home");
    assert_eq!(tags_field(cx, &view), "work, home");
}

#[gpui_kit::test]
fn shift_tab_in_the_title_stays_in_the_title(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let plan = f.note("Plan", "flights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    focus_title(cx, &view);
    keys(cx, "shift-tab");
    let title = view.read_with(cx, |v, cx| gpui_kit::Focusable::focus_handle(v.title_field().read(cx), cx));
    assert!(
        cx.update(|window, _| title.is_focused(window)),
        "notes-app's browser moves Shift+Tab to the control before the title; the port has no such focus order, so the title keeps focus and the key types nothing"
    );
    assert_eq!(title_field(cx, &view), "Plan");
}

#[gpui_kit::test]
fn undo_in_the_title_undoes_the_title_and_not_the_body(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let plan = f.note("Plan", "flights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    type_in_body(cx, &view, " and a car");
    wait(cx, SAVE_PAUSE);
    focus_title(cx, &view);
    keys(cx, "end");
    type_text(cx, "s");
    assert_eq!(title_field(cx, &view), "Plans");
    let key = secondary(cx);
    keys(cx, &format!("{key}-z"));
    assert_eq!(title_field(cx, &view), "Plan");
    assert_eq!(body(cx, &view), "flights and a car");
}

#[gpui_kit::test]
fn enter_goes_to_the_body_and_tab_walks_title_tags_body(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let plan = f.note("Plan", "flights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    let focused = |cx: &mut VisualTestContext, view: &Entity<NoteView>| {
        view.read_with(cx, |v, cx| {
            let title = gpui_kit::Focusable::focus_handle(v.title_field().read(cx), cx);
            let tags = gpui_kit::Focusable::focus_handle(v.tags_field().read(cx), cx);
            let live = v.live_note().map(|l| gpui_kit::Focusable::focus_handle(l.read(cx), cx));
            (title, tags, live)
        })
    };
    focus_title(cx, &view);
    keys(cx, "tab");
    let (title, tags, live) = focused(cx, &view);
    assert!(cx.update(|window, _| tags.is_focused(window)), "Tab goes from the title to the tags");
    keys(cx, "shift-tab");
    assert!(cx.update(|window, _| title.is_focused(window)), "Shift+Tab goes back to the title");
    keys(cx, "tab tab");
    let live = live.expect("the body edits");
    assert!(cx.update(|window, _| live.is_focused(window)), "Tab from the tags goes to the body");
    focus_title(cx, &view);
    keys(cx, "enter");
    assert!(cx.update(|window, _| live.is_focused(window)), "Enter in the title goes to the body");
    assert_eq!(title_field(cx, &view), "Plan", "Enter adds no line to the title");
    focus_tags(cx, &view);
    keys(cx, "enter");
    assert!(cx.update(|window, _| live.is_focused(window)), "Enter in the tags goes to the body");
}

#[gpui_kit::test]
fn a_click_on_the_title_places_the_caret_without_selecting_it(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let plan = f.note("Plan", "flights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    let title = cx.debug_bounds("note-title").expect("the title");
    cx.simulate_click(title.center(), Modifiers::none());
    cx.run_until_parked();
    let selected = view.read_with(cx, |v, cx| v.title_field().read(cx).selected_range());
    assert!(selected.is_empty(), "{selected:?}");
}

#[gpui_kit::test]
fn a_disk_conflict_keeps_the_typed_title_and_tags_in_the_copy(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let plan = f.note("Plan", "Plan\nflights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    let path = file_of(cx, &window, &plan);
    type_in_body(cx, &view, " and a car");
    replace_title(cx, &view, "Trip");
    replace_tags(cx, &view, "travel");
    std::fs::write(&path, "Plan\nhotel booked by phone").expect("their edit");
    let file = std::fs::OpenOptions::new().write(true).open(&path).expect("open");
    file.set_modified(SystemTime::now() + Duration::from_secs(5)).expect("a newer time");
    wait(cx, SAVE_PAUSE);
    let copy = window.read_with(cx, |w, _| w.library().store.library.notes.iter().find(|n| n.title.contains("(conflict ")).cloned()).expect("a conflict copy");
    assert!(copy.title.starts_with("Trip (conflict "), "{}", copy.title);
    assert_eq!(copy.tags, vec!["travel".to_owned()]);
    assert!(copy.body.ends_with("Plan\nflights and a car"));
    let original = note_of(cx, &window, &plan);
    assert_eq!((original.title.as_str(), original.body.as_str()), ("Plan", "Plan\nhotel booked by phone"));
    assert_eq!(title_field(cx, &view), "Plan", "the field shows the note as it is on disk");
}

#[gpui_kit::test]
fn a_second_conflict_moves_the_newer_title_and_tags_into_the_same_copy(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let plan = f.note("Plan", "Plan\nflights");
    let (cx, window) = window_on(cx, f.opened());
    let view = open_note(cx, &window, &plan);
    let path = file_of(cx, &window, &plan);
    type_in_body(cx, &view, " and a car");
    replace_title(cx, &view, "Trip");
    std::fs::write(&path, "Plan\nhotel booked by phone").expect("their edit");
    let file = std::fs::OpenOptions::new().write(true).open(&path).expect("open");
    file.set_modified(SystemTime::now() + Duration::from_secs(5)).expect("a newer time");
    f.faults.byte_reads.store(true, Ordering::SeqCst);
    wait(cx, SAVE_PAUSE);
    replace_title(cx, &view, "Voyage");
    replace_tags(cx, &view, "travel");
    wait(cx, SAVE_PAUSE);
    f.faults.byte_reads.store(false, Ordering::SeqCst);
    wait(cx, SAVE_RETRY);
    let copies: Vec<Arc<Note>> = window.read_with(cx, |w, _| w.library().store.library.notes.iter().filter(|n| n.title.contains("(conflict ")).cloned().collect());
    assert_eq!(copies.len(), 1, "{:?}", copies.iter().map(|n| n.title.clone()).collect::<Vec<_>>());
    assert!(copies[0].title.starts_with("Voyage (conflict "), "{}", copies[0].title);
    assert_eq!(copies[0].tags, vec!["travel".to_owned()]);
    assert!(copies[0].body.ends_with("Plan\nflights and a car"));
}

#[derive(Debug, Clone)]
enum Step {
    Title(String),
    Tags(String),
    Body(String),
    Wait(u64),
    Switch,
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let word = proptest::sample::select(vec!["Plan", "trip", "a", "b", "work", "home", "x y", "🙂", "", "Taken"]);
    let step = prop_oneof![
        word.clone().prop_map(|w| Step::Title(w.to_owned())),
        proptest::collection::vec(word.clone(), 0..3).prop_map(|w| Step::Tags(w.join(", "))),
        word.prop_map(|w| Step::Body(format!(" {w}"))),
        (0u64..600).prop_map(Step::Wait),
        Just(Step::Switch),
    ];
    proptest::collection::vec(step, 1..10)
}

#[gpui_kit::test]
fn whatever_the_edits_and_their_timing_the_disk_ends_up_as_the_fields_show(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    f.note("Taken", "Taken\nx");
    let other = f.note("Other", "Other\nx");
    let ids: Vec<String> = (0..24)
        .map(|i| if i % 2 == 0 { f.note(&format!("Note {i}"), &format!("Note {i}\nbody")) } else { f.note(&format!("Note {i}"), &format!("---\ntags: [t{i}]\n---\nNote {i}")) })
        .collect();
    let (cx, window) = window_on(cx, f.opened());
    let mut runner = TestRunner::new(Config { rng_seed: RngSeed::Fixed(0x2026_1229), failure_persistence: None, ..Config::default() });
    for id in &ids {
        let plan = steps().new_tree(&mut runner).expect("steps").current();
        let view = open_note(cx, &window, id);
        for step in &plan {
            match step {
                Step::Title(text) => replace_title(cx, &view, text),
                Step::Tags(text) => replace_tags(cx, &view, text),
                Step::Body(text) => type_in_body(cx, &view, text),
                Step::Wait(ms) => wait(cx, Duration::from_millis(*ms)),
                Step::Switch => {
                    open_note(cx, &window, &other);
                    open_note(cx, &window, id);
                }
            }
        }
        view.update(cx, |v, cx| v.flush(cx));
        cx.run_until_parked();
        let note = note_of(cx, &window, id);
        assert_eq!(title_field(cx, &view), note.title, "{plan:?}");
        assert_eq!(notes_core::text::parse_tags(&tags_field(cx, &view)), note.tags, "{plan:?}");
        assert_eq!(body(cx, &view), note.body, "{plan:?}");
        assert_eq!(read(&file_of(cx, &window, id)), note.body, "{plan:?}");
    }
}
