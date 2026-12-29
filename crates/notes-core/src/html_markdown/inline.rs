use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;

use crate::js::js_regex;
use crate::live_edit::LINE_BREAK;
use crate::markdown::emphasis::{is_punct, is_space};
use crate::markdown::{self, BlockKind, Inline, InlineKind};
use crate::math::math_at;

use super::model::{Link, Piece, Style, What, joined};

const CELL_BREAK: &str = "<br>";
const PICTURE: &str = "\u{FFFC}";
const UNREAD: &str = "\u{FFFF}";
const LONGEST_CHECKED: usize = 100_000;
const MANY_DOLLARS: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Line,
    Heading,
    Cell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Bold,
    Italic,
    Strike,
}

const MARKS: [Mark; 3] = [Mark::Bold, Mark::Italic, Mark::Strike];
const KEPT_MARKS: [&[Mark]; 3] = [&MARKS, &[Mark::Bold], &[]];

impl Mark {
    fn delimiter(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Strike => "~~",
        }
    }

    fn on(self, style: &Style) -> bool {
        match self {
            Self::Bold => style.bold,
            Self::Italic => style.italic,
            Self::Strike => style.strike,
        }
    }

    fn clear(self, style: &mut Style) {
        match self {
            Self::Bold => style.bold = false,
            Self::Italic => style.italic = false,
            Self::Strike => style.strike = false,
        }
    }
}

fn without(mark: Mark, piece: &Piece, text: &str) -> Piece {
    let mut style = piece.style.clone();
    mark.clear(&mut style);
    Piece { what: What::Text(text.to_owned()), style }
}

fn edge_char(piece: Option<&Piece>, last: bool) -> char {
    match piece {
        None => ' ',
        Some(piece) if piece.style.code || piece.style.link.is_some() => '`',
        Some(Piece { what: What::Text(text), .. }) => (if last { text.chars().next_back() } else { text.chars().next() }).unwrap_or(' '),
        Some(Piece { what: What::Break, .. }) => ' ',
        Some(Piece { what: What::Image { .. }, .. }) => '!',
    }
}

fn held_text(piece: &Piece) -> Option<&str> {
    match &piece.what {
        What::Text(text) if !piece.style.code => Some(text),
        _ => None,
    }
}

fn stands(edge: char, beside: char) -> bool {
    !is_space(edge) && (!is_punct(edge) || is_space(beside) || is_punct(beside))
}

fn shrink(run: &mut VecDeque<Piece>, mark: Mark, from_end: bool, beside: Option<&Piece>) -> Vec<Piece> {
    let mut freed: Vec<Piece> = Vec::new();
    while let Some(edge) = if from_end { run.back() } else { run.front() } {
        let next = edge_char(freed.last().or(beside), !from_end);
        if stands(edge_char(Some(edge), from_end), next) {
            break;
        }
        let Some(mut edge) = (if from_end { run.pop_back() } else { run.pop_front() }) else { break };
        let split = held_text(&edge).filter(|_| edge.style.link.is_none()).and_then(|text| {
            let c = if from_end { text.chars().next_back()? } else { text.chars().next()? };
            let at = if from_end { text.len() - c.len_utf8() } else { c.len_utf8() };
            let (a, b) = text.split_at(at);
            let (kept, off) = if from_end { (a, b) } else { (b, a) };
            (!kept.is_empty()).then(|| (kept.to_owned(), without(mark, &edge, off)))
        });
        match split {
            Some((kept, off)) => {
                let kept = Piece { what: What::Text(kept), style: edge.style.clone() };
                if from_end {
                    run.push_back(kept)
                } else {
                    run.push_front(kept)
                }
                freed.push(off);
            }
            None => {
                mark.clear(&mut edge.style);
                freed.push(edge);
            }
        }
    }
    freed
}

