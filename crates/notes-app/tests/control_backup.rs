use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use gpui_kit::{Entity, TestAppContext, VisualTestContext, px, size};
use notes_app::background::{Background, Shown};
use notes_app::control_host::{self, Control, HostCall};
use notes_app::github_dialog::{GithubDialog, Step};
use notes_app::hotkey::Registrar;
use notes_app::library::{LIBRARY_FILE, OpenLibrary, open, open_read_only};
use notes_app::library_dialog::{GithubSource, SIGN_IN_STOPPED};
use notes_app::window::{CONTROL_READ_ONLY, CONTROL_UNSAVED, NotesWindow, agent_made_repo};
use notes_core::control::{HAS_COMMITS, Limits, already_signed_in};
use notes_core::control_client::{CliResult, run_cli};
use notes_core::github::{DryMode, GITHUB_CANCELLED, GitHub, GitHubOptions, GitHubSession, Http, HttpRequest, HttpResponse, SignIn, TokenStore};
use notes_core::store::{NoteInput, ScanOpts, Store};
use serde_json::{Value, json};

const NOW: i64 = 1_797_724_800_000;
const LONG: Duration = Duration::from_secs(30);
const CODE: &str = "WDJB-MJHT";
const URL: &str = "https://github.com/you/notes";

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
    granted: AtomicBool,
    revoked: AtomicBool,
    no_code: AtomicBool,
    codes: AtomicUsize,
}

impl Http for FakeGitHub {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let answer = |status: u16, body: Value| Ok(HttpResponse { status, text: body.to_string() });
        let url = request.url.as_str();
        if url.ends_with("/login/device/code") {
            self.codes.fetch_add(1, Ordering::SeqCst);
            if self.no_code.load(Ordering::SeqCst) {
                return answer(500, json!({ "message": "Server Error" }));
            }
            return answer(200, json!({ "device_code": "dev", "user_code": CODE, "verification_uri": "https://github.com/login/device", "expires_in": 900, "interval": 1 }));
        }
        if url.ends_with("/login/oauth/access_token") {
            let granted = self.granted.load(Ordering::SeqCst);
            return answer(200, if granted { json!({ "access_token": "token-2" }) } else { json!({ "error": "authorization_pending" }) });
        }
        if self.revoked.load(Ordering::SeqCst) {
            return answer(401, json!({ "message": "Bad credentials" }));
        }
        if url.ends_with("/user") {
            return answer(200, json!({ "login": "you" }));
        }
        if request.method == "GET" {
            return answer(200, json!([]));
        }
        let body: Value = request.body.as_deref().and_then(|b| serde_json::from_str(b).ok()).unwrap_or_default();
        let name = body["name"].as_str().unwrap_or_default();
        let made = json!({ "name": name, "full_name": format!("you/{name}"), "clone_url": format!("https://github.com/you/{name}.git"), "private": body["private"], "size": 0 });
        answer(201, made)
    }
}

struct NoKeys;

impl Registrar for NoKeys {
    fn unregister_all(&mut self) {}

    fn register(&mut self, _: &str) -> bool {
        true
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(dir).output().expect("git runs");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

struct Fixture {
    root: tempfile::TempDir,
    data: PathBuf,
    home: PathBuf,
    remote: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("a temp dir");
        let (data, home) = (root.path().join("data"), root.path().join("Notes"));
        std::fs::create_dir_all(&home).expect("mkdir");
        std::fs::write(home.join("Plan.md"), "plan\n").expect("a note");
        let mut store = Store::new(&data).load();
        let vault = store.add_home_vault(&home.to_string_lossy()).expect("a home folder");
        store.scan_vault(&vault.id, &ScanOpts::default()).expect("scan");
        let hub = root.path().join("github");
        let remote = hub.join("you").join("notes.git");
        std::fs::create_dir_all(&remote).expect("mkdir");
        git(&remote, &["init", "-q", "--bare", "-b", "main"]);
        let history = data.join("history");
        std::fs::create_dir_all(&history).expect("mkdir");
        git(&history, &["init", "-q", "-b", "main"]);
        git(&history, &["config", &format!("url.{}/.insteadOf", hub.to_string_lossy().replace('\\', "/")), "https://github.com/"]);
        Self { root, data, home, remote }
    }

    fn writable(&self) -> OpenLibrary {
        let mut opened = open(&self.data, false);
        let store = std::mem::replace(&mut opened.store, Store::new(&self.data));
        opened.store = store.with_clock(Arc::new(|| NOW));
        opened
    }

    fn versions(&self) -> usize {
        let out = Command::new("git").args(["rev-list", "--count", "main"]).current_dir(&self.remote).output().expect("git runs");
        String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0)
    }
}

