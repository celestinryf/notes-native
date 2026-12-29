use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::input::{
    DiagnosticColors, Editor, EditorLineNumberRenderer, EditorState, Enter, Input, InputEditorStyle, InputEvent, InputState, Paste, SpellChecker, TextDecoration,
    TextDecorationCollection, Textarea, TextareaState, WrappingIndent,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, Bounds, Context, Edges, Entity, EventEmitter, ExternalPaths, FontFeatures, FontStyle, FontWeight, Global, HighlightStyle, KeyBinding,
    KeyDownEvent, ListState, PathPromptOptions, Pixels, Render, Role, ShapedLine, SharedString, Subscription, Task, TextRun, TextStyle, UnderlineStyle, Window, actions, div, px,
    relative, svg,
};
use icu_decimal::DecimalFormatter;
use icu_decimal::input::Decimal;
use icu_locale_core::Locale;
use notes_core::attachments::{
    Attached, NOT_A_PICTURE, NOT_BACKED_UP, NOT_SHOWN_IN_NOTE, PictureSource, TOO_LARGE_FOR_NOTE, append_links, insert_links, is_picture_file, place_links,
};
use notes_core::dates::Dates;
use notes_core::files::{FileKind, FileRef, ext_of, is_plain_text_file, is_table_file, is_viewer_only_file};
use notes_core::front_matter::{file_keeps_tags, note_tags, set_note_tags};
use notes_core::js;
use notes_core::link_dialog::NOTE_SCHEME;
use notes_core::live_edit::{self, shift_range};
use notes_core::locale::system_locale;
use notes_core::markdown::parse_with_tags;
use notes_core::model::Note;
use notes_core::source_edit::{self, Edit, front_matter_lines, position};
use notes_core::store::{CONFLICT, NotePatch, Store, StoreError, Tags};
use notes_core::tag_edit::{Format, toggle};
use notes_core::text::{count_lines, count_words, derive_title, parse_tags, truncate};

use crate::code_blocks::CodeBlocks;
use crate::highlight::{Syntax, grammar_for, highlighter_factory};
use crate::library::{OpenLibrary, SharedLibrary};
use crate::live::{LiveEdited, LiveNote, LiveRequest, NOT_TEXT, map_through};
use crate::math_view::{Formulas, formulas_for};
use crate::note_list::SCROLL_GUTTER;
use crate::note_rows::away_mark;
use crate::pictures::{PictureContext, Pictures, clipboard_picture};
use crate::related::{RelatedEvent, RelatedPanel};
use crate::rendered::{FollowFn, LinkTarget, RenderedNote, rendered_list, rendered_view};
use crate::spelling::{CHECK_BUDGET, Prose, Spelling, words_for};
use crate::theme::{
    COLUMN_PAD_MAX, CONTROL_H, Color, EMPTY_STATE_W, FONT_DISPLAY, FONT_MONO, FONT_SANS, HAIRLINE, ICON, ICON_TEXT_INSET, Mode, NARROW_EDITOR_W, S1, S2, S3, S4, S5, S7, T_LG,
    T_NARROW_TITLE, T_NOTE, T_SM, T_SOURCE, T_XL, T_XS, Theme,
};

pub const EDITOR_FONT: Pixels = T_NOTE;
pub const SOURCE_FONT: Pixels = T_SOURCE;
pub const GUTTER_MIN_DIGITS: usize = 3;
pub const SAVE_PAUSE: Duration = Duration::from_millis(350);
pub const SAVE_RETRY: Duration = Duration::from_millis(3000);
pub const SOURCE_CONTEXT: &str = "NoteSource";
pub const BODY_LINE_HEIGHT: f32 = 1.65;
pub const TITLE_LINE_HEIGHT: f32 = 1.2;
pub const NARROW_TITLE: Pixels = T_NARROW_TITLE;
pub const NARROW_EDITOR: Pixels = NARROW_EDITOR_W;
pub const COLUMN_PAD_SHARE: f32 = 0.05;
pub const CRUMB_ICON: Pixels = ICON;
pub const CRUMB_PAD_LEFT: Pixels = ICON_TEXT_INSET;
pub const CRUMB_PAD_RIGHT: Pixels = S2;
pub const CRUMB_PULL: Pixels = S2;
pub const STATUS_H: Pixels = CONTROL_H;
pub const EMPTY_WIDTH: Pixels = EMPTY_STATE_W;
pub const SELECTION_SHARE: f32 = 0.45;

pub const EMPTY_TITLE: &str = "Nothing open";
pub const EMPTY_SUB: &str = "Pick a note from the list, or start a new one.";
pub const NO_FOLDER: &str = "No folder";
pub const TITLE_PLACEHOLDER: &str = "Untitled";
pub const VIEWER_ONLY_SWITCH: &str = "This file is shown as it is; it has no Markdown view to switch to.";
pub const PLAIN_TEXT_SWITCH: &str = "This is a plain-text file, so it is edited as the text it is.";
pub const SHOW_SOURCE: &str = "Show Markdown source";
pub const SHOW_RENDERED: &str = "Back to the rendered view";
pub const LINK_HINT: &str = "Alt+Enter opens the link";
pub const SAVED: &str = "Saved";
pub const SAVING: &str = "Saving\u{2026}";
pub const SAVE_FAILED: &str = "Save failed";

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

pub fn language_names() -> Vec<&'static str> {
    LANGUAGES.iter().map(|(name, _)| *name).chain(["Markdown", "BibTeX", "Plain text"]).collect()
}

fn file_ref(note: &Note) -> FileRef<'_> {
    FileRef { path: note.file_path.as_deref(), kind: note.file_kind.as_deref().and_then(FileKind::from_name) }
}

pub fn is_markdown_note(note: &Note) -> bool {
    let file = file_ref(note);
    !is_plain_text_file(file) && !is_viewer_only_file(file) && !is_table_file(file)
}

pub fn uses_source(note: &Note) -> bool {
    is_markdown_note(note) || is_code_file(note)
}

pub fn wraps_selection(note: &Note) -> bool {
    !is_plain_text_file(file_ref(note))
}

pub fn is_text_note(note: &Note) -> bool {
    let file = file_ref(note);
    is_plain_text_file(file) && !is_table_file(file) && !is_code_file(note)
}

pub fn prose_of(note: &Note) -> Option<Prose> {
    if is_markdown_note(note) {
        Some(Prose::Markdown)
    } else if is_text_note(note) {
        Some(Prose::Text)
    } else {
        None
    }
}

pub fn is_code_file(note: &Note) -> bool {
    let file = file_ref(note);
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
    status_of(note, &note.body, now, dates, numbers)
}

