use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, AvailableSpace, Bounds, ClipboardItem, Context, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    ListOffset, ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, Role, Subscription, Task, UTF16Selection, Window, anchored, canvas,
    deferred, div, list, point, relative, svg,
};
use notes_core::attachments::PictureSource;
use notes_core::dates::{DateStyle, Dates};
use notes_core::html_markdown::{Converted, html_to_markdown};
use notes_core::inline_menu::{BlockItem, PickerNote, TriggerKind, apply_item, detect_trigger, formula_block, link_edit, note_link};
use notes_core::link_dialog::{link_around, link_range, remove_link, set_link};
use notes_core::live_edit::{self, History, shift, shift_range};
use notes_core::live_marks::{line_around, ordered, shown};
use notes_core::markdown::{Block, BlockKind, InlineKind, parse_with_tags};
use notes_core::math_edit::{FormulaSpot, formula_at, formula_edit, is_empty_formula, preview_edit, restore_edit};
use notes_core::paste::{follow, place_markdown, selection_after, takes_only_text};
use notes_core::source_edit::{self, Edit};
use notes_core::store::NoteInput;
use notes_core::tag_edit::{Format, toggle};
use notes_core::text::truncate;

use crate::clipboard_html::clipboard_html;
use crate::code_blocks::{CodeBlocks, CopyCodeFn, code_at, code_of};
use crate::copy_button::COPY_FAILED;
use crate::editor::{BODY_LINE_HEIGHT, EDITOR_FONT};
use crate::folds::{Fold, Folds};
use crate::inline_menu::{Choice, INLINE_MENU_GAP, INLINE_MENU_MAX_W, INLINE_MENU_MIN_W, INLINE_ROW_H, InlineMenu, LastPlace, picker_menu, picker_rows, slash_menu};
use crate::library::SharedLibrary;
use crate::link_dialog::{LinkDialog, LinkDialogEvent, ONE_BLOCK, SELECT_FIRST};
use crate::math_popover::{GAP, MathPopover, MathPopoverEvent};
use crate::math_view::Formulas;
use crate::note_list::{MENU_LINE, MENU_MAX_H, key_text};
use crate::palette::ICON;
use crate::pictures::{Pictures, clipboard_picture};
use crate::rendered::{
    CODE_COPIED, CodeLook, FoldFn, FormulaBoxes, FormulaFn, Hit, LinkTarget, LiveLook, Look, TaskFn, folding_row, gap_row, link_at, rendered_list, row_gaps, unresolved_names,
};
use crate::theme::{CARET_W, EDGE_TOLERANCE, FONT_MONO, FONT_SANS, OFF_LINE_REACH, R_MD, R_SM, S1, S2, S4, T_SM, T_XS, Theme};

