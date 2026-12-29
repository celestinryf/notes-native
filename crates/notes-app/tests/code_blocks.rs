use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::base::input::{HighlightStyleResolver, Rope};
use gpui_kit::component::highlighter::SyntaxHighlighter;
use gpui_kit::{Bounds, Entity, HighlightStyle, Modifiers, Pixels, TestAppContext, VisualTestContext, px, size};
use notes_app::code_blocks::{Budgets, Change, CodeBlocks, CodeText, DRAWN_PART_MAX, EDIT_INLINE_MAX, FIRST_INLINE_MAX, KEPT_COLOURS, carried, change_between, code_at};
use notes_app::commands::commands;
use notes_app::copy_button::{COPY_CONFIRM, CopyState};
use notes_app::editor::NoteView;
use notes_app::highlight::{GRAMMARS, Look as Ink, PARSE_PAUSE, Syntax, Tint, Tinted, grammar_for_fence, highlighter_factory, load_grammars, tints_of};
use notes_app::library::{OpenLibrary, open};
use notes_app::live::LiveNote;
use notes_app::rendered::{CodeLook, LiveLook, RenderedNote, code_runs, live_drawn};
use notes_app::theme::{DARK, LIGHT, Theme};
use notes_app::window::NotesWindow;
use notes_core::live_marks::Shown;
use notes_core::markdown::{Block, BlockKind, parse};
use notes_core::store::Store;
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;

const SAMPLES: [(&str, &str); 21] = [
    ("markdown", "# Café\n\n- [x] done **bold** _soft_ ~~gone~~\n\n> quoted `code`\n"),
    ("javascript", "// Café\nconst loop = { name: 'North', gain: 640, open: true };\nexport function f(a) { return a + 1; }\n"),
    ("typescript", "/* Café\n   two lines */\ninterface A { n: number }\nconst a: A = { n: 1 };\n"),
    ("json", "{ \"café\": [1, 2.5, true, null], \"b\": \"x\" }\n"),
    ("python", "# Café\ndef f(a: int) -> str:\n    \"\"\"Doc\n    string\"\"\"\n    return f\"{a}\" if a > 1 else None\n"),
    ("yaml", "# Café\nname: trail\nlist:\n  - 1\n  - true\n"),
    ("toml", "# Café\n[package]\nname = \"notes\"\nyear = 2026\n"),
    ("bash", "# Café\nfor f in *.md; do\n  echo \"$f\" | wc -l\ndone\n"),
    ("css", "/* Café */\n.note { color: #fff; margin: 4px; }\n"),
    ("html", "<!-- Café -->\n<p class=\"a\">Hi <b>you</b></p>\n<script>const a = 1;</script>\n"),
    ("sql", "-- Café\nSELECT id, name FROM notes WHERE id = 4 AND name = 'x';\n"),
    ("lua", "-- Café\nlocal function f(a) return a .. \"x\" end\nprint(f(1))\n"),
    ("ruby", "# Café\nclass A\n  def f(a) = \"#{a}\"\nend\n"),
    ("go", "// Café\npackage main\n\nfunc f(a int) string { return \"x\" }\n"),
    ("rust", "// Café\nfn f(a: u32) -> String {\n    let s = \"x\";\n    format!(\"{s}{a}\")\n}\n"),
    ("c", "/* Café */\n#include <stdio.h>\nint main(void) { return printf(\"%d\", 42); }\n"),
    ("cpp", "// Café\ntemplate <typename T> class A { public: T n = 1; };\n"),
    ("java", "// Café\npublic class A { private int n = 1; String f() { return \"x\"; } }\n"),
    ("csharp", "// Café\npublic class A { public int N { get; set; } = 1; string F() => \"x\"; }\n"),
    ("kotlin", "// Café\nfun f(a: Int): String = \"x$a\"\nval n = 1\n"),
    ("swift", "// Café\nfunc f(_ a: Int) -> String { return \"x\\(a)\" }\nlet n = 1\n"),
];

fn sample(grammar: &str) -> &'static str {
    SAMPLES.iter().find(|(name, _)| *name == grammar).map(|(_, code)| *code).expect("a sample")
}

fn note(id: &str, title: &str, body: &str) -> Value {
    json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60_000, "updatedAt": NOW - 5_000 })
}

fn writable(dir: &std::path::Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

struct Opened<'a> {
    cx: &'a mut VisualTestContext,
    window: Entity<NotesWindow>,
    _dir: tempfile::TempDir,
}

