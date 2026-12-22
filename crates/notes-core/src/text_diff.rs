use crate::js::js_regex;

pub const WORD_TOKEN_LIMIT: usize = 40_000;
pub const MAX_EDIT_DISTANCE: usize = 3_000;
pub const FOLD_CONTEXT_LINES: usize = 3;
pub const FOLD_MIN_LINES: usize = 4;
const GROUP_GAP_WORDS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Same,
    Add,
    Del,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffSegment {
    pub kind: DiffKind,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiffCounts {
    pub added: usize,
    pub removed: usize,
    pub places: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FoldedSegment {
    Diff(DiffSegment),
    Fold { text: String, lines: usize },
}

fn word_tokens(text: &str) -> Vec<&str> {
    js_regex!(r"\s+|[\p{L}\p{N}_]+|[^\s\p{L}\p{N}_]", "u").find_iter(text).map(|m| m.as_str()).collect()
}

fn count_words(text: &str) -> usize {
    js_regex!(r"[\p{L}\p{N}_]+", "u").find_iter(text).count()
}

fn line_units(text: &str) -> Vec<&str> {
    if text.is_empty() { vec![""] } else { text.split_inclusive('\n').collect() }
}

fn tokens(text: &str, by_line: bool) -> Vec<&str> {
    if text.is_empty() {
        Vec::new()
    } else if by_line {
        text.split_inclusive('\n').collect()
    } else {
        word_tokens(text)
    }
}

fn common_ends(a: &[&str], b: &[&str]) -> (usize, usize) {
    let max = a.len().min(b.len());
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let tail = a.iter().rev().zip(b.iter().rev()).take(max - head).take_while(|(x, y)| x == y).count();
    (head, tail)
}

fn myers(a: &[&str], b: &[&str]) -> Option<Vec<DiffKind>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let max = (n + m).min(MAX_EDIT_DISTANCE as isize);
    if n == 0 && m == 0 {
        return Some(Vec::new());
    }
    let offset = max;
    let mut v = vec![0isize; (2 * max + 2) as usize];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    for d in 0..=max {
        trace.push(v[(offset - d) as usize..=(offset + d) as usize].to_vec());
        let mut k = -d;
        while k <= d {
            let at = |k: isize| v[(offset + k) as usize];
            let mut x = if k == -d || (k != d && at(k - 1) < at(k + 1)) { at(k + 1) } else { at(k - 1) + 1 };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[(offset + k) as usize] = x;
            if x >= n && y >= m {
                return Some(backtrack(&trace, d, n, m));
            }
            k += 2;
        }
    }
    None
}

fn backtrack(trace: &[Vec<isize>], d_end: isize, n: isize, m: isize) -> Vec<DiffKind> {
    let mut ops = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (1..=d_end).rev() {
        let v = &trace[d as usize];
        let at = |k: isize| v[(k + d) as usize];
        let k = x - y;
        let prev_k = if k == -d || (k != d && at(k - 1) < at(k + 1)) { k + 1 } else { k - 1 };
        let prev_x = at(prev_k);
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            ops.push(DiffKind::Same);
            x -= 1;
            y -= 1;
        }
        if x == prev_x {
            ops.push(DiffKind::Add);
            y -= 1;
        } else {
            ops.push(DiffKind::Del);
            x -= 1;
        }
    }
    while x > 0 && y > 0 {
        ops.push(DiffKind::Same);
        x -= 1;
        y -= 1;
    }
    ops.reverse();
    ops
}

fn merge(segments: &mut Vec<DiffSegment>, kind: DiffKind, text: &str) {
    if text.is_empty() {
        return;
    }
    match segments.last_mut() {
        Some(last) if last.kind == kind => last.text.push_str(text),
        _ => segments.push(DiffSegment { kind, text: text.to_owned() }),
    }
}

fn middle_segments(mid_a: &[&str], mid_b: &[&str]) -> Vec<DiffSegment> {
    let mut segments = Vec::new();
    let Some(ops) = myers(mid_a, mid_b) else {
        merge(&mut segments, DiffKind::Del, &mid_a.concat());
        merge(&mut segments, DiffKind::Add, &mid_b.concat());
        return segments;
    };
    let (mut i, mut j) = (0, 0);
    for op in ops {
        match op {
            DiffKind::Same => {
                merge(&mut segments, DiffKind::Same, mid_a[i]);
                i += 1;
                j += 1;
            }
            DiffKind::Del => {
                merge(&mut segments, DiffKind::Del, mid_a[i]);
                i += 1;
            }
            DiffKind::Add => {
                merge(&mut segments, DiffKind::Add, mid_b[j]);
                j += 1;
            }
        }
    }
    segments
}

#[derive(Default)]
struct Replacement {
    del: String,
    add: String,
    open: bool,
    has_del: bool,
    has_add: bool,
}

impl Replacement {
    fn close(&mut self, out: &mut Vec<DiffSegment>) {
        merge(out, DiffKind::Del, &self.del);
        merge(out, DiffKind::Add, &self.add);
        *self = Self::default();
    }
}

