use std::collections::HashSet;

use gpui_kit::{Action, Menu, MenuItem, OsAction, TestAppContext, px, size};
use notes_app::app_menu::{RunCommand, app_menus, live_commands, mac_bindings, mac_keystroke, menus_for};
use notes_app::window::NotesWindow;
use notes_core::menu_commands::{MENU_SECTIONS, MenuEntry, MenuSection, menu_command, menu_command_list, menu_entries};
use serde_json::json;

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const ROLE_KEYS_ON_MAC: [&str; 8] = ["cmd-q", "cmd-alt-h", "cmd-x", "cmd-c", "cmd-v", "cmd-alt-shift-v", "cmd-a", "cmd-m"];

#[derive(Debug, PartialEq, Eq)]
enum Item {
    Separator,
    Services,
    Action { name: String, action: String, os: Option<&'static str> },
}

fn os_name(os: Option<&OsAction>) -> Option<&'static str> {
    os.map(|os| match os {
        OsAction::Cut => "cut",
        OsAction::Copy => "copy",
        OsAction::Paste => "paste",
        OsAction::SelectAll => "selectAll",
        OsAction::Undo => "undo",
        OsAction::Redo => "redo",
    })
}

fn item(entry: &MenuItem) -> Item {
    match entry {
        MenuItem::Separator => Item::Separator,
        MenuItem::SystemMenu(_) => Item::Services,
        MenuItem::Submenu(menu) => Item::Action { name: menu.name.to_string(), action: "submenu".to_owned(), os: None },
        MenuItem::Action { name, action, os_action, .. } => Item::Action { name: name.to_string(), action: describe(action.as_ref()), os: os_name(os_action.as_ref()) },
    }
}

fn describe(action: &dyn Action) -> String {
    match action.as_any().downcast_ref::<RunCommand>() {
        Some(run) => format!("run:{}", run.id),
        None => action.name().to_owned(),
    }
}

fn menu(menus: &[Menu], name: &str) -> Vec<Item> {
    menus.iter().find(|m| m.name == name).map(|m| m.items.iter().map(item).collect()).unwrap_or_default()
}

fn all_items(menus: &[Menu]) -> Vec<Item> {
    menus.iter().flat_map(|m| m.items.iter().map(item)).collect()
}

fn runs(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .filter_map(|i| match i {
            Item::Action { action, .. } => action.strip_prefix("run:").map(str::to_owned),
            _ => None,
        })
        .collect()
}

fn every_id() -> Vec<&'static str> {
    menu_command_list().into_iter().map(|c| c.id).collect()
}

fn section_of(name: &str) -> MenuSection {
    match name {
        "File" => MenuSection::File,
        "Edit" => MenuSection::Edit,
        "View" => MenuSection::View,
        _ => MenuSection::App,
    }
}

#[test]
fn the_menus_come_in_the_standard_order_named_after_the_app() {
    let menus = app_menus("Notes Dev", &live_commands());
    assert_eq!(menus.iter().map(|m| m.name.to_string()).collect::<Vec<_>>(), ["Notes Dev", "File", "Edit", "View", "Window"]);
    let app = menu(&menus, "Notes Dev");
    assert!(app.contains(&Item::Action { name: "Hide Notes Dev".to_owned(), action: "notes::HideApp".to_owned(), os: None }));
    assert!(app.contains(&Item::Action { name: "Quit Notes Dev".to_owned(), action: "notes::Quit".to_owned(), os: None }));
    assert_eq!(app.first(), Some(&Item::Services));
}

#[test]
fn windows_and_linux_get_no_menu_bar() {
    assert!(menus_for(false, "Notes", &live_commands()).is_none());
    assert!(menus_for(true, "Notes", &live_commands()).is_some());
}

#[test]
fn the_edit_menu_keeps_cut_copy_paste_and_select_all_as_system_actions() {
    let edit = menu(&app_menus("Notes", &live_commands()), "Edit");
    let system: Vec<&'static str> = edit
        .iter()
        .filter_map(|i| match i {
            Item::Action { os, .. } => *os,
            _ => None,
        })
        .collect();
    assert_eq!(system, ["undo", "redo", "cut", "copy", "paste", "selectAll"]);
}

#[test]
fn undo_and_redo_come_first_and_go_to_the_focused_editor() {
    let edit = menu(&app_menus("Notes", &live_commands()), "Edit");
    assert_eq!(edit[0], Item::Action { name: "Undo".to_owned(), action: "input::Undo".to_owned(), os: Some("undo") });
    assert_eq!(edit[1], Item::Action { name: "Redo".to_owned(), action: "input::Redo".to_owned(), os: Some("redo") });
}

