use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use notes_core::control::{
    ASK_ANYWAY, COMMANDS, CONFIRMED_NOT_FLAG, ControlHost, GIVE_NAME, HAS_COMMITS, HISTORY_OFF, HistoryNow, IS_PUBLIC, MAY_BE_PUBLIC, NO_GIT, NO_REMOTE, NOTHING_PUSHED, News,
    NoteRow, Outcome, PRIVATE_NOT_FLAG, Reply, already_signed_in, handle_line,
};
use notes_core::git::{Git, RemoteRefs, parse_remote_refs};
use notes_core::github::{
    DryMode, GitHub, GitHubOptions, GitHubSession, Http, HttpRequest, HttpResponse, NO_REPOSITORY, REPOSITORY_UNREACHABLE, SIGN_IN_FIRST, SignIn, TokenCheck, TokenStore,
    UNREACHABLE, remote_problem,
};
use notes_core::history::{History, HistoryOptions, Hooks};
use serde_json::{Value, json};

const TOKEN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SECRET: &str = "gho_kept_secret";
const NEW_SECRET: &str = "gho_new_secret";
const CODE: &str = "WDJB-MJHT";
const DEVICE: &str = "device-secret";
const T0: i64 = 1_797_724_800_000;
const NOTES: &str = "https://github.com/you/notes.git";

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Kept(Mutex<Option<SignIn>>);

impl TokenStore for Kept {
    fn can_keep(&self) -> bool {
        true
    }

    fn read(&self) -> Option<SignIn> {
        held(&self.0).clone()
    }

    fn write(&self, sign_in: &SignIn) -> Result<(), String> {
        *held(&self.0) = Some(sign_in.clone());
        Ok(())
    }

    fn clear(&self) {
        *held(&self.0) = None;
    }
}

#[derive(Default)]
struct FakeGitHub {
    offline: AtomicBool,
    revoked: AtomicBool,
    granted: AtomicBool,
    server_error: AtomicU16,
    repos: Mutex<Vec<Value>>,
    pages: AtomicUsize,
    asked: Mutex<Vec<HttpRequest>>,
}

fn repo(name: &str, private: bool, size: u64, description: &str) -> Value {
    json!({ "name": name, "full_name": format!("you/{name}"), "clone_url": format!("https://github.com/you/{name}.git"), "private": private, "size": size, "description": description })
}

