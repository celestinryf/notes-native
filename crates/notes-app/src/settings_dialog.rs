use std::ops::Range;
use std::sync::Arc;

use gpui_kit::base::actions::{SelectDown, SelectUp};
use gpui_kit::base::input::{Input, InputEditorStyle, InputEvent, InputState};
use gpui_kit::base::slider::{SliderEvent, SliderState, SliderValue};
use gpui_kit::base::{Dialog, DialogPopup, POPUP_PRIORITY, Select, Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, Focusable as _, FontWeight, HighlightStyle, KeyDownEvent, Keystroke,
    ModifiersChangedEvent, MouseButton, MouseDownEvent, Pixels, Render, Role, ScrollHandle, SharedString, StyledText, Subscription, TestSupportExt as _, Window, anchored, canvas,
    deferred, div, relative, svg,
};
use notes_core::accelerator::{KeyEvent, Pressed, accelerator_from_event, display_accelerator, hotkey_text, parse_accelerator};
use notes_core::github::{GithubStatus, account_sentence, github_button_label};
use notes_core::model::{ColorSeed, Settings, sanitize_settings};
use notes_core::search::tokenize;
use notes_core::themes::{self, BUILT_IN, CUSTOM, SCHEMES};
use notes_core::vault_repos::{VaultRepos, VaultReposOptions};
use serde_json::{Map, Value, json};

use crate::background::Background;
use crate::band::Os;
use crate::dropdown::focus_after_choice;
use crate::library::SharedLibrary;
use crate::note_list::key_text;
use crate::system_settings::{HAS_LOGIN_ITEM, HAS_ON_TOP, System};
use crate::theme::{
    self, CONTROL_H, CONTROL_SM_H, Color, DIALOG_SM_W, FIELD_SM_W, FONT_DISPLAY, GLYPH, HAIRLINE_GAP, ICON, Mode, R_MD, R_SM, R_XS, ROW_H, S1, S2, S3, S4, S5, S6, SETTINGS_H,
    SETTINGS_NAV_W, SETTINGS_W, T_LG, T_MD, T_SM, T_XS, Theme, css_color,
};
use crate::vault_settings::{CloneDialog, CloneEvent, VaultEvent, VaultPanel};
use crate::vaults::cloned_toast;
use crate::window::FLOAT_LINE;

pub const TITLE: &str = "Settings";
pub const WIDTH: Pixels = SETTINGS_W;
pub const HEIGHT: Pixels = SETTINGS_H;
pub const WIDTH_SHARE: f32 = 0.94;
pub const HEIGHT_ROOM: Pixels = theme::SETTINGS_ROOM;
pub const NAV_W: Pixels = SETTINGS_NAV_W;
pub const NAV_ICON: Pixels = ICON;
pub const NAV_GAP: Pixels = HAIRLINE_GAP;
pub const SEARCH_H: Pixels = CONTROL_H;
pub const SEARCH_TEXT_LEFT: Pixels = S6;
pub const SEARCH_ICON_LEFT: Pixels = S2;
pub const FIELD_H: Pixels = CONTROL_H;
pub const FIELD_PAD: Pixels = S3;
pub const FIELD_GAP: Pixels = S2;
pub const HELP_LINE_HEIGHT: f32 = 1.45;
pub const CHECK_GAP: Pixels = S3;
pub const CHECK_BOX: Pixels = theme::CHECK_BOX;
pub const CHECK_ICON: Pixels = GLYPH;
pub const HAIRLINE: Pixels = theme::HAIRLINE;
pub const FOCUS_RING: Pixels = theme::FOCUS_RING;
pub const SWATCH_COLUMNS: usize = 4;
pub const SWATCH_H: Pixels = theme::SWATCH_H;
pub const SWATCH_ACCENT_W: Pixels = theme::SWATCH_ACCENT_W;
pub const SWATCH_ACCENT_H: Pixels = theme::SWATCH_ACCENT_H;
pub const SWATCH_CHECK: Pixels = ICON;
pub const SWATCH_NAME_PAD: Pixels = HAIRLINE_GAP;
pub const COLOR_FIELD_W: Pixels = FIELD_SM_W;
pub const SEG_PAD: Pixels = HAIRLINE_GAP;
pub const SEG_H: Pixels = CONTROL_SM_H;
pub const SLIDER_H: Pixels = theme::SLIDER_H;
pub const SLIDER_TRACK_H: Pixels = theme::SLIDER_TRACK_H;
pub const SLIDER_THUMB: Pixels = theme::SLIDER_THUMB;
pub const SELECT_ICON: Pixels = ICON;
pub const SELECT_MIN_W: Pixels = theme::SELECT_MIN_W;
pub const SMALL_WIDTH: Pixels = DIALOG_SM_W;
pub const SIDE_ROOM: Pixels = S6;
pub const DISABLED: f32 = 0.5;
pub const DIM: f32 = 0.55;
pub const MATCH_SHARE: f32 = 0.35;
pub const ACTIVE_WHEN: Pixels = theme::SECTION_ACTIVE_WHEN;
pub const SCROLL_END_SLACK: Pixels = theme::SCROLL_END_SLACK;
pub const WIDTH_MIN: f32 = 480.0;
pub const WIDTH_MAX: f32 = 1600.0;
pub const WIDTH_STEP: f32 = 20.0;
pub const WIDTH_FALLBACK: i64 = 760;

pub const SEARCH_PLACEHOLDER: &str = "Search settings";
pub const SEARCH_LABEL: &str = "Search settings (Ctrl+F)";
pub const EMPTY_TITLE: &str = "No settings match";
pub const EMPTY_SUB: &str = "Try another word, or clear the search.";
pub const UNSAVED: &str = "Unsaved changes";
pub const SAVE: &str = "Save changes";
pub const CANCEL: &str = "Cancel";
pub const CLOSE: &str = "Close";
pub const SAVED: &str = "Settings saved";
pub const READ_ONLY_NOTE: &str = "This library is open read-only, so settings cannot be saved here.";
pub const PROMPT_TITLE: &str = "Save your changes?";
pub const KEEP_EDITING: &str = "Keep editing";
pub const DISCARD: &str = "Discard";
pub const SAVE_AND_CLOSE: &str = "Save and close";
pub const RESET_COLORS: &str = "Reset to Notes";
pub const HOTKEY_PLACEHOLDER: &str = "Ctrl+Alt+N";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Hotkey,
    HideSidebar,
    OpenAtLogin,
    AlwaysOnTop,
    Theme,
    Schemes,
    CustomColors,
    ColumnWidth,
    ColumnPosition,
    GitEnabled,
    GithubAccount,
    Vaults,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub control: Control,
    pub label: &'static str,
    pub help: &'static str,
    pub words: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Section {
    pub id: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    pub rows: &'static [Row],
}

pub const THEMES: [(&str, &str); 3] = [("system", "Follow Windows"), ("light", "Light"), ("dark", "Dark")];
pub const ALIGNS: [(&str, &str); 3] = [("left", "Left"), ("center", "Center"), ("right", "Right")];
pub const COLOR_FIELDS: [(&str, &str); 3] = [("background", "Background"), ("text", "Text"), ("accent", "Accent")];

pub const SECTIONS: [Section; 5] = [
    Section {
        id: "set-general",
        title: "General",
        icon: "icons/settings.svg",
        rows: &[
            Row {
                control: Control::Hotkey,
                label: "Global hotkey",
                help: "Click here and press the combination you want (Ctrl, Alt, or Win plus a key). It shows and hides Notes from anywhere.",
                words: "",
            },
            Row { control: Control::HideSidebar, label: "Hide the sidebar. Point at the window's left edge to bring it in (Ctrl+\\ does the same).", help: "", words: "" },
            Row { control: Control::OpenAtLogin, label: "Start Notes when I sign in, so the hotkey always works", help: "", words: "" },
            Row { control: Control::AlwaysOnTop, label: "Keep the window above other windows", help: "", words: "" },
        ],
    },
    Section {
        id: "set-appearance",
        title: "Appearance",
        icon: "icons/palette.svg",
        rows: &[
            Row { control: Control::Theme, label: "Theme", help: "Light or dark, or whichever Windows is using.", words: "Follow Windows Light Dark" },
            Row {
                control: Control::Schemes,
                label: "Colour scheme",
                help: "Each scheme has a light and a dark look. The page shows your choice as you make it; Save changes keeps it.",
                words: "Notes Paper Slate Forest Ocean Rose Sepia Custom",
            },
            Row {
                control: Control::CustomColors,
                label: "Custom colours",
                help: "Pick three colours and every other colour follows. Text is kept readable whatever you choose. Switch the theme to pick the other mode's colours.",
                words: "Background Text Accent Reset to Notes",
            },
        ],
    },
    Section {
        id: "set-writing",
        title: "Writing",
        icon: "icons/pencil.svg",
        rows: &[
            Row {
                control: Control::ColumnWidth,
                label: "Column width",
                help: "A narrower column is easier to read: about 65 to 75 characters a line is the comfortable range.",
                words: "Use the full width of the pane",
            },
            Row { control: Control::ColumnPosition, label: "Column position", help: "Where the column sits when it is narrower than the pane.", words: "Left Center Right" },
        ],
    },
    Section {
        id: "set-history",
        title: "History",
        icon: "icons/history.svg",
        rows: &[
            Row { control: Control::GitEnabled, label: "Keep every change in a git history in the data folder", help: "", words: "versions backup" },
            Row { control: Control::GithubAccount, label: "", help: "", words: "GitHub account sign in sync repository another computer" },
        ],
    },
    Section {
        id: "set-vaults",
        title: "Vaults",
        icon: "icons/folder-open.svg",
        rows: &[Row {
            control: Control::Vaults,
            label: "",
            help: VAULTS_HELP,
            words: "vault folder markdown git repository remote clone add remove rescan sync auto-sync open folder",
        }],
    },
];

