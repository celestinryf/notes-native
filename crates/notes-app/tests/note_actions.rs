use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, px, size};
use notes_app::band::Os;
use notes_app::commands::{self, Chord, Facts};
use notes_app::library::{OpenLibrary, open};
use notes_app::menu::{MenuItem, step};
use notes_app::note_menu::{
    DUPLICATED, MenuFacts, PINNED, TrashSide, UNPINNED, copied_message, file_manager_name, menu_groups, opens_itself, shown_instead, system_bin, trash_label, trashed_message,
};
use notes_app::read_only::ReadOnlyDisk;
use notes_app::window::{FileCall, NOT_COPIED, NOT_MOVED, NotesWindow};
use notes_core::disk::{Disk, Entry, EntryKind, RealDisk, Stamp};
use notes_core::recycle_bin::{Bin, Recycled};
use notes_core::store::{LinkOpts, NoteInput, Store};
use serde_json::json;

const NOW: i64 = 1_797_724_800_000;
const PRIMARY: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

const VAULT_FILE: TrashSide = TrashSide { vault_id: Some("v-home"), file_path: Some("C:/Notes/Plan.md") };
const PLAIN_NOTE: TrashSide = TrashSide { vault_id: None, file_path: None };
const LINKED_FILE: TrashSide = TrashSide { vault_id: None, file_path: Some("C:/elsewhere/report.md") };
const NOTES_TRASH: TrashSide = TrashSide { vault_id: Some("v-home"), file_path: Some("C:/Notes/.trash/Plan.md") };
const IN_BIN: TrashSide = TrashSide { vault_id: Some("v-home"), file_path: Some("C:/$Recycle.Bin/S-1/Plan.md") };
const IN_MAC_TRASH: TrashSide = TrashSide { vault_id: Some("v-home"), file_path: Some("/Users/ana/.Trash/Plan.md") };

#[test]
fn the_trash_label_names_the_system_bin_only_where_notes_uses_one() {
    assert_eq!(trash_label(VAULT_FILE, Some("Recycle Bin")), "Move to Recycle Bin");
    assert_eq!(trash_label(VAULT_FILE, Some("Trash")), "Move to Trash", "a Mac moves the file to its Trash");
    assert_eq!(trash_label(VAULT_FILE, None), "Move to trash", "with no system bin, Notes keeps the file in its own trash");
    for bin in [Some("Recycle Bin"), Some("Trash"), None] {
        assert_eq!(trash_label(PLAIN_NOTE, bin), "Move to trash", "{bin:?}");
        assert_eq!(trash_label(LINKED_FILE, bin), "Remove from Notes", "{bin:?}");
    }
}

#[test]
fn the_trashed_message_tells_where_the_note_went_and_names_the_bin_of_this_system() {
    assert_eq!(trashed_message(VAULT_FILE, Some(NOTES_TRASH), "Plan", Some("Recycle Bin")), "Moved \"Plan\" to Notes' Trash. It could not go to the Recycle Bin.");
    assert_eq!(trashed_message(VAULT_FILE, Some(NOTES_TRASH), "Plan", Some("Trash")), "Moved \"Plan\" to Notes' Trash. It could not go to the Trash.");
    assert_eq!(trashed_message(VAULT_FILE, Some(NOTES_TRASH), "Plan", None), "Moved \"Plan\" to trash");
    assert_eq!(trashed_message(VAULT_FILE, Some(IN_BIN), "Plan", Some("Recycle Bin")), "Moved \"Plan\" to the Recycle Bin");
    assert_eq!(trashed_message(VAULT_FILE, Some(IN_MAC_TRASH), "Plan", Some("Trash")), "Moved \"Plan\" to the Trash");
    assert_eq!(trashed_message(VAULT_FILE, None, "Plan", Some("Trash")), "Sent \"Plan\" to the Trash. Restore it from there if you need it back.");
    assert_eq!(trashed_message(VAULT_FILE, None, "Plan", Some("Recycle Bin")), "Sent \"Plan\" to the Recycle Bin. Restore it from there if you need it back.");
    assert_eq!(trashed_message(PLAIN_NOTE, Some(PLAIN_NOTE), "Plan", None), "Moved \"Plan\" to trash");
    assert_eq!(trashed_message(LINKED_FILE, None, "Plan", Some("Trash")), "Removed \"Plan\" from Notes. The file is still on disk.");
}

#[test]
fn the_trashed_message_cuts_a_long_title_at_thirty_characters() {
    let long = "A title that runs on far past thirty characters";
    let message = trashed_message(PLAIN_NOTE, Some(PLAIN_NOTE), long, None);
    assert!(message.starts_with("Moved \"A title that runs on far past"), "{message}");
    assert!(!message.contains("thirty characters"), "{message}");
}

#[test]
fn each_system_gets_its_own_bin_and_file_manager_names() {
    assert_eq!(system_bin(Os::Windows), Some("Recycle Bin"));
    assert_eq!(system_bin(Os::MacOs), Some("Trash"));
    assert_eq!(system_bin(Os::Linux), None);
    assert_eq!(file_manager_name(Os::Windows), "Explorer");
    assert_eq!(file_manager_name(Os::MacOs), "Finder");
    assert_eq!(file_manager_name(Os::Linux), "folder");
    assert_eq!(trash_label(VAULT_FILE, system_bin(Os::Windows)), "Move to Recycle Bin");
    assert_eq!(trash_label(VAULT_FILE, system_bin(Os::MacOs)), "Move to Trash");
    assert_eq!(trash_label(VAULT_FILE, system_bin(Os::Linux)), "Move to trash");
    assert_eq!(shown_instead(Os::Windows), "Could not open: Shown in Explorer instead: Notes only opens documents and media itself.");
    assert_eq!(shown_instead(Os::Linux), "Could not open: Shown in folder instead: Notes only opens documents and media itself.");
}

#[test]
fn only_documents_and_media_open_and_anything_that_runs_is_shown_instead() {
    for name in ["setup.exe", "Desktop.lnk", "site.url", "script.js", "report.pdf.exe", "report.exe.", "RUN.BAT", "C:/a/b/tool.ps1", "noextension"] {
        assert!(!opens_itself(name), "{name} must never be opened");
    }
    for name in ["Plan.md", "report.pdf", "REPORT.PDF", "/home/ana/photo.jpeg", "C:\\Users\\ana\\song.mp3", "a.pdf.", "a.pdf "] {
        assert!(opens_itself(name), "{name} opens in its app");
    }
}

