use std::collections::HashSet;
use std::time::Instant;

use gpui_kit::{Bounds, Entity, HighlightStyle, Modifiers, Pixels, TestAppContext, VisualTestContext, px, size};
use notes_app::editor::NoteView;
use notes_app::rendered::{CELL_PAD_X, CELL_PAD_Y, Look, RenderedNote, column_aligns, drawn, table_grid};
use notes_app::theme::{HAIRLINE, LIGHT, S2, S3};
use notes_app::window::NotesWindow;
use notes_core::markdown::{Align, BlockKind, parse};
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;
const MINUTE: i64 = 60_000;

const EVERY_CONSTRUCT: &str = "---\ntags:\n  - kept-out\n---\n# One\n## Two\n### Three\n#### Four\n##### Five\n###### Six\n\nSetext\n===\n\nPlain *em* **strong** ~~gone~~ `code` [link](https://example.com \"t\") <https://example.com>\n![alt](pic.png) ![spaced](my pic.png) [[Target|label]] ![[Embed.png]]\n$x^2$ and \\$5 and <b>raw</b>\nhard\\\nbreak  \ntwo spaces\n\n```js\nconst a = 1;\n```\n\n    indented code\n\n> quoted\n> > nested quote\n\n- one\n  - two\n    - three\n1. first\n2. second\n\n- [ ] open\n- [x] done\n- [X] also done\n\n| L | R | C |\n| :- | -: | :-: |\n| a | b | c |\n| short |\n\n$$\nE = mc^2\n$$\n\n<div>block html</div>\n\n---\n\n**\n\n[[]]\n\n$$\n\n```\nunclosed fence";

fn note(id: &str, title: &str, body: &str) -> Value {
    json!({ "id": id, "title": title, "body": body, "tags": [], "folderId": null, "pinned": false, "createdAt": NOW - 60 * MINUTE, "updatedAt": NOW - 5 * MINUTE })
}

fn file(dir: &std::path::Path, id: &str, name: &str, body: &str) -> Value {
    let path = dir.join(name).to_string_lossy().into_owned();
    std::fs::write(&path, body).expect("the file");
    let mut n = note(id, name, body);
    n["filePath"] = json!(path);
    n["fileKind"] = json!("text");
    n
}

fn library(notes: Vec<Value>) -> Value {
    json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": notes })
}

fn read_only(cx: &mut TestAppContext, notes: impl FnOnce(&std::path::Path) -> Vec<Value>) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(notes(dir.path())));
    let opened = open_at(dir.path(), NOW);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view, dir)
}

fn show(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) -> Entity<NoteView> {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
    window.read_with(cx, |w, _| w.note_view().clone())
}

fn drawn_at(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector.to_owned().leak())
}

