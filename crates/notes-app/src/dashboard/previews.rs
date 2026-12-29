use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use gpui_kit::{App, AsyncApp, Context, RenderImage, SharedString, Task, WeakEntity, Window};
use notes_core::files::FileKind;
use notes_core::model::Note;
use notes_core::pictures::VaultPictures;
use notes_core::text::snippet;

use super::DashboardPage;
use crate::editor::{is_code_file, is_markdown_note};
use crate::pictures::{PictureContext, decode_cover, first_picture_bytes, render_image};

pub const THUMB_W: u32 = 600;
pub const THUMB_H: u32 = 450;
pub const PICTURES_KEPT: usize = 64;
pub const PREVIEW_CHARS: usize = 320;
pub const PREVIEW_LINES: usize = 14;
pub const PREVIEW_LINE_CHARS: usize = 120;
const PROSE_READ: usize = 32 * PREVIEW_CHARS;
const EMBEDDED: &str = "data:image/";
const EMBEDDED_BYTES: &str = ";base64,";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewText {
    Prose(SharedString),
    Lines(Vec<SharedString>),
    Code(Vec<SharedString>),
}

pub fn preview_text(note: &Note) -> PreviewText {
    if note.lock.is_some() {
        return PreviewText::Prose(SharedString::default());
    }
    if is_markdown_note(note) {
        return PreviewText::Prose(snippet(&note.title, &without_embedded(&note.body), PREVIEW_CHARS).into());
    }
    let lines = note.body.lines().take(PREVIEW_LINES).map(|line| line.chars().take(PREVIEW_LINE_CHARS).collect::<String>().into()).collect();
    if is_code_file(note) { PreviewText::Code(lines) } else { PreviewText::Lines(lines) }
}

fn without_embedded(body: &str) -> Cow<'_, str> {
    let mut kept = String::new();
    let mut rest = body;
    while let Some(at) = rest.find(EMBEDDED).filter(|_| kept.len() < PROSE_READ) {
        let (before, address) = rest.split_at(at);
        let end = address.find(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | '"')).unwrap_or(address.len());
        let (address, after) = address.split_at(end);
        kept.push_str(before);
        if !address.contains(EMBEDDED_BYTES) {
            kept.push_str(address);
        }
        rest = after;
    }
    if rest.len() == body.len() { Cow::Borrowed(body) } else { Cow::Owned(kept + rest) }
}

fn is_picture_file(note: &Note) -> bool {
    note.file_kind.as_deref().and_then(FileKind::from_name) == Some(FileKind::Image)
}

pub fn may_have_picture(note: &Note) -> bool {
    note.lock.is_none() && (is_picture_file(note) || (is_markdown_note(note) && note.body.contains("![")))
}

pub fn load_thumb(note: &Note, context: &PictureContext, vault: &Mutex<VaultPictures>) -> Option<Arc<RenderImage>> {
    let bytes = if is_picture_file(note) { std::fs::read(note.file_path.as_deref()?).ok() } else { first_picture_bytes(&note.body, context, vault) };
    decode_cover(&bytes?, THUMB_W, THUMB_H).map(render_image)
}

fn same_look(a: &Arc<Note>, b: &Arc<Note>) -> bool {
    Arc::ptr_eq(a, b)
        || (a.updated_at == b.updated_at
            && a.title == b.title
            && a.body == b.body
            && a.file_path == b.file_path
            && a.vault_id == b.vault_id
            && a.lock.is_some() == b.lock.is_some())
}

struct Entry {
    note: Arc<Note>,
    text: PreviewText,
    picture: Option<Arc<RenderImage>>,
    loading: Option<Task<()>>,
    missing: bool,
    seen: u64,
}

#[derive(Debug, Clone)]
pub struct Preview {
    pub text: PreviewText,
    pub picture: Option<Arc<RenderImage>>,
}

#[derive(Default)]
pub struct Previews {
    entries: HashMap<String, Entry>,
    vault: Arc<Mutex<VaultPictures>>,
    frame: u64,
}

impl Previews {
    pub fn pictures(&self) -> usize {
        self.entries.values().filter(|e| e.picture.is_some()).count()
    }

    pub fn loading(&self) -> usize {
        self.entries.values().filter(|e| e.loading.is_some()).count()
    }

    pub fn get(&mut self, note: &Arc<Note>, context: impl FnOnce() -> PictureContext, cx: &mut Context<DashboardPage>) -> Preview {
        let frame = self.frame;
        let entry = self.entries.entry(note.id.clone()).or_insert_with(|| Entry {
            note: Arc::clone(note),
            text: preview_text(note),
            picture: None,
            loading: None,
            missing: false,
            seen: frame,
        });
        if !same_look(&entry.note, note) {
            entry.text = preview_text(note);
            entry.loading = None;
            entry.missing = false;
            if let Some(old) = entry.picture.take() {
                cx.defer(move |cx| cx.drop_image(old, None));
            }
        }
        entry.note = Arc::clone(note);
        entry.seen = frame;
        if entry.picture.is_none() && entry.loading.is_none() && !entry.missing {
            if may_have_picture(note) {
                let (note, context, vault) = (Arc::clone(note), context(), Arc::clone(&self.vault));
                entry.loading = Some(cx.spawn(async move |this: WeakEntity<DashboardPage>, cx: &mut AsyncApp| {
                    let id = note.id.clone();
                    let thumb = cx.background_executor().spawn(async move { load_thumb(&note, &context, &vault) }).await;
                    let _ = this.update(cx, |page, cx| {
                        page.previews.loaded(&id, thumb);
                        cx.notify();
                    });
                }));
            } else {
                entry.missing = true;
            }
        }
        Preview { text: entry.text.clone(), picture: entry.picture.clone() }
    }

    fn loaded(&mut self, id: &str, thumb: Option<Arc<RenderImage>>) {
        if let Some(entry) = self.entries.get_mut(id) {
            entry.loading = None;
            entry.missing = thumb.is_none();
            entry.picture = thumb;
        }
    }

    pub fn retry_missing(&mut self) {
        for entry in self.entries.values_mut() {
            entry.missing = false;
        }
    }

    pub fn next_frame(&mut self, window: &mut Window, cx: &mut App) {
        let last = self.frame;
        self.frame += 1;
        self.entries.retain(|_, e| e.seen == last || e.loading.is_none());
        let Some(over) = self.pictures().checked_sub(PICTURES_KEPT) else { return };
        let mut away: Vec<(u64, String)> = self.entries.iter().filter(|(_, e)| e.picture.is_some() && e.seen < last).map(|(id, e)| (e.seen, id.clone())).collect();
        away.sort_unstable();
        for (_, id) in away.into_iter().take(over) {
            if let Some(image) = self.entries.remove(&id).and_then(|e| e.picture) {
                cx.drop_image(image, Some(&mut *window));
            }
        }
    }

    pub fn clear(&mut self, cx: &mut App) {
        for (_, entry) in self.entries.drain() {
            if let Some(image) = entry.picture {
                cx.defer(move |cx| cx.drop_image(image, None));
            }
        }
    }
}
