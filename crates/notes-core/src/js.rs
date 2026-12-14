use std::borrow::Cow;
use std::fmt::Write as _;

const SPACE_CHARS: [char; 25] = [
    '\t', '\n', '\u{B}', '\u{C}', '\r', ' ', '\u{A0}', '\u{1680}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}', '\u{2004}', '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}',
    '\u{2009}', '\u{200A}', '\u{2028}', '\u{2029}', '\u{202F}', '\u{205F}', '\u{3000}', '\u{FEFF}',
];
const LINE_END_CHARS: [char; 4] = ['\n', '\r', '\u{2028}', '\u{2029}'];
const WORD_CLASS: &str = "A-Za-z0-9_";

pub fn is_space(c: char) -> bool {
    SPACE_CHARS.contains(&c)
}

pub(crate) fn is_line_end(c: char) -> bool {
    LINE_END_CHARS.contains(&c)
}

pub fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

pub(crate) fn trim_end(s: &str) -> &str {
    s.trim_end_matches(is_space)
}

pub fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}

pub fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub fn from_units(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

pub fn index_of(hay: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(from.min(hay.len()));
    }
    if needle.len() > hay.len() {
        return None;
    }
    (from..=hay.len() - needle.len()).find(|&at| hay[at..at + needle.len()] == *needle)
}

pub fn prefix16(s: &str, max_units: usize) -> &str {
    let mut used = 0;
    for (at, c) in s.char_indices() {
        used += c.len_utf16();
        if used > max_units {
            return &s[..at];
        }
    }
    s
}

