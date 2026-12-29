use serde::Serialize;
use serde_json::{Map, Value};

use crate::accelerator::parse_accelerator;
use crate::js;
use crate::panes::Pane;
use crate::text::parse_tags;
use crate::value::{field, finite, non_empty_string, number, number_at, object_like, round, serialize_number, serialize_optional_number, strings, tag_text, text, truthy};

pub const FILE_KINDS: [&str; 6] = ["text", "pdf", "docx", "sheet", "image", "binary"];
pub const STICKY_COLORS: [&str; 6] = ["peach", "cream", "leaf", "sky", "rose", "ink"];
pub const TEX_ENGINES: [&str; 3] = ["pdflatex", "xelatex", "lualatex"];
pub const COLOR_SCHEMES: [&str; 7] = ["notes", "paper", "slate", "forest", "ocean", "rose", "sepia"];
pub const BUILT_IN_SCHEME: &str = "notes";
pub const CUSTOM_SCHEME: &str = "custom";
pub const UNTITLED_FOLDER: &str = "Untitled folder";
const FOLDER_NAME_MAX: usize = 80;
const MAX_BOOK_PAGES: usize = 5000;
const SCRYPT_N: f64 = 32768.0;
const TABS_MAX: usize = 50;
const TAB_ID_MAX: usize = 100;
const EDITOR_WIDTH_MIN: f64 = 480.0;
const EDITOR_WIDTH_MAX: f64 = 1600.0;
const EDITOR_WIDTH_DEFAULT: i64 = 760;

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn time(v: &Value) -> Option<i64> {
    finite(v).map(|f| f as i64)
}

