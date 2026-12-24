use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::{Bounds, Entity, HighlightStyle, Pixels, TestAppContext, VisualTestContext, font, point, px, size};
use notes_app::editor::{BODY_LINE_HEIGHT, EDITOR_FONT};
use notes_app::math_view::{EMPTY_DISPLAY, EMPTY_INLINE, Formula, Formulas, KEPT_FORMULAS, MATH_SIZE, Mark, MathColors, MathSource, css_color, inline_extent, marks};
use notes_app::rendered::{Drawn, LinkTarget, LiveLook, RenderedNote, cut, drawn, ends_line, formula_shown, live_drawn, words_of};
use notes_app::theme::{DARK, FONT_SANS, LIGHT};
use notes_app::window::NotesWindow;
use notes_core::live_marks::Shown;
use notes_core::markdown::{InlineKind, parse};
use notes_core::math_engine::MathEngine;
use notes_core::math_layout::{Face, Measure, layout};
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const HALF_PX: f32 = 0.5;

fn note(id: &str, body: &str) -> Value {
    json!({ "id": id, "title": id, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 3_600_000, "updatedAt": NOW - 300_000 })
}

fn read_only(cx: &mut TestAppContext, notes: Vec<Value>) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": notes }));
    let opened = open_at(dir.path(), NOW);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view, dir)
}

fn show(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
}

fn drawn_at(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector.to_owned().leak())
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    drawn_at(cx, selector).unwrap_or_else(|| panic!("{selector} is drawn"))
}

struct Even;

impl Measure for Even {
    fn width(&self, text: &str, _: Face) -> f64 {
        0.5 * text.chars().count() as f64
    }
}

fn text_baseline(cx: &mut VisualTestContext) -> (Pixels, Pixels) {
    cx.update(|window, _| {
        let id = window.text_system().resolve_font(&font(FONT_SANS));
        let (a, d) = (window.text_system().ascent(id, EDITOR_FONT).abs(), window.text_system().descent(id, EDITOR_FONT).abs());
        let line = EDITOR_FONT * BODY_LINE_HEIGHT;
        (line, (line - a - d) / 2.0 + a)
    })
}

fn near(a: Pixels, b: Pixels) -> bool {
    (f32::from(a) - f32::from(b)).abs() <= HALF_PX
}

#[gpui_kit::test]
fn inline_math_sits_on_the_baseline_of_the_words_around_it(cx: &mut TestAppContext) {
    let formulas = [r"x", r"\frac{a}{b}", r"\frac{\frac{a}{b}}{\sqrt{c}}"];
    let notes = formulas.iter().enumerate().map(|(i, tex)| note(&format!("n{i}"), &format!("Ab ${tex}$ cd"))).collect();
    let (cx, window, _dir) = read_only(cx, notes);
    let (line, baseline) = text_baseline(cx);
    let em = EDITOR_FONT * MATH_SIZE;
    for (i, tex) in formulas.iter().enumerate() {
        show(cx, &window, &format!("n{i}"));
        let tree = MathEngine::shared().layout(tex, false).expect("the formula lays out");
        let laid = layout(&tree, 1.0 / f64::from(f32::from(em)), &Even);
        let (top, height, below) = inline_extent(line, baseline, em * laid.height as f32, em * laid.depth as f32);
        let math = bounds(cx, "rendered-math-inline");
        let word = bounds(cx, "rendered-math-word");
        assert!(near(math.size.height, height + below), "{tex}: the formula's box holds its ascent and its depth: {math:?}");
        assert!(near(math.top() + top, word.top() + baseline), "{tex}: the formula's baseline {:?} meets the words' {:?}", math.top() + top, word.top() + baseline);
        let row = bounds(cx, "rendered-math-line");
        assert!(row.size.height >= line - px(HALF_PX), "{tex}: the line is never shorter than a line of text");
        assert!(math.top() >= row.top() - px(HALF_PX) && math.bottom() <= row.bottom() + px(HALF_PX), "{tex}: a tall formula makes its line taller instead of spilling out");
    }
}