fn start<'a>(cx: &'a mut TestAppContext, notes: &[(&str, &str)], can_write: bool) -> Opened<'a> {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    let notes: Vec<Value> = notes.iter().map(|(id, body)| note(id, id, body)).collect();
    write(dir.path(), &json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": notes }));
    let opened = if can_write { writable(dir.path()) } else { open_at(dir.path(), NOW) };
    let (window, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    Opened { cx, window, _dir: dir }
}

impl Opened<'_> {
    fn show(&mut self, id: &str) {
        self.window.update_in(self.cx, |w, window, cx| w.open_note(id, false, window, cx));
    }

    fn view(&mut self) -> Entity<NoteView> {
        self.window.read_with(self.cx, |w, _| w.note_view().clone())
    }

    fn live(&mut self) -> Entity<LiveNote> {
        self.view().read_with(self.cx, |v, _| v.live_note().cloned()).expect("the note opens to be written in")
    }

    fn code(&mut self) -> Entity<CodeBlocks> {
        self.view().read_with(self.cx, |v, _| v.code_blocks().clone())
    }

    fn parses(&mut self) -> usize {
        self.code().read_with(self.cx, |code, _| code.parses())
    }

    fn caret(&mut self, range: Range<usize>) {
        self.live().update_in(self.cx, |live, window, cx| {
            live.focus(window, cx);
            live.set_selection(range, cx);
        });
        self.cx.run_until_parked();
    }

    fn bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        self.cx.debug_bounds(selector.to_owned().leak())
    }

    fn hover(&mut self, selector: &str) {
        let at = self.bounds(selector).expect("drawn").center();
        self.cx.simulate_mouse_move(at, None, Modifiers::default());
        self.cx.run_until_parked();
    }

    fn click(&mut self, selector: &str) {
        let at = self.bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn")).center();
        self.cx.simulate_click(at, Modifiers::default());
        self.cx.run_until_parked();
    }

    fn wait(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    fn clipboard(&mut self) -> Option<String> {
        self.cx.read_from_clipboard().and_then(|item| item.text())
    }

    fn settled(&mut self, at: usize, info: &str, code: &str) -> Vec<Tinted> {
        for _ in 0..3 {
            self.tints(at, info, code);
            self.cx.run_until_parked();
        }
        assert!(!self.code().read_with(self.cx, |code, _| code.is_parsing()));
        self.tints(at, info, code)
    }

    fn tints(&mut self, at: usize, info: &str, code: &str) -> Vec<Tinted> {
        self.code().update(self.cx, |blocks, cx| blocks.tints(at, info, code, cx)).to_vec()
    }
}

fn fresh(grammar: &str, code: &str) -> Vec<Tinted> {
    load_grammars();
    let mut highlighter = SyntaxHighlighter::new(grammar);
    highlighter.update(None, &Rope::from(code), None);
    tints_of(&highlighter, code)
}

fn styled_bytes(len: usize, runs: &[(Range<usize>, HighlightStyle)]) -> Vec<HighlightStyle> {
    let mut out = vec![HighlightStyle::default(); len];
    for (range, style) in runs {
        out[range.clone()].fill(*style);
    }
    out
}

fn first_fence(blocks: &[Block]) -> Block {
    let mut found = None;
    for block in blocks {
        block.walk(&mut |b| {
            if found.is_none() && matches!(b.kind, BlockKind::CodeFence { .. }) {
                found = Some(b.clone());
            }
        });
    }
    found.expect("a code block")
}

fn code_text(note: &str) -> CodeText {
    CodeText::of(note, &first_fence(&parse(note)))
}

fn parsed_code(note: &str) -> String {
    let block = first_fence(&parse(note));
    code_at(std::slice::from_ref(&block), block.range.start).expect("the code")
}

#[test]
fn the_first_word_after_the_fence_names_the_grammar_in_any_case() {
    for (info, grammar) in [
        ("js", "javascript"),
        ("JS", "javascript"),
        ("jsx", "javascript"),
        ("ts", "typescript"),
        ("tsx", "tsx"),
        ("py", "python"),
        ("Python3", "python"),
        ("rs", "rust"),
        ("sh", "bash"),
        ("Shell", "bash"),
        ("zsh", "bash"),
        ("yml", "yaml"),
        ("c++", "cpp"),
        ("C#", "csharp"),
        ("cs", "csharp"),
        ("golang", "go"),
        ("kt", "kotlin"),
        ("rb", "ruby"),
        ("htm", "html"),
        ("md", "markdown"),
        ("  rust title=\"main.rs\" hl_lines=3", "rust"),
        ("rust,no_run", "rust"),
        ("js{1,3}", "javascript"),
    ] {
        assert_eq!(grammar_for_fence(info), Some(grammar), "{info}");
    }
    for (language, grammar) in GRAMMARS {
        assert_eq!(grammar_for_fence(language), Some(grammar), "{language} by its own name");
        assert_eq!(grammar_for_fence(grammar), Some(grammar), "{grammar} by its grammar");
    }
    for info in ["", "   ", "text", "mermaid", "latex", "powershell", "scss", "{.python}", ",js", "notalanguage js"] {
        assert_eq!(grammar_for_fence(info), None, "{info:?} stays plain");
    }
}

#[gpui_kit::test]
fn a_block_has_the_colours_of_the_source_view_for_every_grammar_in_both_themes(cx: &mut TestAppContext) {
    let mut o = start(cx, &[("n1", "text")], true);
    o.show("n1");
    o.cx.run_until_parked();
    assert_eq!(SAMPLES.map(|(grammar, _)| grammar).to_vec(), GRAMMARS.map(|(_, grammar)| grammar).to_vec(), "a sample for each");
    for (grammar, code) in SAMPLES {
        let tints = o.settled(0, grammar, code);
        assert!(!tints.is_empty(), "{grammar} has colours");
        let source = o.view().read_with(o.cx, |v, _| v.source().clone());
        let rope = Rope::from(code);
        let highlighter = source.update_in(o.cx, |_, window, cx| {
            let mut highlighter = highlighter_factory()(grammar).expect("the source view has the grammar");
            highlighter.update(None, &rope, false, window, cx);
            highlighter
        });
        o.cx.run_until_parked();
        for theme in [&LIGHT, &DARK] {
            let syntax = Syntax::of(theme);
            let resolver: &dyn HighlightStyleResolver = &syntax;
            let expected = styled_bytes(code.len(), &highlighter.styles(&(0..code.len()), resolver));
            assert_eq!(styled_bytes(code.len(), &code_runs(&tints, theme)), expected, "{grammar}");
        }
    }
}

