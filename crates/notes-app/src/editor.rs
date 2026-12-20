use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::input::{InputEditorStyle, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Edges, Entity, FontWeight, Pixels, Render, Role, SharedString, Window, div, px, relative, svg};
use icu_decimal::DecimalFormatter;
use icu_decimal::input::Decimal;
use icu_locale_core::Locale;
use notes_core::dates::Dates;
use notes_core::files::{FileKind, FileRef, ext_of, is_plain_text_file, is_table_file};
use notes_core::js;
use notes_core::locale::system_locale;
use notes_core::model::Note;
use notes_core::text::{count_lines, count_words};

use crate::library::OpenLibrary;
use crate::note_list::SCROLL_GUTTER;
use crate::note_rows::away_mark;
use crate::theme::{CONTROL_H, Color, FONT_DISPLAY, FONT_SANS, S1, S2, S3, S4, S5, S7, T_LG, T_SM, T_XL, T_XS, Theme};

pub const EDITOR_FONT: Pixels = px(16.0);
pub const BODY_LINE_HEIGHT: f32 = 1.65;
pub const TITLE_LINE_HEIGHT: f32 = 1.2;
pub const NARROW_TITLE: Pixels = px(24.0);
pub const NARROW_EDITOR: Pixels = px(600.0);
pub const COLUMN_PAD_SHARE: f32 = 0.05;
pub const COLUMN_PAD_MAX: Pixels = px(72.0);
pub const CRUMB_ICON: Pixels = px(16.0);
pub const CRUMB_PAD_LEFT: Pixels = px(28.0);
pub const CRUMB_PAD_RIGHT: Pixels = px(6.0);
pub const CRUMB_PULL: Pixels = px(8.0);
pub const STATUS_H: Pixels = px(28.0);
pub const EMPTY_WIDTH: Pixels = px(360.0);
pub const SELECTION_SHARE: f32 = 0.45;

pub const EMPTY_TITLE: &str = "Nothing open";
pub const EMPTY_SUB: &str = "Pick a note from the list, or start a new one.";
pub const NO_FOLDER: &str = "No folder";
pub const TITLE_PLACEHOLDER: &str = "Untitled";