fn rounded_time(v: &Value) -> Option<i64> {
    finite(v).map(|f| round(f) as i64)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NoteLock {
    pub v: u8,
    pub kdf: &'static str,
    #[serde(rename = "N", serialize_with = "serialize_number")]
    pub n: f64,
    pub salt: String,
    pub iv: String,
    pub tag: String,
    pub ct: String,
}

pub fn sanitize_lock(raw: &Value) -> Option<NoteLock> {
    let raw = object_like(raw)?;
    let text = |key: &str| non_empty_string(raw.get(key));
    Some(NoteLock { v: 1, kdf: "scrypt", n: finite(field(raw, "N")).unwrap_or(SCRYPT_N), salt: text("salt")?, iv: text("iv")?, tag: text("tag")?, ct: text("ct")? })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sticky {
    pub x: Option<i64>,
    pub y: Option<i64>,
    pub w: i64,
    pub h: i64,
    pub color: String,
    #[serde(rename = "onTop")]
    pub on_top: bool,
}

pub fn sanitize_sticky(raw: &Value) -> Option<Sticky> {
    let raw = object_like(raw)?;
    let num = |key: &str| rounded_time(field(raw, key));
    let color = field(raw, "color").as_str().filter(|c| STICKY_COLORS.contains(c)).unwrap_or("peach");
    Some(Sticky {
        x: num("x"),
        y: num("y"),
        w: num("w").unwrap_or(280).clamp(180, 1600),
        h: num("h").unwrap_or(260).clamp(140, 1600),
        color: color.to_owned(),
        on_top: field(raw, "onTop") != &Value::Bool(false),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Live {
    pub role: String,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "serialize_optional_number")]
    pub port: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<bool>,
}

pub fn sanitize_live(raw: &Value) -> Option<Live> {
    let raw = object_like(raw)?;
    let role = field(raw, "role").as_str().filter(|r| matches!(*r, "host" | "guest"))?;
    let url = field(raw, "url").as_str()?;
    Some(Live {
        role: role.to_owned(),
        url: url.to_owned(),
        token: field(raw, "token").as_str().map(str::to_owned),
        port: finite(field(raw, "port")),
        pending: truthy(field(raw, "pending")).then_some(true),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TexOptions {
    pub engine: String,
    #[serde(rename = "haltOnError")]
    pub halt_on_error: bool,
    #[serde(rename = "compileOnSave")]
    pub compile_on_save: bool,
}

impl Default for TexOptions {
    fn default() -> Self {
        Self { engine: TEX_ENGINES[0].to_owned(), halt_on_error: false, compile_on_save: false }
    }
}

impl TexOptions {
    pub fn patched(&self, raw: &Value) -> Self {
        let mut next = self.clone();
        let Some(raw) = object_like(raw) else { return next };
        if let Some(engine) = field(raw, "engine").as_str().filter(|e| TEX_ENGINES.contains(e)) {
            next.engine = engine.to_owned();
        }
        if let Some(halt) = field(raw, "haltOnError").as_bool() {
            next.halt_on_error = halt;
        }
        if let Some(compile) = field(raw, "compileOnSave").as_bool() {
            next.compile_on_save = compile;
        }
        next
    }
}

pub fn tex_options_from(raw: &Value) -> Option<TexOptions> {
    object_like(raw).map(|_| TexOptions::default().patched(raw))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub folder_id: Option<String>,
    pub file_path: Option<String>,
    pub file_kind: Option<String>,
    #[serde(serialize_with = "serialize_optional_number")]
    pub file_mtime: Option<f64>,
    pub vault_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trashed_from: Option<String>,
    pub sticky: Option<Sticky>,
    pub live: Option<Live>,
    pub lock: Option<NoteLock>,
    pub remind_at: Option<i64>,
    pub reminded_at: Option<i64>,
    pub pinned: bool,
    pub keep_out_of_history: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tex_options: Option<TexOptions>,
    pub created_at: i64,
    pub updated_at: i64,
    pub trashed_at: Option<i64>,
}

impl Note {
    pub fn is_trashed(&self) -> bool {
        self.trashed_at.is_some_and(|at| at != 0)
    }

    pub fn reminds_at(&self) -> Option<i64> {
        self.remind_at.filter(|at| *at != 0)
    }

    pub fn rings_at(&self) -> Option<i64> {
        self.reminds_at().filter(|at| !self.is_trashed() && self.reminded_at.is_none_or(|done| done < *at))
    }

    pub fn is_due(&self, now: i64) -> bool {
        self.rings_at().is_some_and(|at| at <= now)
    }
}

pub fn note_from(raw: &Map<String, Value>, now: i64) -> Note {
    let created_at = time(field(raw, "createdAt")).unwrap_or(now);
    let lock = sanitize_lock(field(raw, "lock"));
    Note {
        id: non_empty_string(raw.get("id")).unwrap_or_else(new_id),
        title: field(raw, "title").as_str().unwrap_or("").to_owned(),
        body: field(raw, "body").as_str().filter(|_| lock.is_none()).unwrap_or("").to_owned(),
        tags: parse_tags(&tag_text(field(raw, "tags"))),
        folder_id: non_empty_string(raw.get("folderId")),
        file_path: non_empty_string(raw.get("filePath")),
        file_kind: field(raw, "fileKind").as_str().filter(|k| FILE_KINDS.contains(k)).map(str::to_owned),
        file_mtime: finite(field(raw, "fileMtime")),
        vault_id: non_empty_string(raw.get("vaultId")),
        trashed_from: non_empty_string(raw.get("trashedFrom")),
        sticky: sanitize_sticky(field(raw, "sticky")),
        live: sanitize_live(field(raw, "live")),
        lock,
        remind_at: rounded_time(field(raw, "remindAt")),
        reminded_at: rounded_time(field(raw, "remindedAt")),
        pinned: truthy(field(raw, "pinned")),
        keep_out_of_history: field(raw, "keepOutOfHistory") == &Value::Bool(true),
        tex_options: tex_options_from(field(raw, "texOptions")),
        created_at,
        updated_at: time(field(raw, "updatedAt")).unwrap_or(created_at),
        trashed_at: time(field(raw, "trashedAt")),
    }
}

pub fn sanitize_note(raw: &Value, now: i64) -> Option<Note> {
    object_like(raw).map(|raw| note_from(raw, now))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub created_at: i64,
    #[serde(serialize_with = "serialize_optional_number")]
    pub order: Option<f64>,
    pub vault_id: Option<String>,
    pub dir_path: Option<String>,
    pub book: bool,
    pub page_order: Vec<String>,
}

pub fn clean_folder_name(name: &Value) -> String {
    let text = if name.is_null() { String::new() } else { text(name) };
    let collapsed = js::collapse_space(&text.replace(['\r', '\n', '\t'], " ")).into_owned();
    let trimmed = js::trim(&collapsed);
    js::prefix16(if trimmed.is_empty() { UNTITLED_FOLDER } else { trimmed }, FOLDER_NAME_MAX).to_owned()
}

pub fn folder_from(raw: &Map<String, Value>, now: i64) -> Folder {
    Folder {
        id: non_empty_string(raw.get("id")).unwrap_or_else(new_id),
        name: clean_folder_name(field(raw, "name")),
        parent_id: non_empty_string(raw.get("parentId")),
        created_at: time(field(raw, "createdAt")).unwrap_or(now),
        order: finite(field(raw, "order")),
        vault_id: non_empty_string(raw.get("vaultId")),
        dir_path: non_empty_string(raw.get("dirPath")),
        book: truthy(field(raw, "book")),
        page_order: field(raw, "pageOrder")
            .as_array()
            .map(|ids| ids.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()).take(MAX_BOOK_PAGES).map(str::to_owned).collect())
            .unwrap_or_default(),
    }
}

pub fn sanitize_folder(raw: &Value, now: i64) -> Option<Folder> {
    object_like(raw).map(|raw| folder_from(raw, now))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Vault {
    pub id: String,
    pub name: String,
    pub path: String,
    pub remote: String,
    pub auto_sync: bool,
    pub sync_minutes: i64,
    pub created_at: i64,
    pub home: bool,
}

fn base_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed)
}

pub fn sanitize_vault(raw: &Value, now: i64) -> Option<Vault> {
    let raw = object_like(raw)?;
    let path = non_empty_string(raw.get("path"))?;
    let name = if truthy(field(raw, "name")) { field(raw, "name").clone() } else { Value::String(base_name(&path).to_owned()) };
    let minutes = number_at(raw, "syncMinutes");
    Some(Vault {
        id: non_empty_string(raw.get("id")).unwrap_or_else(new_id),
        name: clean_folder_name(&name),
        path: crate::vault_files::resolved(&path),
        remote: field(raw, "remote").as_str().map(|r| js::prefix16(js::trim(r), 500).to_owned()).unwrap_or_default(),
        auto_sync: field(raw, "autoSync") != &Value::Bool(false),
        sync_minutes: if minutes.is_finite() { round(minutes).clamp(1.0, 240.0) as i64 } else { 5 },
        created_at: time(field(raw, "createdAt")).unwrap_or(now),
        home: truthy(field(raw, "home")),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ColorSeed {
    pub background: String,
    pub text: String,
    pub accent: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CustomColors {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<ColorSeed>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<ColorSeed>,
}

fn hex(v: &Value) -> Option<String> {
    let s = v.as_str()?;
    (s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.to_lowercase())
}

fn clean_seed(raw: &Value) -> Option<ColorSeed> {
    let raw = object_like(raw)?;
    Some(ColorSeed { background: hex(field(raw, "background"))?, text: hex(field(raw, "text"))?, accent: hex(field(raw, "accent"))? })
}

pub fn clean_custom_colors(raw: &Value) -> Option<CustomColors> {
    let raw = object_like(raw)?;
    let colors = CustomColors { light: clean_seed(field(raw, "light")), dark: clean_seed(field(raw, "dark")) };
    (colors.light.is_some() || colors.dark.is_some()).then_some(colors)
}

pub fn clean_scheme_id(id: &Value, custom: Option<&CustomColors>) -> String {
    match id.as_str() {
        Some(CUSTOM_SCHEME) if custom.is_some() => CUSTOM_SCHEME,
        Some(known) if COLOR_SCHEMES.contains(&known) => known,
        _ => BUILT_IN_SCHEME,
    }
    .to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WindowRect {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PaneSide {
    pub ids: Vec<String>,
    pub current: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Panes {
    pub split: bool,
    #[serde(serialize_with = "serialize_number")]
    pub ratio: f64,
    pub active: String,
    pub left: PaneSide,
    pub right: PaneSide,
}

fn pane_side(raw: &Value) -> PaneSide {
    let mut ids: Vec<String> = Vec::new();
    if let Some(items) = object_like(raw).and_then(|o| o.get("ids")).and_then(Value::as_array) {
        for id in items.iter().filter_map(Value::as_str).filter(|s| !s.is_empty() && js::len16(s) <= TAB_ID_MAX) {
            if !ids.iter().any(|seen| seen == id) {
                ids.push(id.to_owned());
            }
        }
    }
    ids.truncate(TABS_MAX);
    let current = object_like(raw).and_then(|o| o.get("current")).and_then(Value::as_str).filter(|c| ids.iter().any(|id| id == c)).map(str::to_owned);
    PaneSide { ids, current }
}

pub fn sanitize_panes(raw: &Value) -> Panes {
    let empty = Map::new();
    let p = raw.as_object().unwrap_or(&empty);
    let left = pane_side(field(p, "left"));
    let mut right = pane_side(field(p, "right"));
    right.ids.retain(|id| !left.ids.contains(id));
    if right.current.as_ref().is_some_and(|c| !right.ids.contains(c)) {
        right.current = None;
    }
    let split = truthy(field(p, "split"));
    let ratio = number_at(p, "ratio");
    Panes {
        split,
        ratio: if ratio.is_finite() { (round(ratio * 1000.0) / 1000.0).clamp(0.2, 0.8) } else { 0.5 },
        active: if split && field(p, "active").as_str() == Some("right") { "right" } else { "left" }.to_owned(),
        left,
        right: if split { right } else { PaneSide { ids: Vec::new(), current: None } },
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub hotkey: String,
    pub theme: String,
    pub color_scheme: String,
    pub custom_colors: Option<CustomColors>,
    pub font_size: i64,
    pub open_at_login: bool,
    pub always_on_top: bool,
    pub auto_update: bool,
    pub sort: String,
    pub sidebar_collapsed: bool,
    pub hints_shown: Vec<String>,
    pub list_collapsed: bool,
    pub list_mode: String,
    pub list_layout: i64,
    pub last_folder_id: Option<String>,
    pub sidebar_width: i64,
    pub list_width: i64,
    pub expanded_folders: Vec<String>,
    pub tree_expanded: Vec<String>,
    pub tags_collapsed: bool,
    pub editor_mode: String,
    pub editor_align: String,
    pub editor_width: i64,
    pub column_layout: i64,
    pub panes: Option<Panes>,
    pub git_enabled: bool,
    pub git_remote: String,
    pub tts_voice: String,
    #[serde(serialize_with = "serialize_number")]
    pub tts_rate: f64,
    #[serde(serialize_with = "serialize_number")]
    pub zoom_level: f64,
    pub window: Option<WindowRect>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: "CommandOrControl+Alt+N".to_owned(),
            theme: "system".to_owned(),
            color_scheme: BUILT_IN_SCHEME.to_owned(),
            custom_colors: None,
            font_size: 16,
            open_at_login: true,
            always_on_top: false,
            auto_update: true,
            sort: "updated".to_owned(),
            sidebar_collapsed: false,
            hints_shown: Vec::new(),
            list_collapsed: false,
            list_mode: "tree".to_owned(),
            list_layout: 1,
            last_folder_id: None,
            sidebar_width: i64::from(Pane::Sidebar.limits().default),
            list_width: i64::from(Pane::List.limits().default),
            expanded_folders: Vec::new(),
            tree_expanded: Vec::new(),
            tags_collapsed: false,
            editor_mode: "rendered".to_owned(),
            editor_align: "center".to_owned(),
            editor_width: EDITOR_WIDTH_DEFAULT,
            column_layout: 3,
            panes: None,
            git_enabled: true,
            git_remote: String::new(),
            tts_voice: String::new(),
            tts_rate: 1.0,
            zoom_level: 0.0,
            window: None,
            extra: Map::new(),
        }
    }
}

const SETTING_KEYS: [&str; 31] = [
    "hotkey",
    "theme",
    "colorScheme",
    "customColors",
    "fontSize",
    "openAtLogin",
    "alwaysOnTop",
    "autoUpdate",
    "sort",
    "sidebarCollapsed",
    "hintsShown",
    "listCollapsed",
    "listMode",
    "listLayout",
    "lastFolderId",
    "sidebarWidth",
    "listWidth",
    "expandedFolders",
    "treeExpanded",
    "tagsCollapsed",
    "editorMode",
    "editorAlign",
    "editorWidth",
    "columnLayout",
    "panes",
    "gitEnabled",
    "gitRemote",
    "ttsVoice",
    "ttsRate",
    "zoomLevel",
    "window",
];

fn one_of(v: Option<&Value>, allowed: &[&str], fallback: &str) -> String {
    v.and_then(Value::as_str).filter(|s| allowed.contains(s)).unwrap_or(fallback).to_owned()
}

fn editor_width(v: Option<&Value>) -> i64 {
    let n = v.map_or(f64::from(EDITOR_WIDTH_DEFAULT as i32), number);
    if !n.is_finite() {
        EDITOR_WIDTH_DEFAULT
    } else if n <= 0.0 {
        0
    } else {
        round(n).clamp(EDITOR_WIDTH_MIN, EDITOR_WIDTH_MAX) as i64
    }
}

fn window_rect(v: Option<&Value>) -> Option<WindowRect> {
    let w = v.and_then(Value::as_object)?;
    let size = |key: &str| finite(field(w, key)).filter(|n| *n > 100.0);
    let place = |key: &str| finite(field(w, key));
    Some(WindowRect { x: round(place("x")?) as i64, y: round(place("y")?) as i64, width: round(size("width")?) as i64, height: round(size("height")?) as i64 })
}

pub fn sanitize_settings(input: &Value) -> Settings {
    let empty = Map::new();
    let src = input.as_object().unwrap_or(&empty);
    let d = Settings::default();
    let get = |key: &str| src.get(key);
    let flag = |key: &str, default: bool| get(key).map_or(default, truthy);
    let hotkey = get("hotkey").and_then(Value::as_str).and_then(|h| parse_accelerator(h, cfg!(target_os = "macos")).ok()).filter(|h| !h.is_empty()).unwrap_or(d.hotkey);
    let custom_colors = get("customColors").and_then(clean_custom_colors);
    let color_scheme = clean_scheme_id(get("colorScheme").unwrap_or(&Value::String(d.color_scheme)), custom_colors.as_ref());
    let font_size = get("fontSize").map_or(f64::from(d.font_size as i32), number);
    let list_layout = number_at(src, "listLayout");
    let list_mode = if list_layout.is_nan() || list_layout < 1.0 { "tree".to_owned() } else { one_of(get("listMode"), &["list"], "tree") };
    let zoom = get("zoomLevel").map_or(0.0, number);
    let tts_rate = get("ttsRate").map_or(1.0, number);
    let pane = |p: Pane, key: &str| i64::from(p.clamp(get(key).map_or(f64::from(p.limits().default), number)));
    let mut editor_align = one_of(get("editorAlign"), &["left", "center", "right"], &d.editor_align);
    let mut editor_width = editor_width(get("editorWidth"));
    let column_layout = number_at(src, "columnLayout");
    let column_layout = if column_layout.is_nan() { 0.0 } else { column_layout };
    if column_layout < 2.0 && editor_width == EDITOR_WIDTH_DEFAULT && editor_align == "left" {
        editor_align = d.editor_align.clone();
    }
    if column_layout < 3.0 && editor_width == 0 {
        editor_width = EDITOR_WIDTH_DEFAULT;
    }
    Settings {
        hotkey,
        theme: one_of(get("theme"), &["system", "light", "dark"], "system"),
        color_scheme,
        custom_colors,
        font_size: if font_size.is_finite() { round(font_size).clamp(12.0, 28.0) as i64 } else { d.font_size },
        open_at_login: flag("openAtLogin", d.open_at_login),
        always_on_top: flag("alwaysOnTop", d.always_on_top),
        auto_update: flag("autoUpdate", d.auto_update),
        sort: one_of(get("sort"), &["updated", "created", "title"], "updated"),
        sidebar_collapsed: flag("sidebarCollapsed", d.sidebar_collapsed),
        hints_shown: strings(get("hintsShown"), 100),
        list_collapsed: flag("listCollapsed", d.list_collapsed),
        list_mode,
        list_layout: 1,
        last_folder_id: non_empty_string(get("lastFolderId")),
        sidebar_width: pane(Pane::Sidebar, "sidebarWidth"),
        list_width: pane(Pane::List, "listWidth"),
        expanded_folders: strings(get("expandedFolders"), 5000),
        tree_expanded: strings(get("treeExpanded"), 5000),
        tags_collapsed: flag("tagsCollapsed", d.tags_collapsed),
        editor_mode: one_of(get("editorMode"), &["source"], "rendered"),
        editor_align,
        editor_width,
        column_layout: 3,
        panes: get("panes").filter(|p| !p.is_null()).map(sanitize_panes),
        git_enabled: flag("gitEnabled", d.git_enabled),
        git_remote: get("gitRemote").and_then(Value::as_str).map(|r| js::prefix16(js::trim(r), 500).to_owned()).unwrap_or_default(),
        tts_voice: get("ttsVoice").and_then(Value::as_str).map(|v| js::prefix16(v, 200).to_owned()).unwrap_or_default(),
        tts_rate: if tts_rate.is_finite() { (round(tts_rate * 10.0) / 10.0).clamp(0.5, 2.0) } else { 1.0 },
        zoom_level: if zoom.is_finite() { (round(zoom * 2.0) / 2.0).clamp(-3.0, 5.0) } else { 0.0 },
        window: window_rect(get("window")),
        extra: src.iter().filter(|(k, _)| !SETTING_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect(),
    }
}

impl Settings {
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("settings serialize to JSON")
    }
}