pub fn chunks16(s: &str, max_units: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut used = 0;
    for (at, c) in s.char_indices() {
        if used + c.len_utf16() > max_units && at > start {
            out.push(&s[start..at]);
            start = at;
            used = 0;
        }
        used += c.len_utf16();
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

pub fn decode_uri_component(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = bytes.get(at + 1..at + 3)?;
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex4(chars: &mut std::str::Chars<'_>) -> Option<u32> {
    let digits: String = chars.by_ref().take(4).collect();
    if digits.len() != 4 || !digits.bytes().all(|d| d.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(&digits, 16).ok()
}

pub fn json_string(literal: &str) -> Option<String> {
    let inner = literal.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    let mut high: Option<u32> = None;
    while let Some(c) = chars.next() {
        let unit = match c {
            '"' | '\u{0}'..='\u{1F}' => return None,
            '\\' => match chars.next()? {
                '"' => Some('"'),
                '\\' => Some('\\'),
                '/' => Some('/'),
                'b' => Some('\u{8}'),
                'f' => Some('\u{C}'),
                'n' => Some('\n'),
                'r' => Some('\r'),
                't' => Some('\t'),
                'u' => {
                    let code = hex4(&mut chars)?;
                    if (0xD800..0xDC00).contains(&code) {
                        if high.replace(code).is_some() {
                            out.push('\u{FFFD}');
                        }
                        continue;
                    }
                    if (0xDC00..0xE000).contains(&code) {
                        match high.take() {
                            Some(h) => out.push(char::from_u32(0x10000 + ((h - 0xD800) << 10) + (code - 0xDC00)).unwrap_or('\u{FFFD}')),
                            None => out.push('\u{FFFD}'),
                        }
                        continue;
                    }
                    char::from_u32(code)
                }
                _ => return None,
            },
            other => Some(other),
        };
        if high.take().is_some() {
            out.push('\u{FFFD}');
        }
        out.extend(unit);
    }
    if high.is_some() {
        out.push('\u{FFFD}');
    }
    Some(out)
}

#[derive(Clone, Copy)]
struct Flags {
    ascii_case: bool,
    unicode_case: bool,
    unicode: bool,
    multiline: bool,
}

impl Flags {
    fn parse(flags: &str) -> Self {
        if let Some(bad) = flags.chars().find(|c| !matches!(c, 'i' | 'm' | 'u')) {
            panic!("unsupported regex flag {bad:?} in {flags:?}");
        }
        assert!(flags.chars().enumerate().all(|(i, c)| !flags[..i].contains(c)), "a regex flag is repeated in {flags:?}");
        let insensitive = flags.contains('i');
        let unicode = flags.contains('u');
        Self { ascii_case: insensitive && !unicode, unicode_case: insensitive && unicode, unicode, multiline: flags.contains('m') }
    }
}

fn class_of(chars: &[char]) -> String {
    chars.iter().map(|&c| hex_char(c)).collect()
}

fn hex_char(c: char) -> String {
    format!("\\x{{{:X}}}", u32::from(c))
}

enum Atom {
    Char(char),
    Raw(String),
}

struct Translator<'a> {
    chars: Vec<char>,
    at: usize,
    flags: Flags,
    source: &'a str,
    space: String,
    line_end: String,
}

impl Translator<'_> {
    fn next(&mut self) -> Option<char> {
        let c = self.chars.get(self.at).copied();
        self.at += 1;
        c
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    fn hex(&mut self, digits: usize) -> Option<char> {
        let text: String = self.chars.get(self.at..self.at + digits)?.iter().collect();
        let code = u32::from_str_radix(&text, 16).ok().filter(|_| text.chars().all(|d| d.is_ascii_hexdigit()))?;
        let c = char::from_u32(code).unwrap_or_else(|| panic!("half of a surrogate pair cannot be matched in Rust; rewrite {:?}", self.source));
        self.at += digits;
        Some(c)
    }

    fn escape(&mut self, in_class: bool) -> Atom {
        let Some(next) = self.next() else { panic!("a pattern cannot end in a backslash: {:?}", self.source) };
        let class = |body: &str, negated: bool| Atom::Raw(format!("[{}{body}]", if negated { "^" } else { "" }));
        match next {
            'u' if self.flags.unicode && self.peek(0) == Some('{') => Atom::Char(self.code_point()),
            'u' | 'x' if self.flags.unicode => {
                let digits = if next == 'u' { 4 } else { 2 };
                Atom::Char(self.hex(digits).unwrap_or_else(|| panic!("\\{next} needs {digits} hex digits with the u flag in {:?}", self.source)))
            }
            'u' => self.hex(4).map_or(Atom::Char('u'), Atom::Char),
            'x' => self.hex(2).map_or(Atom::Char('x'), Atom::Char),
            'p' | 'P' if self.flags.unicode && self.peek(0) == Some('{') => {
                let mut raw = format!("\\{next}");
                let mut closed = false;
                while let Some(c) = self.next() {
                    raw.push(c);
                    if c == '}' {
                        closed = true;
                        break;
                    }
                }
                assert!(closed, "a Unicode property is never closed in {:?}", self.source);
                Atom::Raw(raw)
            }
            's' => class(&self.space, false),
            'S' => class(&self.space, true),
            'd' => class("0-9", false),
            'D' => class("0-9", true),
            'w' => class(WORD_CLASS, false),
            'W' => class(WORD_CLASS, true),
            'b' if in_class => Atom::Char('\u{8}'),
            'b' => Atom::Raw(r"(?-u:\b)".to_owned()),
            'B' if in_class && !self.flags.unicode => Atom::Char('B'),
            'B' if in_class => panic!("\\B inside a class is refused with the u flag in {:?}", self.source),
            'B' => Atom::Raw(r"(?-u:\B)".to_owned()),
            'n' => Atom::Char('\n'),
            'r' => Atom::Char('\r'),
            't' => Atom::Char('\t'),
            'f' => Atom::Char('\u{C}'),
            'v' => Atom::Char('\u{B}'),
            '0' if !self.peek(0).is_some_and(|d| d.is_ascii_digit()) => Atom::Char('\u{0}'),
            other if other.is_ascii_alphanumeric() => panic!("unsupported escape \\{other} in {:?}", self.source),
            other if self.flags.unicode && !("^$\\.*+?()[]{}|/".contains(other) || (in_class && other == '-')) => {
                panic!("\\{other} is not an escape JavaScript allows with the u flag in {:?}", self.source)
            }
            other => Atom::Char(other),
        }
    }

    fn code_point(&mut self) -> char {
        self.at += 1;
        let mut digits = String::new();
        while let Some(c) = self.next() {
            if c == '}' {
                let code = u32::from_str_radix(&digits, 16).ok().filter(|_| !digits.is_empty());
                return code.and_then(char::from_u32).unwrap_or_else(|| panic!("\\u{{{digits}}} is not a character in {:?}", self.source));
            }
            digits.push(c);
        }
        panic!("a \\u{{ escape is never closed in {:?}", self.source)
    }

    fn push_letter(&self, out: &mut String, c: char) {
        if self.flags.ascii_case && c.is_ascii_alphabetic() {
            let _ = write!(out, "[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase());
        } else {
            out.push_str(&hex_char(c));
        }
    }

    fn class(&mut self, out: &mut String) {
        let negated = self.peek(0) == Some('^');
        if negated {
            self.at += 1;
        }
        if self.peek(0) == Some(']') {
            assert!(negated, "an empty class never matches; rewrite {:?}", self.source);
            self.at += 1;
            out.push_str(r"[\x{0}-\x{10FFFF}]");
            return;
        }
        out.push_str(if negated { "[^" } else { "[" });
        let mut folded = String::new();
        let mut closed = false;
        while let Some(c) = self.next() {
            let atom = match c {
                ']' => {
                    closed = true;
                    break;
                }
                '\\' => self.escape(true),
                other => Atom::Char(other),
            };
            let Atom::Char(start) = atom else {
                if let Atom::Raw(raw) = atom {
                    out.push_str(&raw);
                }
                continue;
            };
            let end = if self.peek(0) == Some('-') && self.peek(1).is_some_and(|e| e != ']') {
                self.at += 1;
                match self.next() {
                    Some('\\') => self.escape(true),
                    Some(e) => Atom::Char(e),
                    None => Atom::Char('-'),
                }
            } else {
                out.push_str(&hex_char(start));
                self.fold_into(&mut folded, start, start);
                continue;
            };
            match end {
                Atom::Char(end) => {
                    let _ = write!(out, "{}-{}", hex_char(start), hex_char(end));
                    self.fold_into(&mut folded, start, end);
                }
                Atom::Raw(raw) => {
                    let _ = write!(out, "{}{}{raw}", hex_char(start), hex_char('-'));
                    self.fold_into(&mut folded, start, start);
                }
            }
        }
        assert!(closed, "a class is never closed in {:?}", self.source);
        out.push_str(&folded);
        out.push(']');
    }

    fn group_name(&mut self, out: &mut String) {
        if self.peek(0) != Some('?') || self.peek(1) != Some('<') || matches!(self.peek(2), Some('=' | '!')) {
            return;
        }
        while let Some(c) = self.next() {
            out.push(c);
            if c == '>' {
                return;
            }
        }
        panic!("a group name is never closed in {:?}", self.source);
    }

    fn fold_into(&self, folded: &mut String, lo: char, hi: char) {
        if !self.flags.ascii_case {
            return;
        }
        for (from, to, shift) in [('a', 'z', -32_i32), ('A', 'Z', 32)] {
            let (a, b) = (lo.max(from), hi.min(to));
            if a > b {
                continue;
            }
            let moved = |c: char| char::from_u32(u32::from(c).saturating_add_signed(shift)).unwrap_or(c);
            let _ = write!(folded, "{}-{}", hex_char(moved(a)), hex_char(moved(b)));
        }
    }

    fn run(mut self) -> String {
        let mut out = String::with_capacity(self.chars.len() * 2);
        while let Some(c) = self.next() {
            match c {
                '\\' => match self.escape(false) {
                    Atom::Char(ch) => self.push_letter(&mut out, ch),
                    Atom::Raw(raw) => out.push_str(&raw),
                },
                '[' => self.class(&mut out),
                '(' => {
                    out.push('(');
                    self.group_name(&mut out);
                }
                '.' => {
                    let _ = write!(out, "[^{}]", self.line_end);
                }
                letter if self.flags.ascii_case && letter.is_ascii_alphabetic() => self.push_letter(&mut out, letter),
                other => out.push(other),
            }
        }
        out
    }
}

fn translate(source: &str, flags: Flags) -> String {
    Translator { chars: source.chars().collect(), at: 0, flags, source, space: class_of(&SPACE_CHARS), line_end: class_of(&LINE_END_CHARS) }.run()
}

pub fn pattern(source: &str, flags: &str) -> String {
    let flags = Flags::parse(flags);
    let mut prefix = String::new();
    if flags.unicode_case {
        prefix.push('i');
    }
    if flags.multiline {
        prefix.push_str("mR");
    }
    let body = translate(source, flags);
    if prefix.is_empty() { body } else { format!("(?{prefix}){body}") }
}

pub fn compile(source: &str, flags: &str) -> regex::Regex {
    regex::Regex::new(&pattern(source, flags)).unwrap_or_else(|e| panic!("bad pattern {source}: {e}"))
}

macro_rules! js_regex {
    ($source:expr) => {
        $crate::js::js_regex!($source, "")
    };
    ($source:expr, $flags:expr) => {{
        static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| $crate::js::compile($source, $flags));
        &*RE
    }};
}

pub(crate) use js_regex;

fn space_runs() -> &'static regex::Regex {
    js_regex!(r"\s+")
}

pub(crate) fn collapse_space(s: &str) -> Cow<'_, str> {
    space_runs().replace_all(s, " ")
}

pub fn words(s: &str) -> impl Iterator<Item = &str> {
    space_runs().split(s).filter(|w| !w.is_empty())
}

pub fn lines(s: &str) -> regex::Split<'static, '_> {
    js_regex!(r"\r?\n").split(s)
}

pub(crate) fn unix_newlines(s: &str) -> String {
    s.replace("\r\n", "\n")
}
