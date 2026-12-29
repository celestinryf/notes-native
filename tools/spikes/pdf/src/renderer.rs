use serde::Serialize;

pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[derive(Debug, Serialize)]
pub struct Letter {
    pub text: String,
    pub left: f32,
    pub bottom: f32,
    pub right: f32,
    pub top: f32,
}

#[derive(Debug, Serialize)]
pub struct Mark {
    pub kind: String,
    pub rect: [f32; 4],
    pub text: Option<String>,
    pub target: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Field {
    pub kind: String,
    pub name: Option<String>,
    pub value: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct PageContent {
    pub letters: Vec<Letter>,
    pub links: Vec<Mark>,
    pub comments: Vec<Mark>,
    pub fields: Vec<Field>,
}

pub trait Document {
    fn page_count(&self) -> usize;
    fn page_size(&self, page: usize) -> Result<(f32, f32), String>;
    fn draw(&self, page: usize, scale: f32) -> Result<Picture, String>;
    fn read(&self, page: usize) -> Result<PageContent, String>;
}

const LONGEST_SIDE: f32 = 65_535.0;
const MOST_PIXELS: f32 = 1_000_000_000.0;

pub fn pixels_of(size: (f32, f32), scale: f32) -> Result<(f32, f32), String> {
    let (width, height) = (size.0 * scale, size.1 * scale);
    if width > LONGEST_SIDE || height > LONGEST_SIDE || width * height > MOST_PIXELS {
        return Err(format!("this program does not draw a page of {width} x {height} pixels"));
    }
    Ok((width, height))
}

pub type Visit<'v> = dyn FnMut(&dyn Document) -> Result<(), String> + 'v;

pub trait Renderer {
    fn open(&self, bytes: Vec<u8>, password: Option<&str>, visit: &mut Visit<'_>) -> Result<(), String>;
}

pub fn renderer(name: &str) -> Result<Box<dyn Renderer>, String> {
    match name {
        #[cfg(feature = "hayro")]
        "hayro" => Ok(Box::new(crate::with_hayro::Hayro::new())),
        #[cfg(feature = "pdfium")]
        "pdfium" => Ok(Box::new(crate::with_pdfium::PdfiumLibrary::load()?)),
        other => Err(format!("no renderer named {other} in this build")),
    }
}
