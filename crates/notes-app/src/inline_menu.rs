use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{Bounds, Pixels, ScrollHandle, SharedString};
use notes_core::dates::Dates;
use notes_core::inline_menu::{BlockItem, NEW_NOTE_TITLE_MAX, PickerNote, Trigger, TriggerKind, items_for, new_note_query, picker_notes};
use notes_core::sorting::SortKey;
use notes_core::store::{ListOpts, Store};
use notes_core::text::truncate;

pub const INLINE_MENU_MIN_W: Pixels = crate::theme::MENU_MIN_W;
pub const INLINE_MENU_MAX_W: Pixels = crate::theme::MENU_MAX_W;
pub const INLINE_ROW_H: Pixels = crate::theme::ROW_H;
pub const INLINE_MENU_GAP: Pixels = crate::theme::S2;
pub const NEW_NOTE_ICON: &str = "icons/square-pen.svg";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Block(BlockItem),
    Note { id: String, title: String },
    Create(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub title: SharedString,
    pub icon: SharedString,
    pub keys: SharedString,
    pub choice: Choice,
}

pub type LastPlace = Rc<Cell<Option<Bounds<Pixels>>>>;

pub struct InlineMenu {
    pub trigger: Trigger,
    pub items: Vec<MenuItem>,
    pub active: usize,
    pub place: LastPlace,
    pub scroll: ScrollHandle,
}

impl InlineMenu {
    pub fn new(trigger: Trigger, items: Vec<MenuItem>) -> Self {
        Self { trigger, items, active: 0, place: LastPlace::default(), scroll: ScrollHandle::new() }
    }

    pub fn step(&mut self, forward: bool) {
        let n = self.items.len();
        if n == 0 {
            return;
        }
        self.active = if forward { (self.active + 1) % n } else { (self.active + n - 1) % n };
        self.scroll.scroll_to_item(self.active);
    }

    pub fn monospace_keys(&self) -> bool {
        self.trigger.kind == TriggerKind::Slash
    }
}

pub fn icon_path(name: &str) -> SharedString {
    format!("icons/{name}.svg").into()
}

pub fn slash_menu(trigger: &Trigger) -> Vec<MenuItem> {
    items_for(trigger)
        .into_iter()
        .map(|item| MenuItem { title: item.title.into(), icon: icon_path(item.icon), keys: item.keys.trim_end().to_owned().into(), choice: Choice::Block(item.item) })
        .collect()
}

pub fn picker_rows(store: &Store) -> Vec<PickerNote> {
    store
        .rows(&ListOpts { sort: Some(SortKey::Updated), ..ListOpts::default() }, None)
        .into_iter()
        .map(|row| PickerNote { id: row.outline.id, title: row.outline.title, updated_at: row.outline.updated_at, locked: row.outline.locked, trashed: row.trashed_at.is_some() })
        .collect()
}

pub fn picker_menu(query: &str, notes: &[PickerNote], current: &str, now: i64, dates: &Dates) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = picker_notes(notes, query, Some(current))
        .into_iter()
        .map(|n| MenuItem {
            title: n.title.clone().into(),
            icon: icon_path(if n.locked { "lock" } else { "notebook-text" }),
            keys: dates.relative_time(n.updated_at, now).into(),
            choice: Choice::Note { id: n.id.clone(), title: n.title.clone() },
        })
        .collect();
    if let Some(q) = new_note_query(query) {
        items.push(MenuItem {
            title: format!("New note \"{}\"", truncate(q, NEW_NOTE_TITLE_MAX)).into(),
            icon: NEW_NOTE_ICON.into(),
            keys: SharedString::default(),
            choice: Choice::Create(q.to_owned()),
        });
    }
    items
}
