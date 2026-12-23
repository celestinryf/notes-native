use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, Entity, TestAppContext, VisualTestContext, Window, px, size};
use notes_app::background::{Background, MENU_ALWAYS_ON_TOP, MENU_OPEN_AT_LOGIN, SystemToggle, TrayAction, Wake, menu_action, starts_hidden};
use notes_app::hotkey::Registrar;
use notes_app::library::{LIBRARY_FILE, OpenLibrary, open};
use notes_app::system_settings::{
    LOGIN_NAME, LoginItem, System, SystemCalls, command_line, launch_agent_path, launch_agent_plist, login_item, manages_login, run_value, write_launch_agent,
};
use notes_app::window::{self, NotesWindow};
use notes_core::store::Store;
use serde_json::json;

const NOW: i64 = 1_797_724_800_000;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Call {
    Login(Option<LoginItem>),
    OnTop(bool),
}

type Calls = Rc<RefCell<Vec<Call>>>;

struct FakeSystem(Calls);

impl SystemCalls for FakeSystem {
    fn set_login_item(&mut self, item: Option<&LoginItem>) -> Result<(), String> {
        self.0.borrow_mut().push(Call::Login(item.cloned()));
        Ok(())
    }

    fn set_on_top(&mut self, on: bool, _: &mut Window) {
        self.0.borrow_mut().push(Call::OnTop(on));
    }
}

struct NoKeys;

impl Registrar for NoKeys {
    fn unregister_all(&mut self) {}

    fn register(&mut self, _: &str) -> bool {
        true
    }
}

fn item() -> LoginItem {
    LoginItem { exe: PathBuf::from("/Applications/Notes.app/Contents/MacOS/notes"), args: vec!["--hidden".to_owned()] }
}

fn writable(dir: &Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

struct Started<'a> {
    cx: &'a mut VisualTestContext,
    view: Entity<NotesWindow>,
    calls: Calls,
    seen: Rc<RefCell<Vec<(bool, bool)>>>,
    _dir: tempfile::TempDir,
}

async fn start(cx: &mut TestAppContext, settings: serde_json::Value, login: Option<LoginItem>, hidden: bool) -> Started<'_> {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let library = json!({ "schemaVersion": 1, "settings": settings, "folders": [], "vaults": [], "notes": [] });
    std::fs::write(dir.path().join(LIBRARY_FILE), library.to_string()).expect("the library is written");
    let opened = writable(dir.path());
    let calls: Calls = Rc::default();
    let seen: Rc<RefCell<Vec<(bool, bool)>>> = Rc::default();
    let (system, tray) = (Rc::clone(&calls), Rc::clone(&seen));
    cx.update(|cx| {
        gpui_kit::init(cx);
        Background::install(Box::new(NoKeys), Rc::new(|_, _: &mut Window, _: &mut App| {}), true, cx);
        Background::on_settings_change(move |s, _| tray.borrow_mut().push((s.open_at_login, s.always_on_top)), cx);
        System::install(Box::new(FakeSystem(system)), login, cx);
    });
    let data = dir.path().to_path_buf();
    let opening = cx.update(|cx| window::open_main(opened, hidden, data, cx));
    let (handle, view) = opening.await.expect("the window opens");
    let cx = VisualTestContext::from_window(handle, cx).into_mut();
    cx.simulate_resize(size(px(1100.0), px(720.0)));
    cx.run_until_parked();
    Started { cx, view, calls, seen, _dir: dir }
}

fn wake(cx: &mut VisualTestContext, wake: Wake) {
    cx.cx.update(|cx| Background::wake(wake, cx));
    cx.run_until_parked();
}

#[test]
fn the_login_item_command_line_quotes_what_windows_needs() {
    assert_eq!(
        command_line(&LoginItem { exe: PathBuf::from("C:\\Program Files\\Notes\\notes.exe"), args: vec!["--hidden".to_owned()] }),
        "\"C:\\Program Files\\Notes\\notes.exe\" --hidden"
    );
    let with_dir = LoginItem { exe: PathBuf::from("C:\\notes.exe"), args: vec!["--hidden".to_owned(), "--dir".to_owned(), "C:\\My Notes\\".to_owned()] };
    assert_eq!(command_line(&with_dir), "\"C:\\notes.exe\" --hidden --dir \"C:\\My Notes\\\\\"", "a trailing backslash is doubled before the closing quote");
    let odd = LoginItem { exe: PathBuf::from("n.exe"), args: vec![String::new(), "say \"hi\"".to_owned()] };
    assert_eq!(command_line(&odd), "\"n.exe\" \"\" \"say \\\"hi\\\"\"");
    assert_eq!(run_value(&with_dir), Ok(command_line(&with_dir)));
    let long = LoginItem { exe: PathBuf::from("C:\\notes.exe"), args: vec!["--dir".to_owned(), "x".repeat(260)] };
    assert!(run_value(&long).is_err(), "Windows ignores a Run value longer than 260 characters, so none is written");
    let wide = LoginItem { exe: PathBuf::from("n"), args: vec!["\u{1F4D3}".repeat(130)] };
    assert_eq!(command_line(&wide).chars().count(), 134);
    assert!(run_value(&wide).is_err(), "Windows counts UTF-16 units, and each of these is two");
}

