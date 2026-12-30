use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::markdown::{Block, Inline, InlineKind};
use crate::search::fuzzy_score;
use crate::source_edit::Edit;

pub const LINK_ROWS: usize = 6;
pub const NOTE_SCHEME: &str = "note://";
pub const WEB_ADDRESS_KEYS: &str = "Web address";
pub const AS_TYPED_KEYS: &str = "As typed";
pub const CURRENT_LINK_KEYS: &str = "Current link";

static KNOWN_SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:(?:https?|ftp|file|note|attachment)://|(?:mailto|tel):)\S").unwrap_or_else(|e| panic!("{e}")));
static BARE_DOMAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,}(?::[0-9]+)?(?:[/?#]\S*)?$").unwrap_or_else(|e| panic!("{e}")));
static LINK_LIKE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[/#\\]|\.[a-z][a-z0-9]{0,7}$|^[a-z][a-z0-9+.-]*:\S").unwrap_or_else(|e| panic!("{e}")));
static WWW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^www\.\S").unwrap_or_else(|e| panic!("{e}")));

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebAddress {
    pub href: String,
    pub certain: bool,
}

pub fn web_address(text: &str) -> Option<WebAddress> {
    let t = text.trim();
    if t.is_empty() || t.chars().any(char::is_whitespace) {
        return None;
    }
    if WWW.is_match(t) {
        return Some(WebAddress { href: format!("https://{t}"), certain: true });
    }
    if KNOWN_SCHEME.is_match(t) {
        return Some(WebAddress { href: t.to_owned(), certain: true });
    }
    if BARE_DOMAIN.is_match(t) {
        return Some(WebAddress { href: format!("https://{t}"), certain: false });
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkNote {
    pub id: String,
    pub title: String,
    pub folder_id: Option<String>,
    pub updated_at: i64,
    pub locked: bool,
    pub trashed: bool,
}

pub fn matching_notes<'a>(rows: &'a [LinkNote], query: &str, skip: Option<&str>, limit: usize) -> Vec<&'a LinkNote> {
    let q = query.trim();
    let notes = rows.iter().filter(|n| Some(n.id.as_str()) != skip && !n.trashed);
    if q.is_empty() {
        return notes.take(limit).collect();
    }
    let mut scored: Vec<(f64, &LinkNote)> = notes.map(|n| (fuzzy_score(q, &n.title), n)).filter(|(s, _)| *s > 0.0).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().take(limit).map(|(_, n)| n).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkChoice {
    pub href: String,
    pub label: String,
    pub icon: &'static str,
    pub keys: String,
    pub note_id: Option<String>,
    pub folder_id: Option<String>,
}

fn note_choices(rows: &[LinkNote], query: &str, skip: Option<&str>, limit: usize, when: &dyn Fn(i64) -> String) -> Vec<LinkChoice> {
    matching_notes(rows, query, skip, limit)
        .into_iter()
        .map(|n| LinkChoice {
            href: format!("{NOTE_SCHEME}{}", n.id),
            label: n.title.clone(),
            icon: if n.locked { "lock" } else { "notebook-text" },
            keys: when(n.updated_at),
            note_id: Some(n.id.clone()),
            folder_id: n.folder_id.clone(),
        })
        .collect()
}

fn address_choice(href: &str, keys: &str) -> LinkChoice {
    LinkChoice { href: href.to_owned(), label: href.to_owned(), icon: "link", keys: keys.to_owned(), note_id: None, folder_id: None }
}

pub fn link_choices(text: &str, rows: &[LinkNote], skip: Option<&str>, limit: usize, current: Option<&str>, when: &dyn Fn(i64) -> String) -> Vec<LinkChoice> {
    let t = text.trim();
    if let Some(current) = current.filter(|c| !c.is_empty() && *c == t && !c.starts_with(NOTE_SCHEME)) {
        let mut out = vec![address_choice(current, CURRENT_LINK_KEYS)];
        out.extend(note_choices(rows, t, skip, limit.saturating_sub(1), when));
        return out;
    }
    let web = web_address(t);
    let as_typed = (web.is_none() && !t.is_empty() && !t.chars().any(char::is_whitespace) && LINK_LIKE.is_match(t)).then_some(t);
    let room = if web.is_some() || as_typed.is_some() { limit.saturating_sub(1) } else { limit };
    let mut notes = note_choices(rows, t, skip, room, when);
    match (web, as_typed) {
        (Some(web), _) if web.certain => {
            let mut out = vec![address_choice(&web.href, WEB_ADDRESS_KEYS)];
            out.append(&mut notes);
            out
        }
        (Some(web), _) => {
            notes.push(address_choice(&web.href, WEB_ADDRESS_KEYS));
            notes
        }
        (None, Some(typed)) => {
            notes.push(address_choice(typed, AS_TYPED_KEYS));
            notes
        }
        (None, None) => notes,
    }
}

pub fn note_id_of(href: &str) -> Option<&str> {
    href.strip_prefix(NOTE_SCHEME).filter(|id| !id.is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkSpan {
    pub range: Range<usize>,
    pub label: Range<usize>,
    pub href: String,
    pub title: Option<String>,
}

fn span_of(inline: &Inline) -> Option<LinkSpan> {
    let InlineKind::Link { href, title } = &inline.kind else { return None };
    let [open, close] = inline.marks.as_slice() else { return None };
    Some(LinkSpan { range: inline.range.clone(), label: open.end..close.start, href: href.clone(), title: title.clone() })
}

fn ordered(selection: &Range<usize>) -> Range<usize> {
    selection.start.min(selection.end)..selection.start.max(selection.end)
}

fn touches(range: &Range<usize>, at: &Range<usize>) -> bool {
    if at.is_empty() { range.start <= at.start && at.start <= range.end } else { range.start < at.end && at.start < range.end }
}

pub fn link_around(blocks: &[Block], selection: &Range<usize>) -> Option<LinkSpan> {
    fn in_inlines(list: &[Inline], at: &Range<usize>) -> Option<LinkSpan> {
        list.iter().filter(|i| touches(&i.range, at)).find_map(|i| in_inlines(&i.children, at).or_else(|| span_of(i)))
    }
    fn in_blocks(list: &[Block], at: &Range<usize>) -> Option<LinkSpan> {
        list.iter().filter(|b| touches(&b.range, at)).find_map(|b| in_inlines(&b.inlines, at).or_else(|| in_blocks(&b.children, at)))
    }
    in_blocks(blocks, &ordered(selection))
}

fn leaf_around<'a>(blocks: &'a [Block], at: &Range<usize>) -> Option<&'a Block> {
    let block = blocks.iter().find(|b| b.range.start <= at.start && at.end <= b.range.end)?;
    leaf_around(&block.children, at).or_else(|| (!block.inlines.is_empty()).then_some(block))
}

fn atomic(kind: &InlineKind) -> bool {
    matches!(
        kind,
        InlineKind::Code { .. }
            | InlineKind::Image { .. }
            | InlineKind::WikiLink { .. }
            | InlineKind::Math { .. }
            | InlineKind::Html { .. }
            | InlineKind::TagBreak
            | InlineKind::EscapedDollar
    )
}

fn widen(list: &[Inline], at: &mut Range<usize>) -> bool {
    let mut moved = false;
    for inline in list {
        let r = &inline.range;
        let overlaps = r.start < at.end && at.start < r.end;
        let inside = at.start <= r.start && r.end <= at.end;
        let holds = r.start <= at.start && at.end <= r.end;
        let in_tag = matches!(inline.kind, InlineKind::Tag { .. }) && inline.marks.iter().any(|m| m.start < at.end && at.start < m.end);
        let grow = overlaps && !inside && (!holds || in_tag || atomic(&inline.kind)) && !matches!(inline.kind, InlineKind::Text { .. });
        if grow {
            *at = at.start.min(r.start)..at.end.max(r.end);
            moved = true;
        }
        moved |= widen(&inline.children, at);
    }
    moved
}

pub fn link_range(blocks: &[Block], selection: &Range<usize>) -> Option<Range<usize>> {
    let mut at = ordered(selection);
    if at.is_empty() || link_around(blocks, &at).is_some() {
        return None;
    }
    let leaf = leaf_around(blocks, &at)?;
    let content = leaf.inlines.first()?.range.start..leaf.inlines.last()?.range.end;
    while widen(&leaf.inlines, &mut at) {}
    let fits = content.start <= at.start && at.end <= content.end;
    (fits && link_around(blocks, &at).is_none()).then_some(at)
}

pub fn destination(href: &str) -> String {
    let mut depth: i32 = 0;
    let mut balanced = true;
    for c in href.chars() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    balanced = false;
                }
            }
            _ => {}
        }
    }
    let plain = !href.is_empty() && balanced && depth == 0 && !href.chars().any(|c| c.is_whitespace() || c.is_control() || c == '<' || c == '>');
    if plain {
        return href.to_owned();
    }
    let mut out = String::with_capacity(href.len() + 2);
    out.push('<');
    for c in href.chars() {
        if matches!(c, '<' | '>' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('>');
    out
}

fn link_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len() + 3);
    out.push_str(" \"");
    for c in title.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

pub fn escape_label(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut escaped = false;
    for c in text.chars() {
        if !escaped && matches!(c, '[' | ']') {
            out.push('\\');
        }
        escaped = !escaped && c == '\\';
        out.push(c);
    }
    out
}

fn tail(href: &str, title: Option<&str>) -> String {
    format!("]({}{})", destination(href), title.map(link_title).unwrap_or_default())
}

pub fn set_link(text: &str, blocks: &[Block], selection: &Range<usize>, href: &str) -> Option<Edit> {
    let sel = ordered(selection);
    if let Some(link) = link_around(blocks, &sel) {
        let label = text.get(link.label.clone())?;
        let written = format!("[{label}{}", tail(href, link.title.as_deref()));
        let start = link.range.start + 1;
        return Some(Edit { range: link.range, text: written, selection: start..start + label.len() });
    }
    let sel = link_range(blocks, &sel)?;
    let label = escape_label(text.get(sel.clone())?);
    let before = text.get(..sel.start)?;
    let bang = before.ends_with('!') && !before.ends_with("\\!");
    let (from, open) = if bang { (sel.start - 1, "\\![") } else { (sel.start, "[") };
    let written = format!("{open}{label}{}", tail(href, None));
    let start = from + open.len();
    Some(Edit { range: from..sel.end, text: written, selection: start..start + label.len() })
}

pub fn remove_link(text: &str, blocks: &[Block], selection: &Range<usize>) -> Option<Edit> {
    let link = link_around(blocks, selection)?;
    let label = text.get(link.label.clone())?.to_owned();
    let start = link.range.start;
    let end = start + label.len();
    Some(Edit { range: link.range, text: label, selection: start..end })
}
