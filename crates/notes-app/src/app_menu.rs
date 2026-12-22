use gpui_kit::base::input::{Redo, Undo};
use gpui_kit::{Action, App, KeyBinding, Menu, MenuItem, OsAction, SharedString, SystemMenuType, actions};
use notes_core::menu_commands::{MenuEntry, MenuSection, mac_accelerator, menu_entries};
use serde::Deserialize;

use crate::background::{Background, Quit, Shown};

#[derive(Action, Clone, Debug, PartialEq, Eq, Deserialize)]
#[action(namespace = notes, no_json)]
pub struct RunCommand {
    pub id: SharedString,
}

actions!(notes, [HideApp, HideOthers, ShowAll, Minimize, Zoom, BringAllToFront]);

pub fn live_commands() -> Vec<&'static str> {
    crate::commands::menu_ids()
}

fn key_part(part: &str) -> String {
    match part {
        "Command" => "cmd".to_owned(),
        "Control" => "ctrl".to_owned(),
        "Alt" => "alt".to_owned(),
        "Shift" => "shift".to_owned(),
        key => key.to_lowercase(),
    }
}

pub fn mac_keystroke(keys: &str) -> String {
    let accelerator = mac_accelerator(keys);
    let (mods, key) = match accelerator.rsplit_once('+') {
        Some((mods, "")) => (mods.strip_suffix('+').unwrap_or(mods), "+"),
        Some((mods, key)) => (mods, key),
        None => ("", accelerator.as_str()),
    };
    mods.split('+').filter(|m| !m.is_empty()).map(key_part).chain([key_part(key)]).collect::<Vec<_>>().join("-")
}

fn tidy(items: Vec<MenuItem>) -> Vec<MenuItem> {
    let mut out: Vec<MenuItem> = Vec::with_capacity(items.len());
    for item in items {
        let separator = matches!(item, MenuItem::Separator);
        if separator && out.last().is_none_or(|last| matches!(last, MenuItem::Separator)) {
            continue;
        }
        out.push(item);
    }
    if out.last().is_some_and(|last| matches!(last, MenuItem::Separator)) {
        out.pop();
    }
    out
}

fn commands(section: MenuSection, live: &[&str]) -> Vec<MenuItem> {
    menu_entries(section)
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Separator => Some(MenuItem::separator()),
            MenuEntry::Command(c) if live.contains(&c.id) => Some(MenuItem::action(c.label, RunCommand { id: c.id.into() })),
            MenuEntry::Command(_) => None,
        })
        .collect()
}

pub fn app_menus(app_name: &str, live: &[&str]) -> Vec<Menu> {
    let mut app = vec![MenuItem::os_submenu("Services", SystemMenuType::Services), MenuItem::separator()];
    app.extend(commands(MenuSection::App, live));
    app.extend([
        MenuItem::separator(),
        MenuItem::action(format!("Hide {app_name}"), HideApp),
        MenuItem::action("Hide Others", HideOthers),
        MenuItem::action("Show All", ShowAll),
        MenuItem::separator(),
        MenuItem::action(format!("Quit {app_name}"), Quit),
    ]);
    let mut edit = vec![
        MenuItem::os_action("Undo", Undo, OsAction::Undo),
        MenuItem::os_action("Redo", Redo, OsAction::Redo),
        MenuItem::separator(),
        MenuItem::os_action("Cut", gpui_kit::base::input::Cut, OsAction::Cut),
        MenuItem::os_action("Copy", gpui_kit::base::input::Copy, OsAction::Copy),
        MenuItem::os_action("Paste", gpui_kit::base::input::Paste, OsAction::Paste),
        MenuItem::os_action("Select All", gpui_kit::base::input::SelectAll, OsAction::SelectAll),
        MenuItem::separator(),
    ];
    edit.extend(commands(MenuSection::Edit, live));
    let window = vec![MenuItem::action("Minimize", Minimize), MenuItem::action("Zoom", Zoom), MenuItem::separator(), MenuItem::action("Bring All to Front", BringAllToFront)];
    vec![
        Menu::new(app_name.to_owned()).items(tidy(app)),
        Menu::new("File").items(tidy(commands(MenuSection::File, live))),
        Menu::new("Edit").items(tidy(edit)),
        Menu::new("View").items(tidy(commands(MenuSection::View, live))),
        Menu::new("Window").items(tidy(window)),
    ]
}

pub fn menus_for(mac: bool, app_name: &str, live: &[&str]) -> Option<Vec<Menu>> {
    mac.then(|| app_menus(app_name, live))
}

pub fn mac_bindings(live: &[&str]) -> Vec<(String, Box<dyn Action>)> {
    let mut bindings: Vec<(String, Box<dyn Action>)> = menu_entries(MenuSection::App)
        .iter()
        .chain(menu_entries(MenuSection::File))
        .chain(menu_entries(MenuSection::Edit))
        .chain(menu_entries(MenuSection::View))
        .filter_map(|entry| match entry {
            MenuEntry::Command(c) if live.contains(&c.id) => Some((mac_keystroke(c.keys), Box::new(RunCommand { id: c.id.into() }) as Box<dyn Action>)),
            _ => None,
        })
        .collect();
    bindings.push(("cmd-q".to_owned(), Box::new(Quit)));
    bindings.push(("cmd-alt-h".to_owned(), Box::new(HideOthers)));
    bindings.push(("cmd-m".to_owned(), Box::new(Minimize)));
    bindings
}

fn on_active_window(cx: &mut App, act: impl FnOnce(&mut gpui_kit::Window)) {
    if let Some(window) = cx.active_window() {
        let _ = window.update(cx, |_, window, _| act(window));
    }
}

pub fn install(app_name: &str, cx: &mut App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let live = live_commands();
    let bindings: Vec<KeyBinding> = mac_bindings(&live).into_iter().filter_map(|(keys, action)| KeyBinding::load(&keys, action, None, false, None, cx).ok()).collect();
    cx.bind_keys(bindings);
    cx.on_action(|_: &HideApp, cx| Background::with_window(Some(Shown::Hide), cx));
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Minimize, cx| on_active_window(cx, |window| window.minimize_window()));
    cx.on_action(|_: &Zoom, cx| on_active_window(cx, |window| window.zoom_window()));
    cx.on_action(|_: &BringAllToFront, cx| cx.activate(true));
    if let Some(menus) = menus_for(true, app_name, &live) {
        cx.set_menus(menus);
    }
}
