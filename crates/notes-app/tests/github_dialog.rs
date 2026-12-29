use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use notes_app::band::Os;
use notes_app::copy_button::{COPY_CONFIRM, COPY_FAILED, CopyFace, CopyState, reads_back, system_clipboard};
use notes_app::github_dialog::{
    CODE_COPIED, CODE_HINT, COPY_CODE, COPY_FAILED_ERROR, CREATE, GithubDialog, INTRO, OTHER_COMPUTER, SIGNED_OUT, Step, USE_REPO, WAIT_POLL, chosen_repo, code_label, copy_fill,
    minutes_left, not_github_text, repo_hint, same_repo, wait_text,
};
use notes_app::library::{LIBRARY_FILE, OpenLibrary, open, open_read_only};
use notes_app::library_dialog::GithubSource;
use notes_app::settings_dialog::{READ_ONLY_NOTE, SettingsDialog, localize};
use notes_app::theme::{DARK, LIGHT};
use notes_app::window::NotesWindow;
use notes_core::github::{DryMode, GitHub, GitHubOptions, GitHubSession, Http, HttpRequest, HttpResponse, Repo, SignIn, TokenStore, account_sentence};
use notes_core::model::Settings;
use notes_core::store::Store;
use proptest::prelude::*;
use serde_json::{Value, json};

const NOW: i64 = 1_797_724_800_000;
const PRIMARY: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
const MADE_BY_NOTES: &str = "Notes, synced by the Notes app";

struct Kept(Mutex<Option<SignIn>>);

impl TokenStore for Kept {
    fn can_keep(&self) -> bool {
        true
    }

    fn read(&self) -> Option<SignIn> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn write(&self, sign_in: &SignIn) -> Result<(), String> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(sign_in.clone());
        Ok(())
    }

    fn clear(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

#[derive(Default)]
struct FakeGitHub {
    grant: AtomicBool,
    fail_code: AtomicBool,
    expire: AtomicBool,
    repos_status: AtomicUsize,
    verification: Mutex<String>,
    repos: Mutex<Vec<Value>>,
    polls: AtomicUsize,
    created: Mutex<Vec<String>>,
}

impl FakeGitHub {
    fn new() -> Arc<Self> {
        let fake = Self::default();
        *fake.verification.lock().unwrap_or_else(PoisonError::into_inner) = "https://github.com/login/device".to_owned();
        *fake.repos.lock().unwrap_or_else(PoisonError::into_inner) = vec![repo("journal", ""), repo("notes", MADE_BY_NOTES)];
        Arc::new(fake)
    }
}

fn repo(name: &str, description: &str) -> Value {
    json!({ "name": name, "full_name": format!("you/{name}"), "clone_url": format!("https://github.com/you/{name}.git"), "description": description })
}

fn answer(status: u16, body: &Value) -> Result<HttpResponse, String> {
    Ok(HttpResponse { status, text: body.to_string() })
}

impl Http for FakeGitHub {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let url = request.url.as_str();
        if url.ends_with("/login/device/code") {
            if self.fail_code.load(Ordering::SeqCst) {
                return answer(500, &json!({ "message": "Server Error" }));
            }
            let uri = self.verification.lock().unwrap_or_else(PoisonError::into_inner).clone();
            return answer(200, &json!({ "device_code": "dev", "user_code": "WDJB-MJHT", "verification_uri": uri, "expires_in": 900, "interval": 1 }));
        }
        if url.ends_with("/login/oauth/access_token") {
            self.polls.fetch_add(1, Ordering::SeqCst);
            if self.expire.load(Ordering::SeqCst) {
                return answer(200, &json!({ "error": "expired_token" }));
            }
            return if self.grant.load(Ordering::SeqCst) { answer(200, &json!({ "access_token": "token-2" })) } else { answer(200, &json!({ "error": "authorization_pending" })) };
        }
        if url.ends_with("/user") {
            return answer(200, &json!({ "login": "you" }));
        }
        if url.contains("/user/repos") && request.method == "GET" {
            let status = self.repos_status.load(Ordering::SeqCst);
            if status != 0 {
                return answer(u16::try_from(status).unwrap_or(500), &json!({ "message": "Bad credentials" }));
            }
            return answer(200, &Value::Array(self.repos.lock().unwrap_or_else(PoisonError::into_inner).clone()));
        }
        if url.contains("/user/repos") && request.method == "POST" {
            let body: Value = serde_json::from_str(request.body.as_deref().unwrap_or("{}")).unwrap_or(Value::Null);
            let name = body.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
            if name == "journal" {
                return answer(422, &json!({ "message": "Repository creation failed: name already exists on this account" }));
            }
            self.created.lock().unwrap_or_else(PoisonError::into_inner).push(name.clone());
            return answer(201, &repo(&name, MADE_BY_NOTES));
        }
        answer(404, &json!({ "message": "Not Found" }))
    }
}

