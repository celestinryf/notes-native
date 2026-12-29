use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::markdown::{Block, BlockKind, Inline, InlineKind};
use crate::math_edit::EMPTY_BLOCK;
use crate::search::fuzzy_score;
use crate::source_edit::Edit;

pub const PICKER_LIMIT: usize = 8;
pub const NEW_NOTE_TITLE_MAX: usize = 40;
pub const TABLE: &str = "|  |  |  |\n| --- | --- | --- |\n|  |  |  |\n|  |  |  |";
const TABLE_FIRST_CELL: usize = 2;
const FENCE: &str = "```";
const RULE: &str = "---";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TriggerKind {
    Slash,
    Link,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trigger {
    pub kind: TriggerKind,
    pub query: String,
    pub range: Range<usize>,
    pub in_table: bool,
}

impl Trigger {
    pub fn typed(&self) -> String {
        match self.kind {
            TriggerKind::Slash => format!("/{}", self.query),
            TriggerKind::Link => format!("[[{}", self.query),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlockItem {
    Heading1,
    Heading2,
    Heading3,
    Text,
    Checklist,
    Bullets,
    Numbers,
    Quote,
    Code,
    Table,
    Divider,
    Formula,
    Picture,
    Attach,
    Date,
    Link,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlashItem {
    pub item: BlockItem,
    pub title: &'static str,
    pub icon: &'static str,
    pub keys: &'static str,
    pub words: &'static str,
}

const fn slash(item: BlockItem, title: &'static str, icon: &'static str, keys: &'static str, words: &'static str) -> SlashItem {
    SlashItem { item, title, icon, keys, words }
}

pub const SLASH_ITEMS: [SlashItem; 16] = [
    slash(BlockItem::Heading1, "Heading 1", "type", "# ", "title big"),
    slash(BlockItem::Heading2, "Heading 2", "type", "## ", "subtitle section"),
    slash(BlockItem::Heading3, "Heading 3", "type", "### ", "small heading"),
    slash(BlockItem::Text, "Text", "file-text", "", "paragraph plain normal"),
    slash(BlockItem::Checklist, "Checklist", "check", "- [ ] ", "todo task checkbox"),
    slash(BlockItem::Bullets, "Bulleted list", "list", "- ", "unordered bullet"),
    slash(BlockItem::Numbers, "Numbered list", "list", "1. ", "ordered"),
    slash(BlockItem::Quote, "Quote", "message-square", "> ", "blockquote citation"),
    slash(BlockItem::Code, "Code block", "code-xml", "```", "snippet pre monospace"),
    slash(BlockItem::Table, "Table", "layout-grid", "", "grid rows columns"),
    slash(BlockItem::Divider, "Divider", "minus", "---", "rule line separator hr"),
    slash(BlockItem::Formula, "Formula", "sigma", "$$ ", "math equation latex tex katex"),
    slash(BlockItem::Picture, "Picture", "image", "", "image photo screenshot attachment"),
    slash(BlockItem::Attach, "Attach files…", "paperclip", "", "a file attachment document pdf"),
    slash(BlockItem::Date, "Today's date", "bell", "", "now day time"),
    slash(BlockItem::Link, "Link to a note", "link", "[[", "note reference wiki"),
];

static SLASH_AT_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|\s)/((?:[\p{L}\p{N}]{1,20}(?: [\p{L}\p{N}]{0,12})?)?)$").unwrap_or_else(|e| panic!("{e}")));
static LINK_AT_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[([^\[\]\n\x{FFFC}]{0,60})$").unwrap_or_else(|e| panic!("{e}")));
static BLOCK_START: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[ \t]*(?:>[ \t]?)*(?:(?:[-*+]|\d{1,9}[.)])[ \t]+(?:\[[ xX]\][ \t]+)?)?(?:#{1,6}[ \t]+)?").unwrap_or_else(|e| panic!("{e}")));
static LINE_MARKER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^((?:[ \t]*>[ \t]?)*[ \t]*)((?:[-*+]|\d{1,9}[.)])[ \t]+(?:\[[ xX]\][ \t]+)?)?(#{1,6}[ \t]+)?").unwrap_or_else(|e| panic!("{e}")));

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i)
}

fn is_code_block(kind: &BlockKind) -> bool {
    matches!(kind, BlockKind::CodeFence { .. } | BlockKind::IndentedCode { .. } | BlockKind::MathBlock { .. } | BlockKind::Html { .. })
}

fn innermost(blocks: &[Block], at: usize) -> Option<&Block> {
    let block = blocks.iter().find(|b| b.range.start <= at && at <= b.range.end)?;
    innermost(&block.children, at).or(Some(block))
}

fn is_table(kind: &BlockKind) -> bool {
    matches!(kind, BlockKind::Table | BlockKind::TableHead | BlockKind::TableBody | BlockKind::TableRow | BlockKind::TableCell { .. })
}

fn in_code_span(inlines: &[Inline], at: usize) -> bool {
    inlines.iter().any(|i| {
        let mut inside = false;
        i.walk(&mut |n| inside |= matches!(n.kind, InlineKind::Code { .. }) && n.range.start < at && at < n.range.end);
        inside
    })
}

pub fn detect_trigger(text: &str, blocks: &[Block], selection: &Range<usize>) -> Option<Trigger> {
    if selection.start != selection.end || selection.end > text.len() || !text.is_char_boundary(selection.end) {
        return None;
    }
    let at = selection.end;
    let block = innermost(blocks, at);
    if block.is_some_and(|block| is_code_block(&block.kind) || in_code_span(&block.inlines, at)) {
        return None;
    }
    let in_table = block.is_some_and(|block| is_table(&block.kind));
    let start = line_start(text, at);
    let line = &text[start..at];
    let content = BLOCK_START.find(line).map_or(0, |m| m.end());
    let before = &line[content..];
    if let Some(m) = SLASH_AT_END.captures(before) {
        let query = m.get(1).map_or("", |q| q.as_str());
        return Some(Trigger { kind: TriggerKind::Slash, query: query.to_owned(), range: at - query.len() - 1..at, in_table });
    }
    let m = LINK_AT_END.captures(before)?;
    let query = m.get(1).map_or("", |q| q.as_str());
    Some(Trigger { kind: TriggerKind::Link, query: query.to_owned(), range: at - query.len() - 2..at, in_table })
}

pub fn slash_items(query: &str) -> Vec<&'static SlashItem> {
    if query.is_empty() {
        return SLASH_ITEMS.iter().collect();
    }
    let mut scored: Vec<(f64, &'static SlashItem)> =
        SLASH_ITEMS.iter().map(|item| (fuzzy_score(query, &format!("{} {}", item.title, item.words)), item)).filter(|(s, _)| *s > 0.0).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().map(|(_, item)| item).collect()
}

pub fn is_inline_item(item: BlockItem) -> bool {
    matches!(item, BlockItem::Date | BlockItem::Link)
}

pub fn items_for(trigger: &Trigger) -> Vec<&'static SlashItem> {
    slash_items(&trigger.query).into_iter().filter(|i| !trigger.in_table || is_inline_item(i.item)).collect()
}

fn marker_for(item: BlockItem) -> Option<&'static str> {
    match item {
        BlockItem::Heading1 => Some("# "),
        BlockItem::Heading2 => Some("## "),
        BlockItem::Heading3 => Some("### "),
        BlockItem::Checklist => Some("- [ ] "),
        BlockItem::Bullets => Some("- "),
        BlockItem::Numbers => Some("1. "),
        BlockItem::Quote => Some("> "),
        BlockItem::Text => Some(""),
        _ => None,
    }
}

struct Line<'a> {
    start: usize,
    end: usize,
    container: &'a str,
    content: usize,
}

