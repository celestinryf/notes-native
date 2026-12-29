use std::io::{self, ErrorKind};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::disk::{ASIDE_PREFIX, Disk, EntryKind, aside_prefix_of_this_run};
use crate::files::{image_mime, is_device_name, safe_filename};
use crate::front_matter::split_front_matter;
use crate::inline_menu::escape_link_text;
use crate::js::{self, js_regex};
use crate::link_dialog::destination;
use crate::markdown::{Block, BlockKind, Inline, InlineKind, parse};
use crate::source_edit::Edit;

pub const ATTACHMENTS_DIR: &str = "attachments";
pub const PASTED_PREFIX: &str = "Pasted image ";
pub const MAX_DATA_URI_BYTES: usize = 2 * 1024 * 1024;
pub const TOO_LARGE_FOR_NOTE: &str = "This picture is too large for a note that is not a file.";
pub const NOT_BACKED_UP: &str = "Saved. Pictures over 25 MB stay on this computer and are not backed up.";
pub const NOT_A_PICTURE: &str = "Only pictures can be put in a note.";
pub const DATA_URI_EXT: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];
pub const NOT_SHOWN_IN_NOTE: &str = "Only PNG, JPEG, GIF and WebP pictures can go in a note that is not a file.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PictureSource {
    Pasted { bytes: Vec<u8>, ext: String },
    File(PathBuf),
}

impl PictureSource {
    pub fn ext(&self) -> String {
        match self {
            Self::Pasted { ext, .. } => ext.to_lowercase(),
            Self::File(path) => picture_ext(path).unwrap_or_default(),
        }
    }
}

pub fn picture_ext(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    image_mime(&ext).is_some().then_some(ext)
}

pub fn is_picture_file(path: &Path) -> bool {
    picture_ext(path).is_some()
}

pub fn pasted_name(now_ms: i64, zone: &TimeZone, ext: &str) -> String {
    let stamp = Timestamp::from_millisecond(now_ms).unwrap_or(Timestamp::UNIX_EPOCH).to_zoned_datetime(zone.clone()).strftime("%Y%m%d%H%M%S").to_string();
    format!("{PASTED_PREFIX}{stamp}.{ext}")
}

fn parens_balanced(name: &str) -> bool {
    let mut depth = 0usize;
    for c in name.chars() {
        match c {
            '(' if depth == 1 => return false,
            '(' => depth += 1,
            ')' if depth == 0 => return false,
            ')' => depth -= 1,
            _ => {}
        }
    }
    depth == 0
}

fn needs_escape(c: char, balanced: bool) -> bool {
    matches!(c, '%' | '#' | '?' | '&' | '\\' | '<' | '>' | '[' | ']' | '`') || (!balanced && matches!(c, '(' | ')')) || c.is_control()
}