fn group_replacements(segments: &[DiffSegment]) -> Vec<DiffSegment> {
    let mut out = Vec::new();
    let mut open = Replacement::default();
    for (i, s) in segments.iter().enumerate() {
        match s.kind {
            DiffKind::Same => {
                let replacing = segments
                    .get(i + 1)
                    .is_some_and(|next| (open.has_del && open.has_add) || (open.has_del && next.kind == DiffKind::Add) || (open.has_add && next.kind == DiffKind::Del));
                if open.open && replacing && count_words(&s.text) <= GROUP_GAP_WORDS {
                    open.del.push_str(&s.text);
                    open.add.push_str(&s.text);
                } else {
                    if open.open {
                        open.close(&mut out);
                    }
                    out.push(DiffSegment { kind: DiffKind::Same, text: s.text.clone() });
                }
            }
            DiffKind::Del => {
                open.open = true;
                open.del.push_str(&s.text);
                open.has_del = true;
            }
            DiffKind::Add => {
                open.open = true;
                open.add.push_str(&s.text);
                open.has_add = true;
            }
        }
    }
    if open.open {
        open.close(&mut out);
    }
    out
}

pub fn diff_text(before: &str, after: &str) -> Vec<DiffSegment> {
    if before == after {
        return if before.is_empty() { Vec::new() } else { vec![DiffSegment { kind: DiffKind::Same, text: before.to_owned() }] };
    }
    let (mut a, mut b) = (tokens(before, false), tokens(after, false));
    let mut ends = common_ends(&a, &b);
    if a.len() + b.len() - 2 * (ends.0 + ends.1) > WORD_TOKEN_LIMIT {
        a = tokens(before, true);
        b = tokens(after, true);
        ends = common_ends(&a, &b);
    }
    let (head, tail) = ends;
    let mut segments = Vec::new();
    merge(&mut segments, DiffKind::Same, &a[..head].concat());
    for s in group_replacements(&middle_segments(&a[head..a.len() - tail], &b[head..b.len() - tail])) {
        merge(&mut segments, s.kind, &s.text);
    }
    merge(&mut segments, DiffKind::Same, &a[a.len() - tail..].concat());
    segments
}

pub fn fold_unchanged(segments: &[DiffSegment]) -> Vec<FoldedSegment> {
    fold_unchanged_with(segments, FOLD_CONTEXT_LINES, FOLD_MIN_LINES)
}

pub fn fold_unchanged_with(segments: &[DiffSegment], context: usize, min_lines: usize) -> Vec<FoldedSegment> {
    let mut out = Vec::new();
    for (i, s) in segments.iter().enumerate() {
        if s.kind != DiffKind::Same {
            out.push(FoldedSegment::Diff(s.clone()));
            continue;
        }
        let units = line_units(&s.text);
        let head = if i == 0 { 0 } else { context + usize::from(!segments[i - 1].text.ends_with('\n')) };
        let tail = if i == segments.len() - 1 { 0 } else { context + usize::from(!s.text.ends_with('\n')) };
        if units.len() < head + tail + min_lines {
            out.push(FoldedSegment::Diff(s.clone()));
            continue;
        }
        if head > 0 {
            out.push(FoldedSegment::Diff(DiffSegment { kind: DiffKind::Same, text: units[..head].concat() }));
        }
        let middle = &units[head..units.len() - tail];
        out.push(FoldedSegment::Fold { text: middle.concat(), lines: middle.len() });
        if tail > 0 {
            out.push(FoldedSegment::Diff(DiffSegment { kind: DiffKind::Same, text: units[units.len() - tail..].concat() }));
        }
    }
    out
}

pub fn diff_counts(segments: &[DiffSegment]) -> DiffCounts {
    let mut counts = DiffCounts::default();
    for (i, s) in segments.iter().enumerate() {
        match s.kind {
            DiffKind::Same => continue,
            DiffKind::Add => counts.added += count_words(&s.text),
            DiffKind::Del => counts.removed += count_words(&s.text),
        }
        if !(s.kind == DiffKind::Add && i > 0 && segments[i - 1].kind == DiffKind::Del) {
            counts.places += 1;
        }
    }
    counts
}

pub fn diff_summary(counts: DiffCounts) -> String {
    let words = |n: usize| format!("{n} {}", if n == 1 { "word" } else { "words" });
    if counts.added == 0 && counts.removed == 0 {
        return if counts.places > 0 { "Only spacing or punctuation differs." } else { "No words differ." }.to_owned();
    }
    let change = if counts.removed == 0 {
        format!("{} added", words(counts.added))
    } else if counts.added == 0 {
        format!("{} removed", words(counts.removed))
    } else {
        format!("{} added, {} removed", words(counts.added), counts.removed)
    };
    if counts.places > 1 { format!("{change}, in {} places. F3 steps through them.", counts.places) } else { format!("{change}.") }
}
