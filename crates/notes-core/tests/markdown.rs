use notes_core::markdown::{Align, Block, BlockKind, Inline, InlineKind, parse};
use serde_json::{Map, Value, json};

struct Lines<'a> {
    note: &'a str,
    breaks: Vec<usize>,
    base: usize,
}

impl<'a> Lines<'a> {
    fn new(note: &'a str, front: usize) -> Self {
        let b = note.as_bytes();
        let mut breaks = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'\r' && b.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
            if b[i] == b'\n' || b[i] == b'\r' {
                breaks.push(i);
            }
            i += 1;
        }
        let base = breaks.partition_point(|&n| n < front);
        Lines { note, breaks, base }
    }

    fn of(&self, at: usize) -> usize {
        self.breaks.partition_point(|&n| n < at) - self.base
    }

    fn count(&self) -> usize {
        let last_start = self.breaks.last().map_or(0, |&n| n + 1);
        let ends_open = !self.note[last_start..].trim_matches([' ', '\t']).is_empty();
        self.breaks.len() + usize::from(ends_open) - self.base
    }

    fn blank(&self, line: usize) -> bool {
        self.text_of(line).trim_matches([' ', '\t', '\r']).is_empty()
    }

    fn lines(&self, b: &Block) -> (usize, usize) {
        let start = self.of(b.range.start);
        let end = if b.range.end > b.range.start { self.of(b.range.end - 1) + 1 } else { start + 1 };
        (start, end)
    }

    fn map(&self, b: &Block) -> Value {
        let (start, end) = self.lines(b);
        json!([start, end])
    }

    fn past_blank_lines(&self, mut end: usize, limit: usize) -> usize {
        while end < limit && self.blank(end) {
            end += 1;
        }
        end
    }

    fn map_past_blank_lines(&self, b: &Block, limit: usize) -> Value {
        let (start, end) = self.lines(b);
        json!([start, self.past_blank_lines(end, limit)])
    }

    fn bounds(&self, line: usize) -> (usize, usize) {
        let at = line + self.base;
        let start = if at == 0 { 0 } else { self.breaks[at - 1] + 1 };
        (start, self.breaks.get(at).copied().unwrap_or(self.note.len()))
    }

    fn item_map(&self, item: &Block, limit: usize) -> Value {
        let start = self.of(item.range.start);
        let (_, first_line_end) = self.bounds(start);
        let empty_first_line = item.children.first().is_none_or(|c| c.range.start > first_line_end);
        if empty_first_line && start + 1 < self.count() && self.blank(start + 1) {
            return json!([start, (start + 2).min(limit)]);
        }
        self.map_past_blank_lines(item, limit)
    }

    fn text_of(&self, line: usize) -> &str {
        let (start, end) = self.bounds(line);
        &self.note[start..end]
    }
}

fn flatten(inlines: &[Inline], out: &mut Vec<Value>) {
    for i in inlines {
        let pair = |t: &str, c: &str| json!([t, c]);
        match &i.kind {
            InlineKind::Text { text } => {
                if !text.is_empty() {
                    out.push(pair("text", text));
                }
            }
            InlineKind::SoftBreak => out.push(pair("softbreak", "")),
            InlineKind::HardBreak => out.push(pair("hardbreak", "")),
            InlineKind::Emphasis | InlineKind::Strong | InlineKind::Strike | InlineKind::Link { .. } => {
                let tag = match i.kind {
                    InlineKind::Emphasis => "em",
                    InlineKind::Strong => "strong",
                    InlineKind::Strike => "s",
                    _ => "link",
                };
                out.push(pair(&format!("{tag}_open"), ""));
                flatten(&i.children, out);
                out.push(pair(&format!("{tag}_close"), ""));
            }
            InlineKind::Code { code } => out.push(pair("code_inline", code)),
            InlineKind::Image { alt, .. } => out.push(pair("image", alt)),
            InlineKind::WikiLink { raw, embed } => out.push(pair("wikilink", &format!("{}[[{raw}]]", if *embed { "!" } else { "" }))),
            InlineKind::Math { latex, .. } => out.push(pair("math_inline", latex)),
            InlineKind::EscapedDollar => out.push(pair("math_dollar", "$")),
            InlineKind::Html { html } => out.push(pair("html_inline", html)),
            InlineKind::Tag { .. } | InlineKind::TagBreak => unreachable!("parse alone never pairs tags"),
        }
    }
}