fn close(a: Pixels, b: Pixels) -> bool {
    (f32::from(a) - f32::from(b)).abs() < 0.01
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    drawn_at(cx, selector).unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn plain(body: &str) -> String {
    let note = RenderedNote::new(body.to_owned(), |names| vec![None; names.len()]);
    let look = note.look(&LIGHT, None, None);
    let mut texts = Vec::new();
    for block in &note.blocks {
        block.walk(&mut |b| {
            if !b.inlines.is_empty() {
                texts.push(drawn(&b.inlines, &look, HighlightStyle::default()).text);
            }
        });
    }
    texts.join("\n")
}

#[gpui_kit::test]
fn a_markdown_note_in_a_read_only_library_opens_in_the_rendered_view_and_a_code_or_text_file_does_not(cx: &mut TestAppContext) {
    let (cx, window, _dir) =
        read_only(cx, |dir| vec![note("n-md", "Plan", "## Goals\nShip it."), file(dir, "n-js", "trail.js", "const a = 1;\n"), file(dir, "n-txt", "todo.txt", "milk")]);
    let view = show(cx, &window, "n-md");
    assert!(view.read_with(cx, |v, _| v.shows_rendered() && !v.shows_source() && !v.is_editable()));
    assert!(drawn_at(cx, "rendered-view").is_some());
    assert!(drawn_at(cx, "rendered-heading-2").is_some());
    let header = bounds(cx, "note-tags");
    let body = bounds(cx, "rendered-view");
    assert!(header.bottom() <= body.top(), "the body sits under the header");
    assert_eq!(bounds(cx, "status-line").bottom(), bounds(cx, "editor-pane").bottom());
    show(cx, &window, "n-js");
    assert!(view.read_with(cx, |v, _| !v.shows_rendered() && v.shows_source()));
    assert!(drawn_at(cx, "rendered-view").is_none());
    show(cx, &window, "n-txt");
    assert!(view.read_with(cx, |v, cx| !v.shows_rendered() && !v.shows_source() && v.body().read(cx).value() == "milk"));
    assert!(drawn_at(cx, "rendered-view").is_none());
}

#[gpui_kit::test]
fn front_matter_is_not_drawn(cx: &mut TestAppContext) {
    let body = "---\ntags:\n  - work\ntitle: Kept out\n---\nOnly this line shows.";
    let (cx, window, _dir) = read_only(cx, |_| vec![note("n1", "One", body)]);
    let view = show(cx, &window, "n1");
    let rendered = view.read_with(cx, |v, _| v.rendered().cloned()).expect("the rendered view");
    assert_eq!(rendered.blocks.len(), 1);
    assert_eq!(plain(body), "Only this line shows.");
    assert!(drawn_at(cx, "rendered-row-0").is_some());
    assert!(drawn_at(cx, "rendered-row-1").is_none());
}

#[gpui_kit::test]
fn a_note_with_every_construct_and_an_empty_note_draw_without_a_panic(cx: &mut TestAppContext) {
    let (cx, window, _dir) = read_only(cx, |_| vec![note("n-all", "All", EVERY_CONSTRUCT), note("n-empty", "Empty", "")]);
    let view = show(cx, &window, "n-all");
    let rows = view.read_with(cx, |v, _| v.rendered().map(|r| r.blocks.len())).expect("the rendered view");
    assert!(rows > 20);
    assert!(drawn_at(cx, "rendered-heading-1").is_some());
    view.update(cx, |v, cx| v.scroll_to_end(cx));
    cx.run_until_parked();
    assert!(drawn_at(cx, &format!("rendered-row-{}", rows - 1)).is_some(), "the last block is on screen");
    let view = show(cx, &window, "n-empty");
    assert_eq!(view.read_with(cx, |v, _| v.rendered().map(|r| r.blocks.len())), Some(0));
    assert!(drawn_at(cx, "rendered-view").is_some());
    assert!(drawn_at(cx, "rendered-row-0").is_none());
}

#[gpui_kit::test]
fn a_note_of_twenty_thousand_lines_opens_and_scrolls_to_its_end(cx: &mut TestAppContext) {
    let block = "## Part\nA line of prose with *emphasis* and a [[link]].\n\n- an item\n- [x] a task\n\n```\ncode\n```\n";
    let lines_per_block = block.lines().count();
    let body: String = std::iter::repeat_n(block, 20_000 / lines_per_block + 1).collect::<Vec<_>>().join("\n");
    assert!(body.lines().count() >= 20_000);
    let (cx, window, _dir) = read_only(cx, |_| vec![note("n-long", "Long", &body)]);
    let started = Instant::now();
    let view = show(cx, &window, "n-long");
    let first_frame = started.elapsed();
    println!("rendered view: first frame of a {} line note in {} ms", body.lines().count(), first_frame.as_millis());
    let rows = view.read_with(cx, |v, _| v.rendered().map(|r| r.blocks.len())).expect("the rendered view");
    assert!(drawn_at(cx, "rendered-row-0").is_some());
    assert!(drawn_at(cx, &format!("rendered-row-{}", rows - 1)).is_none(), "only the blocks on screen are drawn");
    view.update(cx, |v, cx| v.scroll_to_end(cx));
    cx.run_until_parked();
    assert!(drawn_at(cx, &format!("rendered-row-{}", rows - 1)).is_some(), "the end of the note is on screen");
    assert!(drawn_at(cx, "rendered-row-0").is_none());
}

#[gpui_kit::test]
fn table_columns_follow_their_alignment_and_a_short_row_gets_empty_cells(cx: &mut TestAppContext) {
    let body = "| Left | Right | Centre |\n| :--- | ----: | :----: |\n| a | b | c |\n| only |";
    let blocks = parse(body);
    let table = &blocks[0];
    assert_eq!(table.kind, BlockKind::Table);
    assert_eq!(column_aligns(table), vec![Align::Left, Align::Right, Align::Center]);
    let grid = table_grid(table);
    assert_eq!(grid.len(), 3);
    assert!(grid.iter().all(|row| row.len() == 3), "every row has the header's three columns");
    assert_eq!(
        grid[2].iter().map(|cell| cell.is_some_and(|c| !c.inlines.is_empty())).collect::<Vec<_>>(),
        vec![true, false, false],
        "the parser fills the short row with empty cells"
    );
    let mut cut = table.clone();
    cut.children[1].children[1].children.truncate(1);
    let grid = table_grid(&cut);
    assert_eq!(grid[2].iter().map(Option::is_some).collect::<Vec<_>>(), vec![true, false, false], "a row without its cells still has the header's columns");
    let (cx, window, _dir) = read_only(cx, |_| vec![note("n1", "Table", body)]);
    show(cx, &window, "n1");
    let pad = f32::from(CELL_PAD_X);
    let left = (bounds(cx, "rendered-cell-box-1-0"), bounds(cx, "rendered-cell-1-0"));
    assert!((f32::from(left.1.left() - left.0.left()) - pad).abs() < 0.5, "a left column hugs its left edge");
    let right = (bounds(cx, "rendered-cell-box-1-1"), bounds(cx, "rendered-cell-1-1"));
    assert!((f32::from(right.0.right() - right.1.right()) - pad - 1.0).abs() < 0.5, "a right column hugs its right edge, inside its 1px rule: {right:?}");
    let centre = (bounds(cx, "rendered-cell-box-1-2"), bounds(cx, "rendered-cell-1-2"));
    assert!((f32::from(centre.0.center().x - centre.1.center().x) - 0.5).abs() < 0.5, "a centred column sits in the middle of the space inside its rule");
    let header = (bounds(cx, "rendered-cell-box-0-1"), bounds(cx, "rendered-cell-0-1"));
    assert!((f32::from(header.0.right() - header.1.right()) - pad - 1.0).abs() < 0.5, "the header follows its column");
    assert!(drawn_at(cx, "rendered-cell-box-2-2").is_some(), "the short row is filled out to the header's width");
    let widths: Vec<f32> = (0..3).map(|c| f32::from(bounds(cx, &format!("rendered-cell-box-1-{c}")).size.width)).collect();
    assert!(widths.iter().all(|w| (w - widths[0]).abs() < 1.0), "the columns share the width evenly: {widths:?}");
}

#[gpui_kit::test]
fn table_cells_are_padded_s3_across_and_s2_down(cx: &mut TestAppContext) {
    assert_eq!((CELL_PAD_X, CELL_PAD_Y), (S3, S2));
    let body = "| Name | Kind |\n| --- | --- |\n| Oat milk | dairy-free |";
    let (cx, window, _dir) = read_only(cx, |_| vec![note("n1", "Table", body)]);
    show(cx, &window, "n1");
    for (r, c) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        let cell = bounds(cx, &format!("rendered-cell-box-{r}-{c}"));
        let text = bounds(cx, &format!("rendered-cell-{r}-{c}"));
        assert!(close(text.left() - cell.left(), S3), "cell {r},{c} starts S3 inside its box");
        assert!(close(text.top() - cell.top(), S2), "cell {r},{c} starts S2 below its top");
        assert!(close(cell.bottom() - text.bottom(), S2 + HAIRLINE), "cell {r},{c} ends S2 above its rule");
    }
    assert!(drawn_at(cx, "rendered-cell-box-2-0").is_none(), "a two-row table draws no third row");
}

