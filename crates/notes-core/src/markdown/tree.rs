use std::ops::Range;

use markdown_it::Node;
use markdown_it::common::sourcemap::SourcePos;
use markdown_it::parser::inline::{Text, TextSpecial};
use markdown_it::plugins::cmark::block::blockquote::Blockquote;
use markdown_it::plugins::cmark::block::code::CodeBlock;
use markdown_it::plugins::cmark::block::fence::CodeFence;
use markdown_it::plugins::cmark::block::heading::ATXHeading;
use markdown_it::plugins::cmark::block::hr::ThematicBreak;
use markdown_it::plugins::cmark::block::lheading::SetextHeader;
use markdown_it::plugins::cmark::block::list::{BulletList, ListItem, OrderedList};
use markdown_it::plugins::cmark::block::paragraph::Paragraph;
use markdown_it::plugins::cmark::inline::autolink::Autolink;
use markdown_it::plugins::cmark::inline::backticks::CodeInline;
use markdown_it::plugins::cmark::inline::emphasis::{Em, Strong};
use markdown_it::plugins::cmark::inline::image::Image;
use markdown_it::plugins::cmark::inline::link::Link;
use markdown_it::plugins::cmark::inline::newline::{Hardbreak, Softbreak};
use markdown_it::plugins::extra::strikethrough::Strikethrough;
use markdown_it::plugins::extra::tables::{ColumnAlignment, Table, TableBody, TableCell, TableHead, TableRow};
use markdown_it::plugins::html::html_block::HtmlBlock;
use markdown_it::plugins::html::html_inline::HtmlInline;

use crate::js;

use super::rules::{EscapedDollar, InlineMath, MathBlock, SpacedImage, WikiLink};
use super::{Align, Block, BlockKind, Inline, InlineKind};

fn span(node: &Node) -> Range<usize> {
    node.srcmap.map_or(0..0, |s| {
        let (a, b) = s.get_byte_offsets();
        a..b.max(a)
    })
}

fn before_escaped_pipe(src: &str, at: usize) -> usize {
    let b = src.as_bytes();
    if at > 0 && b.get(at) == Some(&b'|') && b[at - 1] == b'\\' { at - 1 } else { at }
}

pub(super) fn place_escaped_pipes(root: &mut Node, src: &str) {
    root.walk_mut(|node, _| {
        if node.is::<TableCell>() {
            node.walk_mut(|inner, depth| {
                if depth > 0
                    && let Some(map) = inner.srcmap
                {
                    let (start, end) = map.get_byte_offsets();
                    inner.srcmap = Some(SourcePos::new(before_escaped_pipe(src, start), before_escaped_pipe(src, end)));
                }
            });
        }
    });
}

fn is_text(node: &Node) -> bool {
    node.is::<Text>() || node.is::<TextSpecial>()
}

fn is_break(node: &Node) -> bool {
    node.is::<Softbreak>() || node.is::<Hardbreak>()
}

fn is_inline(node: &Node) -> bool {
    is_text(node)
        || is_break(node)
        || node.is::<Em>()
        || node.is::<Strong>()
        || node.is::<Strikethrough>()
        || node.is::<CodeInline>()
        || node.is::<Link>()
        || node.is::<Image>()
        || node.is::<Autolink>()
        || node.is::<HtmlInline>()
        || node.is::<WikiLink>()
        || node.is::<InlineMath>()
        || node.is::<EscapedDollar>()
        || node.is::<SpacedImage>()
}

fn line_end(src: &str, at: usize) -> usize {
    src.as_bytes()[at..].iter().position(|&b| b == b'\n').map_or(src.len(), |n| at + n)
}

fn line_content_end(src: &str, at: usize) -> usize {
    let b = src.as_bytes();
    let mut end = line_end(src, at);
    while end > at && matches!(b[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    end
}

fn line_start(src: &str, at: usize) -> usize {
    src.as_bytes()[..at].iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1)
}

fn run_end(src: &str, nodes: &[&Node]) -> usize {
    match nodes.last() {
        Some(last) if is_text(last) || is_break(last) => line_content_end(src, span(last).start),
        Some(last) => span(last).end,
        None => 0,
    }
}

struct Ctx<'a> {
    src: &'a str,
    starts: Vec<usize>,
    cursor: Vec<usize>,
    limit: usize,
}

