use std::ops::Range;

use crate::js;
use crate::js::js_regex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MathSpan<'a> {
    pub end: usize,
    pub latex: &'a str,
    pub display: bool,
}

fn is_tex_blank(c: Option<&u8>) -> bool {
    matches!(c, Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0C))
}

fn is_digit(c: Option<&u8>) -> bool {
    c.is_some_and(u8::is_ascii_digit)
}

fn is_line_padding(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r')
}

fn blank_line_after(src: &[u8], newline: usize, max: usize) -> bool {
    for &c in &src[newline + 1..max] {
        if c == b'\n' {
            return true;
        }
        if !is_line_padding(c) {
            return false;
        }
    }
    true
}

struct Found {
    end: usize,
    latex: Range<usize>,
    display: bool,
}

fn inline_at(b: &[u8], pos: usize, max: usize) -> Option<Found> {
    let start = pos + 1;
    if start >= max || is_tex_blank(b.get(start)) {
        return None;
    }
    let mut i = start;
    while i < max {
        match b[i] {
            b'\n' => return None,
            b'\\' => {
                if b.get(i + 1) == Some(&b'\n') {
                    return None;
                }
                i += 2;
            }
            b'$' => {
                if is_tex_blank(b.get(i - 1)) || (i + 1 < max && is_digit(b.get(i + 1))) {
                    return None;
                }
                return Some(Found { end: i + 1, latex: start..i, display: false });
            }
            _ => i += 1,
        }
    }
    None
}

fn display_at(b: &[u8], pos: usize, max: usize) -> Option<Found> {
    let start = pos + 2;
    let mut i = start;
    while i < max {
        match b[i] {
            b'\n' => {
                if blank_line_after(b, i, max) {
                    return None;
                }
                i += 1;
            }
            b'\\' => i += 2,
            b'$' if b.get(i + 1) == Some(&b'$') && i + 1 < max => {
                if i == start {
                    return None;
                }
                return Some(Found { end: i + 2, latex: start..i, display: true });
            }
            _ => i += 1,
        }
    }
    None
}

fn found_at(b: &[u8], pos: usize, max: usize) -> Option<Found> {
    if b.get(pos) != Some(&b'$') {
        return None;
    }
    if b.get(pos + 1) == Some(&b'$') { display_at(b, pos, max) } else { inline_at(b, pos, max) }
}

pub fn math_at(src: &str, pos: usize, max: Option<usize>) -> Option<MathSpan<'_>> {
    let end = max.map_or(src.len(), |m| m.min(src.len()));
    found_at(src.as_bytes(), pos, end).map(|f| MathSpan { end: f.end, latex: &src[f.latex], display: f.display })
}

pub fn math_source(latex: &str, display: bool) -> String {
    if display { format!("$${latex}$$") } else { format!("${latex}$") }
}

fn code_span_end(b: &[u8], at: usize) -> usize {
    let run = b[at..].iter().take_while(|&&c| c == b'`').count();
    let mut i = at + run;
    while i < b.len() {
        if b[i] != b'`' {
            i += 1;
            continue;
        }
        let close = b[i..].iter().take_while(|&&c| c == b'`').count();
        if close == run {
            return i + close;
        }
        i += close;
    }
    at + run
}

enum Piece<'a> {
    Text(&'a str),
    Math(MathSpan<'a>),
}

fn each_math<'a>(s: &'a str, mut on: impl FnMut(Piece<'a>)) {
    let b = s.as_bytes();
    let mut from = 0;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'`' => i = code_span_end(b, i),
            b'\\' => {
                if b.get(i + 1) == Some(&b'$') {
                    on(Piece::Text(&s[from..i]));
                    from = i + 1;
                }
                i += 2;
            }
            b'$' => match math_at(s, i, None) {
                Some(span) => {
                    on(Piece::Text(&s[from..i]));
                    from = span.end;
                    i = span.end;
                    on(Piece::Math(span));
                }
                None => i += 1,
            },
            _ => i += 1,
        }
    }
    on(Piece::Text(&s[from..]));
}

pub fn math_as_text(md: &str, keep: bool) -> String {
    if !md.contains('$') {
        return md.to_owned();
    }
    let mut out = String::with_capacity(md.len());
    each_math(md, |piece| match piece {
        Piece::Text(text) => out.push_str(text),
        Piece::Math(span) if keep => out.push_str(js::trim(&js::collapse_space(span.latex))),
        Piece::Math(_) => {}
    });
    out
}

pub fn has_math(md: &str) -> bool {
    if !md.contains('$') {
        return false;
    }
    let mut found = false;
    each_math(md, |piece| found |= matches!(piece, Piece::Math(_)));
    found
}

pub type AtomEnd<'a> = Option<&'a dyn Fn(usize) -> Option<usize>>;

fn dollars_outside_atoms(markdown: &str, atom_end: AtomEnd<'_>) -> Vec<usize> {
    let mut at = Vec::new();
    if !markdown.contains('$') {
        return at;
    }
    let b = markdown.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if markdown.is_char_boundary(i)
            && let Some(skip) = atom_end.and_then(|f| f(i))
            && skip > i
        {
            i = skip;
            continue;
        }
        match b[i] {
            b'\\' => i += 2,
            b'$' => {
                at.push(i);
                i += 1;
            }
            _ => i += 1,
        }
    }
    at
}

