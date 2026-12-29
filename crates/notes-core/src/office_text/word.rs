use std::collections::{HashMap, HashSet};

use super::package::Package;
use super::symbols;
use super::xml::{self, Element, MAX_DEPTH, Node, TOO_DEEP, Vocabulary};
use super::{OfficeError, OfficeResult};

const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";

const NO_BREAK_HYPHEN: &str = "\u{2011}";
const SOFT_HYPHEN: &str = "\u{ad}";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Space {
    Word,
    Word2010,
    Vml,
    Compatibility,
    Relationships,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tag {
    Document,
    Body,
    Notes,
    Note,
    Paragraph,
    ParagraphProps,
    RunProps,
    Deleted,
    Text,
    Tab,
    NoBreakHyphen,
    SoftHyphen,
    Symbol,
    Table,
    Row,
    RowProps,
    Cell,
    CellProps,
    GridSpan,
    VMerge,
    Bookmark,
    NoteReference(NoteKind),
    Control,
    ControlProps,
    ControlContent,
    Checkbox,
    Picture,
    Holder,
    Alternate,
    Fallback,
    Relationships,
    Relationship,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum NoteKind {
    Footnote,
    Endnote,
}

impl NoteKind {
    fn part(self) -> &'static str {
        match self {
            Self::Footnote => "footnotes",
            Self::Endnote => "endnotes",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attr {
    Id,
    Name,
    Type,
    Val,
    Font,
    Char,
    RelationshipType,
    Target,
}

struct WordXml;

impl Vocabulary for WordXml {
    type Space = Space;
    type Tag = Tag;
    type Attr = Attr;

    fn space(uri: &str) -> Option<Space> {
        Some(match uri {
            "http://schemas.openxmlformats.org/wordprocessingml/2006/main" | "http://purl.oclc.org/ooxml/wordprocessingml/main" => Space::Word,
            "http://schemas.microsoft.com/office/word/2010/wordml" => Space::Word2010,
            "urn:schemas-microsoft-com:vml" => Space::Vml,
            "http://schemas.openxmlformats.org/markup-compatibility/2006" => Space::Compatibility,
            "http://schemas.openxmlformats.org/package/2006/relationships" => Space::Relationships,
            _ => return None,
        })
    }

    fn tag(space: Space, local: &str) -> Option<Tag> {
        Some(match (space, local) {
            (Space::Word, "document") => Tag::Document,
            (Space::Word, "body") => Tag::Body,
            (Space::Word, "footnotes" | "endnotes") => Tag::Notes,
            (Space::Word, "footnote" | "endnote") => Tag::Note,
            (Space::Word, "p") => Tag::Paragraph,
            (Space::Word, "pPr") => Tag::ParagraphProps,
            (Space::Word, "rPr") => Tag::RunProps,
            (Space::Word, "del") => Tag::Deleted,
            (Space::Word, "t") => Tag::Text,
            (Space::Word, "tab") => Tag::Tab,
            (Space::Word, "noBreakHyphen") => Tag::NoBreakHyphen,
            (Space::Word, "softHyphen") => Tag::SoftHyphen,
            (Space::Word, "sym") => Tag::Symbol,
            (Space::Word, "tbl") => Tag::Table,
            (Space::Word, "tr") => Tag::Row,
            (Space::Word, "trPr") => Tag::RowProps,
            (Space::Word, "tc") => Tag::Cell,
            (Space::Word, "tcPr") => Tag::CellProps,
            (Space::Word, "gridSpan") => Tag::GridSpan,
            (Space::Word, "vMerge") => Tag::VMerge,
            (Space::Word, "bookmarkStart") => Tag::Bookmark,
            (Space::Word, "footnoteReference") => Tag::NoteReference(NoteKind::Footnote),
            (Space::Word, "endnoteReference") => Tag::NoteReference(NoteKind::Endnote),
            (Space::Word, "sdt") => Tag::Control,
            (Space::Word, "sdtPr") => Tag::ControlProps,
            (Space::Word, "sdtContent") => Tag::ControlContent,
            (Space::Word2010, "checkbox") => Tag::Checkbox,
            (Space::Word, "pict") => Tag::Picture,
            (Space::Word, "r" | "hyperlink" | "customXml" | "ins" | "moveTo" | "object" | "smartTag" | "txbxContent")
            | (Space::Vml, "roundrect" | "shape" | "textbox" | "group" | "rect") => Tag::Holder,
            (Space::Compatibility, "AlternateContent") => Tag::Alternate,
            (Space::Compatibility, "Fallback") => Tag::Fallback,
            (Space::Relationships, "Relationships") => Tag::Relationships,
            (Space::Relationships, "Relationship") => Tag::Relationship,
            _ => return None,
        })
    }

    fn attr(space: Option<Space>, local: &str) -> Option<Attr> {
        Some(match (space, local) {
            (Some(Space::Word), "id") => Attr::Id,
            (Some(Space::Word), "name") => Attr::Name,
            (Some(Space::Word), "type") => Attr::Type,
            (Some(Space::Word), "val") => Attr::Val,
            (Some(Space::Word), "font") => Attr::Font,
            (Some(Space::Word), "char") => Attr::Char,
            (None, "Type") => Attr::RelationshipType,
            (None, "Target") => Attr::Target,
            _ => return None,
        })
    }

    fn holds_text(tag: Tag) -> bool {
        tag == Tag::Text
    }

    fn close(element: WordElement) -> Vec<Node<Tag, Attr>> {
        if element.tag != Tag::Alternate {
            return vec![Node::Element(element)];
        }
        element
            .children
            .into_iter()
            .find_map(|n| match n {
                Node::Element(e) if e.tag == Tag::Fallback => Some(e.children),
                _ => None,
            })
            .unwrap_or_default()
    }
}

type WordElement = Element<Tag, Attr>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct NoteId {
    kind: NoteKind,
    id: String,
}

#[derive(Debug)]
enum Piece {
    Text(String),
    Tab,
    Paragraph(Vec<Piece>),
    Row(Vec<Piece>),
    Cell { pieces: Vec<Piece>, span: Option<i64>, continues: bool },
    Table(Vec<Piece>),
    Reference(NoteId),
    Mark,
}

impl Piece {
    fn inside(&mut self) -> &mut [Self] {
        match self {
            Self::Paragraph(pieces) | Self::Row(pieces) | Self::Table(pieces) | Self::Cell { pieces, .. } => pieces,
            Self::Text(_) | Self::Tab | Self::Reference(_) | Self::Mark => &mut [],
        }
    }
}

#[derive(Default)]
struct Read {
    pieces: Vec<Piece>,
    floating: Vec<Piece>,
}

impl Read {
    fn of(piece: Piece) -> Self {
        Self { pieces: vec![piece], floating: Vec::new() }
    }

    fn text(text: &str) -> Self {
        Self::of(Piece::Text(text.to_owned()))
    }

    fn map(self, wrap: impl FnOnce(Vec<Piece>) -> Vec<Piece>) -> Self {
        Self { pieces: wrap(self.pieces), floating: self.floating }
    }

    fn add(&mut self, more: Self) {
        self.pieces.extend(more.pieces);
        self.floating.extend(more.floating);
    }
}

#[derive(Default)]
struct Body<'a> {
    from_deleted_paragraphs: Vec<&'a WordElement>,
    depth: usize,
    is_too_deep: bool,
}

impl<'a> Body<'a> {
    fn pieces_in(element: &'a WordElement) -> OfficeResult<Vec<Piece>> {
        let mut body = Self::default();
        let read = body.read_all(element.elements());
        if body.is_too_deep { Err(OfficeError::zip(TOO_DEEP)) } else { Ok(read.pieces) }
    }

    fn read_all(&mut self, elements: impl Iterator<Item = &'a WordElement>) -> Read {
        let mut all = Read::default();
        for element in elements {
            all.add(self.read(element));
        }
        all
    }

    fn read(&mut self, element: &'a WordElement) -> Read {
        if self.depth == MAX_DEPTH {
            self.is_too_deep = true;
            return Read::default();
        }
        self.depth += 1;
        let read = self.read_inside(element);
        self.depth -= 1;
        read
    }

    fn read_inside(&mut self, element: &'a WordElement) -> Read {
        match element.tag {
            Tag::Paragraph => self.paragraph(element),
            Tag::Text => Read::text(&element.text()),
            Tag::Tab => Read::of(Piece::Tab),
            Tag::NoBreakHyphen => Read::text(NO_BREAK_HYPHEN),
            Tag::SoftHyphen => Read::text(SOFT_HYPHEN),
            Tag::Symbol => symbol(element).map_or_else(Read::default, |c| Read::text(&c.to_string())),
            Tag::Table => self.read_all(element.elements()).map(|rows| vec![Piece::Table(without_merged_cells(rows))]),
            Tag::Row if element.first(Tag::RowProps).is_some_and(|p| p.first(Tag::Deleted).is_some()) => Read::default(),
            Tag::Row => self.read_all(element.elements()).map(|cells| vec![Piece::Row(cells)]),
            Tag::Cell => self.cell(element),
            Tag::Bookmark if element.attr(Attr::Name) == Some("_GoBack") => Read::default(),
            Tag::Bookmark => Read::of(Piece::Mark),
            Tag::NoteReference(kind) => Read::of(element.attr(Attr::Id).map_or(Piece::Mark, |id| Piece::Reference(NoteId { kind, id: id.to_owned() }))),
            Tag::Control => self.control(element),
            Tag::Picture => {
                let Read { pieces, mut floating } = self.read_all(element.elements());
                floating.extend(pieces);
                Read { pieces: Vec::new(), floating }
            }
            Tag::Holder => self.read_all(element.elements()),
            Tag::Document
            | Tag::Body
            | Tag::Notes
            | Tag::Note
            | Tag::ParagraphProps
            | Tag::RunProps
            | Tag::Deleted
            | Tag::RowProps
            | Tag::CellProps
            | Tag::GridSpan
            | Tag::VMerge
            | Tag::ControlProps
            | Tag::ControlContent
            | Tag::Checkbox
            | Tag::Alternate
            | Tag::Fallback
            | Tag::Relationships
            | Tag::Relationship => Read::default(),
        }
    }

    fn paragraph(&mut self, element: &'a WordElement) -> Read {
        let mark = element.first(Tag::ParagraphProps).and_then(|p| p.first(Tag::RunProps));
        if mark.is_some_and(|m| m.first(Tag::Deleted).is_some()) {
            self.from_deleted_paragraphs.extend(element.elements());
            return Read::default();
        }
        let before = std::mem::take(&mut self.from_deleted_paragraphs);
        let Read { pieces, floating } = self.read_all(before.into_iter().chain(element.elements()));
        let mut all = vec![Piece::Paragraph(pieces)];
        all.extend(floating);
        Read { pieces: all, floating: Vec::new() }
    }

    fn cell(&mut self, element: &'a WordElement) -> Read {
        let props = element.first(Tag::CellProps);
        let span = props.and_then(|p| p.first(Tag::GridSpan)).and_then(|s| s.attr(Attr::Val)).filter(|v| !v.is_empty());
        let span = span.map_or(Some(1), |v| v.trim().parse().ok());
        let continues = props.and_then(|p| p.first(Tag::VMerge)).is_some_and(|m| m.attr(Attr::Val).is_none_or(|v| v.is_empty() || v == "continue"));
        self.read_all(element.elements()).map(|pieces| vec![Piece::Cell { pieces, span, continues }])
    }

    fn control(&mut self, element: &'a WordElement) -> Read {
        let content = element.first(Tag::ControlContent).map_or_else(Read::default, |c| self.read_all(c.elements()));
        if element.first(Tag::ControlProps).is_none_or(|p| p.first(Tag::Checkbox).is_none()) {
            return content;
        }
        content.map(|mut pieces| if replace_first_text(&mut pieces) { pieces } else { vec![Piece::Mark] })
    }
}

fn replace_first_text(pieces: &mut [Piece]) -> bool {
    pieces.iter_mut().any(|piece| match piece {
        Piece::Text(text) if !text.is_empty() => {
            *piece = Piece::Mark;
            true
        }
        other => replace_first_text(other.inside()),
    })
}

fn symbol(element: &WordElement) -> Option<char> {
    let char = element.attr(Attr::Char)?;
    let code = u8::from_str_radix(char.strip_prefix("F0").filter(|rest| rest.len() == 2).unwrap_or(char), 16).ok()?;
    symbols::shown(element.attr(Attr::Font)?, code)
}

fn without_merged_cells(mut rows: Vec<Piece>) -> Vec<Piece> {
    let only_cells = |row: &Piece| matches!(row, Piece::Row(cells) if cells.iter().all(|c| matches!(c, Piece::Cell { .. })));
    if !rows.iter().all(only_cells) {
        return rows;
    }
    let mut started = HashSet::new();
    for row in &mut rows {
        let Piece::Row(cells) = row else { continue };
        let mut column = Some(0_i64);
        cells.retain(|cell| {
            let Piece::Cell { span, continues, .. } = cell else { return true };
            let covered = *continues && started.contains(&column);
            if !covered {
                started.insert(column);
            }
            column = column.zip(*span).and_then(|(at, wide)| at.checked_add(wide));
            !covered
        });
    }
    rows
}

fn raw_text(pieces: Vec<Piece>, out: &mut String, references: &mut Vec<NoteId>) {
    for piece in pieces {
        match piece {
            Piece::Text(text) => out.push_str(&text),
            Piece::Tab => out.push('\t'),
            Piece::Paragraph(pieces) => {
                raw_text(pieces, out, references);
                out.push_str("\n\n");
            }
            Piece::Row(pieces) | Piece::Table(pieces) | Piece::Cell { pieces, .. } => raw_text(pieces, out, references),
            Piece::Reference(note) => references.push(note),
            Piece::Mark => {}
        }
    }
}

struct Relationship {
    kind: String,
    target: String,
}

fn split_path(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn join_path(base: &str, target: &str) -> String {
    let joined = if base.is_empty() || target.starts_with('/') { target.to_owned() } else { format!("{base}/{target}") };
    joined.strip_prefix('/').map(str::to_owned).unwrap_or(joined)
}

fn relationships_of(package: &mut Package<'_>, part: &str) -> OfficeResult<Vec<Relationship>> {
    let (dir, base) = split_path(part);
    let Some(root) = read_xml(package, &join_path(dir, &format!("_rels/{base}.rels")))? else { return Ok(Vec::new()) };
    let relationship = |e: &WordElement| Some(Relationship { kind: e.attr(Attr::RelationshipType)?.to_owned(), target: e.attr(Attr::Target)?.to_owned() });
    Ok(root.elements().filter(|e| e.tag == Tag::Relationship).filter_map(relationship).collect())
}

fn part_path(package: &Package<'_>, relationships: &[Relationship], base: &str, name: &str, fallback: String) -> String {
    let kind = format!("{RELATIONSHIPS}{name}");
    relationships.iter().filter(|r| r.kind == kind).map(|r| join_path(base, &r.target)).find(|path| package.has(path)).unwrap_or(fallback)
}

fn read_xml(package: &mut Package<'_>, path: &str) -> OfficeResult<Option<WordElement>> {
    let Some(part) = package.read(path)? else { return Ok(None) };
    xml::tree::<WordXml>(&part)
}

fn notes_of(package: &mut Package<'_>, relationships: &[Relationship], base: &str, kind: NoteKind) -> OfficeResult<Option<WordElement>> {
    let name = kind.part();
    let path = part_path(package, relationships, base, name, format!("word/{name}.xml"));
    read_xml(package, &path)
}

pub fn text(bytes: &[u8]) -> OfficeResult<String> {
    let mut package = Package::open(bytes)?;
    let top = relationships_of(&mut package, "")?;
    let main = part_path(&package, &top, "", "officeDocument", "word/document.xml".to_owned());
    if !package.has(&main) {
        return Err(OfficeError::damaged(()));
    }
    let relationships = relationships_of(&mut package, &main)?;
    let document = read_xml(&mut package, &main)?;
    let body = document.as_ref().and_then(|d| d.first(Tag::Body)).ok_or_else(|| OfficeError::damaged(()))?;
    let mut out = String::new();
    let mut references = Vec::new();
    raw_text(Body::pieces_in(body)?, &mut out, &mut references);
    let mut told = HashSet::new();
    references.retain(|note| told.insert(note.clone()));
    for kind in [NoteKind::Footnote, NoteKind::Endnote] {
        if !references.iter().any(|r| r.kind == kind) {
            continue;
        }
        let Some(notes) = notes_of(&mut package, &relationships, split_path(&main).0, kind)? else { continue };
        let by_id: HashMap<&str, &WordElement> = notes.elements().filter(|e| e.tag == Tag::Note).filter_map(|e| Some((e.attr(Attr::Id)?, e))).collect();
        for note in references.iter().filter(|r| r.kind == kind).filter_map(|r| by_id.get(r.id.as_str())) {
            raw_text(Body::pieces_in(note)?, &mut out, &mut Vec::new());
        }
    }
    Ok(out)
}
