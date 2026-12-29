use std::collections::HashSet;

use gpui_kit::{Entity, Focusable as _, Modifiers, MouseButton, TestAppContext, VisualTestContext, px, size};
use notes_app::app_menu::live_commands;
use notes_app::commands::{Act, Chord, Facts, FolderFact, commands, keyed, lookup, menu_ids, specs};
use notes_app::library::sample_library;
use notes_app::palette::{EMPTY, Item, Palette, empty_text, no_match_text};
use notes_app::sidebar::View;
use notes_app::theme::{CONTROL_H, HAIRLINE, PALETTE_FIELD_H, ROW_H, S3};
use notes_app::window::NotesWindow;
use notes_core::menu_commands::{menu_command, menu_command_list};
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const MINUTE: i64 = 60_000;
const PRIMARY: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
const LOCK: &str = r#"{ "salt": "s", "iv": "i", "tag": "t", "ct": "c" }"#;

fn open(cx: &mut TestAppContext, library: Value) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library);
    let opened = open_at(dir.path(), NOW);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1280.0), px(800.0)));
    cx.run_until_parked();
    (cx, view, dir)
}

fn keys(cx: &mut VisualTestContext, chord: &str) {
    cx.simulate_keystrokes(&chord.replace("primary", PRIMARY));
    cx.run_until_parked();
}

