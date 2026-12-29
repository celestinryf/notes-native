use super::word_page::{Node, Tag};
use crate::js;
use crate::markdown::is_punct;

fn is_mark(tag: &Tag) -> bool {
    matches!(tag, Tag::Strong | Tag::Emphasis | Tag::Strike)
}

fn is_letter(c: char) -> bool {
    !js::is_space(c) && !is_punct(c)
}

const ROOM_FOR_COPIES: usize = 4 * 1024 * 1024;

pub fn with_marks_that_read(nodes: Vec<Node>) -> Vec<Node> {
    let mut room = ROOM_FOR_COPIES;
    marks_in(nodes, true, &mut room)
}

fn marks_in(nodes: Vec<Node>, splits: bool, room: &mut usize) -> Vec<Node> {
    let mut read = Vec::with_capacity(nodes.len());
    for node in nodes {
        match node {
            Node::Element { tag, children } => {
                let splits = splits && !matches!(tag, Tag::Heading(_));
                let mut children = marks_in(children, splits, room);
                if tag.is_block() {
                    if matches!(tag, Tag::Item { .. } | Tag::Heading(_)) {
                        without_breaks_at_the_edges(&mut children);
                    }
                    read.push(Node::Element { tag, children });
                } else {
                    around_breaks(tag, children, splits.then_some(&mut *room), &mut read);
                }
            }
            Node::Table(rows) => {
                let mut cells = |row: Vec<Vec<Node>>| row.into_iter().map(|cell| marks_in(cell, false, room)).collect();
                read.push(Node::Table(rows.into_iter().map(&mut cells).collect()));
            }
            node => read.push(node),
        }
    }
    beside_letters(read)
}

fn breaks_at_the_end(nodes: &[Node]) -> usize {
    nodes.iter().rev().take_while(|node| matches!(node, Node::Break)).count()
}

fn breaks_at_the_start(nodes: &[Node]) -> usize {
    nodes.iter().take_while(|node| matches!(node, Node::Break)).count()
}

fn without_breaks_at_the_edges(nodes: &mut Vec<Node>) {
    nodes.truncate(nodes.len() - breaks_at_the_end(nodes));
    nodes.drain(..breaks_at_the_start(nodes));
}

fn copy_size(tag: &Tag) -> usize {
    size_of::<Node>() + if let Tag::Link(href) = tag { href.len() } else { 0 }
}

fn around_breaks(tag: Tag, children: Vec<Node>, mut room: Option<&mut usize>, out: &mut Vec<Node>) {
    let mut part: Vec<Node> = Vec::new();
    let mut breaks = 0;
    let add_breaks = |nodes: &mut Vec<Node>, count: usize| nodes.extend((0..count).map(|_| Node::Break));
    for child in children {
        if matches!(child, Node::Break) {
            breaks += 1;
            continue;
        }
        let splits = breaks > 1 && room.as_mut().and_then(|room| room.checked_sub(copy_size(&tag)).map(|left| **room = left)).is_some();
        if part.is_empty() {
            add_breaks(out, breaks);
        } else if splits {
            out.push(Node::Element { tag: tag.clone(), children: std::mem::take(&mut part) });
            add_breaks(out, breaks);
        } else {
            add_breaks(&mut part, breaks);
        }
        breaks = 0;
        part.push(child);
    }
    out.push(Node::Element { tag, children: part });
    add_breaks(out, breaks);
}

#[derive(Clone, Copy)]
enum End {
    First,
    Last,
}

fn at_end(nodes: &[Node], end: End) -> Option<&Node> {
    match end {
        End::First => nodes.first(),
        End::Last => nodes.last(),
    }
}

fn char_at(node: &Node, end: End) -> Option<char> {
    match (node, end) {
        (Node::Text(text), End::First) => text.chars().next(),
        (Node::Text(text), End::Last) => text.chars().next_back(),
        (Node::Break, _) => Some('\n'),
        (Node::Element { tag, children }, _) if is_mark(tag) => {
            let inside = at_end(children, end)?;
            match inside {
                Node::Element { tag: inner, .. } if is_mark(inner) && (*inner == Tag::Strike) != (*tag == Tag::Strike) => Some('*'),
                _ => char_at(inside, end),
            }
        }
        _ => Some(')'),
    }
}

fn take_signs(node: &mut Node, end: End) -> String {
    let Node::Element { tag, children } = node else { return String::new() };
    if !is_mark(tag) {
        return String::new();
    }
    let inside = match end {
        End::First => children.first_mut(),
        End::Last => children.last_mut(),
    };
    let (taken, is_empty) = match inside {
        Some(Node::Text(text)) => {
            let taken = match end {
                End::First => {
                    let kept = text.trim_start_matches(is_punct).len();
                    let rest = text.split_off(text.len() - kept);
                    std::mem::replace(text, rest)
                }
                End::Last => text.split_off(text.trim_end_matches(is_punct).len()),
            };
            (taken, text.is_empty())
        }
        Some(inner) => (take_signs(inner, end), matches!(inner, Node::Element { children, .. } if children.is_empty())),
        None => return String::new(),
    };
    if is_empty {
        match end {
            End::First => drop(children.remove(0)),
            End::Last => drop(children.pop()),
        }
    }
    taken
}

fn is_starred(node: &Node) -> bool {
    matches!(node, Node::Element { tag: Tag::Strong | Tag::Emphasis, .. })
}

fn is_beside_a_letter(node: &Node, beside: Option<&Node>, end: End) -> bool {
    let Some(beside) = beside else { return false };
    let reads_through = matches!(beside, Node::Text(_)) || is_starred(node) && is_starred(beside);
    reads_through && char_at(beside, end).is_some_and(is_letter)
}

fn add(nodes: &mut Vec<Node>, node: Node) {
    match (nodes.last_mut(), node) {
        (Some(Node::Text(so_far)), Node::Text(text)) => so_far.push_str(&text),
        (Some(Node::Element { tag: open, children: so_far }), Node::Element { tag, children }) if *open == Tag::Strike && tag == Tag::Strike => {
            children.into_iter().for_each(|child| add(so_far, child));
        }
        (_, node) => nodes.push(node),
    }
}

fn beside_letters(nodes: Vec<Node>) -> Vec<Node> {
    let mut waiting: Vec<Node> = nodes.into_iter().rev().collect();
    let mut read: Vec<Node> = Vec::with_capacity(waiting.len());
    while let Some(mut node) = waiting.pop() {
        if !matches!(&node, Node::Element { tag, .. } if is_mark(tag)) {
            add(&mut read, node);
            continue;
        }
        let starts_badly = |node: &Node, read: &[Node]| is_beside_a_letter(node, read.last(), End::Last) && char_at(node, End::First).is_some_and(is_punct);
        let ends_badly = |node: &Node, waiting: &[Node]| is_beside_a_letter(node, waiting.last(), End::First) && char_at(node, End::Last).is_some_and(is_punct);
        let mut signs = String::new();
        if starts_badly(&node, &read) {
            signs = take_signs(&mut node, End::First);
        }
        if !signs.is_empty() {
            add(&mut read, Node::Text(std::mem::take(&mut signs)));
        }
        if ends_badly(&node, &waiting) {
            signs = take_signs(&mut node, End::Last);
        }
        if !signs.is_empty() {
            waiting.push(Node::Text(signs));
        }
        let still = starts_badly(&node, &read) || ends_badly(&node, &waiting);
        match node {
            Node::Element { children, .. } if still => waiting.extend(children.into_iter().rev()),
            node => add(&mut read, node),
        }
    }
    read
}