impl Line<'_> {
    fn quoted(&self) -> bool {
        self.container.contains('>')
    }
}

fn line_at(text: &str, at: usize) -> Line<'_> {
    let start = line_start(text, at);
    let end = line_end(text, at);
    let line = &text[start..end];
    let (container, content) = LINE_MARKER.captures(line).map_or(("", 0), |c| (c.get(1).map_or("", |m| m.as_str()), c.get(0).map_or(0, |m| m.end())));
    Line { start, end, container, content: start + content }
}

fn blank_before(text: &str, start: usize) -> &'static str {
    if start == 0 {
        return "";
    }
    let previous = &text[line_start(text, start - 1)..start - 1];
    if previous.trim().is_empty() { "" } else { "\n" }
}

fn own_block(text: &str, line: &Line<'_>, at: usize, block: &str, caret_in_block: usize) -> Edit {
    let before = text[line.content..at].trim_end();
    let after = text[at..line.end].trim_start();
    let mut out = String::new();
    if before.is_empty() {
        out.push_str(blank_before(text, line.start));
    } else {
        out.push_str(&text[line.start..line.content]);
        out.push_str(before);
        out.push_str("\n\n");
    }
    let caret_base = line.start + out.len();
    out.push_str(block);
    out.push_str("\n\n");
    let caret = if caret_in_block == usize::MAX { line.start + out.len() } else { caret_base + caret_in_block };
    out.push_str(after);
    Edit { range: line.start..line.end, text: out, selection: caret..caret }
}

