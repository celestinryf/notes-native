use std::collections::HashSet;
use std::rc::Rc;

use crate::js::js_regex;
use crate::markdown::Align;

use super::dom::{Dom, Marker, NodeKind, ROOT};
use super::model::{Block, Item, Link, List, Listed, Piece, Style, Table, What, flattened, paragraphs, tidied};

pub const MAX_NEST: usize = 40;
pub const MAX_CELLS: usize = 1_000_000;
pub const MAX_SPAN: usize = 100;
const WORD_LEVELS: usize = 9;
const LAST_NUMBER: usize = 999_999_999;
const BOLD_WEIGHT: u32 = 600;
const KEPT_LINKS: [&str; 4] = ["http", "https", "mailto", "note"];
const KEPT_PICTURES: [&str; 2] = ["http", "https"];

const DROPPED: [&str; 18] = [
    "script",
    "style",
    "noscript",
    "template",
    "iframe",
    "object",
    "embed",
    "head",
    "title",
    "svg",
    "canvas",
    "video",
    "audio",
    "select",
    "datalist",
    "annotation",
    "annotation-xml",
    "rp",
];

fn is_block(tag: &str) -> bool {
    matches!(
        tag,
        "address"
            | "article"
            | "aside"
            | "body"
            | "center"
            | "dd"
            | "details"
            | "dialog"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "header"
            | "hgroup"
            | "html"
            | "legend"
            | "main"
            | "nav"
            | "p"
            | "search"
            | "section"
            | "summary"
            | "blockquote"
            | "ul"
            | "ol"
            | "menu"
            | "dir"
            | "li"
            | "table"
            | "caption"
            | "thead"
            | "tbody"
            | "tfoot"
            | "tr"
            | "td"
            | "th"
    )
}

fn heading_level(tag: &str) -> Option<usize> {
    let level = tag.strip_prefix('h')?.parse().ok()?;
    (1..=6).contains(&level).then_some(level)
}

struct Css<'a>(Vec<(String, &'a str)>);

impl<'a> Css<'a> {
    fn of(dom: &'a Dom, id: usize) -> Self {
        let style = dom.attr(id, "style").unwrap_or("");
        Self(style.split(';').filter_map(|rule| rule.split_once(':')).map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim())).collect())
    }

    fn get(&self, wanted: &str) -> Option<String> {
        self.0.iter().rev().find(|(name, _)| name == wanted).map(|(_, value)| value.split('!').next().unwrap_or("").trim().to_ascii_lowercase())
    }

    fn is(&self, name: &str, value: &str) -> bool {
        self.get(name).is_some_and(|v| v == value)
    }

    fn bold(&self) -> Option<bool> {
        let weight = self.get("font-weight")?;
        match weight.as_str() {
            "bold" | "bolder" => Some(true),
            "normal" | "lighter" => Some(false),
            number => number.parse::<u32>().ok().map(|n| n >= BOLD_WEIGHT),
        }
    }

    fn italic(&self) -> Option<bool> {
        self.get("font-style").and_then(|style| match style.as_str() {
            "normal" => Some(false),
            slanted if slanted.starts_with("italic") || slanted.starts_with("oblique") => Some(true),
            _ => None,
        })
    }

    fn strike(&self) -> bool {
        ["text-decoration", "text-decoration-line"].iter().any(|name| self.get(name).is_some_and(|v| v.contains("line-through")))
    }

    fn keeps_lines(&self) -> Option<bool> {
        self.get("white-space").map(|v| v.starts_with("pre"))
    }

    fn monospaced(&self) -> bool {
        self.get("font-family").is_some_and(|fonts| ["mono", "consolas", "menlo", "courier"].iter().any(|name| fonts.contains(name)))
    }
}

fn scheme(address: &str) -> Option<String> {
    let (scheme, _) = address.split_once(':')?;
    let named = scheme.starts_with(|c: char| c.is_ascii_alphabetic()) && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    named.then(|| scheme.to_ascii_lowercase())
}

fn address(written: &str, kept: &[&str]) -> Option<String> {
    let plain: String = written.trim_matches(|c: char| c <= ' ').chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
    scheme(&plain).filter(|s| kept.contains(&s.as_str())).map(|_| plain)
}

fn is_one_pixel(dom: &Dom, id: usize, css: &Css) -> bool {
    ["width", "height"].iter().all(|side| {
        let written = css.get(side).or_else(|| dom.attr(id, side).map(str::to_owned));
        written.and_then(|v| v.trim().trim_end_matches("px").trim().parse::<f32>().ok()).is_some_and(|px| px <= 1.0)
    })
}

