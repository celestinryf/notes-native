use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::bot_panel::{ALLOW_EDITS, BotPanel, Line, UPDATED};
use notes_app::commands;
use notes_app::library::{OpenLibrary, open};
use notes_app::palette::Item;
use notes_app::window::NotesWindow;
use notes_core::bot::{BotEvent, EMPTY_PROMPT, NOT_FOUND, READ_ONLY, ScopeKind, scope_line};
use notes_core::store::Store;
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;

const FAKE: &str = r#"const fs = require('fs');
const path = require('path');
const args = process.argv.slice(2);
if (args[0] === 'auth' && args[1] === 'status') {
  process.stdout.write('{"loggedIn":true,"authMethod":"claude.ai","subscriptionType":"pro"}');
  process.exit(0);
}
process.stdout.write('tools ' + args[args.indexOf('--allowedTools') + 1] + '\n');
const note = path.join(process.cwd(), 'plan.md');
if (fs.existsSync(note)) fs.writeFileSync(note, '# Plan\n\nWritten by the bot\n');
"#;

fn note(id: &str, title: &str) -> Value {
    json!({ "id": id, "title": title, "body": "hello", "tags": [], "folderId": null, "pinned": false, "createdAt": NOW, "updatedAt": NOW })
}

fn library(notes: Vec<Value>) -> Value {
    json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": notes })
}

fn writable(dir: &Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

fn window_on(cx: &mut TestAppContext, opened: OpenLibrary) -> (&mut VisualTestContext, Entity<NotesWindow>) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    (cx, view)
}

fn start(cx: &mut TestAppContext) -> (&mut VisualTestContext, Entity<NotesWindow>, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(vec![note("n1", "One")]));
    let (cx, window) = window_on(cx, writable(dir.path()));
    (cx, window, dir)
}

fn panel(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> Entity<BotPanel> {
    window.read_with(cx, |w, _| w.bot_panel().clone())
}

fn is_open(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> bool {
    let panel = panel(cx, window);
    panel.read_with(cx, |p, _| p.is_open())
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let at = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn")).center();
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

fn primary(cx: &mut VisualTestContext) -> &'static str {
    cx.update(|_, cx| if cx.platform_info().is_mac() { "cmd" } else { "ctrl" })
}

fn show(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, id: &str) {
    window.update_in(cx, |w, window, cx| w.open_note(id, false, window, cx));
    cx.run_until_parked();
}

fn type_prompt(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, text: &str) {
    let panel = panel(cx, window);
    panel.update_in(cx, |p, window, cx| p.set_prompt(text, window, cx));
    cx.run_until_parked();
}

fn output(cx: &mut VisualTestContext, window: &Entity<NotesWindow>) -> String {
    let panel = panel(cx, window);
    panel.read_with(cx, |p, _| p.output_text())
}

fn wait_for_end(cx: &mut VisualTestContext, window: &Entity<NotesWindow>, step: Duration) -> String {
    let deadline = Instant::now() + Duration::from_secs(30);
    let panel = panel(cx, window);
    loop {
        cx.executor().advance_clock(step);
        cx.run_until_parked();
        let (running, text) = panel.read_with(cx, |p, _| (p.is_running(), p.output_text()));
        if !running && text.contains("Done") {
            return text;
        }
        assert!(Instant::now() < deadline, "the run ends: {text}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn fake(dir: &Path) -> PathBuf {
    let script = dir.join("claude.js");
    std::fs::write(&script, FAKE).expect("the fake claude is written");
    script
}

#[gpui_kit::test]
fn the_band_button_opens_and_closes_the_panel_and_shows_pressed(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx);
    show(cx, &window, "n1");
    let button = cx.debug_bounds("bot-button").expect("the bot button is drawn");
    let band = cx.debug_bounds("band").expect("the band");
    assert_eq!((button.top(), button.size.width, button.size.height), (band.top() + px(6.0), px(32.0), px(27.0)));
    let source = cx.debug_bounds("source-button").expect("the source button is drawn");
    assert_eq!(button.left() - source.right(), px(4.0), "the bot button sits 4 after Source");
    assert!(cx.debug_bounds("bot-panel").is_none());
    click(cx, "bot-button");
    assert!(is_open(cx, &window));
    let panel = cx.debug_bounds("bot-panel").expect("the panel is drawn");
    let editor = cx.debug_bounds("editor").expect("the editor");
    assert_eq!((panel.bottom(), panel.left(), panel.right()), (editor.bottom(), editor.left(), editor.right()), "the panel runs across the foot of the editor");
    assert!(cx.debug_bounds("bot-prompt").is_some() && cx.debug_bounds("bot-run").is_some() && cx.debug_bounds("bot-allow").is_some());
    click(cx, "bot-button");
    assert!(!is_open(cx, &window));
    assert!(cx.debug_bounds("bot-panel").is_none());
}

#[gpui_kit::test]
fn ctrl_shift_a_opens_and_closes_the_panel_and_the_close_button_closes_it(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx);
    show(cx, &window, "n1");
    let key = primary(cx);
    cx.simulate_keystrokes(&format!("{key}-shift-a"));
    cx.run_until_parked();
    assert!(is_open(cx, &window), "the shortcut opens it");
    cx.simulate_keystrokes(&format!("{key}-shift-a"));
    cx.run_until_parked();
    assert!(!is_open(cx, &window), "the shortcut closes it, also from the prompt");
    cx.simulate_keystrokes(&format!("{key}-shift-a"));
    cx.run_until_parked();
    click(cx, "bot-close");
    assert!(!is_open(cx, &window));
    cx.simulate_keystrokes(&format!("{key}-shift-a"));
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!is_open(cx, &window), "Escape in the prompt closes it");
}

#[gpui_kit::test]
fn the_palette_lists_ask_claude_code_and_running_it_opens_the_panel(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx);
    window.update_in(cx, |w, window, cx| w.open_palette(window, cx));
    cx.run_until_parked();
    let palette = window.read_with(cx, |w, _| w.palette().clone());
    let listed =
        palette.read_with(cx, |p, _| p.items().iter().any(|item| matches!(item, Item::Command(c) if c.id == "botBtn" && c.title == "Ask Claude Code" && c.keys == "Ctrl+Shift+A")));
    assert!(listed);
    window.update_in(cx, |w, window, cx| w.palette().update(cx, |p, cx| p.close(true, window, cx)));
    cx.run_until_parked();
    let ran = window.update_in(cx, |w, window, cx| w.run_command("botBtn", window, cx));
    cx.run_until_parked();
    assert!(ran && is_open(cx, &window));
    assert_eq!(commands::keyed("a", commands::Chord { secondary: true, shift: true, alt: false }), Some("botBtn"));
}

