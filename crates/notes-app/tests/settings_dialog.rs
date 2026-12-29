use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, Entity, Keystroke, Modifiers, TestAppContext, VisualTestContext, Window, px, size};
use notes_app::background::Background;
use notes_app::band::Os;
use notes_app::commands::{Act, Facts, lookup};
use notes_app::hotkey::Registrar;
use notes_app::library::{LIBRARY_FILE, OpenLibrary, open, open_read_only};
use notes_app::settings_dialog::{
    Control, Draft, MAC, READ_ONLY_NOTE, SECTIONS, SettingsDialog, SettingsEvent, UNSAVED, adds_a_modifier, clean_hex, filter, held_partial, localize, match_ranges,
    menu_keys_pressed, pressed_from, row_matches, row_shown, setting_name,
};
use notes_app::theme::Mode;
use notes_app::window::NotesWindow;
use notes_core::accelerator::{Pressed, display_accelerator, hotkey_text, parse_accelerator};
use notes_core::model::Settings;
use notes_core::search::tokenize;
use notes_core::store::Store;
use proptest::prelude::*;
use serde_json::{Value, json};

const NOW: i64 = 1_797_724_800_000;
const PRIMARY: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

#[derive(Default)]
struct FakeKeys {
    taken: Vec<String>,
    tried: Rc<RefCell<Vec<String>>>,
}

impl Registrar for FakeKeys {
    fn unregister_all(&mut self) {}

    fn register(&mut self, accelerator: &str) -> bool {
        self.tried.borrow_mut().push(accelerator.to_owned());
        !self.taken.iter().any(|t| t == accelerator)
    }
}

fn library(settings: Value) -> Value {
    json!({
        "schemaVersion": 1,
        "settings": settings,
        "folders": [],
        "vaults": [],
        "notes": [{ "id": "n1", "title": "First", "body": "Hello", "tags": [], "folderId": null, "pinned": false, "createdAt": NOW, "updatedAt": NOW }],
    })
}

fn writable(dir: &std::path::Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

struct Opened<'a> {
    cx: &'a mut VisualTestContext,
    view: Entity<NotesWindow>,
    tried: Rc<RefCell<Vec<String>>>,
    _dir: tempfile::TempDir,
}

fn start<'a>(cx: &'a mut TestAppContext, settings: Value, read_only: bool, taken: &[&str]) -> Opened<'a> {
    let dir = tempfile::tempdir().expect("a scratch folder");
    std::fs::write(dir.path().join(LIBRARY_FILE), library(settings).to_string()).expect("the library is written");
    let opened = if read_only { open_read_only(dir.path()) } else { writable(dir.path()) };
    let tried: Rc<RefCell<Vec<String>>> = Rc::default();
    let keys = FakeKeys { taken: taken.iter().map(|t| (*t).to_owned()).collect(), tried: Rc::clone(&tried) };
    cx.update(|cx| {
        gpui_kit::init(cx);
        Background::install(Box::new(keys), Rc::new(|_, _: &mut Window, _: &mut App| {}), true, cx);
    });
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1280.0), px(800.0)));
    cx.run_until_parked();
    Opened { cx, view, tried, _dir: dir }
}

fn dialog(o: &mut Opened<'_>) -> Entity<SettingsDialog> {
    o.view.read_with(o.cx, |w, _| w.settings_dialog().clone())
}

fn is_open(o: &mut Opened<'_>) -> bool {
    let d = dialog(o);
    d.read_with(o.cx, |d, _| d.is_open())
}

fn saved(o: &mut Opened<'_>) -> Settings {
    o.view.read_with(o.cx, |w, _| w.library().store.settings().clone())
}

fn previewed(o: &mut Opened<'_>) -> Option<Settings> {
    o.view.read_with(o.cx, |w, _| w.library().preview.clone())
}

fn open_settings(o: &mut Opened<'_>) {
    o.cx.simulate_keystrokes(&format!("{PRIMARY}-,"));
    o.cx.run_until_parked();
    assert!(is_open(o), "{PRIMARY}-, opens Settings");
}

fn click(o: &mut Opened<'_>, selector: &'static str) {
    let at = o.cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn")).center();
    o.cx.simulate_click(at, Modifiers::none());
    o.cx.run_until_parked();
}