fn language(dom: &Dom, id: usize) -> String {
    let first = dom.nodes[id].children.iter().copied().find(|&child| dom.tag(child) == "code");
    [Some(id), first, dom.nodes[id].parent]
        .into_iter()
        .flatten()
        .filter_map(|id| dom.attr(id, "class"))
        .find_map(|class| js_regex!(r"(?:^|\s)(?:lang(?:uage)?|highlight-(?:text|source))-([A-Za-z0-9_+#.]+)").captures(class).map(|m| m[1].to_owned()))
        .unwrap_or_default()
}

fn all_text(dom: &Dom, id: usize) -> String {
    let mut out = String::new();
    let mut steps = vec![id];
    while let Some(id) = steps.pop() {
        if let NodeKind::Text(text) = &dom.nodes[id].kind {
            out.push_str(text);
        }
        steps.extend(dom.nodes[id].children.iter().rev());
    }
    out
}

fn code_text(dom: &Dom, id: usize) -> String {
    enum Step {
        Enter(usize),
        EndLine,
    }
    let end_line = |out: &mut String| {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
    };
    let mut out = String::new();
    let mut steps: Vec<Step> = dom.nodes[id].children.iter().rev().map(|&child| Step::Enter(child)).collect();
    while let Some(step) = steps.pop() {
        let Step::Enter(id) = step else {
            end_line(&mut out);
            continue;
        };
        if let NodeKind::Text(text) = &dom.nodes[id].kind {
            out.push_str(text);
            continue;
        }
        let tag = dom.tag(id);
        if tag == "br" {
            out.push('\n');
        }
        if DROPPED.contains(&tag) {
            continue;
        }
        if is_block(tag) && !matches!(tag, "td" | "th") {
            end_line(&mut out);
            steps.push(Step::EndLine);
        }
        steps.extend(dom.nodes[id].children.iter().rev().map(|&child| Step::Enter(child)));
    }
    let text = out.replace("\r\n", "\n").replace('\r', "\n");
    text.trim_end_matches('\n').to_owned()
}

fn word_level(css: &Css) -> Option<usize> {
    let list = css.get("mso-list")?;
    let level = js_regex!(r"\blevel(\d+)").captures(&list)?[1].parse::<usize>().ok()?;
    Some(level.min(WORD_LEVELS))
}

fn word_number(mark: &str) -> Option<u32> {
    let mark = mark.trim().trim_start_matches('(');
    let inner = mark.strip_suffix(['.', ')'])?;
    if inner.is_empty() || !inner.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') {
        return None;
    }
    Some(inner.rsplit('.').next().and_then(|n| n.parse().ok()).unwrap_or(1))
}

fn word_mark(dom: &Dom, paragraph: usize) -> Option<usize> {
    let mut steps = vec![paragraph];
    while let Some(id) = steps.pop() {
        if Css::of(dom, id).is("mso-list", "ignore") {
            return Some(id);
        }
        steps.extend(dom.nodes[id].children.iter().rev());
    }
    None
}

fn listed_run(run: &mut std::iter::Peekable<std::vec::IntoIter<Listed>>, level: usize) -> Vec<Block> {
    let mut lists: Vec<List> = Vec::new();
    while let Some(next) = run.peek() {
        let deeper = next.level > level;
        if next.level < level {
            break;
        }
        if deeper && let Some(item) = lists.last_mut().and_then(|list| list.items.last_mut()) {
            let inner = next.level;
            item.blocks.extend(listed_run(run, inner));
            continue;
        }
        let Some(listed) = run.next() else { break };
        if lists.last().is_none_or(|list| list.start.is_some() != listed.number.is_some()) {
            lists.push(List { start: listed.number, ..List::default() });
        }
        if let Some(list) = lists.last_mut() {
            list.items.push(Item { task: None, blocks: vec![Block::Paragraph(listed.pieces)] });
        }
    }
    lists.into_iter().map(Block::List).collect()
}