impl Ctx<'_> {
    fn line_of(&self, at: usize) -> usize {
        self.starts.partition_point(|&s| s <= at).saturating_sub(1)
    }

    fn quote_marks(&mut self, range: &Range<usize>) -> Vec<Range<usize>> {
        let mut marks = Vec::new();
        let last = self.line_of(range.end.saturating_sub(1).max(range.start));
        for line in self.line_of(range.start)..=last {
            let Some(&from) = self.cursor.get(line) else { break };
            let end = line_end(self.src, from);
            let rest = &self.src[from..end];
            let marker = from + rest.len() - rest.trim_start_matches([' ', '\t']).len();
            if self.src.as_bytes().get(marker) != Some(&b'>') {
                continue;
            }
            let after = if matches!(self.src.as_bytes().get(marker + 1), Some(b' ' | b'\t')) { marker + 2 } else { marker + 1 };
            marks.push(marker..after.min(end));
            self.cursor[line] = after.min(end);
        }
        marks
    }
}

pub fn blocks(root: &Node, src: &str) -> Vec<Block> {
    let mut starts = vec![0];
    starts.extend(src.match_indices('\n').map(|(i, _)| i + 1));
    let mut ctx = Ctx { src, cursor: starts.clone(), starts, limit: src.len() };
    children(&root.children, &mut ctx)
}

fn children(nodes: &[Node], ctx: &mut Ctx) -> Vec<Block> {
    let mut out = Vec::new();
    let mut run: Vec<&Node> = Vec::new();
    for node in nodes {
        if is_inline(node) {
            run.push(node);
            continue;
        }
        if !run.is_empty() {
            out.push(paragraph_of(&run, ctx));
            run.clear();
        }
        if let Some(b) = block(node, ctx) {
            out.push(b);
        }
    }
    if !run.is_empty() {
        out.push(paragraph_of(&run, ctx));
    }
    out
}

fn paragraph_of(run: &[&Node], ctx: &mut Ctx) -> Block {
    let start = run.first().map_or(0, |n| span(n).start);
    let end = run_end(ctx.src, run).max(start);
    let inlines = inlines(run, start..end, ctx.src);
    Block { kind: BlockKind::Paragraph, range: start..end, marks: Vec::new(), children: Vec::new(), inlines }
}

fn one(range: Range<usize>) -> Vec<Range<usize>> {
    let mut marks = Vec::with_capacity(2);
    marks.push(range);
    marks
}

fn leaf(kind: BlockKind, range: Range<usize>, marks: Vec<Range<usize>>) -> Block {
    Block { kind, range, marks, children: Vec::new(), inlines: Vec::new() }
}