fn toast(o: &mut Opened<'_>) -> Option<String> {
    o.view.read_with(o.cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

fn keystroke(text: &'static str) -> Keystroke {
    Keystroke::parse(text).expect("a keystroke")
}

#[test]
fn every_shown_row_is_found_by_its_own_label() {
    for section in &SECTIONS {
        for row in section.rows {
            assert!(row_matches(row, &tokenize(&localize(row.label, Os::CURRENT))), "{:?}", row.control);
        }
    }
    let all = filter("");
    assert!(all.any);
    let shown: usize = SECTIONS.iter().map(|s| s.rows.iter().filter(|r| row_shown(r.control)).count()).sum();
    assert_eq!(all.rows.iter().map(Vec::len).sum::<usize>(), shown);
}

#[test]
fn search_keeps_only_rows_with_every_word_and_section_titles_do_not_count() {
    let width = filter("width");
    assert_eq!(width.rows[0], Vec::<usize>::new());
    assert_eq!(width.rows[1], Vec::<usize>::new());
    assert_eq!(width.rows[2], vec![0], "the column width row, whose check reads Use the full width");
    let both = filter("column narrower");
    assert_eq!(both.rows[2], vec![0, 1], "both column rows say narrower");
    assert_eq!(filter("comfortable range").rows[2], vec![0]);
    let none = filter("qqqq");
    assert!(!none.any);
    assert!(none.rows.iter().all(Vec::is_empty));
    assert!(!filter("general").any, "a section title is not a row, as in notes-app");
    assert_eq!(filter("SEPIA").rows[1], vec![1], "names inside a row are searched, in any case");
}

#[test]
fn rows_that_need_a_login_item_or_window_level_only_show_where_the_port_has_them() {
    assert_eq!(row_shown(Control::OpenAtLogin), cfg!(any(windows, target_os = "macos")));
    assert_eq!(row_shown(Control::AlwaysOnTop), cfg!(any(windows, target_os = "macos")));
    assert!(row_shown(Control::Hotkey));
}

#[test]
fn matches_are_marked_whole_and_merged() {
    assert_eq!(match_ranges("Use the full width of the pane", "width"), vec![13..18]);
    assert_eq!(match_ranges("Column width", "col umn"), vec![0..6]);
    assert_eq!(match_ranges("Column width", ""), Vec::<std::ops::Range<usize>>::new());
}

#[test]
fn the_draft_keeps_only_real_changes_in_the_order_they_were_made() {
    let mut draft = Draft::new(Settings::default());
    assert!(!draft.is_dirty());
    draft.set("colorScheme", json!("forest"));
    draft.set("theme", json!("dark"));
    assert_eq!(draft.dirty_keys(), vec!["colorScheme", "theme"]);
    assert_eq!(draft.unsaved_line(), "Not saved yet: Colour scheme, Theme.");
    draft.set("colorScheme", json!("notes"));
    assert_eq!(draft.dirty_keys(), vec!["theme"], "going back to the saved value is no change");
    assert_eq!(draft.settings().theme, "dark");
    assert_eq!(draft.saved().theme, "system");
    draft.set("editorWidth", json!(5));
    assert_eq!(draft.settings().editor_width, 480, "the preview is sanitized like a save");
    assert_eq!(setting_name("sidebarCollapsed"), "Hide the sidebar");
    assert_eq!(setting_name("unknownKey"), "unknownKey");
}

#[test]
fn custom_colours_take_six_digit_hex_only() {
    assert_eq!(clean_hex("#A1b2C3"), Some("#a1b2c3".to_owned()));
    assert_eq!(clean_hex(" a1b2c3 "), Some("#a1b2c3".to_owned()));
    assert_eq!(clean_hex("#abc"), None);
    assert_eq!(clean_hex("#a1b2cg"), None);
    assert_eq!(clean_hex(""), None);
}

#[test]
fn gpui_keys_become_the_keys_notes_app_reads() {
    let pressed = pressed_from(&keystroke("ctrl-alt-n"));
    assert_eq!(pressed, Pressed::Value("Control+Alt+N".to_owned()));
    assert_eq!(pressed_from(&keystroke("ctrl-alt-up")), Pressed::Value("Control+Alt+Up".to_owned()));
    assert_eq!(pressed_from(&keystroke("ctrl-shift-f12")), Pressed::Value("Control+Shift+F12".to_owned()));
    assert_eq!(pressed_from(&keystroke("alt-space")), Pressed::Value("Alt+Space".to_owned()));
    assert_eq!(pressed_from(&keystroke("cmd-j")), Pressed::Value("Super+J".to_owned()));
    assert_eq!(pressed_from(&keystroke("ctrl-j")), Pressed::Value("Control+J".to_owned()));
    assert_eq!(held_partial(&Modifiers { control: true, alt: true, ..Modifiers::default() }), Some("Control+Alt+".to_owned()));
    assert_eq!(held_partial(&Modifiers::default()), None);
}

#[gpui_kit::test]
async fn ctrl_comma_the_sidebar_button_and_the_palette_open_settings(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), false, &[]);
    open_settings(&mut o);
    o.cx.simulate_keystrokes("escape");
    o.cx.run_until_parked();
    assert!(!is_open(&mut o), "Escape with nothing changed closes it");
    click(&mut o, "settings-button");
    assert!(is_open(&mut o), "the sidebar's Settings button opens it");
    let (command, ok) = lookup("settings", &Facts::default()).expect("a registry command");
    assert!(ok);
    assert_eq!((command.act, command.keys, command.title.as_str()), (Act::Settings, "Ctrl+,", "Settings…"));
}