#[gpui_kit::test]
fn one_parser_used_for_many_blocks_gives_each_the_colours_of_a_fresh_parse(cx: &mut TestAppContext) {
    let mut o = start(cx, &[("n1", "text")], true);
    o.show("n1");
    o.cx.run_until_parked();
    let codes = ["fn a() {}", "\"open string", "let x = 1; // note", "", "struct A { b: u8 }\n\n", "/* open", "fn a() { \"x\" }", "é = \"é\"", "}"];
    for (n, (grammar, code)) in ["rust", "javascript"].into_iter().flat_map(|grammar| codes.map(|code| (grammar, code))).cycle().take(codes.len() * 6).enumerate() {
        let code = format!("{code}{}", " ".repeat(n / codes.len()));
        let expected = if code.trim().is_empty() { Vec::new() } else { fresh(grammar, &code) };
        assert_eq!(o.settled(n * 100, grammar, &code), expected, "{grammar} {code:?}");
    }
}

#[test]
fn every_macro_of_a_long_rust_block_is_coloured_as_in_the_source_view() {
    let code = "    println!(\"{}\", trail.name);\n".repeat(1_500);
    let tints = fresh("rust", &code);
    let syntax = Syntax::of(&LIGHT);
    let mut source = SyntaxHighlighter::new("rust");
    source.update(None, &Rope::from(code.as_str()), None);
    let drawn = styled_bytes(code.len(), &code_runs(&tints, &LIGHT));
    let line = code.len() / 1_500;
    let last = code.len() - line..code.len();
    for _ in 0..3 {
        source.styles(&last, &syntax);
    }
    let mut expected = vec![HighlightStyle::default(); code.len()];
    for (range, style) in source.styles(&last, &syntax) {
        expected[range].fill(style);
    }
    assert_eq!(drawn[last.clone()], expected[last]);
    assert_eq!(drawn[..line], drawn[code.len() - line..], "the last line looks like the first");
}

#[gpui_kit::test]
fn an_early_block_of_a_long_list_keeps_its_colours_while_it_is_edited(cx: &mut TestAppContext) {
    let list: String = (0..90).map(|n| format!("- step {n}\n\n  ```rust\n  let n{n} = {n};\n  ```\n\n")).collect();
    let mut o = start(cx, &[("n1", &list)], true);
    o.show("n1");
    o.cx.run_until_parked();
    assert_eq!(o.parses(), 90, "one list is one row");
    let at = list.find("let n0 = 0;").expect("the first block") + "let n0 = 0;".len();
    o.caret(at..at);
    o.cx.simulate_keystrokes("a");
    let shown = colours_drawn(&mut o, &LIGHT);
    assert_eq!(shown[0], inked(&[("let", Ink::Keyword)], &LIGHT)[0]);
    o.wait(PARSE_PAUSE);
    assert_eq!(o.parses(), 91);
    assert!(!o.code().read_with(o.cx, |code, _| code.is_parsing()));
}

#[gpui_kit::test]
fn a_frame_that_spent_its_budget_leaves_the_other_blocks_to_the_next(cx: &mut TestAppContext) {
    let list: String = (0..40).map(|n| format!("- step {n}\n\n  ```js\n  let n{n} = {n};\n  ```\n\n")).collect();
    let mut o = start(cx, &[("n1", &list), ("n2", "text")], true);
    o.show("n2");
    o.cx.run_until_parked();
    o.settled(0, "js", "let warm = 1;");
    let warm = o.parses();
    o.code().update(o.cx, |code, _| code.set_budgets(Budgets { first: Duration::from_nanos(1), edit: Duration::MAX }));
    let block = parse(&list).remove(0);
    let one_frame = o.code().update(o.cx, |code, cx| {
        code.begin_frame();
        assert_eq!(code.blocks_in(&block, Some(&list), cx).len(), 40);
        code.parses()
    });
    assert_eq!(one_frame - warm, 1, "one block a frame, not the whole list");
    o.show("n1");
    o.cx.run_until_parked();
    assert!(o.code().read_with(o.cx, |code, _| code.kept() == 41 && !code.is_parsing()), "the rest follow, beside the first one");
}

#[gpui_kit::test]
fn going_back_to_the_old_code_drops_the_parse_of_the_new(cx: &mut TestAppContext) {
    let mut o = start(cx, &[("n1", "text")], true);
    o.show("n1");
    o.cx.run_until_parked();
    let old = long_js(1_000);
    o.settled(0, "js", &old);
    o.tints(0, "js", &format!("{old}x"));
    assert!(o.code().read_with(o.cx, |code, _| code.is_parsing()));
    o.tints(0, "js", &old);
    assert!(!o.code().read_with(o.cx, |code, _| code.is_parsing()));
}

#[gpui_kit::test]
fn one_very_long_line_is_drawn_with_a_bounded_number_of_colours(cx: &mut TestAppContext) {
    let body = format!("```js\n{}\n```\n\nend", "a=1;".repeat(20_000));
    let mut o = start(cx, &[("n1", &body)], true);
    o.show("n1");
    o.cx.run_until_parked();
    let count = words_coloured(&mut o, &body, true).len();
    assert_eq!(count, DRAWN_PART_MAX);
}

