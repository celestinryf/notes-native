use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use super::package::Package;
use super::symbols;
use super::xml::{self, Element, MAX_DEPTH, Node, TOO_DEEP, Vocabulary};
use super::{OfficeError, OfficeResult};
use crate::js::{self, js_regex};

const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";

const NO_BREAK_HYPHEN: &str = "\u{2011}";
const SOFT_HYPHEN: &str = "\u{ad}";
const LONGEST_ADDRESS: usize = 8 * 1024;
const ROOM_FOR_ADDRESSES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Space {
    Word,
    Word2010,
    Vml,
    Compatibility,
    Relationships,
    References,
    Placed,
    Drawing,
    Picture,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tag {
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
    Break,
    PlainBreak,
    NoBreakHyphen,
    SoftHyphen,
    Symbol,
    Run,
    RunStyle,
    Bold,
    Italic,
    Struck,
    ParagraphStyle,
    ListProps,
    ListDepth,
    ListId,
    Hyperlink,
    FieldMark,
    FieldCode,
    SimpleField,
    FieldData,
    FieldCheckbox,
    Default,
    Checked,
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
    PictureData,
    PlacedDrawing,
    DrawingProps,
    DrawingLink,
    Graphic,
    GraphicData,
    DrawnPicture,
    PictureFill,
    PictureSource,
    Holder,
    Alternate,
    Fallback,
    Relationships,
    Relationship,
    Styles,
    Style,
    Name,
    BasedOn,
    Numbering,
    AbstractList,
    AbstractListId,
    ListStyleLink,
    Level,
    LevelFormat,
    Start,
    List,
    LevelOverride,
    StartOverride,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum NoteKind {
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
pub(super) enum Attr {
    Id,
    Name,
    Type,
    Val,
    Font,
    Char,
    RelationshipType,
    RelationshipId,
    Target,
    Embed,
    Anchor,
    FieldMark,
    FieldCode,
    StyleId,
    AbstractListId,
    ListId,
    Depth,
    Description,
    Title,
}

pub(super) struct WordXml;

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
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships" | "http://purl.oclc.org/ooxml/officeDocument/relationships" => Space::References,
            "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" | "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing" => Space::Placed,
            "http://schemas.openxmlformats.org/drawingml/2006/main" | "http://purl.oclc.org/ooxml/drawingml/main" => Space::Drawing,
            "http://schemas.openxmlformats.org/drawingml/2006/picture" | "http://purl.oclc.org/ooxml/drawingml/picture" => Space::Picture,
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
            (Space::Word, "br") => Tag::Break,
            (Space::Word, "cr") => Tag::PlainBreak,
            (Space::Word, "noBreakHyphen") => Tag::NoBreakHyphen,
            (Space::Word, "softHyphen") => Tag::SoftHyphen,
            (Space::Word, "sym") => Tag::Symbol,
            (Space::Word, "r") => Tag::Run,
            (Space::Word, "rStyle") => Tag::RunStyle,
            (Space::Word, "b") => Tag::Bold,
            (Space::Word, "i") => Tag::Italic,
            (Space::Word, "strike") => Tag::Struck,
            (Space::Word, "pStyle") => Tag::ParagraphStyle,
            (Space::Word, "numPr") => Tag::ListProps,
            (Space::Word, "ilvl") => Tag::ListDepth,
            (Space::Word, "numId") => Tag::ListId,
            (Space::Word, "hyperlink") => Tag::Hyperlink,
            (Space::Word, "fldChar") => Tag::FieldMark,
            (Space::Word, "instrText") => Tag::FieldCode,
            (Space::Word, "fldSimple") => Tag::SimpleField,
            (Space::Word, "ffData") => Tag::FieldData,
            (Space::Word, "checkBox") => Tag::FieldCheckbox,
            (Space::Word, "default") => Tag::Default,
            (Space::Word | Space::Word2010, "checked") => Tag::Checked,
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
            (Space::Vml, "imagedata") => Tag::PictureData,
            (Space::Placed, "inline" | "anchor") => Tag::PlacedDrawing,
            (Space::Placed, "docPr") => Tag::DrawingProps,
            (Space::Drawing, "hlinkClick") => Tag::DrawingLink,
            (Space::Drawing, "graphic") => Tag::Graphic,
            (Space::Drawing, "graphicData") => Tag::GraphicData,
            (Space::Drawing, "blip") => Tag::PictureSource,
            (Space::Picture, "pic") => Tag::DrawnPicture,
            (Space::Picture, "blipFill") => Tag::PictureFill,
            (Space::Word, "customXml" | "ins" | "moveTo" | "object" | "smartTag" | "txbxContent" | "drawing")
            | (Space::Vml, "roundrect" | "shape" | "textbox" | "group" | "rect") => Tag::Holder,
            (Space::Compatibility, "AlternateContent") => Tag::Alternate,
            (Space::Compatibility, "Fallback") => Tag::Fallback,
            (Space::Relationships, "Relationships") => Tag::Relationships,
            (Space::Relationships, "Relationship") => Tag::Relationship,
            (Space::Word, "styles") => Tag::Styles,
            (Space::Word, "style") => Tag::Style,
            (Space::Word, "name") => Tag::Name,
            (Space::Word, "basedOn") => Tag::BasedOn,
            (Space::Word, "numbering") => Tag::Numbering,
            (Space::Word, "abstractNum") => Tag::AbstractList,
            (Space::Word, "abstractNumId") => Tag::AbstractListId,
            (Space::Word, "numStyleLink") => Tag::ListStyleLink,
            (Space::Word, "lvl") => Tag::Level,
            (Space::Word, "numFmt") => Tag::LevelFormat,
            (Space::Word, "start") => Tag::Start,
            (Space::Word, "num") => Tag::List,
            (Space::Word, "lvlOverride") => Tag::LevelOverride,
            (Space::Word, "startOverride") => Tag::StartOverride,
            _ => return None,
        })
    }

    fn attr(space: Option<Space>, local: &str) -> Option<Attr> {
        Some(match (space, local) {
            (Some(Space::Word), "id") => Attr::Id,
            (Some(Space::Word), "name") => Attr::Name,
            (Some(Space::Word), "type") => Attr::Type,
            (Some(Space::Word | Space::Word2010), "val") => Attr::Val,
            (Some(Space::Word), "font") => Attr::Font,
            (Some(Space::Word), "char") => Attr::Char,
            (None, "Type") => Attr::RelationshipType,
            (None, "Target") => Attr::Target,
            (Some(Space::References), "id") | (None, "Id") => Attr::RelationshipId,
            (Some(Space::References), "embed") => Attr::Embed,
            (Some(Space::Word), "anchor") => Attr::Anchor,
            (Some(Space::Word), "fldCharType") => Attr::FieldMark,
            (Some(Space::Word), "instr") => Attr::FieldCode,
            (Some(Space::Word), "styleId") => Attr::StyleId,
            (Some(Space::Word), "abstractNumId") => Attr::AbstractListId,
            (Some(Space::Word), "numId") => Attr::ListId,
            (Some(Space::Word), "ilvl") => Attr::Depth,
            (None, "descr") => Attr::Description,
            (None, "title") => Attr::Title,
            _ => return None,
        })
    }

    fn holds_text(tag: Tag) -> bool {
        matches!(tag, Tag::Text | Tag::FieldCode)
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

pub(super) type WordElement = Element<Tag, Attr>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct NoteId {
    kind: NoteKind,
    id: String,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct RunLook {
    pub bold: bool,
    pub italic: bool,
    pub struck: bool,
}

#[derive(Debug, Default)]
pub(super) struct ParagraphLook {
    pub style: Option<String>,
    pub list: Option<String>,
    pub depth: Option<String>,
}

#[derive(Debug)]
pub(super) struct Drawn {
    pub part: String,
    pub alt: String,
    pub href: Option<String>,
}

#[derive(Debug)]
pub(super) enum Piece {
    Text(String),
    Tab,
    Break,
    Run { look: RunLook, style: Option<String>, pieces: Vec<Piece> },
    Link { href: Option<String>, pieces: Vec<Piece> },
    Picture(Drawn),
    Checkbox(bool),
    Paragraph { look: ParagraphLook, pieces: Vec<Piece> },
    Row(Vec<Piece>),
    Cell { pieces: Vec<Piece>, span: Option<i64>, continues: bool, covered: bool },
    Table(Vec<Piece>),
    Reference(NoteId),
    OutsideTheText(Vec<Piece>),
    Mark,
}

impl Piece {
    fn inside(&mut self) -> &mut [Self] {
        match self {
            Self::Run { pieces, .. } | Self::Link { pieces, .. } | Self::Paragraph { pieces, .. } | Self::Row(pieces) | Self::Table(pieces) | Self::Cell { pieces, .. } => pieces,
            Self::Text(_) | Self::Tab | Self::Break | Self::Picture(_) | Self::Checkbox(_) | Self::Reference(_) | Self::OutsideTheText(_) | Self::Mark => &mut [],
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

enum Field {
    Begun { checked: bool },
    Link(Option<String>),
    Checkbox(bool),
    Other,
}

fn is_on(element: Option<&WordElement>) -> bool {
    element.is_some_and(|e| !matches!(e.attr(Attr::Val), Some("false" | "0")))
}

fn safe_href(href: &str) -> Option<String> {
    (href.len() <= LONGEST_ADDRESS && js_regex!(r"^(https?:|mailto:)", "i").is_match(href)).then(|| href.to_owned())
}

fn field_of(code: &str, checked: bool) -> Field {
    if let Some(link) = js_regex!(r#"^\s*HYPERLINK\s+(\\l\s+)?(?:"([^"]*)"|([^\\]\S*))"#).captures(code) {
        let href = link.get(2).or(link.get(3)).filter(|_| link.get(1).is_none());
        return Field::Link(href.and_then(|m| safe_href(m.as_str())));
    }
    if code.contains("FORMCHECKBOX") { Field::Checkbox(checked) } else { Field::Other }
}

struct Body<'a> {
    relationships: &'a Relationships,
    dir: &'a str,
    fields: Vec<Field>,
    field_code: String,
    from_deleted_paragraphs: Vec<&'a WordElement>,
    depth: usize,
    is_too_deep: bool,
}

impl<'a> Body<'a> {
    fn pieces_in(element: &'a WordElement, relationships: &'a Relationships, dir: &'a str) -> OfficeResult<Vec<Piece>> {
        let mut body = Self { relationships, dir, fields: Vec::new(), field_code: String::new(), from_deleted_paragraphs: Vec::new(), depth: 0, is_too_deep: false };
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
            Tag::Run => self.run(element),
            Tag::Text => Read::text(&element.text()),
            Tag::Tab => Read::of(Piece::Tab),
            Tag::Break if element.attr(Attr::Type).is_none_or(|kind| kind == "textWrapping") => Read::of(Piece::Break),
            Tag::PlainBreak => Read::of(Piece::OutsideTheText(vec![Piece::Break])),
            Tag::SimpleField => self.simple_field(element),
            Tag::NoBreakHyphen => Read::text(NO_BREAK_HYPHEN),
            Tag::SoftHyphen => Read::text(SOFT_HYPHEN),
            Tag::Symbol => symbol(element).map_or_else(Read::default, |c| Read::text(&c.to_string())),
            Tag::Hyperlink => self.hyperlink(element),
            Tag::FieldMark => self.field_mark(element),
            Tag::FieldCode => {
                self.field_code.push_str(&element.text());
                Read::default()
            }
            Tag::Table => self.read_all(element.elements()).map(|rows| vec![Piece::Table(with_merged_cells_marked(rows))]),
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
            Tag::PictureData => self.picture(element.attr(Attr::RelationshipId), "", None),
            Tag::PlacedDrawing => self.drawing(element),
            Tag::Holder => self.read_all(element.elements()),
            _ => Read::default(),
        }
    }

    fn target(&self, id: &str) -> Option<&'a str> {
        self.relationships.targets.get(id).map(String::as_str)
    }

    fn address(&self, id: &str) -> Option<&'a str> {
        let address = self.target(id).filter(|address| address.len() <= LONGEST_ADDRESS)?;
        let room = self.relationships.room.get().checked_sub(address.len())?;
        self.relationships.room.set(room);
        Some(address)
    }

    fn paragraph(&mut self, element: &'a WordElement) -> Read {
        let props = element.first(Tag::ParagraphProps);
        let mark = props.and_then(|p| p.first(Tag::RunProps));
        if mark.is_some_and(|m| m.first(Tag::Deleted).is_some()) {
            self.from_deleted_paragraphs.extend(element.elements());
            return Read::default();
        }
        let value = |e: Option<&WordElement>| e.and_then(|e| e.attr(Attr::Val)).map(str::to_owned);
        let list = props.and_then(|p| p.first(Tag::ListProps));
        let look = ParagraphLook {
            style: value(props.and_then(|p| p.first(Tag::ParagraphStyle))),
            list: value(list.and_then(|l| l.first(Tag::ListId))),
            depth: value(list.and_then(|l| l.first(Tag::ListDepth))),
        };
        let before = std::mem::take(&mut self.from_deleted_paragraphs);
        let Read { pieces, floating } = self.read_all(before.into_iter().chain(element.elements()));
        let mut all = vec![Piece::Paragraph { look, pieces }];
        all.extend(floating);
        Read { pieces: all, floating: Vec::new() }
    }

    fn run(&mut self, element: &'a WordElement) -> Read {
        let props = element.first(Tag::RunProps);
        let has = |tag: Tag| is_on(props.and_then(|p| p.first(tag)));
        let look = RunLook { bold: has(Tag::Bold), italic: has(Tag::Italic), struck: has(Tag::Struck) };
        let style = props.and_then(|p| p.first(Tag::RunStyle)).and_then(|s| s.attr(Attr::Val)).map(str::to_owned);
        let read = self.read_all(element.elements());
        let link = self.fields.iter().rev().find_map(|f| if let Field::Link(href) = f { Some(href.clone()) } else { None });
        read.map(|pieces| {
            let pieces = match link {
                Some(href) => vec![Piece::Link { href, pieces }],
                None => pieces,
            };
            vec![Piece::Run { look, style, pieces }]
        })
    }

    fn hyperlink(&mut self, element: &'a WordElement) -> Read {
        let anchor = element.attr(Attr::Anchor).filter(|a| !a.is_empty());
        let href = element.attr(Attr::RelationshipId).and_then(|id| self.address(id)).map(|target| match anchor {
            Some(anchor) => format!("{}#{anchor}", target.split('#').next().unwrap_or_default()),
            None => target.to_owned(),
        });
        self.read_all(element.elements()).map(|pieces| vec![Piece::Link { href: href.as_deref().and_then(safe_href), pieces }])
    }

    fn field_mark(&mut self, element: &'a WordElement) -> Read {
        match element.attr(Attr::FieldMark) {
            Some("begin") => {
                let checkbox = element.first(Tag::FieldData).and_then(|d| d.first(Tag::FieldCheckbox));
                let checked = checkbox.is_some_and(|c| is_on(c.first(Tag::Checked).or_else(|| c.first(Tag::Default))));
                self.fields.push(Field::Begun { checked });
                self.field_code.clear();
            }
            Some("separate") => {
                if let Some(field) = self.fields.pop() {
                    let checked = matches!(field, Field::Begun { checked: true });
                    self.fields.push(field_of(&self.field_code, checked));
                }
            }
            Some("end") => {
                let field = match self.fields.pop() {
                    Some(Field::Begun { checked }) => Some(field_of(&self.field_code, checked)),
                    other => other,
                };
                if let Some(Field::Checkbox(checked)) = field {
                    return Read::of(Piece::Checkbox(checked));
                }
            }
            _ => {}
        }
        Read::default()
    }

    fn simple_field(&mut self, element: &'a WordElement) -> Read {
        let field = field_of(element.attr(Attr::FieldCode).unwrap_or_default(), false);
        self.read_all(element.elements()).map(|pieces| {
            let pieces = if let Field::Link(href) = field { vec![Piece::Link { href, pieces }] } else { pieces };
            vec![Piece::OutsideTheText(pieces)]
        })
    }

    fn drawing(&mut self, element: &'a WordElement) -> Read {
        let props = element.first(Tag::DrawingProps);
        let text = |name: Attr| props.and_then(|p| p.attr(name)).filter(|t| !js::trim(t).is_empty());
        let alt = text(Attr::Description).or_else(|| text(Attr::Title)).unwrap_or_default();
        let href = props.and_then(|p| p.first(Tag::DrawingLink)).and_then(|l| l.attr(Attr::RelationshipId)).and_then(|id| self.address(id));
        let mut found = vec![element];
        for tag in [Tag::Graphic, Tag::GraphicData, Tag::DrawnPicture, Tag::PictureFill, Tag::PictureSource] {
            found = found.into_iter().flat_map(|e| e.elements().filter(move |e| e.tag == tag)).collect();
        }
        let mut all = Read::default();
        for source in found {
            all.add(self.picture(source.attr(Attr::Embed), alt, href));
        }
        all
    }

    fn picture(&self, id: Option<&str>, alt: &str, href: Option<&str>) -> Read {
        let Some(target) = id.and_then(|id| self.target(id)) else { return Read::default() };
        Read::of(Piece::Picture(Drawn { part: join_path(self.dir, target), alt: alt.to_owned(), href: href.and_then(safe_href) }))
    }

    fn cell(&mut self, element: &'a WordElement) -> Read {
        let props = element.first(Tag::CellProps);
        let span = props.and_then(|p| p.first(Tag::GridSpan)).and_then(|s| s.attr(Attr::Val)).filter(|v| !v.is_empty());
        let span = span.map_or(Some(1), |v| v.trim().parse().ok());
        let continues = props.and_then(|p| p.first(Tag::VMerge)).is_some_and(|m| m.attr(Attr::Val).is_none_or(|v| v.is_empty() || v == "continue"));
        self.read_all(element.elements()).map(|pieces| vec![Piece::Cell { pieces, span, continues, covered: false }])
    }

    fn control(&mut self, element: &'a WordElement) -> Read {
        let content = element.first(Tag::ControlContent).map_or_else(Read::default, |c| self.read_all(c.elements()));
        let Some(checkbox) = element.first(Tag::ControlProps).and_then(|p| p.first(Tag::Checkbox)) else { return content };
        let checked = is_on(checkbox.first(Tag::Checked));
        content.map(|mut pieces| if replace_first_text(&mut pieces, checked) { pieces } else { vec![Piece::Checkbox(checked)] })
    }
}

fn replace_first_text(pieces: &mut [Piece], checked: bool) -> bool {
    pieces.iter_mut().any(|piece| match piece {
        Piece::Text(text) if !text.is_empty() => {
            *piece = Piece::Checkbox(checked);
            true
        }
        other => replace_first_text(other.inside(), checked),
    })
}

fn symbol(element: &WordElement) -> Option<char> {
    let char = element.attr(Attr::Char)?;
    let code = u8::from_str_radix(char.strip_prefix("F0").filter(|rest| rest.len() == 2).unwrap_or(char), 16).ok()?;
    symbols::shown(element.attr(Attr::Font)?, code)
}

fn with_merged_cells_marked(mut rows: Vec<Piece>) -> Vec<Piece> {
    let only_cells = |row: &Piece| matches!(row, Piece::Row(cells) if cells.iter().all(|c| matches!(c, Piece::Cell { .. })));
    if !rows.iter().all(only_cells) {
        return rows;
    }
    let mut started = HashSet::new();
    for row in &mut rows {
        let Piece::Row(cells) = row else { continue };
        let mut column = Some(0_i64);
        for cell in cells {
            let Piece::Cell { span, continues, covered, .. } = cell else { continue };
            *covered = *continues && started.contains(&column);
            if !*covered {
                started.insert(column);
            }
            column = column.zip(*span).and_then(|(at, wide)| at.checked_add(wide));
        }
    }
    rows
}

fn raw_text(pieces: &[Piece], out: &mut String) {
    for piece in pieces {
        match piece {
            Piece::Text(text) => out.push_str(text),
            Piece::Tab => out.push('\t'),
            Piece::Paragraph { pieces, .. } => {
                raw_text(pieces, out);
                out.push_str("\n\n");
            }
            Piece::Run { pieces, .. } | Piece::Link { pieces, .. } | Piece::Row(pieces) | Piece::Table(pieces) | Piece::Cell { pieces, covered: false, .. } => {
                raw_text(pieces, out)
            }
            Piece::Cell { .. } | Piece::Break | Piece::Picture(_) | Piece::Checkbox(_) | Piece::Reference(_) | Piece::OutsideTheText(_) | Piece::Mark => {}
        }
    }
}

fn references_in(pieces: &[Piece], told: &mut HashSet<NoteId>, found: &mut Vec<NoteId>) {
    for piece in pieces {
        match piece {
            Piece::Reference(note) if told.insert(note.clone()) => found.push(note.clone()),
            Piece::Run { pieces, .. }
            | Piece::Link { pieces, .. }
            | Piece::Paragraph { pieces, .. }
            | Piece::Row(pieces)
            | Piece::Table(pieces)
            | Piece::Cell { pieces, covered: false, .. } => references_in(pieces, told, found),
            _ => {}
        }
    }
}

struct Relationship {
    kind: String,
    target: String,
}

#[derive(Default)]
struct Relationships {
    all: Vec<Relationship>,
    targets: HashMap<String, String>,
    room: Cell<usize>,
}

fn split_path(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn join_path(base: &str, target: &str) -> String {
    let joined = if base.is_empty() || target.starts_with('/') { target.to_owned() } else { format!("{base}/{target}") };
    joined.strip_prefix('/').map(str::to_owned).unwrap_or(joined)
}

fn relationships_of(package: &mut Package<'_>, part: &str) -> OfficeResult<Relationships> {
    let (dir, base) = split_path(part);
    let mut found = Relationships { room: Cell::new(ROOM_FOR_ADDRESSES), ..Relationships::default() };
    let Some(root) = read_xml(package, &join_path(dir, &format!("_rels/{base}.rels")))? else { return Ok(found) };
    for element in root.elements().filter(|e| e.tag == Tag::Relationship) {
        let Some(target) = element.attr(Attr::Target) else { continue };
        if let Some(id) = element.attr(Attr::RelationshipId) {
            found.targets.insert(id.to_owned(), target.to_owned());
        }
        if let Some(kind) = element.attr(Attr::RelationshipType) {
            found.all.push(Relationship { kind: kind.to_owned(), target: target.to_owned() });
        }
    }
    Ok(found)
}

fn part_path(package: &Package<'_>, relationships: &Relationships, base: &str, name: &str, fallback: String) -> String {
    let kind = format!("{RELATIONSHIPS}{name}");
    relationships.all.iter().filter(|r| r.kind == kind).map(|r| join_path(base, &r.target)).find(|path| package.has(path)).unwrap_or(fallback)
}

fn read_xml(package: &mut Package<'_>, path: &str) -> OfficeResult<Option<WordElement>> {
    let Some(part) = package.read(path)? else { return Ok(None) };
    xml::tree::<WordXml>(&part)
}

#[derive(Default)]
pub(super) struct Notes {
    all: Vec<(NoteId, Vec<Piece>)>,
    numbers: HashMap<NoteId, usize>,
}

impl Notes {
    pub fn number(&self, id: &NoteId) -> Option<usize> {
        self.numbers.get(id).copied()
    }

    pub fn bodies(&self) -> impl Iterator<Item = &[Piece]> {
        self.all.iter().map(|(_, pieces)| pieces.as_slice())
    }
}

pub(super) struct Document<'a> {
    package: Package<'a>,
    main: String,
    relationships: Relationships,
}

impl<'a> Document<'a> {
    pub fn open(bytes: &'a [u8]) -> OfficeResult<Self> {
        let mut package = Package::open(bytes)?;
        let top = relationships_of(&mut package, "")?;
        let main = part_path(&package, &top, "", "officeDocument", "word/document.xml".to_owned());
        if !package.has(&main) {
            return Err(OfficeError::damaged(()));
        }
        let relationships = relationships_of(&mut package, &main)?;
        Ok(Self { package, main, relationships })
    }

    pub fn body(&mut self) -> OfficeResult<Vec<Piece>> {
        let document = read_xml(&mut self.package, &self.main)?;
        let body = document.as_ref().and_then(|d| d.first(Tag::Body)).ok_or_else(|| OfficeError::damaged(()))?;
        Body::pieces_in(body, &self.relationships, split_path(&self.main).0)
    }

    fn related_path(&self, name: &str) -> String {
        part_path(&self.package, &self.relationships, split_path(&self.main).0, name, format!("word/{name}.xml"))
    }

    pub fn related(&mut self, name: &str) -> OfficeResult<Option<WordElement>> {
        let path = self.related_path(name);
        read_xml(&mut self.package, &path)
    }

    pub fn notes_for(&mut self, body: &[Piece]) -> OfficeResult<Notes> {
        let mut wanted = Vec::new();
        references_in(body, &mut HashSet::new(), &mut wanted);
        let mut read = HashMap::new();
        for kind in [NoteKind::Footnote, NoteKind::Endnote] {
            if !wanted.iter().any(|r| r.kind == kind) {
                continue;
            }
            let path = self.related_path(kind.part());
            let relationships = relationships_of(&mut self.package, &path)?;
            let Some(notes) = read_xml(&mut self.package, &path)? else { continue };
            let by_id: HashMap<&str, &WordElement> = notes.elements().filter(|e| e.tag == Tag::Note).filter_map(|e| Some((e.attr(Attr::Id)?, e))).collect();
            for note in wanted.iter().filter(|r| r.kind == kind) {
                if let Some(element) = by_id.get(note.id.as_str()) {
                    read.insert(note.clone(), Body::pieces_in(element, &relationships, split_path(&path).0)?);
                }
            }
        }
        let all: Vec<_> = wanted.into_iter().filter_map(|id| read.remove(&id).map(|pieces| (id, pieces))).collect();
        let numbers = all.iter().enumerate().map(|(at, (id, _))| (id.clone(), at + 1)).collect();
        Ok(Notes { all, numbers })
    }

    pub fn part(&mut self, name: &str) -> Option<Vec<u8>> {
        self.package.bytes(name).ok().flatten()
    }
}

pub fn text(bytes: &[u8]) -> OfficeResult<String> {
    let mut document = Document::open(bytes)?;
    let body = document.body()?;
    let mut out = String::new();
    raw_text(&body, &mut out);
    let notes = document.notes_for(&body)?;
    for kind in [NoteKind::Footnote, NoteKind::Endnote] {
        for (_, pieces) in notes.all.iter().filter(|(id, _)| id.kind == kind) {
            raw_text(pieces, &mut out);
        }
    }
    Ok(out)
}