#[gpui_kit::test]
async fn the_hotkey_field_commits_a_press_and_a_typed_combination_on_blur(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), false, &[]);
    open_settings(&mut o);
    click(&mut o, "hotkey-field");
    o.cx.simulate_keystrokes("ctrl-alt-k");
    o.cx.run_until_parked();
    let d = dialog(&mut o);
    assert_eq!(d.read_with(o.cx, |d, _| d.draft().settings().hotkey), "Control+Alt+K");
    assert_eq!(d.read_with(o.cx, |d, _| d.hotkey_shown().to_owned()), hotkey_text("Control+Alt+K", MAC));
    d.update(o.cx, |d, cx| d.type_hotkey("Ctrl+Shift+L", cx));
    click(&mut o, "settings-search");
    assert_eq!(d.read_with(o.cx, |d, _| d.draft().settings().hotkey), "Control+Shift+L", "leaving the field commits what it shows");
    click(&mut o, "hotkey-field");
    d.update(o.cx, |d, cx| d.type_hotkey("Ctrl+", cx));
    click(&mut o, "settings-search");
    assert_eq!(d.read_with(o.cx, |d, _| d.hotkey_shown().to_owned()), hotkey_text("Control+Shift+L", MAC), "a half combination goes back to the draft");
    click(&mut o, "hotkey-field");
    d.update(o.cx, |d, cx| d.type_hotkey("Shift+K", cx));
    click(&mut o, "settings-search");
    let error = d.read_with(o.cx, |d, _| d.hotkey_error().to_owned());
    assert!(error.contains("together with the key"), "{error}");
    assert_eq!(d.read_with(o.cx, |d, _| d.draft().settings().hotkey), "Control+Shift+L", "an invalid combination is not taken");
}

#[gpui_kit::test]
async fn a_taken_hotkey_shows_the_error_under_the_field_and_keeps_the_old_one(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), false, &["Control+Alt+J"]);
    open_settings(&mut o);
    click(&mut o, "hotkey-field");
    o.cx.simulate_keystrokes("ctrl-alt-j");
    o.cx.run_until_parked();
    click(&mut o, "nav-set-appearance");
    click(&mut o, "scheme-forest");
    click(&mut o, "settings-save");
    let d = dialog(&mut o);
    let error = d.read_with(o.cx, |d, _| d.hotkey_error().to_owned());
    assert_eq!(error, format!("Could not bind {}. Another app may own it.", display_accelerator("Control+Alt+J", MAC)));
    assert!(o.cx.debug_bounds("hotkey-error").is_some(), "the error shows under the field");
    assert!(is_open(&mut o), "the dialog stays open");
    let now = saved(&mut o);
    assert_eq!(now.hotkey, "CommandOrControl+Alt+N");
    assert_eq!(now.color_scheme, "forest", "the other changes are saved, as in notes-app");
    assert_eq!(o.tried.borrow().last().map(String::as_str), Some("CommandOrControl+Alt+N"), "the old hotkey is registered again");
    assert_eq!(d.read_with(o.cx, |d, _| d.hotkey_shown().to_owned()), hotkey_text("CommandOrControl+Alt+N", MAC));
}

