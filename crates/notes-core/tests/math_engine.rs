use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use notes_core::math::formula_error_text;
use notes_core::math_engine::{BUSY, CACHE_SIZE, KATEX, KATEX_VERSION, Limits, MEMORY_LIMIT, MHCHEM, MathEngine, MathNode, NodeKind, OPTIONS, TOO_BIG, TOO_SLOW};
use serde_json::Value;
use sha2::{Digest, Sha256};

const FIXTURE: &str = include_str!("fixtures/math.json");

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the math fixture is JSON")
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn texts(node: &MathNode, out: &mut String) {
    if let Some(text) = &node.text {
        out.push_str(text);
    }
    for child in &node.children {
        texts(child, out);
    }
}

fn anchors(node: &MathNode) -> usize {
    usize::from(node.kind == NodeKind::Anchor) + node.children.iter().map(anchors).sum::<usize>()
}

fn depth(node: &MathNode) -> usize {
    1 + node.children.iter().map(depth).max().unwrap_or(0)
}

fn has_class(node: &MathNode, class: &str) -> bool {
    node.classes.iter().any(|c| c == class) || node.children.iter().any(|c| has_class(c, class))
}

#[test]
fn the_embedded_katex_files_are_the_ones_the_fixture_was_made_with() {
    let f = fixture();
    assert_eq!(f["katex"], KATEX_VERSION);
    assert_eq!(f["sha256"]["katex"], hex(KATEX.as_bytes()));
    assert_eq!(f["sha256"]["mhchem"], hex(MHCHEM.as_bytes()));
}

#[test]
fn the_options_are_notes_apps_without_the_output_kind() {
    let mut theirs = fixture()["options"].clone();
    let output = theirs.as_object_mut().and_then(|o| o.remove("output"));
    assert_eq!(output, Some(Value::String("htmlAndMathml".to_owned())));
    let ours: Value = serde_json::from_str(OPTIONS).expect("our options are JSON");
    assert_eq!(ours, theirs);
}

#[test]
fn every_fixture_case_lays_out_and_checks_like_notes_app() {
    let engine = MathEngine::new();
    let f = fixture();
    let cases = f["cases"].as_array().expect("cases");
    assert!(cases.len() > 100, "the fixture has its cases");
    assert!(cases.iter().any(|c| c["layout"]["threw"].is_string()), "some cases throw");
    for case in cases {
        let tex = case["tex"].as_str().expect("tex");
        let display = case["display"].as_bool().expect("display");
        let ours = engine.layout(tex, display);
        let theirs = MathNode::from_json(&case["layout"].to_string());
        assert_eq!(ours.as_deref(), theirs.as_ref(), "{tex:?} display {display} lays out like notes-app");
        assert_eq!(engine.message(tex).as_deref(), case["message"].as_str(), "{tex:?} has notes-app's message");
        assert_eq!(engine.error(tex).as_deref(), case["mathError"].as_str(), "{tex:?} has notes-app's error text");
    }
}

#[test]
fn every_formula_in_notes_apps_sample_notes_is_a_case() {
    let f = fixture();
    let samples: Vec<&str> = f["samples"].as_array().expect("samples").iter().filter_map(Value::as_str).collect();
    assert!(samples.contains(&r"\ce{CH4 + 2O2 -> CO2 + 2H2O}"));
    assert!(samples.contains(&r"d = \tfrac{1}{2} g t^2"));
    let cases: Vec<&str> = f["cases"].as_array().expect("cases").iter().filter_map(|c| c["tex"].as_str()).collect();
    for sample in samples {
        assert!(cases.contains(&sample), "{sample:?} is replayed");
    }
}

#[test]
fn mistakes_read_as_notes_app_words_them() {
    let engine = MathEngine::new();
    assert_eq!(engine.error(r"\fracc{1}{2}").as_deref(), Some(r"Undefined control sequence: \fracc"));
    assert_eq!(
        engine.message(r"\fracc{1}{2}").as_deref(),
        Some("KaTeX parse error: Undefined control sequence: \\fracc at position 1: \\\u{332}f\u{332}r\u{332}a\u{332}c\u{332}c\u{332}{1}{2}")
    );
    assert_eq!(engine.error("x^").as_deref(), Some("Expected group after '^'"));
    assert_eq!(engine.error(r"\left( x").as_deref(), Some(r"Expected '\right', got 'EOF'"));
}