#[test]
fn the_code_of_a_block_is_its_lines_without_the_fence_or_what_holds_it() {
    for (note, code) in [
        ("```js\na\n  b\n```", "a\n  b"),
        ("before\n\n~~~py title\nx = 1\n\n~~~\nafter", "x = 1\n"),
        ("```js\r\na\r\n\tb\r\n```\r\nafter", "a\n\tb"),
        ("```js\nopen\nto the end", "open\nto the end"),
        ("```js\n```", ""),
        ("```js", ""),
        ("```js\n\n```", ""),
        ("> ```js\n> a\n>  b\n>\n> c\n> ```", "a\n b\n\nc"),
        ("- item\n\n  ```js\n  a\n    b\n  ```", "a\n  b"),
        ("- ```js\n  a\n  ```", "a"),
        ("1. > ```js\n   > a\n   >   b\n   > ```", "a\n  b"),
        ("```js\n\ta\n```", "\ta"),
        ("```js\nlet é = '日本';\n```", "let é = '日本';"),
    ] {
        assert_eq!(code_text(note).code, code, "{note:?}");
        assert_eq!(parsed_code(note), code, "the parser agrees for {note:?}");
    }
}

fn whole(code: &str) -> Vec<Tinted> {
    let tint = Tint { color: Some(Ink::Comment), italic: true, ..Tint::default() };
    vec![Tinted { range: 0..code.len(), tint }]
}

#[test]
fn a_colour_over_many_lines_skips_the_marks_in_front_of_each() {
    let note = "> ```js\n> /* a\n> b */\n> ```";
    let text = code_text(note);
    let placed: Vec<&str> = text.placed(&whole(&text.code)).iter().map(|t| &note[t.range.clone()]).collect();
    assert_eq!(placed, ["/* a", "b */"]);
    let plain = "```js\n/* a\nb */\n```";
    let text = code_text(plain);
    let placed: Vec<&str> = text.placed(&whole(&text.code)).iter().map(|t| &plain[t.range.clone()]).collect();
    assert_eq!(placed, ["/* a\nb */"], "one piece where nothing stands in front");
    let windows = "```js\r\n/* a\r\nb */\r\n```";
    let text = code_text(windows);
    let placed: Vec<&str> = text.placed(&whole(&text.code)).iter().map(|t| &windows[t.range.clone()]).collect();
    assert_eq!(placed, ["/* a", "b */"]);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, rng_seed: RngSeed::Fixed(190), failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn every_character_of_the_code_maps_to_the_same_one_in_the_note(
        lines in prop::collection::vec("[a-cé日 \t>]{0,6}", 0..6),
        holder in prop::sample::select(vec!["", "> ", "- ", "> > ", "1. "]),
        crlf in any::<bool>(),
    ) {
        let rest: String = holder.chars().map(|c| if c == '>' { '>' } else { ' ' }).collect();
        let mut note = format!("{holder}```js\n");
        for line in &lines {
            note.push_str(&format!("{rest}{line}\n"));
        }
        note.push_str(&format!("{rest}```"));
        let note = if crlf { note.replace('\n', "\r\n") } else { note };
        let text = code_text(&note);
        for (at, c) in text.code.char_indices().filter(|(_, c)| *c != '\n') {
            let one = [Tinted { range: at..at + c.len_utf8(), tint: Tint { strike: true, ..Tint::default() } }];
            let placed = text.placed(&one);
            prop_assert_eq!(placed.len(), 1);
            prop_assert_eq!(&note[placed[0].range.clone()], &text.code[at..at + c.len_utf8()]);
        }
        let in_quote = holder.contains('>');
        let trimmed = |code: &str| if in_quote { code.trim_end_matches('\n').to_owned() } else { code.to_owned() };
        prop_assert_eq!(trimmed(&text.code), trimmed(&parsed_code(&note)));
    }

    #[test]
    fn a_change_found_between_two_texts_turns_one_into_the_other(old in "[abé日\n]{0,12}", new in "[abé日\n]{0,12}") {
        let Change { range, len } = change_between(&old, &new);
        let middle = &new[range.start..range.start + len];
        prop_assert_eq!(format!("{}{middle}{}", &old[..range.start], &old[range.end..]), new);
    }

    #[test]
    fn colours_carried_over_a_change_keep_their_text_and_stay_in_order(
        old in "[abé日\n]{1,16}",
        new in "[abé日\n]{0,16}",
        cuts in prop::collection::vec(0usize..17, 2..8),
    ) {
        let mut cuts: Vec<usize> = cuts.into_iter().map(|c| old.char_indices().map(|(i, _)| i).nth(c).unwrap_or(old.len())).collect();
        cuts.sort_unstable();
        cuts.dedup();
        let tints: Vec<Tinted> = cuts.windows(2).map(|w| Tinted { range: w[0]..w[1], tint: Tint { italic: true, ..Tint::default() } }).collect();
        let change = change_between(&old, &new);
        let kept = carried(&tints, &change);
        let mut last = 0;
        for t in &kept {
            prop_assert!(last <= t.range.start && t.range.start < t.range.end && t.range.end <= new.len());
            prop_assert!(new.is_char_boundary(t.range.start) && new.is_char_boundary(t.range.end));
            last = t.range.end;
        }
        for t in tints.iter().filter(|t| t.range.end <= change.range.start || t.range.start >= change.range.end) {
            prop_assert!(kept.iter().any(|k| new[k.range.clone()] == old[t.range.clone()]), "{t:?} is outside the change and stays");
        }
    }
}