pub const VAULTS_HELP: &str = "A vault is a folder on this computer whose Markdown files are notes. If it is a git repository with a remote, changes are committed, pulled and pushed automatically, so the same notes follow you to other computers.";

pub const SETTING_NAMES: [(&str, &str); 11] = [
    ("hotkey", "Global hotkey"),
    ("theme", "Theme"),
    ("colorScheme", "Colour scheme"),
    ("customColors", "Custom colours"),
    ("sidebarCollapsed", "Hide the sidebar"),
    ("openAtLogin", "Start at sign-in"),
    ("alwaysOnTop", "Keep above other windows"),
    ("editorWidth", "Column width"),
    ("editorAlign", "Column position"),
    ("fontSize", "Text size"),
    ("gitEnabled", "Keep a git history"),
];

pub fn setting_name(key: &str) -> &str {
    SETTING_NAMES.iter().find(|(k, _)| *k == key).map_or(key, |(_, name)| name)
}

pub fn localize(text: &str, os: Os) -> String {
    let worded = match os {
        Os::Windows => text.to_owned(),
        Os::MacOs => text.replace("Ctrl, Alt, or Win", "Cmd, Control, or Option").replace("Windows", "macOS"),
        Os::Linux => text.replace("Ctrl, Alt, or Win", "Ctrl, Alt, or Super").replace("Windows", "the system"),
    };
    key_text(&worded, os)
}

pub fn row_shown(control: Control) -> bool {
    match control {
        Control::OpenAtLogin => HAS_LOGIN_ITEM,
        Control::AlwaysOnTop => HAS_ON_TOP,
        _ => true,
    }
}

pub fn row_text(row: &Row) -> String {
    let text = [row.label, row.help, row.words].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
    localize(&text, Os::CURRENT).to_lowercase()
}

pub fn row_matches(row: &Row, tokens: &[String]) -> bool {
    let text = row_text(row);
    tokens.iter().all(|t| text.contains(t.as_str()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filtered {
    pub rows: Vec<Vec<usize>>,
    pub any: bool,
}

pub fn filter(query: &str) -> Filtered {
    let tokens = tokenize(query);
    let rows: Vec<Vec<usize>> =
        SECTIONS.iter().map(|section| section.rows.iter().enumerate().filter(|(_, row)| row_shown(row.control) && row_matches(row, &tokens)).map(|(i, _)| i).collect()).collect();
    let any = rows.iter().any(|r| !r.is_empty());
    Filtered { rows, any }
}

pub fn match_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for token in tokenize(query) {
        let mut from = 0;
        while let Some(at) = lower[from..].find(token.as_str()) {
            let start = from + at;
            out.push(start..start + token.len());
            from = start + token.len();
        }
    }
    out.sort_by_key(|r| r.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for r in out {
        match merged.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    merged
}

#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    saved: Settings,
    changes: Vec<(String, Value)>,
}

impl Draft {
    pub fn new(saved: Settings) -> Self {
        Self { saved, changes: Vec::new() }
    }

    pub fn saved(&self) -> &Settings {
        &self.saved
    }

    fn saved_value(&self, key: &str) -> Value {
        self.saved.to_value().get(key).cloned().unwrap_or(Value::Null)
    }

    pub fn set(&mut self, key: &str, value: Value) {
        if value == self.saved_value(key) {
            self.changes.retain(|(k, _)| k != key);
        } else if let Some(change) = self.changes.iter_mut().find(|(k, _)| k == key) {
            change.1 = value;
        } else {
            self.changes.push((key.to_owned(), value));
        }
    }

    pub fn patch(&self) -> Map<String, Value> {
        self.changes.iter().cloned().collect()
    }

    pub fn settings(&self) -> Settings {
        let mut merged = self.saved.to_value();
        if let Some(fields) = merged.as_object_mut() {
            fields.extend(self.changes.iter().cloned());
        }
        sanitize_settings(&merged)
    }

    pub fn dirty_keys(&self) -> Vec<&str> {
        let now = self.saved.to_value();
        self.changes.iter().filter(|(k, v)| now.get(k) != Some(v)).map(|(k, _)| k.as_str()).collect()
    }

    pub fn is_dirty(&self) -> bool {
        !self.dirty_keys().is_empty()
    }

    pub fn unsaved_line(&self) -> String {
        let names: Vec<&str> = self.dirty_keys().into_iter().map(setting_name).collect();
        format!("Not saved yet: {}.", names.join(", "))
    }
}

pub fn mode_name(settings: &Settings, appearance: gpui_kit::WindowAppearance) -> &'static str {
    match Mode::chosen(&settings.theme, appearance) {
        Mode::Light => "light",
        Mode::Dark => "dark",
    }
}

pub fn scheme_ids() -> Vec<&'static str> {
    SCHEMES.iter().map(|s| s.id).chain(std::iter::once(CUSTOM)).collect()
}

pub fn scheme_name(id: &str) -> &'static str {
    if id == CUSTOM { "Custom" } else { themes::scheme(id).map_or("", |s| s.name) }
}

pub fn swatch_for(id: &str, settings: &Settings, mode: &str) -> themes::Swatch {
    let picked = settings.custom_colors.as_ref().is_some_and(|c| if mode == "dark" { c.dark.is_some() } else { c.light.is_some() });
    if id == CUSTOM && !picked { themes::swatch(&settings.color_scheme, settings.custom_colors.as_ref(), mode) } else { themes::swatch(id, settings.custom_colors.as_ref(), mode) }
}

pub fn custom_patch(settings: &Settings, mode: &str, seed: &ColorSeed) -> Value {
    let mut custom = serde_json::to_value(settings.custom_colors.clone().unwrap_or(notes_core::model::CustomColors { light: None, dark: None })).unwrap_or_else(|_| json!({}));
    if let Some(fields) = custom.as_object_mut() {
        fields.insert(mode.to_owned(), json!({ "background": seed.background, "text": seed.text, "accent": seed.accent }));
    }
    custom
}

pub fn clean_hex(text: &str) -> Option<String> {
    let text = text.trim();
    let hex = text.strip_prefix('#').unwrap_or(text);
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| format!("#{}", hex.to_lowercase()))
}

pub fn js_key(keystroke: &Keystroke) -> String {
    let named = match keystroke.key.as_str() {
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "escape" => "Escape",
        "space" => " ",
        "enter" => "Enter",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "insert" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "control" => "Control",
        "alt" => "Alt",
        "shift" => "Shift",
        "platform" | "cmd" | "super" | "win" => "Meta",
        _ => "",
    };
    if !named.is_empty() {
        return named.to_owned();
    }
    let key = keystroke.key.as_str();
    if let Some(n) = key.strip_prefix('f').filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
        return format!("F{n}");
    }
    match keystroke.key_char.as_deref() {
        Some(c) if c.chars().count() == 1 && !keystroke.modifiers.control && !keystroke.modifiers.platform => c.to_owned(),
        _ => key.to_owned(),
    }
}

pub fn pressed_from(keystroke: &Keystroke) -> Pressed {
    let key = js_key(keystroke);
    let m = &keystroke.modifiers;
    accelerator_from_event(&KeyEvent { key: &key, code: "", ctrl: m.control, alt: m.alt, shift: m.shift, meta: m.platform })
}