#[gpui_kit::test]
async fn a_free_hotkey_is_saved_and_named_in_the_toast(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), false, &[]);
    open_settings(&mut o);
    click(&mut o, "hotkey-field");
    o.cx.simulate_keystrokes("ctrl-alt-k");
    o.cx.run_until_parked();
    click(&mut o, "settings-save");
    assert!(!is_open(&mut o));
    assert_eq!(saved(&mut o).hotkey, "Control+Alt+K");
    assert_eq!(toast(&mut o), Some(format!("Settings saved. Hotkey is now {}", display_accelerator("Control+Alt+K", MAC))));
}

#[gpui_kit::test]
async fn a_scheme_swatch_previews_at_once_and_save_changes_keeps_it(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({ "theme": "light" }), false, &[]);
    let before = o.view.read_with(o.cx, |w, _| w.theme());
    open_settings(&mut o);
    click(&mut o, "nav-set-appearance");
    let d = dialog(&mut o);
    assert_eq!(d.read_with(o.cx, |d, _| d.active_section()), Some(1), "the link marks its section");
    click(&mut o, "scheme-forest");
    assert_eq!(previewed(&mut o).map(|s| s.color_scheme), Some("forest".to_owned()));
    assert_ne!(o.view.read_with(o.cx, |w, _| w.theme()), before, "the window repaints in the new scheme");
    assert_eq!(saved(&mut o).color_scheme, "notes", "nothing is saved yet");
    assert!(o.cx.debug_bounds("settings-note").is_some());
    assert!(d.read_with(o.cx, |d, _| d.draft().is_dirty()));
    click(&mut o, "settings-save");
    assert!(!is_open(&mut o));
    assert_eq!(saved(&mut o).color_scheme, "forest");
    assert_eq!(previewed(&mut o), None);
    assert_eq!(toast(&mut o).as_deref(), Some("Settings saved"));
    let file = std::fs::read_to_string(o._dir.path().join(LIBRARY_FILE)).expect("the library file");
    assert!(file.contains("\"colorScheme\": \"forest\"") || file.contains("\"colorScheme\":\"forest\""), "the change is on disk");
}

#[gpui_kit::test]
async fn the_theme_menu_previews_dark(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({ "theme": "light" }), false, &[]);
    open_settings(&mut o);
    click(&mut o, "nav-set-appearance");
    click(&mut o, "theme-trigger");
    let d = dialog(&mut o);
    assert!(d.read_with(o.cx, |d, _| d.theme_menu_open()));
    click(&mut o, "theme-option-dark");
    assert!(!d.read_with(o.cx, |d, _| d.theme_menu_open()));
    assert_eq!(previewed(&mut o).map(|s| s.theme), Some("dark".to_owned()));
    assert_eq!(o.view.read_with(o.cx, |w, _| w.theme().mode), Mode::Dark);
}

#[gpui_kit::test]
async fn choosing_a_theme_with_enter_keeps_the_keyboard_on_the_select(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({ "theme": "light" }), false, &[]);
    open_settings(&mut o);
    click(&mut o, "nav-set-appearance");
    click(&mut o, "theme-trigger");
    let d = dialog(&mut o);
    o.cx.simulate_keystrokes("down enter");
    o.cx.run_until_parked();
    assert!(!d.read_with(o.cx, |d, _| d.theme_menu_open()));
    assert_eq!(previewed(&mut o).map(|s| s.theme), Some("dark".to_owned()));
    o.cx.simulate_keystrokes("enter");
    o.cx.run_until_parked();
    assert!(d.read_with(o.cx, |d, _| d.theme_menu_open()), "Enter opens the menu again without a click");
}