fn js_note(blocks: usize) -> String {
    (0..blocks).map(|n| format!("Step {n}\n\n```js\nconst n{n} = {n};\n```\n\n")).collect()
}

#[gpui_kit::test]
fn opening_scrolling_and_typing_elsewhere_parse_each_block_once(cx: &mut TestAppContext) {
    let body = format!("top\n\n{}", js_note(60));
    let mut o = start(cx, &[("n1", &body), ("n2", "other")], true);
    o.show("n1");
    o.cx.run_until_parked();
    let shown = o.parses();
    assert!(shown > 0 && shown < 60, "only the blocks near the view are parsed: {shown}");
    o.live().update(o.cx, |live, cx| live.scroll_to_end(cx));
    o.cx.run_until_parked();
    let ends = o.parses();
    assert!(ends > shown);
    o.caret(0..0);
    o.live().update(o.cx, |live, _| live.scroll_to_caret());
    o.cx.run_until_parked();
    assert_eq!(o.parses(), ends, "scrolling back parses nothing again");
    for key in ["a", "b", "enter", "c", "backspace"] {
        o.cx.simulate_keystrokes(key);
        o.cx.run_until_parked();
    }
    assert_eq!(o.parses(), ends, "typing above the blocks moves them and parses nothing again");
    o.show("n2");
    o.cx.run_until_parked();
    o.show("n1");
    o.cx.run_until_parked();
    assert_eq!(o.parses(), o.code().read_with(o.cx, |code, _| code.kept()), "coming back to the note parses no block a second time");
}

#[gpui_kit::test]
fn the_same_code_in_two_blocks_is_parsed_once(cx: &mut TestAppContext) {
    let mut o = start(cx, &[("n1", "```js\nlet a = 1;\n```\n\n```JavaScript title\nlet a = 1;\n```\n\n> ```js\n> let a = 1;\n> ```\n\nend")], true);
    o.show("n1");
    o.cx.run_until_parked();
    assert_eq!(o.parses(), 1);
}

#[gpui_kit::test]
fn a_block_with_no_code_no_language_or_an_unknown_one_is_not_parsed(cx: &mut TestAppContext) {
    let body = "```js\n```\n\n```js\n\n   \n```\n\n```\nlet a;\n```\n\n```mermaid\ngraph\n```\n\n    indented\n\n```js";
    let mut o = start(cx, &[("n1", body)], true);
    o.show("n1");
    o.cx.run_until_parked();
    assert_eq!(o.parses(), 0);
    assert!(o.code().read_with(o.cx, |code, _| code.kept() == 0 && !code.is_parsing()));
    assert!(o.bounds("rendered-code").is_some());
}

fn colours_drawn(o: &mut Opened, theme: &'static Theme) -> Vec<(String, HighlightStyle)> {
    let text = o.live().read_with(o.cx, |live, _| live.text().to_owned());
    let rendered = RenderedNote::new(text.clone(), |names| vec![None; names.len()]);
    let block = first_fence(&rendered.blocks);
    let code = CodeLook { blocks: o.code().update(o.cx, |code, cx| code.blocks_in(&block, Some(&text), cx)), copy: std::rc::Rc::new(|_, _, _| {}), held: o.code() };
    let live = LiveLook::new(Shown::default(), 0..0, None, std::rc::Rc::default());
    live.cover(&text, &block);
    let look = rendered.look(theme, None, None).with_code(Some(&code));
    let (drawn, _) = live_drawn(&block.range, &[], &look, &live, HighlightStyle::default(), true);
    drawn.runs.into_iter().map(|(range, style)| (drawn.text[range].to_owned(), style)).filter(|(_, style)| *style != HighlightStyle::default()).collect()
}

fn inked(words: &[(&str, Ink)], theme: &Theme) -> Vec<(String, HighlightStyle)> {
    words.iter().map(|(word, ink)| ((*word).to_owned(), Syntax::of(theme).look(*ink))).collect()
}

#[gpui_kit::test]
fn a_new_theme_gives_new_colours_without_a_new_parse(cx: &mut TestAppContext) {
    let mut o = start(cx, &[("n1", "```js\nlet a = 1;\n```\n\nend")], true);
    o.show("n1");
    o.cx.run_until_parked();
    let words = [("let", Ink::Keyword), ("=", Ink::Punct), ("1", Ink::Atom), (";", Ink::Punct)];
    assert_eq!(colours_drawn(&mut o, &LIGHT), inked(&words, &LIGHT));
    let parses = o.parses();
    for appearance in [gpui_kit::WindowAppearance::Dark, gpui_kit::WindowAppearance::Light] {
        o.window.update(o.cx, |w, cx| w.follow_appearance(appearance, cx));
        o.cx.run_until_parked();
    }
    assert_eq!(colours_drawn(&mut o, &DARK), inked(&words, &DARK));
    assert_eq!(o.parses(), parses);
}