#[gpui_kit::test]
fn a_formula_block_and_display_math_in_a_sentence_are_centred_on_their_own_line(cx: &mut TestAppContext) {
    let (cx, window, _dir) = read_only(cx, vec![note("block", "$$\nv^2 = u^2 + 2as\n$$"), note("inline", "Say $$x^2$$ out loud")]);
    show(cx, &window, "block");
    let shell = bounds(cx, "rendered-math-block");
    let formula = bounds(cx, "rendered-math-formula");
    assert!(near(formula.center().x, shell.center().x), "the block's formula {formula:?} is centred in {shell:?}");
    assert!(formula.size.width > px(20.0) && formula.size.width < shell.size.width);
    show(cx, &window, "inline");
    let display = bounds(cx, "rendered-math-display");
    let formula = bounds(cx, "rendered-math-formula");
    let row = bounds(cx, "rendered-math-line");
    let (line, _) = text_baseline(cx);
    assert!(near(display.size.width, row.size.width), "display math takes the whole line");
    assert!(near(formula.center().x, row.center().x), "its formula {formula:?} is centred in {row:?}");
    assert!(display.top() >= row.top() + line - px(HALF_PX), "it starts on a line of its own, below the words before it");
    assert!(row.bottom() >= display.bottom() + line - px(HALF_PX), "the words after it go on the next line");
}

fn colors() -> MathColors {
    MathColors::of(&LIGHT, FONT_SANS)
}

fn inked(tex: &str, c: &MathColors) -> Vec<(String, gpui_kit::Hsla, bool)> {
    let tree = MathEngine::shared().layout(tex, false).expect("KaTeX draws a mistake instead of throwing");
    let laid = layout(&tree, 1.0 / 17.6, &Even);
    marks(&laid, point(px(0.0), px(0.0)), px(17.6), c)
        .into_iter()
        .filter_map(|m| if let Mark::Text { text, color, wavy, .. } = m { Some((text.to_string(), color, wavy)) } else { None })
        .collect()
}

#[test]
fn a_tex_mistake_is_drawn_in_the_danger_colour_with_a_wavy_underline() {
    let c = colors();
    let broken = inked(r"\frac{1}{", &c);
    assert!(!broken.is_empty() && broken.iter().all(|(_, color, wavy)| *color == c.danger && *wavy), "a formula KaTeX cannot read is all mistake: {broken:?}");
    let unknown = inked(r"\fracc{1}{2}", &c);
    assert!(unknown.iter().any(|(t, color, wavy)| t.contains("fracc") && *color == c.danger && *wavy), "an unknown command is the mistake: {unknown:?}");
    assert!(unknown.iter().any(|(t, color, wavy)| t == "1" && *color == c.text && !*wavy), "what KaTeX could read keeps the text colour: {unknown:?}");
    let fine = layout(&MathEngine::shared().layout(r"\frac{1}{2}", false).expect("lays out"), 1.0 / 17.6, &Even);
    let ok: Vec<_> =
        marks(&fine, point(px(0.0), px(0.0)), px(17.6), &c).into_iter().filter_map(|m| if let Mark::Text { color, wavy, .. } = m { Some((color, wavy)) } else { None }).collect();
    assert!(ok.iter().all(|&(color, wavy)| color == c.text && !wavy), "a formula without a mistake is in the text colour");
}

#[test]
fn colours_read_as_katex_writes_them_and_anything_else_is_the_text_colour() {
    let c = MathColors::of(&DARK, FONT_SANS);
    assert_eq!(css_color(None, &c), c.text);
    assert_eq!(css_color(Some("var(--danger)"), &c), c.danger);
    assert_eq!(css_color(Some("transparent"), &c).a, 0.0, "a phantom draws nothing");
    let red = css_color(Some("#ff0000"), &c);
    assert_eq!(css_color(Some("#f00"), &c), red);
    assert_eq!(css_color(Some("red"), &c), red);
    assert_eq!(css_color(Some("rgb(255, 0, 0)"), &c), red);
    assert_eq!(css_color(Some("Magenta"), &c), css_color(Some("#ff00ff"), &c), "every CSS colour name reads, in any case");
    assert_eq!(css_color(Some("rebeccapurple"), &c), css_color(Some("#663399"), &c));
    assert_eq!(css_color(Some("yellowgreen"), &c), css_color(Some("#9acd32"), &c));
    assert!(css_color(Some("rgba(255, 0, 0, 0.5)"), &c).a < 0.6);
    for bad in ["#12", "#ggg", "rgb(1, 2)", "not-a-colour", "rgb(a, b, c)"] {
        assert_eq!(css_color(Some(bad), &c), c.text, "{bad:?}");
    }
}