pub fn held_partial(modifiers: &gpui_kit::Modifiers) -> Option<String> {
    let any = modifiers.control || modifiers.alt || modifiers.shift || modifiers.platform;
    any.then(|| match accelerator_from_event(&KeyEvent { key: "Shift", code: "", ctrl: modifiers.control, alt: modifiers.alt, shift: modifiers.shift, meta: modifiers.platform }) {
        Pressed::Partial(text) | Pressed::Value(text) => text,
    })
}

pub fn adds_a_modifier(before: &gpui_kit::Modifiers, now: &gpui_kit::Modifiers) -> bool {
    let pairs = [(before.control, now.control), (before.alt, now.alt), (before.shift, now.shift), (before.platform, now.platform)];
    pairs.iter().all(|(was, is)| !was || *is) && pairs.iter().any(|(was, is)| !was && *is)
}

pub fn menu_keys_pressed(keys: &str, mac: bool) -> Option<Pressed> {
    let (mods, key) = keys.rsplit_once('+')?;
    let has = |name: &str| mods.split('+').any(|m| m == name);
    let event = KeyEvent { key, code: "", ctrl: has("Ctrl") && !mac, alt: has("Alt"), shift: has("Shift"), meta: has("Ctrl") && mac };
    Some(accelerator_from_event(&event))
}

#[derive(Debug, Clone, PartialEq)]
pub enum SettingsEvent {
    OpenGithub,
    Toast(String),
    FlushNotes,
    VaultsChanged,
    ShowFolder(String),
    Preview(Box<Settings>),
    Saved { toast: Option<String>, sidebar: Option<bool> },
    Closed,
}

impl EventEmitter<SettingsEvent> for SettingsDialog {}

pub const MAC: bool = cfg!(target_os = "macos");

pub struct SettingsDialog {
    theme: &'static Theme,
    library: SharedLibrary,
    appearance: gpui_kit::WindowAppearance,
    open: bool,
    asking: bool,
    draft: Draft,
    search: Entity<InputState>,
    colors: [Entity<InputState>; 3],
    width: Entity<SliderState>,
    hotkey_text: String,
    hotkey_error: String,
    save_error: String,
    hotkey_focus: FocusHandle,
    theme_open: bool,
    theme_cursor: usize,
    theme_trigger: FocusHandle,
    theme_menu: FocusHandle,
    theme_bounds: Option<Bounds<Pixels>>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    jumped: Option<usize>,
    query: String,
    _search: Subscription,
    _colors: Vec<Subscription>,
    _width: Subscription,
    hotkey_had_focus: bool,
    github_status: Option<GithubStatus>,
    covered: bool,
    held: gpui_kit::Modifiers,
    synced_mode: &'static str,
    scheme_focus: FocusHandle,
    vaults: Entity<VaultPanel>,
    clone: Entity<CloneDialog>,
    _vaults: [Subscription; 2],
}