fn session_on(fake: &Arc<FakeGitHub>, login: Option<&str>) -> Arc<GitHubSession> {
    let http: Arc<dyn Http> = Arc::clone(fake) as Arc<dyn Http>;
    let github = GitHub::new(GitHubOptions {
        http,
        sleep: Box::new(|_| std::thread::sleep(Duration::from_millis(1))),
        now: Box::new(|| NOW),
        client_id: Some("client".to_owned()),
        web_base: Some("https://github.com".to_owned()),
        api_base: Some("https://api.github.com".to_owned()),
    });
    let kept = Kept(Mutex::new(login.map(|login| SignIn { token: "token-1".to_owned(), login: login.to_owned() })));
    Arc::new(GitHubSession::new(Box::new(kept), github, DryMode::Off, Box::new(|_| {})))
}

fn library(settings: Value) -> Value {
    json!({
        "schemaVersion": 1,
        "settings": settings,
        "folders": [],
        "vaults": [],
        "notes": [{ "id": "n1", "title": "First", "body": "Hello", "tags": [], "folderId": null, "pinned": false, "createdAt": NOW, "updatedAt": NOW }],
    })
}

fn writable(dir: &std::path::Path) -> OpenLibrary {
    let mut opened = open(dir, false);
    let store = std::mem::replace(&mut opened.store, Store::new(dir));
    opened.store = store.with_clock(Arc::new(|| NOW));
    opened
}

struct Opened<'a> {
    cx: &'a mut VisualTestContext,
    view: Entity<NotesWindow>,
    fake: Arc<FakeGitHub>,
    session: Arc<GitHubSession>,
    _dir: tempfile::TempDir,
}

fn start<'a>(cx: &'a mut TestAppContext, settings: Value, login: Option<&str>) -> Opened<'a> {
    start_on(cx, settings, login, false)
}

fn start_on<'a>(cx: &'a mut TestAppContext, settings: Value, login: Option<&str>, read_only: bool) -> Opened<'a> {
    let dir = tempfile::tempdir().expect("a scratch folder");
    std::fs::write(dir.path().join(LIBRARY_FILE), library(settings).to_string()).expect("the library is written");
    let opened = if read_only { open_read_only(dir.path()) } else { writable(dir.path()) };
    let fake = FakeGitHub::new();
    let session = session_on(&fake, login);
    let given = Arc::clone(&session);
    cx.update(gpui_kit::init);
    cx.update(|cx| cx.set_global(GithubSource(Rc::new(move || Arc::clone(&given)))));
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1280.0), px(800.0)));
    cx.run_until_parked();
    Opened { cx, view, fake, session, _dir: dir }
}

fn dialog(o: &mut Opened<'_>) -> Entity<GithubDialog> {
    o.view.read_with(o.cx, |w, _| w.github_dialog().clone())
}

fn settings(o: &mut Opened<'_>) -> Entity<SettingsDialog> {
    o.view.read_with(o.cx, |w, _| w.settings_dialog().clone())
}

fn saved(o: &mut Opened<'_>) -> Settings {
    o.view.read_with(o.cx, |w, _| w.library().store.settings().clone())
}

fn click(o: &mut Opened<'_>, selector: &'static str) {
    let at = o.cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn")).center();
    o.cx.simulate_click(at, Modifiers::none());
    o.cx.run_until_parked();
}

fn step(o: &mut Opened<'_>) -> Step {
    let d = dialog(o);
    d.read_with(o.cx, |d, _| d.step())
}