pub fn formula_block(text: &str, at: usize) -> Edit {
    let line = line_at(text, at);
    own_block(text, &line, at.max(line.content), EMPTY_BLOCK, 0)
}

pub fn apply_item(text: &str, trigger: &Range<usize>, item: BlockItem, today: &str) -> Edit {
    let removed = Edit { range: trigger.clone(), text: String::new(), selection: trigger.start..trigger.start }.apply(text);
    let at = trigger.start;
    let compose = |inner: Edit| -> Edit {
        let start = inner.range.start.min(at);
        let end_in_removed = inner.range.end.max(at);
        let end = end_in_removed + (trigger.end - trigger.start);
        let mut replacement = String::new();
        replacement.push_str(&removed[start..inner.range.start]);
        replacement.push_str(&inner.text);
        replacement.push_str(&removed[inner.range.end..end_in_removed]);
        Edit { range: start..end, text: replacement, selection: inner.selection }
    };
    let insert = |s: &str| Edit { range: trigger.clone(), text: s.to_owned(), selection: at + s.len()..at + s.len() };
    if item == BlockItem::Date {
        return insert(today);
    }
    if item == BlockItem::Link {
        return insert("[[");
    }
    if matches!(item, BlockItem::Picture | BlockItem::Attach) {
        return insert("");
    }
    let line = line_at(&removed, at);
    if let Some(marker) = marker_for(item) {
        let marker = if item == BlockItem::Quote && line.quoted() { "" } else { marker };
        let prefix = format!("{}{marker}", line.container);
        let caret = line.start + prefix.len() + at.saturating_sub(line.content);
        let inner = Edit { range: line.start..line.content, text: prefix, selection: caret..caret };
        return compose(inner);
    }
    let inner = match item {
        BlockItem::Code => {
            let content = &removed[line.content..line.end];
            let container = line.container.trim_end_matches([' ', '\t']);
            let prefix = if container.is_empty() { String::new() } else { format!("{container} ") };
            let mut out = String::from(if line.quoted() { "" } else { blank_before(&removed, line.start) });
            out.push_str(&prefix);
            out.push_str(FENCE);
            out.push('\n');
            out.push_str(&prefix);
            let caret = line.start + out.len() + at.saturating_sub(line.content);
            out.push_str(content);
            out.push('\n');
            out.push_str(&prefix);
            out.push_str(FENCE);
            Edit { range: line.start..line.end, text: out, selection: caret..caret }
        }
        BlockItem::Table => own_block(&removed, &line, at.max(line.content), TABLE, TABLE_FIRST_CELL),
        BlockItem::Formula => formula_block(&removed, at),
        _ => own_block(&removed, &line, at.max(line.content), RULE, usize::MAX),
    };
    compose(inner)
}

pub fn escape_link_text(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    for c in title.chars() {
        if matches!(c, '`' | '*' | '\\' | '~' | '[' | ']' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub fn note_link(title: &str, id: &str, wiki: Option<&str>) -> String {
    match wiki {
        Some(link) => format!("[[{link}]] "),
        None => format!("[{}](note://{id}) ", escape_link_text(title)),
    }
}

pub fn link_edit(trigger: &Range<usize>, link: &str) -> Edit {
    let end = trigger.start + link.len();
    Edit { range: trigger.clone(), text: link.to_owned(), selection: end..end }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerNote {
    pub id: String,
    pub title: String,
    pub updated_at: i64,
    pub locked: bool,
    pub trashed: bool,
}

pub fn picker_notes<'a>(notes: &'a [PickerNote], query: &str, skip: Option<&str>) -> Vec<&'a PickerNote> {
    let q = query.trim();
    let candidates = notes.iter().filter(|n| Some(n.id.as_str()) != skip && !n.trashed);
    if q.is_empty() {
        return candidates.take(PICKER_LIMIT).collect();
    }
    let mut scored: Vec<(f64, &PickerNote)> = candidates.map(|n| (fuzzy_score(q, &n.title), n)).filter(|(s, _)| *s > 0.0).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().take(PICKER_LIMIT).map(|(_, n)| n).collect()
}

pub fn new_note_query(query: &str) -> Option<&str> {
    let q = query.trim();
    (!q.is_empty()).then_some(q)
}
