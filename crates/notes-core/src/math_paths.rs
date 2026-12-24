#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Segment {
    Move { x: f64, y: f64 },
    Line { x: f64, y: f64 },
    Quad { cx: f64, cy: f64, x: f64, y: f64 },
    Cubic { c1x: f64, c1y: f64, c2x: f64, c2y: f64, x: f64, y: f64 },
    Close,
}

impl Segment {
    fn map(self, f: impl Fn(f64, f64) -> (f64, f64)) -> Self {
        match self {
            Self::Move { x, y } => {
                let (x, y) = f(x, y);
                Self::Move { x, y }
            }
            Self::Line { x, y } => {
                let (x, y) = f(x, y);
                Self::Line { x, y }
            }
            Self::Quad { cx, cy, x, y } => {
                let ((cx, cy), (x, y)) = (f(cx, cy), f(x, y));
                Self::Quad { cx, cy, x, y }
            }
            Self::Cubic { c1x, c1y, c2x, c2y, x, y } => {
                let ((c1x, c1y), (c2x, c2y), (x, y)) = (f(c1x, c1y), f(c2x, c2y), f(x, y));
                Self::Cubic { c1x, c1y, c2x, c2y, x, y }
            }
            Self::Close => Self::Close,
        }
    }
}

struct Numbers<'a> {
    rest: &'a str,
}

impl Numbers<'_> {
    fn skip(&mut self) {
        self.rest = self.rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
    }

    fn number(&mut self) -> Option<f64> {
        self.skip();
        let bytes = self.rest.as_bytes();
        let mut end = 0;
        if matches!(bytes.first(), Some(b'-' | b'+')) {
            end += 1;
        }
        let mut dot = false;
        let mut digits = 0;
        while let Some(&b) = bytes.get(end) {
            if b.is_ascii_digit() {
                digits += 1;
            } else if b == b'.' && !dot {
                dot = true;
            } else {
                break;
            }
            end += 1;
        }
        if digits == 0 {
            return None;
        }
        if matches!(bytes.get(end), Some(b'e' | b'E')) {
            let mut at = end + 1;
            if matches!(bytes.get(at), Some(b'-' | b'+')) {
                at += 1;
            }
            let start = at;
            while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
            if at > start {
                end = at;
            }
        }
        let value = self.rest.get(..end)?.parse::<f64>().ok().filter(|v| v.is_finite())?;
        self.rest = self.rest.get(end..)?;
        Some(value)
    }

    fn pair(&mut self) -> Option<(f64, f64)> {
        Some((self.number()?, self.number()?))
    }
}

