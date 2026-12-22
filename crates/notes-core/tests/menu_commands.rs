use std::collections::HashSet;

use notes_core::menu_commands::{MENU_SECTIONS, MenuCommand, MenuEntry, MenuSection, mac_accelerator, menu_command, menu_command_list, menu_entries, shortcut_text};
use proptest::prelude::*;
use serde_json::Value;

const MODIFIERS: [&str; 4] = ["Command", "Control", "Alt", "Shift"];

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/menu-commands.json")).expect("the menu fixture parses")
}

fn section_name(section: MenuSection) -> &'static str {
    match section {
        MenuSection::App => "app",
        MenuSection::File => "file",
        MenuSection::Edit => "edit",
        MenuSection::View => "view",
    }
}

fn as_json(entry: &MenuEntry) -> Value {
    match entry {
        MenuEntry::Separator => Value::from("separator"),
        MenuEntry::Command(c) => serde_json::json!({ "id": c.id, "label": c.label, "keys": c.keys, "fromAnyWindow": c.from_any_window }),
    }
}

#[test]
fn the_table_equals_notes_apps() {
    let fixture = fixture();
    let ours: Vec<Value> =
        MENU_SECTIONS.iter().map(|(section, entries)| serde_json::json!({ "name": section_name(*section), "entries": entries.iter().map(as_json).collect::<Vec<_>>() })).collect();
    assert_eq!(Value::from(ours), fixture["sections"]);
}

#[test]
fn mac_accelerator_and_shortcut_text_match_notes_app() {
    let fixture = fixture();
    let accelerators = fixture["accelerators"].as_array().expect("accelerators");
    assert!(!accelerators.is_empty());
    for case in accelerators {
        let keys = case["keys"].as_str().expect("keys");
        assert_eq!(mac_accelerator(keys), case["mac"].as_str().expect("mac"), "{keys}");
    }
    let texts = fixture["texts"].as_array().expect("texts");
    assert!(!texts.is_empty());
    for case in texts {
        let text = case["text"].as_str().expect("text");
        assert_eq!(shortcut_text(text, true), case["mac"].as_str().expect("mac"), "{text:?}");
        assert_eq!(shortcut_text(text, false), text);
    }
}

#[test]
fn every_command_id_label_and_shortcut_appears_once() {
    let list = menu_command_list();
    for field in [|c: &MenuCommand| c.id, |c: &MenuCommand| c.label, |c: &MenuCommand| c.keys] {
        let values: Vec<&str> = list.iter().map(field).collect();
        let unique: HashSet<&str> = values.iter().copied().collect();
        assert_eq!(values.len(), unique.len());
    }
}

#[test]
fn the_list_holds_every_command_in_the_sections_in_order_without_separators() {
    let from_sections: Vec<MenuCommand> = MENU_SECTIONS
        .iter()
        .flat_map(|(section, _)| menu_entries(*section).iter())
        .filter_map(|e| match e {
            MenuEntry::Command(c) => Some(*c),
            MenuEntry::Separator => None,
        })
        .collect();
    assert_eq!(menu_command_list(), from_sections);
}

#[test]
fn no_section_starts_or_ends_with_a_separator_or_has_two_in_a_row() {
    for (section, entries) in MENU_SECTIONS {
        assert_ne!(entries.first(), Some(&MenuEntry::Separator), "{section:?}");
        assert_ne!(entries.last(), Some(&MenuEntry::Separator), "{section:?}");
        assert!(entries.windows(2).all(|pair| pair != [MenuEntry::Separator, MenuEntry::Separator]), "{section:?}");
    }
}

#[test]
fn every_shortcut_is_written_the_windows_way() {
    for c in menu_command_list() {
        let rest = c.keys.strip_prefix("Ctrl+").expect("starts with Ctrl+");
        let key = rest.strip_prefix("Shift+").unwrap_or(rest);
        assert!(!key.is_empty() && !key.contains('+'), "{}", c.id);
    }
}

#[test]
fn labels_are_sentence_case_and_those_that_open_a_window_end_in_an_ellipsis() {
    for c in menu_command_list() {
        let mut chars = c.label.chars();
        assert!(chars.next().is_some_and(|first| first.is_ascii_uppercase()), "{}", c.id);
        assert!(chars.all(|ch| !ch.is_ascii_uppercase()), "{}", c.id);
    }
    for id in ["settings", "open-file", "printBtn"] {
        assert!(menu_command(id).expect("the command").label.ends_with('…'), "{id}");
    }
}

#[test]
fn the_commands_that_open_notes_from_any_window_are_the_ones_that_make_or_find_something() {
    let mut ids: Vec<&str> = menu_command_list().into_iter().filter(|c| c.from_any_window).map(|c| c.id).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["new-folder", "new-note", "open-file", "palette", "settings"]);
}

#[test]
fn menu_command_finds_a_command_by_id_and_refuses_an_unknown_one() {
    assert_eq!(menu_command("new-note").map(|c| c.label), Ok("New note"));
    assert_eq!(menu_command("no-such-command"), Err("No menu command \"no-such-command\"".to_owned()));
}

#[test]
fn mac_accelerator_writes_each_shortcut_the_way_a_mac_reads_it() {
    let cases = [
        ("Ctrl+N", "Command+N"),
        ("Ctrl+Shift+N", "Command+Shift+N"),
        ("Ctrl+,", "Command+,"),
        ("Ctrl+\\", "Command+\\"),
        ("Ctrl+Shift+\\", "Command+Shift+\\"),
        ("Ctrl+=", "Command+="),
        ("Ctrl+-", "Command+-"),
        ("Ctrl+0", "Command+0"),
        ("Ctrl+Alt+J", "Command+Alt+J"),
        ("Ctrl+Y", "Command+Shift+Z"),
        ("Ctrl+Shift+[", "Command+Alt+["),
        ("Ctrl+Alt+[", "Control+Alt+["),
        ("Ctrl+Space", "Control+Space"),
    ];
    for (keys, accelerator) in cases {
        assert_eq!(mac_accelerator(keys), accelerator, "{keys}");
    }
}

#[test]
fn every_menu_shortcut_becomes_a_command_shortcut() {
    for c in menu_command_list() {
        assert!(mac_accelerator(c.keys).starts_with("Command+"), "{}", c.id);
    }
}

proptest! {
    #[test]
    fn mac_accelerator_keeps_the_key_and_every_modifier(
        ctrl in any::<bool>(),
        shift in any::<bool>(),
        alt in any::<bool>(),
        key in prop::sample::select(vec!["A", "N", "Z", "0", "9", ",", ".", ";", "/", "=", "-", "`", "'", "F1", "F12", "Enter", "Tab", "Up", "PageDown"]),
    ) {
        let mods: Vec<&str> = [("Ctrl", ctrl), ("Shift", shift), ("Alt", alt)].into_iter().filter(|(_, on)| *on).map(|(m, _)| m).collect();
        let keys = mods.iter().copied().chain([key]).collect::<Vec<_>>().join("+");
        prop_assume!(keys != "Ctrl+Y");
        let accelerator = mac_accelerator(&keys);
        let out: Vec<&str> = accelerator.split('+').collect();
        prop_assert_eq!(out.last().copied(), Some(key));
        prop_assert!(out[..out.len() - 1].iter().all(|part| MODIFIERS.contains(part)));
        prop_assert_eq!(out.len(), mods.len() + 1);
        prop_assert_eq!(out[..out.len() - 1].iter().collect::<HashSet<_>>().len(), mods.len());
    }
}