#[gpui_kit::test]
fn the_scope_line_follows_the_open_note(cx: &mut TestAppContext) {
    let (cx, window, _dir) = start(cx);
    show(cx, &window, "n1");
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    cx.run_until_parked();
    let panel = panel(cx, &window);
    assert_eq!(panel.read_with(cx, |p, _| (p.scope(), p.scope_line())), (ScopeKind::Home, scope_line(ScopeKind::Home)));
    assert!(cx.debug_bounds("bot-scope").is_some());
    assert!(panel.read_with(cx, |p, _| p.allows_edits()), "{ALLOW_EDITS} starts ticked");
    click(cx, "bot-allow");
    assert!(!panel.read_with(cx, |p, _| p.allows_edits()));
}

#[gpui_kit::test]
fn a_read_only_library_refuses_the_run_with_notes_apps_message(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &library(vec![note("n1", "One")]));
    let (cx, window) = window_on(cx, open_at(dir.path(), NOW));
    show(cx, &window, "n1");
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    type_prompt(cx, &window, "Summarise this note");
    click(cx, "bot-run");
    assert_eq!(output(cx, &window), format!("{READ_ONLY}\n"));
    let panel = panel(cx, &window);
    assert!(panel.read_with(cx, |p, _| !p.is_running() && p.output().iter().all(|(line, _)| *line == Line::Err)));
}

#[gpui_kit::test]
fn an_empty_prompt_starts_nothing_and_a_missing_claude_says_so(cx: &mut TestAppContext) {
    let (cx, window, dir) = start(cx);
    show(cx, &window, "n1");
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    let panel = panel(cx, &window);
    panel.update(cx, |p, _| p.set_claude(Some(dir.path().join("no-such-claude"))));
    click(cx, "bot-run");
    assert_eq!(output(cx, &window), "", "Run waits for a prompt: {EMPTY_PROMPT}");
    type_prompt(cx, &window, "Summarise this note");
    let key = primary(cx);
    cx.simulate_keystrokes(&format!("{key}-enter"));
    cx.run_until_parked();
    assert_eq!(output(cx, &window), format!("{NOT_FOUND}\n"), "Ctrl+Enter runs from the prompt");
}

