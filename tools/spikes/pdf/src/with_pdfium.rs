use std::path::PathBuf;

use pdfium_render::prelude::*;

use crate::renderer::{Document, Field, Letter, Mark, PageContent, Picture, Renderer, Visit, pixels_of};

pub struct PdfiumLibrary {
    pdfium: Pdfium,
}

fn told(error: PdfiumError) -> String {
    format!("{error:?}")
}

impl PdfiumLibrary {
    pub fn load() -> Result<Self, String> {
        let folder = std::env::var_os("PDFIUM_DIR").map(PathBuf::from).ok_or("set PDFIUM_DIR to the folder of the PDFium library")?;
        let bindings = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(&folder)).map_err(told)?;
        Ok(Self { pdfium: Pdfium::new(bindings) })
    }

    pub fn write(&self, bytes: Vec<u8>, with_drawing: bool) -> Result<Vec<u8>, String> {
        let mut document = self.pdfium.load_pdf_from_byte_vec(bytes, None).map_err(told)?;
        let font = document.fonts_mut().helvetica();
        let mut page = document.pages().first().map_err(told)?;
        let page_handle = self.pdfium.bindings().get_handle_from_page(&page);
        {
            let annotations = page.annotations_mut();
            let mut highlight = annotations.create_highlight_annotation().map_err(told)?;
            let area = PdfRect::new_from_values(726.0, 60.0, 740.0, 330.0);
            highlight.set_bounds(area).map_err(told)?;
            highlight.attachment_points_mut().create_attachment_point_at_end(PdfQuadPoints::new_from_values(60.0, 740.0, 330.0, 740.0, 60.0, 726.0, 330.0, 726.0)).map_err(told)?;
            highlight.set_stroke_color(PdfColor::new(255, 209, 51, 255)).map_err(told)?;
            highlight.set_contents("Written by the spike").map_err(told)?;
            if with_drawing {
                let library = self.pdfium.bindings();
                let place = i32::try_from(annotations.len()).map_err(|error| error.to_string())? - 1;
                let drawn = unsafe {
                    let annotation = library.FPDFPage_GetAnnot(page_handle, place);
                    let drawn = library.FPDFAnnot_SetAP_str(annotation, 0, "1 0.82 0.2 rg 60 726 270 14 re f");
                    library.FPDFPage_CloseAnnot(annotation);
                    drawn
                };
                library.to_result(drawn).map_err(told)?;
            }
            let mut note = annotations.create_text_annotation("A new comment").map_err(told)?;
            note.set_bounds(PdfRect::new_from_values(760.0, 500.0, 780.0, 520.0)).map_err(told)?;
        }
        page.objects_mut().create_text_object(PdfPoints::new(60.0), PdfPoints::new(44.0), "A new line of text", font, PdfPoints::new(16.0)).map_err(told)?;
        let picture = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(40, 40, image::Rgb([30, 120, 200])));
        page.objects_mut().create_image_object(PdfPoints::new(400.0), PdfPoints::new(44.0), &picture, Some(PdfPoints::new(60.0)), Some(PdfPoints::new(60.0))).map_err(told)?;
        page.set_rotation(PdfPageRenderRotation::Degrees90);
        drop(page);
        document.save_to_bytes().map_err(told)
    }

    pub fn fill(&self, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
        let document = self.pdfium.load_pdf_from_byte_vec(bytes, None).map_err(told)?;
        let page = document.pages().first().map_err(told)?;
        for mut annotation in page.annotations().iter() {
            if let Some(field) = annotation.as_form_field_mut() {
                if let Some(text) = field.as_text_field_mut() {
                    text.set_value("Grace Hopper").map_err(told)?;
                }
                if let Some(checkbox) = field.as_checkbox_field_mut() {
                    checkbox.set_checked(true).map_err(told)?;
                }
            }
        }
        drop(page);
        document.save_to_bytes().map_err(told)
    }

    pub fn fill_as_typed(&self, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
        let document = self.pdfium.load_pdf_from_byte_vec(bytes, None).map_err(told)?;
        let library = self.pdfium.bindings();
        let form = library.get_handle_from_form(document.form().ok_or("no form")?);
        let page = document.pages().first().map_err(told)?;
        let handle = library.get_handle_from_page(&page);
        unsafe { library.FORM_OnAfterLoadPage(handle, form) };
        for annotation in page.annotations().iter() {
            let Some(field) = annotation.as_form_field() else { continue };
            let area = annotation.bounds().map_err(told)?;
            let (x, y) = (f64::from(area.left().value + area.right().value) / 2.0, f64::from(area.bottom().value + area.top().value) / 2.0);
            let unchecked = field.as_checkbox_field().is_some_and(|checkbox| checkbox.is_checked().is_ok_and(|on| !on));
            if field.as_text_field().is_none() && !unchecked {
                continue;
            }
            unsafe {
                library.FORM_OnMouseMove(form, handle, 0, x, y);
                library.FORM_OnLButtonDown(form, handle, 0, x, y);
                library.FORM_OnLButtonUp(form, handle, 0, x, y);
                if field.as_text_field().is_some() {
                    library.FORM_SelectAllText(form, handle);
                    let typed = library.get_pdfium_utf16le_bytes_from_str("Grace Hopper");
                    library.FORM_ReplaceSelection(form, handle, typed.as_ptr().cast());
                }
                library.FORM_ForceToKillFocus(form);
            }
        }
        unsafe { library.FORM_OnBeforeClosePage(handle, form) };
        drop(page);
        document.save_to_bytes().map_err(told)
    }
}