#[test]
fn phantoms_and_zero_width_spaces_are_laid_out_but_carry_no_ink() {
    let tree = MathEngine::shared().layout(r"\ce{H2O}", false).expect("lays out");
    let laid = layout(&tree, 1.0 / 17.6, &Even);
    let texts: Vec<_> = marks(&laid, point(px(0.0), px(0.0)), px(17.6), &colors())
        .into_iter()
        .filter_map(|m| if let Mark::Text { text, color, .. } = m { Some((text.to_string(), color.a)) } else { None })
        .collect();
    assert!(texts.iter().any(|(t, a)| t == "X" && *a == 0.0), "mhchem's phantom X is transparent: {texts:?}");
    assert!(texts.iter().any(|(t, a)| t == "O" && *a > 0.0));
}

#[gpui_kit::test]
fn empty_tex_shows_notes_apps_words(cx: &mut TestAppContext) {
    assert_eq!((EMPTY_DISPLAY, EMPTY_INLINE), ("Empty formula", "Empty"), "the words of notes-app's renderMath");
    let (cx, window, _dir) = read_only(cx, vec![note("block", "$$\n$$"), note("inline", "Say $$ $$ here")]);
    show(cx, &window, "block");
    assert!(drawn_at(cx, "rendered-math-empty").is_some());
    assert!(drawn_at(cx, "rendered-math-formula").is_none());
    show(cx, &window, "inline");
    assert!(drawn_at(cx, "rendered-math-empty").is_some());
    assert!(drawn_at(cx, "rendered-math-formula").is_none());
}

fn held(released: Arc<AtomicBool>, calls: Arc<AtomicUsize>) -> Formulas {
    Formulas::with_engine(Arc::new(move |tex: &str, display: bool| {
        calls.fetch_add(1, Ordering::SeqCst);
        let started = Instant::now();
        while !released.load(Ordering::SeqCst) && started.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(1));
        }
        MathEngine::shared().layout(tex, display)
    }))
}

#[gpui_kit::test]
fn the_tex_shows_in_the_code_font_until_the_layout_arrives(cx: &mut TestAppContext) {
    let (cx, _window, _dir) = read_only(cx, Vec::new());
    let released = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let formulas = Rc::new(held(released.clone(), calls.clone()));
    let body = "Falls $d = \\tfrac{1}{2} g t^2$ fast";
    let note = RenderedNote::new(body.to_owned(), |names| vec![None; names.len()]);
    let block = &note.blocks[0];
    let math = block.inlines.iter().find(|i| matches!(i.kind, InlineKind::Math { .. })).expect("a formula");
    cx.update(|window, cx| formulas.want_block(block, window, cx));
    let look = note.look(&LIGHT, None, None).with_math(Some(&formulas));
    assert!(matches!(formulas.formula("d = \\tfrac{1}{2} g t^2", false), Some(Formula::Waiting)));
    assert!(!formula_shown(math, &look), "no formula is drawn while the engine works");
    let text = drawn(&block.inlines, &look, HighlightStyle::default());
    let tex_at = text.text.find("$d = \\tfrac{1}{2} g t^2$").expect("the TeX is drawn as text");
    assert!(text.mono.iter().any(|r| r.contains(&tex_at)), "the TeX is in the code font");
    released.store(true, Ordering::SeqCst);
    cx.run_until_parked();
    assert!(formula_shown(math, &look), "the formula is drawn once its layout arrives");
    cx.update(|window, cx| formulas.want_block(block, window, cx));
    cx.run_until_parked();
    assert_eq!(calls.load(Ordering::SeqCst), 1, "a formula is laid out once");
}

#[gpui_kit::test]
fn a_formula_the_engine_cannot_lay_out_shows_its_tex_in_the_danger_colour(cx: &mut TestAppContext) {
    let (cx, _window, _dir) = read_only(cx, Vec::new());
    let formulas = Rc::new(Formulas::with_engine(Arc::new(|_: &str, _: bool| Err("This formula took too long.".to_owned()))));
    let note = RenderedNote::new("Slow $x$ here".to_owned(), |names| vec![None; names.len()]);
    cx.update(|window, cx| formulas.want_block(&note.blocks[0], window, cx));
    cx.run_until_parked();
    assert!(matches!(formulas.formula("x", false), Some(Formula::Failed(_))));
    let look = note.look(&LIGHT, None, None).with_math(Some(&formulas));
    let d = drawn(&note.blocks[0].inlines, &look, HighlightStyle::default());
    let at = d.text.find("$x$").expect("the TeX is drawn");
    let danger: gpui_kit::Hsla = LIGHT.danger.into();
    assert!(d.runs.iter().any(|(r, style)| r.contains(&at) && style.color == Some(danger) && style.underline.is_some_and(|u| u.wavy)), "{:?}", d.runs);
    let plain = note.look(&LIGHT, None, None);
    let d = drawn(&note.blocks[0].inlines, &plain, HighlightStyle::default());
    assert!(d.runs.iter().all(|(_, style)| style.color != Some(danger)), "without formulas the TeX keeps the text colour");
}