#[gpui_kit::test]
fn typing_in_a_block_colours_it_at_once(cx: &mut TestAppContext) {
    let mut o = start(cx, &[("n1", "```js\nlet a = 1;\n```\n\nend")], true);
    o.code().update(o.cx, |code, _| code.set_budgets(Budgets { first: Duration::MAX, edit: Duration::MAX }));
    o.show("n1");
    o.cx.run_until_parked();
    o.caret(16..16);
    for key in ["enter", "/", "/", "h", "i"] {
        o.cx.simulate_keystrokes(key);
        o.cx.run_until_parked();
    }
    assert!(!o.code().read_with(o.cx, |code, _| code.is_parsing()), "no wait for a small block");
    assert_eq!(o.live().read_with(o.cx, |live, _| live.text().to_owned()), "```js\nlet a = 1;\n//hi\n```\n\nend");
    let words = [("let", Ink::Keyword), ("=", Ink::Punct), ("1", Ink::Atom), (";", Ink::Punct), ("//hi", Ink::Comment)];
    assert_eq!(colours_drawn(&mut o, &LIGHT), inked(&words, &LIGHT));
}

#[gpui_kit::test]
fn a_parse_over_its_budget_goes_on_elsewhere_and_ends_with_the_same_colours(cx: &mut TestAppContext) {
    let mut o = start(cx, &[("n1", "text")], true);
    o.code().update(o.cx, |code, _| code.set_budgets(Budgets { first: Duration::ZERO, edit: Duration::ZERO }));
    o.show("n1");
    o.cx.run_until_parked();
    let old = long_js(FIRST_INLINE_MAX / 40);
    assert!(old.len() <= FIRST_INLINE_MAX);
    assert!(o.tints(0, "js", "a").is_empty());
    o.cx.run_until_parked();
    assert!(o.tints(0, "js", &old).is_empty(), "no time to parse at once");
    assert_eq!(o.settled(0, "js", &old), fresh("javascript", &old));
    let new = format!("/* {old}");
    let shown = o.tints(0, "js", &new);
    assert_eq!(&new[shown[0].range.clone()], "const", "the colours it had stay until the new ones come");
    o.wait(PARSE_PAUSE);
    assert_eq!(o.tints(0, "js", &new), fresh("javascript", &new));
    assert_eq!(o.settled(1, "js", "let after = 1;"), fresh("javascript", "let after = 1;"), "the parser is clean after a stop");
}

fn long_js(lines: usize) -> String {
    (0..lines).map(|n| format!("const n{n} = \"é{n}\";\n")).collect()
}

#[gpui_kit::test]
fn a_large_block_is_plain_first_and_nothing_moves_when_its_colours_come(cx: &mut TestAppContext) {
    let code = long_js(400);
    assert!(code.len() > FIRST_INLINE_MAX);
    let body = format!("```js\n{code}```\n\nend");
    let mut o = start(cx, &[("n1", &body)], true);
    o.show("n1");
    let live = o.live();
    let code_blocks = o.code();
    live.update_in(o.cx, |_, window, _| window.refresh());
    o.cx.update(|window, cx| window.draw(cx).clear(cx));
    let plain = o.bounds("rendered-code").expect("the block is drawn at once");
    let (parsing, tints) = code_blocks.update(o.cx, |blocks, cx| (blocks.is_parsing(), blocks.tints(0, "js", code.trim_end(), cx)));
    assert!(parsing && tints.is_empty(), "plain while the parse runs elsewhere");
    o.cx.run_until_parked();
    let tints = o.tints(0, "js", code.trim_end());
    assert_eq!(tints, fresh("javascript", code.trim_end()));
    assert_eq!(o.bounds("rendered-code"), Some(plain), "the block keeps its place and size");
}

#[gpui_kit::test]
fn a_block_edited_while_its_parse_runs_never_shows_the_old_result(cx: &mut TestAppContext) {
    let mut o = start(cx, &[("n1", "text")], true);
    o.show("n1");
    o.cx.run_until_parked();
    let old = format!("/* {}", long_js(1_000));
    let new = format!("{old}*/ let end = 1;");
    assert!(new.len() > EDIT_INLINE_MAX);
    assert!(o.tints(0, "js", &old).is_empty(), "the first parse runs elsewhere");
    assert!(o.tints(0, "js", &new).is_empty(), "the edit comes before it is done");
    o.cx.run_until_parked();
    assert!(o.tints(0, "js", &new).is_empty(), "the old parse is dropped and the new one waits for a pause");
    assert!(o.code().read_with(o.cx, |code, _| code.is_parsing() && code.kept() == 1), "the old text is forgotten");
    o.wait(PARSE_PAUSE);
    let tints = o.tints(0, "js", &new);
    assert_eq!(tints, fresh("javascript", &new));
    assert_eq!(&new[tints.last().expect("colours").range.clone()], ";");
}

#[gpui_kit::test]
fn a_large_block_keeps_its_colours_in_place_while_it_is_edited(cx: &mut TestAppContext) {
    let mut o = start(cx, &[("n1", "text")], true);
    o.show("n1");
    o.cx.run_until_parked();
    let old = long_js(1_000);
    let before = o.settled(0, "js", &old);
    let new = format!("// new\n{old}");
    let shown = o.tints(0, "js", &new);
    assert_eq!(shown.len(), before.len());
    assert_eq!(&new[shown[0].range.clone()], "const", "each colour moved with its word");
    assert!(o.code().read_with(o.cx, |code, _| code.is_parsing()));
    o.wait(PARSE_PAUSE);
    assert_eq!(o.tints(0, "js", &new), fresh("javascript", &new));
}