pub fn parse(data: &str) -> Option<Vec<Segment>> {
    let mut out = Vec::new();
    let mut numbers = Numbers { rest: data };
    let (mut x, mut y) = (0.0, 0.0);
    let (mut sx, mut sy) = (0.0, 0.0);
    let mut last_cubic: Option<(f64, f64)> = None;
    let mut last_quad: Option<(f64, f64)> = None;
    let mut command: Option<char> = None;
    loop {
        numbers.skip();
        let Some(next) = numbers.rest.chars().next() else { break };
        let letter = if next.is_ascii_alphabetic() {
            numbers.rest = &numbers.rest[next.len_utf8()..];
            next
        } else {
            match command {
                Some('M') => 'L',
                Some('m') => 'l',
                Some(c) if c != 'Z' && c != 'z' => c,
                _ => return None,
            }
        };
        command = Some(letter);
        let relative = letter.is_ascii_lowercase();
        let at = |dx: f64, dy: f64, x: f64, y: f64| if relative { (x + dx, y + dy) } else { (dx, dy) };
        let mut cubic = None;
        let mut quad = None;
        match letter.to_ascii_uppercase() {
            'M' => {
                let (px, py) = numbers.pair()?;
                (x, y) = at(px, py, x, y);
                (sx, sy) = (x, y);
                out.push(Segment::Move { x, y });
            }
            'L' => {
                let (px, py) = numbers.pair()?;
                (x, y) = at(px, py, x, y);
                out.push(Segment::Line { x, y });
            }
            'H' => {
                let px = numbers.number()?;
                x = if relative { x + px } else { px };
                out.push(Segment::Line { x, y });
            }
            'V' => {
                let py = numbers.number()?;
                y = if relative { y + py } else { py };
                out.push(Segment::Line { x, y });
            }
            'C' => {
                let (a, b) = numbers.pair()?;
                let (c, d) = numbers.pair()?;
                let (e, f) = numbers.pair()?;
                let (c1x, c1y) = at(a, b, x, y);
                let (c2x, c2y) = at(c, d, x, y);
                (x, y) = at(e, f, x, y);
                out.push(Segment::Cubic { c1x, c1y, c2x, c2y, x, y });
                cubic = Some((c2x, c2y));
            }
            'S' => {
                let (c, d) = numbers.pair()?;
                let (e, f) = numbers.pair()?;
                let (c1x, c1y) = last_cubic.map_or((x, y), |(px, py)| (2.0 * x - px, 2.0 * y - py));
                let (c2x, c2y) = at(c, d, x, y);
                (x, y) = at(e, f, x, y);
                out.push(Segment::Cubic { c1x, c1y, c2x, c2y, x, y });
                cubic = Some((c2x, c2y));
            }
            'Q' => {
                let (a, b) = numbers.pair()?;
                let (e, f) = numbers.pair()?;
                let (cx, cy) = at(a, b, x, y);
                (x, y) = at(e, f, x, y);
                out.push(Segment::Quad { cx, cy, x, y });
                quad = Some((cx, cy));
            }
            'T' => {
                let (e, f) = numbers.pair()?;
                let (cx, cy) = last_quad.map_or((x, y), |(px, py)| (2.0 * x - px, 2.0 * y - py));
                (x, y) = at(e, f, x, y);
                out.push(Segment::Quad { cx, cy, x, y });
                quad = Some((cx, cy));
            }
            'Z' => {
                (x, y) = (sx, sy);
                out.push(Segment::Close);
            }
            _ => return None,
        }
        last_cubic = cubic;
        last_quad = quad;
    }
    Some(out)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub scale_x: f64,
    pub scale_y: f64,
    pub offset_x: f64,
    pub offset_y: f64,
}

fn view_box(text: Option<&str>) -> Option<[f64; 4]> {
    let mut numbers = Numbers { rest: text? };
    let found = [numbers.number()?, numbers.number()?, numbers.number()?, numbers.number()?];
    (found[2] > 0.0 && found[3] > 0.0).then_some(found)
}

pub fn fit(view: Option<&str>, aspect: Option<&str>, width: f64, height: f64, em_per_px: f64) -> Fit {
    let Some([min_x, min_y, view_w, view_h]) = view_box(view) else {
        return Fit { scale_x: em_per_px, scale_y: em_per_px, offset_x: 0.0, offset_y: 0.0 };
    };
    let (sx, sy) = (width / view_w, height / view_h);
    let mut words = aspect.unwrap_or("xMidYMid meet").split_whitespace();
    let align = words.next().unwrap_or("xMidYMid");
    let slice = words.next() == Some("slice");
    if align == "none" {
        return Fit { scale_x: sx, scale_y: sy, offset_x: -min_x * sx, offset_y: -min_y * sy };
    }
    let scale = if slice { sx.max(sy) } else { sx.min(sy) };
    let share = |axis: &str| match align.find(axis).and_then(|at| align.get(at + 1..at + 4)) {
        Some("Min") => 0.0,
        Some("Max") => 1.0,
        _ => 0.5,
    };
    let offset_x = (width - view_w * scale) * share("x") - min_x * scale;
    let offset_y = (height - view_h * scale) * share("Y") - min_y * scale;
    Fit { scale_x: scale, scale_y: scale, offset_x, offset_y }
}

pub fn outline(data: &str, view: Option<&str>, aspect: Option<&str>, width: f64, height: f64, em_per_px: f64) -> Vec<Segment> {
    let fit = fit(view, aspect, width, height, em_per_px);
    parse(data).unwrap_or_default().into_iter().map(|s| s.map(|x, y| (x * fit.scale_x + fit.offset_x, y * fit.scale_y + fit.offset_y))).collect()
}