struct Opened<'a> {
    cx: &'a mut VisualTestContext,
    view: Entity<NotesWindow>,
    api: Arc<FakeGitHub>,
    session: Arc<GitHubSession>,
    data: PathBuf,
    toasts: Rc<RefCell<Vec<String>>>,
    _control: Control,
}

fn start<'a>(cx: &'a mut TestAppContext, f: &Fixture, library: OpenLibrary, login: Option<&str>) -> Opened<'a> {
    let api = Arc::new(FakeGitHub::default());
    let github = GitHub::new(GitHubOptions {
        http: Arc::clone(&api) as Arc<dyn Http>,
        sleep: Box::new(|_| thread::sleep(Duration::from_millis(1))),
        now: Box::new(|| NOW),
        client_id: Some("client".to_owned()),
        web_base: Some("https://web.test".to_owned()),
        api_base: Some("https://api.test".to_owned()),
    });
    let kept = Kept(Mutex::new(login.map(|login| SignIn { token: "token-1".to_owned(), login: login.to_owned() })));
    let session = Arc::new(GitHubSession::new(Box::new(kept), github, DryMode::Off, Box::new(|_| {})));
    let given = Arc::clone(&session);
    cx.update(gpui_kit::init);
    cx.update(|cx| cx.set_global(GithubSource(Rc::new(move || Arc::clone(&given)))));
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(library, window, cx));
    cx.simulate_resize(size(px(1280.0), px(800.0)));
    cx.run_until_parked();
    let toasts: Rc<RefCell<Vec<String>>> = Rc::default();
    let record = Rc::clone(&toasts);
    let toast = view.read_with(cx, |w, _| w.toast().clone());
    cx.update(|_, cx| cx.observe(&toast, move |toast, cx| record.borrow_mut().extend(toast.read(cx).message().map(str::to_owned))).detach());
    let (weak, dir) = (view.downgrade(), f.data.clone());
    let control = cx.update(move |window, cx| control_host::serve(window.window_handle(), weak, dir, Limits::default(), cx)).expect("the control channel starts");
    Opened { cx, view, api, session, data: f.data.clone(), toasts, _control: control }
}

impl Opened<'_> {
    fn ctl(&mut self, argv: &[&str]) -> CliResult {
        let dir = self.data.clone();
        let argv: Vec<String> = argv.iter().map(|s| (*s).to_owned()).collect();
        let worker = thread::spawn(move || run_cli(&argv, &dir, LONG));
        let started = Instant::now();
        while !worker.is_finished() {
            assert!(started.elapsed() < LONG, "the command answers");
            self.tick();
        }
        self.tick();
        worker.join().expect("the client thread ends")
    }

    fn tick(&mut self) {
        self.cx.executor().advance_clock(control_host::POLL);
        self.cx.run_until_parked();
        thread::sleep(Duration::from_millis(5));
    }

    fn answer(&mut self, argv: &[&str]) -> Value {
        let result = self.ctl(argv);
        assert_eq!(result.code, 0, "{argv:?}: {}", result.err);
        serde_json::from_str(&result.out).expect("the answer is JSON")
    }

    fn refusal(&mut self, argv: &[&str]) -> (u8, String) {
        let result = self.ctl(argv);
        let error = serde_json::from_str::<Value>(&result.err).ok().and_then(|v| v["error"].as_str().map(str::to_owned));
        (result.code, error.unwrap_or(result.out))
    }

    fn dialog(&mut self) -> Entity<GithubDialog> {
        self.view.read_with(self.cx, |w, _| w.github_dialog().clone())
    }

    fn dialog_shows(&mut self) -> (bool, Step, Option<String>) {
        let dialog = self.dialog();
        dialog.read_with(self.cx, |d, _| (d.is_open(), d.step(), d.code().map(|c| c.user_code.clone())))
    }

    fn toasted(&self, message: &str) -> bool {
        self.toasts.borrow().iter().any(|shown| shown == message)
    }

    fn call(&mut self, calls: Vec<HostCall>) {
        self.view.update_in(self.cx, |w, window, cx| {
            for call in calls {
                w.control_call(call, window, cx);
            }
        });
    }
}

