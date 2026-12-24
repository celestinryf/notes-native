use std::cell::Cell;
use std::collections::HashMap;

use notes_core::math_engine::{MathEngine, MathNode};
use notes_core::math_layout::{Face, Family, Item, MathBox, Measure, knows_class, knows_style, layout, strut};
use serde_json::Value;

const PX: f64 = 1.0 / 16.0;
const TOLERANCE_PX: f64 = 0.5;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/math.json")).expect("the math fixture reads")
}

fn face_name(face: Face) -> String {
    let family = if face.family == Family::Text { "Times New Roman" } else { face.family.name() };
    format!("{family} {} {}", if face.bold { 700 } else { 400 }, if face.italic { "italic" } else { "normal" })
}

struct Widths(HashMap<(String, String), f64>);

impl Measure for Widths {
    fn width(&self, text: &str, face: Face) -> f64 {
        self.0.get(&(text.to_owned(), face_name(face))).copied().unwrap_or(0.0)
    }
}

fn widths(cases: &[Value]) -> Widths {
    let mut out = HashMap::new();
    for case in cases {
        for g in case["glyphs"].as_array().into_iter().flatten() {
            let size = g["size"].as_f64().unwrap_or(1.0);
            out.insert((g["text"].as_str().unwrap_or("").to_owned(), g["face"].as_str().unwrap_or("").to_owned()), g["width"].as_f64().unwrap_or(0.0) / size);
        }
    }
    Widths(out)
}

struct Even {
    calls: Cell<usize>,
}

impl Measure for Even {
    fn width(&self, text: &str, _: Face) -> f64 {
        self.calls.set(self.calls.get() + 1);
        0.5 * text.chars().count() as f64
    }
}

fn even() -> Even {
    Even { calls: Cell::new(0) }
}

fn laid_out(cases: &[Value]) -> Vec<(&Value, MathBox)> {
    let measure = widths(cases);
    cases
        .iter()
        .filter(|c| c["glyphs"].is_array())
        .map(|c| {
            let tree = MathNode::from_json(&c["layout"].to_string()).unwrap_or_else(|err| panic!("{:?}: the tree reads: {err}", c["tex"]));
            (c, layout(&tree, PX, &measure))
        })
        .collect()
}

fn glyphs(laid: &MathBox) -> Vec<(f64, f64, f64, &str, Face, f64)> {
    laid.items
        .iter()
        .filter_map(|i| match i {
            Item::Glyphs { x, y, width, text, face, size, .. } => Some((*x, *y, *width, text.as_str(), *face, *size)),
            _ => None,
        })
        .collect()
}

fn num(v: &Value, key: &str) -> f64 {
    v[key].as_f64().unwrap_or(f64::NAN)
}

#[test]
fn every_glyph_lands_within_half_a_pixel_of_notes_app() {
    let f = fixture();
    assert_eq!(f["layoutPx"].as_f64(), Some(16.0));
    let cases = f["cases"].as_array().expect("cases");
    let mut worst = (0.0f64, String::new());
    let mut count = 0;
    let mut far = Vec::new();
    for (case, laid) in laid_out(cases) {
        let tex = case["tex"].as_str().unwrap_or("");
        let expected = case["glyphs"].as_array().expect("glyphs");
        let ours = glyphs(&laid);
        assert_eq!(ours.len(), expected.len(), "{tex:?}: one glyph run for each text in notes-app");
        for ((x, y, width, text, face, size), e) in ours.iter().zip(expected) {
            assert_eq!(*text, e["text"].as_str().unwrap_or(""), "{tex:?}: runs come in notes-app's order");
            assert_eq!(face_name(*face), e["face"].as_str().unwrap_or(""), "{tex:?}: {text:?} is set in notes-app's face");
            let off = [(x - num(e, "x")).abs(), (y - num(e, "y")).abs(), ((x + width) - (num(e, "x") + num(e, "width"))).abs(), (size - num(e, "size")).abs()]
                .into_iter()
                .fold(0.0, f64::max)
                / PX;
            if off > TOLERANCE_PX {
                far.push(format!(
                    "{tex:?}: {text:?} is {off:.2} px from notes-app: ours x {x:.3} y {y:.3} w {width:.3}, theirs x {:.3} y {:.3} w {:.3}",
                    num(e, "x"),
                    num(e, "y"),
                    num(e, "width")
                ));
            }
            if off > worst.0 {
                worst = (off, format!("{text:?} in {tex:?}"));
            }
            count += 1;
        }
    }
    assert!(far.is_empty(), "{} glyphs are too far:\n{}", far.len(), far.join("\n"));
    assert!(count > 500, "the fixture has its glyphs");
    println!("largest glyph difference: {:.3} px, {}", worst.0, worst.1);
}

