use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};

use gpui_kit::{App, AppContext as _, ClipboardEntry, ClipboardItem, ImageFormat, RenderImage, Window};
use image::{Frame, RgbaImage};
use notes_core::attachments::{PictureSource, attachment_name, find_attachment};
use notes_core::disk::RealDisk;
use notes_core::files::image_mime;
use notes_core::markdown::{Block, Inline, InlineKind, parse};
use notes_core::model::Note;
use notes_core::pictures::{ImageSrc, VaultPictures, broken_picture_title, data_uri_bytes, embed_of, missing_picture_title, resolve_image_src};

use crate::library::OpenLibrary;

pub fn clipboard_picture(item: &ClipboardItem) -> Option<PictureSource> {
    if item.text().is_some_and(|text| !text.is_empty()) {
        return None;
    }
    item.entries().iter().find_map(|entry| match entry {
        ClipboardEntry::Image(image) => {
            let png = if image.format == ImageFormat::Bmp { png_from_bmp(&image.bytes) } else { None };
            let (bytes, format) = png.map_or_else(|| (image.bytes.clone(), image.format), |png| (png, ImageFormat::Png));
            let ext = format.extension();
            image_mime(ext).map(|_| PictureSource::Pasted { bytes, ext: ext.to_owned() })
        }
        _ => None,
    })
}

fn png_from_bmp(bytes: &[u8]) -> Option<Vec<u8>> {
    let picture = image::load_from_memory_with_format(bytes, image::ImageFormat::Bmp).ok()?;
    let mut png = Vec::new();
    picture.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
    Some(png)
}

pub const PICTURE_MAX_PX: u32 = 1600;
pub const PIXEL_DENSITY: u32 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PictureContext {
    pub note_path: Option<String>,
    pub vault_root: Option<PathBuf>,
    pub attachments: Option<PathBuf>,
}

impl PictureContext {
    pub fn of(library: &OpenLibrary, note: &Note) -> Self {
        let vault_root = note.vault_id.as_deref().and_then(|id| library.store.get_vault(id)).map(|v| PathBuf::from(&v.path));
        Self { note_path: note.file_path.clone(), vault_root, attachments: Some(library.store.attachments().dir) }
    }
}

#[derive(Clone)]
pub enum Slot {
    Loading,
    Ready { image: Arc<RenderImage>, width: f32, height: f32 },
    Missing(String),
    Alt,
}

impl Slot {
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Request {
    Embed { name: String, width: Option<u32> },
    Src(String),
}

pub fn key_of(inline: &Inline) -> Option<String> {
    match &inline.kind {
        InlineKind::Image { src, .. } => Some(format!("src:{src}")),
        InlineKind::WikiLink { raw, embed: true } => embed_of(raw).map(|_| format!("embed:{raw}")),
        _ => None,
    }
}

fn request_of(inline: &Inline) -> Option<Request> {
    match &inline.kind {
        InlineKind::Image { src, .. } => Some(Request::Src(src.clone())),
        InlineKind::WikiLink { raw, embed: true } => embed_of(raw).map(|e| Request::Embed { name: e.name, width: e.width }),
        _ => None,
    }
}

pub struct Decoded {
    pub image: RgbaImage,
    pub width: u32,
    pub height: u32,
}

pub fn decode(bytes: &[u8], max_width: u32) -> Option<Decoded> {
    let picture = image::load_from_memory(bytes).ok()?;
    let (width, height) = (picture.width(), picture.height());
    if width == 0 || height == 0 {
        return None;
    }
    let picture = if width > max_width {
        let scaled = (u64::from(height) * u64::from(max_width) / u64::from(width)).max(1);
        picture.resize_exact(max_width, u32::try_from(scaled).unwrap_or(u32::MAX), image::imageops::FilterType::Triangle)
    } else {
        picture
    };
    Some(Decoded { image: picture.to_rgba8(), width, height })
}

pub fn decode_cover(bytes: &[u8], width: u32, height: u32) -> Option<RgbaImage> {
    let picture = image::load_from_memory(bytes).ok()?;
    let (w, h) = (picture.width(), picture.height());
    if w == 0 || h == 0 {
        return None;
    }
    let share = |of: u32, over: u32, under: u32| u32::try_from((u64::from(of) * u64::from(over) / u64::from(under)).max(1)).unwrap_or(u32::MAX);
    let kept_w = w.min(share(h, width, height));
    let kept_h = h.min(share(w, height, width));
    let picture = picture.crop_imm((w - kept_w) / 2, (h - kept_h) / 2, kept_w, kept_h);
    let picture = if kept_w > width || kept_h > height { picture.resize_exact(width, height, image::imageops::FilterType::Triangle) } else { picture };
    Some(picture.to_rgba8())
}

pub fn render_image(mut rgba: RgbaImage) -> Arc<RenderImage> {
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![Frame::new(rgba)]))
}

fn embedded_file(name: &str, context: &PictureContext, vault: &Mutex<VaultPictures>) -> Option<PathBuf> {
    let note = Path::new(context.note_path.as_deref()?);
    let found = vault.lock().map(|mut v| v.resolve(context.vault_root.as_deref(), note, &[name.to_owned()])).unwrap_or_default();
    let rel = found.into_iter().next()??;
    Some(note.parent().unwrap_or(Path::new("")).join(rel))
}

