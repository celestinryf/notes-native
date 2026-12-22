const MAC_CHORDS: [(&str, &str); 7] = [
    ("Ctrl+Y", "Cmd+Shift+Z"),
    ("Ctrl+Space", "Control+Space"),
    ("Ctrl+Shift+[", "Cmd+Option+["),
    ("Ctrl+Shift+]", "Cmd+Option+]"),
    ("Ctrl+Alt+[", "Control+Option+["),
    ("Ctrl+Alt+]", "Control+Option+]"),
    ("Ctrl+Shift+Del", "Cmd+Shift+Delete"),
];

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn replace_word(text: &str, word: &str, with: &str, ends: impl Fn(Option<char>) -> bool) -> String {
    let mut out = String::new();
    let mut from = 0;
    for (at, _) in text.match_indices(word) {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        if !before.is_some_and(is_word) && ends(after) {
            out.push_str(&text[from..at]);
            out.push_str(with);
            from = at + word.len();
        }
    }
    out.push_str(&text[from..]);
    out
}

pub fn shortcut_text(text: &str, mac: bool) -> String {
    if !mac {
        return text.to_owned();
    }
    let chords = MAC_CHORDS.iter().fold(text.to_owned(), |out, (other, mac)| out.split(other).collect::<Vec<_>>().join(mac));
    let ctrl = replace_word(&chords, "Ctrl", "Cmd", |after| matches!(after, None | Some('+' | ' ')));
    replace_word(&ctrl, "Alt", "Option", |after| matches!(after, None | Some('+')))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuCommand {
    pub id: &'static str,
    pub label: &'static str,
    pub keys: &'static str,
    pub from_any_window: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    Command(MenuCommand),
    Separator,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuSection {
    App,
    File,
    Edit,
    View,
}

const fn command(id: &'static str, label: &'static str, keys: &'static str) -> MenuEntry {
    MenuEntry::Command(MenuCommand { id, label, keys, from_any_window: false })
}

const fn anywhere(id: &'static str, label: &'static str, keys: &'static str) -> MenuEntry {
    MenuEntry::Command(MenuCommand { id, label, keys, from_any_window: true })
}

const SEPARATOR: MenuEntry = MenuEntry::Separator;

pub const APP: [MenuEntry; 1] = [anywhere("settings", "Settings…", "Ctrl+,")];

pub const FILE: [MenuEntry; 9] = [
    anywhere("new-note", "New note", "Ctrl+N"),
    anywhere("new-folder", "New folder", "Ctrl+Shift+N"),
    command("new-tab", "New tab", "Ctrl+T"),
    anywhere("open-file", "Open a file as a note…", "Ctrl+O"),
    SEPARATOR,
    command("close-tab", "Close this tab", "Ctrl+W"),
    command("save", "Save", "Ctrl+S"),
    SEPARATOR,
    command("printBtn", "Print…", "Ctrl+Shift+P"),
];

pub const EDIT: [MenuEntry; 2] = [command("find", "Find in this note", "Ctrl+F"), command("replace", "Find and replace", "Ctrl+H")];

pub const VIEW: [MenuEntry; 11] = [
    anywhere("palette", "Command palette", "Ctrl+P"),
    SEPARATOR,
    command("sidebar", "Show or hide the sidebar", "Ctrl+\\"),
    command("list", "Show or hide the note list", "Ctrl+Shift+\\"),
    command("sourceBtn", "Switch between source and rendered view", "Ctrl+E"),
    SEPARATOR,
    command("reload-page", "Reload the page", "Ctrl+R"),
    SEPARATOR,
    command("zoom-in", "Zoom in", "Ctrl+="),
    command("zoom-out", "Zoom out", "Ctrl+-"),
    command("zoom-reset", "Actual size", "Ctrl+0"),
];

pub const MENU_SECTIONS: [(MenuSection, &[MenuEntry]); 4] = [(MenuSection::App, &APP), (MenuSection::File, &FILE), (MenuSection::Edit, &EDIT), (MenuSection::View, &VIEW)];

pub fn menu_entries(section: MenuSection) -> &'static [MenuEntry] {
    MENU_SECTIONS.iter().find(|(s, _)| *s == section).map_or(&[], |(_, entries)| entries)
}

pub fn menu_command_list() -> Vec<MenuCommand> {
    MENU_SECTIONS
        .iter()
        .flat_map(|(_, entries)| entries.iter())
        .filter_map(|entry| match entry {
            MenuEntry::Command(command) => Some(*command),
            MenuEntry::Separator => None,
        })
        .collect()
}

pub fn menu_command(id: &str) -> Result<MenuCommand, String> {
    menu_command_list().into_iter().find(|c| c.id == id).ok_or_else(|| format!("No menu command \"{id}\""))
}

fn accelerator_part(part: &str) -> &str {
    match part {
        "Cmd" => "Command",
        "Option" => "Alt",
        other => other,
    }
}

pub fn mac_accelerator(keys: &str) -> String {
    shortcut_text(keys, true).split('+').map(accelerator_part).collect::<Vec<_>>().join("+")
}