#[test]
fn every_live_command_is_in_its_menu_once_under_its_label() {
    let menus = app_menus("Notes", &live_commands());
    let items = all_items(&menus);
    for id in live_commands() {
        let command = menu_command(id).expect("a command in the table");
        let found: Vec<&Item> = items.iter().filter(|i| matches!(i, Item::Action { action, .. } if *action == format!("run:{id}"))).collect();
        assert_eq!(found.len(), 1, "{id}");
        assert!(matches!(found[0], Item::Action { name, .. } if name == command.label), "{id}");
    }
    assert_eq!(runs(&menu(&menus, "File")), ["new-note", "new-tab", "close-tab"]);
    assert_eq!(runs(&menu(&menus, "View")), ["palette", "sidebar", "list", "sourceBtn"]);
}

#[test]
fn a_command_not_in_the_live_list_never_appears() {
    let items = all_items(&app_menus("Notes", &live_commands()));
    let shown: HashSet<String> = runs(&items).into_iter().collect();
    assert_eq!(shown, live_commands().iter().map(|id| (*id).to_owned()).collect());
    for id in every_id().into_iter().filter(|id| !live_commands().contains(id)) {
        assert!(!shown.contains(id), "{id}");
    }
    let bound: Vec<String> =
        mac_bindings(&live_commands()).into_iter().filter_map(|(_, action)| action.as_any().downcast_ref::<RunCommand>().map(|run| run.id.to_string())).collect();
    assert_eq!(bound, ["settings", "new-note", "new-tab", "close-tab", "palette", "sidebar", "list", "sourceBtn"]);
}

#[test]
fn with_every_command_live_each_section_lands_in_its_menu_in_order_with_its_separators() {
    let all = every_id();
    let menus = app_menus("Notes", &all);
    for name in ["File", "View"] {
        let expected: Vec<String> =
            menu_entries(section_of(name)).iter().map(|e| if let MenuEntry::Command(c) = e { format!("run:{}", c.id) } else { "separator".to_owned() }).collect();
        let got: Vec<String> = menu(&menus, name)
            .into_iter()
            .map(|i| match i {
                Item::Action { action, .. } => action,
                _ => "separator".to_owned(),
            })
            .collect();
        assert_eq!(got, expected, "{name}");
    }
    let edit = runs(&menu(&menus, "Edit"));
    assert_eq!(edit, ["find", "replace"]);
    assert_eq!(runs(&menu(&menus, "Notes")), ["settings"]);
    assert_eq!(
        runs(&all_items(&menus)),
        MENU_SECTIONS.iter().flat_map(|(_, entries)| entries.iter()).filter_map(|e| if let MenuEntry::Command(c) = e { Some(c.id.to_owned()) } else { None }).collect::<Vec<_>>()
    );
}

#[test]
fn no_menu_starts_or_ends_with_a_separator_or_has_two_in_a_row() {
    for live in [live_commands(), every_id(), Vec::new()] {
        for m in app_menus("Notes", &live) {
            let items: Vec<Item> = m.items.iter().map(item).collect();
            assert_ne!(items.first(), Some(&Item::Separator), "{}", m.name);
            assert_ne!(items.last(), Some(&Item::Separator), "{}", m.name);
            assert!(items.windows(2).all(|pair| !(pair[0] == Item::Separator && pair[1] == Item::Separator)), "{}", m.name);
        }
    }
}

#[test]
fn no_two_items_share_a_shortcut_and_none_takes_a_system_one() {
    for live in [live_commands(), every_id()] {
        let bindings = mac_bindings(&live);
        let keys: Vec<&str> = bindings.iter().map(|(keys, _)| keys.as_str()).collect();
        assert_eq!(keys.iter().collect::<HashSet<_>>().len(), keys.len());
        for (keys, action) in &bindings {
            if action.as_any().downcast_ref::<RunCommand>().is_some() {
                assert!(!ROLE_KEYS_ON_MAC.contains(&keys.as_str()), "{keys}");
            }
        }
    }
}

#[test]
fn only_notes_commands_and_the_kept_system_items_carry_a_shortcut() {
    let names: Vec<String> = mac_bindings(&live_commands()).into_iter().map(|(_, action)| describe(action.as_ref())).collect();
    assert_eq!(
        names,
        [
            "run:settings",
            "run:new-note",
            "run:new-tab",
            "run:close-tab",
            "run:palette",
            "run:sidebar",
            "run:list",
            "run:sourceBtn",
            "notes::Quit",
            "notes::HideOthers",
            "notes::Minimize"
        ]
    );
}

