use std::cmp::min;

use markdown_it::common::sourcemap::SourcePos;
use markdown_it::generics::inline::emph_pair::{EmphMarker, EmphPairScanner};
use markdown_it::parser::extset::NodeExt;
use markdown_it::parser::inline::{InlineRule, InlineState};
use markdown_it::plugins::cmark::inline::emphasis::{Em, Strong};
use markdown_it::plugins::extra::strikethrough::Strikethrough;
use markdown_it::{MarkdownIt, Node};

use crate::js::js_regex;

pub fn add(md: &mut MarkdownIt) {
    md.inline.add_rule::<Delimiters<'*', true>>().before::<EmphPairScanner<'*', true>>();
    md.inline.add_rule::<Delimiters<'_', false>>().before::<EmphPairScanner<'_', false>>();
    md.inline.add_rule::<Delimiters<'~', true>>().before::<EmphPairScanner<'~', true>>();
    md.inline.remove_rule::<EmphPairScanner<'*', true>>();
    md.inline.remove_rule::<EmphPairScanner<'_', false>>();
    md.inline.remove_rule::<EmphPairScanner<'~', true>>();
}

fn is_space(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}')
}

pub(crate) fn is_punct(c: char) -> bool {
    let mut buf = [0; 4];
    c.is_ascii_punctuation() || js_regex!(r"^[\p{P}\p{S}]$", "u").is_match(c.encode_utf8(&mut buf))
}

struct Run {
    length: usize,
    open: bool,
    close: bool,
}

fn scan(state: &InlineState, marker: char, can_split_word: bool) -> Run {
    let last = state.src[..state.pos].chars().next_back().unwrap_or(' ');
    let rest = &state.src[state.pos..state.pos_max];
    let length = rest.len() - rest.trim_start_matches(marker).len();
    let next = rest[length..].chars().next().unwrap_or(' ');
    let (last_space, next_space) = (is_space(last), is_space(next));
    let (last_punct, next_punct) = (is_punct(last), is_punct(next));
    let left = !next_space && (!next_punct || last_space || last_punct);
    let right = !last_space && (!last_punct || next_space || next_punct);
    let (open, close) = if can_split_word { (left, right) } else { (left && (!right || last_punct), right && (!left || next_punct)) };
    Run { length, open, close }
}

#[derive(Debug, Default)]
struct OpenersBottom<const MARKER: char>([usize; 6]);

impl<const MARKER: char> NodeExt for OpenersBottom<MARKER> {}

fn pair_node(marker: char, len: usize) -> Option<Node> {
    match (marker, len) {
        ('~', 2) => Some(Node::new(Strikethrough { marker })),
        ('~', _) => None,
        (_, 1) => Some(Node::new(Em { marker })),
        (_, 2) => Some(Node::new(Strong { marker })),
        _ => None,
    }
}

fn odd_match(opener: &EmphMarker, closer: &EmphMarker) -> bool {
    (opener.close || closer.open) && (opener.length + closer.length).is_multiple_of(3) && (!opener.length.is_multiple_of(3) || !closer.length.is_multiple_of(3))
}

fn offsets(node: &Node) -> Option<(usize, usize)> {
    node.srcmap.map(|m| m.get_byte_offsets())
}

fn match_closer<const MARKER: char>(state: &mut InlineState, mut closer_node: Node) -> Node {
    let Some(mut closer) = closer_node.cast::<EmphMarker>().cloned() else { return closer_node };
    if state.node.children.is_empty() || !closer.close {
        return closer_node;
    }
    let slot = usize::from(closer.open) * 3 + closer.length % 3;
    let bottom = state.node.ext.get_or_insert_default::<OpenersBottom<MARKER>>().0[slot];
    let mut idx = state.node.children.len() - 1;
    let mut new_bottom = idx;
    while idx > bottom {
        idx -= 1;
        let Some(mut opener) = state.node.children[idx].cast::<EmphMarker>().cloned() else { continue };
        if opener.open && opener.marker == closer.marker && !odd_match(&opener, &closer) {
            while closer.remaining > 0 && opener.remaining > 0 {
                let longest = min(3, min(opener.remaining, closer.remaining));
                let Some((len, mut pair)) = (1..=longest).rev().find_map(|len| pair_node(MARKER, len).map(|n| (len, n))) else { break };
                closer.remaining -= len;
                opener.remaining -= len;
                pair.children = state.node.children.split_off(idx + 1);
                let mut end = 0;
                if let Some((s, e)) = offsets(&closer_node) {
                    closer_node.srcmap = Some(SourcePos::new(s + len, e));
                    end = s + len;
                }
                let mut start = 0;
                if let Some(opener_node) = state.node.children.last_mut()
                    && let Some((s, e)) = offsets(opener_node)
                {
                    opener_node.srcmap = Some(SourcePos::new(s, e - len));
                    start = e - len;
                }
                pair.srcmap = Some(SourcePos::new(start, end));
                if opener.remaining == 0 {
                    state.node.children.pop();
                }
                new_bottom = 0;
                state.node.children.push(pair);
            }
        }
        if opener.remaining > 0 {
            state.node.children[idx].replace(opener);
        }
    }
    if new_bottom != 0 {
        state.node.ext.get_or_insert_default::<OpenersBottom<MARKER>>().0[slot] = new_bottom;
    }
    if closer.remaining > 0 {
        closer_node.replace(closer);
        closer_node
    } else {
        state.node.children.pop().unwrap_or(closer_node)
    }
}

fn inline_pos(state: &InlineState, source: usize) -> usize {
    let line = state.srcmap.partition_point(|&(_, from)| from <= source).saturating_sub(1);
    state.srcmap.get(line).map_or(source, |&(at, from)| at + source.saturating_sub(from))
}

struct Delimiters<const MARKER: char, const CAN_SPLIT_WORD: bool>;

impl<const MARKER: char, const CAN_SPLIT_WORD: bool> InlineRule for Delimiters<MARKER, CAN_SPLIT_WORD> {
    const MARKER: char = MARKER;

    fn check(_: &mut InlineState) -> Option<usize> {
        None
    }

    fn run(state: &mut InlineState) -> Option<(Node, usize)> {
        if !state.src[state.pos..state.pos_max].starts_with(MARKER) {
            return None;
        }
        let run = scan(state, MARKER, CAN_SPLIT_WORD);
        let mut node = Node::new(EmphMarker { marker: MARKER, length: run.length, remaining: run.length, open: run.open, close: run.close });
        node.srcmap = state.get_map(state.pos, state.pos + run.length);
        let node = match_closer::<MARKER>(state, node);
        let (start, _) = offsets(&node)?;
        let end = state.pos + run.length;
        let from = inline_pos(state, start).min(end);
        state.pos = from;
        Some((node, end - from))
    }
}
