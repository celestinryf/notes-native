use std::time::Duration;

use notes_core::model::Settings;
use notes_core::panes::Pane;

use crate::band::Os;
use crate::note_list::key_text;

pub const NARROW_W: f32 = 1000.0;
pub const PEEK_EDGE_PX: f32 = 24.0;
pub const EDITOR_MIN: i32 = 320;
pub const PEEK_DELAY: Duration = Duration::from_millis(90);
pub const LEAVE_DELAY: Duration = Duration::from_millis(350);
pub const BUSY_RETRY: Duration = Duration::from_millis(500);

pub const TOGGLE_SIDEBAR_LABEL: &str = "Hide or show the sidebar";
pub const TOGGLE_LIST_LABEL: &str = "Show or hide the note list";
pub const TOGGLE_LIST_TITLE: &str = "Show or hide the note list (Ctrl+Shift+\\)";
pub const HIDE_LIST_LABEL: &str = "Hide note list";
pub const HIDE_LIST_TITLE: &str = "Hide the note list (Ctrl+Shift+\\)";
pub const RESIZER_TITLE: &str = "Drag to resize. Double-click to reset.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarLayout {
    Docked,
    Float,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peek {
    Hover,
    Sticky,
}

pub fn is_narrow(viewport: f32) -> bool {
    viewport < NARROW_W
}

pub fn near_edge(x: f32) -> bool {
    x < PEEK_EDGE_PX
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Widths {
    pub sidebar: i32,
    pub list: i32,
}

impl Widths {
    pub fn of(self, pane: Pane) -> i32 {
        match pane {
            Pane::Sidebar => self.sidebar,
            Pane::List => self.list,
        }
    }

    fn with(self, pane: Pane, width: i32) -> Self {
        match pane {
            Pane::Sidebar => Self { sidebar: width, ..self },
            Pane::List => Self { list: width, ..self },
        }
    }
}

pub fn pane_budget(viewport: f32) -> i32 {
    (viewport.floor() as i32 - EDITOR_MIN).max(0)
}

pub fn fit(sidebar: f64, list: f64, viewport: f32, sidebar_hidden: bool) -> Widths {
    let mut sidebar = Pane::Sidebar.clamp(sidebar);
    let mut list = Pane::List.clamp(list);
    let shown = if sidebar_hidden { 0 } else { sidebar };
    let over = shown + list - pane_budget(viewport);
    if over > 0 {
        let list_give = over.min(list - Pane::List.limits().min);
        list -= list_give;
        let rest = over - list_give;
        if rest > 0 && shown != 0 {
            sidebar = Pane::Sidebar.limits().min.max(sidebar - rest);
        }
    }
    Widths { sidebar, list }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Panes {
    sidebar_collapsed: bool,
    list_collapsed: bool,
    widths: Widths,
    peek: Option<Peek>,
}

impl Panes {
    pub fn new(settings: &Settings) -> Self {
        Self {
            sidebar_collapsed: settings.sidebar_collapsed,
            list_collapsed: settings.list_collapsed,
            widths: Widths { sidebar: Pane::Sidebar.clamp(settings.sidebar_width as f64), list: Pane::List.clamp(settings.list_width as f64) },
            peek: None,
        }
    }

    pub fn sidebar_collapsed(&self) -> bool {
        self.sidebar_collapsed
    }

    pub fn list_collapsed(&self) -> bool {
        self.list_collapsed
    }

    pub fn layout(&self, viewport: f32) -> SidebarLayout {
        if self.sidebar_collapsed || is_narrow(viewport) { SidebarLayout::Float } else { SidebarLayout::Docked }
    }

    pub fn peek(&self) -> Option<Peek> {
        self.peek
    }

    pub fn settle(&mut self, viewport: f32) {
        if self.layout(viewport) != SidebarLayout::Float {
            self.peek = None;
        }
    }

    pub fn peek_sidebar(&mut self, how: Peek, viewport: f32) -> bool {
        if self.layout(viewport) != SidebarLayout::Float || (self.peek == Some(Peek::Sticky) && how == Peek::Hover) {
            return false;
        }
        self.peek = Some(how);
        true
    }

    pub fn unpeek(&mut self) -> bool {
        self.peek.take().is_some()
    }

    pub fn toggle_sidebar(&mut self, viewport: f32) {
        if is_narrow(viewport) {
            if !self.unpeek() {
                self.peek_sidebar(Peek::Sticky, viewport);
            }
            return;
        }
        self.sidebar_collapsed = !self.sidebar_collapsed;
        self.peek = None;
    }

    pub fn set_sidebar_collapsed(&mut self, collapsed: bool) {
        if self.sidebar_collapsed != collapsed {
            self.sidebar_collapsed = collapsed;
            self.peek = None;
        }
    }

    pub fn toggle_list(&mut self) {
        self.list_collapsed = !self.list_collapsed;
    }

    pub fn list_hidden(&self, note_open: bool) -> bool {
        self.list_collapsed && note_open
    }

    pub fn requested(&self) -> Widths {
        self.widths
    }

    pub fn set_widths(&mut self, widths: Widths) {
        self.widths = widths;
    }

    pub fn shown(&self, viewport: f32) -> Widths {
        fit(f64::from(self.widths.sidebar), f64::from(self.widths.list), viewport, self.layout(viewport) == SidebarLayout::Float)
    }

    pub fn reset(&mut self, pane: Pane) {
        self.widths = self.widths.with(pane, pane.limits().default);
    }

    pub fn sidebar_toggle_title(&self, viewport: f32, os: Os) -> String {
        let text = match self.layout(viewport) {
            SidebarLayout::Docked => "Hide the sidebar (Ctrl+\\). Point at the window\u{2019}s left edge to bring it back.",
            SidebarLayout::Float if is_narrow(viewport) => "Hide the sidebar (Ctrl+\\)",
            SidebarLayout::Float => "Keep the sidebar open (Ctrl+\\)",
        };
        key_text(text, os)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Resize {
    pane: Pane,
    start: Widths,
    start_x: f32,
}

impl Resize {
    pub fn new(pane: Pane, start: Widths, start_x: f32) -> Self {
        Self { pane, start, start_x }
    }

    pub fn pane(&self) -> Pane {
        self.pane
    }

    pub fn moved(&mut self, x: f32, viewport: f32, sidebar_hidden: bool) -> Widths {
        let mine = f64::from(self.start.of(self.pane)) + f64::from(x - self.start_x);
        let fitted = match self.pane {
            Pane::Sidebar => fit(mine, f64::from(self.start.list), viewport, sidebar_hidden),
            Pane::List => fit(f64::from(self.start.sidebar), mine, viewport, sidebar_hidden),
        };
        let other = match self.pane {
            Pane::Sidebar => Pane::List,
            Pane::List => Pane::Sidebar,
        };
        if fitted.of(other) != self.start.of(other) {
            self.start = self.start.with(other, fitted.of(other));
        }
        fitted
    }
}