fn fit(pieces: Vec<Piece>, mark: Mark) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::with_capacity(pieces.len());
    let mut rest = pieces.into_iter().peekable();
    while let Some(piece) = rest.next() {
        if !mark.on(&piece.style) {
            out.push(piece);
            continue;
        }
        let mut run = VecDeque::from([piece]);
        while let Some(next) = rest.next_if(|p| mark.on(&p.style)) {
            run.push_back(next);
        }
        let before = shrink(&mut run, mark, false, out.last());
        out.extend(before);
        let after = shrink(&mut run, mark, true, rest.peek());
        out.extend(run);
        out.extend(after.into_iter().rev());
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Text { text: String, label: bool },
    Markup(String),
    Break,
}

fn address(href: &str, place: Place) -> String {
    let balanced = parens_match(href);
    let mut out = String::with_capacity(href.len());
    for (at, c) in href.char_indices() {
        match c {
            '&' if starts_entity(&href[at..]) => out.push_str("\\&"),
            '\\' => out.push_str("%5C"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '`' => out.push_str("%60"),
            '|' if place == Place::Cell => out.push_str("%7C"),
            '(' | ')' if !balanced => out.extend(['\\', c]),
            c if c.is_whitespace() || c.is_control() => {
                let mut buf = [0u8; 4];
                out.extend(c.encode_utf8(&mut buf).bytes().map(|b| format!("%{b:02X}")));
            }
            c => out.push(c),
        }
    }
    out
}

fn parens_match(href: &str) -> bool {
    let mut depth = 0i32;
    for c in href.chars() {
        depth += i32::from(c == '(') - i32::from(c == ')');
        if !(0..=8).contains(&depth) {
            return false;
        }
    }
    depth == 0
}

fn title_part(title: &str, place: Place) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return String::new();
    }
    let mut out = String::from(" \"");
    for c in title.chars() {
        if matches!(c, '"' | '\\' | '`' | '&' | '<' | '$') || (c == '|' && place == Place::Cell) {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

fn code_span(code: &str, place: Place) -> String {
    let longest = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let ticks = "`".repeat(longest + 1);
    let pad = if code.starts_with('`') || code.ends_with('`') { " " } else { "" };
    let span = format!("{ticks}{pad}{code}{pad}{ticks}");
    if place == Place::Cell { span.replace('|', "\\|") } else { span }
}

struct Ends {
    marks: Vec<[usize; 3]>,
    links: Vec<usize>,
}

impl Ends {
    fn of(pieces: &[Piece]) -> Self {
        let mut marks = vec![[0; 3]; pieces.len()];
        let mut links = vec![0; pieces.len()];
        let mut ends = [None; 3];
        for (at, piece) in pieces.iter().enumerate().rev() {
            for (slot, mark) in MARKS.into_iter().enumerate() {
                if mark.on(&piece.style) {
                    ends[slot].get_or_insert(at + 1);
                } else {
                    ends[slot] = None;
                }
                marks[at][slot] = ends[slot].unwrap_or(at);
            }
            let goes_on = pieces.get(at + 1).is_some_and(|next| same_link(&next.style.link, &piece.style.link));
            links[at] = if goes_on { links[at + 1] } else { at + 1 };
        }
        Self { marks, links }
    }
}

fn same_link(a: &Option<Rc<Link>>, b: &Option<Rc<Link>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a == b,
        (None, None) => true,
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Open {
    Mark(Mark, usize),
    Link(Rc<Link>, usize),
}

impl Open {
    fn end(&self) -> usize {
        match self {
            Self::Mark(_, end) | Self::Link(_, end) => *end,
        }
    }
}

struct Writer {
    ends: Ends,
    tokens: Vec<Token>,
    open: Vec<Open>,
    place: Place,
}

impl Writer {
    fn markup(&mut self, text: &str) {
        match self.tokens.last_mut() {
            Some(Token::Markup(held)) => held.push_str(text),
            _ => self.tokens.push(Token::Markup(text.to_owned())),
        }
    }

    fn text(&mut self, added: &str, in_link: bool) {
        match self.tokens.last_mut() {
            Some(Token::Text { text, label }) if *label == in_link => text.push_str(added),
            _ => self.tokens.push(Token::Text { text: added.to_owned(), label: in_link }),
        }
    }

    fn close(&mut self, open: Open) {
        match open {
            Open::Mark(mark, _) => self.markup(mark.delimiter()),
            Open::Link(link, _) => {
                let end = format!("]({}{})", address(&link.href, self.place), title_part(&link.title, self.place));
                self.markup(&end);
            }
        }
    }

    fn close_until(&mut self, at: usize) {
        while self.open.iter().any(|open| open.end() <= at) {
            if let Some(open) = self.open.pop() {
                self.close(open);
            }
        }
    }

    fn start(&mut self, piece: &Piece, at: usize) {
        let mut marks: Vec<Open> = MARKS.into_iter().zip(self.ends.marks[at]).filter(|(m, _)| m.on(&piece.style)).map(|(m, end)| Open::Mark(m, end)).collect();
        let link = piece.style.link.clone().map(|link| Open::Link(link, self.ends.links[at]));
        if let Some(link) = link.filter(|link| !self.open.contains(link)) {
            while self.open.last().is_some_and(|open| open.end() < link.end()) {
                if let Some(open) = self.open.pop() {
                    self.close(open);
                }
            }
            marks.push(link);
        }
        marks.retain(|m| !self.open.iter().any(|o| matches!((o, m), (Open::Mark(a, _), Open::Mark(b, _)) if a == b)));
        marks.sort_by_key(|m| std::cmp::Reverse(m.end()));
        for open in marks {
            self.markup(match &open {
                Open::Mark(mark, _) => mark.delimiter(),
                Open::Link(..) => "[",
            });
            self.open.push(open);
        }
    }
}

fn tokens(pieces: &[Piece], place: Place) -> Vec<Token> {
    let mut writer = Writer { ends: Ends::of(pieces), tokens: Vec::new(), open: Vec::new(), place };
    for (at, piece) in pieces.iter().enumerate() {
        writer.close_until(at);
        if piece.is_break() {
            writer.tokens.push(Token::Break);
            continue;
        }
        writer.start(piece, at);
        match &piece.what {
            What::Text(text) if piece.style.code => {
                let span = code_span(text, place);
                writer.markup(&span);
            }
            What::Text(text) => writer.text(text, piece.style.link.is_some()),
            What::Image { src, alt, title } => {
                let image = format!("![{}]({}{})", escaped_alt(alt, place), address(src, place), title_part(title, place));
                writer.markup(&image);
            }
            What::Break => {}
        }
    }
    writer.close_until(pieces.len());
    writer.tokens
}

fn escaped_alt(text: &str, place: Place) -> String {
    let mut out = String::with_capacity(text.len());
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let around = Around { before: Some('['), after: Some(']'), place, label: true, link_later: false };
    escape(&text, &around, &mut out);
    out
}

#[derive(Debug, Clone, Copy)]
struct Around {
    before: Option<char>,
    after: Option<char>,
    place: Place,
    label: bool,
    link_later: bool,
}

fn starts_entity(rest: &str) -> bool {
    js_regex!(r"^&(?:#[xX]?[0-9a-fA-F]+|[A-Za-z][A-Za-z0-9]*);").is_match(rest)
}

fn line_mark(line: &str, ends: bool) -> Option<usize> {
    let found = if ends {
        js_regex!(r"^(?:#{1,6}|[-+*]|\d{1,9}[.)])(?:[ \t]|$)|^>|^(?:[-*_][ \t]*){3,}$|^(?:=+|-+)[ \t]*$|^\[[ xX]\] |^[|:][ \t|:-]*-[ \t|:-]*$|^-[ \t|:-]*[|:][ \t|:-]*$")
            .find(line)?
    } else {
        js_regex!(r"^(?:#{1,6}|[-+*]|\d{1,9}[.)])[ \t]|^>|^\[[ xX]\] ").find(line)?
    };
    let digits = found.as_str().bytes().take_while(u8::is_ascii_digit).count();
    Some(digits)
}

fn last_link_like(text: &str, after: Option<char>) -> Option<usize> {
    if text.ends_with(']') && matches!(after, Some('[' | '(')) {
        return Some(text.len() - 1);
    }
    ["](", "][", "]:"].iter().filter_map(|pair| text.rfind(pair)).max()
}

fn escape(text: &str, around: &Around, out: &mut String) {
    let line = if around.before.is_none() && around.place == Place::Line { line_mark(text, around.after.is_none()) } else { None };
    let closing = if around.place == Place::Heading && around.after.is_none() {
        let kept = text.trim_end_matches('#');
        (kept.len() < text.len() && (kept.is_empty() || kept.ends_with(' '))).then_some(kept.len())
    } else {
        None
    };
    let link_like = if around.link_later { text.len() } else { last_link_like(text, around.after).unwrap_or(0) };
    let mut run: Option<(char, bool)> = None;
    let mut before = around.before;
    for (at, c) in text.char_indices() {
        let rest = &text[at..];
        let after = rest[c.len_utf8()..].chars().next().or(around.after);
        let needed = match c {
            '*' | '_' => match run {
                Some((held, needed)) if held == c => needed,
                _ => {
                    let past = rest.trim_start_matches(c).chars().next().or(around.after).unwrap_or(' ');
                    let left = before.unwrap_or(' ');
                    let spaced = is_space(left) && is_space(past);
                    let word = |c: char| !is_space(c) && !is_punct(c);
                    let needed = !(spaced || (c == '_' && word(left) && word(past)));
                    run = Some((c, needed));
                    needed
                }
            },
            '\\' => after.is_none_or(|next| next.is_ascii_punctuation() || next == '\n'),
            '`' => true,
            '~' => before == Some('~') || after == Some('~'),
            '[' => around.label || after == Some('[') || at < link_like,
            ']' => around.label,
            '!' => rest.len() == 1 && after == Some('['),
            '<' => after.is_some_and(|next| next.is_ascii_alphabetic() || matches!(next, '/' | '!' | '?')),
            '&' => starts_entity(rest),
            '|' => around.place == Place::Cell,
            '$' => around.label,
            _ => false,
        };
        if !matches!(c, '*' | '_') {
            run = None;
        }
        if needed || line == Some(at) || closing == Some(at) {
            out.push('\\');
        }
        out.push(c);
        before = Some(c);
    }
}

fn written(tokens: &[Token], place: Place) -> String {
    let mut out = String::new();
    let mut texts: Vec<Range<usize>> = Vec::new();
    let first_char = |token: Option<&Token>| match token {
        Some(Token::Markup(markup)) => markup.chars().next(),
        _ => None,
    };
    let mut link_later = vec![false; tokens.len()];
    for (i, pair) in tokens.windows(2).enumerate().rev() {
        let after = first_char(tokens.get(i + 2));
        link_later[i] = link_later[i + 1] || matches!(&pair[1], Token::Text { text, .. } if last_link_like(text, after).is_some());
    }
    for (i, token) in tokens.iter().enumerate() {
        match token {
            Token::Markup(markup) => out.push_str(markup),
            Token::Break => out.push_str(if place == Place::Cell { CELL_BREAK } else { LINE_BREAK }),
            Token::Text { text, label } => {
                let before = match i.checked_sub(1).map(|i| &tokens[i]) {
                    Some(Token::Markup(markup)) => markup.chars().next_back(),
                    _ => None,
                };
                let after = first_char(tokens.get(i + 1));
                let start = out.len();
                escape(text, &Around { before, after, place, label: *label, link_later: link_later[i] }, &mut out);
                texts.push(start..out.len());
            }
        }
    }
    keep_dollars(&mut out, &texts);
    out
}

fn keep_dollars(written: &mut String, texts: &[Range<usize>]) {
    let dollars: Vec<usize> = texts.iter().flat_map(|text| written[text.clone()].match_indices('$').map(|(at, _)| text.start + at).collect::<Vec<_>>()).collect();
    if dollars.len() > MANY_DOLLARS {
        let mut out = String::with_capacity(written.len() + dollars.len());
        let mut from = 0;
        for at in dollars {
            out.push_str(&written[from..at]);
            out.push('\\');
            from = at;
        }
        out.push_str(&written[from..]);
        *written = out;
        return;
    }
    for at in dollars.into_iter().rev() {
        let escaped = written[..at].bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1;
        if !escaped && math_at(written, at, None).is_some() {
            written.insert(at, '\\');
        }
    }
}

type Read = Vec<(String, [bool; 5])>;

fn add_read(out: &mut Read, text: &str, style: [bool; 5]) {
    match out.last_mut() {
        Some((held, before)) if *before == style => held.push_str(text),
        _ if text.is_empty() => {}
        _ => out.push((text.to_owned(), style)),
    }
}

fn read_inlines(inlines: &[Inline], style: [bool; 5], out: &mut Read) {
    let with = |slot: usize| {
        let mut style = style;
        style[slot] = true;
        style
    };
    for inline in inlines {
        match &inline.kind {
            InlineKind::Text { text } => add_read(out, text, style),
            InlineKind::Strong => read_inlines(&inline.children, with(0), out),
            InlineKind::Emphasis => read_inlines(&inline.children, with(1), out),
            InlineKind::Strike => read_inlines(&inline.children, with(2), out),
            InlineKind::Code { code } => add_read(out, code, with(3)),
            InlineKind::Link { .. } => read_inlines(&inline.children, with(4), out),
            InlineKind::Image { .. } => add_read(out, PICTURE, style),
            InlineKind::HardBreak => add_read(out, "\n", [false; 5]),
            InlineKind::Html { html } if html == CELL_BREAK => add_read(out, "\n", [false; 5]),
            InlineKind::EscapedDollar => add_read(out, "$", style),
            _ => add_read(out, UNREAD, style),
        }
    }
}

fn reads_back(written: &str, pieces: &[Piece], place: Place) -> bool {
    let blocks = match place {
        Place::Line => markdown::parse(written),
        Place::Heading => markdown::parse(&format!("# {written}")),
        Place::Cell => markdown::parse(&format!("# {}", written.replace("\\|", "|"))),
    };
    let [block] = blocks.as_slice() else { return false };
    if !matches!(block.kind, BlockKind::Paragraph | BlockKind::Heading { .. }) {
        return false;
    }
    let mut wanted = Read::new();
    for piece in pieces {
        let s = &piece.style;
        let style = [s.bold, s.italic, s.strike, s.code, s.link.is_some()];
        match &piece.what {
            What::Text(text) => add_read(&mut wanted, text, style),
            What::Break => add_read(&mut wanted, "\n", [false; 5]),
            What::Image { .. } => add_read(&mut wanted, PICTURE, style),
        }
    }
    let mut read = Read::new();
    read_inlines(&block.inlines, [false; 5], &mut read);
    let settled = |runs: Read| -> Read {
        let mut out = Read::new();
        for (text, style) in runs {
            for part in text.split_inclusive('\n') {
                let line = part.trim_end_matches('\n');
                add_read(&mut out, line, style);
                if line.len() < part.len() {
                    add_read(&mut out, "\n", [false; 5]);
                }
            }
        }
        out
    };
    settled(read) == settled(wanted)
}

pub fn write(pieces: &[Piece], place: Place) -> String {
    let marked = pieces.iter().any(|p| MARKS.iter().any(|m| m.on(&p.style)));
    if !marked {
        return written(&tokens(pieces, place), place);
    }
    for kept in KEPT_MARKS {
        let mut fitted = pieces.to_vec();
        for mark in MARKS {
            if kept.contains(&mark) {
                fitted = fit(fitted, mark);
            } else {
                fitted.iter_mut().for_each(|p| mark.clear(&mut p.style));
            }
        }
        let fitted = joined(fitted);
        let out = written(&tokens(&fitted, place), place);
        if kept.is_empty() || out.len() > LONGEST_CHECKED || reads_back(&out, &fitted, place) {
            return out;
        }
    }
    String::new()
}