fn with_word_lists(blocks: Vec<Block>) -> Vec<Block> {
    if !blocks.iter().any(|b| matches!(b, Block::Listed(_))) {
        return blocks;
    }
    let mut out = Vec::with_capacity(blocks.len());
    let mut waiting: Vec<Listed> = Vec::new();
    let settle = |waiting: &mut Vec<Listed>, out: &mut Vec<Block>| {
        let mut run = std::mem::take(waiting).into_iter().peekable();
        while let Some(first) = run.peek() {
            let level = first.level;
            out.extend(listed_run(&mut run, level));
        }
    };
    for block in blocks {
        match block {
            Block::Listed(listed) => waiting.push(listed),
            other => {
                settle(&mut waiting, &mut out);
                out.push(other);
            }
        }
    }
    settle(&mut waiting, &mut out);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    Heading(usize),
    Quote,
    List,
    Item,
    Table,
    Cell { columns: usize, rows: usize, align: Align, header: bool },
}

#[derive(Debug, Default)]
struct Grid {
    rows: Vec<Vec<Vec<Piece>>>,
    aligns: Vec<Align>,
    below: Vec<usize>,
}

impl Grid {
    fn fill_joined(&mut self) -> usize {
        let Some(row) = self.rows.last_mut() else { return 0 };
        let mut filled = 0;
        while let Some(left) = self.below.get_mut(row.len()).filter(|left| **left > 0) {
            *left -= 1;
            row.push(Vec::new());
            filled += 1;
        }
        filled
    }

    fn start_row(&mut self) {
        self.rows.push(Vec::new());
    }

    fn add(&mut self, pieces: Vec<Piece>, columns: usize, rows: usize, align: Align) -> usize {
        if self.rows.is_empty() {
            self.start_row();
        }
        let filled = self.fill_joined();
        let first = self.rows.len() == 1;
        let Some(row) = self.rows.last_mut() else { return 0 };
        let mut pieces = Some(pieces);
        for _ in 0..columns {
            let at = row.len();
            if first {
                self.aligns.push(align);
            }
            if rows > 1 {
                if self.below.len() <= at {
                    self.below.resize(at + 1, 0);
                }
                self.below[at] = rows - 1;
            }
            row.push(pieces.take().unwrap_or_default());
        }
        filled + columns
    }

    fn end_row(&mut self) -> usize {
        let mut added = 0;
        let last = self.below.iter().rposition(|&left| left > 0).map_or(0, |i| i + 1);
        while self.rows.last().is_some_and(|row| row.len() < last) {
            added += self.fill_joined();
            if let Some(row) = self.rows.last_mut().filter(|row| row.len() < last) {
                row.push(Vec::new());
                added += 1;
            }
        }
        added
    }
}

#[derive(Debug)]
struct Frame {
    kind: Kind,
    blocks: Vec<Block>,
    pieces: Vec<Piece>,
    list: List,
    task: Option<bool>,
    grid: Grid,
}

impl Frame {
    fn new(kind: Kind) -> Self {
        Self { kind, blocks: Vec::new(), pieces: Vec::new(), list: List::default(), task: None, grid: Grid::default() }
    }

    fn flush(&mut self) {
        for pieces in paragraphs(std::mem::take(&mut self.pieces)) {
            self.push(Block::Paragraph(pieces));
        }
    }

    fn push(&mut self, block: Block) {
        if self.kind != Kind::List {
            if let (Block::List(added), Some(Block::List(before))) = (&block, self.blocks.last_mut())
                && added.implied
                && before.implied
            {
                before.items.extend(added.items.iter().cloned());
                return;
            }
            self.blocks.push(block);
            return;
        }
        match self.list.items.last_mut() {
            Some(item) if matches!(block, Block::List(_)) => item.blocks.push(block),
            _ => self.list.items.push(Item { task: None, blocks: vec![block] }),
        }
    }
}

#[derive(Debug, Clone)]
struct Around {
    style: Style,
    keeps_lines: bool,
    not_code: bool,
}

enum Step {
    Enter(usize),
    Restore(Around),
    EndBlock,
    EndFrame,
    EndRow,
    EndWordItem { level: usize, number: Option<u32>, before: Vec<Piece> },
}

struct Walk<'a> {
    dom: &'a Dom,
    steps: Vec<Step>,
    frames: Vec<Frame>,
    around: Around,
    marked: bool,
    in_fragment: bool,
    found_fragment: bool,
    skipped: HashSet<usize>,
    holds_table: HashSet<usize>,
    cells: usize,
}

fn tables_with_tables(dom: &Dom) -> HashSet<usize> {
    let mut found = HashSet::new();
    let mut seen = vec![false; dom.nodes.len()];
    for id in (0..dom.nodes.len()).filter(|&id| dom.tag(id) == "table") {
        let mut up = dom.nodes[id].parent;
        while let Some(at) = up.filter(|&at| !seen[at]) {
            seen[at] = true;
            if dom.tag(at) == "table" {
                found.insert(at);
            }
            up = dom.nodes[at].parent;
        }
    }
    found
}

