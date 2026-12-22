use std::cmp::Ordering;
use std::collections::HashSet;
use std::ops::Range;

use crate::js;
use crate::search::fuzzy_score;

pub const EMPTY_QUERY_NOTES: usize = 6;
pub const TITLE_NOTES: usize = 8;
pub const BODY_NOTES: usize = 6;
pub const STRONG_SCORE: f64 = 500.0;
pub const STRONG_COMMANDS: usize = 10;
pub const WEAK_COMMANDS: usize = 8;

pub trait PaletteCommand {
    fn title(&self) -> &str;
    fn keywords(&self) -> &str;
}

pub trait PaletteNote {
    fn id(&self) -> &str;
    fn title(&self) -> &str;
}

#[derive(Debug, PartialEq)]
pub enum Ranked<'a, C, N> {
    Command(&'a C),
    Note(&'a N),
}

impl<C, N> Clone for Ranked<'_, C, N> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<C, N> Copy for Ranked<'_, C, N> {}

fn after_space(s: &str) -> &str {
    s.trim_start_matches(js::is_space)
}

pub fn commands_only(query: &str) -> bool {
    after_space(query).starts_with('>')
}

pub fn query_of(query: &str) -> &str {
    let rest = after_space(query);
    let rest = rest.strip_prefix('>').map_or(query, after_space);
    js::trim(rest)
}

fn scored<'a, T>(items: &'a [T], query: &str, text: impl Fn(&T) -> String) -> Vec<&'a T> {
    let mut hits: Vec<(&T, f64)> = items.iter().map(|item| (item, fuzzy_score(query, &text(item)))).filter(|(_, s)| *s > 0.0).collect();
    hits.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
    hits.into_iter().map(|(item, _)| item).collect()
}

fn command_text<C: PaletteCommand>(command: &C) -> String {
    let keywords = command.keywords();
    if keywords.is_empty() { command.title().to_owned() } else { format!("{} {keywords}", command.title()) }
}

pub fn rank<'a, C: PaletteCommand, N: PaletteNote>(query: &str, commands: &'a [C], notes: Option<&'a [N]>, matches: impl Fn(&N, &str) -> bool) -> Vec<Ranked<'a, C, N>> {
    let q = query_of(query);
    let cmds = scored(commands, q, command_text);
    let notes = match notes {
        Some(notes) if !commands_only(query) => notes,
        _ => return cmds.into_iter().map(Ranked::Command).collect(),
    };
    if q.is_empty() {
        return notes.iter().take(EMPTY_QUERY_NOTES).map(Ranked::Note).chain(cmds.into_iter().map(Ranked::Command)).collect();
    }
    let by_title = scored(notes, q, |n| n.title().to_owned());
    let seen: HashSet<&str> = by_title.iter().map(|n| n.id()).collect();
    let by_body = notes.iter().filter(|n| !seen.contains(n.id()) && matches(n, q)).take(BODY_NOTES);
    let note_hits: Vec<Ranked<C, N>> = by_title.iter().take(TITLE_NOTES).copied().chain(by_body).map(Ranked::Note).collect();
    let strong = cmds.first().is_some_and(|c| fuzzy_score(q, c.title()) >= STRONG_SCORE);
    if strong {
        cmds.into_iter().take(STRONG_COMMANDS).map(Ranked::Command).chain(note_hits).collect()
    } else {
        note_hits.into_iter().chain(cmds.into_iter().take(WEAK_COMMANDS).map(Ranked::Command)).collect()
    }
}

pub fn grouped<T, K: PartialEq>(items: Vec<T>, group: impl Fn(&T) -> K) -> Vec<T> {
    let mut order: Vec<K> = Vec::new();
    for item in &items {
        let key = group(item);
        if !order.contains(&key) {
            order.push(key);
        }
    }
    let mut slots: Vec<Option<T>> = items.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(slots.len());
    for key in &order {
        for slot in &mut slots {
            if slot.as_ref().is_some_and(|item| group(item) == *key) {
                out.extend(slot.take());
            }
        }
    }
    out
}

pub fn mark_query(query: &str) -> &str {
    query.strip_prefix('>').map_or(query, after_space)
}

fn byte_ranges(text: &str, units: &[(usize, usize)]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut at16 = 0;
    for (at, c) in text.char_indices() {
        let inside = units.iter().any(|&(from, to)| at16 >= from && at16 < to);
        if inside {
            let end = at + c.len_utf8();
            match out.last_mut() {
                Some(last) if last.end == at => last.end = end,
                _ => out.push(at..end),
            }
        }
        at16 += c.len_utf16();
    }
    out
}

pub fn marks(text: &str, query: &str) -> Vec<Range<usize>> {
    let lowered = query.to_lowercase();
    let squeezed: String = lowered.chars().filter(|c| !js::is_space(*c)).collect();
    if squeezed.is_empty() {
        return Vec::new();
    }
    let lower = js::units(&text.to_lowercase());
    if let Some(at) = js::index_of(&lower, &js::units(js::trim(&lowered)), 0) {
        return byte_ranges(text, &[(at, at + js::len16(js::trim(query)))]);
    }
    let wanted = js::units(&squeezed);
    let mut next = 0;
    let mut hits = Vec::new();
    for (i, unit) in lower.iter().enumerate().take(js::len16(text)) {
        if wanted.get(next) == Some(unit) {
            hits.push((i, i + 1));
            next += 1;
        }
    }
    byte_ranges(text, &hits)
}