fn settle(o: &mut Opened<'_>, done: impl Fn(&mut Opened<'_>) -> bool) {
    for _ in 0..400 {
        o.cx.executor().advance_clock(WAIT_POLL);
        o.cx.run_until_parked();
        if done(o) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the sign-in did not finish");
}

fn open_github(o: &mut Opened<'_>) {
    let ran = o.view.update_in(o.cx, |w, window, cx| w.run_command("github", window, cx));
    assert!(ran);
    o.cx.run_until_parked();
    let d = dialog(o);
    assert!(d.read_with(o.cx, |d, _| d.is_open()), "the palette's Sync with GitHub opens the dialog");
}

fn toast(o: &mut Opened<'_>) -> Option<(String, Option<String>)> {
    o.view.read_with(o.cx, |w, cx| {
        let toast = w.toast().read(cx);
        toast.message().map(|m| (m.to_owned(), toast.action_label().map(str::to_owned)))
    })
}

#[test]
fn the_code_line_counts_whole_minutes_and_never_says_zero() {
    assert_eq!(minutes_left(NOW + 15 * 60_000, NOW), 15);
    assert_eq!(minutes_left(NOW + 89_000, NOW), 1);
    assert_eq!(minutes_left(NOW + 91_000, NOW), 2);
    assert_eq!(minutes_left(NOW - 5_000, NOW), 1, "an expired code still reads one minute, as in notes-app");
    assert_eq!(wait_text(NOW + 15 * 60_000, NOW), "Waiting for github.com… the code expires in 15 min.");
    assert_eq!(code_label("WDJB-MJHT"), "Code W D J B - M J H T");
}

#[test]
fn the_repository_in_use_or_the_one_notes_made_is_chosen_first() {
    let repos = |names: &[(&str, bool)]| -> Vec<Repo> {
        names
            .iter()
            .map(|(name, made)| Repo { name: (*name).to_owned(), full_name: format!("you/{name}"), clone_url: format!("https://github.com/you/{name}.git"), from_notes: *made })
            .collect()
    };
    let list = repos(&[("journal", false), ("notes", true), ("work", false)]);
    assert_eq!(chosen_repo(&list, ""), Some(1), "the repository Notes made");
    assert_eq!(chosen_repo(&list, "https://github.com/You/Work/"), Some(2), "the one in use wins, whatever its case or ending");
    assert_eq!(chosen_repo(&repos(&[("journal", false)]), ""), None, "otherwise a new repository");
    assert!(same_repo("https://github.com/you/notes.git", "https://GitHub.com/you/notes"));
    assert!(same_repo(" https://github.com/you/notes.git/ ", "https://github.com/you/notes"));
    assert!(!same_repo("https://github.com/you/notes", "https://github.com/you/notes2"));
    assert_eq!(repo_hint("you", false), "Signed in as you. Pick where the notes go.");
    assert_eq!(repo_hint("you", true), format!("Signed in as you. Pick where the notes go.{OTHER_COMPUTER}"));
    assert_eq!(not_github_text("https://evil.test/x"), "GitHub gave a sign-in page that is not on github.com, so Notes did not open it: https://evil.test/x");
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, rng_seed: proptest::test_runner::RngSeed::Fixed(73), ..ProptestConfig::default() })]

    #[test]
    fn same_repo_ignores_case_spaces_and_the_git_ending_and_is_symmetric(owner in "[a-z][a-z0-9-]{0,10}", name in "[a-z][a-z0-9._-]{0,12}", git: bool, slash: bool, upper: bool) {
        let plain = format!("https://github.com/{owner}/{name}");
        let mut other = plain.clone();
        if git {
            other.push_str(".git");
        }
        if slash {
            other.push('/');
        }
        if upper {
            other = other.to_uppercase();
        }
        prop_assert!(same_repo(&plain, &other));
        prop_assert!(same_repo(&other, &plain));
        let longer = format!("{plain}x");
        prop_assert!(!same_repo(&plain, &longer), "another name is another repository");
    }
}

fn at_code_step(o: &mut Opened<'_>) -> Entity<GithubDialog> {
    open_github(o);
    click(o, "github-primary");
    assert_eq!(step(o), Step::Code);
    dialog(o)
}

fn copy_state(o: &mut Opened<'_>) -> CopyState {
    let d = dialog(o);
    d.read_with(o.cx, |d, _| d.copy_state())
}

fn wait_for(o: &mut Opened<'_>, time: Duration) {
    o.cx.executor().advance_clock(time);
    o.cx.run_until_parked();
}

fn copy_width(o: &mut Opened<'_>) -> f32 {
    f32::from(o.cx.debug_bounds("github-copy").expect("Copy code is drawn").size.width)
}

#[test]
fn each_copy_state_has_its_own_icon_and_words_and_wayland_skips_the_read_back() {
    assert_eq!(COPY_CODE.of(CopyState::Idle), CopyFace { icon: None, label: "Copy code" });
    assert_eq!(COPY_CODE.of(CopyState::Copied), CopyFace { icon: Some("icons/check.svg"), label: "Copied" });
    assert_eq!(COPY_CODE.of(CopyState::Failed), CopyFace { icon: Some("icons/circle-alert.svg"), label: COPY_FAILED });
    assert!(!reads_back("Wayland"), "Wayland hands the clipboard over later, so reading it back at once would report a false failure");
    assert!(reads_back("X11") && reads_back(""), "X11, macOS and Windows read their own copy straight back");
}