const LANGUAGES: [(&str, &[&str]); 29] = [
    ("LaTeX", &["tex", "latex", "sty", "cls", "ltx"]),
    ("JavaScript", &["js", "mjs", "cjs", "jsx"]),
    ("TypeScript", &["ts", "tsx"]),
    ("JSON", &["json", "jsonc"]),
    ("Python", &["py"]),
    ("YAML", &["yaml", "yml"]),
    ("TOML", &["toml"]),
    ("Shell", &["sh", "bash", "zsh"]),
    ("PowerShell", &["ps1"]),
    ("CSS", &["css"]),
    ("SCSS", &["scss"]),
    ("Less", &["less"]),
    ("XML", &["xml", "svg"]),
    ("HTML", &["html", "htm"]),
    ("SQL", &["sql"]),
    ("Lua", &["lua", "luau"]),
    ("Ruby", &["rb"]),
    ("Go", &["go"]),
    ("Rust", &["rs"]),
    ("C", &["c", "h"]),
    ("C++", &["cpp", "hpp", "cc"]),
    ("Java", &["java"]),
    ("C#", &["cs"]),
    ("Kotlin", &["kt"]),
    ("Swift", &["swift"]),
    ("INI", &["ini", "cfg", "conf", "env", "properties", "editorconfig", "gitattributes"]),
    ("Dockerfile", &["dockerfile"]),
    ("R", &["r"]),
    ("Perl", &["pl"]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Language {
    pub name: &'static str,
    pub code: bool,
}

pub fn language_for(ext: &str) -> Language {
    let ext = ext.to_lowercase();
    if let Some((name, _)) = LANGUAGES.iter().find(|(_, exts)| exts.contains(&ext.as_str())) {
        return Language { name, code: true };
    }
    match ext.as_str() {
        "md" | "markdown" => Language { name: "Markdown", code: false },
        "bib" => Language { name: "BibTeX", code: true },
        _ => Language { name: "Plain text", code: false },
    }
}

pub fn is_code_file(note: &Note) -> bool {
    let file = FileRef { path: note.file_path.as_deref(), kind: note.file_kind.as_deref().and_then(FileKind::from_name) };
    is_plain_text_file(file) && !is_table_file(file) && note.file_path.as_deref().is_some_and(|path| language_for(&ext_of(path)).code)
}

pub struct Numbers(DecimalFormatter);

impl Numbers {
    pub fn new(locale: &Locale) -> Self {
        Self(DecimalFormatter::try_new(locale.into(), Default::default()).unwrap_or_else(|_| Self::fallback()))
    }

    fn fallback() -> DecimalFormatter {
        DecimalFormatter::try_new(Default::default(), Default::default()).expect("the root locale formats numbers")
    }

    pub fn system() -> Self {
        Self::new(&system_locale())
    }

    pub fn format(&self, n: usize) -> String {
        self.0.format(&Decimal::from(n)).to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub count: String,
    pub characters: String,
    pub when: String,
}

fn counted(numbers: &Numbers, n: usize, one: &str, many: &str) -> String {
    format!("{} {}", numbers.format(n), if n == 1 { one } else { many })
}

pub fn status(note: &Note, now: i64, dates: &Dates, numbers: &Numbers) -> Status {
    let body = note.body.as_str();
    let count = if is_code_file(note) { counted(numbers, count_lines(body), "line", "lines") } else { counted(numbers, count_words(body), "word", "words") };
    let characters = counted(numbers, js::len16(body), "character", "characters");
    let when = match note.trashed_at {
        Some(at) => format!("Trashed {}", dates.relative_time(at, now)),
        None => format!("Edited {}", dates.relative_time(note.updated_at, now)),
    };
    Status { count, characters, when }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub path: String,
    pub book: bool,
}

pub fn crumb(library: &OpenLibrary, note: &Note) -> Crumb {
    match away_mark(&library.store.folder_tree(), note.folder_id.as_deref()) {
        Some(away) => Crumb { path: away.path, book: away.book },
        None => Crumb { path: NO_FOLDER.to_owned(), book: false },
    }
}

pub fn column_padding(container: Pixels) -> Pixels {
    (container * COLUMN_PAD_SHARE).clamp(S5, COLUMN_PAD_MAX)
}

pub fn selection_color(t: &Theme) -> Color {
    Color { a: SELECTION_SHARE, ..t.accent }
}

pub struct NoteView {
    library: Rc<OpenLibrary>,
    theme: &'static Theme,
    dates: Dates,
    numbers: Numbers,
    note: Option<Arc<Note>>,
    body: Entity<TextareaState>,
    width: Pixels,
}

impl NoteView {
    pub fn new(library: Rc<OpenLibrary>, theme: &'static Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let body = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_readonly(true, cx);
            state.set_editor_paddings(Edges { top: S1, bottom: S5 + S7, left: px(0.0), right: px(0.0) });
            state
        });
        let view = Self { library, theme, dates: Dates::system(), numbers: Numbers::system(), note: None, body, width: window.viewport_size().width };
        view.style_body(cx);
        view
    }

    fn style_body(&self, cx: &mut Context<Self>) {
        let t = self.theme;
        let style = InputEditorStyle {
            foreground: t.fg.into(),
            muted_foreground: t.fg_3.into(),
            background: t.paper.into(),
            border: t.line.into(),
            selection: selection_color(t).into(),
            caret: t.fg.into(),
            ..InputEditorStyle::default()
        };
        self.body.update(cx, |body, _| body.set_editor_style(style));
    }

    pub fn set_width(&mut self, width: Pixels) {
        self.width = width;
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            self.style_body(cx);
            cx.notify();
        }
    }

    pub fn theme(&self) -> &'static Theme {
        self.theme
    }

    pub fn note(&self) -> Option<&Arc<Note>> {
        self.note.as_ref()
    }

    pub fn body(&self) -> &Entity<TextareaState> {
        &self.body
    }

    pub fn status(&self) -> Option<Status> {
        self.note.as_ref().map(|note| status(note, self.library.store.now(), &self.dates, &self.numbers))
    }

    pub fn show(&mut self, id: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let note = id.and_then(|id| self.library.store.get(id)).cloned();
        if note.as_ref().map(|n| &n.id) == self.note.as_ref().map(|n| &n.id) {
            return;
        }
        let text = note.as_ref().map_or_else(String::new, |n| n.body.clone());
        self.body.update(cx, |body, cx| body.set_value(text, window, cx));
        self.note = note;
        cx.notify();
    }

    pub fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        self.body.update(cx, |body, cx| body.set_scroll_y_f64(f64::from(f32::MIN), cx));
    }

    fn empty(&self) -> AnyElement {
        let t = self.theme;
        div()
            .debug_selector(|| "editor-empty".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .p(S5)
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(S3)
                    .max_w(EMPTY_WIDTH)
                    .text_center()
                    .child(div().debug_selector(|| "editor-empty-title".into()).font_family(FONT_DISPLAY).text_size(T_LG).font_weight(FontWeight::SEMIBOLD).child(EMPTY_TITLE))
                    .child(div().debug_selector(|| "editor-empty-sub".into()).mb(S2).text_color(t.fg_2).child(EMPTY_SUB)),
            )
            .into_any_element()
    }

    fn header(&self, note: &Note, narrow: bool) -> AnyElement {
        let t = self.theme;
        let crumb = crumb(&self.library, note);
        let icon = if crumb.book { "icons/book.svg" } else { "icons/folder.svg" };
        let title = if note.title.is_empty() { (SharedString::from(TITLE_PLACEHOLDER), t.fg_3) } else { (SharedString::from(note.title.clone()), t.fg) };
        let tags = note.tags.join(", ");
        div()
            .flex_none()
            .flex()
            .flex_col()
            .child(
                div().flex().min_h(CONTROL_H).ml(-CRUMB_PULL).child(
                    div()
                        .debug_selector(|| "note-crumb".into())
                        .relative()
                        .flex()
                        .items_center()
                        .min_w_0()
                        .h(CONTROL_H)
                        .pl(CRUMB_PAD_LEFT)
                        .pr(CRUMB_PAD_RIGHT)
                        .text_size(T_SM)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.fg_2)
                        .child(svg().debug_selector(|| "note-crumb-icon".into()).path(icon).absolute().left(CRUMB_PULL).size(CRUMB_ICON).text_color(t.fg_3))
                        .child(div().min_w_0().truncate().child(crumb.path)),
                ),
            )
            .child(
                div()
                    .id("note-title")
                    .debug_selector(|| "note-title".into())
                    .role(Role::Heading)
                    .font_family(FONT_DISPLAY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(if narrow { NARROW_TITLE } else { T_XL })
                    .line_height(relative(TITLE_LINE_HEIGHT))
                    .text_color(title.1)
                    .child(title.0),
            )
            .child(div().debug_selector(|| "note-tags".into()).flex().items_center().h(CONTROL_H).mb(S3).text_size(T_SM).text_color(t.accent_text).truncate().child(tags))
            .into_any_element()
    }

    fn status_line(&self, narrow: bool) -> AnyElement {
        let t = self.theme;
        let status = self.status();
        div()
            .debug_selector(|| "status-line".into())
            .flex_none()
            .w_full()
            .h(STATUS_H)
            .px(S4)
            .flex()
            .items_center()
            .gap(S3)
            .text_size(T_XS)
            .text_color(t.fg_3)
            .whitespace_nowrap()
            .when_some(status, |line, status| {
                line.child(div().debug_selector(|| "status-count".into()).child(status.count))
                    .when(!narrow, |line| line.child(div().debug_selector(|| "status-characters".into()).child(status.characters)))
                    .child(div().debug_selector(|| "status-when".into()).child(status.when))
            })
            .into_any_element()
    }

    fn open_note(&self, note: &Note, width: Pixels) -> AnyElement {
        let t = self.theme;
        let settings = self.library.store.settings();
        let narrow = width < NARROW_EDITOR;
        let container = (width - SCROLL_GUTTER).max(px(0.0));
        let pad = if narrow { S4 } else { column_padding(container) };
        let max_width = if settings.editor_width > 0 { px(settings.editor_width as f32) } else { container };
        let align = settings.editor_align.as_str();
        div()
            .debug_selector(|| "note-view".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .pr(SCROLL_GUTTER)
                    .flex()
                    .flex_row()
                    .when(align != "left", |row| row.child(div().flex_1()))
                    .child(
                        div()
                            .debug_selector(|| "editor-column".into())
                            .flex_none()
                            .w_full()
                            .max_w(max_width)
                            .h_full()
                            .pt(S4)
                            .px(pad)
                            .flex()
                            .flex_col()
                            .child(self.header(note, narrow))
                            .child(
                                div()
                                    .debug_selector(|| "note-body".into())
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .font_family(FONT_SANS)
                                    .text_size(EDITOR_FONT)
                                    .line_height(relative(BODY_LINE_HEIGHT))
                                    .text_color(t.fg)
                                    .child(Textarea::new(&self.body)),
                            ),
                    )
                    .when(align != "right", |row| row.child(div().flex_1())),
            )
            .child(self.status_line(narrow))
            .into_any_element()
    }
}

impl Render for NoteView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let body = match self.note.clone() {
            Some(note) => self.open_note(&note, self.width),
            None => self.empty(),
        };
        div().debug_selector(|| "editor-pane".into()).size_full().flex().flex_col().bg(t.paper).text_color(t.fg).child(body)
    }
}
