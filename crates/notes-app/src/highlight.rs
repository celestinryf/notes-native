use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Once;
use std::time::Duration;

use gpui_kit::base::input::{EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, InputHighlighterFactory, Rope};
use gpui_kit::component::highlighter::{LanguageRegistry, SyntaxHighlighter};
use gpui_kit::{Context, FontStyle, FontWeight, HighlightStyle, Hsla, SharedString, StrikethroughStyle, Task, Window};
use notes_core::files::ext_of;

use crate::theme::{HAIRLINE, Theme};

pub const FIRST_PARSE_BUDGET: Duration = Duration::from_millis(16);
pub const EDIT_PARSE_BUDGET: Duration = Duration::from_millis(2);
pub const PARSE_PAUSE: Duration = Duration::from_millis(150);
pub const HEADING_WEIGHT: FontWeight = FontWeight::SEMIBOLD;
pub const STRONG_WEIGHT: FontWeight = FontWeight::BOLD;

pub const GRAMMARS: [(&str, &str); 21] = [
    ("Markdown", "markdown"),
    ("JavaScript", "javascript"),
    ("TypeScript", "typescript"),
    ("JSON", "json"),
    ("Python", "python"),
    ("YAML", "yaml"),
    ("TOML", "toml"),
    ("Shell", "bash"),
    ("CSS", "css"),
    ("HTML", "html"),
    ("SQL", "sql"),
    ("Lua", "lua"),
    ("Ruby", "ruby"),
    ("Go", "go"),
    ("Rust", "rust"),
    ("C", "c"),
    ("C++", "cpp"),
    ("Java", "java"),
    ("C#", "csharp"),
    ("Kotlin", "kotlin"),
    ("Swift", "swift"),
];

const MARKDOWN_EXTRA: &str = r#"
(block_quote) @quote
(task_list_marker_checked) @task.checked
(info_string) @label
"#;

const MARKDOWN_INLINE_EXTRA: &str = r#"
(strikethrough) @strikethrough
"#;