fn palette(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Entity<Palette> {
    window.read_with(cx, |w, _| w.palette().clone())
}

fn is_open(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> bool {
    let palette = palette(cx, window);
    palette.read_with(cx, |p, _| p.is_open())
}

fn items(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Vec<String> {
    let palette = palette(cx, window);
    palette.read_with(cx, |p, _| p.items().iter().map(Item::id).collect())
}

fn active(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> usize {
    let palette = palette(cx, window);
    palette.read_with(cx, |p, _| p.active())
}

fn type_in(cx: &mut VisualTestContext, text: &str) {
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn shown(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Option<String> {
    window.read_with(cx, |w, cx| w.note_view().read(cx).note().map(|n| n.id.clone()))
}

fn note(id: &str, title: &str, body: &str, minutes_ago: i64, extra: Value) -> Value {
    let mut n =
        json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 600 * MINUTE, "updatedAt": NOW - minutes_ago * MINUTE });
    if let (Some(n), Some(extra)) = (n.as_object_mut(), extra.as_object()) {
        n.extend(extra.clone());
    }
    n
}

fn library(notes: Vec<Value>) -> Value {
    json!({ "schemaVersion": 1, "settings": {}, "folders": [{ "id": "f1", "name": "Garden", "parentId": null, "createdAt": NOW, "updatedAt": NOW }], "vaults": [], "notes": notes })
}

fn lock() -> Value {
    serde_json::from_str(LOCK).expect("a lock")
}

fn eight_notes() -> Vec<Value> {
    (0..8).map(|i| note(&format!("n{i}"), &format!("Note {i}"), "", i, json!({}))).collect()
}

#[gpui_kit::test]
fn ctrl_p_opens_the_palette_with_six_notes_then_the_commands_and_ctrl_p_closes_it(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, library(eight_notes()));
    keys(cx, "primary-p");
    assert!(is_open(cx, &window));
    assert!(cx.debug_bounds("palette").is_some());
    let got = items(cx, &window);
    assert_eq!(got[..6], ["note-n0", "note-n1", "note-n2", "note-n3", "note-n4", "note-n5"], "newest first, six of them");
    assert!(!got.iter().any(|id| id == "palette"), "the palette does not list itself while it is open");
    assert!(got.contains(&"filter-list".to_owned()) && got.contains(&"go-trash".to_owned()));
    assert!(cx.debug_bounds("palette-group-Notes").is_some());
    let palette = palette(cx, &window);
    let focused = cx.update(|window, cx| palette.read(cx).input().focus_handle(cx).is_focused(window));
    assert!(focused, "the field takes the focus");
    keys(cx, "primary-p");
    assert!(!is_open(cx, &window));
    assert!(cx.debug_bounds("palette").is_none());
}

#[gpui_kit::test]
fn palette_rows_are_row_height_and_the_field_holds_a_control_inside_its_padding(cx: &mut TestAppContext) {
    let (cx, _window, _dir) = open(cx, sample_library(NOW));
    keys(cx, "primary-p");
    let field = cx.debug_bounds("palette-field").expect("the field");
    let input = cx.debug_bounds("palette-input").expect("the input");
    assert_eq!(field.size.height, PALETTE_FIELD_H);
    assert_eq!(input.size.height, CONTROL_H);
    assert_eq!(input.top() - field.top(), S3);
    assert_eq!(field.bottom() - input.bottom(), S3 + HAIRLINE);
    for at in 0..10 {
        let row = cx.debug_bounds(format!("palette-item-{at}").leak()).unwrap_or_else(|| panic!("row {at}"));
        assert_eq!(row.size.height, ROW_H, "row {at}");
    }
}

#[gpui_kit::test]
fn a_palette_with_nothing_matching_draws_no_rows(cx: &mut TestAppContext) {
    let (cx, _window, _dir) = open(cx, sample_library(NOW));
    keys(cx, "primary-p");
    type_in(cx, "zzzz no such thing");
    assert!(cx.debug_bounds("palette-item-0").is_none());
    assert_eq!(cx.debug_bounds("palette-field").expect("the field").size.height, PALETTE_FIELD_H);
}

#[gpui_kit::test]
fn the_find_anything_button_opens_the_palette(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, library(eight_notes()));
    let bounds = cx.debug_bounds("find-anything").expect("the sidebar shows the button");
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(is_open(cx, &window));
}

#[gpui_kit::test]
fn arrows_move_and_wrap_page_keys_move_by_eight_and_tab_does_nothing(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, library(eight_notes()));
    keys(cx, "primary-p");
    let count = items(cx, &window).len();
    assert!(count > 10);
    keys(cx, "down");
    assert_eq!(active(cx, &window), 1);
    keys(cx, "up");
    keys(cx, "up");
    assert_eq!(active(cx, &window), count - 1, "up from the first wraps to the last");
    keys(cx, "down");
    assert_eq!(active(cx, &window), 0, "down from the last wraps to the first");
    keys(cx, "pagedown");
    assert_eq!(active(cx, &window), 8);
    keys(cx, "pageup");
    keys(cx, "pageup");
    assert_eq!(active(cx, &window), 0, "page up stops at the first");
    for _ in 0..10 {
        keys(cx, "pagedown");
    }
    assert_eq!(active(cx, &window), count - 1, "page down stops at the last");
    keys(cx, "tab");
    assert_eq!(active(cx, &window), count - 1);
    assert!(is_open(cx, &window));
    let palette = palette(cx, &window);
    let focused = cx.update(|window, cx| palette.read(cx).input().focus_handle(cx).is_focused(window));
    assert!(focused, "Tab keeps the focus in the field");
}

#[gpui_kit::test]
fn enter_runs_the_command_and_escape_closes_without_running_anything(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, library(eight_notes()));
    keys(cx, "primary-p");
    type_in(cx, "> hide the note");
    assert_eq!(items(cx, &window), ["list"]);
    keys(cx, "enter");
    assert!(!is_open(cx, &window));
    assert!(window.read_with(cx, |w, _| w.panes().list_collapsed()));
    keys(cx, "primary-p");
    type_in(cx, "> show the note");
    assert_eq!(items(cx, &window), ["list"], "the title follows the list's state");
    keys(cx, "escape");
    assert!(!is_open(cx, &window));
    assert!(window.read_with(cx, |w, _| w.panes().list_collapsed()), "Escape runs nothing");
}

#[gpui_kit::test]
fn enter_opens_the_note_and_scopes_the_list_to_its_folder(cx: &mut TestAppContext) {
    let mut notes = eight_notes();
    notes.push(note("g", "Garlic in October", "", 50, json!({ "folderId": "f1" })));
    let (cx, window, _dir) = open(cx, library(notes));
    keys(cx, "primary-p");
    type_in(cx, "garlic");
    assert_eq!(items(cx, &window)[0], "note-g");
    keys(cx, "enter");
    assert!(!is_open(cx, &window));
    assert_eq!(shown(cx, &window).as_deref(), Some("g"));
    assert_eq!(window.read_with(cx, |w, cx| w.sidebar().read(cx).view().clone()), View::Folder("f1".to_owned()));
    assert_eq!(window.read_with(cx, |w, _| w.tabs().len()), 1);
}