fn block(node: &Node, ctx: &mut Ctx) -> Option<Block> {
    let src = ctx.src;
    let range = span(node);
    if node.is::<Paragraph>() {
        let run: Vec<&Node> = node.children.iter().collect();
        if run.is_empty() {
            return Some(leaf(BlockKind::Paragraph, range.start..range.start, Vec::new()));
        }
        return Some(paragraph_of(&run, ctx));
    }
    if let Some(h) = node.cast::<ATXHeading>() {
        return Some(heading(node, h.level, range, ctx, false));
    }
    if let Some(h) = node.cast::<SetextHeader>() {
        return Some(heading(node, h.level, range, ctx, true));
    }
    if node.is::<Blockquote>() {
        let marks = ctx.quote_marks(&range);
        let outer = std::mem::replace(&mut ctx.limit, range.end);
        let kids = children(&node.children, ctx);
        ctx.limit = outer;
        return Some(Block { kind: BlockKind::Quote, range, marks, children: kids, inlines: Vec::new() });
    }
    if node.is::<BulletList>() || node.is::<OrderedList>() {
        let tight = node.children.iter().all(|item| !item.children.iter().any(|c| c.is::<Paragraph>()));
        let kind = match node.cast::<OrderedList>() {
            Some(o) => BlockKind::OrderedList { start: o.start, tight },
            None => BlockKind::BulletList { tight },
        };
        let items: Vec<Block> = node.children.iter().filter_map(|item| list_item(item, ctx)).collect();
        let end = items.last().map_or(range.end, |i| i.range.end);
        return Some(Block { kind, range: range.start..end, marks: Vec::new(), children: items, inlines: Vec::new() });
    }
    if let Some(f) = node.cast::<CodeFence>() {
        return Some(fence(f, range, src, ctx.limit));
    }
    if let Some(c) = node.cast::<CodeBlock>() {
        return Some(leaf(BlockKind::IndentedCode { code: c.content.clone() }, range, Vec::new()));
    }
    if let Some(m) = node.cast::<MathBlock>() {
        let body = src[range.clone()].trim_end();
        let close = range.start + body.len();
        let marks = vec![range.start..range.start + 2, close.saturating_sub(2).max(range.start + 2)..close];
        return Some(leaf(BlockKind::MathBlock { latex: m.latex.clone() }, range, marks));
    }
    if let Some(h) = node.cast::<HtmlBlock>() {
        return Some(leaf(BlockKind::Html { html: without_final_newline_at_end(&h.content, &range, src) }, range, Vec::new()));
    }
    if node.is::<ThematicBreak>() {
        return Some(leaf(BlockKind::Rule, range.clone(), vec![range]));
    }
    if let Some(t) = node.cast::<Table>() {
        return Some(table(node, &t.alignments, range, ctx));
    }
    None
}

fn atx_content_end(src: &str, start: usize, end: usize) -> usize {
    let line = &src[start..end];
    let without_hashes = line.trim_end_matches('#');
    if without_hashes.len() == line.len() {
        return end;
    }
    if without_hashes.is_empty() {
        return start;
    }
    if without_hashes.ends_with([' ', '\t']) { start + without_hashes.trim_end_matches([' ', '\t']).len() } else { end }
}

fn heading(node: &Node, level: u8, range: Range<usize>, ctx: &mut Ctx, setext: bool) -> Block {
    let run: Vec<&Node> = node.children.iter().collect();
    let (start, end) = match run.first() {
        Some(first) if !setext => {
            let start = span(first).start;
            (start, atx_content_end(ctx.src, start, line_content_end(ctx.src, start)))
        }
        Some(first) => (span(first).start, run_end(ctx.src, &run)),
        None if setext => (range.start, range.start),
        None => (range.end, range.end),
    };
    let mut marks = Vec::new();
    if start > range.start {
        marks.push(range.start..start);
    }
    if end < range.end {
        marks.push(end..range.end);
    }
    let inlines = inlines(&run, start..end, ctx.src);
    Block { kind: BlockKind::Heading { level }, range, marks, children: Vec::new(), inlines }
}

fn list_item(item: &Node, ctx: &mut Ctx) -> Option<Block> {
    if !item.is::<ListItem>() {
        return None;
    }
    let range = span(item);
    let src = ctx.src;
    let first_line_end = line_end(src, range.start).min(range.end.max(range.start));
    let content_start = item.children.first().map(|c| span(c).start).filter(|&s| s <= first_line_end).unwrap_or(first_line_end);
    let marker_end = content_start.max(range.start);
    let mut marks = one(range.start..marker_end);
    let line = ctx.line_of(range.start);
    if let Some(c) = ctx.cursor.get_mut(line) {
        *c = marker_end;
    }
    let mut kids = children(&item.children, ctx);
    let mut task = None;
    if let Some(p) = kids.first_mut().filter(|b| b.kind == BlockKind::Paragraph) {
        let at = p.range.start;
        let head = src.get(at..at + 4).unwrap_or("");
        let checked = match head {
            "[ ] " => Some(false),
            "[x] " | "[X] " => Some(true),
            _ => None,
        };
        if let Some(checked) = checked.filter(|_| !js::trim(&src[at + 3..p.range.end.max(at + 3)]).is_empty()) {
            task = Some(checked);
            marks.push(at..at + 3);
            p.range.start = at + 3;
            if let Some(Inline { kind: InlineKind::Text { text }, range: r, .. }) = p.inlines.first_mut() {
                *text = text.get(3..).unwrap_or("").to_owned();
                r.start = (r.start + 3).min(r.end);
            }
        }
    }
    let end = kids.iter().map(|k| k.range.end).fold(marker_end, usize::max);
    Some(Block { kind: BlockKind::ListItem { task }, range: range.start..end, marks, children: kids, inlines: Vec::new() })
}