#[gpui_kit::test]
async fn closing_with_unsaved_changes_asks_and_each_choice_does_what_it_says(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({ "theme": "light" }), false, &[]);
    let before = o.view.read_with(o.cx, |w, _| w.theme());
    open_settings(&mut o);
    click(&mut o, "hide-sidebar");
    assert!(!o.view.read_with(o.cx, |w, _| w.panes().sidebar_collapsed()), "hiding the sidebar waits for Save, as in notes-app");
    click(&mut o, "settings-cancel");
    let d = dialog(&mut o);
    assert!(d.read_with(o.cx, |d, _| d.is_asking()));
    assert!(o.cx.debug_bounds("settings-prompt-list").is_some());
    assert_eq!(d.read_with(o.cx, |d, _| d.draft().unsaved_line()), "Not saved yet: Hide the sidebar.");

    click(&mut o, "prompt-keep");
    assert!(is_open(&mut o) && !d.read_with(o.cx, |d, _| d.is_asking()), "Keep editing goes back to the dialog");

    click(&mut o, "nav-set-appearance");
    click(&mut o, "scheme-rose");
    assert_eq!(d.read_with(o.cx, |d, _| d.draft().unsaved_line()), "Not saved yet: Hide the sidebar, Colour scheme.");
    o.cx.simulate_keystrokes("escape");
    o.cx.run_until_parked();
    assert!(d.read_with(o.cx, |d, _| d.is_asking()), "Escape asks too");
    click(&mut o, "prompt-discard");
    assert!(!is_open(&mut o));
    assert_eq!(previewed(&mut o), None);
    assert!(!o.view.read_with(o.cx, |w, _| w.panes().sidebar_collapsed()), "Discard leaves the sidebar shown");
    assert_eq!(o.view.read_with(o.cx, |w, _| w.theme()), before, "and the colours");
    assert_eq!(saved(&mut o).color_scheme, "notes");

    open_settings(&mut o);
    click(&mut o, "hide-sidebar");
    click(&mut o, "nav-set-appearance");
    click(&mut o, "scheme-ocean");
    click(&mut o, "settings-cancel");
    click(&mut o, "prompt-save");
    assert!(!is_open(&mut o));
    assert_eq!(saved(&mut o).color_scheme, "ocean", "Save and close saves");
    assert!(saved(&mut o).sidebar_collapsed);
    assert!(o.view.read_with(o.cx, |w, _| w.panes().sidebar_collapsed()), "the saved sidebar setting hides the sidebar");
}

#[gpui_kit::test]
async fn search_filters_rows_shows_the_empty_line_and_escape_clears_it(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), false, &[]);
    open_settings(&mut o);
    o.cx.simulate_input("width");
    o.cx.run_until_parked();
    assert!(o.cx.debug_bounds("section-set-writing").is_some());
    assert!(o.cx.debug_bounds("section-set-general").is_none());
    assert!(o.cx.debug_bounds("width-slider").is_some());
    assert!(o.cx.debug_bounds("align-group").is_none(), "the column position row does not match");
    assert!(o.cx.debug_bounds("settings-empty").is_none());
    let d = dialog(&mut o);
    d.update_in(o.cx, |d, window, cx| d.set_query("qqqq", window, cx));
    o.cx.run_until_parked();
    assert!(o.cx.debug_bounds("settings-empty").is_some(), "No settings match");
    assert_eq!(d.read_with(o.cx, |d, _| d.active_section()), None, "no section is marked when none shows");
    assert!(o.cx.debug_bounds("section-set-writing").is_none());
    click(&mut o, "settings-search");
    o.cx.simulate_keystrokes("escape");
    o.cx.run_until_parked();
    assert_eq!(d.read_with(o.cx, |d, _| d.query().to_owned()), "", "Escape clears the search first");
    assert!(is_open(&mut o));
    assert!(o.cx.debug_bounds("section-set-general").is_some());
}

#[gpui_kit::test]
async fn the_column_rows_preview_and_save(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), false, &[]);
    open_settings(&mut o);
    click(&mut o, "nav-set-writing");
    click(&mut o, "align-right");
    assert_eq!(previewed(&mut o).map(|s| s.editor_align), Some("right".to_owned()));
    click(&mut o, "full-width");
    assert_eq!(previewed(&mut o).map(|s| s.editor_width), Some(0), "full width is a width of 0");
    click(&mut o, "full-width");
    assert_eq!(previewed(&mut o).map(|s| s.editor_width), Some(760));
    let d = dialog(&mut o);
    d.update_in(o.cx, |d, window, cx| d.set_column_width(900.0, window, cx));
    click(&mut o, "settings-save");
    let now = saved(&mut o);
    assert_eq!((now.editor_align.as_str(), now.editor_width), ("right", 900));
}

