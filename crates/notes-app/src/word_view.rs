use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Entity, EventEmitter, ListState, Render, Task, Window, div};
use notes_core::disk::{Disk, Stamp};
use notes_core::office_text::{WordPicture, read_word_file};
use notes_core::store::StoreError;

use crate::code_blocks::CodeBlocks;
use crate::document_texts::{stays_unreadable, why_unread};
use crate::file_row::file_banner;
use crate::pictures::{PictureContext, Pictures};
use crate::rendered::{FollowFn, RenderedNote, rendered_list, rendered_view};
use crate::theme::Theme;

pub const WITHOUT_LAYOUT: &str = "Shown without its page layout.";
pub const LOOK_EVERY: Duration = Duration::from_secs(2);
pub const LOOKS_BEFORE_GONE: u32 = 3;

pub fn broken_text(reason: &str) -> String {
    format!("Could not show this Word document. {reason}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenFile;

#[derive(Clone)]
pub enum WordState {
    Reading,
    Shown(Rc<RenderedNote>),
    Broken { reason: String, gone: bool },
}

struct Page {
    note: RenderedNote,
    pictures: Vec<WordPicture>,
}

enum Look {
    Same,
    Moving,
    Read(Stamp, Box<Page>),
    Failed(Option<Stamp>, StoreError),
}

fn page_of(disk: &dyn Disk, file: &Path) -> Result<Page, StoreError> {
    let word = read_word_file(disk, file)?;
    Ok(Page { note: RenderedNote::new(word.markdown, |_| Vec::new()), pictures: word.pictures })
}

fn look(disk: &dyn Disk, file: &Path, seen: Option<Stamp>) -> Look {
    let stamp = disk.stamp(file);
    if stamp.is_some() && stamp == seen {
        return Look::Same;
    }
    let page = page_of(disk, file);
    match (stamp, page) {
        (before, _) if disk.stamp(file) != before => Look::Moving,
        (Some(stamp), Ok(page)) => Look::Read(stamp, Box::new(page)),
        (None, Ok(_)) => Look::Moving,
        (stamp, Err(error)) => Look::Failed(stamp, error),
    }
}

pub struct WordView {
    disk: Arc<dyn Disk>,
    file: PathBuf,
    opens: bool,
    theme: &'static Theme,
    state: WordState,
    list: ListState,
    pictures: Rc<Pictures>,
    code: Entity<CodeBlocks>,
    follow: FollowFn,
    seen: Option<Stamp>,
    missed: u32,
    looking: Option<Task<()>>,
    again: bool,
    _watch: Task<()>,
}

impl EventEmitter<OpenFile> for WordView {}

impl WordView {
    pub fn new(disk: Arc<dyn Disk>, file: PathBuf, opens: bool, theme: &'static Theme, code: Entity<CodeBlocks>, follow: FollowFn, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| this.pictures.reset(PictureContext::default(), None, cx)).detach();
        let watch = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK_EVERY).await;
                if this.update(cx, |this: &mut Self, cx| this.look_unless_looking(cx)).is_err() {
                    return;
                }
            }
        });
        let mut view = Self {
            disk,
            file,
            opens,
            theme,
            state: WordState::Reading,
            list: rendered_list(),
            pictures: Rc::new(Pictures::default()),
            code,
            follow,
            seen: None,
            missed: 0,
            looking: None,
            again: false,
            _watch: watch,
        };
        view.look(cx);
        view
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    pub fn state(&self) -> &WordState {
        &self.state
    }

    pub fn pictures(&self) -> &Rc<Pictures> {
        &self.pictures
    }

    pub fn list(&self) -> &ListState {
        &self.list
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    pub fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        self.list.scroll_to_end();
        cx.notify();
    }

    fn look_unless_looking(&mut self, cx: &mut Context<Self>) {
        if self.looking.is_none() {
            self.look(cx);
        }
    }

    pub fn look(&mut self, cx: &mut Context<Self>) {
        self.again = self.looking.is_some();
        if self.again {
            return;
        }
        let (disk, file, seen) = (Arc::clone(&self.disk), self.file.clone(), self.seen);
        self.looking = Some(cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { look(&*disk, &file, seen) }).await;
            let _ = this.update(cx, |this, cx| {
                this.looking = None;
                this.take(found, cx);
                if this.again {
                    this.look(cx);
                }
            });
        }));
    }

    fn take(&mut self, found: Look, cx: &mut Context<Self>) {
        match found {
            Look::Same => {
                self.missed = 0;
                return;
            }
            Look::Moving => return,
            Look::Read(stamp, page) => {
                self.missed = 0;
                self.seen = Some(stamp);
                self.show(*page, cx);
            }
            Look::Failed(stamp, error) => {
                let gone = error.code == "ENOENT";
                self.missed = if gone { self.missed.saturating_add(1) } else { 0 };
                let damaged = stays_unreadable(&error);
                let is_over = damaged || self.missed >= LOOKS_BEFORE_GONE;
                if !is_over && matches!(self.state, WordState::Shown(_)) {
                    return;
                }
                self.seen = stamp.filter(|_| damaged);
                let why = why_unread(&error);
                if matches!(&self.state, WordState::Broken { reason, .. } if reason == why) {
                    return;
                }
                self.pictures.reset(PictureContext::default(), None, cx);
                self.state = WordState::Broken { reason: why.to_owned(), gone };
            }
        }
        cx.notify();
    }

    fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        let in_file: HashMap<String, Arc<[u8]>> = page.pictures.into_iter().map(|picture| (picture.name, picture.bytes)).collect();
        self.pictures.reset(PictureContext { in_file: Arc::new(in_file), ..PictureContext::default() }, None, cx);
        let at = self.list.logical_scroll_top();
        self.list.reset(page.note.blocks.len());
        if at.item_ix < page.note.blocks.len() {
            self.list.scroll_to(at);
        }
        self.state = WordState::Shown(Rc::new(page.note));
    }

    fn banner(&self, text: String, opens: bool, cx: &mut Context<Self>) -> Div {
        file_banner(self.theme, text, opens.then(|| cx.listener(|_, _, _, cx| cx.emit(OpenFile))))
    }
}

impl Render for WordView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = div().debug_selector(|| "word-view".into()).size_full().flex().flex_col();
        match self.state.clone() {
            WordState::Reading => view,
            WordState::Broken { reason, gone } => view.child(self.banner(broken_text(&reason), self.opens && !gone, cx)),
            WordState::Shown(note) => {
                self.code.update(cx, |code, _| code.begin_frame());
                let text = rendered_view(note, self.list.clone(), self.theme, Some(Rc::clone(&self.pictures)), None, Some(Rc::clone(&self.follow)), self.code.clone());
                view.child(self.banner(WITHOUT_LAYOUT.to_owned(), self.opens, cx)).child(div().flex_1().min_h_0().w_full().child(text))
            }
        }
    }
}
