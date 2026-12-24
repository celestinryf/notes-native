use markdown_it::parser::block::builtin::BlockParserRule;
use markdown_it::parser::block::{BlockRule, BlockState};
use markdown_it::parser::core::{CoreRule, Root};
use markdown_it::parser::extset::RootExt;
use markdown_it::parser::inline::InlineRoot;
use markdown_it::parser::inline::builtin::InlineParserRule;
use markdown_it::parser::inline::{InlineRule, InlineState};
use markdown_it::plugins::cmark::block::fence::FenceScanner;
use markdown_it::plugins::cmark::block::heading::HeadingScanner;
use markdown_it::plugins::cmark::block::lheading::LHeadingScanner;
use markdown_it::plugins::cmark::block::list::{BulletList, ListScanner, OrderedList};
use markdown_it::plugins::cmark::block::paragraph::ParagraphScanner;
use markdown_it::plugins::cmark::inline::escape::EscapeScanner;
use markdown_it::plugins::extra::tables::{TableCell, TableScanner};
use markdown_it::{MarkdownIt, Node, NodeValue};

use crate::files::{ext_of, image_mime};
use crate::js;
use crate::js::js_regex;
use crate::math::math_at;

#[derive(Debug)]
pub struct WikiLink {
    pub raw: String,
    pub embed: bool,
}

impl NodeValue for WikiLink {}

#[derive(Debug)]
pub struct InlineMath {
    pub latex: String,
    pub display: bool,
}

impl NodeValue for InlineMath {}

#[derive(Debug)]
pub struct EscapedDollar;

impl NodeValue for EscapedDollar {}

#[derive(Debug)]
pub struct SpacedImage {
    pub src: String,
    pub written: String,
    pub alt: String,
}

impl NodeValue for SpacedImage {}

#[derive(Debug)]
pub struct MathBlock {
    pub latex: String,
}

impl NodeValue for MathBlock {}

pub fn add(md: &mut MarkdownIt) {
    md.add_rule::<TabStops>().after::<BlockParserRule>().before::<InlineParserRule>();
    md.add_rule::<EscapedPipes>().after::<TabStops>().before::<InlineParserRule>();
    md.inline.add_rule::<EscapedDollarScanner>().before::<EscapeScanner>();
    md.inline.add_rule::<MathInlineScanner>().before::<EscapeScanner>();
    md.inline.add_rule::<BackslashBeforeSpace>().before::<EscapeScanner>();
    md.inline.add_rule::<WikiLinkScanner>().before::<LinkRule>();
    md.inline.add_rule::<SpacedImageScanner>().before::<ImageRule>();
    md.inline.add_rule::<ImageWithBrokenDestination>().before::<ImageRule>();
    md.block.add_rule::<MathBlockScanner>().after::<FenceScanner>();
    md.block.add_rule::<ListInterrupt>().before::<ListScanner>();
    md.block.remove_rule::<TableScanner>();
    md.block.add_rule::<TableInParagraph>().before::<ListInterrupt>().before::<HeadingScanner>();
    md.block.remove_rule::<LHeadingScanner>();
    md.block.remove_rule::<ParagraphScanner>();
    md.block.add_rule::<LHeadingWithContext>().after_all();
    md.block.add_rule::<ParagraphWithContext>().after_all();
}

struct TabStops;

impl CoreRule for TabStops {
    fn run(root: &mut Node, _: &MarkdownIt) {
        let src = root.cast::<Root>().map(|r| r.content.clone()).unwrap_or_default();
        root.walk_mut(|node, _| {
            if let Some(inline) = node.cast_mut::<InlineRoot>() {
                inline.mapping = with_tab_stops(&inline.content, &inline.mapping, &src);
            }
        });
    }
}

struct EscapedPipes;

impl CoreRule for EscapedPipes {
    fn run(root: &mut Node, _: &MarkdownIt) {
        let src = root.cast::<Root>().map(|r| r.content.clone()).unwrap_or_default();
        root.walk_mut(|node, _| {
            if !node.is::<TableCell>() {
                return;
            }
            for child in &mut node.children {
                if let Some(inline) = child.cast_mut::<InlineRoot>() {
                    inline.mapping = around_escaped_pipes(&inline.mapping, &src);
                }
            }
        });
    }
}

fn around_escaped_pipes(mapping: &[(usize, usize)], src: &str) -> Vec<(usize, usize)> {
    let b = src.as_bytes();
    let mut out = Vec::with_capacity(mapping.len());
    for &(at, from) in mapping {
        if from > 0 && b.get(from) == Some(&b'|') && b[from - 1] == b'\\' {
            out.push((at, from - 1));
            out.push((at + 1, from + 1));
        } else {
            out.push((at, from));
        }
    }
    out
}