#[gpui_kit::test]
fn a_test_engine_reaches_the_note_view_through_its_global(cx: &mut TestAppContext) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    cx.update(|cx| {
        cx.set_global(MathSource(Arc::new(move |tex: &str, display: bool| {
            counted.fetch_add(1, Ordering::SeqCst);
            MathEngine::shared().layout(tex, display)
        })))
    });
    let (cx, window, _dir) = read_only(cx, vec![note("n1", "Say $y$ and $$z$$")]);
    show(cx, &window, "n1");
    assert_eq!(calls.load(Ordering::SeqCst), 2, "the note's two formulas go through the engine the test set");
    assert!(drawn_at(cx, "rendered-math-inline").is_some() && drawn_at(cx, "rendered-math-display").is_some());
}

#[test]
fn words_keep_their_trailing_spaces_and_line_breaks_stand_alone() {
    let text = "Ab  cd\nef g";
    let words: Vec<&str> = words_of(text).into_iter().map(|r| &text[r]).collect();
    assert_eq!(words, vec!["Ab  ", "cd", "\n", "ef ", "g"]);
    assert!(words_of("").is_empty());
    assert_eq!(words_of(" a").into_iter().map(|r| &" a"[r]).collect::<Vec<_>>(), vec![" ", "a"]);
}

#[test]
fn seeded_texts_split_into_words_that_cover_them_exactly() {
    let mut state: u64 = 78;
    let alphabet = ['a', 'b', ' ', ' ', '\n', 'é', '日'];
    for _ in 0..500 {
        let mut text = String::new();
        for _ in 0..(state % 40) {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            text.push(alphabet[(state >> 33) as usize % alphabet.len()]);
        }
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let words = words_of(&text);
        let joined: String = words.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(joined, text, "the words cover the text in order");
        assert!(words.iter().all(|r| !r.is_empty()));
        assert!(
            words.iter().all(|r| {
                let w = &text[r.clone()];
                w == "\n" || !w.contains('\n')
            }),
            "a line break is its own word: {text:?}"
        );
        assert!(
            words.iter().all(|r| {
                let w = &text[r.clone()];
                w.trim_start() == w || w.trim().is_empty() || r.start == 0
            }),
            "spaces end a word, never start one: {text:?}"
        );
    }
}

#[test]
fn the_inline_box_grows_above_and_below_only_for_a_formula_taller_than_the_line() {
    let (line, baseline) = (px(26.0), px(19.0));
    assert_eq!(inline_extent(line, baseline, px(8.0), px(2.0)), (px(19.0), px(26.0), px(0.0)), "a short formula takes the words' line");
    assert_eq!(inline_extent(line, baseline, px(30.0), px(2.0)), (px(30.0), px(37.0), px(0.0)), "a tall one rises above it");
    assert_eq!(inline_extent(line, baseline, px(8.0), px(12.0)), (px(19.0), px(26.0), px(5.0)), "a deep one reaches below it");
}

#[gpui_kit::test]
fn a_note_of_five_hundred_formulas_lays_out_only_what_is_on_screen(cx: &mut TestAppContext) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    cx.update(|cx| {
        cx.set_global(MathSource(Arc::new(move |tex: &str, display: bool| {
            counted.fetch_add(1, Ordering::SeqCst);
            MathEngine::shared().layout(tex, display)
        })))
    });
    let body: String = (0..500).map(|i| format!("Line {i}: $x_{{{i}}} = \\frac{{{i}}}{{2}}$\n\n")).collect();
    let (cx, window, _dir) = read_only(cx, vec![note("many", &body)]);
    let started = Instant::now();
    show(cx, &window, "many");
    let first = started.elapsed();
    println!("math: first frame of a note with 500 formulas in {} ms", first.as_millis());
    assert!(drawn_at(cx, "rendered-math-inline").is_some());
    let asked = calls.load(Ordering::SeqCst);
    assert!(asked > 0 && asked < 100, "only the formulas near the screen are laid out, not all 500: {asked}");
    assert!(parse(&body).len() == 500);
}

#[test]
fn a_word_ends_its_line_before_a_line_break_and_at_the_end() {
    let text = "ab cd\nef";
    let words = words_of(text);
    let ends: Vec<bool> = (0..words.len()).map(|i| ends_line(text, &words, i)).collect();
    assert_eq!(ends, vec![false, true, false, true], "cd claims the caret at the end of its line, ef at the end of the text");
}

