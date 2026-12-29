use crate::markdown::Align;

use super::inline::{self, Place};
use super::model::{Block, List, Piece, Table, numbered};

const RULE: &str = "* * *";
const OTHER_RULE: &str = "---";

fn indented(text: &str, first: &str, width: usize) -> String {
    let mut out = String::with_capacity(text.len() + first.len());
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if i == 0 {
            out.push_str(if line.is_empty() { first.trim_end() } else { first });
        } else if !line.is_empty() {
            out.extend(std::iter::repeat_n(' ', width));
        }
        out.push_str(line);
    }
    out
}

fn quoted(text: &str) -> String {
    text.split('\n').map(|line| if line.is_empty() { ">".to_owned() } else { format!("> {line}") }).collect::<Vec<_>>().join("\n")
}

fn fenced(language: &str, code: &str) -> String {
    let longest = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}{language}\n{code}\n{fence}")
}

fn list(list: List, other_mark: bool) -> String {
    let items = numbered(list.start, list.items).map(|(number, item)| {
        let mark = match (number, other_mark) {
            (Some(n), false) => format!("{n}. "),
            (Some(n), true) => format!("{n}) "),
            (None, false) => "- ".to_owned(),
            (None, true) => "* ".to_owned(),
        };
        let width = mark.len();
        let task = match item.task {
            Some(true) => "[x] ",
            Some(false) => "[ ] ",
            None => "",
        };
        let mut text = blocks(item.blocks, true);
        if mark == "* " && text.starts_with(RULE) {
            text.replace_range(..RULE.len(), OTHER_RULE);
        }
        indented(&text, &format!("{mark}{task}"), width)
    });
    items.collect::<Vec<_>>().join("\n")
}

fn table(table: Table) -> String {
    let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
    let row = |cells: Vec<Vec<Piece>>| {
        let missing = columns - cells.len();
        let mut out = String::from("|");
        for cell in cells {
            out.push_str(&format!(" {} |", inline::write(&cell, Place::Cell)));
        }
        out.push_str(&"  |".repeat(missing));
        out
    };
    let mut rows = table.rows.into_iter();
    let mut lines: Vec<String> = rows.next().map(row).into_iter().collect();
    let marks = (0..columns).map(|i| match table.aligns.get(i) {
        Some(Align::Left) => ":---",
        Some(Align::Right) => "---:",
        Some(Align::Center) => ":---:",
        _ => "---",
    });
    lines.push(format!("| {} |", marks.collect::<Vec<_>>().join(" | ")));
    lines.extend(rows.map(row));
    lines.join("\n")
}

fn interrupts_text(list: &List) -> bool {
    list.start.is_none_or(|start| start == 1) && list.items.first().is_some_and(|item| !item.blocks.is_empty())
}

pub fn blocks(blocks: Vec<Block>, in_item: bool) -> String {
    let mut out = String::new();
    let mut after_text = false;
    let mut last_list: Option<(bool, bool)> = None;
    for block in blocks {
        let close = in_item && after_text && matches!(&block, Block::List(list) if interrupts_text(list));
        after_text = matches!(block, Block::Paragraph(_));
        let mut this_list = None;
        let text = match block {
            Block::Paragraph(pieces) => inline::write(&pieces, Place::Line),
            Block::Heading(level, pieces) => format!("{} {}", "#".repeat(level), inline::write(&pieces, Place::Heading)),
            Block::Code { language, code } => fenced(&language, &code),
            Block::Rule => RULE.to_owned(),
            Block::Quote(inner) => quoted(&self::blocks(inner, false)),
            Block::List(found) => {
                let ordered = found.start.is_some();
                let other = last_list.is_some_and(|(before, other)| before == ordered && !other);
                this_list = Some((ordered, other));
                list(found, other)
            }
            Block::Table(found) => table(found),
            Block::Listed(listed) => inline::write(&listed.pieces, Place::Line),
        };
        last_list = this_list;
        if !out.is_empty() {
            out.push_str(if close { "\n" } else { "\n\n" });
        }
        out.push_str(&text);
    }
    out
}