#[test]
fn copied_text_is_cut_at_eighty_characters() {
    assert_eq!(copied_message("Plan.md"), "Copied Plan.md");
    let long = "C:/Users/ana/Documents/A folder with a long name/Another folder with a long name/Plan.md";
    let message = copied_message(long);
    assert!(message.len() < long.len() + "Copied ".len(), "{message}");
    assert!(message.starts_with("Copied C:/Users/ana/Documents/"), "{message}");
}

fn ids(groups: &[Vec<MenuItem>]) -> Vec<Vec<&'static str>> {
    groups.iter().map(|group| group.iter().map(|item| item.id).collect()).collect()
}

fn note_facts() -> MenuFacts {
    MenuFacts { trashed: false, writable: true, pinned: false, from_band: false, vault_id: None, file_path: None, history: true, shares_text: true, keep_out: Some(false) }
}

#[test]
fn the_menu_follows_notes_apps_order_and_splits_into_groups() {
    let file = MenuFacts { vault_id: Some("v".into()), file_path: Some("/notes/Plan.md".into()), ..note_facts() };
    assert_eq!(
        ids(&menu_groups(&file, Os::Windows)),
        vec![
            vec!["pinBtn", "historyBtn", "historyKeepBtn", "duplicateBtn", "copyNameBtn", "copyPathBtn"],
            vec!["fileRevealBtn", "fileOpenBtn"],
            vec!["share-html"],
            vec!["deleteBtn"]
        ]
    );
    assert_eq!(ids(&menu_groups(&note_facts(), Os::Windows)), vec![vec!["pinBtn", "historyBtn", "historyKeepBtn", "duplicateBtn"], vec!["share-html"], vec!["deleteBtn"]]);
    let labels: Vec<String> = menu_groups(&file, Os::Windows).into_iter().flatten().map(|item| item.label).collect();
    assert_eq!(
        labels,
        [
            "Pin to the top",
            "Earlier versions…",
            "Keep out of history",
            "Duplicate",
            "Copy file name",
            "Copy path",
            "Show in Explorer",
            "Open in default app",
            "Save as HTML…",
            "Move to Recycle Bin"
        ]
    );
    let mac: Vec<String> = menu_groups(&file, Os::MacOs).into_iter().flatten().map(|item| item.label).collect();
    assert!(mac.contains(&"Show in Finder".to_owned()) && mac.contains(&"Move to Trash".to_owned()), "{mac:?}");
    let linux: Vec<String> = menu_groups(&file, Os::Linux).into_iter().flatten().map(|item| item.label).collect();
    assert!(linux.contains(&"Show in folder".to_owned()) && linux.contains(&"Move to trash".to_owned()), "{linux:?}");
    let band = MenuFacts { from_band: true, ..file };
    assert_eq!(
        ids(&menu_groups(&band, Os::Windows))[0],
        vec!["historyBtn", "historyKeepBtn", "duplicateBtn", "copyNameBtn", "copyPathBtn"],
        "the star sits beside the button, so its menu has no pin row"
    );
}

#[test]
fn only_the_trash_row_is_the_danger_row_and_shortcuts_follow_the_system() {
    let groups = menu_groups(&note_facts(), Os::MacOs);
    let danger: Vec<&str> = groups.iter().flatten().filter(|item| item.danger).map(|item| item.id).collect();
    assert_eq!(danger, ["deleteBtn"]);
    let keys = |id: &str| groups.iter().flatten().find(|item| item.id == id).map(|item| item.keys.clone()).unwrap_or_default();
    assert_ne!(keys("pinBtn"), "Ctrl+D", "a Mac shows its own modifier");
    assert_eq!(menu_groups(&note_facts(), Os::Windows).into_iter().flatten().find(|i| i.id == "deleteBtn").map(|i| i.keys), Some("Ctrl+Shift+Del".to_owned()));
}

#[test]
fn rows_that_would_change_the_note_are_gone_in_the_trash_and_in_a_read_only_library() {
    let file = MenuFacts { vault_id: Some("v".into()), file_path: Some("/notes/Plan.md".into()), ..note_facts() };
    let trashed = MenuFacts { trashed: true, history: false, keep_out: None, ..file.clone() };
    assert_eq!(ids(&menu_groups(&trashed, Os::Windows)), vec![vec!["restoreBtn"], vec!["destroyBtn"]], "a trashed row can only come back or go for good");
    assert!(menu_groups(&MenuFacts { from_band: true, ..trashed.clone() }, Os::Windows).is_empty(), "the band has both as buttons, so it has no menu");
    assert!(menu_groups(&MenuFacts { writable: false, ..trashed }, Os::Windows).is_empty());
    let read_only = ids(&menu_groups(&MenuFacts { writable: false, keep_out: None, ..file }, Os::Windows));
    assert_eq!(read_only, vec![vec!["historyBtn", "copyNameBtn", "copyPathBtn"], vec!["fileRevealBtn", "fileOpenBtn"], vec!["share-html"]]);
}

#[test]
fn keep_out_names_what_pressing_it_does() {
    let on = menu_groups(&MenuFacts { keep_out: Some(true), ..note_facts() }, Os::Windows);
    let row = on.iter().flatten().find(|item| item.id == "historyKeepBtn").expect("the row");
    assert_eq!((row.label.as_str(), row.icon), ("Record in history again", "icons/eye.svg"));
    let pinned = menu_groups(&MenuFacts { pinned: true, ..note_facts() }, Os::Windows);
    assert_eq!(pinned.iter().flatten().find(|item| item.id == "pinBtn").map(|item| item.label.as_str()), Some("Unpin"));
}

#[test]
fn arrow_keys_wrap_and_home_and_end_jump() {
    assert_eq!(step(None, 4, "down"), Some(0));
    assert_eq!(step(None, 4, "up"), Some(3));
    assert_eq!(step(Some(0), 4, "down"), Some(1));
    assert_eq!(step(Some(3), 4, "down"), Some(0));
    assert_eq!(step(Some(0), 4, "up"), Some(3));
    assert_eq!(step(Some(2), 4, "home"), Some(0));
    assert_eq!(step(Some(1), 4, "end"), Some(3));
    assert_eq!(step(Some(1), 4, "x"), Some(1));
    assert_eq!(step(None, 0, "down"), None);
}

