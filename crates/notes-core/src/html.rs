mod raw_tags;
mod save;

use std::sync::OnceLock;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use crate::js::js_regex;
use crate::links::wiki_link_label;
use crate::markdown::{Align, Block, BlockKind, Inline, InlineKind, parse};
use crate::math::math_source;
use crate::math_engine::MathEngine;
use crate::pictures::embed_of;

use raw_tags::{Piece, Place, Plan, Step, kept_attribute, pieces, plan};

pub use save::{NoteHtml, export_file_name, note_html, save_html};

const PAGE_CSS: &str = "body{max-width:760px;margin:40px auto;padding:0 20px;font:16px/1.6 Georgia,serif;color:#2a1a12;background:#fbf1e4}h1,h2,h3{line-height:1.2}pre,code{font-family:ui-monospace,Consolas,monospace;font-size:.95em}pre{background:#f6dcc3;padding:12px;border-radius:8px;overflow:auto}blockquote{border-left:4px solid #f47b3e;margin:0;padding:4px 14px;color:#6b5546}img{max-width:100%}table{border-collapse:collapse}td,th{border:1px solid #c9b8a8;padding:4px 8px}ul[data-type=\"taskList\"]{list-style:none;padding-left:0}";
const FORMULA_CSS: &str = ":root{--danger:#a8340c}.math-block{margin:1em 0;overflow-x:auto;overflow-y:hidden}.math-block .katex-display{margin:0}";
const KATEX_CSS: &str = include_str!("../assets/katex/katex.min.css");

macro_rules! katex_fonts {
    ($($name:literal),+ $(,)?) => {
        [$(($name, include_bytes!(concat!("../assets/katex/fonts/", $name)).as_slice())),+]
    };
}

const KATEX_FONTS: [(&str, &[u8]); 20] = katex_fonts![
    "KaTeX_AMS-Regular.woff2",
    "KaTeX_Caligraphic-Bold.woff2",
    "KaTeX_Caligraphic-Regular.woff2",
    "KaTeX_Fraktur-Bold.woff2",
    "KaTeX_Fraktur-Regular.woff2",
    "KaTeX_Main-Bold.woff2",
    "KaTeX_Main-BoldItalic.woff2",
    "KaTeX_Main-Italic.woff2",
    "KaTeX_Main-Regular.woff2",
    "KaTeX_Math-BoldItalic.woff2",
    "KaTeX_Math-Italic.woff2",
    "KaTeX_SansSerif-Bold.woff2",
    "KaTeX_SansSerif-Italic.woff2",
    "KaTeX_SansSerif-Regular.woff2",
    "KaTeX_Script-Regular.woff2",
    "KaTeX_Size1-Regular.woff2",
    "KaTeX_Size2-Regular.woff2",
    "KaTeX_Size3-Regular.woff2",
    "KaTeX_Size4-Regular.woff2",
    "KaTeX_Typewriter-Regular.woff2",
];

pub fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn formula_stylesheet() -> &'static str {
    static SHEET: OnceLock<String> = OnceLock::new();
    SHEET.get_or_init(|| {
        let mut css = KATEX_CSS.to_owned();
        for (name, font) in KATEX_FONTS {
            css = css.replace(&format!("url(fonts/{name})"), &format!("url(data:font/woff2;base64,{})", STANDARD.encode(font)));
        }
        css + FORMULA_CSS
    })
}

pub fn html_document(title: &str, body: &str, extra_css: &str) -> String {
    let formulas = if body.contains("class=\"katex") { formula_stylesheet() } else { "" };
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{}</title>\n<style>{PAGE_CSS}{formulas}{extra_css}</style></head>\n<body>{body}</body></html>\n",
        escape_html(title)
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picture<'a> {
    Src(&'a str),
    Embed(&'a str),
}

pub type FindPicture<'a> = dyn FnMut(Picture<'_>) -> Option<String> + 'a;

pub fn body_html(blocks: &[Block], math: &MathEngine, find_picture: &mut FindPicture<'_>) -> String {
    let mut writer = Writer { out: String::new(), math, find_picture, checkbox: None };
    writer.blocks(blocks, false);
    writer.out
}

enum Item<'a, T> {
    Node(&'a T),
    Raw(Piece),
}

fn items<'a, T>(nodes: &'a [T], raw: impl Fn(&'a T) -> Option<&'a str>) -> Vec<Item<'a, T>> {
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        match raw(node) {
            Some(html) => out.extend(pieces(html).into_iter().map(Item::Raw)),
            None => out.push(Item::Node(node)),
        }
    }
    out
}

