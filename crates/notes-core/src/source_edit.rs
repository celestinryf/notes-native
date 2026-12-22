use std::ops::Range;

use crate::front_matter::read_front_matter;
use crate::js::{self, js_regex};

pub const FRONT_MATTER_LOOKAHEAD: usize = 4000;
pub const INDENT: &str = "  ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub selection: Range<usize>,
}

impl Edit {
    pub fn apply(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len() + self.text.len());
        out.push_str(&text[..self.range.start]);
        out.push_str(&self.text);
        out.push_str(&text[self.range.end..]);
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub line: usize,
    pub col: usize,
}

fn ordered(selection: &Range<usize>) -> (usize, usize) {
    (selection.start.min(selection.end), selection.start.max(selection.end))
}

fn line_start(text: &str, at: usize) -> usize {
    if at == 0 {
        return usize::from(text.starts_with('\n'));
    }
    text[..at].rfind('\n').map_or(0, |nl| nl + 1)
}

pub fn wrap_selection(text: &str, selection: &Range<usize>, before: &str, after: &str) -> Edit {
    let (s, e) = ordered(selection);
    let selected = &text[s..e];
    let open = s.checked_sub(before.len()).and_then(|from| text.get(from..s)) == Some(before);
    let close = text.get(e..e + after.len()) == Some(after);
    if open && close {
        let from = s - before.len();
        return Edit { range: from..e + after.len(), text: selected.to_owned(), selection: from..from + selected.len() };
    }
    let start = s + before.len();
    Edit { range: s..e, text: format!("{before}{selected}{after}"), selection: start..start + selected.len() }
}

pub fn indent(selection: &Range<usize>) -> Edit {
    let (s, e) = ordered(selection);
    let caret = s + INDENT.len();
    Edit { range: s..e, text: INDENT.to_owned(), selection: caret..caret }
}

pub fn outdent(text: &str, selection: &Range<usize>) -> Option<Edit> {
    let (s, _) = ordered(selection);
    let start = line_start(text, s);
    let found = js_regex!(r"^( {1,2}|\t)").find(&text[start..])?;
    let caret = start.max(s.saturating_sub(found.len()));
    Some(Edit { range: start..start + found.len(), text: String::new(), selection: caret..caret })
}

pub fn continue_list(text: &str, selection: &Range<usize>) -> Option<Edit> {
    let (s, e) = ordered(selection);
    let start = line_start(text, s);
    let line = text.get(start..s).unwrap_or("");
    let caps = js_regex!(r"^(\s*)([-*+]|\d+[.)])\s(\[[ xX]\]\s)?(.*)$").captures(line)?;
    let lead = caps.get(1).map_or("", |m| m.as_str());
    let mark = caps.get(2).map_or("", |m| m.as_str());
    let task = caps.get(3).is_some();
    let rest = caps.get(4).map_or("", |m| m.as_str());
    if js::trim(rest).is_empty() {
        return Some(Edit { range: start..s, text: String::new(), selection: start..start });
    }
    let inserted = format!("\n{lead}{} {}", next_marker(mark), if task { "[ ] " } else { "" });
    let caret = s + inserted.len();
    Some(Edit { range: s..e, text: inserted, selection: caret..caret })
}

fn next_marker(mark: &str) -> String {
    let digits = mark.trim_end_matches(['.', ')']);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return mark.to_owned();
    }
    let n: f64 = digits.parse().unwrap_or(f64::INFINITY);
    format!("{}{}", js_integer_text(n + 1.0), &mark[digits.len()..])
}

fn js_integer_text(n: f64) -> String {
    if n.is_infinite() {
        return "Infinity".to_owned();
    }
    let shortest = format!("{n:e}");
    let (mantissa, exponent) = shortest.split_once('e').unwrap_or((&shortest, "0"));
    let exponent: usize = exponent.parse().unwrap_or(0);
    let digits = mantissa.replace('.', "");
    if exponent < 21 {
        let mut out = digits;
        while out.len() <= exponent {
            out.push('0');
        }
        return out;
    }
    format!("{mantissa}e+{exponent}")
}

pub fn front_matter_lines(text: &str) -> usize {
    let Some(front) = read_front_matter(js::prefix16(text, FRONT_MATTER_LOOKAHEAD)) else { return 0 };
    (front.inner.len() + 2).min(text.split('\n').count())
}

pub fn position(text: &str, head: usize) -> Position {
    let start = text[..head].rfind('\n').map_or(0, |nl| nl + 1);
    Position { line: text[..start].matches('\n').count() + 1, col: js::len16(&text[start..head]) + 1 }
}