#[test]
fn every_rule_and_svg_lands_within_half_a_pixel_of_notes_app() {
    let f = fixture();
    let cases = f["cases"].as_array().expect("cases");
    let mut worst = 0.0f64;
    let mut count = 0;
    let mut far = Vec::new();
    for (case, laid) in laid_out(cases) {
        let tex = case["tex"].as_str().unwrap_or("");
        let key = |b: &[f64; 4]| ((b[0] * 64.0).round() as i64, (b[1] * 64.0).round() as i64);
        let mut theirs: Vec<[f64; 4]> =
            case["boxes"].as_array().into_iter().flatten().map(|b| [num(b, "x"), num(b, "y"), num(b, "x") + num(b, "width"), num(b, "y") + num(b, "height")]).collect();
        let corners = |i: &Item| {
            let (a, b, c, d) = i.bounds();
            [a, b, c, d]
        };
        let mut paths: Vec<[f64; 4]> = laid.items.iter().filter(|i| matches!(i, Item::Path { .. } | Item::Line { .. })).map(corners).collect();
        paths.sort_by_key(key);
        paths.dedup_by(|a, b| a.iter().zip(b.iter()).all(|(p, q)| (p - q).abs() < 1e-9));
        let mut ours: Vec<[f64; 4]> = laid.items.iter().filter(|i| matches!(i, Item::Rule { .. } | Item::Fill { .. })).map(corners).chain(paths).collect();
        theirs.sort_by_key(key);
        ours.sort_by_key(key);
        if ours.len() != theirs.len() {
            far.push(format!("{tex:?}: {} rules or svgs, notes-app has {}: ours {ours:?}, theirs {theirs:?}", ours.len(), theirs.len()));
            continue;
        }
        for (o, t) in ours.iter().zip(&theirs) {
            let off = o.iter().zip(t).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max) / PX;
            if off > TOLERANCE_PX {
                far.push(format!("{tex:?}: a box is {off:.2} px from notes-app: ours {o:?}, theirs {t:?}"));
            }
            worst = worst.max(off);
            count += 1;
        }
    }
    assert!(far.is_empty(), "{} boxes are off:\n{}", far.len(), far.join("\n"));
    assert!(count > 50, "the fixture has its rules and svgs");
    println!("largest rule or svg difference: {worst:.3} px");
}

#[test]
fn every_formula_box_lands_within_half_a_pixel_of_notes_app() {
    let f = fixture();
    let cases = f["cases"].as_array().expect("cases");
    let mut worst = (0.0f64, String::new());
    let mut far = Vec::new();
    let mut count = 0;
    for (case, laid) in laid_out(cases) {
        let e = &case["extent"];
        if !e.is_object() {
            continue;
        }
        count += 1;
        let off = [(laid.width - num(e, "width")).abs(), (laid.height - num(e, "height")).abs(), (laid.depth - num(e, "depth")).abs()].into_iter().fold(0.0, f64::max) / PX;
        if off > worst.0 {
            worst = (off, format!("{:?}", case["tex"]));
        }
        if off.is_nan() || off > TOLERANCE_PX {
            far.push(format!("{:?}: {:.3} x [{:.3}, {:.3}] against {e}", case["tex"], laid.width, laid.height, laid.depth));
        }
    }
    println!("{count} boxes, largest difference {:.3}px in {}", worst.0, worst.1);
    assert!(count > 100, "the fixture records the box of each formula");
    assert!(far.is_empty(), "boxes are off by more than half a pixel:\n{}", far.join("\n"));
}