#[gpui_kit::test]
async fn copy_code_says_copied_for_two_seconds_and_no_less(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), None);
    let d = at_code_step(&mut o);
    let idle_width = copy_width(&mut o);
    assert_eq!(copy_state(&mut o), CopyState::Idle);
    assert!(o.cx.debug_bounds("github-copy-status").is_none(), "nothing is announced before a copy");
    click(&mut o, "github-copy");
    assert_eq!(copy_state(&mut o), CopyState::Copied);
    assert_eq!(d.read_with(o.cx, |d, _| d.announcement()), Some(CODE_COPIED));
    assert!(o.cx.debug_bounds("github-copy-status").is_some(), "the result is announced to screen readers");
    assert!((copy_width(&mut o) - idle_width).abs() < 0.01, "the button keeps its width");
    wait_for(&mut o, COPY_CONFIRM - Duration::from_millis(1));
    assert_eq!(copy_state(&mut o), CopyState::Copied, "still Copied a moment before two seconds");
    wait_for(&mut o, Duration::from_millis(1));
    assert_eq!(copy_state(&mut o), CopyState::Idle, "back to Copy code at two seconds");
    assert!(o.cx.debug_bounds("github-copy-status").is_none());
    assert_eq!(d.read_with(o.cx, |d, _| d.error().to_owned()), "");
    click(&mut o, "github-close");
}

#[gpui_kit::test]
async fn a_second_copy_while_copied_starts_the_two_seconds_again(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), None);
    at_code_step(&mut o);
    click(&mut o, "github-copy");
    wait_for(&mut o, Duration::from_millis(1500));
    o.cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(String::new()));
    click(&mut o, "github-copy");
    assert_eq!(o.cx.read_from_clipboard().and_then(|c| c.text()), Some("WDJB-MJHT".to_owned()), "the second click copies again");
    wait_for(&mut o, Duration::from_millis(1500));
    assert_eq!(copy_state(&mut o), CopyState::Copied, "three seconds after the first click it still says Copied");
    wait_for(&mut o, Duration::from_millis(500));
    assert_eq!(copy_state(&mut o), CopyState::Idle);
    click(&mut o, "github-close");
}

#[gpui_kit::test]
async fn a_failed_copy_says_so_in_the_button_and_the_error_line_and_never_turns_green(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), None);
    let d = at_code_step(&mut o);
    let idle_width = copy_width(&mut o);
    d.update(o.cx, |d, _| d.set_clipboard(|_, _| false));
    click(&mut o, "github-copy");
    assert_eq!(copy_state(&mut o), CopyState::Failed);
    for theme in [&LIGHT, &DARK] {
        assert_eq!(copy_fill(theme, CopyState::Failed), copy_fill(theme, CopyState::Idle), "a failed copy keeps the plain fill");
        assert_eq!(copy_fill(theme, CopyState::Copied).0, theme.ok_fill, "only a copy that worked turns green");
    }
    assert_eq!(d.read_with(o.cx, |d, _| d.announcement()), Some(COPY_FAILED));
    assert_eq!(d.read_with(o.cx, |d, _| d.error().to_owned()), COPY_FAILED_ERROR);
    assert!((copy_width(&mut o) - idle_width).abs() < 0.01, "the button keeps its width when the copy fails");
    wait_for(&mut o, COPY_CONFIRM);
    assert_eq!(copy_state(&mut o), CopyState::Idle);
    assert_eq!(d.read_with(o.cx, |d, _| d.error().to_owned()), COPY_FAILED_ERROR, "the error line stays until a copy works");
    d.update(o.cx, |d, _| d.set_clipboard(system_clipboard));
    click(&mut o, "github-copy");
    assert_eq!(copy_state(&mut o), CopyState::Copied);
    assert_eq!(d.read_with(o.cx, |d, _| d.error().to_owned()), "", "a copy that works clears the error line");
    click(&mut o, "github-close");
}

#[gpui_kit::test]
async fn open_github_shows_the_same_confirmation_on_copy_code(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), None);
    at_code_step(&mut o);
    click(&mut o, "github-primary");
    assert_eq!(o.cx.opened_url().as_deref(), Some("https://github.com/login/device"));
    assert_eq!(copy_state(&mut o), CopyState::Copied, "opening github.com copies the code and says so");
    let d = dialog(&mut o);
    d.update(o.cx, |d, _| d.set_clipboard(|_, _| false));
    wait_for(&mut o, COPY_CONFIRM);
    click(&mut o, "github-primary");
    assert_eq!(copy_state(&mut o), CopyState::Failed, "and says so when that copy fails");
    click(&mut o, "github-close");
    assert_eq!(copy_state(&mut o), CopyState::Idle, "closing the dialog drops the confirmation");
}

