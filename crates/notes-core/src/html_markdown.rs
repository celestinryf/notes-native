mod dom;
mod inline;
mod model;
mod walk;
mod write;

use model::Block;

pub const MAX_HTML_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
    pub markdown: String,
    pub says_more_than_text: bool,
    pub one_paragraph: bool,
    pub starts_with_list: bool,
}

impl Converted {
    pub fn spaced_like(mut self, text: &str) -> Self {
        if self.one_paragraph && text.starts_with(' ') {
            self.markdown.insert(0, ' ');
        }
        if self.one_paragraph && text.ends_with(' ') {
            self.markdown.push(' ');
        }
        self
    }
}

pub fn html_to_markdown(html: &str) -> Option<Converted> {
    if html.len() > MAX_HTML_BYTES {
        return None;
    }
    let dom = dom::read(html)?;
    let blocks = walk::blocks(&dom)?;
    Some(Converted {
        says_more_than_text: model::says_more_than_text(&blocks),
        one_paragraph: matches!(blocks.as_slice(), [Block::Paragraph(_)]),
        starts_with_list: matches!(blocks.first(), Some(Block::List(_))),
        markdown: write::blocks(blocks, false),
    })
}
