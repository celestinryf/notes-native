use std::rc::Rc;

use crate::markdown::Align;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub href: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<Rc<Link>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Text(String),
    Break,
    Image { src: String, alt: String, title: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub what: What,
    pub style: Style,
}

impl Piece {
    pub fn text(text: impl Into<String>, style: &Style) -> Self {
        Self { what: What::Text(text.into()), style: style.clone() }
    }

    pub fn line_break() -> Self {
        Self { what: What::Break, style: Style::default() }
    }

    pub fn is_break(&self) -> bool {
        self.what == What::Break
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub level: usize,
    pub number: Option<u32>,
    pub pieces: Vec<Piece>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Paragraph(Vec<Piece>),
    Heading(usize, Vec<Piece>),
    Code { language: String, code: String },
    Rule,
    Quote(Vec<Block>),
    List(List),
    Table(Table),
    Listed(Listed),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Item {
    pub task: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct List {
    pub start: Option<u32>,
    pub items: Vec<Item>,
    pub implied: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    pub aligns: Vec<Align>,
    pub rows: Vec<Vec<Vec<Piece>>>,
}

fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{0C}')
}

fn push_text(out: &mut Vec<Piece>, text: String, style: Style) {
    if let Some(Piece { what: What::Text(held), style: before }) = out.last_mut()
        && *before == style
    {
        held.push_str(&text);
    } else if !text.is_empty() {
        out.push(Piece { what: What::Text(text), style });
    }
}

fn trim_text_end(pieces: &mut Vec<Piece>) {
    while let Some(Piece { what: What::Text(text), .. }) = pieces.last_mut() {
        text.truncate(text.trim_end().len());
        if !text.is_empty() {
            return;
        }
        pieces.pop();
    }
}

fn trim_end(pieces: &mut Vec<Piece>) {
    trim_text_end(pieces);
    while pieces.last().is_some_and(Piece::is_break) {
        pieces.pop();
        trim_text_end(pieces);
    }
}

fn add_space(out: &mut Vec<Piece>, space: Option<Style>, next: &Style) {
    let Some(mut style) = space else { return };
    let kept = out.last().is_some_and(|before| before.style.link == style.link) && next.link == style.link;
    if !kept {
        style.link = None;
    }
    style.code = false;
    push_text(out, " ".to_owned(), style);
}

pub fn tidied(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::with_capacity(pieces.len());
    let mut at_line_start = true;
    let mut space: Option<Style> = None;
    for piece in pieces {
        match piece.what {
            What::Text(text) => {
                let mut kept = String::with_capacity(text.len());
                for c in text.chars() {
                    if at_line_start && c.is_whitespace() {
                        continue;
                    }
                    if is_blank(c) {
                        space.get_or_insert_with(|| piece.style.clone());
                        continue;
                    }
                    if kept.is_empty() {
                        add_space(&mut out, space.take(), &piece.style);
                    } else if space.take().is_some() {
                        kept.push(' ');
                    }
                    kept.push(c);
                    at_line_start = false;
                }
                push_text(&mut out, kept, piece.style);
            }
            What::Break => {
                trim_text_end(&mut out);
                if !out.is_empty() {
                    out.push(piece);
                }
                at_line_start = true;
                space = None;
            }
            What::Image { .. } => {
                add_space(&mut out, space.take(), &piece.style);
                out.push(piece);
                at_line_start = false;
            }
        }
    }
    trim_end(&mut out);
    out
}

pub fn joined(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out = Vec::with_capacity(pieces.len());
    for piece in pieces {
        match piece.what {
            What::Text(text) => push_text(&mut out, text, piece.style),
            _ => out.push(piece),
        }
    }
    out
}

pub fn paragraphs(pieces: Vec<Piece>) -> Vec<Vec<Piece>> {
    let mut out: Vec<Vec<Piece>> = vec![Vec::new()];
    let mut breaks = 0;
    for piece in tidied(pieces) {
        if piece.is_break() {
            breaks += 1;
            continue;
        }
        if breaks > 1 {
            out.push(Vec::new());
        }
        if let Some(last) = out.last_mut() {
            if breaks == 1 {
                last.push(Piece::line_break());
            }
            last.push(piece);
        }
        breaks = 0;
    }
    out.retain(|p| !p.is_empty());
    out
}

fn add_line(out: &mut Vec<Piece>, line: Vec<Piece>) {
    if !out.is_empty() && !line.is_empty() {
        out.push(Piece::line_break());
    }
    out.extend(line);
}

pub fn flattened(blocks: Vec<Block>) -> Vec<Piece> {
    let mut out = Vec::new();
    for block in blocks {
        match block {
            Block::Paragraph(pieces) | Block::Heading(_, pieces) => add_line(&mut out, pieces),
            Block::Listed(listed) => add_line(&mut out, marked(listed.number, listed.pieces)),
            Block::Code { code, .. } => {
                let style = Style { code: true, ..Style::default() };
                for line in code.lines().filter(|line| !line.trim().is_empty()) {
                    add_line(&mut out, vec![Piece::text(line, &style)]);
                }
            }
            Block::Rule => {}
            Block::Quote(inner) => add_line(&mut out, flattened(inner)),
            Block::List(list) => {
                for (number, item) in numbered(list.start, list.items) {
                    add_line(&mut out, marked(number, flattened(item.blocks)));
                }
            }
            Block::Table(table) => {
                for row in table.rows {
                    let mut line = Vec::new();
                    for cell in row {
                        line.push(Piece::text(" ", &Style::default()));
                        line.extend(cell);
                    }
                    add_line(&mut out, line);
                }
            }
        }
    }
    out
}

fn marked(number: Option<u32>, pieces: Vec<Piece>) -> Vec<Piece> {
    if pieces.is_empty() {
        return pieces;
    }
    let mark = number.map_or_else(|| "- ".to_owned(), |n| format!("{n}. "));
    let mut line = vec![Piece::text(mark, &Style::default())];
    line.extend(pieces);
    line
}

pub fn numbered(start: Option<u32>, items: Vec<Item>) -> impl Iterator<Item = (Option<u32>, Item)> {
    items.into_iter().enumerate().map(move |(i, item)| (start.map(|n| n.saturating_add(u32::try_from(i).unwrap_or(u32::MAX))), item))
}

fn is_rich(pieces: &[Piece]) -> bool {
    pieces.iter().any(|p| !p.is_break() && (p.style != Style::default() || matches!(p.what, What::Image { .. })))
}

pub fn says_more_than_text(blocks: &[Block]) -> bool {
    blocks.iter().any(|block| match block {
        Block::Paragraph(pieces) => is_rich(pieces),
        _ => true,
    })
}