const MARKDOWN_INJECTIONS: &str = r#"
((html_block) @injection.content (#set! injection.language "html"))

((minus_metadata) @injection.content (#set! injection.language "yaml"))

((plus_metadata) @injection.content (#set! injection.language "toml"))

((inline) @injection.content
  (#set! injection.language "markdown_inline")
  (#set! injection.combined))
"#;

pub fn grammar_for(path: Option<&str>) -> Option<&'static str> {
    let Some(path) = path else { return Some("markdown") };
    let ext = ext_of(path).to_lowercase();
    if ext == "tsx" {
        return Some("tsx");
    }
    let name = crate::editor::language_for(&ext).name;
    GRAMMARS.iter().find(|(language, _)| *language == name).map(|(_, grammar)| *grammar)
}

const SHORT_NAMES: [(&str, &str); 6] = [("golang", "go"), ("python3", "python"), ("node", "javascript"), ("json5", "json"), ("cxx", "cpp"), ("kts", "kotlin")];

pub fn grammar_for_fence(info: &str) -> Option<&'static str> {
    let word = info.trim_start().split(|c: char| c.is_whitespace() || c == ',' || c == '{').next()?.to_lowercase();
    if word.is_empty() {
        return None;
    }
    let named = GRAMMARS.iter().find(|(language, grammar)| *grammar == word || language.to_lowercase() == word).map(|(_, grammar)| *grammar);
    let short = || SHORT_NAMES.iter().find(|(short, _)| *short == word).map(|(_, grammar)| *grammar);
    named.or_else(short).or_else(|| grammar_for(Some(&format!("code.{word}"))))
}

pub fn unhighlighted_languages() -> Vec<&'static str> {
    crate::editor::language_names().into_iter().filter(|name| *name != "Plain text" && !GRAMMARS.iter().any(|(language, _)| language == name)).collect()
}

pub fn load_grammars() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let registry = LanguageRegistry::singleton();
        if let Some(mut markdown) = registry.language("markdown") {
            markdown.highlights = format!("{}\n{MARKDOWN_EXTRA}", markdown.highlights).into();
            markdown.injections = MARKDOWN_INJECTIONS.into();
            registry.register("markdown", &markdown);
        }
        if let Some(mut inline) = registry.language("markdown_inline") {
            inline.highlights = format!("{}\n{MARKDOWN_INLINE_EXTRA}", inline.highlights).into();
            registry.register("markdown_inline", &inline);
        }
    });
}

pub fn highlighter_factory() -> InputHighlighterFactory {
    load_grammars();
    Rc::new(|language| LanguageRegistry::singleton().language(language).map(|_| Box::new(NoteHighlighter::new(language)) as Box<dyn InputHighlighter>))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Keyword,
    String,
    Atom,
    Comment,
    Quote,
    Punct,
    Heading,
    Strong,
    Emphasis,
    Strike,
}

const LOOKS: [(&str, Look); 39] = [
    ("emphasis.strong", Look::Strong),
    ("text.strong", Look::Strong),
    ("emphasis", Look::Emphasis),
    ("text.emphasis", Look::Emphasis),
    ("strikethrough", Look::Strike),
    ("title", Look::Heading),
    ("text.title", Look::Heading),
    ("markup.heading", Look::Heading),
    ("quote", Look::Quote),
    ("comment", Look::Comment),
    ("tag.attribute", Look::Atom),
    ("tag", Look::Keyword),
    ("keyword", Look::Keyword),
    ("include", Look::Keyword),
    ("conditional", Look::Keyword),
    ("repeat", Look::Keyword),
    ("exception", Look::Keyword),
    ("storageclass", Look::Keyword),
    ("preproc", Look::Keyword),
    ("string", Look::String),
    ("character", Look::String),
    ("text.uri", Look::String),
    ("link_uri", Look::String),
    ("link_text", Look::String),
    ("text.reference", Look::String),
    ("task.checked", Look::String),
    ("number", Look::Atom),
    ("float", Look::Atom),
    ("boolean", Look::Atom),
    ("constant.builtin", Look::Atom),
    ("type", Look::Atom),
    ("constructor", Look::Atom),
    ("attribute", Look::Atom),
    ("property", Look::Atom),
    ("label", Look::Atom),
    ("text.literal", Look::Atom),
    ("text.code", Look::Atom),
    ("punctuation", Look::Punct),
    ("operator", Look::Punct),
];

pub fn look_of(name: &str) -> Option<Look> {
    LOOKS.iter().find(|(prefix, _)| name == *prefix || name.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('.'))).map(|(_, look)| *look)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Syntax {
    pub keyword: Hsla,
    pub string: Hsla,
    pub atom: Hsla,
    pub comment: Hsla,
    pub punct: Hsla,
}

impl Syntax {
    pub fn of(t: &Theme) -> Self {
        Self { keyword: t.syn_keyword.into(), string: t.syn_string.into(), atom: t.syn_atom.into(), comment: t.syn_comment.into(), punct: t.syn_punct.into() }
    }

    pub fn look(&self, look: Look) -> HighlightStyle {
        let color = |color: Hsla| HighlightStyle { color: Some(color), ..HighlightStyle::default() };
        match look {
            Look::Keyword => color(self.keyword),
            Look::String => color(self.string),
            Look::Atom => color(self.atom),
            Look::Comment => HighlightStyle { font_style: Some(FontStyle::Italic), ..color(self.comment) },
            Look::Quote => color(self.comment),
            Look::Punct => color(self.punct),
            Look::Heading => HighlightStyle { font_weight: Some(HEADING_WEIGHT), ..HighlightStyle::default() },
            Look::Strong => HighlightStyle { font_weight: Some(STRONG_WEIGHT), ..HighlightStyle::default() },
            Look::Emphasis => HighlightStyle { font_style: Some(FontStyle::Italic), ..HighlightStyle::default() },
            Look::Strike => HighlightStyle { strikethrough: Some(StrikethroughStyle { thickness: HAIRLINE, color: None }), ..HighlightStyle::default() },
        }
    }
}

impl HighlightStyleResolver for Syntax {
    fn style(&self, name: &str) -> Option<HighlightStyle> {
        look_of(name).map(|look| self.look(look))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tint {
    pub color: Option<Look>,
    pub weight: Option<Look>,
    pub italic: bool,
    pub strike: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tinted {
    pub range: Range<usize>,
    pub tint: Tint,
}

const INKS: [Look; 5] = [Look::Keyword, Look::String, Look::Atom, Look::Comment, Look::Punct];

fn stand_in(ink: Look) -> Hsla {
    Hsla { h: INKS.iter().position(|i| *i == ink).unwrap_or(INKS.len()) as f32 / (INKS.len() + 1) as f32, s: 1.0, l: 0.5, a: 1.0 }
}

impl Tint {
    fn stand_ins() -> Syntax {
        Syntax { keyword: stand_in(Look::Keyword), string: stand_in(Look::String), atom: stand_in(Look::Atom), comment: stand_in(Look::Comment), punct: stand_in(Look::Punct) }
    }

    fn of(style: &HighlightStyle) -> Self {
        Self {
            color: style.color.and_then(|color| INKS.into_iter().find(|ink| stand_in(*ink) == color)),
            weight: style.font_weight.map(|weight| if weight == STRONG_WEIGHT { Look::Strong } else { Look::Heading }),
            italic: style.font_style == Some(FontStyle::Italic),
            strike: style.strikethrough.is_some(),
        }
    }
}

pub const TINT_STEP: usize = 2 * 1024;

fn settled_styles(highlighter: &SyntaxHighlighter, range: &Range<usize>, inks: &Syntax) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut styles = highlighter.styles(range, inks);
    loop {
        let again = highlighter.styles(range, inks);
        if again == styles {
            return styles;
        }
        styles = again;
    }
}

pub fn tints_of(highlighter: &SyntaxHighlighter, code: &str) -> Vec<Tinted> {
    let inks = Tint::stand_ins();
    let mut out: Vec<Tinted> = Vec::new();
    let mut start = 0;
    while start < code.len() {
        let end = code.floor_char_boundary(start + TINT_STEP);
        for (range, style) in settled_styles(highlighter, &(start..end), &inks) {
            let tint = Tint::of(&style);
            if tint == Tint::default() || range.is_empty() {
                continue;
            }
            match out.last_mut() {
                Some(last) if range.start == start && last.range.end == start && last.tint == tint => last.range.end = range.end,
                _ => out.push(Tinted { range, tint }),
            }
        }
        start = end;
    }
    out
}

impl Syntax {
    pub fn tint(&self, tint: Tint) -> HighlightStyle {
        HighlightStyle {
            color: tint.color.and_then(|ink| self.look(ink).color),
            font_weight: tint.weight.and_then(|weight| self.look(weight).font_weight),
            font_style: tint.italic.then_some(FontStyle::Italic),
            strikethrough: if tint.strike { self.look(Look::Strike).strikethrough } else { None },
            ..HighlightStyle::default()
        }
    }
}

pub struct NoteHighlighter {
    language: SharedString,
    inner: Rc<RefCell<SyntaxHighlighter>>,
    revision: Rc<Cell<u64>>,
    parsed: bool,
    background: Option<Task<()>>,
}

impl NoteHighlighter {
    pub fn new(language: &str) -> Self {
        Self {
            language: language.to_owned().into(),
            inner: Rc::new(RefCell::new(SyntaxHighlighter::new(language))),
            revision: Rc::new(Cell::new(0)),
            parsed: false,
            background: None,
        }
    }

    fn budget(&self) -> Duration {
        if self.parsed { EDIT_PARSE_BUDGET } else { FIRST_PARSE_BUDGET }
    }

    fn settle(&mut self, done: bool, text: &Rope, window: &mut Window, cx: &mut Context<EditorState>) {
        let revision = self.revision.get() + 1;
        self.revision.set(revision);
        if done {
            self.parsed = true;
            self.background = None;
            return;
        }
        let language = self.language.clone();
        let text = text.clone();
        let inner = Rc::clone(&self.inner);
        let current = Rc::clone(&self.revision);
        let pause = self.parsed;
        self.background = Some(cx.spawn_in(window, async move |state, cx| {
            if pause {
                cx.background_executor().timer(PARSE_PAUSE).await;
            }
            let parsed = cx
                .background_executor()
                .spawn(async move {
                    let mut parsed = SyntaxHighlighter::new(&language);
                    parsed.update(None, &text, None);
                    parsed
                })
                .await;
            if current.get() == revision {
                *inner.borrow_mut() = parsed;
                let _ = state.update(cx, |_, cx| cx.notify());
            }
        }));
    }
}

fn tree_point(point: gpui_kit::base::input::Point) -> tree_sitter::Point {
    tree_sitter::Point::new(point.row, point.column)
}

fn tree_edit(edit: InputEdit) -> tree_sitter::InputEdit {
    tree_sitter::InputEdit {
        start_byte: edit.start_byte,
        old_end_byte: edit.old_end_byte,
        new_end_byte: edit.new_end_byte,
        start_position: tree_point(edit.start_position),
        old_end_position: tree_point(edit.old_end_position),
        new_end_position: tree_point(edit.new_end_position),
    }
}

impl InputHighlighter for NoteHighlighter {
    fn language(&self) -> SharedString {
        self.language.clone()
    }

    fn update(&mut self, edit: Option<InputEdit>, text: &Rope, _: bool, window: &mut Window, cx: &mut Context<EditorState>) {
        let budget = self.budget();
        let done = self.inner.borrow_mut().update(edit.map(tree_edit), text, Some(budget));
        self.settle(done, text, window, cx);
    }

    fn update_batch(&mut self, edits: &[(InputEdit, Rope)], _: bool, window: &mut Window, cx: &mut Context<EditorState>) {
        let Some((_, text)) = edits.last() else { return };
        let budget = self.budget();
        let done = {
            let mut inner = self.inner.borrow_mut();
            let (last, earlier) = edits.split_last().map_or((None, &[][..]), |(last, earlier)| (Some(last), earlier));
            for (edit, after) in earlier {
                inner.edit_tree(Some(tree_edit(*edit)), after);
            }
            inner.update(last.map(|(edit, _)| tree_edit(*edit)), text, Some(budget))
        };
        self.settle(done, text, window, cx);
    }

    fn styles(&self, range: &Range<usize>, resolver: &dyn HighlightStyleResolver) -> Vec<(Range<usize>, HighlightStyle)> {
        self.inner.borrow().styles(range, resolver)
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}
