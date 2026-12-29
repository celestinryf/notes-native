use markdown_it::common::utils::unescape_all;
use regex::Captures;

use crate::js::js_regex;

const INLINE_TAGS: &[&str] = &[
    "a", "abbr", "b", "big", "br", "cite", "code", "del", "dfn", "em", "i", "img", "ins", "kbd", "mark", "q", "s", "samp", "small", "strike", "strong", "sub", "sup", "tt", "u",
    "var", "wbr",
];
const BLOCK_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "caption",
    "center",
    "dd",
    "details",
    "div",
    "dl",
    "dt",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];
const DROPPED_BLOCK_TAGS: &[&str] = &["body", "button", "dialog", "fieldset", "form", "head", "html", "legend", "menu", "option", "rt", "text", "title"];
const LONE_TAGS: &[&str] = &["br", "hr", "img", "wbr"];
const TABLE_PARTS: &[&str] = &["caption", "tbody", "td", "tfoot", "th", "thead", "tr"];
const ENDS_BY_ITSELF: &[&str] = &["dd", "dl", "dt", "li", "ol", "p", "table", "tbody", "td", "tfoot", "th", "thead", "tr", "ul"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    Open { name: String, attributes: Vec<(String, String)> },
    Close(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Block,
    Inline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Drop,
    Space,
    Write,
}

pub struct Plan<'a> {
    pub steps: Vec<Step>,
    pub closed_before: Vec<Vec<&'a str>>,
}

impl Place {
    fn keeps(self, name: &str) -> bool {
        INLINE_TAGS.contains(&name) || (self == Self::Block && BLOCK_TAGS.contains(&name))
    }
}

fn decoded(value: &str) -> String {
    js_regex!(r"&(?:#\d+|#x[0-9a-f]+|[a-z][a-z0-9]*);", "i").replace_all(value, |c: &Captures<'_>| unescape_all(&c[0]).into_owned()).into_owned()
}

fn attributes(text: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for c in js_regex!(r#"([^\s"'<>/=]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?"#).captures_iter(text) {
        let name = c[1].to_lowercase();
        if found.iter().any(|(known, _)| *known == name) {
            continue;
        }
        let value = c.get(2).or_else(|| c.get(3)).or_else(|| c.get(4)).map_or("", |m| m.as_str());
        found.push((name, decoded(value)));
    }
    found
}

pub fn pieces(html: &str) -> Vec<Piece> {
    let markup = js_regex!(
        r#"<!--[\s\S]*?(?:-->|$)|<!\[CDATA\[[\s\S]*?(?:\]\]>|$)|<\?[\s\S]*?\?>|<\?[^>]*(?:>|$)|<script(?:\s[^>]*)?>[\s\S]*?</script[^>]*>|<style(?:\s[^>]*)?>[\s\S]*?</style[^>]*>|<![a-z][^>]*(?:>|$)|<(/?)([a-z][^\s/>]*)((?:[^"'>]|"[^"]*"|'[^']*')*)>"#,
        "i"
    );
    let mut out = Vec::new();
    let text = |from: usize, to: usize, out: &mut Vec<Piece>| {
        if from < to {
            out.push(Piece::Text(html[from..to].replace('<', "&lt;").replace('>', "&gt;")));
        }
    };
    let mut from = 0;
    for c in markup.captures_iter(html) {
        let Some(whole) = c.get(0) else { continue };
        text(from, whole.start(), &mut out);
        from = whole.end();
        let Some(name) = c.get(2).map(|m| m.as_str().to_lowercase()) else { continue };
        out.push(if name != "br" && c.get(1).is_some_and(|slash| !slash.is_empty()) {
            Piece::Close(name)
        } else {
            Piece::Open { name, attributes: attributes(c.get(3).map_or("", |m| m.as_str())) }
        });
    }
    text(from, html.len(), &mut out);
    out
}

fn ended_by(tag: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match tag {
        "li" => (&["li"], &["ol", "ul"]),
        "dd" | "dt" => (&["dd", "dt"], &["dl"]),
        "td" | "th" => (&["td", "th"], &["table", "tr"]),
        "tr" => (&["tr"], &["table", "tbody", "tfoot", "thead"]),
        "tbody" | "tfoot" | "thead" => (&["tbody", "tfoot", "thead"], &["table"]),
        _ => (&[], &[]),
    }
}

struct Open<'a> {
    at: usize,
    name: &'a str,
}

struct Planner<'a> {
    plan: Plan<'a>,
    open: Vec<Open<'a>>,
}

impl<'a> Planner<'a> {
    fn end_above(&mut self, depth: usize, at: usize) {
        for tag in self.open.drain(depth..).rev() {
            if ENDS_BY_ITSELF.contains(&tag.name) {
                self.plan.steps[tag.at] = Step::Write;
                self.plan.closed_before[at].push(tag.name);
            }
        }
    }

    fn end_siblings(&mut self, name: &str, at: usize) {
        if BLOCK_TAGS.contains(&name) && self.open.last().is_some_and(|tag| tag.name == "p") {
            self.end_above(self.open.len() - 1, at);
        }
        let (ended, inside) = ended_by(name);
        if ended.is_empty() {
            return;
        }
        let from = self.open.iter().rposition(|tag| inside.contains(&tag.name)).map_or(0, |holder| holder + 1);
        if let Some(found) = self.open[from..].iter().position(|tag| ended.contains(&tag.name)) {
            self.end_above(from + found, at);
        }
    }

    fn close(&mut self, name: &str, at: usize) {
        let Some(depth) = self.open.iter().rposition(|tag| tag.name == name) else { return };
        self.end_above(depth + 1, at);
        if let Some(start) = self.open.pop() {
            self.plan.steps[start.at] = Step::Write;
            self.plan.steps[at] = Step::Write;
        }
    }

    fn has_its_table(&self, name: &str) -> bool {
        !TABLE_PARTS.contains(&name) || self.open.iter().any(|tag| tag.name == "table")
    }
}

pub fn plan<'a>(pieces: &[Option<&'a Piece>], place: Place) -> Plan<'a> {
    let steps = pieces
        .iter()
        .map(|piece| match piece {
            Some(Piece::Open { name, .. } | Piece::Close(name)) if BLOCK_TAGS.contains(&name.as_str()) || DROPPED_BLOCK_TAGS.contains(&name.as_str()) => Step::Space,
            _ => Step::Drop,
        })
        .collect();
    let mut planner = Planner { plan: Plan { steps, closed_before: vec![Vec::new(); pieces.len() + 1] }, open: Vec::new() };
    for (at, piece) in pieces.iter().enumerate() {
        match piece {
            Some(Piece::Open { name, .. }) if place.keeps(name) && planner.has_its_table(name) => {
                planner.end_siblings(name, at);
                if LONE_TAGS.contains(&name.as_str()) {
                    planner.plan.steps[at] = Step::Write;
                } else {
                    planner.open.push(Open { at, name });
                }
            }
            Some(Piece::Close(name)) => planner.close(name, at),
            _ => {}
        }
    }
    planner.end_above(0, pieces.len());
    planner.plan
}

pub fn kept_attribute(tag: &str, name: &str, value: &str) -> bool {
    match (tag, name) {
        (_, "id") => true,
        ("a", "href") => js_regex!(r"^(?:https?:|mailto:|note:|#)", "i").is_match(value),
        ("a" | "abbr" | "img", "title") | ("img", "alt") | ("details", "open") => true,
        ("img", "width" | "height") | ("td" | "th", "colspan" | "rowspan") | ("ol", "start") => js_regex!(r"^\d{1,5}%?$").is_match(value),
        _ => false,
    }
}