fn has_fragment(dom: &Dom) -> bool {
    dom.nodes.iter().any(|node| matches!(node.kind, NodeKind::Fragment(Marker::Start))) && dom.nodes.iter().any(|node| matches!(node.kind, NodeKind::Fragment(Marker::End)))
}

fn cell_count(dom: &Dom, table: usize) -> usize {
    let children = |id: usize| dom.nodes[id].children.iter().copied();
    let rows = children(table).flat_map(|part| if dom.tag(part) == "tr" { vec![part] } else { children(part).filter(|&row| dom.tag(row) == "tr").collect() });
    rows.map(|row| children(row).filter(|&cell| matches!(dom.tag(cell), "td" | "th")).count()).sum()
}

fn align(dom: &Dom, id: usize, css: &Css) -> Align {
    match css.get("text-align").or_else(|| dom.attr(id, "align").map(str::to_ascii_lowercase)).as_deref() {
        Some("left") => Align::Left,
        Some("right") => Align::Right,
        Some("center") => Align::Center,
        _ => Align::None,
    }
}

fn is_task_box(dom: &Dom, id: usize) -> bool {
    dom.tag(id) == "input" && dom.attr(id, "type").is_some_and(|t| t.eq_ignore_ascii_case("checkbox"))
}

impl Walk<'_> {
    fn frame(&mut self) -> &mut Frame {
        if self.frames.is_empty() {
            self.frames.push(Frame::new(Kind::Plain));
        }
        let last = self.frames.len() - 1;
        &mut self.frames[last]
    }

    fn nested(&self) -> usize {
        self.frames.iter().filter(|f| matches!(f.kind, Kind::Quote | Kind::List | Kind::Item)).count()
    }

    fn enter_children(&mut self, id: usize) {
        self.steps.extend(self.dom.nodes[id].children.iter().rev().map(|&child| Step::Enter(child)));
    }

    fn open(&mut self, kind: Kind) {
        self.frame().flush();
        self.frames.push(Frame::new(kind));
        self.steps.push(Step::EndFrame);
    }

    fn add_text(&mut self, text: &str) {
        let style = self.around.style.clone();
        if !self.around.keeps_lines {
            self.frame().pieces.push(Piece::text(text, &style));
            return;
        }
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                self.frame().pieces.push(Piece::line_break());
            }
            self.frame().pieces.push(Piece::text(line, &style));
        }
    }

    fn add_picture(&mut self, id: usize, css: &Css) {
        let alt = self.dom.attr(id, "alt").unwrap_or("").to_owned();
        if is_one_pixel(self.dom, id, css) {
            return;
        }
        let style = Style { code: false, ..self.around.style.clone() };
        match self.dom.attr(id, "src").and_then(|src| address(src, &KEPT_PICTURES)) {
            Some(src) => {
                let title = self.dom.attr(id, "title").unwrap_or("").to_owned();
                self.frame().pieces.push(Piece { what: What::Image { src, alt, title }, style });
            }
            None => self.frame().pieces.push(Piece::text(alt, &style)),
        }
    }

    fn restyle(&mut self, id: usize, tag: &str, css: &Css) {
        let before = self.around.clone();
        let heading = tag == "th" || heading_level(tag).is_some() || matches!(self.frame().kind, Kind::Heading(_) | Kind::Cell { header: true, .. });
        let around = &mut self.around;
        if !around.style.code {
            match (tag, css.bold()) {
                ("b" | "strong", bold) => around.style.bold = bold.unwrap_or(true),
                (_, Some(bold)) if !heading => around.style.bold = bold,
                _ => {}
            }
            match (tag, css.italic()) {
                ("i" | "em", italic) => around.style.italic = italic.unwrap_or(true),
                (_, Some(italic)) => around.style.italic = italic,
                _ => {}
            }
            around.style.strike |= matches!(tag, "s" | "del" | "strike") || css.strike();
            around.style.code = matches!(tag, "code" | "tt" | "samp");
        }
        if tag == "a"
            && let Some(href) = self.dom.attr(id, "href").and_then(|href| address(href, &KEPT_LINKS))
        {
            let title = self.dom.attr(id, "title").unwrap_or("").to_owned();
            around.style.link = Some(Rc::new(Link { href, title }));
        }
        if let Some(keeps) = css.keeps_lines() {
            around.keeps_lines = keeps;
        }
        self.steps.push(Step::Restore(before));
    }

    fn code_block(&mut self, id: usize, tag: &str, css: &Css) -> bool {
        let looks = css.keeps_lines() == Some(true) && (tag == "code" || css.monospaced());
        if tag != "pre" && (self.around.not_code || !looks) {
            return false;
        }
        let code = code_text(self.dom, id);
        if tag != "pre" && !code.contains('\n') {
            self.around.not_code = true;
            return false;
        }
        let frame = self.frame();
        frame.flush();
        if !code.trim().is_empty() {
            let language = language(self.dom, id);
            self.frame().push(Block::Code { language, code });
        }
        true
    }

    fn enter_table(&mut self, id: usize) {
        if self.holds_table.contains(&id) || cell_count(self.dom, id) <= 1 {
            self.frame().flush();
            self.steps.push(Step::EndBlock);
        } else {
            self.open(Kind::Table);
        }
    }

    fn enter_cell(&mut self, id: usize, tag: &str, css: &Css) {
        if self.frame().kind != Kind::Table {
            self.frame().flush();
            self.steps.push(Step::EndBlock);
            return;
        }
        let span = |name: &str| self.dom.attr(id, name).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(1).clamp(1, MAX_SPAN);
        let kind = Kind::Cell { columns: span("colspan"), rows: span("rowspan"), align: align(self.dom, id, css), header: tag == "th" };
        self.open(kind);
    }

    fn enter_word_item(&mut self, id: usize, level: usize) {
        let mark = word_mark(self.dom, id);
        let number = mark.and_then(|mark| word_number(&all_text(self.dom, mark)));
        self.skipped.extend(mark);
        let frame = self.frame();
        frame.flush();
        let before = std::mem::take(&mut frame.pieces);
        self.steps.push(Step::EndWordItem { level, number, before });
    }

    fn enter(&mut self, id: usize) {
        let dom = self.dom;
        match &dom.nodes[id].kind {
            NodeKind::Text(text) => {
                if self.in_fragment {
                    self.add_text(text);
                }
                return;
            }
            NodeKind::Fragment(marker) => {
                self.in_fragment = !self.marked || *marker == Marker::Start;
                self.found_fragment |= self.in_fragment;
                return;
            }
            NodeKind::Document => {
                self.enter_children(id);
                return;
            }
            NodeKind::Other => return,
            NodeKind::Element { .. } => {}
        }
        let tag = dom.tag(id);
        let css = Css::of(dom, id);
        let hidden = dom.attr(id, "hidden").is_some() || css.is("display", "none") || css.is("visibility", "hidden") || css.is("mso-hide", "all");
        if hidden || DROPPED.contains(&tag) || self.skipped.contains(&id) {
            return;
        }
        if css.is("mso-list", "ignore") {
            let mark = all_text(dom, id);
            self.add_text(&format!("{} ", mark.trim()));
            return;
        }
        if !self.in_fragment && matches!(tag, "br" | "hr" | "img") {
            return;
        }
        match tag {
            "br" => {
                self.frame().pieces.push(Piece::line_break());
                return;
            }
            "hr" => {
                self.frame().flush();
                self.frame().push(Block::Rule);
                return;
            }
            "img" => {
                self.add_picture(id, &css);
                return;
            }
            "input" => {
                if is_task_box(dom, id)
                    && let Some(item) = self.frames.iter_mut().rev().find(|f| f.kind == Kind::Item)
                    && item.task.is_none()
                    && item.blocks.is_empty()
                {
                    item.task = Some(dom.attr(id, "checked").is_some());
                }
                return;
            }
            _ => {}
        }
        self.restyle(id, tag, &css);
        if self.code_block(id, tag, &css) {
            return;
        }
        let room = self.nested() < MAX_NEST;
        match tag {
            "blockquote" if room => self.open(Kind::Quote),
            "ul" | "ol" | "menu" | "dir" if room => {
                self.open(Kind::List);
                let start = dom.attr(id, "start").and_then(|n| n.trim().parse::<u32>().ok()).unwrap_or(1);
                self.frame().list.start = (tag == "ol").then_some(start);
            }
            "li" if room => self.open(Kind::Item),
            "table" => self.enter_table(id),
            "tr" if self.frame().kind == Kind::Table => {
                self.frame().grid.start_row();
                self.steps.push(Step::EndRow);
            }
            "td" | "th" => self.enter_cell(id, tag, &css),
            _ => {
                let in_heading = self.frames.iter().any(|f| matches!(f.kind, Kind::Heading(_)));
                if let Some(level) = heading_level(tag).filter(|_| !in_heading) {
                    self.open(Kind::Heading(level));
                } else if let Some(level) = word_level(&css).filter(|_| tag == "p") {
                    self.enter_word_item(id, level);
                } else if is_block(tag) || heading_level(tag).is_some() {
                    self.frame().flush();
                    self.steps.push(Step::EndBlock);
                }
            }
        }
        self.enter_children(id);
    }

    fn end_frame(&mut self) {
        let Some(mut frame) = self.frames.pop() else { return };
        frame.flush();
        let blocks = with_word_lists(frame.blocks);
        let up = self.frame();
        match frame.kind {
            Kind::Plain => up.blocks.extend(blocks),
            Kind::Heading(level) => {
                let pieces: Vec<Piece> = flattened(blocks).into_iter().map(|p| if p.is_break() { Piece::text(" ", &Style::default()) } else { p }).collect();
                let pieces = tidied(pieces);
                if !pieces.is_empty() {
                    up.push(Block::Heading(level, pieces));
                }
            }
            Kind::Quote if !blocks.is_empty() => up.push(Block::Quote(blocks)),
            Kind::List => {
                let mut list = frame.list;
                let empty = list.items.iter().take_while(|item| item.blocks.is_empty()).count();
                list.items.drain(..empty);
                list.start = list.start.map(|start| {
                    let first = (start as usize).saturating_add(empty);
                    if first.saturating_add(list.items.len()) > LAST_NUMBER { 1 } else { u32::try_from(first).unwrap_or(1) }
                });
                if !list.items.is_empty() {
                    up.push(Block::List(list));
                }
            }
            Kind::Item => {
                let item = Item { task: frame.task, blocks };
                if up.kind == Kind::List {
                    up.list.items.push(item);
                } else if !item.blocks.is_empty() {
                    up.push(Block::List(List { start: None, items: vec![item], implied: true }));
                }
            }
            Kind::Table => {
                for block in blocks {
                    up.push(block);
                }
                let mut rows = frame.grid.rows;
                rows.retain(|row| !row.is_empty());
                let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
                let missing: usize = rows.iter().map(|row| columns - row.len()).sum();
                if rows.iter().flatten().any(|cell| !cell.is_empty()) {
                    up.push(Block::Table(Table { aligns: frame.grid.aligns, rows }));
                }
                self.cells += missing;
            }
            Kind::Cell { columns, rows, align, .. } => {
                let added = up.grid.add(flattened(blocks), columns, rows, align);
                self.cells += added;
            }
            Kind::Quote => {}
        }
    }

    fn step(&mut self, step: Step) {
        match step {
            Step::Enter(id) => self.enter(id),
            Step::Restore(around) => self.around = around,
            Step::EndBlock => self.frame().flush(),
            Step::EndFrame => self.end_frame(),
            Step::EndRow => {
                let added = self.frame().grid.end_row();
                self.cells += added;
            }
            Step::EndWordItem { level, number, before } => {
                let frame = self.frame();
                let pieces = tidied(std::mem::replace(&mut frame.pieces, before));
                if !pieces.is_empty() {
                    frame.push(Block::Listed(Listed { level, number, pieces }));
                }
            }
        }
    }
}

pub fn blocks(dom: &Dom) -> Option<Vec<Block>> {
    if has_fragment(dom)
        && let Some(blocks) = blocks_of(dom, true)?
    {
        return Some(blocks);
    }
    blocks_of(dom, false)?
}

fn blocks_of(dom: &Dom, marked: bool) -> Option<Option<Vec<Block>>> {
    let mut walk = Walk {
        dom,
        steps: vec![Step::Enter(ROOT)],
        frames: vec![Frame::new(Kind::Plain)],
        around: Around { style: Style::default(), keeps_lines: false, not_code: false },
        marked,
        in_fragment: !marked,
        found_fragment: !marked,
        skipped: HashSet::new(),
        holds_table: tables_with_tables(dom),
        cells: 0,
    };
    while let Some(step) = walk.steps.pop() {
        walk.step(step);
        if walk.cells > MAX_CELLS {
            return None;
        }
    }
    let mut root = walk.frames.pop()?;
    root.flush();
    Some(walk.found_fragment.then(|| with_word_lists(root.blocks)))
}