#[gpui_kit::test]
async fn a_read_only_library_turns_save_off_and_says_why(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), true, &[]);
    open_settings(&mut o);
    assert!(o.cx.debug_bounds("settings-note").is_some());
    let note_shown = o.cx.debug_bounds("settings-note").is_some();
    assert!(note_shown);
    click(&mut o, "nav-set-appearance");
    click(&mut o, "scheme-forest");
    let d = dialog(&mut o);
    assert!(d.read_with(o.cx, |d, _| d.draft().is_dirty()));
    assert_eq!(d.read_with(o.cx, |d, _| d.note_text()), READ_ONLY_NOTE, "the note says why Save is off");
    click(&mut o, "settings-save");
    assert!(is_open(&mut o), "Save does nothing");
    assert_eq!(saved(&mut o).color_scheme, "notes");
    let saved_now = d.update_in(o.cx, |d, window, cx| d.save(window, cx));
    assert!(!saved_now, "saving is refused in a read-only library");
    o.cx.simulate_keystrokes("escape");
    o.cx.run_until_parked();
    assert!(!is_open(&mut o), "there is nothing to ask about when nothing can be saved");
    assert_eq!(previewed(&mut o), None);
    assert!(!READ_ONLY_NOTE.is_empty() && !UNSAVED.is_empty());
}

#[test]
fn only_a_new_modifier_shows_a_partial_combination() {
    let ctrl = Modifiers { control: true, ..Modifiers::default() };
    let ctrl_alt = Modifiers { control: true, alt: true, ..Modifiers::default() };
    assert!(adds_a_modifier(&Modifiers::default(), &ctrl));
    assert!(adds_a_modifier(&ctrl, &ctrl_alt));
    assert!(!adds_a_modifier(&ctrl_alt, &ctrl), "letting go of a key keeps what the field shows");
    assert!(!adds_a_modifier(&ctrl, &ctrl));
    assert!(!adds_a_modifier(&ctrl, &Modifiers { alt: true, ..Modifiers::default() }), "a swap is not a superset");
}

#[test]
fn a_mac_menu_shortcut_becomes_a_hotkey() {
    assert_eq!(menu_keys_pressed("Ctrl+N", true), Some(Pressed::Value("Super+N".to_owned())));
    assert_eq!(menu_keys_pressed("Ctrl+Shift+N", true), Some(Pressed::Value("Shift+Super+N".to_owned())));
    assert_eq!(menu_keys_pressed("Ctrl+N", false), Some(Pressed::Value("Control+N".to_owned())));
    assert_eq!(menu_keys_pressed("N", true), None, "a key with no modifier is no shortcut");
}

#[test]
fn the_copy_names_the_keys_and_the_system_of_each_platform() {
    let help = "Press Ctrl, Alt, or Win plus a key, or follow whichever Windows is using.";
    assert_eq!(localize(help, Os::Windows), help);
    assert_eq!(localize(help, Os::MacOs), "Press Cmd, Control, or Option plus a key, or follow whichever macOS is using.");
    assert_eq!(localize(help, Os::Linux), "Press Ctrl, Alt, or Super plus a key, or follow whichever the system is using.");
    assert_eq!(localize("Press Ctrl+F to search.", Os::MacOs), "Press Cmd+F to search.");
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, rng_seed: proptest::test_runner::RngSeed::Fixed(72), ..ProptestConfig::default() })]

    #[test]
    fn marks_are_sorted_apart_and_cover_only_query_words(text in "[a-zA-Z ]{0,40}", query in "[a-zA-Z ]{0,12}") {
        let ranges = match_ranges(&text, &query);
        let words = tokenize(&query);
        for pair in ranges.windows(2) {
            prop_assert!(pair[0].end < pair[1].start, "marks are sorted and never touch: {ranges:?}");
        }
        for range in &ranges {
            prop_assert!(range.start < range.end && range.end <= text.len());
            let marked = text[range.clone()].to_lowercase();
            prop_assert!(words.iter().any(|w| marked.contains(w.as_str())), "{marked:?} holds a query word {words:?}");
        }
        if words.is_empty() {
            prop_assert!(ranges.is_empty());
        }
    }

    #[test]
    fn a_pressed_combination_parses_back_to_itself(ctrl: bool, alt: bool, shift: bool, cmd: bool, key in "[a-z]|f[1-9]|up|down|space") {
        prop_assume!(ctrl || alt || cmd);
        let mut text = String::new();
        for (on, name) in [(ctrl, "ctrl-"), (alt, "alt-"), (shift, "shift-"), (cmd, "cmd-")] {
            if on {
                text.push_str(name);
            }
        }
        text.push_str(&key);
        let keystroke = Keystroke::parse(text.clone().leak()).expect("a keystroke");
        let Pressed::Value(value) = pressed_from(&keystroke) else { panic!("{text} is a whole combination") };
        prop_assert_eq!(parse_accelerator(&value, MAC), Ok(value.clone()));
    }
}

