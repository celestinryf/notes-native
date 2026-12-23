use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use gpui_kit::{App, Entity, TestAppContext, VisualTestContext, Window, px, size};
use notes_app::background::{
    Background, CloseAction, FIRST_SHOW_PLACES_ITSELF, MENU_OPEN_DATA_FOLDER, MENU_QUIT, MENU_TOGGLE, Shown, TrayAction, TrayClick, Wake, click_action, close_action, menu_action,
    toggle_action,
};
use notes_app::hotkey::{HOTKEY_FALLBACKS, HotkeyState, Registrar, register_hotkey};
use notes_app::icon::{bgra_to_rgba, draw_icon_bitmap};
use notes_app::library::{OpenLibrary, open};
use notes_app::window::NotesWindow;
use notes_core::store::Store;
use serde_json::{Value, json};

#[path = "support/libraries.rs"]
mod libraries;

use libraries::{open_at, write};

const NOW: i64 = 1_797_724_800_000;

#[derive(Default)]
struct FakeKeys {
    taken: Vec<&'static str>,
    tried: Rc<RefCell<Vec<String>>>,
    cleared: Rc<RefCell<usize>>,
}

impl Registrar for FakeKeys {
    fn unregister_all(&mut self) {
        *self.cleared.borrow_mut() += 1;
    }

    fn register(&mut self, accelerator: &str) -> bool {
        self.tried.borrow_mut().push(accelerator.to_owned());
        !self.taken.contains(&accelerator)
    }
}

fn keys(taken: &[&'static str]) -> FakeKeys {
    FakeKeys { taken: taken.to_vec(), ..FakeKeys::default() }
}

#[test]
fn the_preferred_hotkey_is_used_when_it_is_free() {
    let mut registrar = keys(&[]);
    let state = register_hotkey(&mut registrar, "CommandOrControl+Shift+K");
    assert_eq!(state, HotkeyState { hotkey: "CommandOrControl+Shift+K".to_owned(), registered: true, fallback: false });
    assert_eq!(registrar.tried.borrow().clone(), vec!["CommandOrControl+Shift+K".to_owned()]);
    assert_eq!(*registrar.cleared.borrow(), 1);
}

#[test]
fn a_taken_hotkey_falls_back_to_the_first_free_fallback() {
    let mut registrar = keys(&["CommandOrControl+Shift+K", "CommandOrControl+Alt+N"]);
    let state = register_hotkey(&mut registrar, "CommandOrControl+Shift+K");
    assert_eq!(state, HotkeyState { hotkey: "CommandOrControl+Shift+Alt+N".to_owned(), registered: true, fallback: true });
    assert_eq!(registrar.tried.borrow().clone(), vec!["CommandOrControl+Shift+K", "CommandOrControl+Alt+N", "CommandOrControl+Shift+Alt+N"]);
}

#[test]
fn with_every_hotkey_taken_none_is_registered() {
    let mut all = vec!["CommandOrControl+Shift+K"];
    all.extend(HOTKEY_FALLBACKS);
    let mut registrar = keys(&all);
    let state = register_hotkey(&mut registrar, "CommandOrControl+Shift+K");
    assert_eq!(state, HotkeyState { hotkey: "CommandOrControl+Shift+K".to_owned(), registered: false, fallback: false });
    assert_eq!(registrar.tried.borrow().len(), 5);
    assert_eq!(state.tooltip(false), "Notes  (hotkey unavailable)");
    assert_eq!(state.tooltip(true), "Notes  (hotkey unavailable)");
}

#[test]
fn a_preferred_hotkey_that_is_a_fallback_is_not_tried_twice() {
    let mut registrar = keys(&HOTKEY_FALLBACKS);
    let state = register_hotkey(&mut registrar, "CommandOrControl+Alt+J");
    assert!(!state.registered);
    assert_eq!(registrar.tried.borrow().clone(), vec!["CommandOrControl+Alt+J", "CommandOrControl+Alt+N", "CommandOrControl+Shift+Alt+N", "CommandOrControl+Alt+F12"]);
}

#[test]
fn the_tooltip_shows_the_hotkey_as_each_platform_writes_it() {
    let state = HotkeyState { hotkey: "CommandOrControl+Alt+N".to_owned(), registered: true, fallback: false };
    assert_eq!(state.tooltip(false), "Notes  (Ctrl + Alt + N)");
    assert_eq!(state.tooltip(true), "Notes  (Cmd + Option + N)");
}

#[test]
fn the_toggle_hides_only_a_visible_focused_window() {
    assert_eq!(toggle_action(true, true), Shown::Hide);
    assert_eq!(toggle_action(true, false), Shown::Show);
    assert_eq!(toggle_action(false, false), Shown::Show);
    assert_eq!(toggle_action(false, true), Shown::Show);
}

#[test]
fn closing_hides_unless_quitting_or_on_linux() {
    assert_eq!(close_action(true, false), CloseAction::Hide);
    assert_eq!(close_action(true, true), CloseAction::Close);
    assert_eq!(close_action(false, false), CloseAction::Close);
}

#[test]
fn the_tray_menu_and_clicks_map_to_their_actions() {
    assert_eq!(menu_action(MENU_TOGGLE), Some(TrayAction::Toggle));
    assert_eq!(menu_action(MENU_OPEN_DATA_FOLDER), Some(TrayAction::OpenDataFolder));
    assert_eq!(menu_action(MENU_QUIT), Some(TrayAction::Quit));
    assert_eq!(menu_action("other"), None);
    assert_eq!(click_action(TrayClick::Click, false), Some(TrayAction::Toggle));
    assert_eq!(click_action(TrayClick::DoubleClick, false), Some(TrayAction::Show));
    assert_eq!(click_action(TrayClick::Click, true), None);
    assert_eq!(click_action(TrayClick::DoubleClick, true), None);
}

#[test]
fn the_icon_matches_notes_app_at_every_size() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/icon.json")).expect("the icon fixture parses");
    let bitmaps = fixture["bitmaps"].as_object().expect("the fixture has bitmaps");
    assert!(!bitmaps.is_empty());
    for (size, expected) in bitmaps {
        let size: usize = size.parse().expect("a size");
        let expected = STANDARD.decode(expected.as_str().expect("base64")).expect("valid base64");
        assert_eq!(draw_icon_bitmap(size), expected, "size {size}");
    }
}