#[test]
fn the_mac_launch_agent_starts_notes_hidden_at_login_and_is_removed_when_off() {
    let plist = launch_agent_plist(&LoginItem { exe: PathBuf::from("/Apps/Notes & Co/notes"), args: vec!["--hidden".to_owned()] });
    assert!(plist.contains("<string>/Apps/Notes &amp; Co/notes</string>\n    <string>--hidden</string>"), "{plist}");
    assert!(plist.contains("<key>RunAtLoad</key>\n  <true/>"));
    assert!(plist.contains("<key>ProcessType</key>\n  <string>Interactive</string>"), "a GUI app is not throttled");
    let home = tempfile::tempdir().expect("a scratch home");
    let path = launch_agent_path(home.path());
    assert!(path.ends_with("Library/LaunchAgents/com.celestinryf.notes.plist"));
    write_launch_agent(home.path(), Some(&item())).expect("written");
    assert_eq!(std::fs::read_to_string(&path).expect("the agent"), launch_agent_plist(&item()));
    write_launch_agent(home.path(), None).expect("removed");
    assert!(!path.exists());
    write_launch_agent(home.path(), None).expect("removing it again is fine");
}

#[test]
fn the_login_item_is_left_alone_when_the_environment_says_so_and_only_a_tray_app_starts_hidden() {
    assert_eq!(LOGIN_NAME, "Notes (native)", "notes-app's own login item is named Notes, so the port keeps out of its way");
    assert!(manages_login(None));
    assert!(manages_login(Some("0")));
    assert!(!manages_login(Some("1")));
    assert!(starts_hidden(true, true));
    assert!(!starts_hidden(true, false), "with no tray to bring it back, the window shows");
    assert!(!starts_hidden(false, true));
}

#[gpui_kit::test]
async fn a_hidden_start_opens_the_window_unshown_and_marks_it_hidden_and_always_on_top_holds_on_focus(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let hidden = cx.update(|cx| window::launch_options(true, cx));
    assert!(!hidden.show && !hidden.focus);
    let shown = cx.update(|cx| window::launch_options(false, cx));
    assert!(shown.show && shown.focus);
    cx.update(|cx| {
        Background::install(Box::new(NoKeys), Rc::new(|_, _: &mut Window, _: &mut App| {}), true, cx);
        assert!(!Background::is_hidden(cx));
        Background::start_hidden(cx);
        assert!(Background::is_hidden(cx), "the first hotkey press then shows it");
    });
    let s = start(cx, json!({ "openAtLogin": false, "alwaysOnTop": true }), None, true).await;
    assert!(s.cx.update(|_, cx| Background::is_hidden(cx)), "opened with --hidden, the window waits in the tray");
    s.calls.borrow_mut().clear();
    s.cx.update(|window, _| window.activate_window());
    s.cx.run_until_parked();
    assert_eq!(s.calls.borrow().clone(), [Call::OnTop(true)], "focus puts the window back on top, as notes-app does");
}

#[gpui_kit::test]
async fn each_setting_is_applied_once_at_start_and_once_per_change(cx: &mut TestAppContext) {
    let s = start(cx, json!({ "openAtLogin": true, "alwaysOnTop": false }), Some(item()), false).await;
    assert_eq!(s.calls.borrow().clone(), [Call::Login(Some(item())), Call::OnTop(false)]);
    s.calls.borrow_mut().clear();
    s.view.update_in(s.cx, |w, window, cx| w.apply_system(window, cx));
    assert!(s.calls.borrow().is_empty(), "nothing changed, so nothing is called again");
    s.view.update_in(s.cx, |w, window, cx| w.toggle_system_setting(SystemToggle::AlwaysOnTop, window, cx));
    s.view.update_in(s.cx, |w, window, cx| w.toggle_system_setting(SystemToggle::AlwaysOnTop, window, cx));
    s.view.update_in(s.cx, |w, window, cx| w.toggle_system_setting(SystemToggle::OpenAtLogin, window, cx));
    assert_eq!(s.calls.borrow().clone(), [Call::OnTop(true), Call::OnTop(false), Call::Login(None)]);
}

