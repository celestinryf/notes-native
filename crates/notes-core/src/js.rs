use std::borrow::Cow;
use std::fmt::Write as _;

const SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";
const LINE_END: &str = r"\n\r\x{2028}\x{2029}";
const WORD: &str = "A-Za-z0-9_";

pub fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{B}' | '\u{C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}'
    )
}

pub fn is_line_end(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

pub fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

pub fn trim_end(s: &str) -> &str {
    s.trim_end_matches(is_space)
}

pub fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}

pub fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub fn text(units: &[u16]) -> String {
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
            let digits = std::str::from_utf8(hex).ok()?;
            if !digits.bytes().all(|d| d.is_ascii_hexdigit()) {
                return None;
            }
            out.push(u8::from_str_radix(digits, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn pattern(source: &str) -> String {
    let mut out = String::with_capacity(source.len() * 2);
    let mut chars = source.chars().peekable();
    let mut in_class = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let Some(next) = chars.next() else {
                    out.push('\\');
                    break;
                };
                match next {
                    's' => {
                        let _ = write!(out, "[{SPACE}]");
                    }
                    'S' => {
                        let _ = write!(out, "[^{SPACE}]");
                    }
                    'd' => out.push_str("[0-9]"),
                    'D' => out.push_str("[^0-9]"),
                    'w' => {
                        let _ = write!(out, "[{WORD}]");
                    }
                    'W' => {
                        let _ = write!(out, "[^{WORD}]");
                    }
                    'b' if !in_class => out.push_str(r"(?-u:\b)"),
                    'B' if !in_class => out.push_str(r"(?-u:\B)"),
                    _ => {
                        out.push('\\');
                        out.push(next);
                    }
                }
            }
            '[' if in_class => out.push_str(r"\["),
            '[' => {
                in_class = true;
                out.push('[');
                if chars.peek() == Some(&'^') {
                    out.push('^');
                    chars.next();
                }
            }
            ']' if in_class => {
                in_class = false;
                out.push(']');
            }
            '&' | '~' | '-' if in_class && chars.peek() == Some(&c) => {
                out.push('\\');
                out.push(c);
            }
            '.' if !in_class => {
                let _ = write!(out, "[^{LINE_END}]");
            }
            _ => out.push(c),
        }
    }
    out
}

pub fn compile(source: &str, flags: &str) -> regex::Regex {
    regex::Regex::new(&with_flags(source, flags)).unwrap_or_else(|e| panic!("bad pattern {source}: {e}"))
}

pub fn compile_fancy(source: &str, flags: &str) -> fancy_regex::Regex {
    fancy_regex::Regex::new(&with_flags(source, flags)).unwrap_or_else(|e| panic!("bad pattern {source}: {e}"))
}

fn with_flags(source: &str, flags: &str) -> String {
    let mut prefix = String::new();
    if flags.contains('i') {
        prefix.push('i');
    }
    if flags.contains('m') {
        prefix.push_str("mR");
    }
    let body = pattern(source);
    if prefix.is_empty() { body } else { format!("(?{prefix}){body}") }
}

#[macro_export]
macro_rules! js_regex {
    ($source:expr) => {
        $crate::js_regex!($source, "")
    };
    ($source:expr, $flags:expr) => {{
        static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| $crate::js::compile($source, $flags));
        &*RE
    }};
}

#[macro_export]
macro_rules! js_fancy_regex {
    ($source:expr) => {{
        static RE: std::sync::LazyLock<fancy_regex::Regex> = std::sync::LazyLock::new(|| $crate::js::compile_fancy($source, ""));
        &*RE
    }};
}

pub fn collapse_space(s: &str) -> Cow<'_, str> {
    crate::js_regex!(r"\s+").replace_all(s, " ")
}

pub fn words(s: &str) -> impl Iterator<Item = &str> {
    crate::js_regex!(r"\s+").split(s).filter(|w| !w.is_empty())
}

pub fn lines(s: &str) -> regex::Split<'static, '_> {
    crate::js_regex!(r"\r?\n").split(s)
}
