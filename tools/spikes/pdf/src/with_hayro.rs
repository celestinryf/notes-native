use std::sync::Arc;

use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::{BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, interpret_page};
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::object::{Array, Dict, Name, Rect as PdfRect, String as PdfString};
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::{Affine, BezPath, Point, Rect, Shape};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

use crate::renderer::{Document, Field, Letter, Mark, PageContent, Picture, Renderer, Visit, pixels_of};

pub struct Hayro {
    settings: InterpreterSettings,
}

impl Hayro {
    pub fn new() -> Self {
        let settings = InterpreterSettings { warning_sink: Arc::new(|warning| eprintln!("hayro: {warning:?}")), ..Default::default() };
        Self { settings }
    }
}

struct Opened<'a> {
    pages: &'a [Page<'a>],
    cache: RenderCache<'a>,
    settings: &'a InterpreterSettings,
}

impl Renderer for Hayro {
    fn open(&self, bytes: Vec<u8>, password: Option<&str>, visit: &mut Visit<'_>) -> Result<(), String> {
        let pdf = Pdf::new_with_password(bytes, password.unwrap_or("")).map_err(|error| format!("{error:?}"))?;
        visit(&Opened { pages: pdf.pages(), cache: RenderCache::new(), settings: &self.settings })
    }
}

impl<'a> Opened<'a> {
    fn page(&self, page: usize) -> Result<&'a Page<'a>, String> {
        self.pages.get(page).ok_or_else(|| format!("no page {page}"))
    }
}

impl Document for Opened<'_> {
    fn page_count(&self) -> usize {
        self.pages.len()
    }

    fn page_size(&self, page: usize) -> Result<(f32, f32), String> {
        Ok(self.page(page)?.render_dimensions())
    }

    fn draw(&self, page: usize, scale: f32) -> Result<Picture, String> {
        let page = self.page(page)?;
        pixels_of(page.render_dimensions(), scale)?;
        let look = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE };
        let pixmap = render(page, &self.cache, self.settings, &RenderSettings::default(), &look);
        let (width, height) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
        let mut bgra = pixmap.data_as_u8_slice().to_vec();
        for pixel in bgra.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Ok(Picture { width, height, bgra })
    }

    fn read(&self, page: usize) -> Result<PageContent, String> {
        let page = self.page(page)?;
        let mut content = marks(page);
        let mut device = LetterDevice::default();
        let (width, height) = page.render_dimensions();
        let area = Rect::new(-f64::from(width), -f64::from(height), f64::from(width) * 2.0, f64::from(height) * 2.0);
        let cache = InterpreterCache::new();
        let mut context = Context::new(Affine::IDENTITY, area, &cache, page.xref(), self.settings.clone());
        interpret_page(page, &mut context, &mut device);
        content.letters = device.letters;
        Ok(content)
    }
}

fn words(value: Option<PdfString<'_>>) -> Option<String> {
    let value = value?;
    let bytes = value.as_bytes();
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|pair| u16::from_be_bytes(*pair)).collect();
        return Some(String::from_utf16_lossy(&units));
    }
    Some(bytes.iter().map(|byte| char::from(*byte)).collect())
}

fn marks(page: &Page<'_>) -> PageContent {
    let mut content = PageContent::default();
    let Some(annotations) = page.raw().get::<Array<'_>>(b"Annots") else {
        return content;
    };
    for annotation in annotations.filter_iter::<Dict<'_>>() {
        let kind = annotation.get::<Name<'_>>(b"Subtype").map(|name| name.as_str().to_owned()).unwrap_or_default();
        if kind == "Widget" {
            let parent = annotation.get::<Dict<'_>>(b"Parent").unwrap_or_else(Dict::empty);
            let field_kind = annotation.get::<Name<'_>>(b"FT").or_else(|| parent.get::<Name<'_>>(b"FT"));
            let value = annotation
                .get::<PdfString<'_>>(b"V")
                .or_else(|| parent.get::<PdfString<'_>>(b"V"))
                .map_or_else(|| annotation.get::<Name<'_>>(b"AS").map(|name| name.as_str().to_owned()), |value| words(Some(value)));
            content.fields.push(Field {
                kind: field_kind.map(|name| name.as_str().to_owned()).unwrap_or_default(),
                name: words(annotation.get::<PdfString<'_>>(b"T").or_else(|| parent.get::<PdfString<'_>>(b"T"))),
                value,
            });
            continue;
        }
        let rect = annotation.get::<PdfRect>(b"Rect").map_or([0.0; 4], |rect| [rect.x0 as f32, rect.y0 as f32, rect.x1 as f32, rect.y1 as f32]);
        if kind == "Link" {
            let target = annotation
                .get::<Dict<'_>>(b"A")
                .and_then(|action| words(action.get::<PdfString<'_>>(b"URI")))
                .or_else(|| annotation.contains_key(b"Dest").then(|| "place in this file".to_owned()));
            content.links.push(Mark { kind, rect, text: None, target });
        } else {
            content.comments.push(Mark { kind, rect, text: words(annotation.get::<PdfString<'_>>(b"Contents")), target: None });
        }
    }
    content
}

#[derive(Default)]
struct LetterDevice {
    letters: Vec<Letter>,
}

impl<'a> Device<'a> for LetterDevice {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for positioned in run.glyphs() {
            let text = match positioned.as_unicode() {
                Some(BfString::Char(letter)) => letter.to_string(),
                Some(BfString::String(letters)) => letters,
                None => "\u{fffd}".to_owned(),
            };
            let place = props.transform * positioned.transform();
            let (advance, glyph_height) = match &**positioned {
                Glyph::Outline(glyph) => (glyph.advance_width().unwrap_or(0.0), glyph.outline().bounding_box()),
                Glyph::Type3(glyph) => (glyph.advance_width().unwrap_or(0.0), Rect::ZERO),
            };
            let area = place.transform_rect_bbox(Rect::from_points(Point::new(0.0, glyph_height.y0), Point::new(f64::from(advance), glyph_height.y1)));
            self.letters.push(Letter { text, left: area.x0 as f32, bottom: area.y0 as f32, right: area.x1 as f32, top: area.y1 as f32 });
        }
    }

    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