#[gpui_kit::test]
async fn custom_colours_preview_save_and_follow_the_appearance(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({ "theme": "light" }), false, &[]);
    open_settings(&mut o);
    let d = dialog(&mut o);
    let light_background = d.read_with(o.cx, |d, cx| d.color_shown(0, cx));
    d.update_in(o.cx, |d, window, cx| d.type_color(2, "#AA0000", window, cx));
    o.cx.run_until_parked();
    assert_eq!(previewed(&mut o).map(|s| s.color_scheme), Some("custom".to_owned()));
    assert_eq!(d.read_with(o.cx, |d, cx| d.color_shown(2, cx)), "#aa0000", "the field shows the cleaned value");
    d.update_in(o.cx, |d, window, cx| d.type_color(0, "nope", window, cx));
    assert_eq!(d.read_with(o.cx, |d, cx| d.color_shown(0, cx)), light_background, "a value that is not a colour goes back");
    let before = d.read_with(o.cx, |d, _| d.draft().dirty_keys().join(","));
    d.update_in(o.cx, |d, window, cx| d.type_color(0, &light_background, window, cx));
    assert_eq!(d.read_with(o.cx, |d, _| d.draft().dirty_keys().join(",")), before, "the same colour again changes nothing");
    click(&mut o, "nav-set-appearance");
    click(&mut o, "theme-trigger");
    click(&mut o, "theme-option-dark");
    let dark_background = d.read_with(o.cx, |d, cx| d.color_shown(0, cx));
    assert_ne!(dark_background, light_background, "the fields show the dark colours once the preview is dark");
    click(&mut o, "settings-save");
    let now = saved(&mut o);
    assert_eq!((now.color_scheme.as_str(), now.theme.as_str()), ("custom", "dark"));
    assert!(now.custom_colors.is_some());
    d.update_in(o.cx, |d, window, cx| d.type_color(2, "#00aa00", window, cx));
    assert_eq!(saved(&mut o).color_scheme, "custom");
    assert_eq!(previewed(&mut o), None, "a field that loses focus after the dialog closed changes nothing");
}

#[gpui_kit::test]
async fn a_preview_sent_after_closing_is_ignored(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), false, &[]);
    let d = dialog(&mut o);
    d.update(o.cx, |_, cx| cx.emit(SettingsEvent::Preview(Box::new(Settings { color_scheme: "forest".to_owned(), ..Settings::default() }))));
    o.cx.run_until_parked();
    assert_eq!(previewed(&mut o), None);
}

#[gpui_kit::test]
async fn a_failed_save_says_so_and_keeps_the_dialog_open(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), false, &[]);
    open_settings(&mut o);
    click(&mut o, "nav-set-appearance");
    click(&mut o, "scheme-forest");
    let file = o._dir.path().join(LIBRARY_FILE);
    std::fs::remove_file(&file).expect("the library file goes");
    std::fs::create_dir(&file).expect("a folder takes its place");
    std::fs::write(file.join("keep"), "x").expect("the folder is not empty");
    click(&mut o, "settings-save");
    let d = dialog(&mut o);
    assert!(is_open(&mut o), "the dialog stays open");
    let note = d.read_with(o.cx, |d, _| d.note_text());
    assert!(note.starts_with("Could not save settings: "), "{note}");
    assert!(d.read_with(o.cx, |d, _| d.hotkey_error().is_empty()), "the error is not shown under the hotkey");
    assert!(d.read_with(o.cx, |d, _| d.draft().is_dirty()), "the changes wait for another try");
}