pub fn picture_dest(name: &str) -> String {
    let balanced = parens_balanced(name);
    let mut out = format!("{ATTACHMENTS_DIR}/");
    for c in name.chars() {
        if needs_escape(c, balanced) {
            let mut buf = [0u8; 4];
            for byte in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn data_uri(bytes: &[u8], ext: &str) -> Option<String> {
    let mime = image_mime(&ext.to_lowercase())?;
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

pub fn picture_line(dest: &str) -> String {
    format!("![]({dest})")
}

pub fn insert_line(text: &str, at: Range<usize>, line: &str) -> Edit {
    let start = at.start.min(at.end).min(text.len());
    let end = at.start.max(at.end).min(text.len());
    let line_start = start == 0 || text.get(..start).is_some_and(|t| t.ends_with('\n'));
    let line_end = end == text.len() || text.get(end..).is_some_and(|t| t.starts_with('\n') || t.starts_with("\r\n"));
    let before = if line_start { "" } else { "\n" };
    let after = if line_end { "" } else { "\n" };
    let caret = start + before.len() + line.len();
    Edit { range: start..end, text: format!("{before}{line}{after}"), selection: caret..caret }
}

pub const ATTACHMENT_SCHEME: &str = "attachment://";
pub const NOT_AN_ATTACHMENT: &str = "Not an attachment link";
pub const IS_A_FOLDER: &str = "it is a folder";
pub const NOT_A_FILE: &str = "it is not a file";
pub const NO_LONGER_THERE: &str = "it is no longer there";
pub const NAME_CANNOT_BE_LINKED: &str = "a link cannot hold its name. Rename the file first";
const NAME_TRIES: usize = 1000;
const CLIP: &str = "📎";

pub fn is_attachment_link(href: &str) -> bool {
    js_regex!(r"^attachment://", "i").is_match(href)
}

pub fn attachment_missing(name: &str) -> String {
    format!("Attachment not found: {name}")
}

fn is_linkable_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(|c: char| matches!(c, '/' | '\\' | ':' | '\u{0}'..='\u{1f}')) && !name.ends_with(['.', ' ']) && !is_device_name(name)
}

pub fn attachment_name(href: &str) -> Option<String> {
    let href = js::trim(href);
    let raw = js_regex!(r"^attachment://", "i").find(href).map(|scheme| &href[scheme.end()..])?;
    js::decode_uri_component(raw).filter(|name| is_linkable_name(name))
}

pub fn find_attachment(disk: &dyn Disk, dir: &Path, href: &str) -> Result<PathBuf, String> {
    let name = attachment_name(href).ok_or(NOT_AN_ATTACHMENT)?;
    let file = dir.join(&name);
    if disk.kind(&file) == Some(EntryKind::File) { Ok(file) } else { Err(attachment_missing(&name)) }
}

pub fn numbered(stem: &str, dot_ext: &str, n: usize) -> String {
    if n == 1 { format!("{stem}{dot_ext}") } else { format!("{stem} {n}{dot_ext}") }
}

pub(crate) fn create_under_free_name(stem: &str, dot_ext: &str, mut create: impl FnMut(&str) -> io::Result<()>) -> io::Result<String> {
    for n in 1..=NAME_TRIES {
        let name = numbered(stem, dot_ext, n);
        match create(&name) {
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
            done => return done.map(|()| name),
        }
    }
    Err(io::Error::new(ErrorKind::AlreadyExists, format!("there are too many files named {stem}{dot_ext}")))
}

pub fn attached_name_parts(file_name: &str) -> (String, &str) {
    let dot = file_name.rfind('.').filter(|&dot| dot > 0 && file_name != "..").unwrap_or(file_name.len());
    let (stem, dot_ext) = file_name.split_at(dot);
    (safe_filename(stem), dot_ext)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attached {
    pub name: String,
    pub href: String,
}

impl Attached {
    pub fn named(name: String) -> Self {
        Self { href: format!("{ATTACHMENT_SCHEME}{}", js::encode_uri_component(&name)), name }
    }

    fn label(&self) -> String {
        format!("{CLIP} {}", self.name)
    }

    pub fn link(&self) -> String {
        let label = self.label();
        let light = escape_link_text(&label);
        let written = if reads_as(&light, &label) { light } else { escape_all(&label) };
        format!("[{written}]({})", destination(&self.href))
    }
}

fn plain_label(link: &Inline) -> Option<String> {
    let mut shown = String::new();
    for child in &link.children {
        match &child.kind {
            InlineKind::Text { text } => shown.push_str(text),
            InlineKind::EscapedDollar => shown.push('$'),
            _ => return None,
        }
    }
    Some(shown)
}

fn reads_as(written: &str, label: &str) -> bool {
    let blocks = parse(&format!("[{written}](x)"));
    let [block] = blocks.as_slice() else { return false };
    let [link] = block.inlines.as_slice() else { return false };
    matches!(link.kind, InlineKind::Link { .. }) && plain_label(link).as_deref() == Some(label)
}

fn escape_all(label: &str) -> String {
    let mut out = String::with_capacity(label.len() * 2);
    for c in label.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn clear_old_asides(disk: &dyn Disk, dir: &Path) {
    let ours = aside_prefix_of_this_run();
    for name in disk.file_names(dir).unwrap_or_default() {
        if name.starts_with(ASIDE_PREFIX) && !name.starts_with(&ours) {
            let _ = disk.remove(&dir.join(name));
        }
    }
}

pub fn attach_file(disk: &dyn Disk, dir: &Path, source: &Path) -> io::Result<Attached> {
    if disk.is_dir(source) {
        return Err(io::Error::new(ErrorKind::IsADirectory, IS_A_FOLDER));
    }
    if disk.stamp(source).is_none() {
        let (kind, why) = if disk.may_exist(source) { (ErrorKind::InvalidInput, NOT_A_FILE) } else { (ErrorKind::NotFound, NO_LONGER_THERE) };
        return Err(io::Error::new(kind, why));
    }
    let file_name = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (stem, dot_ext) = attached_name_parts(&file_name);
    if !is_linkable_name(&numbered(&stem, dot_ext, 1)) {
        return Err(io::Error::new(ErrorKind::InvalidFilename, NAME_CANNOT_BE_LINKED));
    }
    let new_folder = !disk.may_exist(dir);
    disk.create_dir_all(dir)?;
    clear_old_asides(disk, dir);
    let attached = disk.copy_aside(source, dir).and_then(|aside| {
        let named = create_under_free_name(&stem, dot_ext, |name| disk.move_new(&aside, &dir.join(name)));
        if named.is_err() {
            let _ = disk.remove(&aside);
        }
        named
    });
    if new_folder && attached.is_err() {
        let _ = disk.remove_dir(dir);
    }
    attached.map(Attached::named)
}

#[derive(Clone)]
pub struct Attachments {
    pub disk: Arc<dyn Disk>,
    pub dir: PathBuf,
}

impl Attachments {
    pub fn attach(&self, source: &Path) -> io::Result<Attached> {
        attach_file(&*self.disk, &self.dir, source)
    }

    pub fn find(&self, href: &str) -> Result<PathBuf, String> {
        find_attachment(&*self.disk, &self.dir, href)
    }
}

fn links_text(files: &[Attached]) -> String {
    files.iter().map(Attached::link).collect::<Vec<_>>().join(" ")
}

pub fn insert_links(text: &str, at: usize, files: &[Attached]) -> Edit {
    let at = at.min(text.len());
    let apart = text.get(..at).and_then(|before| before.chars().next_back()).is_some_and(|c| !c.is_whitespace());
    let written = format!("{}{} ", if apart { " " } else { "" }, links_text(files));
    let caret = at + written.len();
    Edit { range: at..at, text: written, selection: caret..caret }
}

fn own_paragraph(text: &str, at: usize, files: &[Attached]) -> Edit {
    let line_breaks = |s: &str| s.chars().filter(|c| *c != ' ' && *c != '\r').take_while(|c| *c == '\n').count();
    let before: String = text[..at].chars().rev().collect();
    let above = if at == 0 { 0 } else { 2_usize.saturating_sub(line_breaks(&before)) };
    let below = if at == text.len() { 0 } else { 2_usize.saturating_sub(line_breaks(&text[at..])) };
    let links = links_text(files);
    let caret = at + above + links.len();
    Edit { range: at..at, text: format!("{}{links}{}", "\n".repeat(above), "\n".repeat(below)), selection: caret..caret }
}

fn signature(blocks: &[Block], added: &Range<usize>, links: &mut Vec<(String, String)>) -> String {
    fn inline(i: &Inline, added: &Range<usize>, links: &mut Vec<(String, String)>, out: &mut String) {
        match &i.kind {
            InlineKind::Link { href, .. } if added.start <= i.range.start && i.range.end <= added.end => {
                links.push((href.clone(), plain_label(i).unwrap_or_default()));
                return;
            }
            InlineKind::Text { text } => out.extend(text.chars().filter(|c| !c.is_whitespace())),
            InlineKind::SoftBreak => {}
            kind => out.push_str(&format!("\n{kind:?}(")),
        }
        i.children.iter().for_each(|child| inline(child, added, links, out));
        if !matches!(i.kind, InlineKind::Text { .. } | InlineKind::SoftBreak) {
            out.push(')');
        }
    }
    let mut out = String::new();
    for block in blocks {
        let mut content = String::new();
        block.inlines.iter().for_each(|i| inline(i, added, links, &mut content));
        match &block.kind {
            BlockKind::Paragraph if content.is_empty() => {}
            BlockKind::BulletList { .. } => out.push_str("\nbullets"),
            BlockKind::OrderedList { start, .. } => out.push_str(&format!("\nnumbers {start}")),
            kind => out.push_str(&format!("\n{kind:?}")),
        }
        out.push_str(&content);
        out.push_str(&signature(&block.children, added, links));
    }
    out
}

fn spots_around(blocks: &[Block], text: &str, at: usize) -> Vec<usize> {
    fn around(inlines: &[Inline], at: usize, out: &mut Vec<usize>) {
        for i in inlines.iter().filter(|i| i.range.start <= at && at <= i.range.end) {
            around(&i.children, at, out);
            let before = i.marks.first().map_or(i.range.start, |opening| opening.end) >= at;
            out.extend(if before { [i.range.start, i.range.end] } else { [i.range.end, i.range.start] });
        }
    }
    let mut spots = vec![at, text[..at].trim_end_matches(' ').len()];
    let Some(top) = blocks.iter().find(|b| b.range.start <= at && at <= b.range.end) else { return spots };
    let (mut above, mut below) = (None, None);
    top.walk(&mut |b| {
        around(&b.inlines, at, &mut spots);
        if let (Some(first), Some(last)) = (b.inlines.first(), b.inlines.last()) {
            above = above.max(Some(last.range.end).filter(|end| *end <= at));
            below = below.or(Some(first.range.start).filter(|start| *start >= at));
        }
    });
    spots.extend(below);
    spots.extend(above);
    spots
}

pub fn place_links(text: &str, at: usize, files: &[Attached]) -> Edit {
    let front = split_front_matter(text).front.len();
    let at = (0..=at.min(text.len())).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0).max(front);
    let blocks = parse(text);
    let was = signature(&blocks, &(0..0), &mut Vec::new());
    let wanted: Vec<(String, String)> = files.iter().map(|f| (f.href.clone(), f.label())).collect();
    let keeps = |edit: &Edit| {
        let after = edit.apply(text);
        let mut links = Vec::new();
        let now = signature(&parse(&after), &(edit.range.start..edit.range.start + edit.text.len()), &mut links);
        now == was && links == wanted && split_front_matter(&after).front.trim_end() == text[..front].trim_end()
    };
    let top = blocks.iter().find(|b| b.range.start <= at && at <= b.range.end).map_or(at..at, |b| b.range.clone());
    let inline = spots_around(&blocks, text, at).into_iter().filter(|spot| *spot >= front).map(|spot| insert_links(text, spot, files));
    let apart = [top.end, top.start, text.len(), front].into_iter().map(|spot| own_paragraph(text, spot.max(front), files));
    let mut tried = inline.chain(apart);
    tried.find(keeps).unwrap_or_else(|| own_paragraph(text, text.len(), files))
}

pub fn append_links(body: &str, files: &[Attached]) -> String {
    let links = files.iter().map(Attached::link).collect::<Vec<_>>().join("\n");
    let kept = body.trim_end();
    if kept.is_empty() { format!("{links}\n") } else { format!("{kept}\n\n{links}\n") }
}