impl Http for FakeGitHub {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        held(&self.asked).push(request.clone());
        if self.offline.load(Ordering::SeqCst) {
            return Err("offline".to_owned());
        }
        let answer = |status: u16, body: Value| Ok(HttpResponse { status, text: body.to_string() });
        let path = request.url.strip_prefix("https://api.test").unwrap_or(&request.url);
        if path.ends_with("/login/device/code") {
            return answer(200, json!({ "device_code": DEVICE, "user_code": CODE, "verification_uri": "https://github.com/login/device", "expires_in": 900, "interval": 1 }));
        }
        if path.ends_with("/login/oauth/access_token") {
            return if self.granted.load(Ordering::SeqCst) { answer(200, json!({ "access_token": NEW_SECRET })) } else { answer(200, json!({ "error": "authorization_pending" })) };
        }
        if let Some(name) = path.strip_prefix("/repos/you/") {
            let token = request.headers.iter().any(|(name, _)| *name == "Authorization");
            let error = self.server_error.load(Ordering::SeqCst);
            let public = held(&self.repos).iter().any(|r| r["private"] == false && r["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)));
            return answer(
                if token {
                    500
                } else if error != 0 {
                    error
                } else if public {
                    200
                } else {
                    404
                },
                json!({}),
            );
        }
        if self.revoked.load(Ordering::SeqCst) {
            return answer(401, json!({ "message": "Bad credentials" }));
        }
        let error = self.server_error.load(Ordering::SeqCst);
        if error != 0 {
            return answer(error, json!({ "message": "Server Error" }));
        }
        if path == "/user" {
            return answer(200, json!({ "login": "you" }));
        }
        if request.method == "GET" && path.starts_with("/user/repos?") {
            let full = self.pages.load(Ordering::SeqCst);
            let page: usize = path.rsplit("&page=").next().and_then(|n| n.parse().ok()).unwrap_or(1);
            if page <= full {
                return answer(200, (0..100).map(|i| repo(&format!("r{page}-{i}"), true, 1, "")).collect());
            }
            return answer(200, Value::Array(held(&self.repos).clone()));
        }
        let body: Value = request.body.as_deref().and_then(|b| serde_json::from_str(b).ok()).unwrap_or_default();
        let name = body["name"].as_str().unwrap_or_default();
        if held(&self.repos).iter().any(|r| r["name"] == name) {
            return answer(422, json!({ "message": "Repository creation failed.", "errors": [{ "message": "name already exists on this account" }] }));
        }
        let made = repo(name, body["private"] == json!(true), 0, body["description"].as_str().unwrap_or_default());
        held(&self.repos).push(made.clone());
        answer(201, made)
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(dir).output().expect("git runs");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

struct Host {
    dir: tempfile::TempDir,
    api: Arc<FakeGitHub>,
    session: Arc<GitHubSession>,
    git: Git,
    history: Mutex<History>,
    remote: Mutex<String>,
    enabled: AtomicBool,
    set: Mutex<Vec<String>>,
    looks: AtomicUsize,
    told: Mutex<Vec<News>>,
    sign_in_error: Option<&'static str>,
    sync_error: Option<&'static str>,
    read_only: Option<&'static str>,
    syncing: AtomicBool,
}

impl Host {
    fn on(login: Option<&str>, git_program: Git) -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let tree = dir.path().join("Notes");
        std::fs::create_dir_all(&tree).expect("mkdir");
        std::fs::write(tree.join("Plan.md"), "plan\n").expect("a note");
        let api = Arc::new(FakeGitHub::default());
        *held(&api.repos) = vec![repo("journal", true, 12, ""), repo("site", false, 0, "My site"), repo("notes", true, 0, "Notes, synced by the Notes app")];
        let github = GitHub::new(GitHubOptions {
            http: Arc::clone(&api) as Arc<dyn Http>,
            sleep: Box::new(|_| std::thread::sleep(Duration::from_millis(1))),
            now: Box::new(|| T0),
            client_id: Some("client".to_owned()),
            web_base: Some("https://web.test".to_owned()),
            api_base: Some("https://api.test".to_owned()),
        });
        let kept = Kept(Mutex::new(login.map(|login| SignIn { token: SECRET.to_owned(), login: login.to_owned() })));
        let session = Arc::new(GitHubSession::new(Box::new(kept), github, DryMode::Off, Box::new(|_| {})));
        let (work, env) = (tree.clone(), Self::env_for(dir.path()));
        let hooks = Hooks { work_tree: Box::new(move || Some(work.clone())), remote_env: Box::new(move |_| env.clone()), ..Hooks::default() };
        let mut history = History::new(dir.path().join("data"), HistoryOptions { git: git_program.clone(), hooks, ..HistoryOptions::default() });
        std::fs::create_dir_all(dir.path().join("data")).expect("mkdir");
        history.configure(true, "");
        Self {
            dir,
            api,
            session,
            git: git_program,
            history: Mutex::new(history),
            remote: Mutex::new(String::new()),
            enabled: AtomicBool::new(true),
            set: Mutex::new(Vec::new()),
            looks: AtomicUsize::new(0),
            told: Mutex::new(Vec::new()),
            sign_in_error: None,
            sync_error: None,
            read_only: None,
            syncing: AtomicBool::new(false),
        }
    }

    fn new(login: Option<&str>) -> Self {
        Self::on(login, Git::find())
    }

    fn env_for(root: &Path) -> Vec<(String, String)> {
        let base = format!("{}/", root.join("github").to_string_lossy().replace('\\', "/"));
        [
            ("GIT_CONFIG_COUNT", "1".to_owned()),
            ("GIT_CONFIG_KEY_0", format!("url.{base}.insteadOf")),
            ("GIT_CONFIG_VALUE_0", "https://github.com/".to_owned()),
            ("GIT_TERMINAL_PROMPT", "0".to_owned()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
    }

    fn bare(&self, name: &str) -> PathBuf {
        let at = self.dir.path().join("github").join("you").join(format!("{name}.git"));
        std::fs::create_dir_all(&at).expect("mkdir");
        git(&at, &["init", "-q", "--bare", "-b", "main"]);
        at
    }

    fn bare_with_commit(&self, name: &str) -> PathBuf {
        let at = self.bare(name);
        let work = self.dir.path().join(format!("work-{name}"));
        std::fs::create_dir_all(&work).expect("mkdir");
        git(&work, &["init", "-q", "-b", "main"]);
        std::fs::write(work.join("README.md"), "already here\n").expect("a file");
        git(&work, &["add", "-A"]);
        git(&work, &["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "-m", "first"]);
        git(&work, &["push", "-q", &at.to_string_lossy(), "main"]);
        at
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.dir.path().join("Notes").join(name), text).expect("a note");
    }
}

impl ControlHost for Host {
    fn status(&self) -> Result<Value, String> {
        Ok(json!({}))
    }

    fn notes(&self) -> Result<Vec<NoteRow>, String> {
        Ok(Vec::new())
    }

    fn set_keep_out(&self, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }

    fn remote(&self) -> String {
        held(&self.remote).clone()
    }

    fn set_remote(&self, url: &str) -> Result<(), String> {
        held(&self.set).push(url.to_owned());
        *held(&self.remote) = url.to_owned();
        held(&self.history).configure(self.enabled.load(Ordering::SeqCst), url);
        Ok(())
    }

    fn update(&self) -> Outcome {
        Outcome { ok: false, error: None, restarting: false }
    }

    fn restart(&self) -> Outcome {
        Outcome { ok: false, error: None, restarting: false }
    }

    fn github(&self) -> Result<Arc<GitHubSession>, String> {
        Ok(Arc::clone(&self.session))
    }

    fn start_sign_in(&self) -> Result<(), String> {
        self.sign_in_error.map_or_else(|| self.session.start_sign_in().map(|_| ()), |error| Err(error.to_owned()))
    }

    fn look_at_remote(&self, url: &str) -> Result<RemoteRefs, String> {
        self.looks.fetch_add(1, Ordering::SeqCst);
        let env = Self::env_for(self.dir.path());
        let pairs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        self.git.remote_refs(url, self.dir.path(), &pairs)
    }

    fn history(&self) -> Result<HistoryNow, String> {
        let history = held(&self.history);
        let head = self.git.head(history.git_dir(), self.dir.path());
        Ok(HistoryNow { enabled: self.enabled.load(Ordering::SeqCst), remote: self.remote(), head, state: history.status(), syncing: self.syncing.load(Ordering::SeqCst) })
    }

    fn sync(&self) -> Result<(), String> {
        if let Some(error) = self.sync_error {
            return Err(error.to_owned());
        }
        held(&self.history).sync(T0);
        Ok(())
    }

    fn can_change(&self) -> Result<(), String> {
        self.read_only.map_or(Ok(()), |error| Err(error.to_owned()))
    }

    fn tell(&self, news: News) {
        held(&self.told).push(news);
    }
}

fn ask(host: &Host, command: &str, args: Value) -> Reply {
    handle_line(&json!({ "token": TOKEN, "command": command, "args": args }).to_string(), TOKEN, host)
}

fn done(host: &Host, command: &str, args: Value) -> Value {
    let reply = ask(host, command, args);
    reply.result().cloned().unwrap_or_else(|| panic!("{command}: {reply:?}"))
}

fn error(host: &Host, command: &str, args: Value) -> String {
    ask(host, command, args).error().unwrap_or_default().to_owned()
}

fn status_value(signed_in: bool, login: Value, accepted: Value, waiting: bool, error: Value) -> Value {
    json!({ "signedIn": signed_in, "login": login, "tokenAccepted": accepted, "waitingForPerson": waiting, "error": error })
}

#[test]
fn github_status_says_whether_notes_is_signed_in_as_whom_and_whether_github_still_accepts_it() {
    let out = Host::new(None);
    assert_eq!(done(&out, "github.status", json!({})), status_value(false, Value::Null, Value::Null, false, Value::Null));
    assert!(held(&out.api.asked).is_empty(), "signed out asks GitHub nothing");
    let signed = Host::new(Some("you"));
    assert_eq!(done(&signed, "github.status", json!({})), status_value(true, json!("you"), json!(true), false, Value::Null));
    let asked: Vec<String> = held(&signed.api.asked).iter().map(|r| r.url.clone()).collect();
    assert_eq!(asked, ["https://api.test/user"], "one cheap call");
    assert!(held(&signed.told).is_empty());
}

#[test]
fn a_revoked_token_is_named_dropped_and_told_to_the_window_once() {
    let host = Host::new(Some("you"));
    host.api.revoked.store(true, Ordering::SeqCst);
    let refused = status_value(false, json!("you"), json!(false), false, json!("GitHub no longer accepts the sign-in of you. Ask the person to sign in again."));
    assert_eq!(done(&host, "github.status", json!({})), refused);
    assert_eq!(done(&host, "github.status", json!({})), refused, "the answer stays the same until someone signs in again");
    assert_eq!(held(&host.api.asked).len(), 1, "a dropped token is not asked about again");
    assert_eq!(*held(&host.told), [News::SignInStopped]);
    assert_eq!(host.session.token(), None);
    let check = done(&host, "history.check", json!({}));
    assert_eq!((check["problem"].clone(), check["signedIn"].clone(), check["tokenAccepted"].clone()), (json!("tokenAccepted"), json!(false), json!(false)));
    for command in ["github.repos.list", "github.repos.create"] {
        let host = Host::new(Some("you"));
        host.api.revoked.store(true, Ordering::SeqCst);
        assert!(error(&host, command, json!({ "name": "fresh" })).starts_with("GitHub no longer accepts this sign-in"), "{command}");
        assert_eq!(*held(&host.told), [News::SignInStopped], "{command}");
        assert_eq!(error(&host, command, json!({ "name": "fresh" })), SIGN_IN_FIRST);
        assert_eq!(held(&host.told).len(), 1, "{command} tells it once");
    }
}

#[test]
fn a_token_that_cannot_be_checked_is_neither_accepted_nor_refused_and_is_kept() {
    let host = Host::new(Some("you"));
    host.api.offline.store(true, Ordering::SeqCst);
    assert_eq!(done(&host, "github.status", json!({})), status_value(true, json!("you"), Value::Null, false, json!(UNREACHABLE)));
    host.api.offline.store(false, Ordering::SeqCst);
    host.api.server_error.store(500, Ordering::SeqCst);
    assert_eq!(done(&host, "github.status", json!({}))["error"], json!("GitHub said: Server Error"));
    assert_eq!(done(&host, "history.check", json!({}))["problem"], json!("tokenAccepted"));
    host.api.server_error.store(0, Ordering::SeqCst);
    assert_eq!(done(&host, "github.status", json!({}))["tokenAccepted"], json!(true));
    assert!(held(&host.told).is_empty());
}

#[test]
fn check_token_looks_again_when_someone_signs_in_while_github_is_refusing_the_old_token() {
    struct Swapping {
        session: Mutex<Option<Arc<GitHubSession>>>,
        users: AtomicUsize,
    }
    impl Http for Swapping {
        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
            let answer = |status: u16, body: Value| Ok(HttpResponse { status, text: body.to_string() });
            if request.url.ends_with("/code") {
                return answer(200, json!({ "device_code": "d", "user_code": "u", "verification_uri": "v", "expires_in": 900, "interval": 1 }));
            }
            if request.url.ends_with("/access_token") {
                return answer(200, json!({ "access_token": NEW_SECRET }));
            }
            if request.header("Authorization") == Some(&format!("Bearer {NEW_SECRET}")) {
                return answer(200, json!({ "login": "second" }));
            }
            self.users.fetch_add(1, Ordering::SeqCst);
            let session = held(&self.session).clone().expect("the session");
            session.start_sign_in().expect("a code");
            assert_eq!(session.wait_sign_in().as_deref(), Ok("second"));
            answer(401, json!({}))
        }
    }
    let http = Arc::new(Swapping { session: Mutex::new(None), users: AtomicUsize::new(0) });
    let options = GitHubOptions {
        http: Arc::clone(&http) as Arc<dyn Http>,
        sleep: Box::new(|_| {}),
        now: Box::new(|| T0),
        client_id: None,
        web_base: Some("w".to_owned()),
        api_base: Some("a".to_owned()),
    };
    let kept = Kept(Mutex::new(Some(SignIn { token: SECRET.to_owned(), login: "first".to_owned() })));
    let session = Arc::new(GitHubSession::new(Box::new(kept), GitHub::new(options), DryMode::Off, Box::new(|_| {})));
    *held(&http.session) = Some(Arc::clone(&session));
    assert_eq!(session.check_token(), TokenCheck::Accepted { login: "second".to_owned() });
    assert_eq!(http.users.load(Ordering::SeqCst), 1);
    assert_eq!(session.token().as_deref(), Some(NEW_SECRET), "the new sign-in is never dropped for the old one's refusal");
    *held(&http.session) = None;
}

#[test]
fn check_token_follows_the_dry_modes_without_a_request() {
    let dry = |mode| {
        let api = Arc::new(FakeGitHub::default());
        let github = GitHub::new(GitHubOptions { http: Arc::clone(&api) as Arc<dyn Http>, ..GitHubOptions::default() });
        let session = GitHubSession::new(Box::new(Kept(Mutex::new(None))), github, mode, Box::new(|_| {}));
        let answer = (session.check_token(), session.all_repos().map(|l| l.repos.len()), session.create_repo_as("fresh", false).map(|r| r.private));
        assert!(held(&api.asked).is_empty());
        answer
    };
    assert_eq!(dry(DryMode::SignedIn), (TokenCheck::Accepted { login: "you".to_owned() }, Ok(2), Ok(false)));
    assert_eq!(dry(DryMode::Rejected).0, TokenCheck::Rejected { login: "you".to_owned() });
    assert_eq!(dry(DryMode::Code).0, TokenCheck::SignedOut);
}

#[test]
fn sign_in_start_answers_only_that_it_started_and_status_shows_it_waiting_until_the_person_is_done() {
    let host = Host::new(None);
    assert_eq!(done(&host, "github.signIn.start", json!({})), json!({ "started": true }));
    assert_eq!(done(&host, "github.status", json!({})), status_value(false, Value::Null, Value::Null, true, Value::Null));
    host.api.granted.store(true, Ordering::SeqCst);
    assert_eq!(host.session.wait_sign_in().as_deref(), Ok("you"));
    assert_eq!(done(&host, "github.status", json!({})), status_value(true, json!("you"), json!(true), false, Value::Null));
    assert_eq!(error(&host, "github.signIn.start", json!({})), already_signed_in("you"));
    let mut broken = Host::new(None);
    broken.sign_in_error = Some("no code today");
    assert_eq!(error(&broken, "github.signIn.start", json!({})), "no code today");
}

#[test]
fn repos_list_gives_every_repository_the_account_owns_with_private_and_empty() {
    let host = Host::new(Some("you"));
    let listed = done(&host, "github.repos.list", json!({}));
    let row = |name: &str, private: bool, empty: bool, notes: bool| json!({ "name": name, "url": format!("https://github.com/you/{name}.git"), "private": private, "empty": empty, "madeByNotes": notes });
    assert_eq!(listed, json!({ "repos": [row("journal", true, false, false), row("site", false, true, false), row("notes", true, true, true)], "more": false }));
    let urls: Vec<String> = held(&host.api.asked).iter().map(|r| r.url.clone()).collect();
    assert_eq!(urls, ["https://api.test/user/repos?affiliation=owner&visibility=all&sort=pushed&per_page=100&page=1"]);
    host.api.pages.store(2, Ordering::SeqCst);
    let paged = done(&host, "github.repos.list", json!({}));
    assert_eq!((paged["repos"].as_array().map(Vec::len), paged["more"].clone()), (Some(203), json!(false)));
    host.api.pages.store(9, Ordering::SeqCst);
    let cut = done(&host, "github.repos.list", json!({}));
    assert_eq!((cut["repos"].as_array().map(Vec::len), cut["more"].clone()), (Some(500), json!(true)), "a cut list says so");
    host.api.offline.store(true, Ordering::SeqCst);
    assert_eq!(error(&host, "github.repos.list", json!({})), UNREACHABLE);
    assert_eq!(error(&Host::new(None), "github.repos.list", json!({})), SIGN_IN_FIRST);
}

#[test]
fn repos_create_is_private_unless_told_otherwise_and_tells_the_window() {
    let host = Host::new(Some("you"));
    let made = done(&host, "github.repos.create", json!({ "name": "backup" }));
    assert_eq!(made, json!({ "name": "backup", "url": "https://github.com/you/backup.git", "private": true, "empty": true, "madeByNotes": true }));
    let body: Value = held(&host.api.asked).last().and_then(|r| r.body.clone()).and_then(|b| serde_json::from_str(&b).ok()).unwrap_or_default();
    assert_eq!((body["private"].clone(), body["auto_init"].clone()), (json!(true), json!(false)));
    assert_eq!(done(&host, "github.repos.create", json!({ "name": "open", "private": "false" }))["private"], json!(false), "a flag sent as text, as the command line does");
    let news = |name: &str, private| News::RepoMade { name: name.to_owned(), private };
    assert_eq!(*held(&host.told), [news("backup", true), news("open", false)]);
    assert!(held(&host.set).is_empty(), "making a repository does not point history at it");
}

#[test]
fn repos_create_refuses_a_taken_or_bad_name_and_wrong_types_and_makes_nothing() {
    let host = Host::new(Some("you"));
    assert_eq!(error(&host, "github.repos.create", json!({ "name": "journal" })), "You already have a repository called journal. Pick it from the list or choose another name.");
    let asked = held(&host.api.asked).len();
    assert_eq!(error(&host, "github.repos.create", json!({})), GIVE_NAME);
    assert_eq!(error(&host, "github.repos.create", json!({ "name": 7 })), GIVE_NAME);
    assert_eq!(error(&host, "github.repos.create", json!({ "name": "" })), "Give the repository a name.");
    assert!(error(&host, "github.repos.create", json!({ "name": "my notes" })).starts_with("A repository name uses letters"));
    for private in [json!("maybe"), json!(1), Value::Null] {
        assert_eq!(error(&host, "github.repos.create", json!({ "name": "fresh", "private": private })), PRIVATE_NOT_FLAG);
    }
    assert_eq!(held(&host.api.asked).len(), asked, "nothing wrong reaches GitHub");
    assert!(held(&host.told).is_empty());
    assert_eq!(error(&Host::new(None), "github.repos.create", json!({ "name": "fresh" })), SIGN_IN_FIRST);
}

fn pending(reply: &Reply) -> (bool, String) {
    let value = reply.to_value();
    assert_eq!(value["ok"], json!(false), "{value}");
    (value["pending"] == json!(true), value["error"].as_str().unwrap_or_default().to_owned())
}

#[test]
fn remote_set_takes_an_empty_repository_at_once_and_asks_before_one_with_commits() {
    let host = Host::new(Some("you"));
    host.bare("notes");
    host.bare_with_commit("journal");
    assert_eq!(done(&host, "history.remote.set", json!({ "url": "https://github.com/you/notes" })), json!({ "remote": NOTES }));
    let journal = json!({ "url": "https://github.com/you/journal" });
    assert_eq!(pending(&ask(&host, "history.remote.set", journal)), (true, HAS_COMMITS.to_owned()));
    assert_eq!(pending(&ask(&host, "history.remote.set", json!({ "url": "https://github.com/you/journal", "confirmed": false }))), (true, HAS_COMMITS.to_owned()));
    assert_eq!(*held(&host.set), [NOTES], "nothing changed while the person has not said yes");
    let looks = host.looks.load(Ordering::SeqCst);
    let yes = done(&host, "history.remote.set", json!({ "url": "https://github.com/you/journal", "confirmed": "true" }));
    assert_eq!(yes, json!({ "remote": "https://github.com/you/journal.git" }));
    assert_eq!(done(&host, "history.remote.get", json!({})), yes);
    assert_eq!(done(&host, "history.remote.set", json!({ "url": "https://github.com/You/Journal/" })), json!({ "remote": "https://github.com/You/Journal.git" }));
    assert_eq!(done(&host, "history.remote.set", json!({ "url": "" })), json!({ "remote": "" }));
    assert_eq!(host.looks.load(Ordering::SeqCst), looks, "a yes, the repository already in use and clearing it need no look");
}

#[test]
fn remote_set_asks_before_a_public_repository_whether_it_is_empty_or_not() {
    let host = Host::new(Some("you"));
    host.bare("open");
    host.bare_with_commit("site");
    held(&host.api.repos).push(repo("OPEN", false, 0, ""));
    let set = |url: &str| pending(&ask(&host, "history.remote.set", json!({ "url": url })));
    assert_eq!(set("https://github.com/you/open"), (true, IS_PUBLIC.to_owned()));
    assert_eq!(set("https://github.com/you/site"), (true, format!("{IS_PUBLIC} {HAS_COMMITS}")));
    assert!(held(&host.set).is_empty(), "nothing changed while the person has not said yes");
    done(&host, "history.remote.set", json!({ "url": "https://github.com/you/open", "confirmed": true }));
    assert_eq!(*held(&host.set), ["https://github.com/you/open.git"]);
    let signed_out = Host::new(None);
    signed_out.bare("site");
    let reply = ask(&signed_out, "history.remote.set", json!({ "url": "https://github.com/you/site" }));
    assert_eq!(pending(&reply), (true, IS_PUBLIC.to_owned()), "signed out it is asked too");
}

#[test]
fn remote_set_asks_when_it_cannot_see_whether_a_repository_is_public() {
    let host = Host::new(Some("you"));
    host.bare("notes");
    host.api.server_error.store(503, Ordering::SeqCst);
    let set = |host: &Host| pending(&ask(host, "history.remote.set", json!({ "url": NOTES })));
    assert_eq!(set(&host), (true, MAY_BE_PUBLIC.to_owned()));
    host.api.offline.store(true, Ordering::SeqCst);
    assert_eq!(set(&host), (true, MAY_BE_PUBLIC.to_owned()));
    assert!(held(&host.set).is_empty());
}

#[test]
fn remote_set_asks_too_when_it_cannot_tell_and_refuses_a_confirmed_that_is_not_a_flag() {
    let host = Host::new(Some("you"));
    let missing = json!({ "url": "https://github.com/you/gone" });
    assert_eq!(pending(&ask(&host, "history.remote.set", missing)), (true, format!("{NO_REPOSITORY} {ASK_ANYWAY}")));
    for confirmed in [json!("yes"), json!(1), Value::Null] {
        let reply = ask(&host, "history.remote.set", json!({ "url": "https://github.com/you/gone", "confirmed": confirmed }));
        assert_eq!(pending(&reply), (false, CONFIRMED_NOT_FLAG.to_owned()));
    }
    assert!(held(&host.set).is_empty());
}

fn healthy(host: &Host) -> Value {
    host.bare("notes");
    done(host, "history.remote.set", json!({ "url": NOTES }));
    done(host, "history.sync", json!({}))
}

#[test]
fn history_sync_backs_up_and_answers_the_same_as_history_check() {
    let host = Host::new(Some("you"));
    let after = healthy(&host);
    let good = json!({
        "historyOn": true, "savesVersions": true, "signedIn": true, "login": "you", "tokenAccepted": true, "remoteSet": true, "remoteReachable": true,
        "lastPush": { "at": "2026-12-20T00:00:00Z", "ok": true, "error": null }, "linkedFilesSaved": true, "changesWaiting": false, "syncing": false, "problem": null, "message": null,
    });
    assert_eq!(after, good);
    assert_eq!(done(&host, "history.check", json!({})), good);
    let remote = host.dir.path().join("github/you/notes.git");
    assert_eq!(git(&remote, &["ls-tree", "--name-only", "main"]), "Plan.md");
    host.write("Ideas.md", "ideas\n");
    assert_eq!(done(&host, "history.sync", json!({}))["changesWaiting"], json!(false));
    assert_eq!(git(&remote, &["ls-tree", "--name-only", "main"]), "Ideas.md\nPlan.md");
    let mut broken = Host::new(Some("you"));
    broken.sync_error = Some("the notes could not be saved");
    assert_eq!(error(&broken, "history.sync", json!({})), "the notes could not be saved");
}

#[test]
fn history_check_says_when_changes_wait_whether_unsaved_unpushed_or_not_brought_in() {
    let host = Host::new(Some("you"));
    host.bare("notes");
    assert_eq!(done(&host, "history.check", json!({}))["changesWaiting"], Value::Null, "with no repository there is nowhere to wait for");
    done(&host, "history.remote.set", json!({ "url": NOTES }));
    assert_eq!(done(&host, "history.check", json!({}))["changesWaiting"], json!(false), "no version yet and an empty repository agree");
    held(&host.history).record(T0);
    let check = done(&host, "history.check", json!({}));
    assert_eq!((check["changesWaiting"].clone(), check["lastPush"].clone()), (json!(true), json!({ "at": null, "ok": null, "error": null })));
    assert_eq!((check["problem"].clone(), check["message"].clone()), (json!("lastPush"), json!(NOTHING_PUSHED)), "an empty repository is not a backup");
    assert_eq!(done(&host, "history.sync", json!({}))["changesWaiting"], json!(false));
    held(&host.history).note_changed(T0);
    assert_eq!(done(&host, "history.check", json!({}))["changesWaiting"], json!(true), "typing that is not a version yet");
    assert_eq!(done(&host, "history.sync", json!({}))["changesWaiting"], json!(false));
    let work = host.dir.path().join("other");
    git(host.dir.path(), &["clone", "-q", &host.dir.path().join("github/you/notes.git").to_string_lossy(), &work.to_string_lossy()]);
    git(&work, &["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "--allow-empty", "-m", "elsewhere"]);
    git(&work, &["push", "-q"]);
    assert_eq!(done(&host, "history.check", json!({}))["changesWaiting"], json!(true), "a version from another computer");
}

#[test]
fn another_repository_does_not_inherit_the_last_push_of_the_one_before_unlike_notes_app_which_would_call_it_backed_up() {
    let nothing = json!({ "at": null, "ok": null, "error": null });
    let host = Host::new(Some("you"));
    healthy(&host);
    host.bare_with_commit("journal");
    done(&host, "history.remote.set", json!({ "url": "https://github.com/you/journal", "confirmed": true }));
    let check = done(&host, "history.check", json!({}));
    assert_eq!((check["lastPush"].clone(), check["changesWaiting"].clone()), (nothing.clone(), json!(true)));
    held(&host.history).state.last_error = Some("push failed: remote: Permission to you/journal.git denied".to_owned());
    assert_eq!(done(&host, "history.check", json!({}))["lastPush"]["ok"], json!(false));
    host.bare("second");
    done(&host, "history.remote.set", json!({ "url": "https://github.com/you/second" }));
    let check = done(&host, "history.check", json!({}));
    assert_eq!((check["lastPush"].clone(), check["message"].clone()), (nothing, json!(NOTHING_PUSHED)), "nor its failure");
    held(&host.history).state.last_error = Some("snapshot failed: disk full".to_owned());
    done(&host, "history.remote.set", json!({ "url": "" }));
    assert_eq!(held(&host.history).status().last_error.as_deref(), Some("snapshot failed: disk full"), "a version that could not be saved still counts");
}

#[test]
fn a_push_to_another_repository_than_the_one_set_is_not_counted() {
    let host = Host::new(Some("you"));
    healthy(&host);
    host.bare("second");
    *held(&host.remote) = "https://github.com/you/second.git".to_owned();
    held(&host.history).state.last_error = Some("push failed: remote: Permission to you/notes.git denied".to_owned());
    let check = done(&host, "history.check", json!({}));
    assert_eq!(check["lastPush"], json!({ "at": null, "ok": null, "error": null }), "the new address is saved, but history has not taken it over yet");
    assert_eq!(check["message"], json!(NOTHING_PUSHED));
}

#[test]
fn files_outside_the_notes_folder_are_their_own_part_and_never_hide_another_problem() {
    let host = Host::new(Some("you"));
    healthy(&host);
    held(&host.history).state.last_error = Some("Files outside the notes folder were not saved to history: no".to_owned());
    let check = done(&host, "history.check", json!({}));
    assert_eq!((check["savesVersions"].clone(), check["linkedFilesSaved"].clone(), check["lastPush"]["ok"].clone()), (json!(true), json!(false), json!(true)));
    assert_eq!(problem(&host), (json!("linkedFilesSaved"), json!("Some files outside the notes folder were not saved to history.")));
    host.api.revoked.store(true, Ordering::SeqCst);
    assert_eq!(problem(&host).0, json!("tokenAccepted"));
    held(&host.history).state.last_error = Some("push failed: offline".to_owned());
    assert_eq!(done(&host, "history.check", json!({}))["linkedFilesSaved"], Value::Null, "the failed push hides whether they were saved");
}

#[test]
fn signed_out_with_git_credentials_of_the_persons_own_that_push_is_no_problem() {
    let host = Host::new(None);
    host.bare("notes");
    done(&host, "history.remote.set", json!({ "url": NOTES }));
    assert_eq!(problem(&host).0, json!("signedIn"), "until a push has worked");
    let check = done(&host, "history.sync", json!({}));
    assert_eq!((check["problem"].clone(), check["signedIn"].clone()), (Value::Null, json!(false)));
    held(&host.history).state.last_error = Some("push failed: fatal: could not read Username".to_owned());
    assert_eq!(problem(&host).0, json!("signedIn"));
}

#[test]
fn a_library_that_cannot_change_is_refused_before_github_or_the_repository_is_asked() {
    let mut host = Host::new(Some("you"));
    host.read_only = Some("read-only here");
    for (command, args) in
        [("history.remote.set", json!({ "url": NOTES })), ("history.remote.set", json!({ "url": NOTES, "confirmed": true })), ("github.repos.create", json!({ "name": "fresh" }))]
    {
        assert_eq!(pending(&ask(&host, command, args)), (false, "read-only here".to_owned()), "{command}");
    }
    assert_eq!((host.looks.load(Ordering::SeqCst), held(&host.api.asked).len(), held(&host.set).len()), (0, 0, 0));
}

#[test]
fn history_check_says_when_a_sync_is_running() {
    let host = Host::new(Some("you"));
    host.syncing.store(true, Ordering::SeqCst);
    assert_eq!(done(&host, "history.check", json!({}))["syncing"], json!(true));
}

fn problem(host: &Host) -> (Value, Value) {
    let check = done(host, "history.check", json!({}));
    (check["problem"].clone(), check["message"].clone())
}

#[test]
fn history_check_names_the_first_part_that_fails_in_the_order_a_setup_goes() {
    let host = Host::new(None);
    host.enabled.store(false, Ordering::SeqCst);
    assert_eq!(problem(&host), (json!("historyOn"), json!(HISTORY_OFF)));
    assert_eq!(done(&host, "history.check", json!({}))["savesVersions"], json!(false));
    host.enabled.store(true, Ordering::SeqCst);
    held(&host.history).state.last_error = Some("snapshot failed: disk full".to_owned());
    assert_eq!(problem(&host), (json!("savesVersions"), json!("History could not save a version.")));
    held(&host.history).state.last_error = None;
    assert_eq!(problem(&host).0, json!("signedIn"));
    host.session.start_sign_in().expect("a code");
    host.api.granted.store(true, Ordering::SeqCst);
    host.session.wait_sign_in().expect("signed in");
    assert_eq!(problem(&host), (json!("remoteSet"), json!(NO_REMOTE)));
    done(&host, "history.remote.set", json!({ "url": NOTES, "confirmed": true }));
    let check = done(&host, "history.check", json!({}));
    assert_eq!((check["problem"].clone(), check["message"].clone()), (json!("remoteReachable"), json!(NO_REPOSITORY)));
    assert_eq!((check["remoteReachable"].clone(), check["changesWaiting"].clone()), (json!(false), Value::Null));
    let failed = done(&host, "history.sync", json!({}));
    assert_eq!((failed["problem"].clone(), failed["lastPush"]["ok"].clone()), (json!("remoteReachable"), json!(false)));
    host.bare("notes");
    let check = done(&host, "history.check", json!({}));
    assert_eq!(check["problem"], json!("lastPush"), "the repository is back, the last push still failed");
    assert_eq!(check["message"], check["lastPush"]["error"]);
    assert_eq!(problem(&host).1, json!("The sync failed."));
    assert_eq!(done(&host, "history.sync", json!({}))["problem"], Value::Null);
}

#[test]
fn without_git_history_check_says_so() {
    let host = Host::on(Some("you"), Git::at("no-such-git-program"));
    assert_eq!(problem(&host), (json!("savesVersions"), json!(NO_GIT)));
    assert_eq!(problem(&host).0, json!("savesVersions"));
}

#[test]
fn a_repository_that_is_not_on_github_needs_no_account() {
    let host = Host::new(None);
    let at = host.bare("own");
    host.set_remote(&at.to_string_lossy()).expect("set");
    let check = done(&host, "history.sync", json!({}));
    assert_eq!((check["problem"].clone(), check["signedIn"].clone(), check["lastPush"]["ok"].clone()), (Value::Null, json!(false), json!(true)));
}

#[test]
fn an_unreachable_server_is_told_apart_from_a_missing_repository() {
    assert_eq!(remote_problem("fatal: repository 'https://github.com/a/b.git/' not found"), NO_REPOSITORY);
    assert_eq!(remote_problem("remote: Repository not found.\nfatal: repository 'x' not found"), NO_REPOSITORY);
    assert_eq!(remote_problem("fatal: 'x' does not appear to be a git repository"), NO_REPOSITORY);
    assert!(remote_problem("fatal: unable to access 'https://github.com/a/b/': Could not resolve host: github.com").starts_with("Notes could not reach GitHub"));
    assert!(remote_problem("fatal: could not read Username for 'https://github.com': terminal prompts disabled").starts_with("GitHub did not accept the sign-in"));
    assert_eq!(remote_problem("Command failed: git ls-remote"), REPOSITORY_UNREACHABLE);
    let closed = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).expect("a port").port();
    let dir = tempfile::tempdir().expect("a temp dir");
    let raw = Git::find().remote_refs(&format!("http://127.0.0.1:{closed}/a.git"), dir.path(), &[]).expect_err("nothing listens");
    assert!(remote_problem(&raw).starts_with("Notes could not reach GitHub"), "{raw}");
}

#[test]
fn remote_refs_reads_the_main_branch_and_whether_there_is_anything_and_never_takes_an_address_for_an_option() {
    assert_eq!(parse_remote_refs(""), RemoteRefs { main: None, any: false });
    assert_eq!(parse_remote_refs("abc\tHEAD\nabc\trefs/heads/main\n"), RemoteRefs { main: Some("abc".to_owned()), any: true });
    assert_eq!(parse_remote_refs("abc\trefs/heads/master\nabc\trefs/heads/x/refs/heads/main\n"), RemoteRefs { main: None, any: true });
    let dir = tempfile::tempdir().expect("a temp dir");
    let marker = dir.path().join("ran");
    assert!(Git::find().remote_refs(&format!("--upload-pack=touch {};", marker.display()), dir.path(), &[]).is_err());
    assert!(!marker.exists());
    assert_eq!(Git::find().head(&dir.path().join(".git"), dir.path()), None);
}

#[test]
fn no_reply_ever_holds_the_token_or_the_sign_in_code() {
    let basic = |token: &str| base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"));
    let secrets = [SECRET.to_owned(), NEW_SECRET.to_owned(), CODE.to_owned(), DEVICE.to_owned(), basic(SECRET), basic(NEW_SECRET)];
    let args = json!({ "name": "fresh", "url": NOTES, "title": "x", "on": true });
    let ask_all = |host: &Host, when: &str| {
        for command in &COMMANDS {
            let line = json!({ "token": TOKEN, "command": command.name, "args": args }).to_string();
            let reply = handle_line(&line, TOKEN, host).to_value().to_string();
            assert!(secrets.iter().all(|secret| !reply.contains(secret.as_str())), "{when}, {}: {reply}", command.name);
        }
    };
    let host = Host::new(None);
    ask_all(&host, "signed out");
    assert!(host.session.has_pending(), "the code is showing");
    ask_all(&host, "with the code showing");
    host.api.granted.store(true, Ordering::SeqCst);
    host.session.wait_sign_in().expect("signed in");
    ask_all(&host, "just signed in");
    host.bare("notes");
    ask_all(&host, "with a repository");
    held(&host.history).state.last_error = Some(format!("push failed: fatal: unable to access 'https://x:{NEW_SECRET}@github.com/': {}", basic(NEW_SECRET)));
    ask_all(&host, "after a push whose error repeats the token");
    held(&host.history).state.last_error = Some(format!("snapshot failed: {NEW_SECRET}"));
    ask_all(&host, "after a save whose error repeats the token");
    host.api.offline.store(true, Ordering::SeqCst);
    ask_all(&host, "offline");
    host.api.offline.store(false, Ordering::SeqCst);
    host.api.revoked.store(true, Ordering::SeqCst);
    ask_all(&host, "revoked");
}

#[test]
fn every_new_command_is_listed_and_says_what_to_ask_the_person() {
    let host = Host::new(None);
    let listed = done(&host, "commands", json!({}));
    for (name, args, asks) in [
        ("github.status", "{}", "Nothing to ask the person first"),
        ("github.signIn.start", "{}", "Ask the person first whether they want to sign in"),
        ("github.repos.list", "{}", "Nothing to ask the person first"),
        ("github.repos.create", "{ name: string, private?: boolean (default true) }", "Ask the person first whether they want a new repository or an existing one"),
        ("history.remote.set", "{ url: string, confirmed?: boolean }", "Ask the person first which repository to use"),
        ("history.check", "{}", "Nothing to ask the person first"),
        ("history.sync", "{}", "Ask the person first when they have not yet agreed"),
    ] {
        let row = listed.as_array().and_then(|list| list.iter().find(|c| c["name"] == name)).unwrap_or_else(|| panic!("{name} is listed"));
        assert_eq!(row["args"], json!(args), "{name}");
        assert!(row["description"].as_str().is_some_and(|d| d.contains(asks)), "{name}: {row}");
    }
}