fn without_final_newline_at_end(content: &str, range: &Range<usize>, src: &str) -> String {
    let at_end = line_end(src, range.end.saturating_sub(1).max(range.start)) == src.len() && !src.ends_with('\n');
    match content.strip_suffix('\n') {
        Some(kept) if at_end => kept.to_owned(),
        _ => content.to_owned(),
    }
}

fn past_blank_lines(src: &str, mut at: usize, limit: usize) -> (usize, usize) {
    let mut blank = 0;
    if at >= limit {
        return (limit, 0);
    }
    if src.as_bytes().get(at) == Some(&b'\n') {
        at += 1;
    }
    while at < limit {
        let end = line_end(src, at).min(limit);
        if !src[at..end].trim_matches([' ', '\t']).is_empty() {
            break;
        }
        blank += 1;
        at = (end + 1).min(limit);
    }
    (at, blank)
}

fn fence(f: &CodeFence, range: Range<usize>, src: &str, limit: usize) -> Block {
    let open_end = line_end(src, range.start).min(range.end);
    let mut marks = one(range.start..open_end);
    let mut range = range;
    let last_start = line_start(src, range.end.saturating_sub(1).max(range.start));
    if last_start > range.start {
        let last = &src[last_start..range.end];
        let trimmed = last.trim_start_matches([' ', '\t']);
        let run = trimmed.chars().take_while(|&c| c == f.marker).count();
        if run >= f.marker_len && trimmed[run * f.marker.len_utf8()..].trim_matches([' ', '\t']).is_empty() {
            marks.push(last_start + (last.len() - trimmed.len())..range.end);
        }
    }
    if marks.len() == 1 {
        range.end = range.end.min(limit.max(range.start));
        let (end, blank) = past_blank_lines(src, range.end, limit);
        let mut code = f.content.clone();
        if end > range.end {
            range.end = end;
            code.push_str(&"\n".repeat(blank));
        }
        if range.end == src.len() && !src.ends_with('\n') && code.ends_with('\n') {
            code.pop();
        }
        return leaf(BlockKind::CodeFence { info: f.info.clone(), code }, range, marks);
    }
    leaf(BlockKind::CodeFence { info: f.info.clone(), code: f.content.clone() }, range, marks)
}

fn table(node: &Node, aligns: &[ColumnAlignment], range: Range<usize>, ctx: &mut Ctx) -> Block {
    let mut parts = Vec::new();
    let mut marks = Vec::new();
    for part in &node.children {
        let header = part.is::<TableHead>();
        if !header && !part.is::<TableBody>() {
            continue;
        }
        let rows: Vec<Block> = part.children.iter().filter(|r| r.is::<TableRow>()).map(|row| table_row(row, aligns, header, ctx)).collect();
        let part_range = match (rows.first(), rows.last()) {
            (Some(a), Some(b)) => a.range.start..b.range.end,
            _ => span(part),
        };
        if header {
            let delim = line_end(ctx.src, part_range.end.max(range.start)) + 1;
            if delim < ctx.src.len() {
                marks.push(delim..line_content_end(ctx.src, delim));
            }
        }
        let kind = if header { BlockKind::TableHead } else { BlockKind::TableBody };
        parts.push(Block { kind, range: part_range, marks: Vec::new(), children: rows, inlines: Vec::new() });
    }
    Block { kind: BlockKind::Table, range, marks, children: parts, inlines: Vec::new() }
}