#[test]
fn chemistry_lays_out_with_mhchem() {
    let engine = MathEngine::new();
    let tree = engine.layout(r"\ce{CH4 + 2O2 -> CO2 + 2H2O}", false).expect("a tree");
    let mut text = String::new();
    texts(&tree, &mut text);
    assert!(text.contains("CH") && text.contains("O"), "{text}");
    assert!(engine.error(r"\ce{H2O}").is_none());
}

#[test]
fn empty_tex_has_no_mistake() {
    let engine = MathEngine::new();
    assert_eq!(engine.error(""), None);
    assert_eq!(engine.error(" \n\t "), None);
    assert!(!engine.is_started(), "checking empty TeX never starts the engine");
}

#[test]
fn a_macro_loop_stops_at_max_expand_with_an_error() {
    let engine = MathEngine::new();
    let started = Instant::now();
    let error = engine.error(r"\def\loop{\loop}\loop");
    assert_eq!(error.as_deref(), Some("Too many expansions: infinite loop or need to increase maxExpand setting"));
    let tree = engine.layout(r"\def\loop{\loop}\loop", true).expect("the error is drawn, not thrown");
    assert!(has_class(&tree, "katex-error"));
    assert!(started.elapsed() < Duration::from_secs(5), "it stops quickly");
}

#[test]
fn a_formula_that_throws_does_not_break_the_next() {
    let engine = MathEngine::new();
    let fresh = MathEngine::new().layout(r"\frac{a}{b}", false).expect("a tree");
    assert_eq!(engine.layout(r"\ce{A\bond{x}B}", false).err().as_deref(), Some("MhchemBugT,mhchem bug T. Please report."), "mhchem throws a plain array, kept as its text");
    assert_eq!(engine.error(r"\ce{A\bond{x}B}").as_deref(), Some("MhchemBugT,mhchem bug T. Please report."));
    assert!(engine.error(r"\frac{1}{").is_some());
    let tree = engine.layout(r"\frac{a}{b}", false).expect("the next formula lays out");
    assert_eq!(*tree, *fresh, "the engine is unchanged by the throw");
    assert_eq!(engine.error(r"\frac{a}{b}"), None);
}

#[test]
fn notes_apps_own_tex_mistake_test_holds() {
    let engine = MathEngine::new();
    assert_eq!(engine.error(r"v^2 + \fracc{1}{2}").as_deref(), Some(r"Undefined control sequence: \fracc"));
    assert_eq!(engine.error(r"\frac{1}{").as_deref(), Some("Unexpected end of input in a macro argument, expected '}'"));
}

#[test]
fn deep_formulas_lay_out_like_any_other() {
    let engine = MathEngine::new();
    let fractions = r"\frac{1}{".repeat(30) + "x" + &"}".repeat(30);
    let roots = r"\sqrt{".repeat(30) + "x" + &"}".repeat(30);
    for tex in [fractions, roots] {
        let tree = engine.layout(&tex, true).expect("a deep tree");
        assert!(depth(&tree) > 60, "the tree is as deep as the formula");
        assert!(!has_class(&tree, "katex-error"));
    }
}

#[test]
fn braces_nested_a_thousand_deep_lay_out_and_far_deeper_stop_with_an_error() {
    let engine = MathEngine::new();
    let thousand = "{".repeat(1000) + "x" + &"}".repeat(1000);
    let laid = engine.layout(&thousand, false);
    assert!(laid.is_ok(), "notes-app lays out 1000 nested braces too: {:?}", laid.err());
    let deeper = "{".repeat(20_000) + "x" + &"}".repeat(20_000);
    let overflow = "Maximum call stack size exceeded";
    assert_eq!(engine.layout(&deeper, false).err().as_deref(), Some(overflow), "QuickJS runs out of stack and says so, as V8 does at 2000");
    assert_eq!(engine.error(&deeper).as_deref(), Some(overflow), "in V8's words");
    assert!(engine.layout("x", false).is_ok(), "the engine carries on");
}