#[gpui_kit::test]
fn twenty_thousand_lines_in_one_block_open_and_take_their_colours(cx: &mut TestAppContext) {
    let code = long_js(20_000);
    let body = format!("```js\n{code}```\n\nend");
    let mut o = start(cx, &[("n1", &body)], true);
    let started = Instant::now();
    o.show("n1");
    o.cx.run_until_parked();
    println!("code blocks: 20,000 lines in one block open with colours in {} ms", started.elapsed().as_millis());
    let started = Instant::now();
    for _ in 0..3 {
        o.cx.update(|window, _| window.refresh());
        o.cx.run_until_parked();
    }
    println!("code blocks: a frame of 20,000 lines takes {} ms", started.elapsed().as_millis() / 3);
    assert_eq!(o.parses(), 1);
    let tints = o.tints(0, "js", code.trim_end());
    assert_eq!(&code[tints.last().expect("colours").range.clone()], ";");
    assert_eq!(tints.last().map(|t| t.range.end), Some(code.trim_end().len()));
}

fn words_coloured(o: &mut Opened, text: &str, live: bool) -> Vec<String> {
    let block = first_fence(&parse(text));
    let code = code_at(std::slice::from_ref(&block), block.range.start).expect("the code");
    let drawn = o.code().update(o.cx, |blocks, cx| blocks.blocks_in(&block, live.then_some(text), cx)).remove(0);
    assert!(drawn.in_parts);
    let from = if live { text } else { code.as_str() };
    drawn.tints.iter().map(|t| from[t.range.clone()].to_owned()).collect()
}

fn colours_follow_the_view(cx: &mut TestAppContext, can_write: bool) {
    let body = format!("```js\n{}```\n\nend", long_js(5_000));
    let mut o = start(cx, &[("n1", &body)], can_write);
    o.show("n1");
    o.cx.run_until_parked();
    let has = |words: &[String], line: usize| words.contains(&format!("\"é{line}\""));
    let words = words_coloured(&mut o, &body, can_write);
    assert!(has(&words, 0) && has(&words, 100), "the lines in view and past them have colours");
    assert!(!has(&words, 4_999));
    o.view().update(o.cx, |v, cx| v.scroll_to_end(cx));
    o.cx.run_until_parked();
    let words = words_coloured(&mut o, &body, can_write);
    assert!(has(&words, 4_999) && has(&words, 4_900), "the end has colours once it is in view");
    assert!(!has(&words, 0));
    assert_eq!(o.parses(), 1);
}

#[gpui_kit::test]
fn a_very_long_block_has_colours_around_the_view_while_writing(cx: &mut TestAppContext) {
    colours_follow_the_view(cx, true);
}

#[gpui_kit::test]
fn a_very_long_block_has_colours_around_the_view_while_reading(cx: &mut TestAppContext) {
    colours_follow_the_view(cx, false);
}

#[gpui_kit::test]
fn a_note_with_two_hundred_code_blocks_opens(cx: &mut TestAppContext) {
    let body: String = (0..200)
        .map(|n| format!("```{}\n{}```\n\n", ["js", "py", "rs", "sh"][n % 4], sample(["javascript", "python", "rust", "bash"][n % 4]).replace("Café", &n.to_string())))
        .collect();
    let mut o = start(cx, &[("n1", &body)], true);
    let started = Instant::now();
    o.show("n1");
    o.cx.update(|window, cx| window.draw(cx).clear(cx));
    let first = started.elapsed();
    o.cx.run_until_parked();
    println!("code blocks: 200 blocks, first frame in {} ms, all colours in view in {} ms", first.as_millis(), started.elapsed().as_millis());
    assert!(!o.code().read_with(o.cx, |code, _| code.is_parsing()));
    assert!(o.parses() < 60, "blocks far from the view wait");
}

#[gpui_kit::test]
fn colours_that_were_not_used_for_long_are_forgotten_and_the_blocks_in_view_are_kept(cx: &mut TestAppContext) {
    let mut o = start(cx, &[("n1", "text")], true);
    o.show("n1");
    o.cx.run_until_parked();
    let codes: Vec<String> = (0..80).map(|n| format!("{n}\n{}", " ".repeat(KEPT_COLOURS / 100))).collect();
    for (n, code) in codes.iter().enumerate() {
        o.tints(n, "js", code);
    }
    o.cx.run_until_parked();
    assert_eq!(o.code().read_with(o.cx, |code, _| code.kept()), 80);
    for (n, code) in codes.iter().enumerate() {
        o.tints(n, "js", &format!("{code}more"));
    }
    o.wait(PARSE_PAUSE);
    let kept = o.code().read_with(o.cx, |code, _| code.kept());
    assert!(kept < 110, "{kept}");
    let parses = o.parses();
    o.tints(79, "js", &format!("{}more", codes[79]));
    assert_eq!(o.parses(), parses, "the newest is still kept");
    o.tints(0, "js", &codes[0]);
    assert_eq!(o.parses(), parses + 1, "the oldest is parsed again when it comes back");
}

const FIRST: usize = 7;
const SECOND: usize = 44;
const TWO_BLOCKS: &str = "Intro\n\n```js title\nlet a = 1;\n\n\tb();\n```\n\n> ```\n> plain\n> ```\n\nend";

