const INK: [u8; 3] = [0x12, 0x1a, 0x2a];
const TANGERINE: [u8; 3] = [0x3e, 0x7b, 0xf4];
const CREAM: [u8; 3] = [0xe4, 0xf1, 0xfb];

fn js_round(value: f64) -> i64 {
    (value + 0.5).floor() as i64
}

pub fn draw_icon_bitmap(size: usize) -> Vec<u8> {
    let mut buf = vec![0; size * size * 4];
    let Ok(side) = i64::try_from(size) else { return buf };
    let edge = f64::from(u32::try_from(side).unwrap_or(u32::MAX));
    let border = js_round(edge / 16.0).max(1);
    let radius = js_round(edge / 6.0);
    let line_h = js_round(edge / 16.0).max(1);
    let line_gap = js_round(edge / 5.0);
    let line_start = js_round(edge * 0.3);
    let pad_x = js_round(edge * 0.25);
    let lines = [line_start, line_start + line_gap, line_start + 2 * line_gap];
    let short_line = js_round(edge * 0.3);
    let inside_rounded = |x: i64, y: i64, inset: i64| {
        let (lo, hi, r) = (inset, side - 1 - inset, (radius - inset).max(0));
        if x < lo || x > hi || y < lo || y > hi {
            return false;
        }
        let cx = if x < lo + r {
            lo + r
        } else if x > hi - r {
            hi - r
        } else {
            x
        };
        let cy = if y < lo + r {
            lo + r
        } else if y > hi - r {
            hi - r
        } else {
            y
        };
        (x - cx).pow(2) + (y - cy).pow(2) <= r * r + r
    };
    for (o, pixel) in buf.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (Ok(x), Ok(y)) = (i64::try_from(o % size), i64::try_from(o / size)) else { continue };
        let color = if inside_rounded(x, y, border) {
            let on_line = lines.iter().any(|&ly| {
                let width = if ly == lines[2] { short_line } else { side - pad_x * 2 };
                y >= ly && y < ly + line_h && x >= pad_x && x < pad_x + width
            });
            Some(if on_line { CREAM } else { TANGERINE })
        } else if inside_rounded(x, y, 0) {
            Some(INK)
        } else {
            None
        };
        if let Some([b, g, r]) = color {
            *pixel = [b, g, r, 255];
        }
    }
    buf
}

pub fn bgra_to_rgba(mut bitmap: Vec<u8>) -> Vec<u8> {
    for pixel in bitmap.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    bitmap
}