#[test]
fn the_new_commands_use_notes_apps_ids_titles_and_shortcuts() {
    let facts = Facts { pinned: Some(false), note_changes: true, note_file: true, trash_label: "Move to Recycle Bin".into(), file_manager: "Explorer", ..Facts::default() };
    let titles: Vec<(String, String)> = commands::commands(&facts).into_iter().filter(|c| c.group == "This note").map(|c| (c.id, c.title)).collect();
    for (id, title) in [
        ("pinBtn", "Pin to the top"),
        ("duplicateBtn", "Duplicate"),
        ("copyNameBtn", "Copy file name"),
        ("copyPathBtn", "Copy path"),
        ("fileRevealBtn", "Show in Explorer"),
        ("fileOpenBtn", "Open in default app"),
        ("deleteBtn", "Move to Recycle Bin"),
    ] {
        assert!(titles.contains(&(id.to_owned(), title.to_owned())), "{id} {title} in {titles:?}");
    }
    let pinned = Facts { pinned: Some(true), ..facts };
    assert_eq!(commands::lookup("pinBtn", &pinned).map(|(c, _)| c.title), Some("Unpin".to_owned()));
    let none = commands::commands(&Facts::default());
    assert!(none.iter().all(|c| !["pinBtn", "duplicateBtn", "copyNameBtn", "copyPathBtn", "fileRevealBtn", "fileOpenBtn", "deleteBtn"].contains(&c.id.as_str())));
    let chord = |shift| Chord { secondary: true, shift, alt: false };
    assert_eq!(commands::keyed("d", chord(false)), Some("pinBtn"));
    assert_eq!(commands::keyed("delete", chord(true)), Some("deleteBtn"));
    assert_eq!(commands::keyed("delete", chord(false)), None);
}

struct KeepBin;

impl Bin for KeepBin {
    fn recycle(&self, _: &str) -> Recycled {
        Recycled::Kept
    }

    fn name(&self) -> &'static str {
        "Recycle Bin"
    }
}

struct GoneBin;

impl Bin for GoneBin {
    fn recycle(&self, file_path: &str) -> Recycled {
        std::fs::remove_file(file_path).expect("the file leaves");
        Recycled::Sent { from: file_path.to_owned(), bin_path: None }
    }

    fn name(&self) -> &'static str {
        "Recycle Bin"
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    data: PathBuf,
    root: PathBuf,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Library,
    Home,
}

impl Fixture {
    fn new(kind: Kind) -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let data = dir.path().join("data");
        let root = dir.path().to_path_buf();
        let mut store = Store::new(&data).load();
        if kind == Kind::Home {
            store.add_home_vault(&root.join("Notes").to_string_lossy()).expect("a home folder");
        }
        drop(store);
        Self { _dir: dir, data, root }
    }

    fn with(&self, change: impl FnOnce(&mut Store, &Path) -> String) -> String {
        let mut store = Store::new(&self.data).load().with_clock(Arc::new(|| NOW));
        change(&mut store, &self.root)
    }

    fn note(&self, title: &str, body: &str) -> String {
        self.with(|store, _| store.create(NoteInput { title: Some(title.into()), body: Some(body.into()), ..NoteInput::default() }).expect("a note").id.clone())
    }

    fn in_folder(&self, folder: &str, title: &str, body: &str) -> String {
        self.with(|store, _| {
            let folder = store.create_folder(folder, None).expect("a folder").id;
            store.create(NoteInput { title: Some(title.into()), body: Some(body.into()), folder_id: Some(folder), ..NoteInput::default() }).expect("a note").id.clone()
        })
    }

    fn vault_note(&self, title: &str, body: &str) -> String {
        self.with(|store, root| {
            let dir = root.join("Work");
            std::fs::create_dir_all(&dir).expect("the vault folder");
            let vault = store.add_vault(&json!({ "path": dir.to_string_lossy(), "name": "Work" })).expect("a vault");
            let folder = store.vault_root_folder(&vault.id).expect("its folder").id.clone();
            store.create_vault_note(&folder, NoteInput { title: Some(title.into()), body: Some(body.into()), ..NoteInput::default() }).expect("a vault note").id.clone()
        })
    }

    fn linked(&self, name: &str, body: &str) -> String {
        self.with(|store, root| {
            let path = root.join("elsewhere").join(name);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
            std::fs::write(&path, body).expect("the file");
            store.link_file(&path.to_string_lossy(), LinkOpts::default()).expect("a linked note").id.clone()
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

    fn open_with(&self, bin: Arc<dyn Bin>) -> OpenLibrary {
        let mut opened = open(&self.data, false);
        let store = std::mem::replace(&mut opened.store, Store::new(&self.data));
        opened.store = store.with_clock(Arc::new(|| NOW)).with_bin(bin);
        opened
    }

    fn writable(&self) -> OpenLibrary {
        self.open_with(Arc::new(KeepBin))
    }
}

type Files = Rc<RefCell<Vec<FileCall>>>;

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary, os: Os) -> (&mut VisualTestContext, Entity<NotesWindow>, Files) {
    sized(cx, opened, os, (1100.0, 720.0))
}

fn sized(cx: &mut TestAppContext, opened: OpenLibrary, os: Os, (w, h): (f32, f32)) -> (&mut VisualTestContext, Entity<NotesWindow>, Files) {
    cx.update(gpui_kit::init);
    let files: Files = Rc::new(RefCell::new(Vec::new()));
    let seen = files.clone();
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx).for_os(os).with_file_calls(move |call, _| seen.borrow_mut().push(call)));
    cx.simulate_resize(size(px(w), px(h)));
    cx.run_until_parked();
    (cx, view, files)
}