#[gpui_kit::test]
fn an_agent_starts_the_sign_in_the_person_finishes_it_and_status_follows(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let mut o = start(cx, &f, f.writable(), None);
    assert_eq!(o.answer(&["github.status"])["signedIn"], json!(false));
    let started = o.ctl(&["github.signIn.start"]);
    assert_eq!(serde_json::from_str::<Value>(&started.out).ok(), Some(json!({ "started": true })));
    assert_eq!(o.dialog_shows(), (true, Step::Code, Some(CODE.to_owned())), "the window shows the code before the agent hears that it started");
    assert_eq!(o.answer(&["github.signIn.start"]), json!({ "started": true }));
    assert_eq!(o.api.codes.load(Ordering::SeqCst), 1, "asking again keeps the code the person may be typing");
    let waiting = o.ctl(&["github.status"]);
    assert!(!waiting.out.contains(CODE) && waiting.out.contains("\"waitingForPerson\": true"), "{}", waiting.out);
    o.api.granted.store(true, Ordering::SeqCst);
    let begun = Instant::now();
    while o.dialog_shows().1 != Step::Repo {
        assert!(begun.elapsed() < LONG, "the dialog moves on");
        o.tick();
    }
    let signed = json!({ "signedIn": true, "login": "you", "tokenAccepted": true, "waitingForPerson": false, "error": null });
    assert_eq!(o.answer(&["github.status"]), signed);
    assert_eq!(o.refusal(&["github.signIn.start"]), (1, already_signed_in("you")));
    assert_eq!(o.dialog_shows().1, Step::Repo, "the dialog the person is in stays as it is");
}

#[gpui_kit::test]
fn a_sign_in_that_gets_no_code_or_is_closed_first_is_an_error_not_a_start(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let mut o = start(cx, &f, f.writable(), None);
    o.api.no_code.store(true, Ordering::SeqCst);
    assert_eq!(o.refusal(&["github.signIn.start"]), (1, "GitHub said: Server Error".to_owned()));
    let dialog = o.dialog();
    assert_eq!(dialog.read_with(o.cx, |d, _| d.error().to_owned()), "GitHub said: Server Error");
    o.api.no_code.store(false, Ordering::SeqCst);
    let (send, answer) = mpsc::channel();
    let (again, second) = mpsc::channel();
    o.call(vec![HostCall::SignIn(send), HostCall::SignIn(again)]);
    dialog.update(o.cx, |d, cx| d.close(cx));
    assert_eq!(answer.try_recv(), Ok(Err(GITHUB_CANCELLED.to_owned())));
    assert_eq!(second.try_recv(), Ok(Err(GITHUB_CANCELLED.to_owned())));
    o.cx.run_until_parked();
    assert!(!o.session.has_pending(), "a code that arrives after the close is given up");
    assert_eq!(o.api.codes.load(Ordering::SeqCst), 2, "two asks at once share one code");
}

#[gpui_kit::test]
fn a_sign_in_brings_a_hidden_window_to_the_front(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let shown: Rc<RefCell<Vec<Shown>>> = Rc::default();
    let record = Rc::clone(&shown);
    cx.update(|cx| Background::install(Box::new(NoKeys), Rc::new(move |how, _, _| record.borrow_mut().push(how)), true, cx));
    let mut o = start(cx, &f, f.writable(), None);
    o.cx.update(Background::hide);
    assert_eq!(o.answer(&["github.signIn.start"]), json!({ "started": true }));
    assert_eq!(*shown.borrow(), [Shown::Hide, Shown::Show]);
    assert!(!o.cx.update(|_, cx| Background::is_hidden(cx)));
}