#[gpui_kit::test]
fn ctrl_enter_opens_the_note_in_a_new_tab(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, library(eight_notes()));
    window.update_in(cx, |w, window, cx| w.open_note("n7", false, window, cx));
    cx.run_until_parked();
    keys(cx, "primary-p");
    type_in(cx, "note 3");
    assert_eq!(items(cx, &window)[0], "note-n3");
    keys(cx, "primary-enter");
    assert_eq!(shown(cx, &window).as_deref(), Some("n3"));
    let tabs = window.read_with(cx, |w, _| w.tabs().ids().to_vec());
    assert_eq!(tabs, [Some("n7".to_owned()), Some("n3".to_owned())]);
    assert_eq!(window.read_with(cx, |w, cx| w.sidebar().read(cx).view().clone()), View::All, "a new tab leaves the list where it was");
}

#[gpui_kit::test]
fn a_locked_note_matches_by_title_and_never_by_body_or_tag(cx: &mut TestAppContext) {
    let notes = vec![
        note("open", "Plan for spring", "", 1, json!({})),
        note("body", "Shopping", "the plan for spring", 2, json!({})),
        note("sealed", "Plan locked", "", 3, json!({ "lock": lock() })),
        note("tagged", "Secret", "", 4, json!({ "lock": lock(), "tags": ["plan"] })),
    ];
    let (cx, window, _dir) = open(cx, library(notes));
    keys(cx, "primary-p");
    type_in(cx, "plan");
    let got = items(cx, &window);
    assert!(got.contains(&"note-open".to_owned()));
    assert!(got.contains(&"note-sealed".to_owned()), "a locked note still matches by its title");
    assert!(got.contains(&"note-body".to_owned()), "an unlocked note matches by its body");
    assert!(!got.contains(&"note-tagged".to_owned()), "a locked note never matches by anything but its title");
}

#[gpui_kit::test]
fn the_open_note_is_not_listed(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, library(eight_notes()));
    window.update_in(cx, |w, window, cx| w.open_note("n0", false, window, cx));
    cx.run_until_parked();
    keys(cx, "primary-p");
    let got = items(cx, &window);
    assert_eq!(got[..6], ["note-n1", "note-n2", "note-n3", "note-n4", "note-n5", "note-n6"]);
    type_in(cx, "note 0");
    assert!(!items(cx, &window).contains(&"note-n0".to_owned()));
}

#[gpui_kit::test]
fn the_hint_is_the_folder_name_else_the_time_since_the_last_edit(cx: &mut TestAppContext) {
    let notes = vec![note("g", "Garlic", "", 5, json!({ "folderId": "f1" })), note("q", "Quick", "", 5, json!({}))];
    let (cx, window, _dir) = open(cx, library(notes));
    let hints = window.read_with(cx, |w, cx| w.palette_notes(cx).into_iter().map(|n| (n.id, n.hint)).collect::<Vec<_>>());
    assert_eq!(hints[0], ("g".to_owned(), "Garden".to_owned()));
    assert_eq!(hints[1].0, "q");
    assert_ne!(hints[1].1, "Garden");
    assert!(!hints[1].1.is_empty());
}

#[gpui_kit::test]
fn nothing_matching_says_so_with_the_query(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, library(eight_notes()));
    keys(cx, "primary-p");
    type_in(cx, "zzqx");
    assert!(items(cx, &window).is_empty());
    assert!(cx.debug_bounds("palette-empty").is_some());
    assert_eq!(empty_text("zzqx"), "Nothing matches \"zzqx\".");
    assert_eq!(no_match_text("a b"), "Nothing matches \"a b\".");
    assert_eq!(empty_text(""), EMPTY);
    assert_eq!(EMPTY, "Type to find a note or a command.");
}