fn inline_map(b: &Block, lines: &Lines, map: Value) -> Value {
    match (b.inlines.first(), b.inlines.last()) {
        (Some(a), Some(z)) if z.range.end > a.range.start => json!([lines.of(a.range.start), lines.of(z.range.end - 1) + 1]),
        _ => map,
    }
}

fn inline_record(b: &Block, map: Value, task: Option<bool>) -> Value {
    let mut i = Vec::new();
    if let Some(checked) = task {
        i.push(json!(["task", if checked { "x" } else { " " }]));
    }
    flatten(&b.inlines, &mut i);
    json!({ "t": "inline", "m": map, "i": i })
}

fn set_end(out: &mut [Value], at: usize, end: usize) {
    if let Some(m) = out[at].get_mut("m").and_then(Value::as_array_mut)
        && m[1].as_u64().is_some_and(|e| (e as usize) < end)
    {
        m[1] = json!(end);
    }
}

fn end_of(out: &[Value], at: usize) -> usize {
    out[at]["m"][1].as_u64().unwrap_or(0) as usize
}

fn record(blocks: &[Block], lines: &Lines, tight: bool, task: Option<bool>, limit: usize, out: &mut Vec<Value>) -> usize {
    let mut reached = 0;
    for (n, b) in blocks.iter().enumerate() {
        let at = out.len();
        let map = lines.map(b);
        let mut r = Map::new();
        let mut put = |k: &str, v: Value| {
            r.insert(k.to_owned(), v);
        };
        let first_task = if n == 0 { task } else { None };
        match &b.kind {
            BlockKind::Paragraph => {
                put("t", json!("paragraph_open"));
                put("m", map.clone());
                if tight {
                    put("hidden", json!(true));
                }
                out.push(Value::Object(r));
                out.push(inline_record(b, inline_map(b, lines, map), first_task));
                reached = reached.max(end_of(out, at));
                continue;
            }
            BlockKind::Heading { level } => {
                put("t", json!("heading_open"));
                put("m", map.clone());
                put("tag", json!(format!("h{level}")));
                out.push(Value::Object(r));
                out.push(inline_record(b, inline_map(b, lines, map), None));
                reached = reached.max(end_of(out, at));
                continue;
            }
            BlockKind::Quote => {
                let (start, mut end) = lines.lines(b);
                let (line_start, line_end) = lines.bounds(end - 1);
                if lines.note[line_start.max(b.range.start)..line_end].trim_matches(|c: char| c == '>' || c.is_whitespace()).is_empty() {
                    end = lines.past_blank_lines(end, lines.count());
                }
                put("t", json!("blockquote_open"));
                put("m", json!([start, end]));
                out.push(Value::Object(r));
                let inner = record(&b.children, lines, false, None, lines.lines(b).1, out);
                set_end(out, at, inner);
                reached = reached.max(end_of(out, at));
                continue;
            }
            BlockKind::BulletList { tight } | BlockKind::OrderedList { tight, .. } => {
                if let BlockKind::OrderedList { start, .. } = b.kind {
                    put("t", json!("ordered_list_open"));
                    put("m", map.clone());
                    put("start", if start == 1 { Value::Null } else { json!(start) });
                } else {
                    put("t", json!("bullet_list_open"));
                    put("m", map.clone());
                }
                out.push(Value::Object(r));
                for item in &b.children {
                    let BlockKind::ListItem { task } = item.kind else { continue };
                    let mut ir = Map::new();
                    ir.insert("t".to_owned(), json!("list_item_open"));
                    let item_map = lines.item_map(item, limit);
                    let item_end = item_map[1].as_u64().unwrap_or(0) as usize;
                    ir.insert("m".to_owned(), item_map);
                    if task.is_some() {
                        ir.insert("task".to_owned(), json!(true));
                    }
                    let item_at = out.len();
                    out.push(Value::Object(ir));
                    let inner = record(&item.children, lines, *tight, task, item_end, out);
                    set_end(out, item_at, inner);
                    out[at]["m"][1] = json!(end_of(out, item_at));
                }
                reached = reached.max(end_of(out, at));
                continue;
            }
            BlockKind::CodeFence { info, code } => {
                put("t", json!("fence"));
                put("m", map);
                put("info", json!(info));
                put("content", json!(code));
            }
            BlockKind::IndentedCode { code } => {
                put("t", json!("code_block"));
                put("m", map);
                put("content", json!(code));
            }
            BlockKind::MathBlock { latex } => {
                put("t", json!("math_block"));
                put("m", map);
                put("content", json!(latex));
            }
            BlockKind::Html { html } => {
                put("t", json!("html_block"));
                put("m", map);
                put("content", json!(html));
            }
            BlockKind::Rule => {
                put("t", json!("hr"));
                put("m", map);
            }
            BlockKind::Table => {
                put("t", json!("table_open"));
                put("m", map);
                out.push(Value::Object(r));
                for part in &b.children {
                    let head = part.kind == BlockKind::TableHead;
                    out.push(json!({ "t": if head { "thead_open" } else { "tbody_open" }, "m": lines.map(part) }));
                    for row in &part.children {
                        out.push(json!({ "t": "tr_open", "m": lines.map(row) }));
                        for cell in &row.children {
                            let BlockKind::TableCell { header, align } = cell.kind else { continue };
                            let style = match align {
                                Align::None => Value::Null,
                                Align::Left => json!("text-align:left"),
                                Align::Right => json!("text-align:right"),
                                Align::Center => json!("text-align:center"),
                            };
                            out.push(json!({ "t": if header { "th_open" } else { "td_open" }, "m": null, "style": style }));
                            let mut i = Vec::new();
                            flatten(&cell.inlines, &mut i);
                            out.push(json!({ "t": "inline", "m": null, "i": i }));
                        }
                    }
                }
                reached = reached.max(end_of(out, at));
                continue;
            }
            BlockKind::ListItem { .. } | BlockKind::TableHead | BlockKind::TableBody | BlockKind::TableRow | BlockKind::TableCell { .. } => {}
        }
        out.push(Value::Object(r));
        reached = reached.max(end_of(out, at));
    }
    reached
}