struct Opened<'a> {
    document: PdfDocument<'a>,
}

impl Renderer for PdfiumLibrary {
    fn open(&self, bytes: Vec<u8>, password: Option<&str>, visit: &mut Visit<'_>) -> Result<(), String> {
        let document = self.pdfium.load_pdf_from_byte_vec(bytes, password).map_err(told)?;
        visit(&Opened { document })
    }
}

impl Opened<'_> {
    fn page(&self, page: usize) -> Result<PdfPage<'_>, String> {
        let page = i32::try_from(page).map_err(|error| error.to_string())?;
        self.document.pages().get(page).map_err(told)
    }
}

impl Document for Opened<'_> {
    fn page_count(&self) -> usize {
        usize::try_from(self.document.pages().len()).unwrap_or(0)
    }

    fn page_size(&self, page: usize) -> Result<(f32, f32), String> {
        let page = self.page(page)?;
        Ok((page.width().value, page.height().value))
    }

    fn draw(&self, page: usize, scale: f32) -> Result<Picture, String> {
        let page = self.page(page)?;
        let (width, height) = pixels_of((page.width().value, page.height().value), scale)?;
        let config = PdfRenderConfig::new()
            .set_fixed_size(width.max(1.0) as Pixels, height.max(1.0) as Pixels)
            .set_format(PdfBitmapFormat::BGRA)
            .set_reverse_byte_order(false)
            .set_clear_color(PdfColor::WHITE);
        let bitmap = page.render_with_config(&config).map_err(told)?;
        let (width, height) = (bitmap.width().unsigned_abs(), bitmap.height().unsigned_abs());
        Ok(Picture { width, height, bgra: bitmap.as_raw_bytes() })
    }

    fn read(&self, page: usize) -> Result<PageContent, String> {
        let page = self.page(page)?;
        let mut content = PageContent::default();
        let text = page.text().map_err(told)?;
        for letter in text.chars().iter() {
            let area = letter.loose_bounds().map_err(told)?;
            content.letters.push(Letter {
                text: letter.unicode_string().unwrap_or_else(|| "\u{fffd}".to_owned()),
                left: area.left().value,
                bottom: area.bottom().value,
                right: area.right().value,
                top: area.top().value,
            });
        }
        for link in page.links().iter() {
            let rect = link.rect().map(sides).unwrap_or_default();
            let target = match link.action() {
                Some(PdfAction::Uri(action)) => action.uri().ok(),
                _ => link.destination().and_then(|place| place.page_index().ok()).map(|page| format!("page {page} of this file")),
            };
            content.links.push(Mark { kind: "Link".to_owned(), rect, text: None, target });
        }
        for annotation in page.annotations().iter() {
            if let Some(field) = annotation.as_form_field() {
                content.fields.push(field_of(field));
            } else if annotation.annotation_type() != PdfPageAnnotationType::Link {
                let rect = annotation.bounds().map(sides).unwrap_or_default();
                content.comments.push(Mark { kind: format!("{:?}", annotation.annotation_type()), rect, text: annotation.contents(), target: None });
            }
        }
        Ok(content)
    }
}

fn sides(area: PdfRect) -> [f32; 4] {
    [area.left().value, area.bottom().value, area.right().value, area.top().value]
}

fn field_of(field: &PdfFormField<'_>) -> Field {
    let checked = |state: Result<bool, PdfiumError>| state.ok().map(|on| on.to_string());
    let value = if let Some(text) = field.as_text_field() {
        text.value()
    } else if let Some(checkbox) = field.as_checkbox_field() {
        checked(checkbox.is_checked())
    } else if let Some(radio) = field.as_radio_button_field() {
        checked(radio.is_checked())
    } else if let Some(combo) = field.as_combo_box_field() {
        combo.value()
    } else {
        field.as_list_box_field().and_then(PdfFormListBoxField::value)
    };
    Field { kind: format!("{:?}", field.field_type()), name: field.name(), value }
}