#[gpui_kit::test]
fn a_press_on_the_backdrop_closes_the_palette(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, library(eight_notes()));
    keys(cx, "primary-p");
    let foot = cx.debug_bounds("palette-foot").expect("the palette's foot");
    cx.simulate_click(foot.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(is_open(cx, &window), "a press inside keeps it open");
    cx.simulate_mouse_down(gpui_kit::point(px(5.0), px(790.0)), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(!is_open(cx, &window));
}

#[gpui_kit::test]
fn window_keys_stay_with_the_palette_while_it_is_open(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, library(eight_notes()));
    window.update_in(cx, |w, window, cx| w.open_note("n1", false, window, cx));
    cx.run_until_parked();
    keys(cx, "primary-p");
    keys(cx, "primary-w");
    keys(cx, "primary-t");
    assert_eq!(window.read_with(cx, |w, _| w.tabs().len()), 1, "Ctrl+W and Ctrl+T do nothing behind the palette");
    assert!(is_open(cx, &window));
    assert!(window.update_in(cx, |w, window, cx| w.run_command("close-tab", window, cx)));
    assert_eq!(window.read_with(cx, |w, _| w.tabs().len()), 1, "a menu command waits for the palette to close");
}

#[gpui_kit::test]
fn each_registered_key_runs_its_command(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, library(eight_notes()));
    window.update_in(cx, |w, window, cx| w.open_note("n1", false, window, cx));
    cx.run_until_parked();
    keys(cx, "primary-t");
    assert_eq!(window.read_with(cx, |w, _| w.tabs().len()), 2);
    keys(cx, "primary-w");
    assert_eq!(window.read_with(cx, |w, _| w.tabs().len()), 1);
    keys(cx, "primary-\\");
    assert!(window.read_with(cx, |w, _| w.panes().sidebar_collapsed()));
    keys(cx, "primary-shift-\\");
    assert!(window.read_with(cx, |w, _| w.panes().list_collapsed()));
    keys(cx, "primary-shift-f");
    assert!(!window.read_with(cx, |w, _| w.panes().list_collapsed()));
    let list = window.read_with(cx, |w, _| w.note_list().clone());
    let filter = list.read_with(cx, |l, _| l.filter().clone());
    assert!(cx.update(|window, cx| filter.focus_handle(cx).is_focused(window)));
    keys(cx, "primary-p");
    assert!(is_open(cx, &window));
}

fn sample_facts() -> Facts {
    Facts {
        sidebar_docked: true,
        list_hidden: false,
        tabs: 2,
        palette_open: false,
        switches_view: true,
        shows_source: false,
        takes_formats: true,
        code_at_caret: false,
        folders: vec![
            FolderFact { id: "f-work".into(), name: "Work".into(), book: false },
            FolderFact { id: "f-proj".into(), name: "Project Atlas".into(), book: false },
            FolderFact { id: "f-book".into(), name: "Field guide".into(), book: true },
        ],
        tags: vec!["work".into(), "planning".into()],
        history_on: false,
        syncs: false,
        note_history: true,
        keep_out: Some(false),
        github_signed_in: false,
        writable: true,
        pinned: Some(false),
        attaches: true,
        note_changes: true,
        note_file: false,
        shares_text: true,
        trash_label: "Move to trash".into(),
        in_trash: false,
        file_manager: "Explorer",
        dashboard: None,
    }
}