fn ours(note: &str, front: usize) -> Vec<Value> {
    let lines = Lines::new(note, front);
    let mut out = Vec::new();
    let limit = lines.count();
    record(&parse(note), &lines, false, None, limit, &mut out);
    out
}

fn theirs(blocks: &[Value]) -> Vec<Value> {
    blocks
        .iter()
        .map(|b| {
            let mut b = b.clone();
            if let Some(Value::Array(i)) = b.get_mut("i") {
                i.retain(|p| p.get(0).and_then(Value::as_str) != Some("text") || p.get(1).and_then(Value::as_str) != Some(""));
            }
            b
        })
        .collect()
}

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/markdown.json")).expect("fixture")
}

#[test]
fn every_fixture_note_parses_into_the_same_blocks_and_inlines_as_notes_app() {
    let f = fixture();
    let cases = f["cases"].as_array().expect("cases");
    let mut failed = Vec::new();
    for (n, c) in cases.iter().enumerate() {
        let note = c["text"].as_str().expect("text");
        let front = c["front"].as_u64().expect("front") as usize;
        let want = theirs(c["blocks"].as_array().expect("blocks"));
        let got = ours(note, front);
        if got != want {
            let first = got.iter().zip(&want).position(|(a, b)| a != b).unwrap_or(got.len().min(want.len()));
            failed.push(format!(
                "case {n} {note:?}\n  ours:   {}\n  theirs: {}",
                got.get(first).map_or("-".into(), Value::to_string),
                want.get(first).map_or("-".into(), Value::to_string)
            ));
        }
    }
    assert!(failed.is_empty(), "{} of {} cases differ:\n{}", failed.len(), cases.len(), failed[..failed.len().min(5)].join("\n"));
}