#[test]
fn an_engine_that_cannot_load_katex_reports_no_mistakes_and_lays_nothing_out() {
    let engine = MathEngine::with_limits(Limits { memory: 256 << 10, ..Limits::default() });
    assert!(engine.layout("x", false).is_err());
    assert_eq!(engine.error(r"\fracc{1}{2}"), None, "an engine failure is not shown as a mistake in the formula");
    assert!(engine.is_started(), "the engine thread runs");
    let calls = engine.calls();
    assert!(engine.layout("x", false).is_err());
    assert_eq!(engine.calls(), calls + 1, "an engine failure is not cached");
}

#[test]
fn a_formula_whose_check_ran_too_long_is_not_laid_out_again() {
    let engine = MathEngine::with_limits(Limits { time: Duration::from_millis(20), ..Limits::default() });
    let huge: String = (0..4000).map(|n| format!(r"\sqrt{{\frac{{a_{{{n}}}}}{{b}}}} + ")).collect::<String>() + "1";
    assert_eq!(engine.error(&huge).as_deref(), Some(TOO_SLOW));
    let calls = engine.calls();
    assert_eq!(engine.layout(&huge, true).err().as_deref(), Some(TOO_SLOW));
    assert_eq!(engine.calls(), calls, "the layout takes the check's verdict");
    assert!(engine.layout("y", true).is_ok(), "a fast formula still lays out");
}

const SLOW_FORMULAS: usize = 10;

#[test]
fn a_reply_that_waits_behind_slow_formulas_is_not_remembered_as_slow() {
    let time = Duration::from_millis(50);
    let engine = Arc::new(MathEngine::with_limits(Limits { time, memory: MEMORY_LIMIT, grace: time / 2 }));
    let starting = Instant::now();
    while engine.layout("y", false).is_err() {
        assert!(starting.elapsed() < Duration::from_secs(30), "the engine starts before the slow formulas, so none of them waits for it with the fast one");
    }
    let before = engine.calls();
    let answered = Arc::new(AtomicUsize::new(0));
    let slow: Vec<_> = (0..SLOW_FORMULAS)
        .map(|k| {
            let engine = Arc::clone(&engine);
            let answered = Arc::clone(&answered);
            let huge: String = (0..1000).map(|n| format!(r"\frac{{x_{{{k}{n}}}}}{{\sqrt{{y}}}} + ")).collect::<String>() + "1";
            thread::spawn(move || {
                let laid = engine.layout(&huge, true).err();
                answered.fetch_add(1, Ordering::SeqCst);
                laid
            })
        })
        .collect();
    let waiting = Instant::now();
    while engine.calls() < before + SLOW_FORMULAS || answered.load(Ordering::SeqCst) == 0 {
        assert!(waiting.elapsed() < Duration::from_secs(30), "the slow formulas reach the engine and the first one comes back");
        thread::yield_now();
    }
    assert_eq!(engine.layout("x", false).err().as_deref(), Some(BUSY), "the engine was still busy with the slow formulas");
    assert_eq!(engine.error("x"), None, "a busy engine is not a mistake in the formula");
    for waiter in slow {
        assert!(waiter.join().expect("the slow layout returns").is_some());
    }
    let freeing = Instant::now();
    loop {
        let calls = engine.calls();
        let laid = engine.layout("x", false);
        assert_eq!(engine.calls(), calls + 1, "a busy reply is never kept, so every try asks the engine");
        if laid.is_ok() {
            break;
        }
        assert_eq!(laid.err().as_deref(), Some(BUSY));
        assert!(freeing.elapsed() < Duration::from_secs(30), "the formula lays out once the engine is free");
    }
}