#[gpui_kit::test]
fn a_run_streams_into_the_panel_and_rescans_the_vault_after(cx: &mut TestAppContext) {
    if notes_core::claude_bin::resolve_node(&notes_core::claude_bin::path_dirs()).is_none() {
        return;
    }
    let (cx, window, note_id, _dirs) = vault_window(cx);
    let panel = panel(cx, &window);
    assert_eq!(panel.read_with(cx, |p, _| p.scope()), ScopeKind::Vault);
    click(cx, "bot-allow");
    type_prompt(cx, &window, "Rewrite the plan");
    click(cx, "bot-run");
    let text = wait_for_end(cx, &window, Duration::from_millis(50));
    assert!(text.contains("tools Read,Glob,Grep"), "a run without edits passes only the read tools: {text}");
    assert!(text.ends_with("\nDone.\n"), "{text}");
    let body = window.read_with(cx, |w, _| w.library().store.get(&note_id).map(|n| n.body.clone()));
    assert_eq!(body.as_deref(), Some("# Plan\n\nWritten by the bot\n"), "the vault is rescanned after the run");
    let toast = window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned));
    assert_eq!(toast.as_deref(), Some(UPDATED));
    let lines = panel.read_with(cx, |p, _| p.output().iter().map(|(line, _)| *line).collect::<Vec<_>>());
    assert_eq!(lines.first(), Some(&Line::Meta));
    assert_eq!(lines.last(), Some(&Line::Meta));
}

fn vault_window(cx: &mut TestAppContext) -> (&mut VisualTestContext, Entity<NotesWindow>, String, [tempfile::TempDir; 3]) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let vault = tempfile::tempdir().expect("a vault folder");
    std::fs::write(vault.path().join("plan.md"), "# Plan\n\nhello\n").expect("a vault note");
    write(dir.path(), &library(vec![]));
    let mut opened = writable(dir.path());
    let vault_id = opened.store.add_vault(&json!({ "path": vault.path() })).expect("the vault is added").id;
    let _ = opened.store.scan_vault(&vault_id, &notes_core::store::ScanOpts::default());
    let note_id = opened.store.library.notes.iter().find(|n| n.vault_id.as_deref() == Some(vault_id.as_str())).expect("the vault note").id.clone();
    let (cx, window) = window_on(cx, opened);
    show(cx, &window, &note_id);
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    let scripts = tempfile::tempdir().expect("a scripts folder");
    let panel = panel(cx, &window);
    panel.update(cx, |p, _| p.set_claude(Some(fake(scripts.path()))));
    (cx, window, note_id, [dir, vault, scripts])
}

#[gpui_kit::test]
fn typing_during_a_run_keeps_the_typed_text_without_the_bot_toast(cx: &mut TestAppContext) {
    if notes_core::claude_bin::resolve_node(&notes_core::claude_bin::path_dirs()).is_none() {
        return;
    }
    let (cx, window, _note_id, _dirs) = vault_window(cx);
    type_prompt(cx, &window, "Rewrite the plan");
    click(cx, "bot-run");
    let view = window.read_with(cx, |w, _| w.note_view().clone());
    view.update_in(cx, |v, window, cx| v.focus_body(window, cx));
    cx.simulate_input(" typed");
    let text = wait_for_end(cx, &window, Duration::from_millis(1));
    assert!(text.ends_with("\nDone.\n"), "{text}");
    let toast = window.read_with(cx, |w, cx| w.toast().read(cx).message().map(str::to_owned));
    assert_ne!(toast.as_deref(), Some(UPDATED), "the editor kept the typing, so the note was not updated on screen");
    assert!(view.read_with(cx, |v, _| v.has_unsaved()), "the typed text is still the editor's");
}

#[gpui_kit::test]
fn events_land_in_the_output_with_their_kinds(cx: &mut TestAppContext) {
    let (cx, window, dir) = start(cx);
    window.update_in(cx, |w, window, cx| w.toggle_bot(window, cx));
    let panel = panel(cx, &window);
    panel.update(cx, |p, cx| {
        p.apply(BotEvent::Start { cwd: dir.path().to_path_buf(), focus: None, plan: Some("pro".into()) }, cx);
        p.apply(BotEvent::Out("one ".into()), cx);
        p.apply(BotEvent::Out("two\n".into()), cx);
        p.apply(BotEvent::Err("careful\n".into()), cx);
        p.apply(BotEvent::End { code: Some(2), error: None }, cx);
    });
    cx.run_until_parked();
    let seen = panel.read_with(cx, |p, _| p.output().to_vec());
    let kinds: Vec<Line> = seen.iter().map(|(line, _)| *line).collect();
    assert_eq!(kinds, vec![Line::Meta, Line::Plain, Line::Err, Line::Meta]);
    assert_eq!(seen[1].1, "one two\n", "streamed pieces of one kind join");
    assert!(seen[3].1.contains("exit code 2"));
    assert!(cx.debug_bounds("bot-output").is_some());
}