impl SettingsDialog {
    pub fn new(library: SharedLibrary, theme: &'static Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = library.borrow().store.settings().clone();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(SEARCH_PLACEHOLDER));
        let search_events = cx.subscribe(&search, |this: &mut Self, _, event: &InputEvent, cx| {
            let value = this.search.read(cx).value().to_string();
            if matches!(event, InputEvent::Change) && value != this.query {
                this.query = value;
                this.jumped = None;
                cx.notify();
            }
        });
        let colors = [0, 1, 2].map(|_| cx.new(|cx| InputState::new(window, cx)));
        let color_events = colors
            .iter()
            .enumerate()
            .map(|(at, input)| {
                cx.subscribe_in(input, window, move |this: &mut Self, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.pick_custom_color(at, window, cx);
                    }
                })
            })
            .collect();
        let width = cx.new(|_| SliderState::new().min(WIDTH_MIN).max(WIDTH_MAX).step(WIDTH_STEP).default_value(WIDTH_FALLBACK as f32));
        let width_events = cx.subscribe(&width, |this: &mut Self, _, event: &SliderEvent, cx| {
            let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
            let SliderValue::Single(value) = *value else { return };
            if this.draft.settings().editor_width > 0 {
                this.set_draft("editorWidth", json!(value.round() as i64), cx);
            }
        });
        let repos = Arc::new(VaultRepos::new(VaultReposOptions::default()));
        let vaults = cx.new(|_| VaultPanel::new(library.clone(), Arc::clone(&repos), theme));
        let clone = cx.new(|cx| CloneDialog::new(library.clone(), repos, theme, window, cx));
        let vault_events = cx.subscribe_in(&vaults, window, Self::vault_event);
        let clone_events = cx.subscribe_in(&clone, window, Self::clone_event);
        let dialog = Self {
            theme,
            library,
            appearance: window.appearance(),
            open: false,
            asking: false,
            draft: Draft::new(saved),
            search,
            colors,
            width,
            hotkey_text: String::new(),
            hotkey_error: String::new(),
            save_error: String::new(),
            hotkey_focus: cx.focus_handle(),
            theme_open: false,
            theme_cursor: 0,
            theme_trigger: cx.focus_handle(),
            theme_menu: cx.focus_handle(),
            theme_bounds: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            jumped: None,
            query: String::new(),
            _search: search_events,
            _colors: color_events,
            _width: width_events,
            hotkey_had_focus: false,
            github_status: None,
            covered: false,
            held: gpui_kit::Modifiers::default(),
            synced_mode: "",
            scheme_focus: cx.focus_handle(),
            vaults,
            clone,
            _vaults: [vault_events, clone_events],
        };
        dialog.style_inputs(cx);
        dialog
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            self.style_inputs(cx);
            self.vaults.update(cx, |panel, cx| panel.set_theme(theme, cx));
            self.clone.update(cx, |dialog, cx| dialog.set_theme(theme, cx));
            cx.notify();
        }
    }

    pub fn vault_panel(&self) -> &Entity<VaultPanel> {
        &self.vaults
    }

    pub fn clone_dialog(&self) -> &Entity<CloneDialog> {
        &self.clone
    }

    fn vault_event(&mut self, _: &Entity<VaultPanel>, event: &VaultEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            VaultEvent::Toast(text) => cx.emit(SettingsEvent::Toast(text.clone())),
            VaultEvent::Flush => cx.emit(SettingsEvent::FlushNotes),
            VaultEvent::Changed => cx.emit(SettingsEvent::VaultsChanged),
            VaultEvent::ShowFolder(id) => self.leave_for(id, window, cx),
            VaultEvent::Clone => {
                self.covered = true;
                self.clone.update(cx, |dialog, cx| dialog.open(window, cx));
                cx.notify();
            }
        }
    }

    fn clone_event(&mut self, _: &Entity<CloneDialog>, event: &CloneEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            CloneEvent::Closed => {
                self.covered = false;
                if self.open {
                    self.focus.focus(window, cx);
                }
            }
            CloneEvent::Failed(error) => cx.emit(SettingsEvent::Toast(error.clone())),
            CloneEvent::Cloned { name, folder, error, current } => {
                self.vaults.update(cx, |panel, cx| panel.refresh(window, cx));
                cx.emit(SettingsEvent::VaultsChanged);
                if *current {
                    self.covered = false;
                    match folder {
                        Some(id) => self.leave_for(id, window, cx),
                        None if self.open => self.focus.focus(window, cx),
                        None => {}
                    }
                }
                cx.emit(SettingsEvent::Toast(error.clone().unwrap_or_else(|| cloned_toast(name))));
            }
        }
        cx.notify();
    }

    fn leave_for(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.save(window, cx);
        if !self.open {
            cx.emit(SettingsEvent::ShowFolder(folder.to_owned()));
        }
    }

    pub fn set_appearance(&mut self, appearance: gpui_kit::WindowAppearance, cx: &mut Context<Self>) {
        self.appearance = appearance;
        cx.notify();
    }

    fn style_inputs(&self, cx: &mut Context<Self>) {
        let t = self.theme;
        let clear = Color { a: 0.0, ..t.raised };
        let style = InputEditorStyle {
            foreground: t.fg.into(),
            muted_foreground: t.fg_3.into(),
            background: clear.into(),
            border: clear.into(),
            selection: crate::editor::selection_color(t).into(),
            caret: t.fg.into(),
            ..InputEditorStyle::default()
        };
        for input in std::iter::once(&self.search).chain(self.colors.iter()) {
            input.update(cx, |input, cx| {
                input.set_editor_style(style.clone());
                cx.notify();
            });
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_asking(&self) -> bool {
        self.asking
    }

    pub fn draft(&self) -> &Draft {
        &self.draft
    }

    pub fn hotkey_shown(&self) -> &str {
        &self.hotkey_text
    }

    pub fn hotkey_error(&self) -> &str {
        &self.hotkey_error
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn theme_menu_open(&self) -> bool {
        self.theme_open
    }

    fn writable(&self) -> bool {
        self.library.borrow().is_writable()
    }

    fn manages_login(&self, cx: &App) -> bool {
        System::manages_login(cx)
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        let saved = self.library.borrow().store.settings().clone();
        self.hotkey_text = hotkey_text(&saved.hotkey, MAC);
        self.hotkey_error.clear();
        self.save_error.clear();
        self.draft = Draft::new(saved);
        self.sync_controls(window, cx);
        self.search.update(cx, |input, cx| input.set_value("", window, cx));
        self.query.clear();
        self.open = true;
        self.asking = false;
        self.theme_open = false;
        self.jumped = None;
        self.scroll.set_offset(gpui_kit::point(Pixels::ZERO, Pixels::ZERO));
        self.hotkey_had_focus = false;
        self.synced_mode = mode_name(&self.draft.settings(), self.appearance);
        self.search.update(cx, |input, cx| input.focus(window, cx));
        self.vaults.update(cx, |panel, cx| panel.refresh(window, cx));
        cx.notify();
    }

    fn sync_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.draft.settings();
        let width = if settings.editor_width > 0 { settings.editor_width } else { WIDTH_FALLBACK };
        self.width.update(cx, |state, cx| state.set_value(width as f32, window, cx));
        let mode = mode_name(&settings, self.appearance);
        let seed = themes::seeds_of(&settings.color_scheme, settings.custom_colors.as_ref(), mode);
        for (input, value) in self.colors.iter().zip([seed.background, seed.text, seed.accent]) {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    pub fn set_draft(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        self.draft.set(key, value);
        cx.emit(SettingsEvent::Preview(Box::new(self.draft.settings())));
        cx.notify();
    }

    pub fn press_hotkey(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) {
        match pressed_from(keystroke) {
            Pressed::Partial(text) => self.hotkey_text = hotkey_text(&text, MAC),
            Pressed::Value(value) => {
                self.hotkey_text = hotkey_text(&value, MAC);
                self.commit_hotkey(&value, cx);
            }
        }
        cx.notify();
    }

    pub fn hold_modifiers(&mut self, modifiers: &gpui_kit::Modifiers, cx: &mut Context<Self>) {
        let before = self.held;
        self.held = *modifiers;
        if !adds_a_modifier(&before, modifiers) {
            return;
        }
        if let Some(text) = held_partial(modifiers) {
            self.hotkey_text = hotkey_text(&text, MAC);
            cx.notify();
        }
    }

    pub fn type_hotkey(&mut self, text: &str, cx: &mut Context<Self>) {
        self.hotkey_text = text.to_owned();
        cx.notify();
    }

    pub fn commit_hotkey(&mut self, value: &str, cx: &mut Context<Self>) {
        match parse_accelerator(value, MAC) {
            Err(reason) => self.hotkey_error = reason,
            Ok(parsed) => {
                self.hotkey_error.clear();
                self.hotkey_text = hotkey_text(&parsed, MAC);
                self.set_draft("hotkey", Value::String(parsed), cx);
            }
        }
        cx.notify();
    }

    pub fn hotkey_blur(&mut self, cx: &mut Context<Self>) {
        let text = self.hotkey_text.trim().to_owned();
        let current = hotkey_text(&self.draft.settings().hotkey, MAC);
        if !text.is_empty() && !text.ends_with('+') && text != current {
            self.commit_hotkey(&text, cx);
        } else if text.is_empty() || text.ends_with('+') {
            self.hotkey_text = current;
            cx.notify();
        }
    }

    fn hotkey_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "tab" || self.asking {
            return;
        }
        cx.stop_propagation();
        self.press_hotkey(&event.keystroke, cx);
        let mods = &event.keystroke.modifiers;
        if mods.secondary(cx) && !mods.shift && !mods.alt && event.keystroke.key == "f" {
            self.focus_search(window, cx);
        }
    }

    pub fn hotkey_has_focus(&self, window: &Window) -> bool {
        self.hotkey_focus.is_focused(window)
    }

    pub fn press_menu_keys(&mut self, keys: &str, cx: &mut Context<Self>) {
        if let Some(Pressed::Value(value)) = menu_keys_pressed(keys, MAC) {
            self.hotkey_text = hotkey_text(&value, MAC);
            self.commit_hotkey(&value, cx);
        }
    }

    pub fn menu_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.hotkey_focus.is_focused(window) {
            return;
        }
        if let Ok(command) = notes_core::menu_commands::menu_command(id) {
            self.press_menu_keys(command.keys, cx);
        }
    }

    pub fn choose_theme(&mut self, theme: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_open = false;
        self.set_draft("theme", json!(theme), cx);
        self.sync_controls(window, cx);
        focus_after_choice(&self.theme_trigger, window, cx);
    }

    fn set_theme_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.theme_open = open;
        if open {
            let current = self.draft.settings().theme;
            self.theme_cursor = THEMES.iter().position(|(id, _)| *id == current).unwrap_or(0);
        }
        cx.notify();
    }

    pub fn open_theme_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_theme_open(true, cx);
        self.theme_menu.focus(window, cx);
    }

    pub fn choose_scheme(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_draft("colorScheme", json!(id), cx);
        self.sync_controls(window, cx);
    }

    pub fn step_scheme(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let ids = scheme_ids();
        let current = self.draft.settings().color_scheme;
        let at = ids.iter().position(|id| *id == current).unwrap_or(0) as isize;
        let next = (at + step).clamp(0, ids.len() as isize - 1) as usize;
        if next as isize != at {
            self.choose_scheme(ids[next], window, cx);
        }
    }

    pub fn pick_custom_color(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let settings = self.draft.settings();
        let mode = mode_name(&settings, self.appearance);
        let seed = themes::seeds_of(&settings.color_scheme, settings.custom_colors.as_ref(), mode);
        let typed = self.colors[at].read(cx).value().to_string();
        let Some(hex) = clean_hex(&typed) else {
            self.sync_controls(window, cx);
            return;
        };
        let mut next = seed.clone();
        match at {
            0 => next.background = hex,
            1 => next.text = hex,
            _ => next.accent = hex,
        }
        if next == seed {
            return;
        }
        let custom = custom_patch(&settings, mode, &next);
        self.draft.set("colorScheme", json!(CUSTOM));
        self.set_draft("customColors", custom, cx);
        self.sync_controls(window, cx);
    }

    pub fn type_color(&mut self, at: usize, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.colors[at].update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        self.pick_custom_color(at, window, cx);
    }

    pub fn color_shown(&self, at: usize, cx: &App) -> String {
        self.colors[at].read(cx).value().to_string()
    }

    pub fn reset_colors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.draft.set("colorScheme", json!(BUILT_IN));
        self.set_draft("customColors", Value::Null, cx);
        self.sync_controls(window, cx);
    }

    pub fn toggle(&mut self, control: Control, cx: &mut Context<Self>) {
        let s = self.draft.settings();
        match control {
            Control::HideSidebar => self.set_draft("sidebarCollapsed", json!(!s.sidebar_collapsed), cx),
            Control::OpenAtLogin => self.set_draft("openAtLogin", json!(!s.open_at_login), cx),
            Control::AlwaysOnTop => self.set_draft("alwaysOnTop", json!(!s.always_on_top), cx),
            Control::GitEnabled => self.set_draft("gitEnabled", json!(!s.git_enabled), cx),
            Control::ColumnWidth => {
                let width = self.width.read(cx).value().end().round() as i64;
                let full = s.editor_width == 0;
                self.set_draft("editorWidth", json!(if full { if width > 0 { width } else { WIDTH_FALLBACK } } else { 0 }), cx);
            }
            _ => {}
        }
    }

    pub fn set_align(&mut self, align: &str, cx: &mut Context<Self>) {
        self.set_draft("editorAlign", json!(align), cx);
    }

    pub fn set_column_width(&mut self, width: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.width.update(cx, |state, cx| state.set_value(width, window, cx));
        self.set_draft("editorWidth", json!(width.round() as i64), cx);
    }

    pub fn set_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.query != text {
            self.jumped = None;
        }
        self.query = text.to_owned();
        self.search.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        cx.notify();
    }

    pub fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.draft.is_dirty() || !self.writable() {
            self.discard(window, cx);
            return;
        }
        self.asking = true;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn keep_editing(&mut self, cx: &mut Context<Self>) {
        self.asking = false;
        cx.notify();
    }

    pub fn discard(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let saved = self.library.borrow().store.settings().clone();
        self.draft = Draft::new(saved);
        self.close(cx);
        cx.emit(SettingsEvent::Closed);
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.asking = false;
        self.theme_open = false;
        self.hotkey_had_focus = false;
        cx.notify();
    }

    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.asking = false;
        self.save_error.clear();
        if !self.draft.is_dirty() {
            self.discard(window, cx);
            return true;
        }
        if !self.writable() {
            cx.notify();
            return false;
        }
        let before = self.draft.saved().clone();
        let mut patch = self.draft.patch();
        let mut error = None;
        let mut registered = None;
        if let Some(Value::String(wanted)) = patch.get("hotkey").cloned().filter(|v| v.as_str() != Some(before.hotkey.as_str())) {
            match parse_accelerator(&wanted, MAC) {
                Err(reason) => {
                    error = Some(reason);
                    patch.remove("hotkey");
                }
                Ok(parsed) => {
                    let state = Background::register(&parsed, cx);
                    if state.as_ref().is_some_and(|s| !s.registered || s.fallback) {
                        error = Some(format!("Could not bind {}. Another app may own it.", display_accelerator(&parsed, MAC)));
                        Background::register(&before.hotkey, cx);
                        patch.remove("hotkey");
                    } else {
                        registered = Some(state.map_or_else(|| parsed.clone(), |s| s.hotkey));
                        patch.insert("hotkey".to_owned(), Value::String(parsed));
                    }
                }
            }
        }
        let saved = self.library.borrow_mut().store.set_settings(&Value::Object(patch));
        let saved = match saved {
            Ok(saved) => saved,
            Err(err) => {
                if registered.is_some() {
                    Background::register(&before.hotkey, cx);
                }
                self.save_error = format!("Could not save settings: {}", err.message);
                cx.notify();
                return false;
            }
        };
        let sidebar = (saved.sidebar_collapsed != before.sidebar_collapsed).then_some(saved.sidebar_collapsed);
        self.draft = Draft::new(saved.clone());
        if let Some(error) = error {
            self.hotkey_error = error;
            self.hotkey_text = hotkey_text(&saved.hotkey, MAC);
            self.sync_controls(window, cx);
            if !filter(&self.query).rows[0].iter().any(|i| SECTIONS[0].rows[*i].control == Control::Hotkey) {
                self.set_query("", window, cx);
            }
            self.jump_to(0, window, cx);
            cx.emit(SettingsEvent::Saved { toast: None, sidebar });
            self.hotkey_focus.focus(window, cx);
            cx.notify();
            return false;
        }
        self.close(cx);
        let toast = match registered {
            Some(hotkey) => format!("{SAVED}. Hotkey is now {}", display_accelerator(&hotkey, MAC)),
            None => SAVED.to_owned(),
        };
        cx.emit(SettingsEvent::Saved { toast: Some(toast), sidebar });
        true
    }

    pub fn save_error(&self) -> &str {
        &self.save_error
    }

    pub fn note_text(&self) -> String {
        if !self.writable() {
            READ_ONLY_NOTE.to_owned()
        } else if !self.save_error.is_empty() {
            self.save_error.clone()
        } else if self.draft.is_dirty() {
            UNSAVED.to_owned()
        } else {
            String::new()
        }
    }

    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    pub fn jump_to(&mut self, section: usize, window: &mut Window, cx: &mut Context<Self>) {
        if filter(&self.query).rows.get(section).is_some_and(Vec::is_empty) {
            self.set_query("", window, cx);
        }
        let rows = filter(&self.query).rows;
        let child = rows.iter().take(section).filter(|r| !r.is_empty()).count();
        self.scroll.scroll_to_top_of_item(child);
        self.jumped = Some(section);
        cx.notify();
    }

    pub fn active_section(&self) -> Option<usize> {
        let shown: Vec<usize> = filter(&self.query).rows.iter().enumerate().filter(|(_, r)| !r.is_empty()).map(|(i, _)| i).collect();
        if let Some(section) = self.jumped.filter(|s| shown.contains(s)) {
            return Some(section);
        }
        let first = shown.first().copied()?;
        let top = self.scroll.bounds().top();
        let max = self.scroll.max_offset().y;
        if max > Pixels::ZERO && -self.scroll.offset().y >= max - SCROLL_END_SLACK {
            return shown.last().copied();
        }
        let mut current = first;
        for (child, section) in shown.iter().enumerate() {
            if let Some(bounds) = self.scroll.bounds_for_item(child)
                && bounds.top() - top < ACTIVE_WHEN
            {
                current = *section;
            }
        }
        Some(current)
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        if self.asking {
            match key {
                "escape" => self.keep_editing(cx),
                "enter" => {
                    self.save(window, cx);
                }
                _ => {}
            }
            cx.stop_propagation();
            return;
        }
        if self.hotkey_focus.is_focused(window) && key != "tab" {
            return;
        }
        if mods.secondary(cx) && !mods.shift && !mods.alt && key == "f" {
            self.focus_search(window, cx);
            cx.stop_propagation();
            return;
        }
        if key == "escape" {
            if self.theme_open {
                self.set_theme_open(false, cx);
                self.theme_trigger.focus(window, cx);
            } else if self.search.read(cx).focus_handle(cx).is_focused(window) && !self.query.is_empty() {
                self.set_query("", window, cx);
            } else {
                self.request_close(window, cx);
            }
            cx.stop_propagation();
        }
    }

    fn button(
        &self,
        id: &'static str,
        name: &'static str,
        kind: ButtonKind,
        enabled: bool,
        cx: &mut Context<Self>,
        press: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) -> AnyElement {
        button_look(self.theme, id.into(), name, kind, enabled)
            .when(enabled, |b| {
                b.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        press(this, window, cx);
                    }),
                )
            })
            .test_support()
            .into_any_element()
    }

    fn marked(&self, text: &str) -> StyledText {
        let t = self.theme;
        let text = localize(text, Os::CURRENT);
        let mark = HighlightStyle { background_color: Some(Color { a: t.accent.a * MATCH_SHARE, ..t.accent }.into()), ..HighlightStyle::default() };
        let ranges: Vec<(Range<usize>, HighlightStyle)> = match_ranges(&text, &self.query).into_iter().map(|r| (r, mark)).collect();
        StyledText::new(SharedString::from(text)).with_highlights(ranges)
    }

    fn label(&self, text: &str) -> Div {
        div().text_size(T_SM).font_weight(FontWeight::SEMIBOLD).child(self.marked(text))
    }

    fn help(&self, text: &str) -> Div {
        div().text_size(T_SM).text_color(self.theme.fg_2).line_height(relative(HELP_LINE_HEIGHT)).child(self.marked(text))
    }

    fn check_box(&self, on: bool) -> Div {
        check_box(self.theme, on)
    }

    fn check_row(&self, selector: &'static str, text: &'static str, on: bool, enabled: bool, control: Control, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .role(Role::CheckBox)
            .aria_label(text)
            .aria_toggled(if on { gpui_kit::Toggled::True } else { gpui_kit::Toggled::False })
            .flex()
            .flex_row()
            .items_center()
            .gap(CHECK_GAP)
            .text_size(T_MD)
            .when(!enabled, |row| row.opacity(DISABLED))
            .when(enabled, |row| row.cursor_pointer().on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.toggle(control, cx))))
            .child(self.check_box(on))
            .child(div().flex_1().min_w_0().child(self.marked(text)))
            .test_support()
            .into_any_element()
    }

    fn field_box(&self, focused: bool) -> Div {
        let t = self.theme;
        div()
            .flex()
            .items_center()
            .h(FIELD_H)
            .px(FIELD_PAD)
            .rounded(R_SM)
            .border(HAIRLINE)
            .border_color(if focused { t.focus } else { Color { a: 0.0, ..t.focus } })
            .bg(if focused { t.field_bg } else { t.well })
            .text_size(T_SM)
            .text_color(t.fg)
    }

    fn hotkey_row(&self, row: &Row, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let focused = self.hotkey_focus.is_focused(window);
        let empty = self.hotkey_text.is_empty();
        div()
            .flex()
            .flex_col()
            .gap(FIELD_GAP)
            .child(self.label(row.label))
            .child(
                self.field_box(focused)
                    .id("hotkey-field")
                    .debug_selector(|| "hotkey-field".into())
                    .role(Role::TextInput)
                    .aria_label(row.label)
                    .track_focus(&self.hotkey_focus)
                    .cursor_text()
                    .on_key_down(cx.listener(Self::hotkey_key))
                    .on_modifiers_changed(cx.listener(|this, event: &ModifiersChangedEvent, window, cx| {
                        if this.hotkey_focus.is_focused(window) {
                            this.hold_modifiers(&event.modifiers, cx);
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, window, cx| this.hotkey_focus.focus(window, cx)))
                    .child(div().text_color(if empty { t.fg_3 } else { t.fg }).child(if empty { HOTKEY_PLACEHOLDER.to_owned() } else { self.hotkey_text.clone() }))
                    .test_support(),
            )
            .child(self.help(row.help))
            .when(!self.hotkey_error.is_empty(), |field| {
                field.child(div().debug_selector(|| "hotkey-error".into()).text_size(T_XS).text_color(t.danger).child(self.hotkey_error.clone()))
            })
            .into_any_element()
    }

    fn theme_option(&self, at: usize, id: &'static str, label: &'static str, chosen: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let cursor = self.theme_cursor == at && window.last_input_was_keyboard();
        let selector = format!("theme-option-{id}");
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .role(Role::ListBoxOption)
            .aria_label(localize(label, Os::CURRENT))
            .aria_selected(chosen)
            .relative()
            .flex()
            .items_center()
            .h(CONTROL_H)
            .px(S2)
            .rounded(R_SM)
            .cursor_pointer()
            .text_size(T_SM)
            .font_weight(if chosen { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
            .text_color(if chosen { t.selected_fg } else { t.fg })
            .when(chosen, |o| o.bg(t.selected))
            .when(!chosen, |o| o.hover(move |style| style.bg(t.hover)).when(cursor, |o| o.bg(t.hover)))
            .when(cursor, |o| o.child(div().absolute().inset_0().rounded(R_SM).border(FOCUS_RING).border_color(t.focus)))
            .child(localize(label, Os::CURRENT))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.choose_theme(id, window, cx)))
            .test_support()
            .into_any_element()
    }

    fn theme_popup(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let current = self.draft.settings().theme;
        let options: Vec<AnyElement> = THEMES.iter().enumerate().map(|(at, (id, label))| self.theme_option(at, id, label, *id == current, window, cx)).collect();
        div()
            .absolute()
            .top(FIELD_H)
            .left_0()
            .child(
                deferred(
                    anchored().anchor(Anchor::TopLeft).snap_to_window_with_margin(S2).child(
                        div()
                            .id("theme-menu")
                            .debug_selector(|| "theme-menu".into())
                            .role(Role::ListBox)
                            .aria_label("Theme")
                            .track_focus(&self.theme_menu)
                            .occlude()
                            .mt(S1)
                            .p(S1)
                            .flex()
                            .flex_col()
                            .min_w(self.theme_bounds.map_or(SELECT_MIN_W, |b| b.size.width))
                            .bg(t.raised)
                            .border(FLOAT_LINE)
                            .border_color(t.float_line)
                            .rounded(R_MD)
                            .shadow(t.float_shadows())
                            .text_color(t.fg)
                            .children(options)
                            .on_action(cx.listener(|this, _: &SelectUp, _, cx| {
                                this.theme_cursor = this.theme_cursor.saturating_sub(1);
                                cx.notify();
                            }))
                            .on_action(cx.listener(|this, _: &SelectDown, _, cx| {
                                this.theme_cursor = (this.theme_cursor + 1).min(THEMES.len() - 1);
                                cx.notify();
                            }))
                            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                if !this.theme_bounds.is_some_and(|b| b.contains(&event.position)) {
                                    this.set_theme_open(false, cx);
                                }
                            })),
                    ),
                )
                .with_priority(POPUP_PRIORITY),
            )
            .into_any_element()
    }

    fn theme_row(&self, row: &Row, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let current = self.draft.settings().theme;
        let label = localize(THEMES.iter().find(|(id, _)| *id == current).map_or("", |(_, l)| l), Os::CURRENT);
        let open = self.theme_open;
        let focused = self.theme_trigger.is_focused(window);
        let this = cx.entity().downgrade();
        let confirm = this.clone();
        let entity = cx.entity().downgrade();
        let select = Select::new("theme-select")
            .open(open)
            .focus_handle(&self.theme_trigger)
            .content_focus_handle(&self.theme_menu)
            .accessibility_label(row.label)
            .accessibility_value(label.clone())
            .on_open_change(move |open, _, cx| {
                this.update(cx, |dialog, cx| dialog.set_theme_open(open, cx)).ok();
            })
            .on_confirm(move |window, cx| {
                confirm
                    .update(cx, |dialog, cx| {
                        let id = THEMES[dialog.theme_cursor].0;
                        dialog.choose_theme(id, window, cx);
                    })
                    .ok();
            })
            .relative()
            .flex_none()
            .child(
                self.field_box(focused || open)
                    .id("theme-trigger")
                    .debug_selector(|| "theme-trigger".into())
                    .relative()
                    .gap(S2)
                    .min_w(SELECT_MIN_W)
                    .justify_between()
                    .cursor_pointer()
                    .child(label)
                    .child(svg().path("icons/chevron-down.svg").size(SELECT_ICON).flex_none().text_color(t.fg_3))
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                entity.update(cx, |dialog, _| dialog.theme_bounds = Some(bounds)).ok();
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if this.theme_open {
                            this.set_theme_open(false, cx);
                            this.theme_trigger.focus(window, cx);
                        } else {
                            this.open_theme_menu(window, cx);
                        }
                    }))
                    .test_support(),
            )
            .when(open, |select| select.child(self.theme_popup(window, cx)));
        div().flex().flex_col().gap(FIELD_GAP).child(self.label(row.label)).child(div().flex().child(select)).child(self.help(row.help)).into_any_element()
    }

    fn swatch(&self, id: &'static str, settings: &Settings, mode: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let sw = swatch_for(id, settings, mode);
        let on = settings.color_scheme == id;
        let paper = css_color(&sw.paper).unwrap_or(t.paper);
        let text = css_color(&sw.text).unwrap_or(t.fg);
        let accent = css_color(&sw.accent).unwrap_or(t.accent);
        let name = scheme_name(id);
        let selector = format!("scheme-{id}");
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .role(Role::RadioButton)
            .aria_label(name)
            .aria_selected(on)
            .flex()
            .flex_col()
            .gap(FIELD_GAP)
            .cursor_pointer()
            .text_size(T_SM)
            .font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
            .text_color(if on { t.fg } else { t.fg_2 })
            .hover(move |s| s.text_color(t.fg))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(SWATCH_H)
                    .px(S3)
                    .border(HAIRLINE)
                    .border_color(t.line)
                    .rounded(R_SM)
                    .bg(paper)
                    .text_color(text)
                    .font_family(FONT_DISPLAY)
                    .text_size(T_LG)
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(relative(1.0))
                    .child("Aa")
                    .child(div().w(SWATCH_ACCENT_W).h(SWATCH_ACCENT_H).rounded(R_XS).bg(accent))
                    .when(on, |sample| sample.child(svg().path("icons/check.svg").absolute().top(S1).right(S1).size(SWATCH_CHECK).text_color(text))),
            )
            .child(div().px(SWATCH_NAME_PAD).child(self.marked(name)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.scheme_focus.focus(window, cx);
                this.choose_scheme(id, window, cx);
            }))
            .test_support()
            .into_any_element()
    }

    pub fn scheme_grid_has_focus(&self, window: &Window) -> bool {
        self.scheme_focus.is_focused(window)
    }

    fn schemes_row(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let settings = self.draft.settings();
        let mode = mode_name(&settings, self.appearance);
        let ids = scheme_ids();
        let rows: Vec<AnyElement> = ids
            .chunks(SWATCH_COLUMNS)
            .map(|chunk| {
                let cells: Vec<AnyElement> = chunk.iter().map(|id| div().flex_1().min_w_0().child(self.swatch(id, &settings, mode, cx)).into_any_element()).collect();
                div().flex().flex_row().gap(S3).children(cells).into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(FIELD_GAP)
            .child(self.label(row.label))
            .child(
                div()
                    .id("scheme-grid")
                    .debug_selector(|| "scheme-grid".into())
                    .role(Role::RadioGroup)
                    .aria_label(row.label)
                    .track_focus(&self.scheme_focus)
                    .flex()
                    .flex_col()
                    .gap(S2)
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        let step = match event.keystroke.key.as_str() {
                            "right" => 1,
                            "left" => -1,
                            "down" => SWATCH_COLUMNS as isize,
                            "up" => -(SWATCH_COLUMNS as isize),
                            _ => return,
                        };
                        cx.stop_propagation();
                        this.step_scheme(step, window, cx);
                    }))
                    .children(rows),
            )
            .child(self.help(row.help))
            .into_any_element()
    }

    fn colors_row(&self, row: &Row, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let settings = self.draft.settings();
        let mode = mode_name(&settings, self.appearance);
        let seed = themes::seeds_of(&settings.color_scheme, settings.custom_colors.as_ref(), mode);
        let values = [seed.background, seed.text, seed.accent];
        let fields: Vec<AnyElement> = COLOR_FIELDS
            .iter()
            .zip(values)
            .enumerate()
            .map(|(at, ((key, name), value))| {
                let input = &self.colors[at];
                let focused = input.read(cx).focus_handle(cx).is_focused(window);
                let selector = format!("color-{key}");
                div()
                    .debug_selector(move || selector.clone())
                    .flex()
                    .flex_col()
                    .gap(FIELD_GAP)
                    .child(div().text_size(T_SM).font_weight(FontWeight::MEDIUM).child(self.marked(name)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(S2)
                            .child(div().flex_none().size(FIELD_H).rounded(R_SM).bg(css_color(&value).unwrap_or(t.paper)).border(HAIRLINE).border_color(t.line))
                            .child(self.field_box(focused).w(COLOR_FIELD_W).child(div().flex_1().min_w_0().child(Input::new(input)))),
                    )
                    .into_any_element()
            })
            .collect();
        let reset_on = settings.color_scheme != BUILT_IN;
        div()
            .flex()
            .flex_col()
            .gap(FIELD_GAP)
            .child(div().flex().gap(S1).child(self.label(row.label)).child(div().text_size(T_SM).font_weight(FontWeight::SEMIBOLD).child(format!("({mode})"))))
            .child(div().flex().flex_wrap().gap(S4).children(fields))
            .child(self.help(row.help))
            .child(div().flex().pt(S1).child(self.button("reset-colors", RESET_COLORS, ButtonKind::Plain, reset_on, cx, Self::reset_colors)))
            .into_any_element()
    }

    fn width_row(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let settings = self.draft.settings();
        let full = settings.editor_width == 0;
        let shown = if full { self.width.read(cx).value().end().round() as i64 } else { settings.editor_width };
        let share = self.width.read(cx).percentage().end;
        let state = &self.width;
        let slider = Slider::new(state)
            .disabled(full)
            .accessibility_label(row.label)
            .relative()
            .flex()
            .items_center()
            .h(SLIDER_H)
            .when(full, |s| s.opacity(DISABLED))
            .child(
                SliderTrack::new(state)
                    .disabled(full)
                    .relative()
                    .flex_1()
                    .h(SLIDER_TRACK_H)
                    .rounded(R_XS)
                    .bg(t.well)
                    .child(SliderIndicator::new(state).absolute().left_0().top_0().h_full().w(relative(share)).rounded(R_XS).bg(t.accent)),
            )
            .child(
                SliderThumb::new(state)
                    .disabled(full)
                    .absolute()
                    .left(relative(share))
                    .ml(-SLIDER_THUMB / 2.0)
                    .size(SLIDER_THUMB)
                    .rounded_full()
                    .bg(t.accent)
                    .when(!full, |th| th.cursor_pointer()),
            );
        div()
            .flex()
            .flex_col()
            .gap(FIELD_GAP)
            .child(div().flex().gap(S1).child(self.label(row.label)).child(div().text_size(T_SM).font_weight(FontWeight::SEMIBOLD).child(format!("{shown}px"))))
            .child(self.check_row("full-width", "Use the full width of the pane", full, true, Control::ColumnWidth, cx))
            .child(div().debug_selector(|| "width-slider".into()).child(slider))
            .child(self.help(row.help))
            .into_any_element()
    }

    fn align_row(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let current = self.draft.settings().editor_align;
        let buttons: Vec<AnyElement> = ALIGNS
            .iter()
            .map(|(id, name)| {
                let on = current == *id;
                let selector = format!("align-{id}");
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .role(Role::RadioButton)
                    .aria_label(*name)
                    .aria_selected(on)
                    .flex()
                    .items_center()
                    .h(SEG_H)
                    .px(S3)
                    .rounded(R_XS)
                    .cursor_pointer()
                    .text_size(T_SM)
                    .font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                    .text_color(if on { t.fg } else { t.fg_2 })
                    .when(on, |b| b.bg(t.raised))
                    .hover(move |s| s.text_color(t.fg))
                    .child(self.marked(name))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_align(id, cx)))
                    .test_support()
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(FIELD_GAP)
            .child(self.label(row.label))
            .child(div().flex().child(div().id("align-group").flex().p(SEG_PAD).rounded(R_SM).bg(t.well).role(Role::RadioGroup).aria_label(row.label).children(buttons)))
            .child(self.help(row.help))
            .into_any_element()
    }

    fn row(&self, row: &Row, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let settings = self.draft.settings();
        match row.control {
            Control::Hotkey => self.hotkey_row(row, window, cx),
            Control::HideSidebar => self.check_row("hide-sidebar", row.label, settings.sidebar_collapsed, true, row.control, cx),
            Control::OpenAtLogin => {
                let enabled = self.manages_login(cx);
                self.check_row("open-at-login", row.label, settings.open_at_login, enabled, row.control, cx)
            }
            Control::AlwaysOnTop => self.check_row("always-on-top", row.label, settings.always_on_top, true, row.control, cx),
            Control::Theme => self.theme_row(row, window, cx),
            Control::Schemes => self.schemes_row(row, cx),
            Control::CustomColors => self.colors_row(row, window, cx),
            Control::ColumnWidth => self.width_row(row, cx),
            Control::ColumnPosition => self.align_row(row, cx),
            Control::GitEnabled => self.check_row("git-enabled", row.label, settings.git_enabled, true, row.control, cx),
            Control::GithubAccount => self.account_row(cx),
            Control::Vaults => div().flex().flex_col().gap(S3).child(self.help(row.help)).child(self.vaults.clone()).into_any_element(),
        }
    }

    fn account_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let status = self.github_status.as_ref();
        let label = github_button_label(status, &self.draft.saved().git_remote);
        let enabled = self.writable() && status.is_some();
        div()
            .flex()
            .flex_col()
            .gap(FIELD_GAP)
            .child(div().debug_selector(|| "github-account".into()).child(self.help(&account_sentence(status))))
            .child(div().flex().pt(S1).child(self.button("github-settings", label, ButtonKind::Plain, enabled, cx, |_, _, cx| cx.emit(SettingsEvent::OpenGithub))))
            .into_any_element()
    }

    pub fn set_github_status(&mut self, status: GithubStatus, cx: &mut Context<Self>) {
        self.github_status = Some(status);
        cx.notify();
    }

    pub fn github_status(&self) -> Option<&GithubStatus> {
        self.github_status.as_ref()
    }

    pub fn focus_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn set_covered(&mut self, covered: bool, cx: &mut Context<Self>) {
        self.covered = covered;
        cx.notify();
    }

    pub fn saved_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let saved = self.library.borrow().store.settings().clone();
        let changes = self.draft.patch();
        self.draft = Draft::new(saved);
        for (key, value) in changes {
            self.draft.set(&key, value);
        }
        self.sync_controls(window, cx);
        cx.notify();
    }

    fn nav(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let filtered = filter(&self.query);
        let searching = !tokenize(&self.query).is_empty();
        let active = self.active_section();
        let links: Vec<AnyElement> = SECTIONS
            .iter()
            .enumerate()
            .map(|(at, section)| {
                let on = active == Some(at);
                let dim = searching && filtered.rows[at].is_empty();
                let selector = format!("nav-{}", section.id);
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .role(Role::Link)
                    .aria_label(section.title)
                    .flex()
                    .items_center()
                    .gap(S2)
                    .h(ROW_H)
                    .px(S2)
                    .rounded(R_SM)
                    .cursor_pointer()
                    .text_size(T_MD)
                    .font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                    .text_color(if dim {
                        t.fg_3
                    } else if on {
                        t.fg
                    } else {
                        t.fg_2
                    })
                    .when(dim, |l| l.opacity(DIM))
                    .when(on, |l| l.bg(t.pressed))
                    .when(!on, |l| l.hover(move |s| s.bg(t.hover).text_color(t.fg)))
                    .child(svg().path(section.icon).size(NAV_ICON).flex_none().text_color(t.fg_3))
                    .child(section.title)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.jump_to(at, window, cx)))
                    .test_support()
                    .into_any_element()
            })
            .collect();
        div()
            .debug_selector(|| "settings-nav".into())
            .flex_none()
            .w(NAV_W)
            .h_full()
            .flex()
            .flex_col()
            .gap(NAV_GAP)
            .py(S4)
            .px(S2)
            .bg(t.chrome)
            .border_r(HAIRLINE)
            .border_color(t.line)
            .child(div().px(S2).pb(S3).font_family(FONT_DISPLAY).text_size(T_LG).font_weight(FontWeight::SEMIBOLD).child(TITLE))
            .children(links)
    }

    fn search_field(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        div().flex_none().mt(S4).mx(S5).child(
            div()
                .debug_selector(|| "settings-search".into())
                .relative()
                .flex()
                .items_center()
                .h(SEARCH_H)
                .pl(SEARCH_TEXT_LEFT)
                .pr(FIELD_PAD)
                .rounded(R_SM)
                .border(HAIRLINE)
                .border_color(if focused { t.focus } else { Color { a: 0.0, ..t.focus } })
                .bg(if focused { t.field_bg } else { t.well })
                .text_size(T_SM)
                .text_color(t.fg)
                .child(svg().path("icons/search.svg").absolute().left(SEARCH_ICON_LEFT).size(NAV_ICON).text_color(t.fg_3))
                .child(div().flex_1().min_w_0().child(Input::new(&self.search))),
        )
    }

    fn sections(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let filtered = filter(&self.query);
        let mut first = true;
        let mut children: Vec<AnyElement> = Vec::new();
        for (at, section) in SECTIONS.iter().enumerate() {
            let rows = &filtered.rows[at];
            if rows.is_empty() {
                continue;
            }
            let units: Vec<AnyElement> = rows.iter().map(|i| self.row(&section.rows[*i], window, cx)).collect();
            let selector = format!("section-{}", section.id);
            children.push(
                div()
                    .debug_selector(move || selector.clone())
                    .flex()
                    .flex_col()
                    .gap(S4)
                    .pt(S3)
                    .pb(S5)
                    .when(!first, |s| s.border_t(HAIRLINE).border_color(t.line))
                    .child(div().text_size(T_MD).font_weight(FontWeight::SEMIBOLD).child(section.title))
                    .children(units)
                    .into_any_element(),
            );
            first = false;
        }
        if !filtered.any {
            children.push(
                div()
                    .debug_selector(|| "settings-empty".into())
                    .py(S6)
                    .px(S5)
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_color(t.fg_2)
                    .child(div().mb(FIELD_GAP).font_weight(FontWeight::SEMIBOLD).text_color(t.fg).child(EMPTY_TITLE))
                    .child(div().text_size(T_SM).child(EMPTY_SUB))
                    .into_any_element(),
            );
        }
        div()
            .id("settings-scroll")
            .debug_selector(|| "settings-scroll".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(cx.listener(|this, _, _, cx| {
                this.jumped = None;
                cx.notify();
            }))
            .pt(S2)
            .px(S5)
            .pb(S5)
            .children(children)
            .into_any_element()
    }

    fn actions(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let dirty = self.draft.is_dirty();
        let writable = self.writable();
        let note = self.note_text();
        div()
            .debug_selector(|| "settings-actions".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(S2)
            .py(S3)
            .px(S5)
            .border_t(HAIRLINE)
            .border_color(t.line)
            .child(
                div()
                    .debug_selector(|| "settings-note".into())
                    .flex_1()
                    .min_w_0()
                    .text_size(T_SM)
                    .text_color(if self.save_error.is_empty() { t.fg_3 } else { t.danger })
                    .child(note),
            )
            .child(self.button("settings-cancel", if dirty { CANCEL } else { CLOSE }, ButtonKind::Plain, true, cx, Self::request_close))
            .child(self.button("settings-save", SAVE, ButtonKind::Primary, dirty && writable, cx, |this, window, cx| {
                this.save(window, cx);
            }))
    }

    fn prompt(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        div()
            .id("settings-prompt")
            .debug_selector(|| "settings-prompt".into())
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(t.backdrop)
            .occlude()
            .child(
                div()
                    .w(SMALL_WIDTH)
                    .flex()
                    .flex_col()
                    .gap(S4)
                    .p(S5)
                    .rounded(R_MD)
                    .bg(t.raised)
                    .border(FLOAT_LINE)
                    .border_color(t.float_line)
                    .shadow(t.float_shadows())
                    .child(div().font_family(FONT_DISPLAY).text_size(T_LG).font_weight(FontWeight::SEMIBOLD).child(PROMPT_TITLE))
                    .child(
                        div()
                            .debug_selector(|| "settings-prompt-list".into())
                            .text_size(T_SM)
                            .text_color(t.fg_2)
                            .line_height(relative(HELP_LINE_HEIGHT))
                            .child(self.draft.unsaved_line()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(S2)
                            .pt(S1)
                            .child(self.button("prompt-keep", KEEP_EDITING, ButtonKind::Plain, true, cx, |this, _, cx| this.keep_editing(cx)))
                            .child(div().flex_1())
                            .child(self.button("prompt-discard", DISCARD, ButtonKind::Danger, true, cx, Self::discard))
                            .child(self.button("prompt-save", SAVE_AND_CLOSE, ButtonKind::Primary, true, cx, |this, window, cx| {
                                this.save(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }
}

pub const DANGER_HOVER: f32 = 0.14;

pub fn check_box(t: &'static Theme, on: bool) -> Div {
    div()
        .flex_none()
        .size(CHECK_BOX)
        .flex()
        .items_center()
        .justify_center()
        .rounded(R_XS)
        .bg(if on { t.accent } else { t.field_bg })
        .when(!on, |b| b.border(HAIRLINE).border_color(t.field))
        .when(on, |b| b.child(svg().path("icons/check.svg").size(CHECK_ICON).text_color(t.accent_fg)))
}

pub fn button_look(t: &'static Theme, id: SharedString, name: &'static str, kind: ButtonKind, enabled: bool) -> gpui_kit::Stateful<Div> {
    let (fill, hover, text) = match kind {
        ButtonKind::Primary => (t.accent, t.accent_hover, t.accent_fg),
        ButtonKind::Plain => (t.well, t.hover, t.fg),
        ButtonKind::Danger => (t.well, Color { a: t.danger.a * DANGER_HOVER, ..t.danger }, t.danger),
    };
    let selector = id.clone();
    div()
        .id(id)
        .debug_selector(move || selector.to_string())
        .role(Role::Button)
        .aria_label(name)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(CONTROL_H)
        .px(S3)
        .rounded(R_SM)
        .bg(fill)
        .text_color(text)
        .text_size(T_SM)
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .when(!enabled, |b| b.opacity(DISABLED))
        .when(enabled, |b| b.cursor_pointer().hover(move |s| s.bg(hover)))
        .child(name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Plain,
    Danger,
}

impl Render for SettingsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().absolute().top_0().left_0();
        if !self.open {
            return root;
        }
        let hotkey_focused = self.hotkey_focus.is_focused(window);
        if self.hotkey_had_focus && !hotkey_focused {
            cx.defer_in(window, |this, _, cx| this.hotkey_blur(cx));
        }
        self.hotkey_had_focus = hotkey_focused;
        let mode = mode_name(&self.draft.settings(), self.appearance);
        if self.synced_mode != mode {
            self.synced_mode = mode;
            cx.defer_in(window, |this, window, cx| this.sync_controls(window, cx));
        }
        let t = self.theme;
        let viewport = window.viewport_size();
        let width = WIDTH.min(viewport.width * WIDTH_SHARE).min(viewport.width - SIDE_ROOM).max(Pixels::ZERO);
        let height = HEIGHT.min(viewport.height - HEIGHT_ROOM).max(Pixels::ZERO);
        let dialog = cx.entity().downgrade();
        let body = div().flex_1().min_w_0().h_full().flex().flex_col().child(self.search_field(window, cx)).child(self.sections(window, cx)).child(self.actions(cx));
        let popup = DialogPopup::new()
            .w(width)
            .h(height)
            .relative()
            .flex()
            .overflow_hidden()
            .rounded(R_MD)
            .bg(t.raised)
            .border(FLOAT_LINE)
            .border_color(t.float_line)
            .shadow(t.float_shadows())
            .text_color(t.fg)
            .child(
                div()
                    .id("settings-dialog")
                    .debug_selector(|| "settings-dialog".into())
                    .track_focus(&self.focus)
                    .size_full()
                    .flex()
                    .flex_row()
                    .capture_key_down(cx.listener(Self::key))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.nav(cx))
                    .child(body),
            )
            .when(self.asking, |popup| popup.child(self.prompt(cx)));
        root.child(self.clone.clone()).child(
            Dialog::new(cx)
                .accessibility_label(TITLE)
                .layer(0, !self.covered)
                .close_on_escape(false)
                .close_on_backdrop_press(false)
                .backdrop(div().debug_selector(|| "settings-backdrop".into()).absolute().size_full().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        if this.open && !this.asking {
                            this.request_close(window, cx);
                        }
                    }),
                ))
                .on_open_change(move |open, _, window, cx| {
                    if !open {
                        let dialog = dialog.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = dialog.update(cx, |dialog, cx| dialog.request_close(window, cx));
                        });
                    }
                })
                .popup(popup),
        )
    }
}