#[gpui_kit::test]
fn raw_html_is_drawn_as_its_source_text_where_notes_app_turns_it_into_rich_text_and_writes_it_back_changed(cx: &mut TestAppContext) {
    let unresolved = HashSet::new();
    let inline = "A <b>bold</b> word";
    let blocks = parse(inline);
    let look = Look { theme: &LIGHT, note: inline, unresolved: &unresolved, live: None, pictures: None, on_task: None, follow: None, math: None, code: None };
    let out = drawn(&blocks[0].inlines, &look, HighlightStyle::default());
    assert_eq!(out.text, inline);
    assert_eq!(out.mono, vec![2..5, 9..13], "the tags are in the code font");
    let block = "<div>\n<p>kept</p>\n</div>";
    let (cx, window, _dir) = read_only(cx, |_| vec![note("n1", "Html", block)]);
    let view = show(cx, &window, "n1");
    let rendered = view.read_with(cx, |v, _| v.rendered().cloned()).expect("the rendered view");
    assert!(matches!(&rendered.blocks[0].kind, BlockKind::Html { html } if html == block));
    assert!(drawn_at(cx, "rendered-row-0").is_some());
}

#[gpui_kit::test]
fn outside_a_vault_every_wikilink_is_unresolved_as_in_notes_app(cx: &mut TestAppContext) {
    let (cx, window, _dir) = read_only(cx, |_| vec![note("n1", "One", "See [[Two]] and [[Two|again]]."), note("n2", "Two", "here")]);
    let view = show(cx, &window, "n1");
    let rendered = view.read_with(cx, |v, _| v.rendered().cloned()).expect("the rendered view");
    assert_eq!(rendered.unresolved, HashSet::from(["two".to_owned()]));
    let look = rendered.look(&LIGHT, None, None);
    let out = drawn(&rendered.blocks[0].inlines, &look, HighlightStyle::default());
    assert_eq!(out.text, "See Two and again.");
    let link = out.runs.iter().find(|(r, _)| r == &(4..7)).map(|(_, s)| *s).expect("the link run");
    assert_eq!(link.color, Some(LIGHT.fg_2.into()));
    assert!(link.underline.is_some());
}

#[gpui_kit::test]
fn the_window_keys_still_work_after_a_click_in_the_rendered_view(cx: &mut TestAppContext) {
    let (cx, window, _dir) = read_only(cx, |_| vec![note("n1", "One", "Hello"), note("n2", "Two", "World")]);
    show(cx, &window, "n1");
    window.update_in(cx, |w, window, cx| w.open_note("n2", true, window, cx));
    cx.run_until_parked();
    let at = bounds(cx, "rendered-row-0").center();
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
    let key = cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd-w" } else { "ctrl-w" });
    cx.simulate_keystrokes(key);
    cx.run_until_parked();
    assert_eq!(window.read_with(cx, |w, cx| w.note_view().read(cx).note().map(|n| n.id.clone())).as_deref(), Some("n1"));
}