fn with_tab_stops(content: &str, mapping: &[(usize, usize)], src: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::with_capacity(mapping.len());
    for (i, &(at, from)) in mapping.iter().enumerate() {
        out.push((at, from));
        let end = mapping.get(i + 1).map_or(content.len(), |m| m.0);
        let line = content.get(at..end).unwrap_or("").trim_end_matches('\n');
        let source = src.get(from..).map_or("", |rest| rest.split('\n').next().unwrap_or(""));
        let added = line.len().saturating_sub(source.len());
        if added > 0 && line.get(added..) == Some(source) && line[..added].bytes().all(|b| b == b' ') {
            out.push((at + added, from));
        }
    }
    out
}

#[derive(Debug, Default)]
struct InParagraph(bool);

impl RootExt for InParagraph {}

fn in_paragraph(state: &mut BlockState) -> bool {
    state.root_ext.get::<InParagraph>().is_some_and(|p| p.0)
}

fn as_paragraph<T>(state: &mut BlockState, run: impl FnOnce(&mut BlockState) -> T) -> T {
    let before = in_paragraph(state);
    state.root_ext.get_or_insert_default::<InParagraph>().0 = true;
    let out = run(state);
    state.root_ext.get_or_insert_default::<InParagraph>().0 = before;
    out
}

struct ParagraphWithContext;

impl BlockRule for ParagraphWithContext {
    fn check(_: &mut BlockState) -> Option<()> {
        None
    }

    fn run(state: &mut BlockState) -> Option<(Node, usize)> {
        as_paragraph(state, <ParagraphScanner as BlockRule>::run)
    }
}

struct LHeadingWithContext;

impl BlockRule for LHeadingWithContext {
    fn check(_: &mut BlockState) -> Option<()> {
        None
    }

    fn run(state: &mut BlockState) -> Option<(Node, usize)> {
        as_paragraph(state, <LHeadingScanner as BlockRule>::run)
    }
}

fn markdown_it_table_start(state: &BlockState) -> bool {
    let header_has_pipe = state.get_line(state.line).contains('|');
    let delimiter = state.get_line(state.line + 1).as_bytes();
    let list_like = delimiter.first() == Some(&b'-') && matches!(delimiter.get(1), Some(b' ' | b'\t'));
    header_has_pipe && !list_like
}

struct TableInParagraph;

impl BlockRule for TableInParagraph {
    fn check(state: &mut BlockState) -> Option<()> {
        if in_paragraph(state) && markdown_it_table_start(state) { <TableScanner as BlockRule>::check(state) } else { None }
    }

    fn run(state: &mut BlockState) -> Option<(Node, usize)> {
        if markdown_it_table_start(state) { <TableScanner as BlockRule>::run(state) } else { None }
    }
}

fn list_marker_at(line: &str) -> bool {
    let b = line.as_bytes();
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    let after = match b.first() {
        Some(b'-' | b'+' | b'*') => 1,
        Some(c) if c.is_ascii_digit() && digits <= 9 && matches!(b.get(digits), Some(b'.' | b')')) => digits + 1,
        _ => return false,
    };
    matches!(b.get(after), None | Some(b' ' | b'\t'))
}

struct ListInterrupt;

impl BlockRule for ListInterrupt {
    fn check(state: &mut BlockState) -> Option<()> {
        if in_paragraph(state) || state.node.is::<BulletList>() || state.node.is::<OrderedList>() || state.line_indent(state.line) >= 4 {
            return None;
        }
        list_marker_at(state.get_line(state.line)).then_some(())
    }

    fn run(_: &mut BlockState) -> Option<(Node, usize)> {
        None
    }
}

type LinkRule = markdown_it::generics::inline::full_link::LinkScanner<false>;
type ImageRule = markdown_it::generics::inline::full_link::LinkPrefixScanner<'!', true>;

struct WikiLinkScanner;

impl InlineRule for WikiLinkScanner {
    const MARKER: char = '[';

    fn check(_: &mut InlineState) -> Option<usize> {
        None
    }

    fn run(state: &mut InlineState) -> Option<(Node, usize)> {
        if state.link_level > 0 {
            return None;
        }
        let rest = &state.src[state.pos..state.pos_max];
        if !rest.starts_with('[') && !rest.starts_with('!') {
            return None;
        }
        let m = js_regex!(r"^(!?)\[\[([^[\]\n]+?)\]\]").captures(rest)?;
        let len = m.get(0)?.len();
        if state.src.as_bytes().get(state.pos + len) == Some(&b'(') {
            return None;
        }
        let node = Node::new(WikiLink { raw: m.get(2)?.as_str().to_owned(), embed: !m.get(1)?.is_empty() });
        Some((node, len))
    }
}

struct MathInlineScanner;

impl InlineRule for MathInlineScanner {
    const MARKER: char = '$';