fn table_row(row: &Node, aligns: &[ColumnAlignment], header: bool, ctx: &mut Ctx) -> Block {
    let range = span(row);
    let mut cells = Vec::new();
    for (i, cell) in row.children.iter().filter(|c| c.is::<TableCell>()).enumerate() {
        let cell_range = span(cell);
        let run: Vec<&Node> = cell.children.iter().collect();
        let content = match run.first() {
            Some(first) => span(first).start..run_end(ctx.src, &run).min(cell_range.end.max(span(first).start)),
            None => cell_range.clone(),
        };
        let align = match aligns.get(i) {
            Some(ColumnAlignment::Left) => Align::Left,
            Some(ColumnAlignment::Right) => Align::Right,
            Some(ColumnAlignment::Center) => Align::Center,
            _ => Align::None,
        };
        let inlines = inlines(&run, content, ctx.src);
        cells.push(Block { kind: BlockKind::TableCell { header, align }, range: cell_range, marks: Vec::new(), children: Vec::new(), inlines });
    }
    let line = &ctx.src[range.clone()];
    let mut marks = Vec::new();
    let mut escaped = false;
    for (i, b) in line.bytes().enumerate() {
        let at = range.start + i;
        if b == b'|' && !escaped && !cells.iter().any(|c| c.range.contains(&at)) {
            marks.push(at..at + 1);
        }
        escaped = b == b'\\' && !escaped;
    }
    Block { kind: BlockKind::TableRow, range, marks, children: cells, inlines: Vec::new() }
}

fn skip_ranges(inlines: &[Inline], out: &mut Vec<Range<usize>>) {
    for i in inlines {
        match i.kind {
            InlineKind::Text { .. } | InlineKind::SoftBreak | InlineKind::HardBreak => {}
            InlineKind::Emphasis | InlineKind::Strong | InlineKind::Strike => skip_ranges(&i.children, out),
            _ => out.push(i.range.clone()),
        }
    }
}

