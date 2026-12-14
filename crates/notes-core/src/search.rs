use crate::front_matter::split_front_matter;
use crate::js;
use crate::js::js_regex;
use crate::text::{Formulas, plain_text_from_markdown, snippet};

pub const EXCERPT_BEFORE: usize = 30;
pub const EXCERPT_LENGTH: usize = 80;

pub fn tokenize(query: &str) -> Vec<String> {
    js::words(&query.to_lowercase()).map(str::to_owned).collect()
}

pub fn search_hay(title: &str, body: &str, tags: &[String]) -> String {
    format!("{title}\n{body}\n{}", tags.join(" ")).to_lowercase()
}

pub fn matches_query(title: &str, body: &str, tags: &[String], query: &str) -> bool {
    let tokens = tokenize(query);
    if tokens.is_empty() {
        return true;
    }
    let hay = search_hay(title, body, tags);
    tokens.iter().all(|t| hay.contains(t.as_str()))
}

fn first_match(low: &[u16], words: &[Vec<u16>]) -> Option<usize> {
    words.iter().filter_map(|w| js::index_of(low, w, 0)).min()
}

fn clip_around(text: &[u16], at: usize, longer: bool) -> String {
    let start = at.saturating_sub(EXCERPT_BEFORE);
    let mut out = js::from_units(&text[start.min(text.len())..(start + EXCERPT_LENGTH).min(text.len())]);
    if start > 0 {
        out = format!("…{}", js_regex!(r"^\S*\s").replace(&out, ""));
    }
    if longer {
        out = format!("{}…", js_regex!(r"\s\S*$").replace(&out, ""));
    }
    out
}

pub fn match_excerpt(title: &str, body: &str, tags: &[String], query: &str) -> String {
    let raw = plain_text_from_markdown(split_front_matter(body).body, Formulas::Tex);
    let words = tokenize(query);
    let words16: Vec<Vec<u16>> = words.iter().map(|w| js::units(w)).collect();
    let no_match = || {
        let shown: Vec<String> = tags.iter().filter(|t| words.iter().any(|w| t.to_lowercase().contains(w.as_str()))).map(|t| format!("#{t}")).collect();
        if shown.is_empty() { snippet(title, body, EXCERPT_LENGTH) } else { shown.join(" ") }
    };
    let raw16 = js::units(&raw);
    let raw_low16 = js::units(&raw.to_lowercase());
    if raw_low16.len() != raw16.len() {
        let collapsed = js::collapse_space(&raw).into_owned();
        let collapsed16 = js::units(&collapsed);
        return match first_match(&js::units(&collapsed.to_lowercase()), &words16) {
            None => no_match(),
            Some(at) => clip_around(&collapsed16, at, at.saturating_sub(EXCERPT_BEFORE) + EXCERPT_LENGTH < collapsed16.len()),
        };
    }
    let Some(first) = first_match(&raw_low16, &words16) else { return no_match() };
    let head = js::units(&js::collapse_space(&js::from_units(&raw16[..first])));
    let end = head.len().saturating_sub(EXCERPT_BEFORE) + EXCERPT_LENGTH;
    let mut grow = 2 * EXCERPT_LENGTH;
    let tail = loop {
        let stop = raw16.len().min(first + grow);
        let tail = js::units(&js::collapse_space(&js::from_units(&raw16[first..stop])));
        if head.len() + tail.len() > end || stop == raw16.len() {
            break tail;
        }
        grow *= 2;
    };
    let longer = head.len() + tail.len() > end;
    let mut joined = head.clone();
    joined.extend(tail);
    clip_around(&joined, head.len(), longer)
}

fn as_f64(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

fn is_word_start(t: &[u16], i: usize) -> bool {
    i == 0 || char::from_u32(u32::from(t[i - 1])).is_some_and(|c| js::is_space(c) || "-_/.(#:\"'\u{201C}".contains(c))
}

pub fn fuzzy_score(query: &str, text: &str) -> f64 {
    let q = js::trim(&js::collapse_space(&query.to_lowercase())).to_owned();
    let t = js::units(&text.to_lowercase());
    let t_len = as_f64(t.len());
    if q.is_empty() {
        return 1.0;
    }
    let q16 = js::units(&q);
    if t.starts_with(&q16) {
        return 1000.0 - t_len;
    }
    let mut at = js::index_of(&t, &q16, 0);
    while let Some(i) = at.filter(|&i| i > 0) {
        if is_word_start(&t, i) {
            return 700.0 - as_f64(i) - t_len / 10.0;
        }
        at = js::index_of(&t, &q16, i + 1);
    }
    let mut score = 0.0;
    let mut ti = 0;
    let mut run = 0_u32;
    for ch in q.chars() {
        if ch == ' ' {
            run = 0;
            continue;
        }
        let mut buf = [0_u16; 2];
        let needle = ch.encode_utf16(&mut buf);
        let mut found = None;
        let mut next = js::index_of(&t, needle, ti);
        while let Some(i) = next {
            if (i == ti && ti > 0 && run > 0) || is_word_start(&t, i) {
                found = Some(i);
                break;
            }
            next = js::index_of(&t, needle, i + 1);
        }
        let Some(found) = found else { return 0.0 };
        run = if found == ti && run > 0 { run + 1 } else { 1 };
        score += 10.0 + if is_word_start(&t, found) { 25.0 } else { 0.0 } + f64::from(run) * 8.0;
        ti = found + 1;
    }
    (score - t_len / 20.0).max(1.0)
}