#[gpui_kit::test]
async fn the_code_step_shows_the_code_and_minutes_left_and_open_copies_it(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), None);
    open_github(&mut o);
    let d = dialog(&mut o);
    assert_eq!(step(&mut o), Step::SignedOut);
    assert_eq!(d.read_with(o.cx, |d, _| d.hint().to_owned()), localize(INTRO, Os::CURRENT));
    click(&mut o, "github-primary");
    assert_eq!(step(&mut o), Step::Code);
    assert_eq!(d.read_with(o.cx, |d, _| d.code().map(|c| c.user_code.clone())), Some("WDJB-MJHT".to_owned()));
    assert_eq!(d.read_with(o.cx, |d, _| d.hint().to_owned()), CODE_HINT);
    assert_eq!(d.read_with(o.cx, |d, _| d.wait_line()), "Waiting for github.com… the code expires in 15 min.");
    assert!(o.cx.debug_bounds("github-code").is_some() && o.cx.debug_bounds("github-wait").is_some());
    click(&mut o, "github-copy");
    assert_eq!(o.cx.read_from_clipboard().and_then(|c| c.text()), Some("WDJB-MJHT".to_owned()), "Copy code puts the code on the clipboard");
    o.cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(String::new()));
    click(&mut o, "github-primary");
    assert_eq!(o.cx.opened_url().as_deref(), Some("https://github.com/login/device"), "Open github.com opens GitHub's page");
    assert_eq!(o.cx.read_from_clipboard().and_then(|c| c.text()), Some("WDJB-MJHT".to_owned()), "and copies the code first");
    assert!(o.session.has_pending(), "the sign-in waits for github.com");
    click(&mut o, "github-close");
}

#[gpui_kit::test]
async fn a_sign_in_page_that_is_not_on_github_is_not_opened(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), None);
    *o.fake.verification.lock().unwrap_or_else(PoisonError::into_inner) = "https://github.evil.test/device".to_owned();
    open_github(&mut o);
    click(&mut o, "github-primary");
    click(&mut o, "github-primary");
    let d = dialog(&mut o);
    assert_eq!(d.read_with(o.cx, |d, _| d.error().to_owned()), not_github_text("https://github.evil.test/device"));
    assert_eq!(o.cx.opened_url(), None);
    click(&mut o, "github-close");
}

#[gpui_kit::test]
async fn closing_the_dialog_cancels_the_sign_in(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), None);
    open_github(&mut o);
    click(&mut o, "github-primary");
    assert_eq!(step(&mut o), Step::Code);
    assert!(o.session.has_pending());
    o.cx.simulate_keystrokes("escape");
    o.cx.run_until_parked();
    let d = dialog(&mut o);
    assert!(!d.read_with(o.cx, |d, _| d.is_open()), "Escape closes it");
    assert!(!o.session.has_pending(), "closing cancels the sign-in");
    let polls = o.fake.polls.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(30));
    o.cx.run_until_parked();
    assert!(o.fake.polls.load(Ordering::SeqCst) <= polls + 1, "GitHub is no longer asked");
    o.fake.grant.store(true, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(30));
    o.cx.run_until_parked();
    assert!(!o.session.status().signed_in, "a code entered after closing signs nothing in");
    assert!(!d.read_with(o.cx, |d, _| d.is_open()));
}

#[gpui_kit::test]
async fn signing_in_lists_the_repositories_and_choosing_one_sets_the_remote(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), None);
    open_github(&mut o);
    click(&mut o, "github-primary");
    o.fake.grant.store(true, Ordering::SeqCst);
    settle(&mut o, |o| step(o) == Step::Repo && !dialog(o).read_with(o.cx, |d, _| d.is_loading()));
    let d = dialog(&mut o);
    assert!(o.session.status().signed_in);
    assert_eq!(d.read_with(o.cx, |d, _| d.repos().iter().map(|r| r.full_name.clone()).collect::<Vec<_>>()), ["you/journal", "you/notes"]);
    assert_eq!(d.read_with(o.cx, |d, _| d.choice()), Some(1), "the repository Notes made is picked");
    assert_eq!(d.read_with(o.cx, |d, _| d.hint().to_owned()), repo_hint("you", true));
    assert_eq!(d.read_with(o.cx, |d, _| d.primary_label()), USE_REPO);
    click(&mut o, "github-repo-trigger");
    assert!(d.read_with(o.cx, |d, _| d.menu_open()));
    assert!(o.cx.debug_bounds("github-repo-option-0").is_some() && o.cx.debug_bounds("github-repo-option-2").is_some());
    click(&mut o, "github-repo-option-1");
    assert_eq!(d.read_with(o.cx, |d, _| d.choice()), Some(0));
    click(&mut o, "github-primary");
    assert!(!d.read_with(o.cx, |d, _| d.is_open()), "the dialog closes once the repository is set");
    let now = saved(&mut o);
    assert!(now.git_enabled, "history turns on");
    assert_eq!(now.git_remote, "https://github.com/you/journal.git");
    let library = o.view.read_with(o.cx, |w, _| w.library_dialog().clone());
    assert_eq!(library.read_with(o.cx, |d, _| d.status().map(|s| s.remote.clone())), Some("https://github.com/you/journal.git".to_owned()), "history syncs with it");
}