#[gpui_kit::test]
fn a_new_repository_is_set_synced_and_checked_through_the_channel(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let mut o = start(cx, &f, f.writable(), Some("you"));
    assert_eq!(o.answer(&["github.repos.create", "--name", "notes"])["private"], json!(true));
    assert!(o.toasted(&agent_made_repo("notes", true)));
    assert_eq!(o.answer(&["history.check"])["problem"], json!("remoteSet"));
    assert_eq!(o.answer(&["history.remote.set", "--url", URL]), json!({ "remote": format!("{URL}.git") }));
    let synced = o.answer(&["history.sync"]);
    assert_eq!(f.versions(), 1, "the notes are in the repository");
    let good = json!({
        "historyOn": true, "savesVersions": true, "signedIn": true, "login": "you", "tokenAccepted": true, "remoteSet": true, "remoteReachable": true,
        "lastPush": { "at": "2026-12-20T00:00:00Z", "ok": true, "error": null }, "linkedFilesSaved": true, "changesWaiting": false, "syncing": false, "problem": null, "message": null,
    });
    assert_eq!(synced, good);
    assert_eq!(o.answer(&["history.check"]), good);
    assert!(o.toasted("Synced with github.com/you/notes"), "the person sees the sync");
}

#[gpui_kit::test]
fn a_repository_with_commits_waits_for_a_yes_and_exits_4(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let work = f.root.path().join("work");
    git(f.root.path(), &["clone", "-q", &f.remote.to_string_lossy(), &work.to_string_lossy()]);
    git(&work, &["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "--allow-empty", "-m", "first"]);
    git(&work, &["push", "-q", "origin", "HEAD:main"]);
    let mut o = start(cx, &f, f.writable(), Some("you"));
    assert_eq!(o.refusal(&["history.remote.set", "--url", URL]), (4, HAS_COMMITS.to_owned()));
    let remote = |o: &mut Opened<'_>| o.view.read_with(o.cx, |w, _| w.library().store.settings().git_remote.clone());
    assert_eq!(remote(&mut o), "");
    assert_eq!(o.ctl(&["history.remote.set", "--url", URL, "--confirmed"]).code, 0);
    assert_eq!(remote(&mut o), format!("{URL}.git"));
}

#[gpui_kit::test]
fn notes_another_repository_brings_in_show_at_once_with_no_sync(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let work = f.root.path().join("work");
    git(f.root.path(), &["clone", "-q", &f.remote.to_string_lossy(), &work.to_string_lossy()]);
    std::fs::write(work.join("Remote.md"), "from the other computer\n").expect("a note");
    git(&work, &["add", "-A"]);
    git(&work, &["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "-m", "first"]);
    git(&work, &["push", "-q", "origin", "HEAD:main"]);
    let mut o = start(cx, &f, f.writable(), Some("you"));
    assert_eq!(o.ctl(&["history.remote.set", "--url", URL, "--confirmed"]).code, 0);
    o.cx.run_until_parked();
    assert_eq!(f.versions(), 3, "the first version, theirs and the merge are in the repository");
    let remote = o.view.read_with(o.cx, |w, _| w.library().store.find_by_path(&f.home.join("Remote.md").to_string_lossy()).map(|n| n.body.clone()));
    assert_eq!(remote.as_deref(), Some("from the other computer\n"), "the note is in the library before any sync");
    let brought = "Brought in the changes to Remote from another computer.";
    let announced = |o: &Opened<'_>| o.toasts.borrow().iter().filter(|shown| *shown == brought).count();
    assert_eq!(announced(&o), 1);
    o.toasts.borrow_mut().clear();
    assert_eq!(o.answer(&["history.sync"])["problem"], Value::Null);
    assert_eq!(announced(&o), 0, "the sync after it does not announce it again");
}

#[gpui_kit::test]
fn a_sync_asked_right_after_the_remote_changes_or_while_one_runs_waits_and_then_runs(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let mut o = start(cx, &f, f.writable(), Some("you"));
    let (set, was_set) = mpsc::channel();
    let (first, one) = mpsc::channel();
    let (backup, seen) = mpsc::channel();
    o.call(vec![HostCall::SetRemote(format!("{URL}.git"), set), HostCall::Sync(first), HostCall::Backup(backup)]);
    assert!(seen.try_recv().is_ok_and(|b| b.syncing), "history is still taking the new repository over");
    assert_eq!((was_set.try_recv(), one.try_recv()), (Ok(Ok(())), Err(TryRecvError::Empty)), "the answer waits for the sync");
    o.cx.run_until_parked();
    assert_eq!(one.try_recv(), Ok(Ok(())));
    assert_eq!(f.versions(), 1, "the sync used the new repository, not the empty one before it");
    std::fs::write(f.home.join("Ideas.md"), "ideas\n").expect("a note");
    let (second, two) = mpsc::channel();
    let (third, three) = mpsc::channel();
    o.call(vec![HostCall::Sync(second), HostCall::Sync(third)]);
    let library = o.view.read_with(o.cx, |w, _| w.library_dialog().clone());
    assert!(library.read_with(o.cx, |d, _| d.is_syncing()));
    assert_eq!((two.try_recv(), three.try_recv()), (Err(TryRecvError::Empty), Err(TryRecvError::Empty)));
    o.cx.run_until_parked();
    assert_eq!((two.try_recv(), three.try_recv()), (Ok(Ok(())), Ok(Ok(()))));
    assert_eq!(f.versions(), 2);
}

#[gpui_kit::test]
fn a_sync_with_nowhere_to_go_answers_what_is_missing(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let mut o = start(cx, &f, f.writable(), None);
    assert_eq!(o.answer(&["history.sync"])["problem"], json!("signedIn"));
    assert_eq!(f.versions(), 0);
}

#[gpui_kit::test]
fn a_sync_with_history_off_says_so(cx: &mut TestAppContext) {
    let f = Fixture::new();
    Store::new(&f.data).load().set_settings(&json!({ "gitEnabled": false, "gitRemote": format!("{URL}.git") })).expect("settings");
    let mut o = start(cx, &f, f.writable(), Some("you"));
    assert_eq!(o.answer(&["history.sync"])["problem"], json!("historyOn"));
    assert_eq!(f.versions(), 0);
}

#[gpui_kit::test]
fn a_note_that_cannot_be_saved_stops_the_sync(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let mut o = start(cx, &f, f.writable(), Some("you"));
    o.answer(&["history.remote.set", "--url", URL]);
    let before = f.versions();
    let plan = o.view.read_with(o.cx, |w, _| w.library().store.find_by_path(&f.home.join("Plan.md").to_string_lossy()).map(|n| n.id.clone())).expect("the note");
    o.view.update_in(o.cx, |w, window, cx| w.open_note(&plan, false, window, cx));
    o.cx.run_until_parked();
    let live = o.view.read_with(o.cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    live.update(o.cx, |live, cx| live.type_text(" more", cx));
    std::fs::remove_file(f.home.join("Plan.md")).expect("the file goes");
    std::fs::create_dir(f.home.join("Plan.md")).expect("a folder takes its place");
    let (send, answer) = mpsc::channel();
    o.call(vec![HostCall::Sync(send)]);
    assert_eq!(answer.try_recv(), Ok(Err(CONTROL_UNSAVED.to_owned())));
    o.cx.run_until_parked();
    assert_eq!(f.versions(), before);
}

#[gpui_kit::test]
fn a_read_only_library_is_checked_but_never_synced(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let mut o = start(cx, &f, open_read_only(&f.data), Some("you"));
    assert_eq!(o.refusal(&["history.sync"]), (1, CONTROL_READ_ONLY.to_owned()));
    assert_eq!(o.answer(&["history.check"])["problem"], json!("remoteSet"));
    assert_eq!(o.refusal(&["github.repos.create", "--name", "fresh"]), (1, CONTROL_READ_ONLY.to_owned()));
}

#[gpui_kit::test]
fn history_check_answers_while_a_sync_holds_the_history(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let mut o = start(cx, &f, f.writable(), Some("you"));
    o.answer(&["history.remote.set", "--url", URL]);
    o.answer(&["history.sync"]);
    let history = o.view.read_with(o.cx, |w, cx| w.library_dialog().read(cx).history());
    let running = history.lock();
    let check = o.answer(&["history.check"]);
    drop(running);
    assert_eq!((check["problem"].clone(), check["lastPush"]["ok"].clone(), check["syncing"].clone()), (Value::Null, json!(true), json!(false)));
    let (send, answer) = mpsc::channel();
    let (backup, seen) = mpsc::channel();
    o.call(vec![HostCall::Sync(send), HostCall::Backup(backup)]);
    assert!(seen.try_recv().is_ok_and(|b| b.syncing), "the window says that a sync is running");
    o.cx.run_until_parked();
    assert_eq!(answer.try_recv(), Ok(Ok(())));
}

#[gpui_kit::test]
fn the_sign_in_dialog_makes_way_once_the_agent_sets_the_repository(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let mut o = start(cx, &f, f.writable(), Some("you"));
    o.view.update_in(o.cx, |w, window, cx| w.open_github(window, cx));
    o.cx.run_until_parked();
    assert_eq!(o.dialog_shows().1, Step::Repo);
    o.answer(&["history.remote.set", "--url", ""]);
    assert!(o.dialog_shows().0, "clearing the remote leaves the person's choice open");
    o.answer(&["history.remote.set", "--url", URL]);
    assert!(!o.dialog_shows().0, "a stale choice cannot replace the repository just set");
    o.view.update_in(o.cx, |w, window, cx| {
        w.open_github(window, cx);
        w.github_dialog().update(cx, |d, cx| d.repo_set_elsewhere(cx));
        assert!(!w.github_dialog().read(cx).is_open());
        w.open_github(window, cx);
        w.github_dialog().update(cx, |d, cx| {
            d.use_repo(cx);
            d.repo_set_elsewhere(cx);
        });
        assert!(w.github_dialog().read(cx).is_open(), "a choice the person has already pressed goes on");
    });
}

#[gpui_kit::test]
fn a_sign_in_closes_whatever_else_is_open_and_takes_the_keyboard(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let mut library = f.writable();
    let old = library.store.create(NoteInput { title: Some("Old".to_owned()), ..NoteInput::default() }).expect("a note").id.clone();
    if let Some(note) = library.store.library.notes.iter_mut().find(|n| n.id == old) {
        Arc::make_mut(note).trashed_at = Some(NOW);
    }
    let mut o = start(cx, &f, library, None);
    let plan = o.view.read_with(o.cx, |w, _| w.library().store.find_by_path(&f.home.join("Plan.md").to_string_lossy()).map(|n| n.id.clone())).expect("the note");
    let sign_in = json!({ "started": true });
    for open in ["menu", "history", "palette", "question"] {
        o.view.update_in(o.cx, |w, window, cx| {
            w.open_note(&plan, false, window, cx);
            match open {
                "menu" => w.toggle_more(window, cx),
                "history" => w.open_note_history(window, cx),
                "palette" => w.open_palette(window, cx),
                _ => {
                    w.ask_destroy(&old, window, cx);
                    assert!(w.confirm().read(cx).is_open());
                }
            }
        });
        o.cx.run_until_parked();
        assert_eq!(o.answer(&["github.signIn.start"]), sign_in, "{open}");
        assert!(o.view.read_with(o.cx, |w, cx| !w.palette().read(cx).is_open() && !w.note_history().read(cx).is_open()), "{open}");
        assert!(o.cx.debug_bounds("menu").is_none(), "{open}");
        assert!(o.view.read_with(o.cx, |w, cx| !w.confirm().read(cx).is_open() && w.library().store.get(&old).is_some()), "{open}: the question is cancelled and deletes nothing");
        o.cx.simulate_keystrokes("escape");
        assert!(!o.dialog_shows().0, "{open}: Escape reaches the dialog");
    }
}

#[gpui_kit::test]
fn a_library_file_that_cannot_be_saved_stops_the_sync_and_says_why(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let mut o = start(cx, &f, f.writable(), Some("you"));
    o.answer(&["history.remote.set", "--url", URL]);
    let before = f.versions();
    let file = f.data.join(LIBRARY_FILE);
    std::fs::remove_file(&file).expect("the library file goes");
    std::fs::create_dir(&file).expect("a folder takes its place");
    std::fs::write(file.join("keep"), "x").expect("the folder is not empty");
    o.answer(&["history.keepOut", "--title", "Plan", "--on", "true"]);
    let (code, error) = o.refusal(&["history.sync"]);
    assert!(code == 1 && error.starts_with("Could not save the notes first: "), "{code} {error}");
    assert_eq!(f.versions(), before);
}

#[gpui_kit::test]
fn a_sign_in_github_stopped_accepting_is_shown_to_the_person(cx: &mut TestAppContext) {
    let f = Fixture::new();
    let mut o = start(cx, &f, f.writable(), Some("you"));
    o.api.revoked.store(true, Ordering::SeqCst);
    o.cx.update(|window, _| window.activate_window());
    o.cx.run_until_parked();
    assert_eq!(o.answer(&["github.status"])["tokenAccepted"], json!(false));
    assert!(o.toasted(SIGN_IN_STOPPED));
    let dialog = o.dialog();
    assert_eq!(dialog.read_with(o.cx, |d, _| d.status().and_then(|s| s.rejected_login.clone())).as_deref(), Some("you"));
}