#[gpui_kit::test]
async fn the_tray_checkboxes_change_the_settings_and_show_them(cx: &mut TestAppContext) {
    let s = start(cx, json!({ "openAtLogin": false, "alwaysOnTop": false }), Some(item()), false).await;
    assert_eq!(menu_action(MENU_OPEN_AT_LOGIN), Some(TrayAction::Setting(SystemToggle::OpenAtLogin)));
    assert_eq!(menu_action(MENU_ALWAYS_ON_TOP), Some(TrayAction::Setting(SystemToggle::AlwaysOnTop)));
    assert_eq!(s.seen.borrow().clone(), [(false, false)], "the checkboxes start from the settings");
    wake(s.cx, Wake::Tray(TrayAction::Setting(SystemToggle::OpenAtLogin)));
    wake(s.cx, Wake::Tray(TrayAction::Setting(SystemToggle::AlwaysOnTop)));
    let settings = s.view.read_with(s.cx, |w, _| w.library().store.settings().clone());
    assert!(settings.open_at_login && settings.always_on_top, "both are saved");
    assert_eq!(s.seen.borrow().clone(), [(false, false), (true, false), (true, true)]);
    assert_eq!(s.calls.borrow()[2..].to_vec(), [Call::Login(Some(item())), Call::OnTop(true)]);
    let reopened = Store::new(s.view.read_with(s.cx, |w, _| w.library().store.dir.clone())).load();
    assert!(reopened.settings().open_at_login && reopened.settings().always_on_top, "the change is on disk");
}

#[gpui_kit::test]
async fn without_a_login_item_to_manage_only_always_on_top_is_applied(cx: &mut TestAppContext) {
    let s = start(cx, json!({ "openAtLogin": true, "alwaysOnTop": true }), None, false).await;
    assert_eq!(s.calls.borrow().clone(), [Call::OnTop(true)]);
    s.view.update_in(s.cx, |w, window, cx| w.toggle_system_setting(SystemToggle::OpenAtLogin, window, cx));
    assert_eq!(s.calls.borrow().clone(), [Call::OnTop(true)], "the setting is saved but no login item is written");
    assert!(!s.view.read_with(s.cx, |w, _| w.library().store.settings().open_at_login));
}

#[gpui_kit::test]
async fn settings_changed_on_disk_are_applied_when_the_library_is_saved(cx: &mut TestAppContext) {
    let s = start(cx, json!({ "openAtLogin": false, "alwaysOnTop": false, "gitEnabled": true }), Some(item()), false).await;
    s.calls.borrow_mut().clear();
    let file = s.view.read_with(s.cx, |w, _| w.library().store.dir.join(LIBRARY_FILE));
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("the library")).expect("json");
    doc["settings"]["alwaysOnTop"] = json!(true);
    std::fs::write(&file, doc.to_string()).expect("write");
    let dialog = s.view.read_with(s.cx, |w, _| w.library_dialog().clone());
    dialog.update(s.cx, |d, cx| d.save_now(cx));
    s.cx.run_until_parked();
    assert!(s.view.read_with(s.cx, |w, _| w.library().store.settings().always_on_top), "the outside change is merged");
    assert_eq!(s.calls.borrow().clone(), [Call::OnTop(true)], "and applied once");
}

#[test]
fn a_login_item_is_kept_only_for_a_writable_library_named_on_the_command_line() {
    let exe = || Some(PathBuf::from("/Apps/notes"));
    let args = || Some(vec!["--hidden".to_owned(), "--dir".to_owned(), "/notes".to_owned()]);
    let item = LoginItem { exe: PathBuf::from("/Apps/notes"), args: args().expect("args") };
    assert_eq!(login_item(true, args(), true, None, exe()), Some(item));
    assert_eq!(login_item(true, None, true, None, exe()), None, "the sample library opens with no --dir");
    assert_eq!(login_item(true, args(), false, None, exe()), None, "a read-only library leaves the login item alone");
    assert_eq!(login_item(true, args(), true, Some("1"), exe()), None, "NOTES_NO_LOGIN_ITEM=1");
    assert_eq!(login_item(false, args(), true, None, exe()), None, "Linux has none");
    assert_eq!(login_item(true, args(), true, None, None), None, "no path to the program, no item");
}

#[gpui_kit::test]
async fn the_tray_offers_start_at_login_when_a_login_item_is_managed(cx: &mut TestAppContext) {
    let s = start(cx, json!({}), Some(item()), false).await;
    assert!(s.cx.update(|_, cx| System::manages_login(cx)));
}

#[gpui_kit::test]
async fn the_tray_greys_out_start_at_login_when_no_login_item_is_managed(cx: &mut TestAppContext) {
    let s = start(cx, json!({}), None, false).await;
    assert!(!s.cx.update(|_, cx| System::manages_login(cx)));
}