#[test]
fn the_registry_holds_each_command_once_in_notes_app_order() {
    let ids: Vec<String> = commands(&sample_facts()).into_iter().map(|c| c.id).collect();
    assert_eq!(
        ids,
        [
            "filter-list",
            "library",
            "github",
            "sourceBtn",
            "underline",
            "highlight",
            "text-colour",
            "botBtn",
            "historyBtn",
            "historyKeepBtn",
            "pinBtn",
            "duplicateBtn",
            "attachBtn",
            "deleteBtn",
            "share-html",
            "sidebar",
            "list",
            "new-tab",
            "close-tab",
            "go-all",
            "go-pinned",
            "go-reminders",
            "go-trash",
            "folder-f-work",
            "folder-f-proj",
            "folder-f-book",
            "tag-work",
            "tag-planning",
            "settings",
            "palette"
        ]
    );
    let unique: HashSet<&String> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len());
    let titles: Vec<String> = commands(&sample_facts()).into_iter().map(|c| c.title).collect();
    assert!(titles.contains(&"Folder: Project Atlas".to_owned()) && titles.contains(&"Book: Field guide".to_owned()) && titles.contains(&"Tag: #planning".to_owned()));
    let closed = Facts { tabs: 0, palette_open: true, sidebar_docked: false, list_hidden: true, ..sample_facts() };
    let shown: Vec<(String, String)> = commands(&closed).into_iter().map(|c| (c.id, c.title)).collect();
    assert!(!shown.iter().any(|(id, _)| id == "close-tab" || id == "palette"), "commands that cannot run now are left out");
    assert!(shown.contains(&("sidebar".to_owned(), "Show the sidebar".to_owned())));
    assert!(shown.contains(&("list".to_owned(), "Show the note list".to_owned())));
    assert!(commands(&sample_facts()).iter().any(|c| c.id == "sourceBtn" && c.title == "Show Markdown source"));
    let source = Facts { shows_source: true, ..sample_facts() };
    assert!(commands(&source).iter().any(|c| c.id == "sourceBtn" && c.title == "Show the rendered view"));
    let plain = Facts { switches_view: false, ..sample_facts() };
    assert!(!commands(&plain).iter().any(|c| c.id == "sourceBtn"), "a file with no Markdown view has no switch");
    let fixed = Facts { takes_formats: false, ..sample_facts() };
    for id in ["underline", "highlight", "text-colour"] {
        assert!(!commands(&fixed).iter().any(|c| c.id == id), "{id} needs a note that takes formats");
    }
    assert!(commands(&sample_facts()).iter().any(|c| c.id == "underline" && c.keys == "Ctrl+U"));
    assert_eq!(lookup("close-tab", &closed).map(|(_, ok)| ok), Some(false));
    assert_eq!(lookup("folder-f-book", &closed).map(|(c, ok)| (c.act, ok)), Some((Act::Go(View::Folder("f-book".into())), true)));
    assert_eq!(lookup("zoom-in", &closed), None, "the port has no zoom");
    assert!(!commands(&sample_facts()).iter().any(|c| c.id == "save-version"), "saving a version needs history on");
    let saving = Facts { history_on: true, ..sample_facts() };
    let order: Vec<String> = commands(&saving).into_iter().map(|c| c.id).take(4).collect();
    assert_eq!(order, ["filter-list", "library", "github", "save-version"]);
    assert!(!commands(&saving).iter().any(|c| c.id == "sync"), "syncing needs a repository");
    let syncing = Facts { history_on: true, syncs: true, ..sample_facts() };
    let order: Vec<(String, String)> = commands(&syncing).into_iter().map(|c| (c.id, c.title)).take(5).collect();
    assert_eq!(order[2], ("sync".to_owned(), "Sync now".to_owned()));
    assert_eq!(order[3], ("github".to_owned(), "Sync with GitHub…".to_owned()));
    assert_eq!(order[4].0, "save-version");
    assert!(!commands(&syncing).iter().any(|c| c.id == "githubSignOut"), "signing out needs a sign-in");
    let signed = Facts { github_signed_in: true, ..syncing.clone() };
    let order: Vec<String> = commands(&signed).into_iter().map(|c| c.id).take(6).collect();
    assert_eq!(order[3..], ["github", "githubSignOut", "save-version"]);
    assert_eq!(lookup("githubSignOut", &signed).map(|(c, ok)| (c.act, ok, c.title)), Some((Act::GithubSignOut, true, "Sign out of GitHub".to_owned())));
    assert_eq!(lookup("sync", &syncing).map(|(c, ok)| (c.act, ok)), Some((Act::Sync, true)));
    assert!(commands(&sample_facts()).iter().any(|c| c.id == "historyBtn" && c.title == "Earlier versions…" && c.keys == "Ctrl+Shift+H"));
    assert!(commands(&sample_facts()).iter().any(|c| c.id == "historyKeepBtn" && c.title == "Keep out of history"));
    let kept = Facts { keep_out: Some(true), ..sample_facts() };
    assert!(commands(&kept).iter().any(|c| c.id == "historyKeepBtn" && c.title == "Record in history again"));
    let binary = Facts { note_history: false, keep_out: None, ..sample_facts() };
    assert!(!commands(&binary).iter().any(|c| c.id.starts_with("history")), "a trashed or binary note has neither");
    assert!(!commands(&sample_facts()).iter().any(|c| c.id == "copy-code"), "copying a code block needs the caret in one");
    let coding = Facts { code_at_caret: true, ..sample_facts() };
    assert!(commands(&coding).iter().any(|c| c.act == Act::CopyCode && c.title == "Copy code block" && c.keys == "Ctrl+Shift+C"));
    assert_eq!(keyed("c", Chord { secondary: true, shift: true, alt: false }), Some("copy-code"));
    assert_eq!(keyed("h", Chord { secondary: true, shift: true, alt: false }), Some("historyBtn"));
}