#[gpui_kit::test]
async fn choosing_a_repository_with_enter_keeps_the_keyboard_on_the_select(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), Some("you"));
    open_github(&mut o);
    settle(&mut o, |o| step(o) == Step::Repo && !dialog(o).read_with(o.cx, |d, _| d.is_loading()));
    let d = dialog(&mut o);
    click(&mut o, "github-repo-trigger");
    o.cx.simulate_keystrokes("up up up enter");
    o.cx.run_until_parked();
    assert_eq!(d.read_with(o.cx, |d, _| (d.choice(), d.menu_open())), (None, false));
    o.cx.simulate_keystrokes("enter");
    o.cx.run_until_parked();
    assert!(d.read_with(o.cx, |d, _| d.menu_open()), "Enter opens the menu again without a click");
}

#[gpui_kit::test]
async fn a_new_repository_needs_a_good_name_and_is_created_private(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), Some("you"));
    *o.fake.repos.lock().unwrap_or_else(PoisonError::into_inner) = Vec::new();
    open_github(&mut o);
    let d = dialog(&mut o);
    assert_eq!(step(&mut o), Step::Repo, "a kept sign-in goes straight to the repository");
    assert_eq!(d.read_with(o.cx, |d, _| d.choice()), None, "with no repository to reuse, a new one");
    assert_eq!(d.read_with(o.cx, |d, _| d.primary_label()), CREATE);
    assert!(o.cx.debug_bounds("github-name").is_some());
    d.update_in(o.cx, |d, window, cx| d.set_name("my notes", window, cx));
    o.cx.run_until_parked();
    assert_eq!(d.read_with(o.cx, |d, _| d.error().to_owned()), "A repository name uses letters, digits, dots, dashes and underscores, and does not end in .git.");
    assert!(!d.read_with(o.cx, |d, cx| d.primary_enabled(cx)));
    d.update_in(o.cx, |d, window, cx| d.set_name("  ", window, cx));
    assert_eq!(d.read_with(o.cx, |d, _| d.error().to_owned()), "Give the repository a name.");
    d.update_in(o.cx, |d, window, cx| d.set_name("journal", window, cx));
    assert_eq!(d.read_with(o.cx, |d, _| d.error().to_owned()), "");
    click(&mut o, "github-primary");
    assert!(d.read_with(o.cx, |d, _| d.is_open()));
    assert_eq!(
        d.read_with(o.cx, |d, _| d.error().to_owned()),
        "You already have a repository called journal. Pick it from the list or choose another name.",
        "GitHub's refusal stays on screen; notes-app clears it when the button comes back"
    );
    d.update_in(o.cx, |d, window, cx| d.set_name("garden", window, cx));
    click(&mut o, "github-primary");
    assert!(!d.read_with(o.cx, |d, _| d.is_open()));
    assert_eq!(o.fake.created.lock().unwrap_or_else(PoisonError::into_inner).clone(), ["garden"]);
    assert_eq!(saved(&mut o).git_remote, "https://github.com/you/garden.git");
}

#[gpui_kit::test]
async fn settings_history_shows_the_account_and_sign_out_clears_it(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), Some("you"));
    o.cx.simulate_keystrokes(&format!("{PRIMARY}-,"));
    o.cx.run_until_parked();
    click(&mut o, "nav-set-history");
    assert!(o.cx.debug_bounds("git-enabled").is_some() && o.cx.debug_bounds("github-account").is_some());
    let s = settings(&mut o);
    let account = s.read_with(o.cx, |s, _| s.github_status().cloned());
    assert_eq!(account_sentence(account.as_ref()), "Signed in to GitHub as you.");
    click(&mut o, "github-settings");
    let d = dialog(&mut o);
    assert!(d.read_with(o.cx, |d, _| d.is_open()), "the account button opens Sync with GitHub over Settings");
    assert!(s.read_with(o.cx, |s, _| s.is_open()), "Settings stays open beneath");
    assert_eq!(step(&mut o), Step::Repo);
    click(&mut o, "github-sign-out");
    assert!(!o.session.status().signed_in);
    assert_eq!(step(&mut o), Step::SignedOut, "the dialog goes back to Sign in");
    assert_eq!(toast(&mut o), Some((SIGNED_OUT.to_owned(), Some("Open".to_owned()))));
    let account = s.read_with(o.cx, |s, _| s.github_status().cloned());
    assert_eq!(account_sentence(account.as_ref()), "Not signed in to GitHub. Sign in so Notes can sync with your account and choose the repository.", "the account line clears");
    let facts = o.view.update_in(o.cx, |w, window, cx| w.facts(window, cx));
    assert!(!facts.github_signed_in, "the palette stops offering Sign out");
    click(&mut o, "github-close");
    assert!(s.read_with(o.cx, |s, _| s.is_open()), "closing goes back to Settings");
}