#[test]
fn a_formula_that_needs_too_much_memory_is_stopped_and_the_engine_carries_on() {
    let engine = MathEngine::with_limits(Limits { memory: 8 << 20, ..Limits::default() });
    let big: String = (0..4000).map(|n| format!(r"\frac{{x_{{{n}}}}}{{y}} + ")).collect::<String>() + "1";
    assert_eq!(engine.layout(&big, true).err().as_deref(), Some(TOO_BIG));
    assert_eq!(engine.error(&big).as_deref(), Some(TOO_BIG));
    let calls = engine.calls();
    assert_eq!(engine.layout(&big, true).err().as_deref(), Some(TOO_BIG));
    assert_eq!(engine.calls(), calls, "the same formula fails the same way, so it is kept");
    let fresh = MathEngine::new().layout(r"\frac{a}{b}", false).expect("a tree");
    assert_eq!(*engine.layout(r"\frac{a}{b}", false).expect("the engine carries on"), *fresh);
}

#[test]
fn trimming_follows_javascript_whitespace() {
    let engine = MathEngine::new();
    assert_eq!(engine.error("\u{FEFF}"), None);
    assert!(!engine.is_started(), "a byte order mark alone is empty, as in notes-app");
    assert!(engine.layout("x\u{FEFF}", false) == engine.layout("x", false));
    assert!(engine.layout("\u{85}", false).is_ok(), "U+0085 is not JavaScript whitespace, so it is laid out");
}

#[test]
fn lone_surrogates_in_katex_output_become_replacement_characters() {
    let engine = MathEngine::new();
    let tree = engine.layout("\\left\u{1F600} x \\right)", false).expect("the error span is drawn");
    assert!(has_class(&tree, "katex-error"));
    let message = engine.message(&(r"\fracc{1} ".to_owned() + &"\u{1D465}".repeat(12))).expect("a message");
    assert!(message.starts_with(r"KaTeX parse error: Undefined control sequence: \fracc"), "{message}");
    assert_eq!(engine.error(&(r"\fracc{1} ".to_owned() + &"\u{1D465}".repeat(12))).as_deref(), Some(r"Undefined control sequence: \fracc"));
}

#[test]
fn empty_tex_lays_out_katexs_empty_tree() {
    let engine = MathEngine::new();
    let tree = engine.layout("   ", true).expect("an empty tree");
    let mut text = String::new();
    texts(&tree, &mut text);
    assert_eq!(text, "", "the editor shows its own Empty formula text instead, as notes-app's renderMath does");
}

#[test]
fn href_under_trust_false_is_drawn_as_notes_app_draws_it() {
    let engine = MathEngine::new();
    let f = fixture();
    let case = f["cases"].as_array().expect("cases").iter().find(|c| c["tex"] == r"\href{https://example.com}{link}").expect("the href case");
    let theirs = MathNode::from_json(&case["layout"].to_string()).expect("a tree");
    let ours = engine.layout(r"\href{https://example.com}{link}", false).expect("a tree");
    assert_eq!(*ours, theirs);
    assert_eq!(engine.error(r"\href{https://example.com}{link}"), case["mathError"].as_str().map(str::to_owned));
    assert_eq!(anchors(&ours), 0, "no link is made");
}

#[test]
fn the_engine_starts_only_on_first_use() {
    let engine = MathEngine::new();
    assert!(!engine.is_started());
    assert_eq!(engine.calls(), 0);
    assert!(engine.layout("x", false).is_ok());
    assert!(engine.is_started());
}

#[test]
fn the_cache_returns_the_same_tree_without_calling_the_engine() {
    let engine = MathEngine::new();
    let first = engine.layout(r"\sqrt{2}", true).expect("a tree");
    let calls = engine.calls();
    let again = engine.layout(r"  \sqrt{2} ", true).expect("a tree");
    assert!(Arc::ptr_eq(&first, &again), "the same tree comes back");
    assert_eq!(engine.calls(), calls, "the engine was not asked again");
    let inline = engine.layout(r"\sqrt{2}", false).expect("a tree");
    assert_eq!(engine.calls(), calls + 1, "display and inline are cached apart");
    assert_ne!(*first, *inline);
}