pub fn status_of(note: &Note, body: &str, now: i64, dates: &Dates, numbers: &Numbers) -> Status {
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

actions!(note_source, [Bold, Italic, Link, Indent, Outdent, ContinueList, PasteText]);

struct SourceKeys;

impl Global for SourceKeys {}

pub fn bind_source_keys(cx: &mut App) {
    if cx.has_global::<SourceKeys>() {
        return;
    }
    cx.set_global(SourceKeys);
    let context = Some("NoteSource > Input");
    let mac = cx.platform_info().is_mac();
    let paste_text = if mac { "cmd-shift-v" } else { "ctrl-shift-v" };
    cx.bind_keys([
        KeyBinding::new(paste_text, Paste, Some("Input")),
        KeyBinding::new(paste_text, PasteText, context),
        KeyBinding::new(if mac { "cmd-b" } else { "ctrl-b" }, Bold, context),
        KeyBinding::new(if mac { "cmd-i" } else { "ctrl-i" }, Italic, context),
        KeyBinding::new(if mac { "cmd-k" } else { "ctrl-k" }, Link, context),
        KeyBinding::new("tab", Indent, context),
        KeyBinding::new("shift-tab", Outdent, context),
        KeyBinding::new("enter", ContinueList, context),
    ]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveState {
    Saved,
    Saving,
    Failed,
}

impl SaveState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Saved => SAVED,
            Self::Saving => SAVING,
            Self::Failed => SAVE_FAILED,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteSaved {
    pub id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    pub title: Option<String>,
    pub body: Option<String>,
    pub tags: Option<String>,
}

impl Draft {
    fn patch(&self) -> NotePatch {
        NotePatch { title: self.title.clone(), body: self.body.clone(), tags: self.tags.as_deref().map(Tags::from), ..NotePatch::default() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Shown {
    id: String,
    title: Option<String>,
    tags: Option<String>,
    body: Option<(String, String)>,
}

pub fn edit_between(now: &str, next: &str, selection: &Range<usize>) -> Edit {
    let prefix = now.char_indices().zip(next.char_indices()).take_while(|((_, a), (_, b))| a == b).last().map_or(0, |((i, c), _)| i + c.len_utf8());
    let rest_now = &now[prefix..];
    let rest_next = &next[prefix..];
    let suffix = rest_now.chars().rev().zip(rest_next.chars().rev()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum::<usize>();
    let range = prefix..now.len() - suffix;
    let text = next[prefix..next.len() - suffix].to_owned();
    let moved = |at: usize| {
        if at <= range.start {
            at
        } else if at >= range.end {
            at + text.len() - range.len()
        } else {
            range.start + text.len()
        }
    };
    let selection = moved(selection.start)..moved(selection.end);
    Edit { range, text, selection }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleTyped {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Title,
    Tags,
}

pub const TAGS_PLACEHOLDER: &str = "Add tags, separated by commas";
pub const TITLE_ROWS: usize = 6;

pub fn one_line(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\n', '\r'], " ")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictKept {
    pub id: String,
    pub copy_id: String,
    pub message: String,
    pub shown: bool,
}

pub const CONFLICT_TITLE_MAX: usize = 30;
pub const NOTE_GONE_FOR_COPY: &str = "the note is no longer in the library";
pub const OPEN_COPY: &str = "Open";

pub fn conflict_message(title: &str, copy_title: &str) -> String {
    format!("\"{}\" changed outside Notes while you were typing. Your text is in \"{}\".", truncate(title, CONFLICT_TITLE_MAX), truncate(copy_title, CONFLICT_TITLE_MAX))
}

pub const PICTURE_FAILED: &str = "Could not add the picture: ";

pub fn picture_error_text(err: &StoreError) -> String {
    if [TOO_LARGE_FOR_NOTE, NOT_SHOWN_IN_NOTE, NOT_A_PICTURE].contains(&err.message.as_str()) { err.message.clone() } else { format!("{PICTURE_FAILED}{}", err.message) }
}

pub const CANNOT_ATTACH_HERE: &str = "Open an editable, unlocked note first.";
pub const KEPT_WITHOUT_LINK: &str = "Attached files are kept in the attachments folder; that note can no longer take them.";

pub fn attached_message(attached: &[Attached]) -> String {
    match attached {
        [one] => format!("Attached {}", one.name),
        many => format!("Attached {} files", many.len()),
    }
}

pub fn attached_later_message(title: &str) -> String {
    format!("Attached to \"{}\", the note that was open when you chose the files.", truncate(title, CONFLICT_TITLE_MAX))
}

pub fn save_error_text(message: &str) -> String {
    format!("Could not save: {message}. Retrying.")
}

pub struct Gutter {
    pub color: Color,
    pub active: Color,
}

impl Gutter {
    pub fn of(t: &Theme) -> Self {
        Self { color: t.fg_3, active: t.fg_2 }
    }

    fn style(body: &TextStyle) -> TextStyle {
        TextStyle { font_family: FONT_MONO.into(), font_size: T_XS.into(), ..body.clone() }
    }
}

impl EditorLineNumberRenderer for Gutter {
    fn measure_line_numbers(&self, digits: usize, body: &TextStyle, window: &Window) -> (Pixels, Pixels) {
        if digits == 0 {
            return (Pixels::ZERO, S3);
        }
        let style = Self::style(body);
        let font_id = window.text_system().resolve_font(&style.font());
        let digit = "0123456789".chars().map(|d| window.text_system().layout_width(font_id, T_XS, d)).fold(Pixels::ZERO, Pixels::max);
        (digit * digits.max(GUTTER_MIN_DIGITS) as f32, S3)
    }

    fn resolve_line_number_baseline_offset(&self, body: &TextStyle, window: &Window) -> Pixels {
        let text = window.text_system();
        let line_height = window.line_height();
        let baseline = |style: &TextStyle| {
            let size = style.font_size.to_pixels(window.rem_size());
            let font_id = text.resolve_font(&style.font());
            let ascent = text.ascent(font_id, size);
            let descent = text.descent(font_id, size).abs();
            (line_height - ascent - descent) / 2.0 + ascent
        };
        baseline(body) - baseline(&Self::style(body))
    }

    fn shape_line_number(&self, number: usize, is_active: bool, body: &TextStyle, window: &Window, _: &App) -> ShapedLine {
        let label: SharedString = number.to_string().into();
        let run = TextRun {
            len: label.len(),
            font: Self::style(body).font(),
            color: (if is_active { self.active } else { self.color }).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window.text_system().shape_line(label, T_XS, &[run], None)
    }
}

pub fn source_features() -> FontFeatures {
    FontFeatures(Arc::new(vec![("calt".to_owned(), 0), ("liga".to_owned(), 0)]))
}

pub fn caret_color(t: &Theme) -> Color {
    match t.mode {
        Mode::Light => t.ember,
        Mode::Dark => t.tangerine,
    }
}

pub fn misspelled_style(t: &Theme) -> HighlightStyle {
    HighlightStyle { underline: Some(UnderlineStyle { color: Some(t.danger.into()), thickness: HAIRLINE, wavy: true }), ..HighlightStyle::default() }
}

pub fn front_matter_style(t: &Theme) -> HighlightStyle {
    HighlightStyle { color: Some(t.fg_3.into()), font_weight: Some(FontWeight::NORMAL), font_style: Some(FontStyle::Normal), ..HighlightStyle::default() }
}

fn line_end(text: &str, lines: usize) -> usize {
    text.match_indices('\n').nth(lines.saturating_sub(1)).map_or(text.len(), |(at, _)| at)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reloaded {
    Same,
    Shown,
    Gone,
    Kept(String),
    Removed(String),
}

pub struct NoteView {
    library: SharedLibrary,
    theme: &'static Theme,
    dates: Dates,
    numbers: Numbers,
    note: Option<Arc<Note>>,
    body: Entity<TextareaState>,
    source: Entity<EditorState>,
    front: TextDecorationCollection,
    shows_source: bool,
    rendered: Option<Rc<RenderedNote>>,
    rendered_list: ListState,
    live_note: Option<Entity<LiveNote>>,
    _live_note: Option<Subscription>,
    editable: bool,
    live: Option<(String, String)>,
    save: SaveState,
    error: Option<String>,
    dirty: bool,
    pending: BTreeMap<String, Draft>,
    copied: BTreeMap<String, (String, Draft)>,
    title: Entity<TextareaState>,
    tags: Entity<InputState>,
    head_editable: bool,
    title_dirty: bool,
    tags_dirty: bool,
    window_handle: AnyWindowHandle,
    _title: Subscription,
    _tags: Subscription,
    fix_shown: Option<Shown>,
    save_timer: Option<Task<()>>,
    retry_timer: Option<Task<()>>,
    counting: Option<Task<()>>,
    picking: Option<Task<()>>,
    source_mode: Option<bool>,
    pictures: Rc<Pictures>,
    formulas: Rc<Formulas>,
    code: Entity<CodeBlocks>,
    follow: FollowFn,
    _live_requests: Option<Subscription>,
    _live_caret: Option<Subscription>,
    width: Pixels,
    markdown_spelling: Option<Rc<Spelling>>,
    text_spelling: Option<Rc<Spelling>>,
    spelling: Option<Prose>,
    marks: TextDecorationCollection,
    found: Vec<Range<usize>>,
    marked: Vec<Range<usize>>,
    learned: usize,
    _edits: Subscription,
    _source: Subscription,
    related: Entity<RelatedPanel>,
    _related: Subscription,
}

impl EventEmitter<NoteSaved> for NoteView {}
impl EventEmitter<ConflictKept> for NoteView {}
impl EventEmitter<TitleTyped> for NoteView {}
impl EventEmitter<LiveRequest> for NoteView {}

impl NoteView {
    pub fn new(library: SharedLibrary, theme: &'static Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let body = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_readonly(true, cx);
            state.set_editor_paddings(Edges { top: S1, bottom: S5 + S7, left: Pixels::ZERO, right: Pixels::ZERO });
            state
        });
        let source = cx.new(|cx| {
            let mut state = EditorState::new(window, cx).folding(false).indent_guides(false).scroll_beyond_last_line(Some(0));
            state.set_highlighter_factory(highlighter_factory(), cx);
            state.set_searchable(false, cx);
            state.set_auto_close(false, window, cx);
            state.set_active_line_only_when_focused(true, window, cx);
            state.set_wrapping_indent(WrappingIndent::None, window, cx);
            state.set_editor_paddings(Edges { top: S1, bottom: S5, left: Pixels::ZERO, right: Pixels::ZERO });
            state.set_readonly(true, cx);
            state
        });
        let front = source.update(cx, |state, cx| state.create_decorations_collection(Vec::new(), cx));
        let title = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx).submit_on_enter(true).auto_grow(1, TITLE_ROWS).placeholder(TITLE_PLACEHOLDER);
            state.set_readonly(true, cx);
            state.set_editor_paddings(Edges { bottom: HAIRLINE, ..Edges::default() });
            state
        });
        let tags = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(TAGS_PLACEHOLDER);
            state.set_readonly(true, cx);
            state
        });
        let title_events = cx.subscribe_in(&title, window, |this: &mut Self, _, event: &InputEvent, window, cx| {
            if let InputEvent::Change = event {
                this.head_edited(Field::Title, window, cx);
            }
        });
        let tags_events = cx.subscribe_in(&tags, window, |this: &mut Self, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.head_edited(Field::Tags, window, cx),
            InputEvent::Blur => {
                this.flush(cx);
            }
            _ => {}
        });
        let related = cx.new(|_| RelatedPanel::new(library.clone(), theme));
        let related_events = cx.subscribe(&related, |_: &mut Self, _, event: &RelatedEvent, cx| match event {
            RelatedEvent::Open(id) => cx.emit(LiveRequest::Follow(LinkTarget::Href(format!("{NOTE_SCHEME}{id}")))),
        });
        let edits = cx.subscribe(&source, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.edited(cx);
                this.refresh_spelling(cx);
            }
        });
        let observed = cx.observe(&source, |this: &mut Self, _, cx| {
            this.show_spelling(cx);
            cx.notify();
        });
        let marks = source.update(cx, |state, cx| state.create_decorations_collection(Vec::new(), cx));
        let words = words_for(cx);
        let markdown_spelling = words.clone().map(|words| Spelling::new(words, Prose::Markdown, CHECK_BUDGET));
        let text_spelling = words.map(|words| Spelling::new(words, Prose::Text, CHECK_BUDGET));
        if let Some(spelling) = &markdown_spelling {
            let me = cx.weak_entity();
            spelling.on_recheck(move |_, cx| {
                let _ = me.update(cx, |view, cx| view.refresh_spelling(cx));
            });
        }
        if let Some(spelling) = &text_spelling {
            spelling.attach(body.downgrade());
        }
        let view = Self {
            library,
            theme,
            dates: Dates::system(),
            numbers: Numbers::system(),
            note: None,
            body,
            source,
            front,
            shows_source: false,
            rendered: None,
            rendered_list: rendered_list(),
            live_note: None,
            _live_note: None,
            editable: false,
            live: None,
            save: SaveState::Saved,
            error: None,
            dirty: false,
            pending: BTreeMap::new(),
            copied: BTreeMap::new(),
            title,
            tags,
            head_editable: false,
            title_dirty: false,
            tags_dirty: false,
            window_handle: window.window_handle(),
            _title: title_events,
            _tags: tags_events,
            fix_shown: None,
            save_timer: None,
            retry_timer: None,
            counting: None,
            picking: None,
            source_mode: None,
            pictures: Rc::new(Pictures::default()),
            formulas: Rc::new(formulas_for(cx)),
            code: cx.new(|_| CodeBlocks::default()),
            follow: {
                let this = cx.weak_entity();
                Rc::new(move |target, _: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |_, cx| cx.emit(LiveRequest::Follow(target)));
                })
            },
            _live_requests: None,
            _live_caret: None,
            width: window.viewport_size().width,
            markdown_spelling,
            text_spelling,
            spelling: None,
            marks,
            found: Vec::new(),
            marked: Vec::new(),
            learned: 0,
            _edits: edits,
            _source: observed,
            related,
            _related: related_events,
        };
        view.style_editors(cx);
        view
    }

    fn style_editors(&self, cx: &mut Context<Self>) {
        let t = self.theme;
        let style = InputEditorStyle {
            foreground: t.fg.into(),
            muted_foreground: t.fg_3.into(),
            background: t.paper.into(),
            border: t.line.into(),
            selection: selection_color(t).into(),
            caret: t.fg.into(),
            diagnostics: DiagnosticColors { error: t.danger.into(), ..DiagnosticColors::default() },
            ..InputEditorStyle::default()
        };
        self.body.update(cx, |body, _| body.set_editor_style(style.clone()));
        let clear = Color { a: 0.0, ..t.paper };
        let head = InputEditorStyle { background: clear.into(), border: clear.into(), ..style.clone() };
        self.title.update(cx, |title, cx| {
            title.set_editor_style(head.clone());
            cx.notify();
        });
        let tag_style = InputEditorStyle { foreground: t.accent_text.into(), ..head };
        self.tags.update(cx, |field, cx| {
            field.set_editor_style(tag_style);
            cx.notify();
        });
        let source = InputEditorStyle { caret: caret_color(t).into(), highlight_styles: Arc::new(Syntax::of(t)), editor_active_line: Some(t.well.into()), ..style };
        self.source.update(cx, |editor, cx| {
            editor.set_editor_style(source);
            cx.notify();
        });
    }

    pub fn set_width(&mut self, width: Pixels) {
        self.width = width;
    }

    pub fn related(&self) -> &Entity<RelatedPanel> {
        &self.related
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            self.style_editors(cx);
            self.mark_front_matter(cx);
            self.marked.clear();
            self.show_spelling(cx);
            if let Some(live) = &self.live_note {
                live.update(cx, |live, cx| live.set_theme(theme, cx));
            }
            self.related.update(cx, |related, cx| related.set_theme(theme, cx));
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

    pub fn source(&self) -> &Entity<EditorState> {
        &self.source
    }

    pub fn shows_source(&self) -> bool {
        self.shows_source
    }

    pub fn is_editable(&self) -> bool {
        self.editable
    }

    pub fn focus_body(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(live) = &self.live_note {
            let focus = gpui_kit::Focusable::focus_handle(live.read(cx), cx);
            focus.focus(window, cx);
        } else if self.shows_source {
            self.source.update(cx, |source, cx| source.focus(window, cx));
        } else if self.rendered.is_none() && self.note.is_some() {
            self.body.update(cx, |body, cx| body.focus(window, cx));
        }
    }

    pub fn formulas(&self) -> &Rc<Formulas> {
        &self.formulas
    }

    pub fn code_blocks(&self) -> &Entity<CodeBlocks> {
        &self.code
    }

    pub fn has_code_at_caret(&self, cx: &App) -> bool {
        self.live_note.as_ref().is_some_and(|live| live.read(cx).code_at_caret().is_some())
    }

    pub fn copy_code_at_caret(&self, cx: &mut Context<Self>) {
        if let Some(live) = &self.live_note {
            live.update(cx, |live, cx| live.copy_code_at_caret(cx));
        }
    }

    pub fn takes_formats(&self) -> bool {
        self.editable && (self.live_note.is_some() || self.shows_markdown_source())
    }

    pub fn body_is_focused(&self, window: &Window, cx: &App) -> bool {
        match &self.live_note {
            Some(live) => gpui_kit::Focusable::focus_handle(live.read(cx), cx).is_focused(window),
            None => self.shows_source && gpui_kit::Focusable::focus_handle(self.source.read(cx), cx).is_focused(window),
        }
    }

    pub fn format(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        if !self.takes_formats() {
            return;
        }
        if let Some(live) = &self.live_note {
            live.update(cx, |live, cx| live.format(&format, cx));
        } else if !self.edit_source(window, cx, |text, selection| toggle(text, &parse_with_tags(text), selection, &format)) {
            cx.emit(LiveRequest::Notice(NOT_TEXT));
        }
    }

    pub fn selection_place(&self, cx: &App) -> Option<Bounds<Pixels>> {
        match &self.live_note {
            Some(live) => live.read(cx).selection_place(),
            None => {
                let source = self.source.read(cx);
                let at = source.selected_range().start;
                self.shows_source.then(|| source.range_to_bounds(&(at..at))).flatten()
            }
        }
    }

    pub fn rendered(&self) -> Option<&Rc<RenderedNote>> {
        self.rendered.as_ref()
    }

    pub fn shows_rendered(&self) -> bool {
        self.rendered.is_some() || self.live_note.is_some()
    }

    pub fn live_note(&self) -> Option<&Entity<LiveNote>> {
        self.live_note.as_ref()
    }

    pub fn refresh_links(&mut self, cx: &mut Context<Self>) {
        if let Some(live) = &self.live_note {
            live.update(cx, |live, cx| live.refresh_links(cx));
        }
    }

    fn wants_source(&self) -> bool {
        self.source_mode.unwrap_or_else(|| {
            let library = self.library.borrow();
            library.is_writable() && library.store.settings().editor_mode == "source"
        })
    }

    fn renders(&self, note: &Note) -> bool {
        is_markdown_note(note) && !self.wants_source()
    }

    pub fn shows_markdown_source(&self) -> bool {
        self.shows_source && self.note.as_deref().is_some_and(is_markdown_note)
    }

    pub fn switches_view(&self) -> bool {
        self.note.as_deref().is_some_and(is_markdown_note)
    }

    pub fn hint(&self, cx: &App) -> Option<String> {
        let live = self.live_note.as_ref()?;
        live.read(cx).caret_link().map(|_| crate::note_list::key_text(LINK_HINT, crate::band::Os::CURRENT))
    }

    pub fn pictures(&self) -> &Rc<Pictures> {
        &self.pictures
    }

    pub fn selection(&self, cx: &App) -> Range<usize> {
        match &self.live_note {
            Some(live) => {
                let selection = live.read(cx).selection();
                selection.start.min(selection.end)..selection.start.max(selection.end)
            }
            None if self.shows_source => self.source.read(cx).selected_range(),
            None => 0..0,
        }
    }

    pub fn switch_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.note.clone() else { return };
        if is_viewer_only_file(file_ref(&note)) {
            cx.emit(LiveRequest::Notice(VIEWER_ONLY_SWITCH));
            return;
        }
        if !is_markdown_note(&note) {
            cx.emit(LiveRequest::Notice(PLAIN_TEXT_SWITCH));
            return;
        }
        let source = !self.shows_source;
        let selection = self.selection(cx);
        self.flush(cx);
        let writable = self.library.borrow().is_writable();
        let saved = writable && self.library.borrow_mut().store.set_settings(&serde_json::json!({ "editorMode": if source { "source" } else { "rendered" } })).is_ok();
        self.source_mode = (!saved).then_some(source);
        self.note = None;
        self.show(Some(&note.id), window, cx);
        if let Some(live) = &self.live_note {
            live.update(cx, |live, cx| {
                live.set_selection(selection.clone(), cx);
                live.scroll_to_caret();
            });
        } else if self.shows_source {
            self.source.update(cx, |source, cx| source.set_selected_range(selection.clone(), cx));
        }
        self.focus_body(window, cx);
        cx.notify();
    }

    pub fn text_now(&self, cx: &App) -> String {
        match &self.live_note {
            Some(live) => live.read(cx).text().to_owned(),
            None => self.source.read(cx).value().to_string(),
        }
    }

    pub fn spelling(&self) -> Option<Prose> {
        self.spelling
    }

    pub fn save_state(&self) -> SaveState {
        self.save
    }

    pub fn save_error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn front_matter_ranges(&self, cx: &App) -> Vec<Range<usize>> {
        self.front.get_ranges(cx)
    }

    pub fn status(&self) -> Option<Status> {
        let note = self.note.as_ref()?;
        let mut status = status(note, self.library.borrow().store.now(), &self.dates, &self.numbers);
        if let Some((count, characters)) = &self.live {
            status.count.clone_from(count);
            status.characters.clone_from(characters);
        }
        Some(status)
    }

    pub fn position(&self, cx: &App) -> Option<String> {
        if !self.shows_source || self.note.is_none() {
            return None;
        }
        let source = self.source.read(cx);
        let text = source.value();
        let at = position(&text, source.cursor().min(text.len()));
        Some(format!("Ln {}, Col {}", at.line, at.col))
    }

    fn can_edit(&self, note: &Note) -> bool {
        self.library.borrow().is_writable() && !note.is_trashed() && note.lock.is_none()
    }

    pub fn show(&mut self, id: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let note = id.and_then(|id| self.library.borrow().store.get(id).cloned());
        if note.as_ref().map(|n| &n.id) == self.note.as_ref().map(|n| &n.id) {
            return;
        }
        self.flush(cx);
        self.save_timer = None;
        self.dirty = false;
        self.save = SaveState::Saved;
        self.live = None;
        self.counting = None;
        let renders = note.as_deref().is_some_and(|n| self.renders(n));
        self.shows_source = !renders && note.as_deref().is_some_and(uses_source);
        let writable = note.as_deref().is_some_and(|n| self.can_edit(n));
        let live = renders && writable;
        self.editable = (self.shows_source || live) && writable;
        self.live_note = None;
        self._live_note = None;
        self._live_requests = None;
        self._live_caret = None;
        let context = note.as_deref().map(|n| PictureContext::of(&self.library.borrow(), n)).unwrap_or_default();
        self.pictures.reset(context, Some(window), cx);
        self.code.update(cx, |code, _| code.leave_note());
        let draft = note.as_ref().and_then(|n| self.pending.get(&n.id).cloned());
        let pending = draft.as_ref().and_then(|d| d.body.clone());
        let text = pending.clone().unwrap_or_else(|| note.as_ref().map_or_else(String::new, |n| n.body.clone()));
        self.show_head(note.as_deref(), draft.as_ref(), window, cx);
        self.rendered = None;
        if live {
            let id = note.as_ref().map(|n| n.id.clone()).unwrap_or_default();
            let library = self.library.clone();
            let theme = self.theme;
            let pictures = self.pictures.clone();
            let formulas = self.formulas.clone();
            let code = self.code.clone();
            let entity = cx.new(|cx| LiveNote::new(library, id, text.clone(), theme, cx).with_pictures(pictures).with_formulas(formulas).with_code(code));
            self._live_note = Some(cx.subscribe(&entity, |this: &mut Self, _, _: &LiveEdited, cx| this.edited(cx)));
            self._live_requests = Some(cx.subscribe_in(&entity, window, |this: &mut Self, _, request: &LiveRequest, window, cx| match request {
                LiveRequest::Picture(picture) => {
                    this.insert_live_picture(picture.clone(), None, cx);
                }
                LiveRequest::PickPicture => this.pick_picture(cx),
                LiveRequest::AttachFiles => this.attach_files(window, cx),
                other => cx.emit(other.clone()),
            }));
            self._live_caret = Some(cx.observe(&entity, |_: &mut Self, _, cx| cx.notify()));
            self.live_note = Some(entity);
            self.body.update(cx, |body, cx| body.set_value(String::new(), window, cx));
            self.source.update(cx, |source, cx| {
                source.set_readonly(true, cx);
                source.set_value(String::new(), window, cx);
            });
        } else if renders {
            let id = note.as_ref().map(|n| n.id.clone()).unwrap_or_default();
            let library = self.library.clone();
            let rendered = RenderedNote::new(text.clone(), |names| library.borrow().store.resolve_wiki_links(&id, names));
            self.rendered_list.reset(rendered.blocks.len());
            self.rendered = Some(Rc::new(rendered));
            self.body.update(cx, |body, cx| body.set_value(String::new(), window, cx));
            self.source.update(cx, |source, cx| {
                source.set_readonly(true, cx);
                source.set_value(String::new(), window, cx);
            });
        } else if self.shows_source {
            let grammar = note.as_deref().and_then(|n| if is_code_file(n) { grammar_for(n.file_path.as_deref()) } else { grammar_for(None) });
            let editable = self.editable;
            self.source.update(cx, |source, cx| {
                source.set_highlighter(grammar.unwrap_or(""), cx);
                source.set_value(text.clone(), window, cx);
                source.set_readonly(!editable, cx);
            });
            self.body.update(cx, |body, cx| body.set_value(String::new(), window, cx));
        } else {
            self.body.update(cx, |body, cx| body.set_value(text.clone(), window, cx));
            self.source.update(cx, |source, cx| {
                source.set_readonly(true, cx);
                source.set_value(String::new(), window, cx);
            });
        }
        self.spell_check(note.as_deref(), cx);
        let panel = note.as_ref().map(|n| n.id.clone());
        self.related.update(cx, |related, cx| related.show(panel, cx));
        self.note = note;
        self.refresh_spelling(cx);
        if pending.is_some() && self.editable {
            self.recount(&text);
        }
        if draft.is_some() && (self.editable || self.head_editable) {
            self.dirty = true;
            self.save = SaveState::Failed;
        }
        self.mark_front_matter(cx);
        cx.notify();
    }

    fn spell_check(&mut self, note: Option<&Note>, cx: &mut Context<Self>) {
        let prose = note.filter(|n| self.can_edit(n)).and_then(prose_of);
        let markdown = self.markdown_spelling.clone().filter(|_| prose == Some(Prose::Markdown));
        let text = self.text_spelling.clone().filter(|_| prose == Some(Prose::Text));
        self.spelling = if markdown.is_some() || text.is_some() { prose } else { None };
        for (spelling, on) in [(&self.markdown_spelling, markdown.is_some()), (&self.text_spelling, text.is_some())] {
            if let Some(spelling) = spelling {
                spelling.set_active(on);
            }
        }
        self.source.update(cx, |source, cx| source.set_spell_checker(markdown.map(|s| -> Rc<dyn SpellChecker> { s }), cx));
        self.body.update(cx, |body, cx| body.set_spell_checker(text.map(|s| -> Rc<dyn SpellChecker> { s }), cx));
    }

    fn refresh_spelling(&mut self, cx: &mut Context<Self>) {
        self.found = match self.markdown_spelling.as_ref().filter(|_| self.spelling == Some(Prose::Markdown)) {
            Some(spelling) => {
                let text = self.source.read(cx).value();
                let (found, complete) = spelling.find(&text);
                if !complete {
                    spelling.schedule(cx);
                }
                self.learned = spelling.learned();
                found
            }
            None => Vec::new(),
        };
        self.show_spelling(cx);
    }

    fn show_spelling(&mut self, cx: &mut Context<Self>) {
        let learned = self.markdown_spelling.as_ref().map_or(0, |spelling| spelling.learned());
        if learned != self.learned && self.spelling == Some(Prose::Markdown) {
            self.refresh_spelling(cx);
            return;
        }
        let source = self.source.read(cx);
        let cursor = source.cursor();
        let typing = source.selected_range().is_empty();
        let shown: Vec<Range<usize>> = self.found.iter().filter(|r| !(typing && r.end == cursor)).cloned().collect();
        if shown != self.marked {
            let style = misspelled_style(self.theme);
            self.marks.set(shown.iter().map(|r| TextDecoration::new(r.clone(), style)).collect(), cx);
            self.marked = shown;
        }
    }

    pub fn misspelled_ranges(&self, cx: &App) -> Vec<Range<usize>> {
        self.marks.get_ranges(cx)
    }

    fn mark_front_matter(&mut self, cx: &mut Context<Self>) {
        let markdown = self.shows_source && self.note.as_deref().is_some_and(is_markdown_note);
        let decorations = if markdown {
            let text = self.source.read(cx).value();
            let lines = front_matter_lines(&text);
            if lines == 0 { Vec::new() } else { vec![TextDecoration::new(0..line_end(&text, lines), front_matter_style(self.theme))] }
        } else {
            Vec::new()
        };
        self.front.set(decorations, cx);
    }

    fn recount(&mut self, text: &str) {
        if let Some(note) = &self.note {
            let counted = status_of(note, text, 0, &self.dates, &self.numbers);
            self.live = Some((counted.count, counted.characters));
        }
    }

    fn recount_in_background(&mut self, text: String, cx: &mut Context<Self>) {
        let code = self.note.as_deref().is_some_and(is_code_file);
        self.counting = Some(cx.spawn(async move |this, cx| {
            let (n, characters) = cx.background_executor().spawn(async move { (if code { count_lines(&text) } else { count_words(&text) }, js::len16(&text)) }).await;
            let _ = this.update(cx, |this, cx| {
                this.counting = None;
                let (one, many) = if code { ("line", "lines") } else { ("word", "words") };
                this.live = Some((counted(&this.numbers, n, one, many), counted(&this.numbers, characters, "character", "characters")));
                cx.notify();
            });
        }));
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        if !self.editable || self.note.is_none() {
            return;
        }
        let text = self.text_now(cx);
        let saved = !self.dirty && self.note.as_ref().is_some_and(|n| n.body == text);
        if self.live_note.is_some() {
            self.recount_in_background(text, cx);
        } else {
            self.recount(&text);
        }
        self.mark_front_matter(cx);
        if saved {
            cx.notify();
            return;
        }
        self.dirty = true;
        self.save = SaveState::Saving;
        self.save_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_PAUSE).await;
            let _ = this.update(cx, |this, cx| this.save_text(cx));
        }));
        cx.notify();
    }

    pub fn restore_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        if !self.editable || self.note.is_none() {
            return None;
        }
        self.settle_pastes(cx);
        if let Some(live) = self.live_note.clone() {
            live.update(cx, |live, cx| {
                live.commit_open_edit(cx);
                let all = 0..live.text().len();
                live.apply(Edit { range: all, text: text.to_owned(), selection: 0..0 }, true, cx);
            });
        } else if !self.edit_source(window, cx, |now, _| Some(Edit { range: 0..now.len(), text: text.to_owned(), selection: 0..0 })) {
            return None;
        }
        self.dirty = true;
        Some(self.flush(cx))
    }

    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Reloaded {
        self.settle_pastes(cx);
        let Some(shown) = self.note.clone() else { return Reloaded::Same };
        let now = self.library.borrow().store.get(&shown.id).cloned();
        let Some(now) = now else {
            if self.has_unsaved() {
                return Reloaded::Removed(shown.title.clone());
            }
            self.show(None, window, cx);
            return Reloaded::Gone;
        };
        if shown.body == now.body {
            return Reloaded::Same;
        }
        if self.has_unsaved() {
            return Reloaded::Kept(now.title.clone());
        }
        self.reshow(&now, window, cx);
        Reloaded::Shown
    }

    pub fn show_disk_version(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.settle_pastes(cx);
        if self.note.as_ref().is_none_or(|n| n.id != id) || self.dirty {
            return;
        }
        let now = self.library.borrow().store.get(id).cloned();
        if let Some(now) = now {
            self.reshow(&now, window, cx);
        }
    }

    fn reshow(&mut self, now: &Arc<Note>, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.live_note.as_ref().is_some_and(|live| gpui_kit::Focusable::focus_handle(live.read(cx), cx).contains_focused(window, cx));
        let selection = self.selection(cx);
        self.note = None;
        self.show(Some(&now.id), window, cx);
        if let Some(live) = &self.live_note {
            live.update(cx, |live, cx| {
                live.set_selection(selection.clone(), cx);
                live.scroll_to_caret();
            });
        } else if self.shows_source {
            self.source.update(cx, |source, cx| source.set_selected_range(selection.clone(), cx));
        }
        if focused {
            self.focus_body(window, cx);
        }
        cx.notify();
    }

    fn show_head(&mut self, note: Option<&Note>, draft: Option<&Draft>, window: &mut Window, cx: &mut Context<Self>) {
        self.head_editable = note.is_some_and(|n| self.can_edit(n));
        let title = draft.and_then(|d| d.title.clone()).or_else(|| note.map(|n| n.title.clone())).unwrap_or_default();
        let tags = draft.and_then(|d| d.tags.clone()).or_else(|| note.map(|n| n.tags.join(", "))).unwrap_or_default();
        let tags = match draft.and_then(|d| d.body.as_deref()) {
            Some(body)
                if draft.is_some_and(|d| d.tags.is_none())
                    && note.is_some_and(|n| {
                        n.lock.is_none() && file_keeps_tags(n.vault_id.as_deref(), (n.file_kind.as_deref() == Some("text")).then_some(FileKind::Text), n.file_path.as_deref())
                    }) =>
            {
                note_tags(body).join(", ")
            }
            _ => tags,
        };
        self.title_dirty = draft.is_some_and(|d| d.title.is_some());
        self.tags_dirty = draft.is_some_and(|d| d.tags.is_some());
        let editable = self.head_editable;
        self.title.update(cx, |field, cx| {
            field.set_value(title, window, cx);
            field.set_readonly(!editable, cx);
        });
        self.tags.update(cx, |field, cx| {
            field.set_value(tags, window, cx);
            field.set_readonly(!editable, cx);
        });
    }

    fn head_edited(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        if !self.head_editable || self.note.is_none() {
            return;
        }
        let value = match field {
            Field::Title => self.title_now(cx),
            Field::Tags => self.tags_now(cx),
        };
        let flat = one_line(&value);
        if flat != value {
            let end = flat.len();
            let shown = flat.clone();
            match field {
                Field::Title => self.title.update(cx, |input, cx| {
                    input.set_value(shown, window, cx);
                    input.set_selected_range(end..end, cx);
                }),
                Field::Tags => self.tags.update(cx, |input, cx| {
                    input.set_value(shown, window, cx);
                    input.set_selected_range(end..end, cx);
                }),
            }
        }
        match field {
            Field::Title => {
                self.title_dirty = true;
                if let Some(id) = self.note.as_ref().map(|n| n.id.clone()) {
                    cx.emit(TitleTyped { id, title: flat });
                }
            }
            Field::Tags => {
                if !self.tags_into_body(&flat, window, cx) {
                    self.tags_dirty = true;
                }
            }
        }
        self.schedule_save(cx);
    }

    fn keeps_tags_in_body(&self) -> bool {
        self.editable
            && self.note.as_deref().is_some_and(|n| {
                n.lock.is_none() && file_keeps_tags(n.vault_id.as_deref(), (n.file_kind.as_deref() == Some("text")).then_some(FileKind::Text), n.file_path.as_deref())
            })
    }

    fn tags_into_body(&mut self, tags: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.keeps_tags_in_body() {
            return false;
        }
        let now = self.text_now(cx);
        let next = set_note_tags(&now, &parse_tags(tags));
        if next != now {
            self.put_body(&now, &next, window, cx);
        }
        true
    }

    fn put_body(&mut self, now: &str, next: &str, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self.selection(cx);
        let change = edit_between(now, next, &selection);
        if let Some(live) = self.live_note.clone() {
            live.update(cx, |live, cx| {
                live.commit_open_edit(cx);
                live.apply(change, true, cx);
            });
        } else {
            self.edit_source(window, cx, |_, _| Some(change));
        }
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        self.save = SaveState::Saving;
        self.save_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_PAUSE).await;
            let _ = this.update(cx, |this, cx| this.save_text(cx));
        }));
        cx.notify();
    }

    pub fn title_now(&self, cx: &App) -> String {
        self.title.read(cx).value().to_string()
    }

    pub fn tags_now(&self, cx: &App) -> String {
        self.tags.read(cx).value().to_string()
    }

    pub fn title_field(&self) -> &Entity<TextareaState> {
        &self.title
    }

    pub fn tags_field(&self) -> &Entity<InputState> {
        &self.tags
    }

    pub fn shown_title(&self, id: &str, cx: &App) -> Option<String> {
        if let Some(note) = self.note.as_ref().filter(|n| n.id == id) {
            let title = self.title_now(cx);
            if !notes_core::js::trim(&title).is_empty() {
                return Some(derive_title(&title, ""));
            }
            let body = if self.editable { self.text_now(cx) } else { note.body.clone() };
            return Some(derive_title(&title, &body));
        }
        let draft = self.pending.get(id)?;
        let note = self.library.borrow().store.get(id).cloned()?;
        Some(derive_title(draft.title.as_deref().unwrap_or(&note.title), draft.body.as_deref().unwrap_or(&note.body)))
    }

    pub fn focus_title(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.title.update(cx, |field, cx| field.focus(window, cx));
    }

    pub fn focus_tags(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.tags.update(cx, |field, cx| field.focus(window, cx));
    }

    fn draft_now(&self, cx: &App) -> Draft {
        Draft { title: self.title_dirty.then(|| self.title_now(cx)), body: self.editable.then(|| self.text_now(cx)), tags: self.tags_dirty.then(|| self.tags_now(cx)) }
    }

    fn settle_pastes(&mut self, cx: &mut Context<Self>) {
        if self.live_note.clone().is_some_and(|live| live.update(cx, |live, cx| live.settle_pastes(cx))) {
            self.dirty = true;
        }
    }

    pub fn flush(&mut self, cx: &mut Context<Self>) -> bool {
        self.settle_pastes(cx);
        self.save_text(cx)
    }

    fn save_text(&mut self, cx: &mut Context<Self>) -> bool {
        self.save_timer = None;
        if !self.dirty || !(self.editable || self.head_editable) {
            return true;
        }
        let Some(id) = self.note.as_ref().map(|n| n.id.clone()) else { return true };
        let draft = self.draft_now(cx);
        if draft == Draft::default() {
            self.dirty = false;
            self.save = SaveState::Saved;
            return true;
        }
        let saved = self.library.borrow_mut().store.update(&id, draft.patch());
        match saved {
            Ok(updated) => {
                self.dirty = false;
                self.save = SaveState::Saved;
                self.error = None;
                self.pending.remove(&id);
                if let Some(updated) = updated {
                    self.show_saved(&draft, &updated, cx);
                    self.note = Some(updated);
                }
                self.related.update(cx, |related, cx| related.soon(cx));
                cx.emit(NoteSaved { id });
                cx.notify();
                true
            }
            Err(err) if err.code == CONFLICT => {
                let kept = self.keep_conflict(&id, &draft, cx);
                if kept {
                    self.dirty = false;
                    self.title_dirty = false;
                    self.tags_dirty = false;
                    self.save = SaveState::Saved;
                    self.error = None;
                } else {
                    self.save = SaveState::Failed;
                }
                cx.notify();
                kept
            }
            Err(err) => {
                self.save = SaveState::Failed;
                self.error = Some(save_error_text(&err.message));
                self.pending.insert(id, draft);
                if self.retry_timer.is_none() {
                    self.schedule_retry(cx);
                }
                cx.notify();
                false
            }
        }
    }

    fn show_saved(&mut self, draft: &Draft, updated: &Note, cx: &mut Context<Self>) {
        self.title_dirty = false;
        self.tags_dirty = false;
        let shown_tags = parse_tags(&self.tags_now(cx));
        let title = draft.title.as_ref().filter(|sent| **sent != updated.title).map(|_| updated.title.clone());
        let tags = (shown_tags != updated.tags).then(|| updated.tags.join(", "));
        let body = draft.body.clone().filter(|sent| *sent != updated.body).map(|sent| (sent, updated.body.clone()));
        if title.is_some() || tags.is_some() || body.is_some() {
            self.fix_shown = Some(Shown { id: updated.id.clone(), title, tags, body });
            let handle = self.window_handle;
            let me = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = me.update(cx, |this, cx| this.apply_shown(window, cx));
                });
            });
        }
    }

    fn apply_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.fix_shown.take() else { return };
        if self.note.as_ref().is_none_or(|n| n.id != shown.id) {
            return;
        }
        if let Some(saved) = shown.title {
            let end = saved.len();
            self.title.update(cx, |field, cx| {
                field.set_value(saved, window, cx);
                field.set_selected_range(end..end, cx);
            });
        }
        let tags_focused = gpui_kit::Focusable::focus_handle(self.tags.read(cx), cx).is_focused(window);
        if let Some(tags) = shown.tags.filter(|_| !tags_focused) {
            self.tags.update(cx, |field, cx| field.set_value(tags, window, cx));
        }
        if let Some((sent, saved)) = shown.body
            && self.text_now(cx) == sent
        {
            self.put_body(&sent, &saved, window, cx);
        }
    }

    fn keep_conflict(&mut self, id: &str, draft: &Draft, cx: &mut Context<Self>) -> bool {
        let failed = |this: &mut Self, message: &str, cx: &mut Context<Self>| {
            this.error = Some(save_error_text(message));
            this.pending.insert(id.to_owned(), draft.clone());
            if this.retry_timer.is_none() {
                this.schedule_retry(cx);
            }
            false
        };
        let stored = self.library.borrow().store.get(id).map(|n| n.body.clone());
        let Some(text) = draft.body.clone().or(stored) else { return failed(self, NOTE_GONE_FOR_COPY, cx) };
        let title = self.library.borrow().store.get(id).map(|n| Store::conflict_source_title(n));
        let Some(title) = title else { return failed(self, NOTE_GONE_FOR_COPY, cx) };
        let made: Option<(String, Draft)> = self.copied.get(id).filter(|(copy, _)| self.library.borrow().store.get(copy).is_some_and(|n| !n.is_trashed())).cloned();
        let kept = match made {
            Some((copy, saved)) if saved == *draft => Ok(Some(copy)),
            Some((copy, saved)) => {
                let mut library = self.library.borrow_mut();
                let store = &mut library.store;
                let source = store.get(id).cloned();
                let renamed = draft.title.as_deref().filter(|typed| saved.title.as_deref() != Some(*typed)).zip(source).map(|(typed, source)| {
                    let typed_note = Note { title: typed.to_owned(), body: text.clone(), ..(*source).clone() };
                    store.conflict_title(&Store::conflict_source_title(&typed_note))
                });
                let patch = NotePatch { title: renamed, body: Some(text.clone()), tags: draft.tags.as_deref().map(Tags::from), ..NotePatch::default() };
                let updated = store.update(&copy, patch);
                updated.map(|n| n.map(|_| copy))
            }
            None => {
                let made = self.library.borrow_mut().store.keep_typed_conflict_copy(id, &text, draft.title.as_deref(), draft.tags.as_deref());
                made.map(|n| n.map(|copy| copy.id.clone()))
            }
        };
        let copy_id = match kept {
            Ok(Some(copy)) => copy,
            Ok(None) => return failed(self, NOTE_GONE_FOR_COPY, cx),
            Err(err) => return failed(self, &err.message, cx),
        };
        self.copied.insert(id.to_owned(), (copy_id.clone(), draft.clone()));
        let reread = self.library.borrow_mut().store.refresh_file_note(id);
        if let Err(err) = reread {
            return failed(self, &err.message, cx);
        }
        self.copied.remove(id);
        self.pending.remove(id);
        let copy_title = self.library.borrow().store.get(&copy_id).map(|n| derive_title(&n.title, &n.body)).unwrap_or_default();
        let shown = self.note.as_ref().is_some_and(|n| n.id == id);
        cx.emit(NoteSaved { id: id.to_owned() });
        cx.emit(ConflictKept { id: id.to_owned(), copy_id, message: conflict_message(&title, &copy_title), shown });
        true
    }

    fn schedule_retry(&mut self, cx: &mut Context<Self>) {
        self.retry_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_RETRY).await;
            let _ = this.update(cx, |this, cx| this.retry(cx));
        }));
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        self.retry_timer = None;
        let failed = !self.flush_all(cx);
        if failed && self.retry_timer.is_none() {
            self.schedule_retry(cx);
        }
        cx.notify();
    }

    pub fn flush_all(&mut self, cx: &mut Context<Self>) -> bool {
        let current = self.note.as_ref().map(|n| n.id.clone());
        let mut failed = false;
        self.settle_pastes(cx);
        if self.dirty {
            failed |= !self.save_text(cx);
        }
        let others: Vec<(String, Draft)> = self.pending.iter().filter(|(id, _)| Some(*id) != current.as_ref()).map(|(id, draft)| (id.clone(), draft.clone())).collect();
        for (id, draft) in others {
            let saved = self.library.borrow_mut().store.update(&id, draft.patch());
            match saved {
                Ok(_) => {
                    self.pending.remove(&id);
                    cx.emit(NoteSaved { id });
                }
                Err(err) if err.code == CONFLICT => failed |= !self.keep_conflict(&id, &draft, cx),
                Err(err) => {
                    failed = true;
                    self.error = Some(save_error_text(&err.message));
                }
            }
        }
        !failed
    }

    pub fn forget(&mut self, gone: &HashSet<String>, cx: &mut Context<Self>) {
        self.pending.retain(|id, _| !gone.contains(id));
        if self.note.as_ref().is_some_and(|n| gone.contains(&n.id)) {
            self.dirty = false;
            self.save = SaveState::Saved;
            self.save_timer = None;
        }
        if !self.has_unsaved() {
            self.error = None;
            self.retry_timer = None;
        }
        cx.notify();
    }

    pub fn unsaved(&self, id: &str, cx: &App) -> Option<Draft> {
        if self.dirty && self.note.as_ref().is_some_and(|n| n.id == id) { Some(self.draft_now(cx)) } else { self.pending.get(id).cloned() }
    }

    pub fn has_unsaved(&self) -> bool {
        self.dirty || !self.pending.is_empty()
    }

    pub fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        if let Some(live) = &self.live_note {
            live.update(cx, |live, cx| live.scroll_to_end(cx));
        } else if self.rendered.is_some() {
            self.rendered_list.scroll_to_end();
            cx.notify();
        } else if self.shows_source {
            self.source.update(cx, |source, cx| source.set_scroll_y_f64(f64::from(f32::MIN), cx));
        } else {
            self.body.update(cx, |body, cx| body.set_scroll_y_f64(f64::from(f32::MIN), cx));
        }
    }

    fn edit_source(&mut self, window: &mut Window, cx: &mut Context<Self>, edit: impl FnOnce(&str, &Range<usize>) -> Option<Edit>) -> bool {
        if !self.editable || !self.shows_source {
            return false;
        }
        let (text, selection) = {
            let source = self.source.read(cx);
            (source.value(), source.selected_range())
        };
        let Some(edit) = edit(&text, &selection) else { return false };
        self.source.update(cx, |source, cx| {
            source.set_selected_range(edit.range.clone(), cx);
            source.replace(edit.text, window, cx);
            source.set_selected_range(edit.selection, cx);
        });
        true
    }

    fn picture_edit(&mut self, picture: PictureSource, text: &str, at: Range<usize>, cx: &mut Context<Self>) -> Option<Edit> {
        if !self.editable {
            return None;
        }
        let id = self.note.as_ref()?.id.clone();
        let inserted = self.library.borrow_mut().store.insert_picture(&id, picture, text, at);
        match inserted {
            Ok(Some(inserted)) => {
                self.save_timer = None;
                self.dirty = false;
                self.save = SaveState::Saved;
                self.error = None;
                self.pending.remove(&id);
                self.note = Some(inserted.note);
                if inserted.not_backed_up {
                    cx.emit(LiveRequest::Notice(NOT_BACKED_UP));
                }
                self.related.update(cx, |related, cx| related.soon(cx));
                cx.emit(NoteSaved { id });
                Some(inserted.edit)
            }
            Ok(None) => None,
            Err(err) => {
                cx.emit(LiveRequest::Toast(picture_error_text(&err)));
                cx.notify();
                None
            }
        }
    }

    pub fn insert_live_picture(&mut self, picture: PictureSource, at: Option<usize>, cx: &mut Context<Self>) -> bool {
        let Some(live) = self.live_note.clone() else { return false };
        let (text, selection) = live.update(cx, |live, cx| {
            live.commit_open_edit(cx);
            (live.text().to_owned(), live.selection())
        });
        let at = at.map_or_else(|| selection.start.min(selection.end)..selection.start.max(selection.end), |at| at..at);
        let Some(edit) = self.picture_edit(picture, &text, at, cx) else { return false };
        live.update(cx, |live, cx| live.apply(edit, true, cx));
        cx.notify();
        true
    }

    pub fn insert_picture(&mut self, picture: PictureSource, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.live_note.is_some() {
            return self.insert_live_picture(picture, at, cx);
        }
        if !self.editable || !self.shows_markdown_source() {
            return false;
        }
        let (text, selection) = {
            let source = self.source.read(cx);
            (source.value(), source.selected_range())
        };
        let Some(edit) = self.picture_edit(picture, &text, selection, cx) else { return false };
        self.edit_source(window, cx, |_, _| Some(edit))
    }

    pub fn pick_picture(&mut self, cx: &mut Context<Self>) {
        let Some(asked_for) = self.note.as_ref().map(|n| n.id.clone()) else { return };
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        self.picking = Some(cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.picking = None;
                if this.note.as_ref().is_some_and(|n| n.id == asked_for)
                    && let Some(path) = paths.into_iter().next()
                {
                    this.insert_live_picture(PictureSource::File(path), None, cx);
                }
            });
        }));
    }

    fn paste_picture(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable || !self.shows_markdown_source() {
            return;
        }
        let Some(picture) = cx.read_from_clipboard().as_ref().and_then(clipboard_picture) else { return };
        self.insert_picture(picture, None, window, cx);
        cx.stop_propagation();
    }

    fn paste_text(&mut self, _: &PasteText, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.edit_source(window, cx, |_, selection| Some(live_edit::replace(selection, &text)));
        }
    }

    fn takes_dropped_files(&self) -> bool {
        self.editable && (self.live_note.is_some() || self.shows_markdown_source())
    }

    fn drop_files(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        if !self.takes_dropped_files() {
            return;
        }
        if let Some(live) = &self.live_note
            && let Some(at) = live.read(cx).index_at(window.mouse_position())
        {
            live.update(cx, |live, cx| live.set_selection(at..at, cx));
        }
        let (pictures, files): (Vec<PathBuf>, Vec<PathBuf>) = paths.paths().iter().cloned().partition(|p| is_picture_file(p));
        let mut refused = false;
        for path in pictures {
            if !self.insert_picture(PictureSource::File(path), None, window, cx) {
                refused = true;
                break;
            }
        }
        if let Some(id) = self.note.as_ref().map(|n| n.id.clone()).filter(|_| !files.is_empty()) {
            self.attach(id, files, refused, window, cx);
        }
    }

    pub fn attach_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asked_for) = self.note.as_ref().filter(|_| self.editable).map(|n| n.id.clone()) else {
            cx.emit(LiveRequest::Toast(CANNOT_ATTACH_HERE.to_owned()));
            return;
        };
        self.flush(cx);
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            let _ = this.update_in(cx, |this, window, cx| this.attach(asked_for, paths, false, window, cx));
        })
        .detach();
    }

    fn attach(&mut self, id: String, files: Vec<PathBuf>, quiet: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.library.borrow().is_writable() {
            return;
        }
        let spot = self.note.as_ref().is_some_and(|n| n.id == id).then(|| (self.text_now(cx), self.selection(cx).end));
        let attachments = self.library.borrow().store.attachments();
        let copied = cx.background_spawn(async move {
            let mut attached = Vec::new();
            let mut failed = Vec::new();
            for file in files {
                match attachments.attach(&file) {
                    Ok(done) => attached.push(done),
                    Err(err) => failed.push(format!("Could not attach {}: {err}", file.file_name().unwrap_or(file.as_os_str()).to_string_lossy())),
                }
            }
            (attached, failed)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (attached, failed) = copied.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let done = this.link_attached(&id, &attached, spot, quiet, window, cx);
                if let Some(message) = done.into_iter().chain(failed).reduce(|said, next| format!("{}. {next}", said.trim_end_matches('.'))) {
                    cx.emit(LiveRequest::Toast(message));
                }
            });
        })
        .detach();
    }

    fn link_attached(&mut self, id: &str, attached: &[Attached], spot: Option<(String, usize)>, quiet: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        if attached.is_empty() {
            return None;
        }
        if self.note.as_ref().is_some_and(|n| n.id == id) {
            let linked = self.insert_attached(attached, spot, window, cx);
            return if linked { (!quiet).then(|| attached_message(attached)) } else { Some(KEPT_WITHOUT_LINK.to_owned()) };
        }
        Some(match self.append_attached(id, attached, cx) {
            Ok(Some(title)) => attached_later_message(&title),
            Ok(None) => KEPT_WITHOUT_LINK.to_owned(),
            Err(err) => save_error_text(&err.message),
        })
    }

    fn insert_attached(&mut self, attached: &[Attached], spot: Option<(String, usize)>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.editable {
            return false;
        }
        let markdown = self.note.as_deref().is_some_and(is_markdown_note);
        let edit = |text: &str, selection: &Range<usize>| {
            let selection = selection.start.min(selection.end)..selection.start.max(selection.end);
            let at = spot.as_ref().and_then(|(before, at)| map_through(before, text, *at)).unwrap_or(selection.end);
            let edit = if markdown { place_links(text, at, attached) } else { insert_links(text, at, attached) };
            let moved_on = selection.end != at;
            let selection = if moved_on { shift_range(&selection, &edit.range, edit.text.len()) } else { edit.selection.clone() };
            Edit { selection, ..edit }
        };
        let Some(live) = self.live_note.clone() else {
            return self.edit_source(window, cx, |text, selection| Some(edit(text, selection)));
        };
        live.update(cx, |live, cx| {
            live.commit_open_edit(cx);
            let edit = edit(live.text(), &live.selection());
            live.apply_apart(edit, cx);
        });
        true
    }

    fn append_attached(&mut self, id: &str, attached: &[Attached], cx: &mut Context<Self>) -> Result<Option<String>, StoreError> {
        let Some(note) = self.library.borrow().store.get(id).filter(|n| self.can_edit(n)).cloned() else { return Ok(None) };
        let mut draft = self.pending.get(id).cloned().unwrap_or_default();
        let title = derive_title(draft.title.as_deref().unwrap_or(&note.title), draft.body.as_deref().unwrap_or(&note.body));
        let body = draft.body.take().unwrap_or_else(|| {
            let mut library = self.library.borrow_mut();
            let reread = library.store.refresh_file_note(id).is_ok();
            library.store.get(id).filter(|_| reread).map_or_else(|| note.body.clone(), |n| n.body.clone())
        });
        draft.body = Some(append_links(&body, attached));
        let saved = self.library.borrow_mut().store.update(id, draft.patch());
        match saved {
            Ok(_) => {
                self.pending.remove(id);
                cx.emit(NoteSaved { id: id.to_owned() });
                Ok(Some(title))
            }
            Err(err) => {
                self.pending.insert(id.to_owned(), draft);
                if self.retry_timer.is_none() {
                    self.schedule_retry(cx);
                }
                Err(err)
            }
        }
    }

    fn wrap(&mut self, before: &'static str, after: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let wraps = self.note.as_deref().is_some_and(wraps_selection);
        if !wraps || !self.edit_source(window, cx, |text, selection| Some(source_edit::wrap_selection(text, selection, before, after))) {
            cx.propagate();
        }
    }

    fn bold(&mut self, _: &Bold, window: &mut Window, cx: &mut Context<Self>) {
        self.wrap("**", "**", window, cx);
    }

    fn italic(&mut self, _: &Italic, window: &mut Window, cx: &mut Context<Self>) {
        self.wrap("_", "_", window, cx);
    }

    fn link(&mut self, _: &Link, window: &mut Window, cx: &mut Context<Self>) {
        self.wrap("[", "](url)", window, cx);
    }

    fn indent(&mut self, _: &Indent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.edit_source(window, cx, |_, selection| Some(source_edit::indent(selection))) {
            cx.propagate();
        }
    }

    fn outdent(&mut self, _: &Outdent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.edit_source(window, cx, source_edit::outdent) {
            cx.propagate();
        }
    }

    fn continue_list(&mut self, _: &ContinueList, window: &mut Window, cx: &mut Context<Self>) {
        let markdown = self.note.as_deref().is_some_and(is_markdown_note);
        if !markdown || !self.edit_source(window, cx, source_edit::continue_list) {
            cx.propagate();
        }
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

    fn header(&self, note: &Note, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let crumb = crumb(&self.library.borrow(), note);
        let icon = if crumb.book { "icons/book.svg" } else { "icons/folder.svg" };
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
                        .child(div().debug_selector(|| "note-crumb-text".into()).min_w_0().truncate().child(crumb.path)),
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
                    .text_color(t.fg)
                    .mb(-HAIRLINE)
                    .capture_action(cx.listener(|this, _: &Enter, window, cx| this.head_enter(Field::Title, window, cx)))
                    .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| this.title_key(event, window, cx)))
                    .child(Textarea::new(&self.title)),
            )
            .child(
                div()
                    .id("note-tags")
                    .debug_selector(|| "note-tags".into())
                    .flex()
                    .items_center()
                    .h(CONTROL_H)
                    .mb(S3)
                    .text_size(T_SM)
                    .text_color(t.accent_text)
                    .capture_action(cx.listener(|this, _: &Enter, window, cx| this.head_enter(Field::Tags, window, cx)))
                    .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| this.tags_key(event, window, cx)))
                    .child(div().flex_1().min_w_0().child(Input::new(&self.tags))),
            )
            .into_any_element()
    }

    fn title_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.title.read(cx).is_composing() {
            return;
        }
        if event.keystroke.key == "tab" {
            cx.stop_propagation();
            if !event.keystroke.modifiers.shift {
                self.focus_tags(window, cx);
            }
        }
    }

    fn tags_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.tags.read(cx).is_composing() {
            return;
        }
        if event.keystroke.key == "tab" {
            cx.stop_propagation();
            self.flush(cx);
            if event.keystroke.modifiers.shift {
                self.focus_title(window, cx);
            } else {
                self.focus_body(window, cx);
            }
        }
    }

    fn head_enter(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        let composing = match field {
            Field::Title => self.title.read(cx).is_composing(),
            Field::Tags => self.tags.read(cx).is_composing(),
        };
        if composing {
            return;
        }
        cx.stop_propagation();
        if field == Field::Tags {
            self.flush(cx);
        }
        self.focus_body(window, cx);
    }

    fn status_line(&self, narrow: bool, cx: &App) -> AnyElement {
        let t = self.theme;
        let status = self.status();
        let at = self.position(cx);
        let saved = match self.save {
            SaveState::Saved => t.ok,
            SaveState::Saving => t.fg_2,
            SaveState::Failed => t.fg_3,
        };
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
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when_some(self.error.clone(), |gap, error| gap.debug_selector(|| "status-error".into()).text_color(t.danger).child(error))
                            .when(self.error.is_none(), |gap| {
                                gap.when_some(self.hint(cx), |gap, hint| gap.flex().justify_end().child(div().debug_selector(|| "status-hint".into()).child(hint)))
                            }),
                    )
                    .when_some(at, |line, at| line.child(div().debug_selector(|| "status-position".into()).child(at)))
                    .child(div().debug_selector(|| "status-saved".into()).text_color(saved).child(self.save.label()))
            })
            .into_any_element()
    }

    fn body_element(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        if let Some(live) = self.live_note.clone() {
            return div().size_full().child(live).into_any_element();
        }
        if let Some(rendered) = self.rendered.clone() {
            self.code.update(cx, |code, _| code.begin_frame());
            return rendered_view(rendered, self.rendered_list.clone(), t, Some(self.pictures.clone()), Some(self.formulas.clone()), Some(self.follow.clone()), self.code.clone());
        }
        if self.shows_source {
            return div()
                .key_context(SOURCE_CONTEXT)
                .size_full()
                .font_family(FONT_MONO)
                .font_features(source_features())
                .text_size(SOURCE_FONT)
                .line_height(relative(BODY_LINE_HEIGHT))
                .text_color(t.fg)
                .on_action(cx.listener(Self::bold))
                .on_action(cx.listener(Self::italic))
                .on_action(cx.listener(Self::link))
                .on_action(cx.listener(Self::indent))
                .on_action(cx.listener(Self::outdent))
                .on_action(cx.listener(Self::continue_list))
                .on_action(cx.listener(Self::paste_text))
                .capture_action(cx.listener(Self::paste_picture))
                .child(Editor::new(&self.source).with_line_number_renderer(Gutter::of(t)))
                .into_any_element();
        }
        div().size_full().font_family(FONT_SANS).text_size(EDITOR_FONT).line_height(relative(BODY_LINE_HEIGHT)).text_color(t.fg).child(Textarea::new(&self.body)).into_any_element()
    }

    fn open_note(&self, note: &Note, width: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let (editor_width, align) = {
            let library = self.library.borrow();
            let settings = library.settings();
            (settings.editor_width, settings.editor_align.clone())
        };
        let narrow = width < NARROW_EDITOR;
        let container = (width - SCROLL_GUTTER).max(Pixels::ZERO);
        let pad = if narrow { S4 } else { column_padding(container) };
        let max_width = if editor_width > 0 { px(editor_width as f32) } else { container };
        let takes_files = self.takes_dropped_files();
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
                            .child(self.header(note, narrow, cx))
                            .child(
                                div()
                                    .debug_selector(|| "note-body".into())
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .can_drop(move |value, _, _| takes_files && value.is::<ExternalPaths>())
                                    .on_drop(cx.listener(Self::drop_files))
                                    .child(self.body_element(cx)),
                            )
                            .child(self.related.clone()),
                    )
                    .when(align != "right", |row| row.child(div().flex_1())),
            )
            .child(self.status_line(narrow, cx))
            .into_any_element()
    }
}

impl Render for NoteView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let body = match self.note.clone() {
            Some(note) => self.open_note(&note, self.width, cx),
            None => self.empty(),
        };
        div().debug_selector(|| "editor-pane".into()).size_full().flex().flex_col().bg(t.paper).text_color(t.fg).child(body)
    }
}