#[gpui_kit::test]
async fn the_history_switch_in_settings_turns_history_on_when_saved(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({ "gitEnabled": false }), None);
    let library = o.view.read_with(o.cx, |w, _| w.library_dialog().clone());
    assert_eq!(library.read_with(o.cx, |d, _| d.status().map(|s| s.enabled)), Some(false));
    o.cx.simulate_keystrokes(&format!("{PRIMARY}-,"));
    o.cx.run_until_parked();
    click(&mut o, "nav-set-history");
    click(&mut o, "git-enabled");
    let s = settings(&mut o);
    assert_eq!(s.read_with(o.cx, |s, _| s.draft().unsaved_line()), "Not saved yet: Keep a git history.");
    click(&mut o, "settings-save");
    assert!(saved(&mut o).git_enabled);
    assert_eq!(library.read_with(o.cx, |d, _| d.status().map(|s| s.enabled)), Some(true), "history starts without a restart");
    assert_eq!(library.read_with(o.cx, |d, _| d.status().map(|s| s.commits)), Some(1), "and keeps a first version, as notes-app does");
}

#[gpui_kit::test]
async fn a_repository_set_while_settings_is_open_keeps_the_settings_draft(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), Some("you"));
    o.cx.simulate_keystrokes(&format!("{PRIMARY}-,"));
    o.cx.run_until_parked();
    click(&mut o, "nav-set-appearance");
    click(&mut o, "scheme-forest");
    click(&mut o, "nav-set-history");
    click(&mut o, "github-settings");
    let d = dialog(&mut o);
    assert_eq!(d.read_with(o.cx, |d, _| d.choice()), Some(1));
    click(&mut o, "github-primary");
    assert!(!d.read_with(o.cx, |d, _| d.is_open()));
    let s = settings(&mut o);
    assert_eq!(s.read_with(o.cx, |s, _| s.draft().saved().git_remote.clone()), "https://github.com/you/notes.git", "Settings sees the new repository");
    assert_eq!(s.read_with(o.cx, |s, _| s.draft().dirty_keys().join(",")), "colorScheme", "and keeps the change waiting to be saved");
    click(&mut o, "settings-save");
    let now = saved(&mut o);
    assert_eq!((now.color_scheme.as_str(), now.git_remote.as_str()), ("forest", "https://github.com/you/notes.git"));
}

#[gpui_kit::test]
async fn the_history_dialog_with_no_repository_offers_github(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), None);
    o.view.update_in(o.cx, |w, window, cx| w.open_library(window, cx));
    o.cx.run_until_parked();
    let library = o.view.read_with(o.cx, |w, _| w.library_dialog().clone());
    assert_eq!(library.read_with(o.cx, |d, _| d.primary_label()), Some("Sync with GitHub…"));
    click(&mut o, "library-primary");
    assert!(!library.read_with(o.cx, |d, _| d.is_open()));
    let d = dialog(&mut o);
    assert!(d.read_with(o.cx, |d, _| d.is_open()));
    assert_eq!(step(&mut o), Step::SignedOut);
}

#[gpui_kit::test]
async fn enter_signs_in_and_then_opens_github(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), None);
    open_github(&mut o);
    o.cx.simulate_keystrokes("enter");
    o.cx.run_until_parked();
    assert_eq!(step(&mut o), Step::Code, "Enter presses Sign in with GitHub");
    o.cx.simulate_keystrokes("enter");
    o.cx.run_until_parked();
    assert_eq!(o.cx.opened_url().as_deref(), Some("https://github.com/login/device"), "and then Open github.com");
    click(&mut o, "github-close");
}

#[gpui_kit::test]
async fn a_failed_code_request_and_an_expired_code_say_why_on_the_first_step(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), None);
    o.fake.fail_code.store(true, Ordering::SeqCst);
    open_github(&mut o);
    click(&mut o, "github-primary");
    let d = dialog(&mut o);
    assert_eq!(step(&mut o), Step::SignedOut);
    assert_eq!(d.read_with(o.cx, |d, _| d.error().to_owned()), "GitHub said: Server Error");
    assert!(!d.read_with(o.cx, |d, _| d.is_busy()), "Sign in can be pressed again");
    o.fake.fail_code.store(false, Ordering::SeqCst);
    o.fake.expire.store(true, Ordering::SeqCst);
    click(&mut o, "github-primary");
    settle(&mut o, |o| step(o) == Step::SignedOut);
    assert_eq!(d.read_with(o.cx, |d, _| d.error().to_owned()), notes_core::github::EXPIRED);
}

#[gpui_kit::test]
async fn a_failed_repository_list_keeps_the_step_unless_github_refused_the_sign_in(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), Some("you"));
    o.fake.repos_status.store(500, Ordering::SeqCst);
    open_github(&mut o);
    let d = dialog(&mut o);
    assert_eq!(step(&mut o), Step::Repo, "a passing failure keeps the repository step");
    assert_eq!(d.read_with(o.cx, |d, _| d.error().to_owned()), "GitHub said: Bad credentials");
    click(&mut o, "github-close");
    o.fake.repos_status.store(401, Ordering::SeqCst);
    open_github(&mut o);
    assert_eq!(step(&mut o), Step::SignedOut, "a refused sign-in goes back to Sign in");
    assert_eq!(d.read_with(o.cx, |d, _| d.error().to_owned()), notes_core::github::REJECTED);
    assert!(!o.session.status().signed_in);
}