    fn run(state: &mut InlineState) -> Option<(Node, usize)> {
        let span = math_at(&state.src, state.pos, Some(state.pos_max))?;
        Some((Node::new(InlineMath { latex: span.latex.to_owned(), display: span.display }), span.end - state.pos))
    }
}

struct EscapedDollarScanner;

impl InlineRule for EscapedDollarScanner {
    const MARKER: char = '\\';

    fn run(state: &mut InlineState) -> Option<(Node, usize)> {
        state.src[state.pos..state.pos_max].starts_with("\\$").then(|| (Node::new(EscapedDollar), 2))
    }
}

struct BackslashBeforeSpace;

impl InlineRule for BackslashBeforeSpace {
    const MARKER: char = '\\';

    fn run(state: &mut InlineState) -> Option<(Node, usize)> {
        state.src[state.pos..state.pos_max].starts_with("\\ ").then(|| (Node::new(markdown_it::parser::inline::Text { content: "\\".to_owned() }), 1))
    }
}

const SPACED_IMAGE: &str = r"^!\[((?:\\.|\[[^[\]\\\n]*\]|[^[\]\\\n])*)\]\(((?:\\[()]|\([^()<>[\]\n\\]*\)|[^()<>[\]\n\\])+)\)";

pub fn is_spaced_image_path(dest: &str) -> bool {
    dest.contains(' ') && dest.trim() == dest && !js_regex!(r"^data:", "i").is_match(dest) && image_mime(&ext_of(dest)).is_some()
}

pub fn spaced_image_dest(written: &str) -> Option<String> {
    let dest = js_regex!(r"\\([()])").replace_all(written, "$1").into_owned();
    is_spaced_image_path(&dest).then_some(dest)
}

struct SpacedImageScanner;

impl InlineRule for SpacedImageScanner {
    const MARKER: char = '!';

    fn run(state: &mut InlineState) -> Option<(Node, usize)> {
        let rest = &state.src[state.pos..state.pos_max];
        if !rest.starts_with('!') {
            return None;
        }
        let m = js_regex!(SPACED_IMAGE).captures(rest)?;
        let written = spaced_image_dest(m.get(2)?.as_str())?;
        let src = state.md.link_formatter.normalize_link(&written);
        state.md.link_formatter.validate_link(&src)?;
        let node = Node::new(SpacedImage { src, written, alt: m.get(1)?.as_str().to_owned() });
        Some((node, m.get(0)?.len()))
    }
}

fn balanced(label: &str) -> bool {
    let mut depth = 0i32;
    let mut escaped = false;
    for b in label.bytes() {
        match b {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

struct ImageWithBrokenDestination;

impl InlineRule for ImageWithBrokenDestination {
    const MARKER: char = '!';

    fn check(_: &mut InlineState) -> Option<usize> {
        None
    }

    fn run(state: &mut InlineState) -> Option<(Node, usize)> {
        if !state.src[state.pos..state.pos_max].starts_with("![") {
            return None;
        }
        let len = <ImageRule as InlineRule>::check(state)?;
        let image = &state.src[state.pos..state.pos + len];
        let shortcut = image.ends_with(']') && balanced(&image[2..len - 1]);
        let paren_follows = state.src.as_bytes().get(state.pos + len) == Some(&b'(');
        (shortcut && paren_follows).then(|| (Node::new(markdown_it::parser::inline::Text { content: "!".to_owned() }), 1))
    }
}

fn closing_display(text: &str) -> Option<usize> {
    let b = text.as_bytes();
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'\\' {
            i += 2;
            continue;
        }
        if b[i] == b'$' && b[i + 1] == b'$' {
            return Some(i);
        }
        i += 1;
    }
    None
}

struct MathBlockScanner;

impl BlockRule for MathBlockScanner {
    fn check(state: &mut BlockState) -> Option<()> {
        if in_paragraph(state) {
            return None;
        }
        Self::run(state).map(|_| ())
    }

    fn run(state: &mut BlockState) -> Option<(Node, usize)> {
        let start_line = state.line;
        if state.line_indent(start_line) >= 4 {
            return None;
        }
        let offsets = &state.line_offsets[start_line];
        let (pos, end) = (offsets.first_nonspace, offsets.line_end);
        if !state.src[pos..end].starts_with("$$") {
            return None;
        }
        let mut body = state.src[pos + 2..end].to_owned();
        let mut line = start_line;
        while line < state.line_max {
            if line > start_line {
                if state.is_empty(line) || state.line_indent(line) < 0 {
                    return None;
                }
                body.push('\n');
                body.push_str(&state.get_lines(line, line + 1, state.blk_indent, false).0);
            }
            if let Some(close) = closing_display(&body) {
                if close == 0 || !js::trim(&body[close + 2..]).is_empty() {
                    return None;
                }
                body.truncate(close);
                return Some((Node::new(MathBlock { latex: body }), line + 1 - start_line));
            }
            line += 1;
        }
        None
    }
}