#[gpui_kit::test]
fn the_copy_button_shows_over_its_block_and_copies_the_code_without_the_fence(cx: &mut TestAppContext) {
    for can_write in [true, false] {
        let mut o = start(cx, &[("n1", TWO_BLOCKS)], can_write);
        o.show("n1");
        o.cx.run_until_parked();
        let (first, second) = (format!("copy-code-{FIRST}"), format!("copy-code-{SECOND}"));
        let (first, second) = (first.as_str(), second.as_str());
        assert!(o.bounds(&format!("{first}-face")).is_none() && o.bounds(&format!("{second}-face")).is_none(), "no button until the pointer is over a block");
        o.hover(&format!("copy-code-place-{FIRST}"));
        assert!(o.bounds(&format!("{first}-face")).is_some() && o.bounds(&format!("{second}-face")).is_none(), "only the block under the pointer has one");
        let right = o.bounds(first).expect("drawn").right();
        o.click(first);
        assert_eq!(o.clipboard().as_deref(), Some("let a = 1;\n\n\tb();"));
        let state = |o: &mut Opened, at: usize| o.code().read_with(o.cx, |code, _| code.copy_state(at));
        assert_eq!((state(&mut o, FIRST), state(&mut o, SECOND)), (CopyState::Copied, CopyState::Idle), "only the block that was copied says so");
        assert!(o.bounds(&format!("{first}-status")).is_some(), "the result is announced to screen readers");
        assert!((f32::from(o.bounds(first).expect("drawn").right()) - f32::from(right)).abs() < 0.01, "the button stays in its corner");
        o.hover(&format!("copy-code-place-{SECOND}"));
        o.click(second);
        assert_eq!(o.clipboard().as_deref(), Some("plain"));
        assert_eq!((state(&mut o, FIRST), state(&mut o, SECOND)), (CopyState::Idle, CopyState::Copied));
        o.wait(COPY_CONFIRM);
        assert_eq!(state(&mut o, SECOND), CopyState::Idle);
        o.code().update(o.cx, |code, _| code.copying().set_clipboard(|_, _| false));
        o.hover(&format!("copy-code-place-{FIRST}"));
        o.click(first);
        assert_eq!(state(&mut o, FIRST), CopyState::Failed);
        o.wait(COPY_CONFIRM);
    }
}

#[gpui_kit::test]
fn a_click_on_the_copy_button_leaves_the_caret_where_it_was(cx: &mut TestAppContext) {
    let mut o = start(cx, &[("n1", TWO_BLOCKS)], true);
    o.show("n1");
    o.cx.run_until_parked();
    o.caret(2..4);
    o.hover("copy-code-place-7");
    o.click("copy-code-7");
    assert_eq!(o.live().read_with(o.cx, |live, _| live.selection()), 2..4);
    assert!(o.clipboard().is_some());
}

#[gpui_kit::test]
fn with_the_caret_in_a_block_its_button_shows_and_the_keys_and_the_palette_copy_it(cx: &mut TestAppContext) {
    let mut o = start(cx, &[("n1", TWO_BLOCKS)], true);
    o.show("n1");
    o.cx.run_until_parked();
    let keys = if cfg!(target_os = "macos") { "cmd-shift-c" } else { "ctrl-shift-c" };
    let offered = |o: &mut Opened| o.window.update_in(o.cx, |w, window, cx| commands(&w.facts(window, cx)).iter().any(|c| c.id == "copy-code"));
    o.caret(0..0);
    assert!(!offered(&mut o) && o.bounds("copy-code-7-face").is_none());
    o.cx.simulate_keystrokes(keys);
    assert_eq!(o.clipboard(), None, "nothing to copy with the caret in the text");
    o.caret(22..22);
    assert!(offered(&mut o));
    assert!(o.bounds("copy-code-7-face").is_some(), "the button shows without the pointer");
    o.cx.simulate_keystrokes(keys);
    o.cx.run_until_parked();
    assert_eq!(o.clipboard().as_deref(), Some("let a = 1;\n\n\tb();"));
    assert_eq!(o.code().read_with(o.cx, |code, _| code.copy_state(7)), CopyState::Copied);
    let toast = |o: &mut Opened| o.window.read_with(o.cx, |w, cx| w.toast().read(cx).message().map(str::to_owned));
    assert_eq!(toast(&mut o).as_deref(), Some("Code copied"), "said even when the button is out of view");
    let inside = TWO_BLOCKS.find("plain").expect("the second block");
    o.caret(inside..inside);
    o.window.update_in(o.cx, |w, window, cx| w.run_command("copy-code", window, cx));
    assert_eq!(o.clipboard().as_deref(), Some("plain"), "the palette command copies the block with the caret");
    o.code().update(o.cx, |code, _| code.copying().set_clipboard(|_, _| false));
    o.cx.simulate_keystrokes(keys);
    o.cx.run_until_parked();
    assert_eq!(toast(&mut o).as_deref(), Some("Copy failed"));
    assert_eq!(o.live().read_with(o.cx, |live, _| live.text().to_owned()), TWO_BLOCKS, "copying changes nothing");
}

#[gpui_kit::test]
fn an_empty_block_has_nothing_to_copy(cx: &mut TestAppContext) {
    let mut o = start(cx, &[("n1", "```js\n```\n\nend")], true);
    o.show("n1");
    o.cx.run_until_parked();
    o.caret(3..3);
    assert!(o.bounds("rendered-code").is_some() && o.bounds("copy-code-0").is_none());
}