const FAMILIES: [Family; 13] = [
    Family::Main,
    Family::Math,
    Family::Ams,
    Family::Caligraphic,
    Family::Fraktur,
    Family::SansSerif,
    Family::Script,
    Family::Typewriter,
    Family::Size1,
    Family::Size2,
    Family::Size3,
    Family::Size4,
    Family::Text,
];

#[test]
fn each_face_has_the_ascent_descent_and_line_notes_app_measures() {
    let f = fixture();
    let measured = f["faces"].as_object().expect("faces");
    let faces: Vec<Face> =
        FAMILIES.iter().flat_map(|&family| [(false, false), (false, true), (true, false), (true, true)].map(|(bold, italic)| Face { family, bold, italic })).collect();
    assert_eq!(measured.len(), faces.len(), "the fixture measures every face the layout can set");
    for face in faces {
        let name = face_name(face);
        let m = measured.get(&name).unwrap_or_else(|| panic!("the fixture measures {name}"));
        let (ascent, descent) = face.metrics();
        assert!((ascent - num(m, "ascent")).abs() < 0.005 && (descent - num(m, "descent")).abs() < 0.005, "{name}: {ascent}, {descent} against {m}");
        let (up, down) = strut(face, 1.0, 1.0 / 100.0);
        assert!((up - num(m, "strutAscent")).abs() < 0.005 && (down - num(m, "strutDescent")).abs() < 0.005, "{name}: the line is {up}, {down} against {m}");
    }
}

#[test]
fn a_pixel_size_that_is_not_a_positive_number_lays_out_as_sixteen_pixels() {
    let node = tree(r"\frac{a}{\sqrt{b}}", false);
    let good = layout(&node, PX, &even());
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(layout(&node, bad, &even()), good, "px {bad}");
        assert_eq!(strut(Face::MAIN, 1.0, bad), strut(Face::MAIN, 1.0, PX), "px {bad}");
    }
}

struct Broken(f64);

impl Measure for Broken {
    fn width(&self, _: &str, _: Face) -> f64 {
        self.0
    }
}

#[test]
fn a_measure_that_gives_no_usable_width_counts_as_none() {
    let node = tree(r"\text{日本} + x", false);
    let none = layout(&node, PX, &Broken(0.0));
    for bad in [f64::NAN, -3.0, f64::INFINITY, f64::NEG_INFINITY] {
        let laid = layout(&node, PX, &Broken(bad));
        assert_eq!(laid, none, "width {bad}");
        assert!(laid.width.is_finite() && at(&laid, "日本").2 == 0.0, "width {bad}");
    }
}

#[test]
fn every_svg_path_in_the_fixture_carries_its_drawing() {
    let f = fixture();
    let cases = f["cases"].as_array().expect("cases");
    let mut count = 0;
    for (case, laid) in laid_out(cases) {
        for item in &laid.items {
            if let Item::Path { data, .. } = item {
                count += 1;
                assert!(data.as_deref().is_some_and(|d| d.starts_with(['M', 'm'])), "{:?}: a path without a drawing", case["tex"]);
            }
        }
    }
    assert!(count > 20, "the fixture has svg paths");
}

#[test]
fn the_layout_knows_every_class_and_style_key_the_fixture_uses() {
    let f = fixture();
    let classes: Vec<&str> = f["inventory"]["classes"].as_array().expect("classes").iter().filter_map(Value::as_str).collect();
    let styles: Vec<&str> = f["inventory"]["styles"].as_array().expect("styles").iter().filter_map(Value::as_str).collect();
    assert!(classes.len() > 50 && styles.len() > 10);
    let unknown: Vec<_> = classes.iter().filter(|c| !knows_class(c)).collect();
    assert!(unknown.is_empty(), "classes the layout does not know: {unknown:?}");
    let unknown: Vec<_> = styles.iter().filter(|s| !knows_style(s)).collect();
    assert!(unknown.is_empty(), "style keys the layout does not know: {unknown:?}");
    assert!(!knows_class("cd-label-left") && !knows_class("size12") && !knows_style("transform"), "names the layout does not handle stay unknown");
}