fn open_note(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str, new_tab: bool) {
    window.update_in(cx, |w, window, cx| w.open_note(id, new_tab, window, cx));
    cx.run_until_parked();
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

fn right_click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_mouse_down(bounds.center(), MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(bounds.center(), MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
}

fn press(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(&keys.replace("primary", PRIMARY));
    cx.run_until_parked();
}

fn toast(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<(String, Option<String>)> {
    window.read_with(cx, |w, cx| {
        let toast = w.toast().read(cx);
        toast.message().map(|m| (m.to_owned(), toast.action_label().map(str::to_owned)))
    })
}

fn note(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> Option<Arc<notes_core::model::Note>> {
    window.read_with(cx, |w, _| w.library().store.get(id).cloned())
}

fn tabs(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> (Vec<Option<String>>, usize) {
    window.read_with(cx, |w, _| (w.tabs().ids().to_vec(), w.tabs().at()))
}

fn menu_ids(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Vec<&'static str> {
    window.read_with(cx, |w, cx| w.note_menu().read(cx).ids())
}

fn menu_open(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> bool {
    window.read_with(cx, |w, cx| w.note_menu().read(cx).is_open())
}

fn choose(cx: &mut VisualTestContext, id: &str) {
    click(cx, leak(format!("menu-item-{id}")));
}

#[gpui_kit::test]
fn the_star_in_the_band_pins_the_open_note_and_fills_in(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let id = f.note("Plan", "Four beds.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    open_note(cx, &window, &id, false);
    let star = cx.debug_bounds("pin-button").expect("the star");
    let bot = cx.debug_bounds("bot-button").expect("the bot button");
    let more = cx.debug_bounds("more-button").expect("the more button");
    assert_eq!((star.size.width, star.size.height), (px(32.0), px(27.0)));
    assert_eq!((bot.left() - star.right(), more.left() - bot.right()), (px(4.0), px(4.0)), "band buttons sit 4 apart");
    click(cx, "pin-button");
    assert!(note(cx, &window, &id).is_some_and(|n| n.pinned));
    assert_eq!(toast(cx, &window), Some((PINNED.to_owned(), None)));
    click(cx, "pin-button");
    assert!(note(cx, &window, &id).is_some_and(|n| !n.pinned));
    assert_eq!(toast(cx, &window), Some((UNPINNED.to_owned(), None)));
}

#[gpui_kit::test]
fn the_more_button_opens_the_menu_below_it_and_runs_a_row(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let id = f.note("Plan", "Four beds.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    open_note(cx, &window, &id, false);
    click(cx, "more-button");
    assert!(menu_open(cx, &window));
    let button = cx.debug_bounds("more-button").expect("the button");
    let menu = cx.debug_bounds("menu").expect("the menu");
    let band = cx.debug_bounds("band").expect("the band");
    assert_eq!(menu.top(), band.bottom() + px(4.0), "the menu opens 4 below the band, clear of its hairline");
    assert!(menu.top() >= button.bottom(), "the menu opens below the button");
    assert!((menu.right() - button.right()).abs() < px(1.0), "the menu lines up with the button's right edge");
    assert_eq!(menu_ids(cx, &window), ["historyBtn", "historyKeepBtn", "duplicateBtn", "share-html", "deleteBtn"]);
    assert!(cx.debug_bounds("menu-line-1").is_some(), "a hairline splits the groups");
    let before = window.read_with(cx, |w, _| w.library().store.library.notes.len());
    choose(cx, "duplicateBtn");
    assert!(!menu_open(cx, &window));
    assert_eq!(window.read_with(cx, |w, _| w.library().store.library.notes.len()), before + 1);
    click(cx, "more-button");
    click(cx, "more-button");
    assert!(!menu_open(cx, &window), "a second press closes the menu");
}

#[gpui_kit::test]
fn ctrl_d_pins_and_ctrl_shift_delete_trashes(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let id = f.note("Plan", "Four beds.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    open_note(cx, &window, &id, false);
    press(cx, "primary-d");
    assert!(note(cx, &window, &id).is_some_and(|n| n.pinned));
    press(cx, "primary-shift-delete");
    assert!(note(cx, &window, &id).is_some_and(|n| n.is_trashed()));
}

#[gpui_kit::test]
fn a_right_click_on_a_note_that_is_not_open_acts_on_that_note_and_does_not_open_it(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let open_id = f.note("Plan", "Four beds.");
    let other = f.note("Groceries", "Milk.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    open_note(cx, &window, &open_id, false);
    right_click(cx, leak(format!("row-n:{other}")));
    assert!(menu_open(cx, &window));
    assert_eq!(window.read_with(cx, |w, _| w.menu_note().map(str::to_owned)), Some(other.clone()));
    assert_eq!(tabs(cx, &window).0, vec![Some(open_id.clone())], "the right-click does not open the note");
    assert_eq!(window.read_with(cx, |w, cx| w.note_list().read(cx).menu_for().map(str::to_owned)), Some(other.clone()), "the row the menu is for is marked");
    choose(cx, "pinBtn");
    assert_eq!(window.read_with(cx, |w, cx| w.note_list().read(cx).menu_for().map(str::to_owned)), None, "the mark goes when the menu closes");
    assert!(note(cx, &window, &other).is_some_and(|n| n.pinned));
    assert!(note(cx, &window, &open_id).is_some_and(|n| !n.pinned));
    assert_eq!(tabs(cx, &window).0, vec![Some(open_id)]);
}

#[gpui_kit::test]
fn a_right_click_on_a_card_opens_the_same_menu(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let id = f.note("Plan", "Four beds.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    window.update(cx, |w, cx| w.note_list().update(cx, |list, cx| list.set_mode(notes_app::note_list::ListMode::Cards, cx)));
    cx.run_until_parked();
    right_click(cx, leak(format!("card-{id}")));
    assert!(menu_open(cx, &window));
    assert!(tabs(cx, &window).0.is_empty());
    assert_eq!(menu_ids(cx, &window).first(), Some(&"pinBtn"));
}

#[gpui_kit::test]
fn duplicate_opens_the_copy_for_library_home_vault_and_linked_notes(cx: &mut TestAppContext) {
    let library = Fixture::new(Kind::Library);
    let home = Fixture::new(Kind::Home);
    let ids = [
        (library.note("Plan", "Library text."), "Library text."),
        (home.note("Plan", "Home text."), "Home text."),
        (home.vault_note("Work plan", "Vault text."), "Vault text."),
        (home.linked("report.md", "Linked text."), "Linked text."),
    ];
    let (cx, window, _) = window_on(cx, home.writable(), Os::Windows);
    for (id, text) in &ids[1..] {
        open_note(cx, &window, id, false);
        let before = window.read_with(cx, |w, _| w.library().store.library.notes.len());
        window.update_in(cx, |w, window, cx| w.run_command("duplicateBtn", window, cx));
        cx.run_until_parked();
        let after = window.read_with(cx, |w, _| w.library().store.library.notes.len());
        assert_eq!(after, before + 1, "{text}");
        let copy = window.read_with(cx, |w, _| w.tabs().current().map(str::to_owned)).expect("the copy is open");
        assert_ne!(&copy, id, "the copy opens in place of the note");
        assert!(note(cx, &window, &copy).is_some_and(|n| n.body.contains(text)), "{text}");
        assert_eq!(toast(cx, &window), Some((DUPLICATED.to_owned(), None)));
    }
    drop(window);
    let (id, text) = &ids[0];
    let mut other = TestAppContext::single();
    let (cx, window, _) = window_on(&mut other, library.writable(), Os::Windows);
    open_note(cx, &window, id, false);
    window.update_in(cx, |w, window, cx| w.note_action("duplicateBtn", id, window, cx));
    cx.run_until_parked();
    let copy = window.read_with(cx, |w, _| w.tabs().current().map(str::to_owned)).expect("the copy is open");
    assert!(note(cx, &window, &copy).is_some_and(|n| n.body.contains(text) && &n.id != id));
}

#[gpui_kit::test]
fn duplicate_keeps_text_typed_a_moment_ago(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let id = f.note("Plan", "Four beds.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    open_note(cx, &window, &id, false);
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    live.update(cx, |live, cx| live.type_text(" Five now.", cx));
    assert!(window.read_with(cx, |w, cx| w.note_view().read(cx).has_unsaved()), "the typing waits to be saved");
    window.update_in(cx, |w, window, cx| w.run_command("duplicateBtn", window, cx));
    cx.run_until_parked();
    let copy = window.read_with(cx, |w, _| w.tabs().current().map(str::to_owned)).expect("the copy is open");
    assert!(note(cx, &window, &copy).is_some_and(|n| n.body.contains("Five now.")));
    assert!(note(cx, &window, &id).is_some_and(|n| n.body.contains("Five now.")));
}

#[gpui_kit::test]
fn duplicating_a_locked_note_shows_why_it_could_not(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let id = f.note("Bank", "Account.");
    f.lock(&id);
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    let before = window.read_with(cx, |w, _| w.library().store.library.notes.len());
    window.update_in(cx, |w, window, cx| w.note_action("duplicateBtn", &id, window, cx));
    cx.run_until_parked();
    assert_eq!(window.read_with(cx, |w, _| w.library().store.library.notes.len()), before);
    assert_eq!(toast(cx, &window), Some(("Could not duplicate: This note is locked. Unlock it first.".to_owned(), None)));
}

#[gpui_kit::test]
fn trashing_the_open_note_blanks_its_tab_and_undo_brings_it_back(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let id = f.note("Plan", "Four beds.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    open_note(cx, &window, &id, false);
    click(cx, "more-button");
    choose(cx, "deleteBtn");
    assert!(note(cx, &window, &id).is_some_and(|n| n.is_trashed()));
    assert_eq!(tabs(cx, &window).0, vec![None], "the tab turns blank");
    assert_eq!(toast(cx, &window), Some(("Moved \"Plan\" to trash".to_owned(), Some("Undo".to_owned()))));
    click(cx, "toast-action");
    assert!(note(cx, &window, &id).is_some_and(|n| !n.is_trashed()));
    assert_eq!(tabs(cx, &window).0, vec![Some(id)]);
}

#[gpui_kit::test]
fn trashing_the_open_note_shows_the_first_note_in_the_list_in_its_tab_as_notes_app_does(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let first = f.note("Groceries", "Milk.");
    let id = f.note("Plan", "Four beds.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    open_note(cx, &window, &id, false);
    window.update_in(cx, |w, window, cx| w.run_command("deleteBtn", window, cx));
    cx.run_until_parked();
    assert_eq!(tabs(cx, &window).0, vec![Some(first)], "the first note left in the list opens in the same tab");
}

#[gpui_kit::test]
fn trashing_another_note_leaves_the_tabs_alone(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let open_id = f.note("Plan", "Four beds.");
    let other = f.note("Groceries", "Milk.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    open_note(cx, &window, &open_id, false);
    right_click(cx, leak(format!("row-n:{other}")));
    choose(cx, "deleteBtn");
    assert!(note(cx, &window, &other).is_some_and(|n| n.is_trashed()));
    assert!(note(cx, &window, &open_id).is_some_and(|n| !n.is_trashed()));
    assert_eq!(tabs(cx, &window).0, vec![Some(open_id)]);
    assert_eq!(toast(cx, &window), Some(("Moved \"Groceries\" to trash".to_owned(), Some("Undo".to_owned()))));
}

#[gpui_kit::test]
fn a_note_opened_in_two_tabs_holds_one_tab_and_trashing_it_blanks_only_that_tab(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let id = f.note("Plan", "Four beds.");
    let other = f.note("Groceries", "Milk.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    open_note(cx, &window, &other, false);
    open_note(cx, &window, &id, true);
    assert_eq!(tabs(cx, &window), (vec![Some(other.clone()), Some(id.clone())], 1), "a second tab for the same note goes to the tab it already has");
    window.update_in(cx, |w, window, cx| w.run_command("deleteBtn", window, cx));
    cx.run_until_parked();
    assert_eq!(tabs(cx, &window), (vec![Some(other), None], 0), "the shown tab turns blank, and the first note in the list, already in a tab, is shown");
}

#[gpui_kit::test]
fn trashing_the_last_note_leaves_an_empty_list(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let id = f.note("Plan", "Four beds.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    open_note(cx, &window, &id, false);
    window.update_in(cx, |w, window, cx| w.run_command("deleteBtn", window, cx));
    cx.run_until_parked();
    assert!(window.read_with(cx, |w, cx| w.note_list().read(cx).is_empty()));
    assert!(cx.debug_bounds("more-button").is_none(), "with no note open there is no menu to open");
}

#[gpui_kit::test]
fn undo_after_opening_something_else_brings_the_note_back_to_its_folder_and_file(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let id = f.in_folder("Garden", "Plan", "Four beds.");
    let other = f.note("Groceries", "Milk.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    let before = note(cx, &window, &id).expect("the note");
    let path = PathBuf::from(before.file_path.clone().expect("a home note has a file"));
    let on_disk = std::fs::read_to_string(&path).expect("the file");
    open_note(cx, &window, &id, false);
    click(cx, "more-button");
    choose(cx, "deleteBtn");
    assert!(!path.exists(), "the file leaves its place");
    let (message, action) = toast(cx, &window).expect("a toast");
    assert_eq!(message, "Moved \"Plan\" to Notes' Trash. It could not go to the Recycle Bin.");
    assert_eq!(action.as_deref(), Some("Undo"));
    open_note(cx, &window, &other, false);
    click(cx, "toast-action");
    let after = note(cx, &window, &id).expect("the note is back");
    assert!(!after.is_trashed());
    assert_eq!(after.folder_id, before.folder_id, "back in its folder");
    assert_eq!(after.body, before.body, "with the same text");
    assert_eq!(std::fs::read_to_string(&path).expect("the file is back in place"), on_disk);
    assert_eq!(window.read_with(cx, |w, _| w.tabs().current().map(str::to_owned)), Some(id));
}

#[gpui_kit::test]
fn a_file_sent_to_the_recycle_bin_for_good_offers_no_undo_and_leaves_no_tab(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let id = f.note("Plan", "Four beds.");
    let other = f.note("Groceries", "Milk.");
    let (cx, window, _) = window_on(cx, f.open_with(Arc::new(GoneBin)), Os::Windows);
    open_note(cx, &window, &id, false);
    open_note(cx, &window, &other, true);
    open_note(cx, &window, &id, true);
    window.update_in(cx, |w, window, cx| w.note_action("deleteBtn", &id, window, cx));
    cx.run_until_parked();
    assert!(note(cx, &window, &id).is_none());
    assert_eq!(toast(cx, &window), Some(("Sent \"Plan\" to the Recycle Bin. Restore it from there if you need it back.".to_owned(), None)));
    assert!(tabs(cx, &window).0.iter().all(|tab| tab.as_deref() != Some(id.as_str())), "no tab points at the note");
}

struct NoMoves;

impl Disk for NoMoves {
    fn read(&self, file: &Path) -> std::io::Result<Option<String>> {
        RealDisk.read(file)
    }
    fn write_atomic(&self, file: &Path, text: &str) -> std::io::Result<()> {
        RealDisk.write_atomic(file, text)
    }
    fn write_bytes_atomic(&self, file: &Path, bytes: &[u8]) -> std::io::Result<()> {
        RealDisk.write_bytes_atomic(file, bytes)
    }
    fn rename(&self, from: &Path, _: &Path) -> std::io::Result<()> {
        Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("{} is in use", from.display())))
    }
    fn copy(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        RealDisk.copy(from, to)
    }
    fn remove(&self, file: &Path) -> std::io::Result<()> {
        RealDisk.remove(file)
    }
    fn create_dir_all(&self, dir: &Path) -> std::io::Result<()> {
        RealDisk.create_dir_all(dir)
    }
    fn file_names(&self, dir: &Path) -> std::io::Result<Vec<String>> {
        RealDisk.file_names(dir)
    }
    fn exists(&self, path: &Path) -> std::io::Result<bool> {
        RealDisk.exists(path)
    }
    fn may_exist(&self, path: &Path) -> bool {
        RealDisk.may_exist(path)
    }
    fn stamp(&self, file: &Path) -> Option<Stamp> {
        RealDisk.stamp(file)
    }
    fn append(&self, file: &Path, text: &str) -> std::io::Result<()> {
        RealDisk.append(file, text)
    }
    fn truncate(&self, file: &Path, len: u64) -> std::io::Result<()> {
        RealDisk.truncate(file, len)
    }
    fn entries(&self, dir: &Path) -> std::io::Result<Vec<Entry>> {
        RealDisk.entries(dir)
    }
    fn kind(&self, path: &Path) -> Option<EntryKind> {
        RealDisk.kind(path)
    }
    fn is_dir(&self, path: &Path) -> bool {
        RealDisk.is_dir(path)
    }
    fn read_bytes(&self, file: &Path) -> std::io::Result<Vec<u8>> {
        RealDisk.read_bytes(file)
    }
    fn read_start(&self, file: &Path, max: usize) -> std::io::Result<Vec<u8>> {
        RealDisk.read_start(file, max)
    }
    fn write_in_place(&self, file: &Path, bytes: &[u8]) -> std::io::Result<()> {
        RealDisk.write_in_place(file, bytes)
    }
    fn create_new(&self, file: &Path, bytes: &[u8]) -> std::io::Result<()> {
        RealDisk.create_new(file, bytes)
    }
    fn copy_aside(&self, from: &Path, dir: &Path) -> std::io::Result<PathBuf> {
        RealDisk.copy_aside(from, dir)
    }
    fn move_new(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        RealDisk.move_new(from, to)
    }
    fn set_mtime(&self, file: &Path, mtime_ms: i64) -> std::io::Result<()> {
        RealDisk.set_mtime(file, mtime_ms)
    }
    fn remove_dir(&self, dir: &Path) -> std::io::Result<()> {
        RealDisk.remove_dir(dir)
    }
    fn same_entry(&self, a: &Path, b: &Path) -> bool {
        RealDisk.same_entry(a, b)
    }
}

#[gpui_kit::test]
fn a_note_gone_for_good_from_a_tab_that_is_not_shown_closes_that_tab(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let id = f.note("Plan", "Four beds.");
    let other = f.note("Groceries", "Milk.");
    let (cx, window, _) = window_on(cx, f.open_with(Arc::new(GoneBin)), Os::Windows);
    open_note(cx, &window, &id, false);
    open_note(cx, &window, &other, true);
    window.update_in(cx, |w, window, cx| w.note_action("deleteBtn", &id, window, cx));
    cx.run_until_parked();
    assert!(note(cx, &window, &id).is_none());
    assert_eq!(tabs(cx, &window), (vec![Some(other)], 0), "the tab of a note that no longer exists closes, and the shown note stays");
}

#[gpui_kit::test]
fn when_the_file_step_fails_the_note_stays_and_the_reason_shows(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let id = f.note("Plan", "Four beds.");
    let mut opened = f.writable();
    opened.store = std::mem::replace(&mut opened.store, Store::new(&f.data)).with_disk(Arc::new(NoMoves));
    let (cx, window, _) = window_on(cx, opened, Os::Windows);
    let path = PathBuf::from(note(cx, &window, &id).and_then(|n| n.file_path.clone()).expect("a home note has a file"));
    open_note(cx, &window, &id, false);
    window.update_in(cx, |w, window, cx| w.note_action("deleteBtn", &id, window, cx));
    cx.run_until_parked();
    assert!(note(cx, &window, &id).is_some_and(|n| !n.is_trashed()));
    assert!(path.exists(), "the file stays where it was");
    assert!(Store::new(&f.data).load().get(&id).is_some_and(|n| !n.is_trashed()), "the library on disk still has the note out of the trash");
    assert_eq!(tabs(cx, &window).0, vec![Some(id)]);
    let (message, action) = toast(cx, &window).expect("a toast");
    assert!(message.starts_with("Could not delete: ") && message.contains("is in use"), "{message}");
    assert_eq!(action, None);
}

#[gpui_kit::test]
fn duplicating_while_typing_cannot_be_saved_makes_no_copy(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let id = f.note("Plan", "Four beds.");
    let mut opened = f.writable();
    opened.store = std::mem::replace(&mut opened.store, Store::new(&f.data)).with_disk(Arc::new(ReadOnlyDisk::default()));
    let (cx, window, _) = window_on(cx, opened, Os::Windows);
    open_note(cx, &window, &id, false);
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    live.update(cx, |live, cx| live.type_text(" More.", cx));
    let before = window.read_with(cx, |w, _| w.library().store.library.notes.len());
    window.update_in(cx, |w, window, cx| w.note_action("duplicateBtn", &id, window, cx));
    cx.run_until_parked();
    assert_eq!(window.read_with(cx, |w, _| w.library().store.library.notes.len()), before);
    assert_eq!(toast(cx, &window), Some((NOT_COPIED.to_owned(), None)));
}

#[gpui_kit::test]
fn trashing_the_first_match_of_a_filter_does_not_open_it_again(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let id = f.note("Garden plan", "Four beds.");
    let next = f.note("Garden tools", "A spade.");
    f.note("Groceries", "Milk.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    let list = window.read_with(cx, |w, _| w.note_list().clone());
    let filter = list.read_with(cx, |list, _| list.filter().clone());
    filter.update_in(cx, |filter, window, cx| filter.set_value("garden".to_owned(), window, cx));
    list.update(cx, |list, cx| list.apply_query(cx));
    cx.run_until_parked();
    assert_eq!(list.read_with(cx, |list, _| list.card_ids().to_vec()).len(), 2, "the filter shows the two garden notes");
    open_note(cx, &window, &id, false);
    window.update_in(cx, |w, window, cx| w.run_command("deleteBtn", window, cx));
    cx.run_until_parked();
    let shown = window.read_with(cx, |w, _| w.tabs().current().map(str::to_owned));
    assert_ne!(shown.as_deref(), Some(id.as_str()), "the trashed note stays out of the tab");
    assert!(shown.is_none() || shown.as_deref() == Some(next.as_str()), "{shown:?}");
}

#[gpui_kit::test]
fn a_search_that_has_not_caught_up_never_offers_a_trashed_note_first(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let id = f.note("Garden plan", "Four beds.");
    let next = f.note("Garden tools", "A spade.");
    let library: notes_app::library::SharedLibrary = Rc::new(RefCell::new(f.writable()));
    let shared = library.clone();
    cx.update(gpui_kit::init);
    let (list, cx) = cx.add_window_view(move |window, cx| notes_app::note_list::NoteList::new(shared, &notes_app::theme::LIGHT, window, cx));
    let filter = list.read_with(cx, |list, _| list.filter().clone());
    filter.update_in(cx, |filter, window, cx| filter.set_value("garden".to_owned(), window, cx));
    list.update(cx, |list, cx| list.apply_query(cx));
    cx.run_until_parked();
    let shown = list.read_with(cx, |list, _| list.card_ids().to_vec());
    let mut both = shown.clone();
    both.sort();
    let mut want = vec![id, next];
    want.sort();
    assert_eq!(both, want, "the filter shows the two garden notes");
    library.borrow_mut().store.trash(&shown[0]).expect("trashed while the list still shows it");
    assert_eq!(list.read_with(cx, |list, _| list.first_id()), Some(shown[1].clone()));
}

#[gpui_kit::test]
fn earlier_versions_from_a_right_click_opens_that_note_with_its_history(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let open_id = f.note("Plan", "Four beds.");
    let other = f.note("Groceries", "Milk.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    open_note(cx, &window, &open_id, false);
    right_click(cx, leak(format!("row-n:{other}")));
    choose(cx, "historyBtn");
    assert_eq!(window.read_with(cx, |w, _| w.tabs().current().map(str::to_owned)), Some(other), "the note opens, so a version can be restored into it");
    assert!(window.read_with(cx, |w, cx| w.note_history().read(cx).is_open()));
}

#[gpui_kit::test]
fn on_a_mac_command_shift_backspace_trashes_as_it_does_in_notes_app(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let id = f.note("Plan", "Four beds.");
    let other = f.note("Groceries", "Milk.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::MacOs);
    open_note(cx, &window, &id, false);
    press(cx, "primary-shift-backspace");
    assert!(note(cx, &window, &id).is_some_and(|n| n.is_trashed()));
    drop(window);
    let mut pc = TestAppContext::single();
    let (cx, window, _) = window_on(&mut pc, f.writable(), Os::Windows);
    open_note(cx, &window, &other, false);
    press(cx, "primary-shift-backspace");
    assert!(note(cx, &window, &other).is_some_and(|n| !n.is_trashed()), "elsewhere Backspace is not Delete");
}

#[gpui_kit::test]
fn typing_that_cannot_be_saved_keeps_the_note_where_it_is(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let id = f.note("Plan", "Four beds.");
    let mut opened = f.writable();
    opened.store = std::mem::replace(&mut opened.store, Store::new(&f.data)).with_disk(Arc::new(ReadOnlyDisk::default()));
    let (cx, window, _) = window_on(cx, opened, Os::Windows);
    open_note(cx, &window, &id, false);
    let live = window.read_with(cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    live.update(cx, |live, cx| live.type_text(" More.", cx));
    window.update_in(cx, |w, window, cx| w.note_action("deleteBtn", &id, window, cx));
    cx.run_until_parked();
    assert!(note(cx, &window, &id).is_some_and(|n| !n.is_trashed()));
    assert_eq!(toast(cx, &window), Some((NOT_MOVED.to_owned(), None)));
}

#[gpui_kit::test]
fn open_in_default_app_runs_only_documents_and_shows_anything_else(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let md = f.linked("Plan.md", "Plan.");
    let exe = f.linked("setup.exe", "MZ");
    let (cx, window, files) = window_on(cx, f.writable(), Os::Windows);
    let path_of = |cx: &mut VisualTestContext, id: &str| PathBuf::from(note(cx, &window, id).and_then(|n| n.file_path.clone()).expect("a file"));
    let md_path = path_of(cx, &md);
    let exe_path = path_of(cx, &exe);
    window.update_in(cx, |w, window, cx| w.note_action("fileOpenBtn", &md, window, cx));
    window.update_in(cx, |w, window, cx| w.note_action("fileOpenBtn", &exe, window, cx));
    cx.run_until_parked();
    assert_eq!(*files.borrow(), vec![FileCall::Open(md_path.clone()), FileCall::Reveal(exe_path)]);
    assert_eq!(toast(cx, &window), Some((shown_instead(Os::Windows), None)));
    window.update_in(cx, |w, window, cx| w.note_action("fileRevealBtn", &md, window, cx));
    cx.run_until_parked();
    assert_eq!(files.borrow().last(), Some(&FileCall::Reveal(md_path)));
}

#[gpui_kit::test]
fn copy_file_name_and_path_put_them_on_the_clipboard(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let id = f.note("Plan", "Four beds.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    let path = note(cx, &window, &id).and_then(|n| n.file_path.clone()).expect("a file");
    open_note(cx, &window, &id, false);
    click(cx, "more-button");
    choose(cx, "copyNameBtn");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), Some("Plan.md".to_owned()));
    assert_eq!(toast(cx, &window), Some(("Copied Plan.md".to_owned(), None)));
    window.update_in(cx, |w, window, cx| w.run_command("copyPathBtn", window, cx));
    cx.run_until_parked();
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), Some(path.clone()));
    assert_eq!(toast(cx, &window), Some((copied_message(&path), None)));
}

#[gpui_kit::test]
fn keys_move_through_the_menu_and_escape_gives_focus_back(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let id = f.note("Plan", "Four beds.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    open_note(cx, &window, &id, false);
    let before = cx.update(|window, cx| window.focused(cx));
    window.update_in(cx, |w, window, cx| w.toggle_more(window, cx));
    cx.run_until_parked();
    assert!(menu_open(cx, &window));
    let active = |cx: &mut VisualTestContext| window.read_with(cx, |w, cx| w.note_menu().read(cx).active());
    let count = menu_ids(cx, &window).len();
    press(cx, "down");
    let first = active(cx);
    press(cx, "down");
    assert_eq!(active(cx), first.map(|at| (at + 1) % count));
    press(cx, "end");
    assert_eq!(active(cx), Some(count - 1));
    press(cx, "home");
    assert_eq!(active(cx), Some(0));
    press(cx, "up");
    assert_eq!(active(cx), Some(count - 1));
    press(cx, "escape");
    assert!(!menu_open(cx, &window));
    assert_eq!(cx.update(|window, cx| window.focused(cx)), before, "focus goes back where it was");
    window.update_in(cx, |w, window, cx| w.toggle_more(window, cx));
    cx.run_until_parked();
    press(cx, "end");
    press(cx, "enter");
    assert!(!menu_open(cx, &window));
    assert!(note(cx, &window, &id).is_some_and(|n| n.is_trashed()), "Enter runs the row under the cursor");
}

#[gpui_kit::test]
fn a_click_outside_closes_the_menu_and_runs_nothing(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Library);
    let id = f.note("Plan", "Four beds.");
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    open_note(cx, &window, &id, false);
    click(cx, "more-button");
    assert!(menu_open(cx, &window));
    click(cx, "editor");
    assert!(!menu_open(cx, &window));
    assert!(note(cx, &window, &id).is_some_and(|n| !n.pinned && !n.is_trashed()));
    assert_eq!(window.read_with(cx, |w, _| w.menu_note().map(str::to_owned)), None);
}

#[gpui_kit::test]
fn the_menu_stays_inside_a_small_window_at_the_right_and_bottom_edges(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let id = f.note("Plan", "Four beds.");
    let (cx, window, _) = sized(cx, f.writable(), Os::Windows, (840.0, 570.0));
    open_note(cx, &window, &id, false);
    for at in [gpui_kit::point(px(835.0), px(300.0)), gpui_kit::point(px(400.0), px(565.0)), gpui_kit::point(px(835.0), px(565.0))] {
        window.update_in(cx, |w, window, cx| w.open_note_menu(&id, notes_app::menu::Place::At(at), window, cx));
        cx.run_until_parked();
        let menu = cx.debug_bounds("menu").expect("the menu");
        assert!(menu.left() >= px(0.0) && menu.top() >= px(0.0), "{menu:?}");
        assert!(menu.right() <= px(840.0) && menu.bottom() <= px(570.0), "{menu:?} at {at:?}");
        press(cx, "escape");
    }
    click(cx, "more-button");
    let menu = cx.debug_bounds("menu").expect("the menu");
    assert!(menu.right() <= px(840.0) && menu.bottom() <= px(570.0), "{menu:?}");
}

#[gpui_kit::test]
fn a_note_in_the_trash_has_no_star_or_more_menu_and_a_read_only_library_changes_nothing(cx: &mut TestAppContext) {
    let f = Fixture::new(Kind::Home);
    let id = f.note("Plan", "Four beds.");
    let gone = f.note("Old", "Gone.");
    f.with(|store, _| {
        store.trash(&gone).expect("trashed");
        String::new()
    });
    let (cx, window, _) = window_on(cx, f.writable(), Os::Windows);
    open_note(cx, &window, &gone, false);
    assert!(cx.debug_bounds("pin-button").is_none());
    assert!(cx.debug_bounds("more-button").is_none());
    window.update_in(cx, |w, window, cx| w.open_note_menu(&gone, notes_app::menu::Place::At(gpui_kit::point(px(300.0), px(200.0))), window, cx));
    assert_eq!(menu_ids(cx, &window), ["restoreBtn", "destroyBtn"], "a right-click offers only the way back and the way out");
    press(cx, "escape");
    window.update_in(cx, |w, window, cx| w.run_command("pinBtn", window, cx));
    window.update_in(cx, |w, window, cx| w.note_action("deleteBtn", &gone, window, cx));
    assert!(note(cx, &window, &gone).is_some_and(|n| !n.pinned && n.is_trashed()));
    drop(window);
    let mut other = TestAppContext::single();
    let read_only = notes_app::library::open_read_only(&f.data);
    let (cx, window, _) = window_on(&mut other, read_only, Os::Windows);
    open_note(cx, &window, &id, false);
    assert!(cx.debug_bounds("pin-button").is_none(), "a read-only library cannot pin");
    click(cx, "more-button");
    let shown = menu_ids(cx, &window);
    for id in ["pinBtn", "historyKeepBtn", "duplicateBtn", "deleteBtn"] {
        assert!(!shown.contains(&id), "{id} in {shown:?}");
    }
    assert!(shown.contains(&"copyPathBtn"), "{shown:?}");
    window.update_in(cx, |w, window, cx| w.note_action("deleteBtn", &id, window, cx));
    window.update_in(cx, |w, window, cx| w.note_action("duplicateBtn", &id, window, cx));
    assert!(note(cx, &window, &id).is_some_and(|n| !n.is_trashed()));
}