#[gpui_kit::test]
async fn closing_while_a_repository_is_made_still_uses_it(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), Some("you"));
    *o.fake.repos.lock().unwrap_or_else(PoisonError::into_inner) = Vec::new();
    open_github(&mut o);
    let d = dialog(&mut o);
    d.update_in(o.cx, |d, window, cx| {
        d.set_name("garden", window, cx);
        d.use_repo(cx);
        d.close(cx);
    });
    o.cx.run_until_parked();
    assert_eq!(saved(&mut o).git_remote, "https://github.com/you/garden.git", "a repository GitHub made is not thrown away");
}

#[gpui_kit::test]
async fn closing_while_signing_in_cancels_the_code_that_comes_back(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), None);
    open_github(&mut o);
    let d = dialog(&mut o);
    d.update_in(o.cx, |d, window, cx| {
        d.sign_in(window, cx);
        d.close(cx);
    });
    o.cx.run_until_parked();
    assert!(!o.session.has_pending(), "the late code is cancelled");
    assert!(!d.read_with(o.cx, |d, _| d.is_open()));
}

#[gpui_kit::test]
async fn a_repository_that_cannot_be_saved_says_why(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), Some("you"));
    open_github(&mut o);
    let file = o._dir.path().join(LIBRARY_FILE);
    std::fs::remove_file(&file).expect("the library file goes");
    std::fs::create_dir(&file).expect("a folder takes its place");
    std::fs::write(file.join("keep"), "x").expect("the folder is not empty");
    click(&mut o, "github-primary");
    let d = dialog(&mut o);
    assert!(d.read_with(o.cx, |d, _| d.is_open()));
    let error = d.read_with(o.cx, |d, _| d.error().to_owned());
    assert!(error.starts_with("Notes could not set the repository: "), "{error}");
}

#[gpui_kit::test]
async fn a_read_only_library_cannot_set_a_repository(cx: &mut TestAppContext) {
    let mut o = start_on(cx, json!({}), Some("you"), true);
    let facts = o.view.update_in(o.cx, |w, window, cx| w.facts(window, cx));
    assert!(!notes_app::commands::commands(&facts).iter().any(|c| c.id == "github"), "the palette leaves it out");
    o.view.update_in(o.cx, |w, window, cx| w.open_github(window, cx));
    o.cx.run_until_parked();
    let d = dialog(&mut o);
    assert_eq!(step(&mut o), Step::Repo);
    assert!(!d.read_with(o.cx, |d, cx| d.primary_enabled(cx)));
    d.update(o.cx, |d, cx| d.use_repo(cx));
    assert_eq!(d.read_with(o.cx, |d, _| d.error().to_owned()), READ_ONLY_NOTE);
    assert!(o.fake.created.lock().unwrap_or_else(PoisonError::into_inner).is_empty(), "nothing is made on GitHub");
}

#[gpui_kit::test]
async fn escape_closes_the_repository_menu_first_and_a_lost_sign_in_goes_back(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), Some("you"));
    open_github(&mut o);
    click(&mut o, "github-repo-trigger");
    let d = dialog(&mut o);
    assert!(d.read_with(o.cx, |d, _| d.menu_open()));
    o.cx.simulate_keystrokes("escape");
    o.cx.run_until_parked();
    assert!(!d.read_with(o.cx, |d, _| d.menu_open()));
    assert!(d.read_with(o.cx, |d, _| d.is_open()), "the dialog stays");
    o.session.sign_out();
    o.view.update(o.cx, |w, cx| w.refresh_github_status(cx));
    o.cx.run_until_parked();
    assert_eq!(step(&mut o), Step::SignedOut, "a sign-in lost elsewhere goes back to Sign in");
}

#[gpui_kit::test]
async fn sign_out_from_the_palette_says_where_to_remove_notes_on_github(cx: &mut TestAppContext) {
    let mut o = start(cx, json!({}), Some("you"));
    let ran = o.view.update_in(o.cx, |w, window, cx| w.run_command("githubSignOut", window, cx));
    assert!(ran);
    o.cx.run_until_parked();
    assert!(!o.session.status().signed_in);
    assert_eq!(toast(&mut o), Some((SIGNED_OUT.to_owned(), Some("Open".to_owned()))));
    let open = o.cx.debug_bounds("toast-action").expect("the Open button").center();
    o.cx.simulate_click(open, Modifiers::none());
    o.cx.run_until_parked();
    assert_eq!(o.cx.opened_url().as_deref(), Some(notes_app::github_dialog::APPLICATIONS));
}