#[test]
fn no_system_item_takes_cmd_r_cmd_shift_r_cmd_w_or_cmd_h_from_notes() {
    for live in [live_commands(), every_id()] {
        for (keys, action) in mac_bindings(&live) {
            if action.as_any().downcast_ref::<RunCommand>().is_none() {
                assert!(!["cmd-r", "cmd-shift-r", "cmd-w", "cmd-h"].contains(&keys.as_str()), "{keys}");
            }
        }
    }
    let keys: Vec<String> = mac_bindings(&live_commands()).into_iter().map(|(keys, _)| keys).collect();
    assert_eq!(keys.iter().filter(|k| *k == "cmd-w").count(), 1);
}

#[test]
fn view_has_no_full_screen_item_and_does_not_end_in_a_separator() {
    let menus = app_menus("Notes", &every_id());
    for i in all_items(&menus) {
        if let Item::Action { name, .. } = i {
            assert!(!name.to_lowercase().replace(' ', "").contains("fullscreen"), "{name}");
        }
    }
    assert_ne!(menu(&menus, "View").last(), Some(&Item::Separator));
}

#[test]
fn hide_notes_is_a_plain_item_with_no_shortcut() {
    let app = menu(&app_menus("Notes", &live_commands()), "Notes");
    assert!(app.contains(&Item::Action { name: "Hide Notes".to_owned(), action: "notes::HideApp".to_owned(), os: None }));
    assert!(!mac_bindings(&live_commands()).iter().any(|(_, action)| action.name() == "notes::HideApp"));
}

#[test]
fn the_window_menu_minimizes_zooms_and_brings_windows_to_the_front() {
    let window = menu(&app_menus("Notes", &live_commands()), "Window");
    let names: Vec<String> = window
        .into_iter()
        .map(|i| match i {
            Item::Action { name, .. } => name,
            _ => "separator".to_owned(),
        })
        .collect();
    assert_eq!(names, ["Minimize", "Zoom", "separator", "Bring All to Front"]);
}

#[test]
fn mac_keystroke_turns_each_shortcut_into_a_mac_key_binding() {
    let cases = [
        ("Ctrl+W", "cmd-w"),
        ("Ctrl+\\", "cmd-\\"),
        ("Ctrl+Shift+\\", "cmd-shift-\\"),
        ("Ctrl+,", "cmd-,"),
        ("Ctrl+=", "cmd-="),
        ("Ctrl+-", "cmd--"),
        ("Ctrl+Shift+P", "cmd-shift-p"),
        ("Ctrl+Y", "cmd-shift-z"),
    ];
    for (keys, binding) in cases {
        assert_eq!(mac_keystroke(keys), binding, "{keys}");
    }
    for c in menu_command_list() {
        assert!(mac_keystroke(c.keys).starts_with("cmd-"), "{}", c.id);
    }
}

#[gpui_kit::test]
fn every_live_command_runs_in_the_window_and_others_do_not(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": [] }));
    let opened = open_at(dir.path(), NOW);
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    for id in live_commands() {
        assert!(view.update_in(cx, |w, window, cx| w.run_command(id, window, cx)), "{id}");
    }
    for id in every_id().into_iter().filter(|id| !live_commands().contains(id)) {
        assert!(!view.update_in(cx, |w, window, cx| w.run_command(id, window, cx)), "{id}");
    }
}

#[gpui_kit::test]
fn the_menu_action_and_the_key_run_the_same_toggle(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": [] }));
    let opened = open_at(dir.path(), NOW);
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    let collapsed = |cx: &mut gpui_kit::VisualTestContext| view.read_with(cx, |w, _| (w.panes().sidebar_collapsed(), w.panes().list_collapsed()));
    assert_eq!(collapsed(cx), (false, false));
    cx.dispatch_action(RunCommand { id: "sidebar".into() });
    cx.run_until_parked();
    assert_eq!(collapsed(cx), (true, false));
    cx.dispatch_action(RunCommand { id: "list".into() });
    cx.run_until_parked();
    assert_eq!(collapsed(cx), (true, true));
    let secondary = cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd" } else { "ctrl" });
    cx.simulate_keystrokes(&format!("{secondary}-\\"));
    cx.simulate_keystrokes(&format!("{secondary}-shift-\\"));
    cx.run_until_parked();
    assert_eq!(collapsed(cx), (false, false));
}

#[test]
fn the_file_menu_offers_new_note_with_its_shortcut() {
    let file = menu(&app_menus("Notes", &live_commands()), "File");
    assert_eq!(file.first(), Some(&Item::Action { name: "New note".to_owned(), action: "run:new-note".to_owned(), os: None }));
    let bindings = mac_bindings(&live_commands());
    assert!(bindings.iter().any(|(keys, action)| keys == "cmd-n" && describe(action.as_ref()) == "run:new-note"), "Cmd+N runs it");
}