fn tree(tex: &str, display: bool) -> std::sync::Arc<MathNode> {
    MathEngine::shared().layout(tex, display).unwrap_or_else(|err| panic!("{tex:?} lays out: {err}"))
}

fn at(laid: &MathBox, text: &str) -> (f64, f64, f64) {
    glyphs(laid).into_iter().find(|g| g.3 == text).map(|g| (g.0, g.1, g.2)).unwrap_or_else(|| panic!("{text:?} is drawn in {laid:?}"))
}

fn rules(laid: &MathBox) -> Vec<(f64, f64, f64, f64)> {
    laid.items
        .iter()
        .filter_map(|i| match i {
            Item::Rule { x, y, width, height, .. } => Some((*x, *y, *width, *height)),
            _ => None,
        })
        .collect()
}

fn paths(laid: &MathBox) -> Vec<(String, f64, f64, f64, f64)> {
    laid.items
        .iter()
        .filter_map(|i| match i {
            Item::Path { x, y, width, height, path_name, .. } => Some((path_name.clone().unwrap_or_default(), *x, *y, *width, *height)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_fraction_draws_its_rule_between_numerator_and_denominator_at_the_rule_thickness() {
    let px = 1.0 / 100.0;
    let laid = layout(&tree(r"\frac{a}{b}", true), px, &even());
    let (ax, ay, aw) = at(&laid, "a");
    let (bx, by, bw) = at(&laid, "b");
    let lines = rules(&laid);
    assert_eq!(lines.len(), 1, "one fraction rule");
    let (x, y, w, h) = lines[0];
    assert!((h - 0.04).abs() < 1e-9, "the rule is 0.04 em thick at 100 px");
    assert!(ay < y && y + h < by, "the rule sits between the numerator and the denominator");
    assert!((y + h / 2.0 + 0.25).abs() < 0.02, "the rule centre is on the math axis, 0.25 em above the baseline");
    assert!(x <= ax && ax + aw <= x + w && x <= bx && bx + bw <= x + w, "the rule spans both");
    let thin = layout(&tree(r"\frac{a}{b}", true), 1.0 / 16.0, &even());
    assert!((rules(&thin)[0].3 - 1.0 / 16.0).abs() < 1e-9, "a rule thinner than a pixel is drawn one pixel thick, as Chromium does");
}

#[test]
fn a_root_draws_its_sign_before_the_radicand_and_over_it() {
    let laid = layout(&tree(r"\sqrt{x}", false), PX, &even());
    let (x, _, w) = at(&laid, "x");
    let signs = paths(&laid);
    assert_eq!(signs.len(), 1);
    let (name, sx, sy, sw, sh) = &signs[0];
    assert_eq!(name, "sqrtMain");
    assert!(*sx <= 0.0 + 1e-9 && sx + sw >= x + w, "the sign starts at the left and reaches past the radicand");
    assert!(*sy < -0.43 && sy + sh > 0.0, "the sign rises above the x height and reaches below the baseline");
    assert!(x > 0.8, "the radicand starts after the sign's hook");
    let Some(Item::Path { data: Some(data), .. }) = laid.items.iter().find(|i| matches!(i, Item::Path { .. })) else { panic!("the sign is a path") };
    assert!(data.starts_with('M') && data.len() > 100, "the sign carries KaTeX's drawing, not only its name: {data:?}");
    let indexed = layout(&tree(r"\sqrt[3]{x}", false), PX, &even());
    let (ix, iy, _) = at(&indexed, "3");
    let (rx, _, _) = at(&indexed, "x");
    assert!(ix < rx && iy < 0.0, "the index sits up and to the left of the radicand");
}

#[test]
fn scripts_sit_right_of_their_base_above_and_below_the_baseline() {
    let laid = layout(&tree("x^2_i", false), PX, &even());
    let (bx, by, bw) = at(&laid, "x");
    let (sx, sy, _) = at(&laid, "2");
    let (ix, iy, _) = at(&laid, "i");
    assert_eq!(by, 0.0);
    assert!(sx >= bx + bw - 1e-9 && ix >= bx + bw - 0.06, "both scripts follow the base");
    assert!(sy < -0.3 && iy > 0.1, "the superscript is raised and the subscript lowered");
    let size = glyphs(&laid).iter().find(|g| g.3 == "2").map(|g| g.5);
    assert_eq!(size, Some(0.7), "scripts are set at script size");
}

#[test]
fn a_matrix_centres_each_column_and_keeps_columns_apart() {
    let laid = layout(&tree(r"\begin{matrix} a & b \\ c & d \end{matrix}", true), PX, &even());
    let centre = |t: &str| {
        let (x, _, w) = at(&laid, t);
        x + w / 2.0
    };
    assert!((centre("a") - centre("c")).abs() < 0.03, "the first column is centred");
    assert!((centre("b") - centre("d")).abs() < 0.03, "the second column is centred");
    assert!(at(&laid, "b").0 > at(&laid, "a").0 + at(&laid, "a").2 + 0.9, "the columns are a column gap apart");
    assert!(at(&laid, "c").1 > at(&laid, "a").1 + 1.0, "the rows are a row apart");
}

#[test]
fn a_tall_delimiter_takes_a_larger_face_than_a_plain_one() {
    let tall = layout(&tree(r"\left( \frac{a}{b} \right)", true), PX, &even());
    let plain = layout(&tree(r"\left( x \right)", true), PX, &even());
    let face = |laid: &MathBox| glyphs(laid).iter().find(|g| g.3 == "(").map(|g| g.4.family);
    assert_eq!(face(&plain), Some(Family::Main));
    assert!(matches!(face(&tall), Some(Family::Size1 | Family::Size2 | Family::Size3 | Family::Size4)), "the delimiter grows with the fraction: {:?}", face(&tall));
}

#[test]
fn a_chemistry_arrow_stretches_between_its_sides() {
    let laid = layout(&tree(r"\ce{A -> B}", false), PX, &even());
    let (ax, _, aw) = at(&laid, "A");
    let (bx, _, _) = at(&laid, "B");
    let arrows = paths(&laid);
    assert!(!arrows.is_empty(), "the arrow is drawn");
    let (name, x, _, w, h) = &arrows[0];
    assert!(name.contains("arrow"), "{name}");
    assert!(*x >= ax + aw && x + w <= bx + 1e-9 && *w > 1.0 && *h > 0.0, "the arrow runs from A to B");
}

#[test]
fn text_without_katex_metrics_is_measured_by_the_caller() {
    let measure = even();
    let laid = layout(&tree(r"\text{日本}", false), PX, &measure);
    assert!(measure.calls.get() > 0, "the caller measured text KaTeX has no width for");
    assert_eq!(at(&laid, "日本").2, 1.0, "the caller's width is used as given");
    let measure = even();
    layout(&tree("x + y", false), PX, &measure);
    assert_eq!(measure.calls.get(), 0, "KaTeX's own widths need no measuring");
}

#[test]
fn a_formula_mistake_is_set_in_the_surrounding_text_face() {
    let laid = layout(&tree(r"\fracc{1}{2}", false), PX, &even());
    assert!(glyphs(&laid).iter().any(|g| g.4.family == Family::Main), "notes-app's error span sits inside KaTeX's own face");
    let broken = MathEngine::shared().layout(r"\frac{1}{", false).expect("the error tree");
    let laid = layout(&broken, PX, &even());
    assert!(glyphs(&laid).iter().all(|g| g.4.family == Family::Text), "a formula KaTeX cannot read is shown in the page's text face");
}

#[test]
fn a_formula_katex_cannot_read_takes_the_error_colour_it_declares() {
    let laid = layout(&tree(r"\frac{1}{", false), PX, &even());
    let colors: Vec<Option<String>> = laid.items.iter().filter_map(|i| if let Item::Glyphs { color, .. } = i { Some(color.clone()) } else { None }).collect();
    assert!(!colors.is_empty() && colors.iter().all(|c| c.as_deref() == Some("var(--danger)")), "{colors:?}");
    let mut plain = (*tree("x", false)).clone();
    plain.attributes.insert("style".to_owned(), "color:;width:2em".to_owned());
    let laid = layout(&plain, PX, &even());
    assert!(laid.items.iter().all(|i| !matches!(i, Item::Glyphs { color: Some(_), .. })), "a style with no colour in it sets none");
}

#[test]
fn styles_that_do_not_read_as_lengths_change_nothing() {
    let mut node = (*tree("x", false)).clone();
    let plain = layout(&node, PX, &even());
    fn spoil(node: &mut MathNode) {
        for key in ["height", "marginRight", "top", "width"] {
            node.style.insert(key.to_owned(), "nonsense".to_owned());
        }
        node.children.iter_mut().for_each(spoil);
    }
    spoil(&mut node);
    let spoiled = layout(&node, PX, &even());
    assert_eq!(glyphs(&spoiled).len(), glyphs(&plain).len());
    assert_eq!(at(&spoiled, "x").0, at(&plain, "x").0);
}

fn inside(laid: &MathBox) -> Result<(), String> {
    let slack = 2.0 * PX;
    for item in &laid.items {
        let (x0, y0, x1, y1) = match item {
            Item::Glyphs { x, y, width, .. } => (*x, *y, x + width, *y),
            other => other.bounds(),
        };
        if x0 < -slack || x1 > laid.width + slack || y0 < -laid.height - slack || y1 > laid.depth + slack {
            return Err(format!("{item:?} is outside {:.3} x [{:.3}, {:.3}]", laid.width, laid.height, laid.depth));
        }
    }
    Ok(())
}

fn laps(tex: &str) -> bool {
    [r"\llap", r"\rlap", r"\clap"].iter().any(|lap| tex.contains(lap))
}

fn breaks_lines(tex: &str) -> bool {
    tex.contains(r"\newline") || (tex.contains(r"\\") && !tex.contains(r"\begin"))
}

#[test]
fn every_fixture_item_lies_inside_its_box_apart_from_lapped_text() {
    let f = fixture();
    let cases = f["cases"].as_array().expect("cases");
    let laid = laid_out(cases);
    let tex = |case: &Value| case["tex"].as_str().unwrap_or("").to_owned();
    assert!(laid.iter().any(|(case, box_)| laps(&tex(case)) && inside(box_).is_err()), "lapped text reaches outside its box, as it does in notes-app");
    for (case, box_) in laid.iter().filter(|(case, _)| !laps(&tex(case))) {
        if let Err(why) = inside(box_) {
            panic!("{:?}: {why}", case["tex"]);
        }
    }
}

#[test]
fn seeded_formulas_lay_out_inside_their_box_without_a_panic() {
    let f = fixture();
    let pieces: Vec<String> = f["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .filter(|c| c["glyphs"].is_array() && c["layout"]["nodes"].is_array())
        .filter_map(|c| c["tex"].as_str().map(str::to_owned))
        .filter(|t| !t.trim().is_empty() && t.len() < 60 && !laps(t) && !breaks_lines(t))
        .collect();
    assert!(pieces.len() > 20, "the fixture gives enough pieces, found {}", pieces.len());
    let mut state: u64 = 20_261_224;
    let mut next = |n: usize| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % n
    };
    let joins = [" + ", " = ", r" \cdot ", " ", "^", "_"];
    let engine = MathEngine::shared();
    for _ in 0..200 {
        let count = 1 + next(3);
        let mut tex = String::new();
        for i in 0..count {
            if i > 0 {
                tex.push_str(joins[next(joins.len())]);
            }
            tex.push('{');
            tex.push_str(&pieces[next(pieces.len())]);
            tex.push('}');
        }
        let display = next(2) == 0;
        let Ok(node) = engine.layout(&tex, display) else { continue };
        let laid = layout(&node, PX, &even());
        if let Err(why) = inside(&laid) {
            panic!("{tex:?} display {display}: {why}");
        }
    }
}