fn src_bytes(src: &str, context: &PictureContext) -> Option<Vec<u8>> {
    if let Some(dir) = context.attachments.as_deref().filter(|_| attachment_name(src).is_some()) {
        return std::fs::read(find_attachment(&RealDisk, dir, src).ok()?).ok();
    }
    match resolve_image_src(src, context.note_path.as_deref())? {
        ImageSrc::File(path) => std::fs::read(path).ok(),
        ImageSrc::Data(uri) => data_uri_bytes(&uri),
        ImageSrc::Web(_) | ImageSrc::Other(_) => None,
    }
}

fn ready(decoded: Decoded) -> Slot {
    let (width, height) = (decoded.width as f32, decoded.height as f32);
    Slot::Ready { image: render_image(decoded.image), width, height }
}

fn attached_picture(dir: &Path, name: &str, src: &str) -> Slot {
    match find_attachment(&RealDisk, dir, src) {
        Ok(file) => std::fs::read(file).ok().and_then(|bytes| decode(&bytes, PICTURE_MAX_PX)).map_or_else(|| Slot::Missing(broken_picture_title(name)), ready),
        Err(missing) => Slot::Missing(missing),
    }
}

pub fn first_picture_bytes(markdown: &str, context: &PictureContext, vault: &Mutex<VaultPictures>) -> Option<Vec<u8>> {
    let blocks = parse(markdown);
    let mut found = Vec::new();
    for block in &blocks {
        block.walk(&mut |b| collect(&b.inlines, &mut found));
        if !found.is_empty() {
            break;
        }
    }
    match found.first().copied().and_then(request_of)? {
        Request::Embed { name, .. } => std::fs::read(embedded_file(&name, context, vault)?).ok(),
        Request::Src(src) => src_bytes(&src, context),
    }
}

fn load(request: &Request, context: &PictureContext, vault: &Mutex<VaultPictures>) -> Slot {
    match request {
        Request::Embed { name, width } => {
            let Some(path) = embedded_file(name, context, vault) else { return Slot::Missing(missing_picture_title(name)) };
            let max = width.map_or(PICTURE_MAX_PX, |w| (w * PIXEL_DENSITY).min(PICTURE_MAX_PX));
            match std::fs::read(&path).ok().and_then(|bytes| decode(&bytes, max)) {
                Some(decoded) => {
                    let natural = (decoded.width as f32, decoded.height as f32);
                    let shown_w = width.map_or(natural.0, |w| w as f32);
                    let shown_h = shown_w * natural.1 / natural.0;
                    Slot::Ready { image: render_image(decoded.image), width: shown_w, height: shown_h }
                }
                None => Slot::Missing(broken_picture_title(name)),
            }
        }
        Request::Src(src) => {
            if let (Some(dir), Some(name)) = (&context.attachments, attachment_name(src)) {
                return attached_picture(dir, &name, src);
            }
            src_bytes(src, context).and_then(|b| decode(&b, PICTURE_MAX_PX)).map_or(Slot::Alt, ready)
        }
    }
}

pub struct Pictures {
    slots: RefCell<HashMap<String, Slot>>,
    context: RefCell<PictureContext>,
    vault: Arc<Mutex<VaultPictures>>,
    generation: Cell<u64>,
}

impl Default for Pictures {
    fn default() -> Self {
        Self {
            slots: RefCell::new(HashMap::new()),
            context: RefCell::new(PictureContext::default()),
            vault: Arc::new(Mutex::new(VaultPictures::default())),
            generation: Cell::new(0),
        }
    }
}

impl Pictures {
    pub fn slot(&self, inline: &Inline) -> Option<Slot> {
        key_of(inline).and_then(|key| self.slots.borrow().get(&key).cloned())
    }

    pub fn context(&self) -> PictureContext {
        self.context.borrow().clone()
    }

    pub fn reset(&self, context: PictureContext, window: Option<&mut Window>, cx: &mut App) {
        let old: Vec<Slot> = self.slots.borrow_mut().drain().map(|(_, slot)| slot).collect();
        let mut window = window;
        for slot in old {
            if let Slot::Ready { image, .. } = slot {
                cx.drop_image(image, window.as_deref_mut());
            }
        }
        *self.context.borrow_mut() = context;
        self.generation.set(self.generation.get() + 1);
    }

    pub fn loaded(&self) -> usize {
        self.slots.borrow().values().filter(|s| s.is_ready()).count()
    }

    pub fn want_block(self: &Rc<Self>, block: &Block, window: &mut Window, cx: &mut App) {
        let mut found = Vec::new();
        block.walk(&mut |b| collect(&b.inlines, &mut found));
        self.want(found, window, cx);
    }

    fn want(self: &Rc<Self>, found: Vec<&Inline>, window: &mut Window, cx: &mut App) {
        for inline in found {
            let (Some(key), Some(request)) = (key_of(inline), request_of(inline)) else { continue };
            if self.slots.borrow().contains_key(&key) {
                continue;
            }
            self.slots.borrow_mut().insert(key.clone(), Slot::Loading);
            let context = self.context();
            let vault = Arc::clone(&self.vault);
            let generation = self.generation.get();
            let this: Weak<Self> = Rc::downgrade(self);
            let handle = window.window_handle();
            cx.spawn(async move |cx| {
                let slot = cx.background_executor().spawn(async move { load(&request, &context, &vault) }).await;
                let Some(this) = this.upgrade() else { return };
                if this.generation.get() != generation {
                    return;
                }
                this.slots.borrow_mut().insert(key, slot);
                let _ = cx.update_window(handle, |_, window, _| window.refresh());
            })
            .detach();
        }
    }
}

fn collect<'a>(inlines: &'a [Inline], out: &mut Vec<&'a Inline>) {
    for inline in inlines {
        if key_of(inline).is_some() {
            out.push(inline);
        }
        collect(&inline.children, out);
    }
}
