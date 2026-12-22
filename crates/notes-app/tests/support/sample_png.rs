use std::path::Path;

pub fn sample_png(width: u32, height: u32) -> Vec<u8> {
    let mut picture = image::RgbaImage::new(width, height);
    for (x, y, pixel) in picture.enumerate_pixels_mut() {
        let red = 240.0 - (f64::from(x) / f64::from(width) * 120.0).round();
        let green = 120.0 + (f64::from(y) / f64::from(height) * 80.0).round();
        let alpha = if f64::from(y) < f64::from(height) / 6.0 { 0 } else { 255 };
        *pixel = image::Rgba([red as u8, green as u8, 62, alpha]);
    }
    let mut bytes = Vec::new();
    picture.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("the picture encodes");
    bytes
}

pub fn write_sample_png(path: &Path, width: u32, height: u32) {
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
    std::fs::write(path, sample_png(width, height)).expect("the picture is written");
}