#[test]
fn a_word_cut_from_drawn_text_keeps_its_own_part_of_each_style_and_link() {
    let d = Drawn {
        text: "see the docs now".to_owned(),
        runs: vec![(0..4, HighlightStyle::default()), (4..13, HighlightStyle { color: Some(LIGHT.accent_text.into()), ..HighlightStyle::default() })],
        mono: std::iter::once(10..16).collect(),
        links: vec![(4..13, LinkTarget::Href("https://example.com".to_owned()))],
    };
    let word = cut(&d, 8..13);
    assert_eq!(word.text, "docs ");
    assert_eq!(word.runs.len(), 1);
    assert_eq!(word.runs[0].0, 0..5);
    assert_eq!((word.mono.len(), word.mono.first()), (1, Some(&(2..5))));
    assert_eq!(word.links, vec![(0..5, LinkTarget::Href("https://example.com".to_owned()))], "a link split across words stays a link in each");
    let outside = cut(&d, 0..4);
    assert!(outside.links.is_empty() && outside.mono.is_empty(), "a word outside the link and the code carries neither");
}

#[gpui_kit::test]
fn a_formula_block_the_engine_fails_on_shows_its_tex(cx: &mut TestAppContext) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    cx.update(|cx| {
        cx.set_global(MathSource(Arc::new(move |_: &str, _: bool| {
            counted.fetch_add(1, Ordering::SeqCst);
            Err("The formula engine is busy.".to_owned())
        })))
    });
    let (cx, window, _dir) = read_only(cx, vec![note("n1", "$$\nv^2\n$$")]);
    show(cx, &window, "n1");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(drawn_at(cx, "rendered-math-block").is_none() && drawn_at(cx, "rendered-math-formula").is_none(), "no formula box for a formula with no layout");
    assert!(drawn_at(cx, "rendered-row-0").is_some(), "the block still shows, as its TeX");
}

#[gpui_kit::test]
fn the_live_view_draws_a_failed_formula_s_tex_in_the_danger_colour(cx: &mut TestAppContext) {
    let (cx, _window, _dir) = read_only(cx, Vec::new());
    let formulas = Rc::new(Formulas::with_engine(Arc::new(|_: &str, _: bool| Err("This formula needs too much memory.".to_owned()))));
    let note = RenderedNote::new("Big $x$ here".to_owned(), |names| vec![None; names.len()]);
    let block = &note.blocks[0];
    cx.update(|window, cx| formulas.want_block(block, window, cx));
    cx.run_until_parked();
    let live = LiveLook::new(Shown::default(), 0..0, None, Rc::new(std::cell::RefCell::new(Vec::new())));
    let danger: gpui_kit::Hsla = LIGHT.danger.into();
    let at = note.text.find("$x$").expect("the formula");
    let failed = note.look(&LIGHT, None, None).with_math(Some(&formulas));
    let (d, map) = live_drawn(&block.range, &block.inlines, &failed, &live, HighlightStyle::default(), false);
    let shown = map.to_display(at);
    assert!(d.runs.iter().any(|(r, style)| r.contains(&shown) && style.color == Some(danger)), "{:?}", d.runs);
    let (d, _) = live_drawn(&block.range, &block.inlines, &note.look(&LIGHT, None, None), &live, HighlightStyle::default(), false);
    assert!(d.runs.iter().all(|(_, style)| style.color != Some(danger)), "with no failed layout the TeX keeps its colour");
}

#[gpui_kit::test]
fn the_formulas_kept_stop_at_a_bound_and_the_oldest_go_first(cx: &mut TestAppContext) {
    let (cx, _window, _dir) = read_only(cx, Vec::new());
    let formulas = Rc::new(Formulas::with_engine(Arc::new(|_: &str, _: bool| Err("unused".to_owned()))));
    let count = KEPT_FORMULAS + 10;
    let body: String = (0..count).map(|i| format!("$a_{{{i}}}$ ")).collect();
    let note = RenderedNote::new(body, |names| vec![None; names.len()]);
    cx.update(|window, cx| formulas.want_block(&note.blocks[0], window, cx));
    cx.run_until_parked();
    assert_eq!(formulas.kept(), KEPT_FORMULAS);
    assert!(formulas.formula("a_{0}", false).is_none(), "the first formula asked for is the first let go");
    assert!(formulas.formula(&format!("a_{{{}}}", count - 1), false).is_some(), "the newest stays");
}