#[gpui_kit::test]
async fn a_taken_hotkey_still_applies_the_other_saved_changes(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), false, &["Control+Alt+J"]);
    open_settings(&mut o);
    click(&mut o, "hide-sidebar");
    click(&mut o, "hotkey-field");
    o.cx.simulate_keystrokes("ctrl-alt-j");
    o.cx.run_until_parked();
    click(&mut o, "nav-set-writing");
    click(&mut o, "settings-save");
    assert!(is_open(&mut o));
    assert!(saved(&mut o).sidebar_collapsed);
    assert!(o.view.read_with(o.cx, |w, _| w.panes().sidebar_collapsed()), "the saved sidebar setting applies at once");
    let d = dialog(&mut o);
    assert_eq!(d.read_with(o.cx, |d, _| d.active_section()), Some(0), "the dialog goes back to the hotkey row");
    assert!(o.cx.debug_bounds("hotkey-error").is_some());
}

#[gpui_kit::test]
async fn keys_wait_while_the_close_prompt_asks(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), false, &[]);
    open_settings(&mut o);
    click(&mut o, "nav-set-appearance");
    click(&mut o, "scheme-forest");
    click(&mut o, "settings-search");
    click(&mut o, "settings-cancel");
    let d = dialog(&mut o);
    assert!(d.read_with(o.cx, |d, _| d.is_asking()));
    o.cx.simulate_input("abc");
    o.cx.simulate_keystrokes(&format!("{PRIMARY}-n"));
    o.cx.run_until_parked();
    assert_eq!(d.read_with(o.cx, |d, _| d.query().to_owned()), "", "typing does not reach the search behind the prompt");
    assert!(d.read_with(o.cx, |d, _| d.is_asking()));
    o.cx.simulate_keystrokes("escape");
    o.cx.run_until_parked();
    assert!(is_open(&mut o) && !d.read_with(o.cx, |d, _| d.is_asking()), "Escape keeps editing");
}

#[gpui_kit::test]
async fn jumping_while_searching_and_escape_with_the_theme_menu_open(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), false, &[]);
    open_settings(&mut o);
    o.cx.simulate_input("width");
    o.cx.run_until_parked();
    click(&mut o, "nav-set-appearance");
    let d = dialog(&mut o);
    assert_eq!(d.read_with(o.cx, |d, _| d.query().to_owned()), "", "a section with no match clears the search before the jump");
    assert_eq!(d.read_with(o.cx, |d, _| d.active_section()), Some(1));
    click(&mut o, "theme-trigger");
    assert!(d.read_with(o.cx, |d, _| d.theme_menu_open()));
    o.cx.simulate_keystrokes("escape");
    o.cx.run_until_parked();
    assert!(!d.read_with(o.cx, |d, _| d.theme_menu_open()), "Escape closes the menu first");
    assert!(is_open(&mut o));
}

#[gpui_kit::test]
async fn the_palette_and_window_commands_wait_while_settings_is_open(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), false, &[]);
    o.view.update_in(o.cx, |w, window, cx| w.run_command("settings", window, cx));
    o.cx.run_until_parked();
    assert!(is_open(&mut o), "running Settings from the palette opens it");
    click(&mut o, "nav-set-appearance");
    click(&mut o, "scheme-forest");
    let d = dialog(&mut o);
    o.view.update_in(o.cx, |w, window, cx| w.open_settings(window, cx));
    o.cx.run_until_parked();
    assert!(d.read_with(o.cx, |d, _| d.draft().is_dirty()), "opening it again keeps the draft");
    o.cx.dispatch_action(notes_app::app_menu::RunCommand { id: "new-note".into() });
    o.cx.run_until_parked();
    assert_eq!(o.view.read_with(o.cx, |w, _| w.library().store.list(&Default::default(), None).len()), 1, "a menu command does not reach the window behind the dialog");
    click(&mut o, "nav-set-general");
    click(&mut o, "hotkey-field");
    o.cx.dispatch_action(notes_app::app_menu::RunCommand { id: "new-note".into() });
    o.cx.run_until_parked();
    let wanted = if MAC { "Super+N" } else { "Control+N" };
    assert_eq!(d.read_with(o.cx, |d, _| d.draft().settings().hotkey), wanted, "a menu shortcut pressed in the hotkey field is recorded");
}