#[gpui_kit::test]
fn every_registry_command_appears_once_in_the_palette(cx: &mut TestAppContext) {
    let (cx, window, _dir) = open(cx, sample_library(NOW));
    window.update_in(cx, |w, window, cx| w.open_note("n-plan", false, window, cx));
    cx.run_until_parked();
    let expected: Vec<String> = window.update_in(cx, |w, window, cx| {
        let mut facts = w.facts(window, cx);
        facts.palette_open = true;
        commands(&facts).into_iter().map(|c| c.id).collect()
    });
    assert!(expected.len() > 12);
    keys(cx, "primary-p");
    type_in(cx, ">");
    let listed = items(cx, &window);
    let mut want = expected.clone();
    want.sort();
    let mut got = listed.clone();
    got.sort();
    assert_eq!(got, want, "a bare > lists every command the window can run, once");
}

#[test]
fn the_menu_and_the_palette_read_the_same_registry() {
    let registry: Vec<&str> = specs().map(|s| s.id).collect();
    assert_eq!(live_commands(), menu_ids());
    assert_eq!(live_commands(), ["sourceBtn", "sidebar", "list", "new-tab", "close-tab", "settings", "palette"], "in registry order; the menu sorts them by its table");
    for id in live_commands() {
        assert!(registry.contains(&id), "{id}");
        let spec = specs().find(|s| s.id == id).expect("in the registry");
        let menu = menu_command(id).expect("in the menu table");
        assert_eq!(spec.keys, menu.keys, "{id}: the palette shows the menu's keys");
    }
    for id in &registry {
        let in_menu = menu_command_list().iter().any(|c| c.id == *id);
        assert_eq!(in_menu, live_commands().contains(id), "{id}: a registry command in the menu table is live in the menu");
    }
    let facts = sample_facts();
    for id in ["new-tab", "close-tab", "palette"] {
        let (command, _) = lookup(id, &facts).expect("registered");
        assert_eq!(command.title, menu_command(id).expect("in the table").label, "{id}: the palette uses the menu's label");
    }
}

#[test]
fn keys_find_their_command_and_only_with_the_right_modifiers() {
    let primary = |shift| Chord { secondary: true, shift, alt: false };
    assert_eq!(keyed("p", primary(false)), Some("palette"));
    assert_eq!(keyed("t", primary(false)), Some("new-tab"));
    assert_eq!(keyed("w", primary(false)), Some("close-tab"));
    assert_eq!(keyed("f", primary(true)), Some("filter-list"));
    assert_eq!(keyed("\\", primary(false)), Some("sidebar"));
    assert_eq!(keyed("\\", primary(true)), Some("list"));
    assert_eq!(keyed("|", primary(true)), Some("list"));
    assert_eq!(keyed("p", primary(true)), None);
    assert_eq!(keyed("p", Chord { secondary: false, shift: false, alt: false }), None);
    assert_eq!(keyed("p", Chord { secondary: true, shift: false, alt: true }), None);
    assert_eq!(keyed("f", primary(false)), None);
    for spec in specs().filter(|s| !s.keys.is_empty()) {
        let key = match spec.keys.rsplit('+').next().expect("a key").to_lowercase().as_str() {
            "del" => "delete".to_owned(),
            other => other.to_owned(),
        };
        let chord = Chord { secondary: spec.keys.contains("Ctrl"), shift: spec.keys.contains("Shift"), alt: spec.keys.contains("Alt") };
        assert_eq!(keyed(&key, chord), Some(spec.id), "{}", spec.keys);
    }
}