#[test]
fn the_tray_gets_the_icon_in_rgba() {
    let bgra = draw_icon_bitmap(32);
    let rgba = bgra_to_rgba(bgra.clone());
    let at = (16 * 32 + 4) * 4;
    assert_eq!(&bgra[at..at + 4], &[0x3e, 0x7b, 0xf4, 255]);
    assert_eq!(&rgba[at..at + 4], &[0xf4, 0x7b, 0x3e, 255]);
}

fn writable(dir: &Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

type Calls = Rc<RefCell<Vec<Shown>>>;

fn start(cx: &mut TestAppContext, hides_on_close: bool) -> (&mut VisualTestContext, Entity<NotesWindow>, Calls, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let body = json!({ "id": "n1", "title": "One", "body": "hello", "tags": [], "folderId": null, "pinned": false, "createdAt": NOW, "updatedAt": NOW });
    write(dir.path(), &json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": [body] }));
    let opened = writable(dir.path());
    let calls: Calls = Rc::default();
    let seen = Rc::clone(&calls);
    cx.update(|cx| {
        gpui_kit::init(cx);
        Background::install(Box::new(keys(&[])), Rc::new(move |shown, _: &mut Window, _: &mut App| seen.borrow_mut().push(shown)), hides_on_close, cx);
    });
    let data = dir.path().to_path_buf();
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    let handle = cx.update(|window, _| window.window_handle());
    cx.update(|_, cx| Background::set_window(handle, data, cx));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(cx.update(|window, _| window.is_window_active()));
    (cx, view, calls, dir)
}

fn wake(cx: &mut VisualTestContext, wake: Wake) {
    cx.cx.update(|cx| Background::wake(wake, cx));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_hotkey_hides_a_focused_window_and_shows_it_again(cx: &mut TestAppContext) {
    let (cx, _view, calls, _dir) = start(cx, true);
    wake(cx, Wake::Hotkey);
    assert_eq!(calls.borrow().clone(), vec![Shown::Hide]);
    assert!(cx.update(|_, cx| Background::is_hidden(cx)));
    wake(cx, Wake::Hotkey);
    assert_eq!(calls.borrow().clone(), vec![Shown::Hide, Shown::Show]);
    assert!(!cx.update(|_, cx| Background::is_hidden(cx)));
}

#[gpui_kit::test]
fn the_hotkey_brings_forward_a_window_that_is_visible_but_not_focused(cx: &mut TestAppContext) {
    let (cx, _view, calls, _dir) = start(cx, true);
    cx.deactivate_window();
    wake(cx, Wake::Hotkey);
    assert_eq!(calls.borrow().clone(), vec![Shown::Show]);
}

#[gpui_kit::test]
fn the_tray_menu_toggles_and_a_double_click_shows(cx: &mut TestAppContext) {
    let (cx, _view, calls, _dir) = start(cx, true);
    wake(cx, Wake::Tray(TrayAction::Toggle));
    wake(cx, Wake::Tray(TrayAction::Show));
    wake(cx, Wake::Tray(TrayAction::Show));
    assert_eq!(calls.borrow().clone(), vec![Shown::Hide, Shown::Show, Shown::Show]);
}

#[gpui_kit::test]
fn closing_the_window_hides_it_and_keeps_it(cx: &mut TestAppContext) {
    let (cx, _view, calls, _dir) = start(cx, true);
    assert!(!cx.simulate_close());
    assert_eq!(calls.borrow().clone(), vec![Shown::Hide]);
    assert!(cx.update(|_, cx| Background::is_hidden(cx)));
}

#[gpui_kit::test]
fn closing_after_quit_closes(cx: &mut TestAppContext) {
    let (cx, _view, calls, _dir) = start(cx, true);
    wake(cx, Wake::Tray(TrayAction::Quit));
    assert!(cx.update(|_, cx| Background::is_quitting(cx)));
    assert!(cx.simulate_close());
    assert!(calls.borrow().is_empty());
}

#[gpui_kit::test]
fn closing_on_linux_closes(cx: &mut TestAppContext) {
    let (cx, _view, calls, _dir) = start(cx, false);
    assert!(cx.simulate_close());
    assert!(calls.borrow().is_empty());
}

#[gpui_kit::test]
fn a_registered_hotkey_reaches_the_tray_callback(cx: &mut TestAppContext) {
    let (cx, _view, _calls, _dir) = start(cx, true);
    let seen: Rc<RefCell<Vec<HotkeyState>>> = Rc::default();
    let got = Rc::clone(&seen);
    cx.update(|_, cx| Background::on_hotkey_change(move |state, _| got.borrow_mut().push(state.clone()), cx));
    let state = cx.update(|_, cx| Background::register("CommandOrControl+Alt+N", cx));
    let expected = HotkeyState { hotkey: "CommandOrControl+Alt+N".to_owned(), registered: true, fallback: false };
    assert_eq!(state, Some(expected.clone()));
    assert_eq!(seen.borrow().clone(), vec![expected.clone()]);
    assert_eq!(cx.update(|_, cx| Background::hotkey(cx)), Some(expected));
}

#[gpui_kit::test]
fn a_window_without_the_background_closes_as_before(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("a scratch folder");
    write(dir.path(), &json!({ "schemaVersion": 1, "settings": {}, "folders": [], "vaults": [], "notes": [] }));
    let opened = open_at(dir.path(), NOW);
    cx.update(gpui_kit::init);
    let (_view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.run_until_parked();
    assert!(cx.simulate_close());
}

#[gpui_kit::test]
fn the_first_show_after_a_hidden_start_places_the_window_where_the_platform_needs_it(cx: &mut TestAppContext) {
    let (cx, _view, calls, _dir) = start(cx, true);
    cx.update(|_, cx| Background::start_hidden(cx));
    assert!(cx.update(|_, cx| Background::is_hidden(cx)));
    wake(cx, Wake::Tray(TrayAction::Show));
    assert!(!cx.update(|_, cx| Background::is_hidden(cx)));
    let first: &[Shown] = if FIRST_SHOW_PLACES_ITSELF { &[] } else { &[Shown::Show] };
    assert_eq!(calls.borrow().clone(), first, "Windows shows a never-shown window through its saved placement");
    wake(cx, Wake::Tray(TrayAction::Toggle));
    wake(cx, Wake::Tray(TrayAction::Show));
    let mut later = first.to_vec();
    later.extend([Shown::Hide, Shown::Show]);
    assert_eq!(calls.borrow().clone(), later, "every later show uses the shower");
}