#[test]
fn a_tree_that_is_used_again_stays_in_the_cache() {
    let engine = MathEngine::new();
    assert!(engine.layout("a", false).is_ok());
    for n in 0..CACHE_SIZE - 1 {
        assert!(engine.layout(&format!("y_{{{n}}}"), false).is_ok());
    }
    assert!(engine.layout("a", false).is_ok());
    assert!(engine.layout("b", false).is_ok());
    let calls = engine.calls();
    assert!(engine.layout("a", false).is_ok());
    assert_eq!(engine.calls(), calls, "the tree used last is kept");
}

#[test]
fn a_tree_that_cannot_be_read_is_refused() {
    assert!(MathNode::from_json("not json").is_err());
    assert!(MathNode::from_json(r#"{"nodes":[]}"#).is_err());
    assert!(MathNode::from_json(r#"{"nodes":[{"kind":"span","children":[0]}]}"#).is_err(), "a node cannot hold itself");
    assert!(MathNode::from_json(r#"{"nodes":[{"kind":"span","children":[]},{"kind":"span","children":[]}]}"#).is_err(), "every node belongs to the tree");
    assert!(MathNode::from_json(r#"{"nodes":[{"kind":"span","children":[],"extra":1}]}"#).is_err(), "unknown fields are refused");
    assert!(MathNode::from_json("{}").is_err(), "a reply needs nodes or a throw");
    assert!(MathNode::from_json(r#"{"nodes":[{"kind":"span","children":[5]}]}"#).is_err(), "a child past the end is refused");
    assert!(MathNode::from_json(r#"{"nodes":[{"kind":"span","children":[1,1]},{"kind":"span","children":[]}]}"#).is_err(), "a child cannot be used twice");
    assert!(MathNode::from_json(r#"{"nodes":[{"kind":"span","children":[1]},{"kind":"span","children":[0]}]}"#).is_err(), "a child cannot point back up the tree");
    assert_eq!(MathNode::from_json(r#"{"threw":"boom"}"#), Err("boom".to_owned()));
}

#[test]
fn the_cache_keeps_at_most_its_size() {
    let engine = MathEngine::new();
    for n in 0..CACHE_SIZE + 10 {
        assert!(engine.layout(&format!("x_{{{n}}}"), false).is_ok());
    }
    assert_eq!(engine.cached(), CACHE_SIZE);
    let calls = engine.calls();
    assert!(engine.layout("x_{0}", false).is_ok());
    assert_eq!(engine.calls(), calls + 1, "the oldest tree was dropped");
}

#[test]
fn the_shared_engine_is_one_engine() {
    assert!(std::ptr::eq(MathEngine::shared(), MathEngine::shared()));
}

#[test]
fn error_text_is_the_ported_formula_error_text() {
    let engine = MathEngine::new();
    for tex in [r"\fracc{1}{2}", r"\frac{1}{", "x^", r"\ce{H2O"] {
        let message = engine.message(tex).expect("a message");
        assert_eq!(engine.error(tex), Some(formula_error_text(&message)));
    }
}

#[test]
fn a_formula_that_runs_too_long_is_stopped_once_and_remembered() {
    let engine = MathEngine::with_limits(Limits { time: Duration::from_millis(20), ..Limits::default() });
    let huge: String = (0..4000).map(|n| format!(r"\frac{{x_{{{n}}}}}{{\sqrt{{y_{{{n}}}}}}} + ")).collect::<String>() + "1";
    let first = engine.layout(&huge, true);
    assert_eq!(first.as_deref().err().map(String::as_str), Some(TOO_SLOW));
    let calls = engine.calls();
    assert_eq!(engine.layout(&huge, true).err().as_deref(), Some(TOO_SLOW));
    assert_eq!(engine.calls(), calls, "the slow formula is not laid out again on every repaint");
    assert_eq!(engine.error(&huge).as_deref(), Some(TOO_SLOW), "the check takes the layout's verdict");
    assert_eq!(engine.layout(&huge, false).err().as_deref(), Some(TOO_SLOW), "and so does the inline layout");
    assert_eq!(engine.calls(), calls, "without running the formula again");
    let fresh = MathEngine::new().layout("x", false).expect("a tree");
    assert_eq!(*engine.layout("x", false).expect("the engine carries on"), *fresh);
}