pub fn math_openers(markdown: &str, atom_end: AtomEnd<'_>) -> Vec<usize> {
    let b = markdown.as_bytes();
    dollars_outside_atoms(markdown, atom_end).into_iter().filter(|&at| found_at(b, at, b.len()).is_some()).collect()
}

fn after_odd_backslashes(b: &[u8]) -> Vec<bool> {
    let mut out = vec![false; b.len() + 2];
    let mut run = 0_usize;
    for (i, &c) in b.iter().enumerate() {
        out[i] = run % 2 == 1;
        run = if c == b'\\' { run + 1 } else { 0 };
    }
    out
}

struct Sweep<'a> {
    b: &'a [u8],
    backslashed: Vec<bool>,
    escaped: Vec<bool>,
    inline_stop: Vec<usize>,
    display_stop: Vec<usize>,
}

impl Sweep<'_> {
    fn is_open_dollar(&self, i: usize) -> bool {
        self.b.get(i) == Some(&b'$') && !self.backslashed[i] && !self.escaped[i]
    }

    fn opens(&self, at: usize) -> bool {
        let n = self.b.len();
        if self.is_open_dollar(at + 1) {
            let stop = self.display_stop[at + 2];
            return stop < n && self.b[stop] == b'$' && stop != at + 2;
        }
        let stop = self.inline_stop[at + 1];
        !is_tex_blank(self.b.get(at + 1)) && stop < n && self.b[stop] == b'$' && !is_tex_blank(self.b.get(stop - 1)) && !is_digit(self.b.get(stop + 1))
    }
}

pub fn escape_math_openers(markdown: &str, atom_end: AtomEnd<'_>) -> String {
    let dollars = dollars_outside_atoms(markdown, atom_end);
    if dollars.is_empty() {
        return markdown.to_owned();
    }
    let b = markdown.as_bytes();
    let n = b.len();
    let mut candidate = vec![false; n + 2];
    for &at in &dollars {
        candidate[at] = true;
    }
    let mut sweep = Sweep { b, backslashed: after_odd_backslashes(b), escaped: vec![false; n + 2], inline_stop: vec![n; n + 2], display_stop: vec![n; n + 2] };
    let mut blank_line_follows = true;
    for i in (0..n).rev() {
        if candidate[i] && sweep.opens(i) {
            sweep.escaped[i] = true;
        }
        let c = b[i];
        let blank_line_ends_here = c == b'\n' && !sweep.backslashed[i] && blank_line_follows;
        let open_dollar = sweep.is_open_dollar(i);
        sweep.inline_stop[i] = if c == b'\n' || open_dollar { i } else { sweep.inline_stop[i + 1] };
        sweep.display_stop[i] = if blank_line_ends_here || (open_dollar && sweep.is_open_dollar(i + 1)) { i } else { sweep.display_stop[i + 1] };
        blank_line_follows = c == b'\n' || (is_line_padding(c) && blank_line_follows);
    }
    let mut out = String::with_capacity(n + dollars.len());
    let mut from = 0;
    for &at in dollars.iter().filter(|&&at| sweep.escaped[at]) {
        out.push_str(&markdown[from..at]);
        out.push('\\');
        from = at;
    }
    out.push_str(&markdown[from..]);
    out
}

fn escape_dollars(latex: &str, pair: bool) -> String {
    let b = latex.as_bytes();
    let mut out = String::with_capacity(latex.len());
    let mut from = 0;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'$' if !pair || b.get(i + 1) == Some(&b'$') => {
                out.push_str(&latex[from..i]);
                out.push_str("\\$");
                i += 1;
                from = i;
            }
            _ => i += 1,
        }
    }
    out.push_str(&latex[from.min(latex.len())..]);
    out
}

fn without_blank_lines(s: &str) -> String {
    js_regex!(r"\n(?:[ \t]*\n)+").replace_all(&s.replace('\r', ""), "\n").into_owned()
}

pub fn inline_latex_for_saving(latex: &str) -> String {
    let joined = js_regex!(r"\s*\n\s*").replace_all(latex, " ");
    let mut s = escape_dollars(js::trim(&joined), false);
    let trailing = s.len() - s.trim_end_matches('\\').len();
    if trailing % 2 == 1 {
        s.pop();
        s.truncate(js::trim_end(&s).len());
    }
    s
}

pub fn display_latex_for_saving(latex: &str) -> String {
    escape_dollars(&without_blank_lines(latex), true)
}

pub fn block_latex_for_saving(latex: &str) -> String {
    let s = display_latex_for_saving(&js_regex!(r"^[ \t]*(?:\r?\n)+|(?:\r?\n)+[ \t]*$").replace_all(latex, ""));
    if js::trim(&s).is_empty() { "\n".to_owned() } else { format!("\n{s}\n") }
}

pub fn formula_error_text(message: &str) -> String {
    let s = js_regex!(r"^KaTeX parse error:\s*").replace(message, "");
    let s = js_regex!(r" at (?:position \d+|end of input):[\s\S]*$").replace(&s, "");
    let s = js::trim(&s);
    if s.is_empty() { "This formula has a mistake.".to_owned() } else { s.to_owned() }
}