pub const MOVE_LIMIT: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveEdited;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveRequest {
    Follow(LinkTarget),
    Notice(&'static str),
    Toast(String),
    Created(String),
    Picture(PictureSource),
    PickPicture,
    AttachFiles,
}

pub const NO_LINK_AT_CARET: &str = "Put the caret on a link to open it.";
pub const NOT_TEXT: &str = "Select some text first. Code, formulas and pictures cannot be formatted.";
pub const CREATE_FAILED: &str = "Could not create the note: ";

pub fn created_message(title: &str) -> String {
    format!("Created \"{}{}", truncate(title, notes_core::inline_menu::NEW_NOTE_TITLE_MAX), key_text("\". Ctrl+click the link to open it.", crate::band::Os::CURRENT))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Block(usize),
    Gap(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Key {
    Block(Range<usize>, u8, Fold),
    Gap(usize),
}

fn kind_tag(kind: &BlockKind) -> u8 {
    match kind {
        BlockKind::Paragraph => 0,
        BlockKind::Heading { level } => 1 + *level,
        BlockKind::Quote => 10,
        BlockKind::BulletList { .. } => 11,
        BlockKind::OrderedList { .. } => 12,
        BlockKind::ListItem { .. } => 13,
        BlockKind::CodeFence { .. } => 14,
        BlockKind::IndentedCode { .. } => 15,
        BlockKind::MathBlock { .. } => 16,
        BlockKind::Html { .. } => 17,
        BlockKind::Rule => 18,
        BlockKind::Table => 19,
        _ => 20,
    }
}

#[derive(Debug, Clone)]
pub struct Editing {
    pub spot: FormulaSpot,
    pub original: String,
    pub current: Range<usize>,
    pub fresh: bool,
    inserted: Option<Edit>,
    version: u64,
    place: LastPlace,
}

struct Pasting {
    id: usize,
    version: u64,
    target: Range<usize>,
    text: String,
    html: Task<Option<String>>,
}

fn caret_box(hit: &Hit, at: usize) -> Option<Bounds<Pixels>> {
    let origin = hit.layout.position_for_index(hit.map.to_display(at))?;
    Some(Bounds { origin, size: gpui_kit::size(CARET_W, hit.layout.line_height()) })
}

fn letter_box(hits: &[Hit], at: usize) -> Option<Bounds<Pixels>> {
    let hit = hits.iter().find(|h| h.map.range.contains(&at)).or_else(|| hits.iter().find(|h| h.map.claims(at)))?;
    let caret = caret_box(hit, at)?;
    let next = hit.layout.position_for_index(hit.map.to_display(at) + 1);
    let wrapped = next.filter(|next| next.y > caret.top()).map(|next| Bounds { origin: point(hit.layout.bounds().left(), next.y), size: caret.size });
    Some(wrapped.unwrap_or(caret))
}

fn formula_place(boxes: &[(usize, Bounds<Pixels>)], hits: &[Hit], at: usize) -> Option<Bounds<Pixels>> {
    boxes.iter().rev().find(|(start, _)| *start == at).map(|(_, b)| *b).or_else(|| letter_box(hits, at))
}

fn kept_beside(target: Bounds<Pixels>, view: Bounds<Pixels>) -> Bounds<Pixels> {
    let top = target.top().clamp(view.top() - target.size.height, view.bottom().max(view.top()));
    Bounds { origin: point(target.left(), top), size: target.size }
}

fn below(find: impl FnOnce() -> Option<Bounds<Pixels>> + 'static, last: &LastPlace, gap: Pixels, float: AnyElement) -> AnyElement {
    let last = Rc::clone(last);
    deferred(
        canvas(
            move |view, window, cx| {
                let target = find().map(|found| kept_beside(found, view)).or(last.get())?;
                last.set(Some(target));
                let mut placed = anchored()
                    .anchor(Anchor::TopLeft)
                    .attach(target, Anchor::BottomLeft)
                    .offset(point(Pixels::ZERO, gap))
                    .snap_to_window_with_margin(S2)
                    .child(float)
                    .into_any_element();
                placed.prepaint_as_root(Point::default(), window.viewport_size().map(AvailableSpace::Definite), window, cx);
                Some(placed)
            },
            |_, placed, window, cx| {
                if let Some(mut placed) = placed {
                    placed.paint(window, cx);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    )
    .with_priority(gpui_kit::base::POPUP_PRIORITY)
    .into_any_element()
}

pub fn map_through(old: &str, new: &str, at: usize) -> Option<usize> {
    let same_start = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    let room = old.len().min(new.len()) - same_start;
    let same_end = old.bytes().rev().zip(new.bytes().rev()).take(room).take_while(|(a, b)| a == b).count();
    if at <= same_start {
        Some(at)
    } else if at >= old.len() - same_end {
        Some(at + new.len() - old.len())
    } else {
        None
    }
}

pub fn rows_for(blocks: &[Block], caret: usize) -> Vec<Row> {
    let in_block = blocks.iter().any(|b| b.range.start <= caret && caret <= b.range.end);
    let mut rows = Vec::with_capacity(blocks.len() + 1);
    let mut gap_placed = in_block;
    for (i, b) in blocks.iter().enumerate() {
        if !gap_placed && b.range.start > caret {
            rows.push(Row::Gap(caret));
            gap_placed = true;
        }
        rows.push(Row::Block(i));
    }
    if !gap_placed {
        rows.push(Row::Gap(caret));
    }
    rows
}

pub struct LiveNote {
    library: SharedLibrary,
    id: String,
    theme: &'static Theme,
    text: String,
    blocks: Vec<Block>,
    gaps: Vec<Pixels>,
    unresolved: HashSet<String>,
    selection: Range<usize>,
    marked: Option<Range<usize>>,
    history: History,
    list: ListState,
    rows: Vec<Row>,
    hits: Rc<RefCell<Vec<Hit>>>,
    focus: FocusHandle,
    version: u64,
    parsing: Option<Task<()>>,
    goal_x: Option<Pixels>,
    selecting: bool,
    frame: Option<Rc<LiveLook>>,
    pictures: Option<Rc<Pictures>>,
    formulas: Option<Rc<Formulas>>,
    code: Option<Entity<CodeBlocks>>,
    on_copy: CopyCodeFn,
    on_task: TaskFn,
    folds: Folds,
    on_fold: FoldFn,
    menu: Option<InlineMenu>,
    menu_key: Option<(TriggerKind, usize, String)>,
    dismissed: Option<(TriggerKind, usize)>,
    dates: Option<Rc<Dates>>,
    picker: Option<(usize, Rc<Vec<PickerNote>>)>,
    link_dialog: Option<Entity<LinkDialog>>,
    link_version: u64,
    _link_events: Option<Subscription>,
    math_popover: Option<Entity<MathPopover>>,
    _math_events: Option<Subscription>,
    editing: Option<Editing>,
    on_formula: FormulaFn,
    formula_boxes: FormulaBoxes,
    pastes: VecDeque<Pasting>,
    last_paste: usize,
    pasting: Option<Task<()>>,
}

impl EventEmitter<LiveEdited> for LiveNote {}
impl EventEmitter<LiveRequest> for LiveNote {}

impl Focusable for LiveNote {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl LiveNote {
    pub fn new(library: SharedLibrary, id: String, text: String, theme: &'static Theme, cx: &mut Context<Self>) -> Self {
        let blocks = parse_with_tags(&text);
        let unresolved = unresolved_names(&blocks, |names| library.borrow().store.resolve_wiki_links(&id, names));
        let gaps = row_gaps(&blocks);
        let folds = Folds::new(&text, &blocks);
        let rows = rows_for(&blocks, 0);
        let list = rendered_list();
        list.reset(rows.len());
        Self {
            library,
            id,
            theme,
            text,
            blocks,
            gaps,
            unresolved,
            selection: 0..0,
            marked: None,
            history: History::default(),
            list,
            rows,
            hits: Rc::new(RefCell::new(Vec::new())),
            focus: cx.focus_handle(),
            version: 0,
            parsing: None,
            goal_x: None,
            selecting: false,
            frame: None,
            pictures: None,
            formulas: None,
            code: None,
            on_copy: {
                let this = cx.weak_entity();
                Rc::new(move |at, _: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |this, cx| {
                        this.copy_code_at(at, cx);
                    });
                })
            },
            menu: None,
            menu_key: None,
            dismissed: None,
            dates: None,
            picker: None,
            link_dialog: None,
            link_version: 0,
            _link_events: None,
            math_popover: None,
            _math_events: None,
            editing: None,
            on_formula: {
                let this = cx.weak_entity();
                Rc::new(move |at, window: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |this, cx| this.edit_formula_at(at, window, cx));
                })
            },
            formula_boxes: Rc::new(RefCell::new(Vec::new())),
            pastes: VecDeque::new(),
            last_paste: 0,
            pasting: None,
            folds,
            on_fold: {
                let this = cx.weak_entity();
                Rc::new(move |at, _: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |this, cx| this.toggle_details(at, cx));
                })
            },
            on_task: {
                let this = cx.weak_entity();
                Rc::new(move |at, _: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |this, cx| this.toggle_task(at, cx));
                })
            },
        }
    }

    pub fn with_pictures(mut self, pictures: Rc<Pictures>) -> Self {
        self.pictures = Some(pictures);
        self
    }

    pub fn with_formulas(mut self, formulas: Rc<Formulas>) -> Self {
        self.formulas = Some(formulas);
        self
    }

    pub fn with_code(mut self, code: Entity<CodeBlocks>) -> Self {
        self.code = Some(code);
        self
    }

    pub fn code_at_caret(&self) -> Option<usize> {
        let caret = self.selection.end;
        live_edit::path_at(&self.blocks, caret).last().filter(|b| code_of(&b.kind).is_some_and(|code| !code.is_empty())).map(|b| b.range.start)
    }

    pub fn copy_code_at(&mut self, at: usize, cx: &mut Context<Self>) -> Option<bool> {
        let text = code_at(&self.current_blocks(), at)?;
        let code = self.code.as_ref()?;
        Some(code.update(cx, |code, cx| code.copy(at, &text, cx)))
    }

    pub fn copy_code_at_caret(&mut self, cx: &mut Context<Self>) {
        if let Some(copied) = self.code_at_caret().and_then(|at| self.copy_code_at(at, cx)) {
            cx.emit(LiveRequest::Notice(if copied { CODE_COPIED } else { COPY_FAILED }));
        }
    }

    fn settled(&mut self, at: usize, cx: &mut Context<Self>) -> Option<usize> {
        if self.editing.is_none() {
            return Some(at);
        }
        let before = self.text.clone();
        self.commit_open_edit(cx);
        map_through(&before, &self.text, at)
    }

    pub fn toggle_task(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(at) = self.settled(at, cx) else { return };
        let next = match self.text.get(at..at + 1) {
            Some(" ") => "x",
            Some("x" | "X") => " ",
            _ => return,
        };
        let edit = Edit { range: at..at + 1, text: next.to_owned(), selection: self.selection.clone() };
        self.apply(edit, true, cx);
    }

    pub fn toggle_details(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(at) = self.settled(at, cx) else { return };
        let old = self.keys();
        self.folds.flip(at);
        self.sync_rows(old, &[]);
        cx.notify();
    }

    pub fn format(&mut self, format: &Format, cx: &mut Context<Self>) {
        self.commit_open_edit(cx);
        if self.marked.is_some() {
            return;
        }
        match toggle(&self.text, &self.current_blocks(), &self.selection, format) {
            Some(edit) => self.apply(edit, true, cx),
            None => cx.emit(LiveRequest::Notice(NOT_TEXT)),
        }
    }

    pub fn selection_place(&self) -> Option<Bounds<Pixels>> {
        self.position_of(ordered(&self.selection).start).map(|(origin, line, _)| Bounds { origin, size: gpui_kit::size(CARET_W, line) })
    }

    pub fn caret_link(&self) -> Option<LinkTarget> {
        let selection = ordered(&self.selection);
        if !selection.is_empty() {
            return None;
        }
        link_at(&self.blocks, selection.start)
    }

    pub fn open_link_at_caret(&mut self, cx: &mut Context<Self>) {
        match self.caret_link() {
            Some(target) => cx.emit(LiveRequest::Follow(target)),
            None => cx.emit(LiveRequest::Notice(NO_LINK_AT_CARET)),
        }
    }

    fn current_blocks(&self) -> Cow<'_, [Block]> {
        if self.parsing.is_some() { Cow::Owned(parse_with_tags(&self.text)) } else { Cow::Borrowed(&self.blocks) }
    }

    pub fn link_dialog(&self) -> Option<&Entity<LinkDialog>> {
        self.link_dialog.as_ref()
    }

    pub fn open_link_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_open_edit(cx);
        if self.marked.is_some() {
            return;
        }
        let selection = ordered(&self.selection);
        let blocks = self.current_blocks();
        let existing = link_around(&blocks, &selection).map(|link| link.href);
        if existing.is_none() && selection.is_empty() {
            cx.emit(LiveRequest::Notice(SELECT_FIRST));
            return;
        }
        if existing.is_none() && link_range(&blocks, &selection).is_none() {
            cx.emit(LiveRequest::Notice(ONE_BLOCK));
            return;
        }
        drop(blocks);
        self.menu = None;
        let dialog = match &self.link_dialog {
            Some(dialog) => dialog.clone(),
            None => {
                let library = self.library.clone();
                let theme = self.theme;
                let dialog = cx.new(|cx| LinkDialog::new(library, theme, window, cx));
                self._link_events = Some(cx.subscribe_in(&dialog, window, Self::link_event));
                self.link_dialog = Some(dialog.clone());
                dialog
            }
        };
        self.link_version = self.version;
        let id = self.id.clone();
        dialog.update(cx, |dialog, cx| dialog.open(&id, selection, existing, window, cx));
        cx.notify();
    }

    fn link_event(&mut self, _: &Entity<LinkDialog>, event: &LinkDialogEvent, window: &mut Window, cx: &mut Context<Self>) {
        let unchanged = self.version == self.link_version;
        let blocks = self.current_blocks();
        let edit = match event {
            LinkDialogEvent::Apply { href, selection } if unchanged => set_link(&self.text, &blocks, selection, href),
            LinkDialogEvent::Remove { selection } if unchanged => remove_link(&self.text, &blocks, selection),
            _ => None,
        };
        if let Some(edit) = edit {
            self.apply(edit, true, cx);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn math_popover(&self) -> Option<&Entity<MathPopover>> {
        self.math_popover.as_ref()
    }

    pub fn editing(&self) -> Option<&Editing> {
        self.editing.as_ref()
    }

    fn popover_open(&self, cx: &App) -> bool {
        self.math_popover.as_ref().is_some_and(|p| p.read(cx).is_open())
    }

    pub fn commit_open_edit(&mut self, cx: &mut Context<Self>) {
        let taken = self.math_popover.as_ref().and_then(|p| p.update(cx, |p, cx| p.take(cx)));
        match taken {
            Some(latex) => self.finish_edit(Some(&latex), cx),
            None if self.editing.is_some() => self.finish_edit(None, cx),
            None => {}
        }
    }

    pub fn edit_formula_at(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.marked.is_some() {
            return false;
        }
        let place = formula_place(&self.formula_boxes.borrow(), &self.hits.borrow(), at);
        let Some(at) = self.settled(at, cx) else { return false };
        let spot = formula_at(&self.text, &self.current_blocks(), at);
        match spot {
            Some(spot) => {
                self.start_edit(spot, None, place, window, cx);
                true
            }
            None => false,
        }
    }

    fn start_edit(&mut self, spot: FormulaSpot, inserted: Option<Edit>, place: Option<Bounds<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let original = self.text[spot.range.clone()].to_owned();
        let field = spot.field_text();
        let kind = spot.kind;
        self.editing = Some(Editing { current: spot.range.clone(), spot, original, fresh: inserted.is_some(), inserted, version: self.version, place: Rc::new(Cell::new(place)) });
        let popover = match &self.math_popover {
            Some(popover) => popover.clone(),
            None => {
                let theme = self.theme;
                let popover = cx.new(|cx| MathPopover::new(theme, window, cx));
                self._math_events = Some(cx.subscribe_in(&popover, window, Self::math_event));
                self.math_popover = Some(popover.clone());
                popover
            }
        };
        popover.update(cx, |popover, cx| popover.open(&field, kind, window, cx));
        cx.notify();
    }

    fn math_event(&mut self, _: &Entity<MathPopover>, event: &MathPopoverEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            MathPopoverEvent::Preview(latex) => {
                self.preview(latex, cx);
                return;
            }
            MathPopoverEvent::Done(latex) => self.finish_edit(Some(latex), cx),
            MathPopoverEvent::Remove => self.finish_edit(Some(""), cx),
            MathPopoverEvent::Cancel => self.finish_edit(None, cx),
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn preview(&mut self, latex: &str, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.as_ref().filter(|e| e.version == self.version) else { return };
        let edit = preview_edit(&editing.spot, &editing.original, &editing.current, latex, &self.selection);
        if self.text.get(edit.range.clone()) == Some(edit.text.as_str()) {
            return;
        }
        let current = edit.range.start..edit.range.start + edit.text.len();
        self.apply(edit, false, cx);
        if let Some(editing) = self.editing.as_mut() {
            editing.current = current;
            editing.version = self.version;
        }
    }

    fn finish_edit(&mut self, latex: Option<&str>, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.take() else { return };
        if editing.version != self.version {
            cx.notify();
            return;
        }
        if self.text.get(editing.current.clone()) != Some(editing.original.as_str()) {
            let restore = restore_edit(&editing.original, &editing.current, &self.selection);
            self.apply(restore, false, cx);
        }
        if let Some(inserted) = editing.inserted {
            self.finish_new_formula(&editing.spot, inserted, latex, cx);
            return;
        }
        let Some(latex) = latex else {
            cx.notify();
            return;
        };
        let edit = formula_edit(&self.text, &editing.spot, latex, &self.selection);
        if self.text.get(edit.range.clone()) == Some(edit.text.as_str()) {
            self.select(edit.selection, cx);
            return;
        }
        self.apply(edit, true, cx);
    }

    fn finish_new_formula(&mut self, spot: &FormulaSpot, inserted: Edit, latex: Option<&str>, cx: &mut Context<Self>) {
        let latex = latex.filter(|latex| !is_empty_formula(spot.kind, latex));
        let Some(latex) = latex else {
            self.undo_step(cx);
            return;
        };
        let end = spot.range.end;
        let edit = formula_edit(&self.text, spot, latex, &(end..end));
        let from = spot.range.start - inserted.range.start;
        let to = from + spot.range.len();
        let (Some(head), Some(tail)) = (inserted.text.get(..from), inserted.text.get(to..)) else { return };
        let joined = Edit { range: inserted.range.clone(), text: format!("{head}{}{tail}", edit.text), selection: edit.selection };
        self.undo_step(cx);
        self.apply(joined, true, cx);
    }

    pub fn refresh_links(&mut self, cx: &mut Context<Self>) {
        let library = self.library.clone();
        let id = self.id.clone();
        self.unresolved = unresolved_names(&self.blocks, |names| library.borrow().store.resolve_wiki_links(&id, names));
        self.list.reset(self.rows.len());
        cx.notify();
    }

    pub fn menu(&self) -> Option<&InlineMenu> {
        self.menu.as_ref()
    }

    fn dates(&mut self) -> Rc<Dates> {
        self.dates.get_or_insert_with(|| Rc::new(Dates::system())).clone()
    }

    pub fn update_menu(&mut self, focused: bool) {
        let trigger = if focused && self.marked.is_none() { detect_trigger(&self.text, &self.blocks, &self.selection) } else { None };
        let key = trigger.as_ref().map(|t| (t.kind, t.range.start, t.query.clone()));
        if key == self.menu_key {
            return;
        }
        self.menu_key = key;
        if trigger.as_ref().is_none_or(|t| t.kind != TriggerKind::Link) {
            self.picker = None;
        }
        let Some(trigger) = trigger else {
            self.dismissed = None;
            self.menu = None;
            return;
        };
        if self.dismissed == Some((trigger.kind, trigger.range.start)) {
            self.menu = None;
            return;
        }
        let items = match trigger.kind {
            TriggerKind::Slash => slash_menu(&trigger),
            TriggerKind::Link => {
                let dates = self.dates();
                let notes = match &self.picker {
                    Some((start, notes)) if *start == trigger.range.start => notes.clone(),
                    _ => Rc::new(picker_rows(&self.library.borrow().store)),
                };
                self.picker = Some((trigger.range.start, notes.clone()));
                let now = self.library.borrow().store.now();
                picker_menu(&trigger.query, &notes, &self.id, now, &dates)
            }
        };
        let place = self.menu.as_ref().filter(|m| m.trigger.range.start == trigger.range.start).map(|m| Rc::clone(&m.place));
        let place = place.unwrap_or_else(|| Rc::new(Cell::new(letter_box(&self.hits.borrow(), trigger.range.start))));
        self.menu = (!items.is_empty()).then(|| InlineMenu { place, ..InlineMenu::new(trigger, items) });
    }

    fn menu_key_down(&mut self, key: &str, plain: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.marked.is_some() || !plain {
            return false;
        }
        let Some(menu) = self.menu.as_mut().filter(|m| m.place.get().is_some()) else { return false };
        match key {
            "up" | "down" => {
                menu.step(key == "down");
                cx.notify();
            }
            "enter" | "tab" => {
                let at = menu.active;
                self.choose(at, window, cx);
            }
            "escape" => {
                self.dismissed = Some((menu.trigger.kind, menu.trigger.range.start));
                self.menu = None;
                cx.notify();
            }
            _ => return false,
        }
        true
    }

    pub fn choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_open_edit(cx);
        let Some(menu) = self.menu.take() else { return };
        let Some(item) = menu.items.get(at) else { return };
        let range = self.after_waiting_pastes(&menu.trigger.range);
        self.settle_pastes(cx);
        let place = menu.place.get();
        if self.text.get(range.clone()) != Some(menu.trigger.typed().as_str()) {
            cx.notify();
            return;
        }
        match item.choice.clone() {
            Choice::Block(BlockItem::Formula) => self.insert_formula(range, place, window, cx),
            Choice::Block(BlockItem::Picture) => {
                self.apply(apply_item(&self.text, &range, BlockItem::Picture, ""), true, cx);
                cx.emit(LiveRequest::PickPicture);
            }
            Choice::Block(BlockItem::Attach) => {
                self.apply(apply_item(&self.text, &range, BlockItem::Attach, ""), true, cx);
                cx.emit(LiveRequest::AttachFiles);
            }
            Choice::Block(block) => {
                let today = {
                    let dates = self.dates();
                    dates.format_date(DateStyle::LongDate, self.library.borrow().store.now())
                };
                self.apply(apply_item(&self.text, &range, block, &today), true, cx);
            }
            Choice::Note { id, title } => {
                let link = self.link_to(&id, &title);
                self.apply(link_edit(&range, &link), true, cx);
            }
            Choice::Create(title) => {
                let folder_id = self.library.borrow().store.get(&self.id).and_then(|n| n.folder_id.clone());
                let created = self.library.borrow_mut().store.create(NoteInput { title: Some(title.clone()), folder_id, ..NoteInput::default() });
                match created {
                    Ok(note) => {
                        self.picker = None;
                        let link = self.link_to(&note.id, &title);
                        self.apply(link_edit(&range, &link), true, cx);
                        cx.emit(LiveRequest::Created(created_message(&title)));
                    }
                    Err(err) => {
                        cx.emit(LiveRequest::Toast(format!("{CREATE_FAILED}{}", err.message)));
                        cx.notify();
                    }
                }
            }
        }
    }

    fn insert_formula(&mut self, trigger: Range<usize>, place: Option<Bounds<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let at = trigger.start;
        self.apply(Edit { range: trigger, text: String::new(), selection: at..at }, true, cx);
        let edit = formula_block(&self.text, at);
        let start = edit.selection.start;
        self.apply(edit.clone(), true, cx);
        if let Some(spot) = formula_at(&self.text, &self.current_blocks(), start) {
            self.start_edit(spot, Some(edit), place, window, cx);
        }
    }

    fn link_to(&self, id: &str, title: &str) -> String {
        let library = self.library.borrow();
        let store = &library.store;
        let in_vault = store.get(&self.id).is_some_and(|n| n.vault_id.is_some());
        let wiki = if in_vault { store.wiki_link_for(&self.id, id) } else { None };
        note_link(title, id, wiki.as_deref())
    }

    fn menu_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let t = self.theme;
        let mono = menu.monospace_keys();
        let rows = menu.items.iter().enumerate().map(|(ix, item)| {
            let active = ix == menu.active;
            let quiet = if active { t.selected_fg } else { t.fg_3 };
            div()
                .id(("inline-item", ix))
                .debug_selector(move || format!("inline-item-{ix}"))
                .role(Role::ListBoxOption)
                .aria_selected(active)
                .flex()
                .flex_none()
                .items_center()
                .gap(S2)
                .min_h(INLINE_ROW_H)
                .px(S2)
                .rounded(R_SM)
                .cursor_pointer()
                .text_color(if active { t.selected_fg } else { t.fg })
                .when(active, |row| row.bg(t.selected))
                .child(svg().path(item.icon.clone()).size(ICON).flex_none().text_color(quiet))
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(item.title.clone()))
                .when(!item.keys.is_empty(), |row| {
                    row.child(div().flex_none().pl(S4).text_size(T_XS).text_color(quiet).when(mono, |k| k.font_family(FONT_MONO)).child(item.keys.clone()))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.choose(ix, window, cx);
                    }),
                )
                .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                    if let Some(menu) = this.menu.as_mut().filter(|m| m.active != ix) {
                        menu.active = ix;
                        cx.notify();
                    }
                }))
        });
        let float = div()
            .id("inline-menu")
            .debug_selector(|| "inline-menu".into())
            .role(Role::ListBox)
            .aria_label(if mono { "Insert" } else { "Link to a note" })
            .occlude()
            .p(S1)
            .flex()
            .flex_col()
            .min_w(INLINE_MENU_MIN_W)
            .max_w(INLINE_MENU_MAX_W)
            .max_h(MENU_MAX_H)
            .overflow_y_scroll()
            .track_scroll(&menu.scroll)
            .bg(t.raised)
            .border(MENU_LINE)
            .border_color(t.float_line)
            .rounded(R_MD)
            .shadow(t.float_shadows())
            .font_family(FONT_SANS)
            .text_size(T_SM)
            .line_height(relative(BODY_LINE_HEIGHT))
            .children(rows);
        let hits = Rc::clone(&self.hits);
        let start = menu.trigger.range.start;
        Some(below(move || letter_box(&hits.borrow(), start), &menu.place, INLINE_MENU_GAP, float.into_any_element()))
    }

    fn popover_element(&self, cx: &App) -> Option<AnyElement> {
        let editing = self.editing.as_ref()?;
        let popover = self.math_popover.clone().filter(|p| p.read(cx).is_open())?;
        let (boxes, hits) = (Rc::clone(&self.formula_boxes), Rc::clone(&self.hits));
        let start = editing.current.start;
        Some(below(move || formula_place(&boxes.borrow(), &hits.borrow(), start), &editing.place, GAP, popover.into_any_element()))
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn listed_rows(&self) -> usize {
        self.list.item_count()
    }

    pub fn is_parsing(&self) -> bool {
        self.parsing.is_some()
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            self.list.reset(self.rows.len());
            if let Some(dialog) = &self.link_dialog {
                dialog.update(cx, |dialog, cx| dialog.set_theme(theme, cx));
            }
            if let Some(popover) = &self.math_popover {
                popover.update(cx, |popover, cx| popover.set_theme(theme, cx));
            }
            cx.notify();
        }
    }

    pub fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        self.list.scroll_to_end();
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    fn keys(&self) -> Vec<Key> {
        let folds = self.folds.of(&self.blocks);
        self.rows
            .iter()
            .map(|row| match row {
                Row::Block(i) => self.blocks.get(*i).map_or(Key::Gap(usize::MAX), |b| Key::Block(b.range.clone(), kind_tag(&b.kind), folds.get(*i).copied().unwrap_or_default())),
                Row::Gap(at) => Key::Gap(*at),
            })
            .collect()
    }

    fn touches_row(&self, key: &Key, touched: &[Range<usize>]) -> bool {
        let range = match key {
            Key::Block(r, ..) => r.clone(),
            Key::Gap(at) => *at..*at,
        };
        touched.iter().any(|t| t.start <= range.end && t.end >= range.start)
    }

    fn sync_rows(&mut self, old: Vec<Key>, touched: &[Range<usize>]) {
        self.rows = rows_for(&self.blocks, self.selection.end);
        let new = self.keys();
        if old.len() == new.len() {
            for (i, (a, b)) in old.iter().zip(&new).enumerate() {
                if a != b || self.touches_row(b, touched) {
                    self.list.splice(i..i + 1, 1);
                }
            }
            return;
        }
        let same = |a: &Key, b: &Key| a == b && !self.touches_row(b, touched);
        let prefix = old.iter().zip(&new).take_while(|(a, b)| same(a, b)).count();
        let room = old.len().min(new.len()) - prefix;
        let suffix = old.iter().rev().zip(new.iter().rev()).take(room).take_while(|(a, b)| same(a, b)).count();
        self.list.splice(prefix..old.len() - suffix, new.len() - prefix - suffix);
    }

    fn select(&mut self, selection: Range<usize>, cx: &mut Context<Self>) {
        let before = self.selection.clone();
        let old = self.keys();
        self.selection = selection;
        self.marked = None;
        self.folds.open_around(self.selection.end, &self.blocks);
        let touched = [ordered(&before), ordered(&self.selection)];
        self.sync_rows(old, &touched);
        self.reveal();
        cx.notify();
    }

    fn caret_row(&self) -> Option<usize> {
        let caret = self.selection.end;
        self.rows.iter().position(|row| match row {
            Row::Block(i) => self.blocks.get(*i).is_some_and(|b| b.range.start <= caret && caret <= b.range.end),
            Row::Gap(at) => *at == caret,
        })
    }

    fn reveal(&self) {
        if let Some(ix) = self.caret_row() {
            self.list.scroll_to_reveal_item(ix);
        }
    }

    pub fn scroll_to_caret(&self) {
        if let Some(ix) = self.caret_row() {
            self.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: Pixels::ZERO });
        }
    }

    pub fn apply_apart(&mut self, edit: Edit, cx: &mut Context<Self>) {
        self.history.end_typing();
        self.apply(edit, true, cx);
        self.history.end_typing();
    }

    pub fn apply(&mut self, edit: Edit, record: bool, cx: &mut Context<Self>) {
        if edit.range.end > self.text.len() || !self.text.is_char_boundary(edit.range.start) || !self.text.is_char_boundary(edit.range.end) {
            return;
        }
        if record {
            self.history.record(&self.text, &edit, &self.selection);
        }
        let old: Vec<Key> = self
            .keys()
            .into_iter()
            .map(|k| match k {
                Key::Block(r, tag, fold) => Key::Block(shift_range(&r, &edit.range, edit.text.len()), tag, fold),
                Key::Gap(at) => Key::Gap(at),
            })
            .collect();
        for paste in &mut self.pastes {
            paste.target = follow(&paste.target, &edit.range, edit.text.len());
        }
        let before = ordered(&self.selection);
        self.text = edit.apply(&self.text);
        shift(&mut self.blocks, &edit.range, edit.text.len());
        self.folds.shift(&edit.range, edit.text.len());
        self.selection = edit.selection.clone();
        self.folds.open_around(self.selection.end, &self.blocks);
        self.marked = None;
        self.goal_x = None;
        let changed = edit.range.start..edit.range.start + edit.text.len();
        self.sync_rows(old, &[changed, shift_range(&before, &edit.range, edit.text.len()), ordered(&self.selection)]);
        self.reparse(cx);
        self.reveal();
        cx.emit(LiveEdited);
        cx.notify();
    }

    fn edit(&mut self, edit: Option<Edit>, cx: &mut Context<Self>) {
        if let Some(edit) = edit {
            self.apply(edit, true, cx);
        }
    }

    fn reparse(&mut self, cx: &mut Context<Self>) {
        self.version += 1;
        let version = self.version;
        let text = self.text.clone();
        self.parsing = Some(cx.spawn(async move |this, cx| {
            let blocks = cx.background_executor().spawn(async move { parse_with_tags(&text) }).await;
            let _ = this.update(cx, |this, cx| {
                if this.version == version {
                    this.parsing = None;
                    this.take_parse(blocks, cx);
                }
            });
        }));
    }

    fn take_parse(&mut self, blocks: Vec<Block>, cx: &mut Context<Self>) {
        let old = self.keys();
        self.blocks = blocks;
        self.gaps = row_gaps(&self.blocks);
        self.folds.update(&self.text, &self.blocks);
        self.folds.open_around(self.selection.end, &self.blocks);
        let library = self.library.clone();
        let id = self.id.clone();
        self.unresolved = unresolved_names(&self.blocks, |names| library.borrow().store.resolve_wiki_links(&id, names));
        self.sync_rows(old, &[ordered(&self.selection)]);
        cx.notify();
    }

    pub fn set_selection(&mut self, selection: Range<usize>, cx: &mut Context<Self>) {
        let len = self.text.len();
        let clamp = |at: usize| {
            let mut at = at.min(len);
            while !self.text.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        self.select(clamp(selection.start)..clamp(selection.end), cx);
    }

    fn in_gap(&self, at: usize) -> bool {
        !self.blocks.iter().any(|b| b.range.start <= at && at <= b.range.end)
    }

    fn is_marker_start(&self, at: usize) -> bool {
        let mut found = false;
        for b in &self.blocks {
            b.walk(&mut |b| {
                if matches!(b.kind, BlockKind::ListItem { .. }) && b.marks.first().is_some_and(|m| m.start == at && !m.is_empty()) {
                    found = true;
                }
            });
        }
        found
    }

    fn invisible(&self, at: usize) -> bool {
        at != 0 && at != self.text.len() && (self.in_gap(at) || self.is_marker_start(at))
    }

    fn step(&self, from: usize, forward: bool) -> usize {
        let mut at = from;
        for _ in 0..MOVE_LIMIT {
            let next = if forward { live_edit::next_boundary(&self.text, at) } else { live_edit::prev_boundary(&self.text, at) };
            if next == at {
                return at;
            }
            at = next;
            if !self.invisible(at) {
                return at;
            }
        }
        at
    }

    fn move_horizontally(&mut self, forward: bool, extend: bool, cx: &mut Context<Self>) {
        let range = ordered(&self.selection);
        let head = if !extend && !range.is_empty() { if forward { range.end } else { range.start } } else { self.step(self.selection.end, forward) };
        let anchor = if extend { self.selection.start } else { head };
        self.goal_x = None;
        self.select(anchor..head, cx);
    }

    fn hit_for(&self, at: usize) -> Option<Hit> {
        let hits = self.hits.borrow();
        let holds = |h: &&Hit| h.map.claims(at);
        hits.iter().filter(holds).find(|h| at < h.source.end).or_else(|| hits.iter().find(holds)).cloned()
    }

    fn position_of(&self, at: usize) -> Option<(Point<Pixels>, Pixels, Bounds<Pixels>)> {
        let hit = self.hit_for(at)?;
        let caret = caret_box(&hit, at)?;
        Some((caret.origin, caret.size.height, hit.layout.bounds()))
    }

    pub fn point_for(&self, at: usize) -> Option<Point<Pixels>> {
        self.position_of(at).map(|(p, line, _)| point(p.x, p.y + line / 2.0))
    }

    pub fn index_at(&self, p: Point<Pixels>) -> Option<usize> {
        let hits = self.hits.borrow();
        let distance = |b: &Bounds<Pixels>| {
            let dy = if p.y < b.top() {
                b.top() - p.y
            } else if p.y > b.bottom() {
                p.y - b.bottom()
            } else {
                Pixels::ZERO
            };
            let dx = if p.x < b.left() {
                b.left() - p.x
            } else if p.x > b.right() {
                p.x - b.right()
            } else {
                Pixels::ZERO
            };
            (dy, dx)
        };
        let hit = hits.iter().min_by(|a, b| distance(&a.layout.bounds()).partial_cmp(&distance(&b.layout.bounds())).unwrap_or(std::cmp::Ordering::Equal))?;
        let b = hit.layout.bounds();
        let inside = point(p.x.clamp(b.left(), b.right()), p.y.clamp(b.top(), (b.bottom() - EDGE_TOLERANCE).max(b.top())));
        let ix = match hit.layout.index_for_position(inside) {
            Ok(ix) | Err(ix) => ix,
        };
        Some(hit.map.to_source(ix.min(hit.map.display_len)))
    }

    fn move_vertically(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        let head = self.selection.end;
        let target = self.position_of(head).and_then(|(p, line, _)| {
            let x = self.goal_x.unwrap_or(p.x);
            let y = if down { p.y + line * 1.5 } else { p.y - line * 0.5 };
            let hits = self.hits.borrow();
            let below = |h: &&Hit| if down { h.layout.bounds().bottom() > y } else { h.layout.bounds().top() < y };
            let any = hits.iter().any(|h| below(&h));
            drop(hits);
            if !any {
                return Some((self.next_line(head, down), x));
            }
            self.index_at(point(x, y)).map(|at| (at, x))
        });
        let (at, x) = target.unwrap_or_else(|| (self.next_line(head, down), Pixels::ZERO));
        let anchor = if extend { self.selection.start } else { at };
        self.select(anchor..at, cx);
        self.goal_x = Some(x);
    }

    fn next_line(&self, head: usize, down: bool) -> usize {
        let mut line = line_around(&self.text, head);
        loop {
            line = if down {
                if line.end >= self.text.len() {
                    return self.text.len();
                }
                line_around(&self.text, line.end + 1)
            } else {
                if line.start == 0 {
                    return 0;
                }
                line_around(&self.text, line.start - 1)
            };
            if !self.text[line.clone()].trim().is_empty() {
                break;
            }
        }
        if self.invisible(line.start) { self.step(line.start, true) } else { line.start }
    }

    fn break_before(&self, at: usize) -> Option<Range<usize>> {
        let mut found = None;
        for leaf in live_edit::path_at(&self.blocks, at) {
            leaf.inlines.iter().for_each(|i| {
                i.walk(&mut |i| {
                    if i.kind == InlineKind::TagBreak && i.range.end == at {
                        found = Some(i.range.clone());
                    }
                });
            });
        }
        found
    }

    fn line_edge(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        let head = self.selection.end;
        let at = match self.position_of(head) {
            Some((p, line, bounds)) => {
                let x = if end { bounds.right() + OFF_LINE_REACH } else { bounds.left() - OFF_LINE_REACH };
                let at = self.index_at(point(x, p.y + line / 2.0)).unwrap_or(head);
                let drawn_below = end && self.position_of(at).is_some_and(|(next, ..)| next.y > p.y + line / 2.0);
                self.break_before(at).filter(|_| drawn_below).map_or(at, |tag| tag.start.max(head))
            }
            None => {
                let line = line_around(&self.text, head);
                if end { line.end } else { line.start }
            }
        };
        let anchor = if extend { self.selection.start } else { at };
        self.goal_x = None;
        self.select(anchor..at, cx);
    }

    pub fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.commit_open_edit(cx);
        let edit = live_edit::replace(&self.selection, text);
        self.apply(edit, true, cx);
    }

    pub fn enter(&mut self, cx: &mut Context<Self>) {
        self.commit_open_edit(cx);
        let edit = live_edit::enter(&self.text, &self.blocks, &self.selection);
        self.apply(edit, true, cx);
    }

    pub fn line_break(&mut self, cx: &mut Context<Self>) {
        self.commit_open_edit(cx);
        let edit = live_edit::line_break(&self.blocks, &self.selection);
        self.apply(edit, true, cx);
    }

    pub fn backspace(&mut self, cx: &mut Context<Self>) {
        self.commit_open_edit(cx);
        let edit = live_edit::backspace(&self.text, &self.blocks, &self.selection);
        self.edit(edit, cx);
    }

    pub fn delete(&mut self, cx: &mut Context<Self>) {
        self.commit_open_edit(cx);
        let edit = live_edit::delete_forward(&self.text, &self.selection);
        self.edit(edit, cx);
    }

    pub fn wrap(&mut self, before: &str, after: &str, cx: &mut Context<Self>) {
        self.commit_open_edit(cx);
        let edit = source_edit::wrap_selection(&self.text, &self.selection, before, after);
        self.apply(edit, true, cx);
    }

    fn tab(&mut self, lift: bool, cx: &mut Context<Self>) -> bool {
        self.commit_open_edit(cx);
        let path = live_edit::path_at(&self.blocks, ordered(&self.selection).start);
        if path.iter().any(|b| b.kind == BlockKind::Table) {
            return false;
        }
        if !lift && path.iter().any(|b| matches!(b.kind, BlockKind::CodeFence { .. } | BlockKind::IndentedCode { .. })) {
            self.type_text("\t", cx);
            return true;
        }
        let edit = if lift { live_edit::lift(&self.text, &self.blocks, &self.selection) } else { live_edit::nest(&self.text, &self.blocks, &self.selection) };
        self.edit(edit, cx);
        true
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if self.pastes.pop_back_if(|paste| paste.version == self.version).is_some() {
            return;
        }
        self.commit_open_edit(cx);
        self.undo_step(cx);
    }

    fn undo_step(&mut self, cx: &mut Context<Self>) {
        if let Some(edit) = self.history.undo() {
            self.apply(edit, false, cx);
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.commit_open_edit(cx);
        if let Some(edit) = self.history.redo() {
            self.apply(edit, false, cx);
        }
    }

    pub fn selected_text(&self) -> &str {
        self.text.get(ordered(&self.selection)).unwrap_or("")
    }

    fn copy(&self, cx: &mut Context<Self>) {
        let selected = self.selected_text();
        if !selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
        }
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        if ordered(&self.selection).is_empty() {
            return;
        }
        self.copy(cx);
        self.type_text("", cx);
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        if let Some(picture) = clipboard_picture(&item) {
            cx.emit(LiveRequest::Picture(picture));
        } else if let Some(text) = item.text() {
            self.commit_open_edit(cx);
            let html = if takes_only_text(&self.text, &self.current_blocks(), &self.selection) { Task::ready(None) } else { clipboard_html(cx) };
            self.queue_paste(text, html, cx);
        }
    }

    fn paste_only_text(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.commit_open_edit(cx);
            self.queue_paste(text, Task::ready(None), cx);
        }
    }

    fn queue_paste(&mut self, text: String, html: Task<Option<String>>, cx: &mut Context<Self>) {
        self.marked = None;
        self.last_paste += 1;
        self.pastes.push_back(Pasting { id: self.last_paste, version: self.version, target: ordered(&self.selection), text, html });
        if self.pasting.is_none() {
            self.pasting = Some(cx.spawn(async move |this, cx| {
                while let Ok(Some((id, html))) = this.update(cx, |this, _| this.next_paste()) {
                    let converted = match html.await {
                        Some(html) => cx.background_executor().spawn(async move { html_to_markdown(&html) }).await,
                        None => None,
                    };
                    let _ = this.update(cx, |this, cx| {
                        if this.pastes.front().is_some_and(|paste| paste.id == id) {
                            this.land_paste(converted, cx);
                        }
                    });
                }
            }));
        }
    }

    fn next_paste(&mut self) -> Option<(usize, Task<Option<String>>)> {
        let next = self.pastes.front_mut().map(|paste| (paste.id, std::mem::replace(&mut paste.html, Task::ready(None))));
        if next.is_none() {
            self.pasting = None;
        }
        next
    }

    fn land_paste(&mut self, converted: Option<Converted>, cx: &mut Context<Self>) {
        self.commit_open_edit(cx);
        let Some(Pasting { target, text, .. }) = self.pastes.pop_front() else { return };
        let placed = converted.filter(|converted| converted.says_more_than_text).and_then(|converted| {
            let blocks = self.current_blocks();
            if takes_only_text(&self.text, &blocks, &target) { None } else { place_markdown(&self.text, &blocks, &target, &converted.spaced_like(&text)) }
        });
        let mut edit = placed.unwrap_or_else(|| live_edit::replace(&target, &text));
        let end = edit.selection.end;
        let next: Vec<bool> = self.pastes.iter().map(|paste| paste.target == target).collect();
        edit.selection = selection_after(&self.selection, &target, &edit);
        let marked = self.marked.as_ref().map(|marked| follow(marked, &edit.range, edit.text.len()));
        self.history.record_alone(&self.text, &edit, &self.selection);
        self.apply(edit, false, cx);
        self.marked = marked;
        for (paste, _) in self.pastes.iter_mut().zip(next).filter(|(_, next)| *next) {
            paste.target = end..end;
        }
    }

    fn after_waiting_pastes(&self, range: &Range<usize>) -> Range<usize> {
        self.pastes
            .iter()
            .filter(|paste| paste.target.end <= range.start)
            .fold(range.clone(), |at, paste| at.start - paste.target.len() + paste.text.len()..at.end - paste.target.len() + paste.text.len())
    }

    pub fn settle_pastes(&mut self, cx: &mut Context<Self>) -> bool {
        self.pasting = None;
        let waiting = !self.pastes.is_empty();
        while !self.pastes.is_empty() {
            self.land_paste(None, cx);
        }
        waiting
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.select(0..self.text.len(), cx);
    }

    fn formula_inside_caret(&self) -> Option<usize> {
        let selection = ordered(&self.selection);
        if !selection.is_empty() {
            return None;
        }
        let at = selection.start;
        formula_at(&self.text, &self.current_blocks(), at).filter(|spot| spot.range.start < at && at < spot.range.end).map(|spot| spot.range.start)
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.link_dialog.as_ref().is_some_and(|d| d.read(cx).is_open()) || self.popover_open(cx) {
            return;
        }
        let mods = &event.keystroke.modifiers;
        let primary = mods.secondary(cx);
        let other = if primary { mods.control && mods.platform } else { mods.control || mods.platform };
        if other {
            return;
        }
        let plain = !primary && !mods.alt;
        if self.menu_key_down(event.keystroke.key.as_str(), plain, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        match (event.keystroke.key.as_str(), primary, mods.shift, mods.alt) {
            ("left", false, shift, false) => self.move_horizontally(false, shift, cx),
            ("right", false, shift, false) => self.move_horizontally(true, shift, cx),
            ("up", false, shift, false) => self.move_vertically(false, shift, cx),
            ("down", false, shift, false) => self.move_vertically(true, shift, cx),
            ("home", false, shift, false) => self.line_edge(false, shift, cx),
            ("end", false, shift, false) => self.line_edge(true, shift, cx),
            ("backspace", false, _, false) => self.backspace(cx),
            ("delete", false, _, false) => self.delete(cx),
            ("enter", false, false, false) => match self.formula_inside_caret() {
                Some(at) => {
                    self.edit_formula_at(at, window, cx);
                }
                None => self.enter(cx),
            },
            ("enter", false, false, true) => self.open_link_at_caret(cx),
            ("enter", false, true, false) => self.line_break(cx),
            ("tab", false, lift, false) => {
                if !self.tab(lift, cx) {
                    return;
                }
            }
            ("b", true, false, false) => self.wrap("**", "**", cx),
            ("k", true, false, false) => self.open_link_dialog(window, cx),
            ("i", true, false, false) => self.wrap("_", "_", cx),
            ("z", true, false, false) => self.undo(cx),
            ("z", true, true, false) | ("y", true, false, false) => self.redo(cx),
            ("a", true, false, false) => self.select_all(cx),
            ("c", true, false, false) => self.copy(cx),
            ("x", true, false, false) => self.cut(cx),
            ("v", true, false, false) => self.paste(cx),
            ("v", true, true, false) => self.paste_only_text(cx),
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let Some(at) = self.index_at(event.position) else { return };
        self.goal_x = None;
        if event.modifiers.secondary(cx)
            && let Some(target) = link_at(&self.blocks, at)
        {
            cx.emit(LiveRequest::Follow(target));
            return;
        }
        if event.click_count >= 2 {
            let word = live_edit::word_at(&self.text, at);
            self.select(word, cx);
            return;
        }
        let anchor = if event.modifiers.shift { self.selection.start } else { at };
        self.selecting = true;
        self.select(anchor..at, cx);
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if let Some(at) = self.index_at(event.position)
            && at != self.selection.end
        {
            let anchor = self.selection.start;
            self.select(anchor..at, cx);
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn frame(&self, focused: bool) -> Rc<LiveLook> {
        let editing = self.editing.as_ref().map(|e| e.current.start);
        let beyond = self.text.len() + 1;
        let selection = if editing.is_some() { beyond..beyond } else { self.selection.clone() };
        let shown = shown(&self.text, &self.blocks, &selection);
        let caret = (focused && editing.is_none()).then_some(self.selection.end);
        let look = LiveLook::new(shown, ordered(&self.selection), caret, self.hits.clone()).with_formulas(Rc::clone(&self.on_formula), Rc::clone(&self.formula_boxes), editing);
        Rc::new(look)
    }

    fn row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let live = match &self.frame {
            Some(frame) => frame.clone(),
            None => self.frame(self.focus.is_focused(window)),
        };
        if let (Some(pictures), Some(Row::Block(i))) = (&self.pictures, self.rows.get(ix))
            && let Some(block) = self.blocks.get(*i)
        {
            pictures.want_block(block, window, cx);
        }
        if let (Some(formulas), Some(Row::Block(i))) = (&self.formulas, self.rows.get(ix))
            && let Some(block) = self.blocks.get(*i)
        {
            formulas.want_block(block, window, cx);
        }
        let block = self.rows.get(ix).and_then(|row| match row {
            Row::Block(i) => self.blocks.get(*i),
            Row::Gap(_) => None,
        });
        let code = self.code.as_ref().zip(block).map(|(code, block)| CodeLook {
            blocks: code.update(cx, |code, cx| code.blocks_in(block, Some(&self.text), cx)),
            copy: Rc::clone(&self.on_copy),
            held: code.clone(),
        });
        let look = Look {
            theme: self.theme,
            note: &self.text,
            unresolved: &self.unresolved,
            live: Some(&live),
            pictures: self.pictures.as_deref(),
            on_task: Some(&self.on_task),
            follow: None,
            math: self.formulas.as_ref(),
            code: code.as_ref(),
        };
        match self.rows.get(ix) {
            Some(Row::Block(i)) => {
                if let Some(block) = self.blocks.get(*i) {
                    live.cover(&self.text, block);
                }
                folding_row(&self.blocks, &self.gaps, *i, &look, self.folds.at(*i, &self.blocks), &self.on_fold)
            }
            Some(Row::Gap(at)) => gap_row(*at, ix == 0, &look, &live),
            None => div().into_any_element(),
        }
    }

    fn frame_window(&self) -> Range<usize> {
        let sel = ordered(&self.selection);
        let marked = self.marked.clone().unwrap_or(sel.clone());
        let start = line_around(&self.text, sel.start.min(marked.start)).start;
        let end = line_around(&self.text, sel.end.max(marked.end)).end;
        start..end
    }

    fn to_utf16(&self, frame: &Range<usize>, at: usize) -> usize {
        self.text.get(frame.start..at.clamp(frame.start, frame.end)).map_or(0, |s| s.encode_utf16().count())
    }

    fn byte_at_utf16(&self, frame: &Range<usize>, units: usize) -> usize {
        let mut count = 0;
        for (i, c) in self.text[frame.clone()].char_indices() {
            if count >= units {
                return frame.start + i;
            }
            count += c.len_utf16();
        }
        frame.end
    }

    fn bytes_at_utf16(&self, frame: &Range<usize>, range: &Range<usize>) -> Range<usize> {
        self.byte_at_utf16(frame, range.start)..self.byte_at_utf16(frame, range.end)
    }
}

impl EntityInputHandler for LiveNote {
    fn text_for_range(&mut self, range: Range<usize>, adjusted: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let frame = self.frame_window();
        let bytes = self.bytes_at_utf16(&frame, &range);
        *adjusted = Some(self.to_utf16(&frame, bytes.start)..self.to_utf16(&frame, bytes.end));
        self.text.get(bytes).map(str::to_owned)
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let frame = self.frame_window();
        let sel = ordered(&self.selection);
        Some(UTF16Selection { range: self.to_utf16(&frame, sel.start)..self.to_utf16(&frame, sel.end), reversed: self.selection.end < self.selection.start })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let frame = self.frame_window();
        self.marked.as_ref().map(|m| self.to_utf16(&frame, m.start)..self.to_utf16(&frame, m.end))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.commit_open_edit(cx);
        let frame = self.frame_window();
        let target = range.map(|r| self.bytes_at_utf16(&frame, &r)).or_else(|| self.marked.clone()).unwrap_or_else(|| ordered(&self.selection));
        let edit = live_edit::replace(&target, text);
        self.apply(edit, true, cx);
    }

    fn replace_and_mark_text_in_range(&mut self, range: Option<Range<usize>>, new_text: &str, new_selected: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        self.commit_open_edit(cx);
        let frame = self.frame_window();
        let target = range.map(|r| self.bytes_at_utf16(&frame, &r)).or_else(|| self.marked.clone()).unwrap_or_else(|| ordered(&self.selection));
        let mut edit = live_edit::replace(&target, new_text);
        let inserted = target.start..target.start + new_text.len();
        if let Some(sel) = new_selected {
            let local = target.start..target.start + new_text.len();
            let from = |units: usize| {
                let mut count = 0;
                for (i, c) in new_text.char_indices() {
                    if count >= units {
                        return local.start + i;
                    }
                    count += c.len_utf16();
                }
                local.end
            };
            edit.selection = from(sel.start)..from(sel.end);
        }
        self.apply(edit, true, cx);
        self.marked = (!new_text.is_empty()).then_some(inserted);
    }

    fn bounds_for_range(&mut self, range: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let frame = self.frame_window();
        let at = self.byte_at_utf16(&frame, range.start);
        if range.is_empty() || self.text[at..].starts_with('\n') {
            return caret_box(&self.hit_for(at)?, at);
        }
        letter_box(&self.hits.borrow(), at)
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let frame = self.frame_window();
        let at = self.index_at(p)?;
        frame.contains(&at).then(|| self.to_utf16(&frame, at))
    }
}

impl Render for LiveNote {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        self.update_menu(focused);
        let menu = self.menu_element(cx);
        let popover = self.popover_element(cx);
        self.formula_boxes.borrow_mut().clear();
        self.hits.borrow_mut().clear();
        if let Some(code) = &self.code {
            code.update(cx, |code, _| code.begin_frame());
        }
        self.frame = Some(self.frame(focused));
        let t = self.theme;
        let entity = cx.entity();
        let focus = self.focus.clone();
        div()
            .debug_selector(|| "rendered-view".into())
            .id("live-note")
            .track_focus(&self.focus)
            .key_context("LiveNote")
            .size_full()
            .font_family(FONT_SANS)
            .text_size(EDITOR_FONT)
            .line_height(relative(BODY_LINE_HEIGHT))
            .text_color(t.fg)
            .cursor_text()
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .child(list(self.list.clone(), cx.processor(|this, ix: usize, window, cx| this.row(ix, window, cx))).size_full())
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .children(menu)
            .children(self.link_dialog.clone())
            .children(popover)
    }
}