struct Writer<'a, 'f> {
    out: String,
    math: &'a MathEngine,
    find_picture: &'a mut FindPicture<'f>,
    checkbox: Option<bool>,
}

impl Writer<'_, '_> {
    fn text(&mut self, text: &str) {
        self.out.push_str(&escape_html(text));
    }

    fn attribute(&mut self, name: &str, value: &str) {
        self.out.push_str(&format!(" {name}=\"{}\"", escape_html(value)));
    }

    fn formula(&mut self, latex: &str, display: bool) {
        match self.math.html(latex, display) {
            Ok(html) => self.out.push_str(&html),
            Err(_) => self.code(&math_source(latex, display)),
        }
    }

    fn code(&mut self, code: &str) {
        self.out.push_str("<code>");
        self.text(code);
        self.out.push_str("</code>");
    }

    fn picture(&mut self, picture: Picture<'_>, src: &str, rest: &[(&str, &str)]) {
        let found = (self.find_picture)(picture);
        self.out.push_str("<img");
        if let Some(src) = found.as_deref().or_else(|| may_stay_a_link(src).then_some(src)) {
            self.attribute("src", src);
        }
        for (name, value) in rest {
            self.attribute(name, value);
        }
        self.out.push('>');
    }

    fn each<T>(&mut self, items: &[Item<'_, T>], place: Place, mut write: impl FnMut(&mut Self, &T)) {
        let pieces: Vec<Option<&Piece>> = items
            .iter()
            .map(|item| match item {
                Item::Raw(piece) => Some(piece),
                Item::Node(_) => None,
            })
            .collect();
        let Plan { steps, closed_before } = plan(&pieces, place);
        for (at, item) in items.iter().enumerate() {
            self.close_tags(&closed_before[at]);
            match (item, steps[at]) {
                (Item::Node(node), _) => write(self, node),
                (Item::Raw(Piece::Text(text)), _) => self.out.push_str(text),
                (Item::Raw(piece), Step::Write) => self.raw_tag(piece),
                (Item::Raw(_), Step::Space) => self.out.push(' '),
                (Item::Raw(_), Step::Drop) => {}
            }
        }
        self.close_tags(&closed_before[items.len()]);
    }

    fn close_tags(&mut self, names: &[&str]) {
        for name in names {
            self.out.push_str(&format!("</{name}>"));
        }
    }

    fn raw_tag(&mut self, piece: &Piece) {
        match piece {
            Piece::Open { name, attributes } if name == "img" => {
                let Some((_, src)) = attributes.iter().find(|(name, _)| name == "src") else { return };
                let rest: Vec<(&str, &str)> =
                    attributes.iter().filter(|(attribute, value)| kept_attribute(name, attribute, value)).map(|(n, v)| (n.as_str(), v.as_str())).collect();
                self.picture(Picture::Src(src), src, &rest);
            }
            Piece::Open { name, attributes } => {
                self.out.push_str(&format!("<{name}"));
                for (attribute, value) in attributes.iter().filter(|(attribute, value)| kept_attribute(name, attribute, value)) {
                    self.attribute(attribute, value);
                }
                self.out.push('>');
            }
            Piece::Close(name) => self.out.push_str(&format!("</{name}>")),
            Piece::Text(text) => self.out.push_str(text),
        }
    }

    fn blocks(&mut self, blocks: &[Block], tight: bool) {
        let hidden = |b: &Block| tight && b.kind == BlockKind::Paragraph;
        let mut after_hidden = false;
        let items = items(blocks, |b| match &b.kind {
            BlockKind::Html { html } => Some(html.as_str()),
            _ => None,
        });
        self.each(&items, Place::Block, |writer, block| {
            if hidden(block) {
                writer.paragraph(block);
                after_hidden = true;
                return;
            }
            if std::mem::take(&mut after_hidden) && !matches!(block.kind, BlockKind::CodeFence { .. } | BlockKind::IndentedCode { .. } | BlockKind::MathBlock { .. }) {
                writer.out.push('\n');
            }
            writer.block(block);
        });
    }

    fn paragraph(&mut self, block: &Block) {
        self.out.push_str(match self.checkbox.take() {
            Some(true) => "<input type=\"checkbox\" checked=\"\" disabled=\"\">",
            Some(false) => "<input type=\"checkbox\" disabled=\"\">",
            None => "",
        });
        self.inlines(&block.inlines);
    }

    fn holding(&mut self, tag: &str, block: &Block) {
        self.out.push_str(&format!("<{tag}>"));
        if !block.children.is_empty() {
            self.out.push('\n');
        }
        self.blocks(&block.children, false);
        self.out.push_str(&format!("</{tag}>\n"));
    }

    fn block(&mut self, block: &Block) {
        match &block.kind {
            BlockKind::Paragraph => {
                self.out.push_str("<p>");
                self.paragraph(block);
                self.out.push_str("</p>\n");
            }
            BlockKind::Heading { level } => {
                self.out.push_str(&format!("<h{level}>"));
                self.inlines(&block.inlines);
                self.out.push_str(&format!("</h{level}>\n"));
            }
            BlockKind::Quote => self.holding("blockquote", block),
            BlockKind::BulletList { tight } => self.list("ul", None, *tight, &block.children),
            BlockKind::OrderedList { start, tight } => self.list("ol", Some(*start), *tight, &block.children),
            BlockKind::ListItem { .. } => self.item(block, false),
            BlockKind::CodeFence { info, code } => {
                let language = info.split_whitespace().next().unwrap_or("");
                self.code_block(language, code);
            }
            BlockKind::IndentedCode { code } => self.code_block("", code),
            BlockKind::MathBlock { latex } => {
                self.out.push_str("<div class=\"math-block\">");
                self.formula(latex, true);
                self.out.push_str("</div>\n");
            }
            BlockKind::Rule => self.out.push_str("<hr>\n"),
            BlockKind::Table => self.holding("table", block),
            BlockKind::TableHead => self.holding("thead", block),
            BlockKind::TableBody if block.children.is_empty() => {}
            BlockKind::TableBody => self.holding("tbody", block),
            BlockKind::TableRow => self.holding("tr", block),
            BlockKind::TableCell { header, align } => {
                let tag = if *header { "th" } else { "td" };
                let style = match align {
                    Align::None => "",
                    Align::Left => " style=\"text-align:left\"",
                    Align::Right => " style=\"text-align:right\"",
                    Align::Center => " style=\"text-align:center\"",
                };
                self.out.push_str(&format!("<{tag}{style}>"));
                self.inlines(&block.inlines);
                self.out.push_str(&format!("</{tag}>\n"));
            }
            BlockKind::Html { .. } => {}
        }
    }

    fn code_block(&mut self, language: &str, code: &str) {
        self.out.push_str("<pre><code");
        if !language.is_empty() {
            self.attribute("class", &format!("language-{language}"));
        }
        self.out.push('>');
        self.text(code);
        self.out.push_str("</code></pre>\n");
    }

    fn list(&mut self, tag: &str, start: Option<u32>, tight: bool, children: &[Block]) {
        self.out.push_str(&format!("<{tag}"));
        if let Some(start) = start.filter(|&n| n != 1) {
            self.attribute("start", &start.to_string());
        }
        if children.iter().any(|item| matches!(item.kind, BlockKind::ListItem { task: Some(_) })) {
            self.attribute("data-type", "taskList");
        }
        self.out.push_str(">\n");
        for child in children {
            self.item(child, tight);
        }
        self.out.push_str(&format!("</{tag}>\n"));
    }

    fn item(&mut self, item: &Block, tight: bool) {
        let checked = match item.kind {
            BlockKind::ListItem { task } => task,
            _ => None,
        };
        self.out.push_str("<li");
        if let Some(checked) = checked {
            self.attribute("data-type", "taskItem");
            self.attribute("data-checked", if checked { "true" } else { "false" });
        }
        self.out.push('>');
        let starts_with_text = tight && item.children.first().is_some_and(|c| c.kind == BlockKind::Paragraph);
        if !item.children.is_empty() && !starts_with_text {
            self.out.push('\n');
        }
        self.checkbox = checked;
        self.blocks(&item.children, tight);
        self.out.push_str("</li>\n");
    }

    fn inlines(&mut self, inlines: &[Inline]) {
        let items = items(inlines, |i| match &i.kind {
            InlineKind::Html { html } => Some(html.as_str()),
            _ => None,
        });
        self.each(&items, Place::Inline, |writer, inline| writer.inline(inline));
    }

    fn wrapped(&mut self, tag: &str, inline: &Inline) {
        self.out.push_str(&format!("<{tag}>"));
        self.inlines(&inline.children);
        self.out.push_str(&format!("</{tag}>"));
    }

    fn inline(&mut self, inline: &Inline) {
        match &inline.kind {
            InlineKind::Text { text } => self.text(text),
            InlineKind::SoftBreak | InlineKind::HardBreak | InlineKind::TagBreak => self.out.push_str("<br>\n"),
            InlineKind::Tag { .. } => self.inlines(&inline.children),
            InlineKind::Emphasis => self.wrapped("em", inline),
            InlineKind::Strong => self.wrapped("strong", inline),
            InlineKind::Strike => self.wrapped("s", inline),
            InlineKind::Code { code } => self.code(code),
            InlineKind::Link { href, title } => {
                self.out.push_str("<a");
                self.attribute("href", href);
                if let Some(title) = title {
                    self.attribute("title", title);
                }
                self.out.push('>');
                self.inlines(&inline.children);
                self.out.push_str("</a>");
            }
            InlineKind::Image { src, title, alt, .. } => {
                let alt = picture_words(alt);
                let mut rest = vec![("alt", alt.as_str())];
                rest.extend(title.as_deref().map(|title| ("title", title)));
                self.picture(Picture::Src(src), src, &rest);
            }
            InlineKind::WikiLink { raw, embed } => self.wiki_link(raw, *embed),
            InlineKind::Math { latex, display } => self.formula(latex, *display),
            InlineKind::EscapedDollar => self.out.push('$'),
            InlineKind::Html { .. } => {}
        }
    }

    fn wiki_link(&mut self, raw: &str, embed: bool) {
        if let Some(shown) = embed.then(|| embed_of(raw)).flatten()
            && let Some(src) = (self.find_picture)(Picture::Embed(&shown.name))
        {
            self.out.push_str("<img");
            self.attribute("src", &src);
            self.attribute("alt", &shown.alt);
            for (name, size) in [("width", shown.width), ("height", shown.height)] {
                if let Some(size) = size {
                    self.attribute(name, &size.to_string());
                }
            }
            self.out.push('>');
            return;
        }
        self.out.push_str("<a");
        self.attribute("data-wikilink", raw);
        if embed {
            self.attribute("data-embed", "");
        }
        self.out.push('>');
        self.text(&wiki_link_label(raw));
        self.out.push_str("</a>");
    }
}

fn may_stay_a_link(src: &str) -> bool {
    let read: String = src.chars().filter(|&c| c > ' ').collect();
    js_regex!(r"^(?:https?:|data:image/)", "i").is_match(&read) || !js_regex!(r"^(?:[a-z][a-z0-9+.-]*:|[\\/]{2})", "i").is_match(&read)
}

fn picture_words(label: &str) -> String {
    if !js_regex!(r"[\\*_~`$&<[\]!\n]").is_match(label) {
        return label.to_owned();
    }
    match parse(label).as_slice() {
        [Block { kind: BlockKind::Paragraph, inlines, .. }] => plain_words(inlines),
        _ => label.to_owned(),
    }
}

fn plain_words(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|i| match &i.kind {
            InlineKind::Text { text } => text.clone(),
            InlineKind::SoftBreak | InlineKind::HardBreak | InlineKind::TagBreak => "\n".to_owned(),
            InlineKind::Emphasis | InlineKind::Strong | InlineKind::Strike | InlineKind::Link { .. } | InlineKind::Tag { .. } => plain_words(&i.children),
            InlineKind::Image { alt, .. } => picture_words(alt),
            InlineKind::WikiLink { raw, embed } => format!("{}[[{raw}]]", if *embed { "!" } else { "" }),
            InlineKind::Html { html } => html.clone(),
            InlineKind::Code { code } => code.clone(),
            InlineKind::Math { latex, display } => math_source(latex, *display),
            InlineKind::EscapedDollar => "$".to_owned(),
        })
        .collect()
}
