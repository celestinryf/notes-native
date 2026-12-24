use notes_core::math_paths::{Fit, Segment, fit, outline, parse};
use serde_json::Value;

const EPS: f64 = 1e-9;

struct Seeded(u64);

impl Seeded {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn value(&mut self) -> f64 {
        (self.below(20_001) as f64 - 10_000.0) / 8.0
    }
}

fn close(a: &[Segment], b: &[Segment]) -> bool {
    let points = |s: &Segment| -> Vec<f64> {
        match *s {
            Segment::Move { x, y } => vec![0.0, x, y],
            Segment::Line { x, y } => vec![1.0, x, y],
            Segment::Quad { cx, cy, x, y } => vec![2.0, cx, cy, x, y],
            Segment::Cubic { c1x, c1y, c2x, c2y, x, y } => vec![3.0, c1x, c1y, c2x, c2y, x, y],
            Segment::Close => vec![4.0],
        }
    };
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| points(p).len() == points(q).len() && points(p).iter().zip(points(q)).all(|(u, v)| (u - v).abs() < 1e-6))
}

#[test]
fn absolute_commands_read_as_written() {
    let found = parse("M1 2L3 4H5V6C7 8 9 10 11 12Q13 14 15 16Z").expect("the path reads");
    assert_eq!(
        found,
        vec![
            Segment::Move { x: 1.0, y: 2.0 },
            Segment::Line { x: 3.0, y: 4.0 },
            Segment::Line { x: 5.0, y: 4.0 },
            Segment::Line { x: 5.0, y: 6.0 },
            Segment::Cubic { c1x: 7.0, c1y: 8.0, c2x: 9.0, c2y: 10.0, x: 11.0, y: 12.0 },
            Segment::Quad { cx: 13.0, cy: 14.0, x: 15.0, y: 16.0 },
            Segment::Close,
        ]
    );
}

#[test]
fn numbers_packed_the_way_katex_writes_them_read_apart() {
    let found = parse("M-.5.5l1e2-2.5E-1h-3c1,2,3,4,5,6").expect("the path reads");
    assert_eq!(
        found,
        vec![
            Segment::Move { x: -0.5, y: 0.5 },
            Segment::Line { x: 99.5, y: 0.25 },
            Segment::Line { x: 96.5, y: 0.25 },
            Segment::Cubic { c1x: 97.5, c1y: 2.25, c2x: 99.5, c2y: 4.25, x: 101.5, y: 6.25 },
        ]
    );
}

#[test]
fn pairs_after_a_move_are_lines_and_smooth_curves_mirror_the_last_control() {
    let found = parse("m10 10 5 0 0 5zC0 0 2 0 4 4S8 8 10 10T12 12").expect("the path reads");
    assert_eq!(found[1], Segment::Line { x: 15.0, y: 10.0 });
    assert_eq!(found[2], Segment::Line { x: 15.0, y: 15.0 });
    assert_eq!(found[3], Segment::Close);
    assert_eq!(found[5], Segment::Cubic { c1x: 6.0, c1y: 8.0, c2x: 8.0, c2y: 8.0, x: 10.0, y: 10.0 });
    assert_eq!(found[6], Segment::Quad { cx: 10.0, cy: 10.0, x: 12.0, y: 12.0 }, "a smooth quad after a cubic starts from the current point");
    let after_close = parse("M1 1L2 2ZL3 3").expect("the path reads");
    assert_eq!(after_close[3], Segment::Line { x: 3.0, y: 3.0 }, "a close returns the pen to the subpath's start");
}

#[test]
fn a_path_that_does_not_read_gives_nothing_to_draw() {
    for bad in ["M1", "X1 2", "1 2", "M1 2Z3 4", "M1 2L3", "M1 2 L. 3", "Mx y"] {
        assert_eq!(parse(bad), None, "{bad:?}");
        assert!(outline(bad, Some("0 0 10 10"), None, 1.0, 1.0, 0.1).is_empty(), "{bad:?}");
    }
    assert_eq!(parse(""), Some(Vec::new()));
}

fn absolute_and_relative(rng: &mut Seeded) -> (String, String) {
    let (mut abs, mut rel) = (String::new(), String::new());
    let (mut x, mut y) = (0.0f64, 0.0f64);
    let (mut sx, mut sy) = (0.0f64, 0.0f64);
    let mut moved = false;
    for _ in 0..(1 + rng.below(12)) {
        let kind = if moved { rng.below(8) } else { 0 };
        let (a, b, c, d, e, f) = (rng.value(), rng.value(), rng.value(), rng.value(), rng.value(), rng.value());
        match kind {
            0 => {
                abs += &format!("M{a} {b}");
                rel += &format!("m{} {}", a - x, b - y);
                (x, y, sx, sy, moved) = (a, b, a, b, true);
            }
            1 => {
                abs += &format!("L{a} {b}");
                rel += &format!("l{} {}", a - x, b - y);
                (x, y) = (a, b);
            }
            2 => {
                abs += &format!("H{a}");
                rel += &format!("h{}", a - x);
                x = a;
            }
            3 => {
                abs += &format!("V{b}");
                rel += &format!("v{}", b - y);
                y = b;
            }
            4 => {
                abs += &format!("C{a} {b} {c} {d} {e} {f}");
                rel += &format!("c{} {} {} {} {} {}", a - x, b - y, c - x, d - y, e - x, f - y);
                (x, y) = (e, f);
            }
            5 => {
                abs += &format!("S{c} {d} {e} {f}");
                rel += &format!("s{} {} {} {}", c - x, d - y, e - x, f - y);
                (x, y) = (e, f);
            }
            6 => {
                abs += &format!("Q{a} {b} {e} {f}");
                rel += &format!("q{} {} {} {}", a - x, b - y, e - x, f - y);
                (x, y) = (e, f);
            }
            _ => {
                abs += "Z";
                rel += "z";
                (x, y) = (sx, sy);
            }
        }
    }
    (abs, rel)
}