fn label_end(src: &str, from: usize, end: usize, kids: &[Inline]) -> usize {
    let mut skips = Vec::new();
    skip_ranges(kids, &mut skips);
    let b = src.as_bytes();
    let mut depth = 1;
    let mut i = from;
    while i < end {
        if let Some(s) = skips.iter().find(|s| s.start == i && s.end > i) {
            i = s.end;
            continue;
        }
        match b[i] {
            b'\\' => i += 1,
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
        i += 1;
    }
    end
}

fn wrap(kind: InlineKind, range: Range<usize>, marks: Vec<Range<usize>>, children: Vec<Inline>) -> Inline {
    Inline { kind, range, marks, children }
}

fn inlines(nodes: &[&Node], content: Range<usize>, src: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < nodes.len() {
        let node = nodes[i];
        let next_start = |j: usize| nodes.get(j).map_or(content.end, |n| span(n).start);
        if is_text(node) {
            let start = span(node).start;
            let mut text = String::new();
            let mut marks = Vec::new();
            while i < nodes.len() && is_text(nodes[i]) {
                if let Some(t) = nodes[i].cast::<Text>() {
                    text.push_str(&t.content);
                } else if let Some(t) = nodes[i].cast::<TextSpecial>() {
                    text.push_str(&t.content);
                    if t.info == "escape" {
                        let at = span(nodes[i]).start;
                        marks.push(at..at + 1);
                    }
                }
                i += 1;
            }
            let end = next_start(i).max(start);
            out.push(wrap(InlineKind::Text { text }, start..end, marks, Vec::new()));
            continue;
        }
        let range = span(node);
        i += 1;
        if is_break(node) {
            let end = next_start(i).max(range.end);
            let marks = if src.as_bytes().get(range.start) == Some(&b'\\') { one(range.start..range.start + 1) } else { Vec::new() };
            let kind = if node.is::<Hardbreak>() { InlineKind::HardBreak } else { InlineKind::SoftBreak };
            out.push(wrap(kind, range.start..end, marks, Vec::new()));
            continue;
        }
        out.push(inline(node, range, src));
    }
    out
}

fn delimited(node: &Node, kind: InlineKind, range: Range<usize>, n: usize, src: &str) -> Inline {
    let inner = (range.start + n).min(range.end)..range.end.saturating_sub(n).max(range.start + n).min(range.end);
    let kids: Vec<&Node> = node.children.iter().collect();
    let children = inlines(&kids, inner.clone(), src);
    wrap(kind, range.clone(), vec![range.start..inner.start, inner.end..range.end], children)
}

fn inline(node: &Node, range: Range<usize>, src: &str) -> Inline {
    if node.is::<Em>() {
        return delimited(node, InlineKind::Emphasis, range, 1, src);
    }
    if node.is::<Strong>() {
        return delimited(node, InlineKind::Strong, range, 2, src);
    }
    if node.is::<Strikethrough>() {
        return delimited(node, InlineKind::Strike, range, 2, src);
    }
    if let Some(c) = node.cast::<CodeInline>() {
        let code = node.children.iter().filter_map(|t| t.cast::<Text>().map(|t| t.content.clone())).collect();
        let n = c.marker_len.min(range.len() / 2);
        return wrap(InlineKind::Code { code }, range.clone(), vec![range.start..range.start + n, range.end - n..range.end], Vec::new());
    }
    if let Some(m) = node.cast::<InlineMath>() {
        let n = if m.display { 2 } else { 1 };
        return wrap(InlineKind::Math { latex: m.latex.clone(), display: m.display }, range.clone(), vec![range.start..range.start + n, range.end - n..range.end], Vec::new());
    }
    if node.is::<EscapedDollar>() {
        return wrap(InlineKind::EscapedDollar, range.clone(), one(range.start..range.start + 1), Vec::new());
    }
    if let Some(w) = node.cast::<WikiLink>() {
        let open = if w.embed { 3 } else { 2 };
        return wrap(InlineKind::WikiLink { raw: w.raw.clone(), embed: w.embed }, range.clone(), vec![range.start..range.start + open, range.end - 2..range.end], Vec::new());
    }
    if let Some(h) = node.cast::<HtmlInline>() {
        return wrap(InlineKind::Html { html: h.content.clone() }, range, Vec::new(), Vec::new());
    }
    if let Some(s) = node.cast::<SpacedImage>() {
        let label = range.start + 2 + s.alt.len();
        let kind = InlineKind::Image { src: s.src.clone(), title: None, alt: s.alt.clone(), written: Some(s.written.clone()) };
        return wrap(kind, range.clone(), vec![range.start..range.start + 2, label..range.end], Vec::new());
    }
    if let Some(a) = node.cast::<Autolink>() {
        let inner = range.start + 1..range.end.saturating_sub(1).max(range.start + 1);
        let kids: Vec<&Node> = node.children.iter().collect();
        let children = inlines(&kids, inner.clone(), src);
        return wrap(InlineKind::Link { href: a.url.clone(), title: None }, range.clone(), vec![range.start..inner.start, inner.end..range.end], children);
    }
    let image = node.cast::<Image>();
    if node.is::<Link>() || image.is_some() {
        let open = if image.is_some() { 2 } else { 1 };
        let kids: Vec<&Node> = node.children.iter().collect();
        let rough = inlines(&kids, range.start + open..range.end, src);
        let end = label_end(src, range.start + open, range.end, &rough);
        let marks = vec![range.start..range.start + open, end..range.end];
        return match (node.cast::<Link>(), image) {
            (Some(l), _) => {
                let children = inlines(&kids, range.start + open..end, src);
                wrap(InlineKind::Link { href: l.url.clone(), title: l.title.clone() }, range, marks, children)
            }
            (_, Some(img)) => {
                let alt = src[range.start + open..end].to_owned();
                wrap(InlineKind::Image { src: img.url.clone(), title: img.title.clone(), alt, written: None }, range, marks, Vec::new())
            }
            _ => wrap(InlineKind::Text { text: String::new() }, range, Vec::new(), Vec::new()),
        };
    }
    wrap(InlineKind::Text { text: node.collect_text() }, range, Vec::new(), Vec::new())
}