#[test]
fn seeded_relative_paths_read_the_same_as_their_absolute_twins() {
    let mut rng = Seeded(20_261_224);
    for _ in 0..500 {
        let (abs, rel) = absolute_and_relative(&mut rng);
        let a = parse(&abs).unwrap_or_else(|| panic!("{abs:?} reads"));
        let r = parse(&rel).unwrap_or_else(|| panic!("{rel:?} reads"));
        assert!(close(&a, &r), "{abs:?} against {rel:?}:\n{a:?}\n{r:?}");
    }
}

fn corners(fit: Fit, view: [f64; 4]) -> (f64, f64, f64, f64) {
    let [x, y, w, h] = view;
    (x * fit.scale_x + fit.offset_x, y * fit.scale_y + fit.offset_y, (x + w) * fit.scale_x + fit.offset_x, (y + h) * fit.scale_y + fit.offset_y)
}

#[test]
fn seeded_view_boxes_fit_their_box_as_the_aspect_asks() {
    let mut rng = Seeded(7);
    let aligns = ["xMinYMin", "xMidYMin", "xMaxYMin", "xMinYMid", "xMidYMid", "xMaxYMax", "xMinYMax"];
    for _ in 0..500 {
        let view = [rng.value(), rng.value(), 1.0 + rng.below(400_000) as f64, 1.0 + rng.below(4_000) as f64];
        let (w, h) = ((1 + rng.below(4_000)) as f64 / 100.0, (1 + rng.below(400)) as f64 / 100.0);
        let text = format!("{} {} {} {}", view[0], view[1], view[2], view[3]);
        let align = aligns[rng.below(aligns.len() as u64) as usize];
        let (x0, y0, x1, y1) = corners(fit(Some(&text), Some("none"), w, h, 0.1), view);
        assert!(x0.abs() < EPS && y0.abs() < EPS && (x1 - w).abs() < 1e-6 && (y1 - h).abs() < 1e-6, "none stretches {text} onto {w} x {h}");
        let meet = fit(Some(&text), Some(&format!("{align} meet")), w, h, 0.1);
        let (x0, y0, x1, y1) = corners(meet, view);
        assert!(x0 > -1e-6 && y0 > -1e-6 && x1 < w + 1e-6 && y1 < h + 1e-6, "{align} meet keeps {text} inside {w} x {h}");
        assert!((x1 - x0 - w).abs() < 1e-6 || (y1 - y0 - h).abs() < 1e-6, "{align} meet fills one side");
        let slice = fit(Some(&text), Some(&format!("{align} slice")), w, h, 0.1);
        let (x0, y0, x1, y1) = corners(slice, view);
        assert!(x0 < 1e-6 && y0 < 1e-6 && x1 > w - 1e-6 && y1 > h - 1e-6, "{align} slice covers {w} x {h} with {text}");
        assert!((meet.scale_x - meet.scale_y).abs() < EPS && (slice.scale_x - slice.scale_y).abs() < EPS, "both keep the aspect");
    }
}

#[test]
fn katex_s_slice_starts_the_drawing_at_the_side_it_names() {
    let at_left = fit(Some("0 0 400000 522"), Some("xMinYMin slice"), 2.0, 0.522, 0.1);
    assert!(at_left.offset_x.abs() < EPS && (at_left.scale_x - 0.001).abs() < EPS);
    let at_right = fit(Some("0 0 400000 522"), Some("xMaxYMin slice"), 2.0, 0.522, 0.1);
    assert!((at_right.offset_x - (2.0 - 400.0)).abs() < 1e-9, "the right end of the drawing meets the right of the box");
    let middle = fit(Some("0 0 400000 522"), Some("xMidYMin slice"), 2.0, 0.522, 0.1);
    assert!((middle.offset_x - (1.0 - 200.0)).abs() < 1e-9);
}

#[test]
fn a_drawing_with_no_view_box_is_in_pixels() {
    let found = outline("M10 20L30 40", None, None, 5.0, 5.0, 0.0625);
    assert_eq!(found, vec![Segment::Move { x: 0.625, y: 1.25 }, Segment::Line { x: 1.875, y: 2.5 }]);
    let broken = fit(Some("0 0 0 10"), None, 1.0, 1.0, 0.5);
    assert_eq!((broken.scale_x, broken.offset_x), (0.5, 0.0), "a view box with no size is no view box");
}

#[test]
fn every_drawing_katex_gives_in_the_fixture_reads() {
    let f: Value = serde_json::from_str(include_str!("fixtures/math.json")).expect("the math fixture reads");
    let mut count = 0;
    for case in f["cases"].as_array().expect("cases") {
        for node in case["layout"]["nodes"].as_array().into_iter().flatten().filter(|n| n["kind"] == "path") {
            let data = node["data"].as_str().expect("a path has its drawing");
            let found = parse(data).unwrap_or_else(|| panic!("{:?}: {data:?} reads", case["tex"]));
            assert!(matches!(found.first(), Some(Segment::Move { .. })) && found.len() > 2, "{:?}", case["tex"]);
            count += 1;
        }
    }
    assert!(count > 20);
}
