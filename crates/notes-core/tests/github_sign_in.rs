use std::collections::VecDeque;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use base64::Engine as _;
use notes_core::git::{Git, RunOptions};
use notes_core::github::{
    CANNOT_KEEP, DEFAULT_CLIENT_ID, DeviceCode, DryMode, GitHub, GitHubOptions, GitHubSession, GithubStatus, Http, HttpRequest, HttpResponse, KeptToken, Refusal, Repo,
    SecretError, Secrets, SignIn, TokenStore, account_sentence, dry_mode, git_auth_env, git_error_text, github_button_label, is_auth_failure, is_github_https, valid_repo_name,
};
use serde_json::{Value, json};

type Expect = Box<dyn Fn(&HttpRequest) + Send + Sync>;

enum Step {
    Reply(u16, String, Option<Expect>),
    Throws,
}

fn reply(status: u16, body: Value) -> Step {
    Step::Reply(status, body.to_string(), None)
}

fn reply_text(status: u16, text: &str) -> Step {
    Step::Reply(status, text.to_owned(), None)
}

fn reply_then(status: u16, body: Value, expect: impl Fn(&HttpRequest) + Send + Sync + 'static) -> Step {
    Step::Reply(status, body.to_string(), Some(Box::new(expect)))
}

#[derive(Default)]
struct FakeHttp {
    script: Mutex<VecDeque<Step>>,
    calls: Mutex<Vec<HttpRequest>>,
}

impl Http for FakeHttp {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        self.calls.lock().expect("calls").push(request.clone());
        let next = self.script.lock().expect("script").pop_front();
        match next {
            None => panic!("unexpected request {}", request.url),
            Some(Step::Throws) => Err("offline".to_owned()),
            Some(Step::Reply(status, text, expect)) => {
                if let Some(expect) = expect {
                    expect(request);
                }
                Ok(HttpResponse { status, text })
            }
        }
    }
}

struct Client {
    gh: GitHub,
    http: Arc<FakeHttp>,
    clock: Arc<AtomicI64>,
}

impl Client {
    fn calls(&self) -> Vec<HttpRequest> {
        self.http.calls.lock().expect("calls").clone()
    }

    fn tick(&self, ms: i64) {
        self.clock.fetch_add(ms, Ordering::SeqCst);
    }
}

fn client(script: Vec<Step>) -> Client {
    let http = Arc::new(FakeHttp { script: Mutex::new(script.into()), calls: Mutex::new(Vec::new()) });
    let clock = Arc::new(AtomicI64::new(1_000_000));
    let read = Arc::clone(&clock);
    let gh = GitHub::new(GitHubOptions {
        http: Arc::clone(&http) as Arc<dyn Http>,
        sleep: Box::new(|_| {}),
        now: Box::new(move || read.load(Ordering::SeqCst)),
        client_id: Some("cid".to_owned()),
        web_base: Some("https://web.test/".to_owned()),
        api_base: Some("https://api.test".to_owned()),
    });
    Client { gh, http, clock }
}

#[derive(Default)]
struct MemSecrets {
    unavailable: AtomicBool,
    value: Mutex<Option<String>>,
    reads: AtomicUsize,
}

#[derive(Clone, Default)]
struct Shared(Arc<MemSecrets>);

impl Secrets for Shared {
    fn available(&self) -> bool {
        !self.0.unavailable.load(Ordering::SeqCst)
    }

    fn get(&self) -> Option<String> {
        self.0.reads.fetch_add(1, Ordering::SeqCst);
        self.0.value.lock().expect("value").clone()
    }

    fn set(&self, text: &str) -> Result<(), SecretError> {
        *self.0.value.lock().expect("value") = Some(text.to_owned());
        Ok(())
    }

    fn delete(&self) {
        *self.0.value.lock().expect("value") = None;
    }
}

fn sign_in(token: &str, login: &str) -> SignIn {
    SignIn { token: token.to_owned(), login: login.to_owned() }
}

fn status(signed_in: bool, login: Option<&str>, rejected_login: Option<&str>) -> GithubStatus {
    GithubStatus { signed_in, login: login.map(str::to_owned), can_keep: true, rejected_login: rejected_login.map(str::to_owned) }
}

fn code() -> DeviceCode {
    DeviceCode { device_code: "dc".to_owned(), user_code: "ABCD-1234".to_owned(), verification_uri: "u".to_owned(), expires_at: 1_000_000 + 900_000, interval_ms: 5000 }
}

fn device_code(device: &str, user: &str) -> Step {
    reply(200, json!({ "device_code": device, "user_code": user, "verification_uri": "u", "expires_in": 900, "interval": 5 }))
}

const REMOTE: &str = "https://github.com/me/notes.git";

struct Made {
    s: Arc<GitHubSession>,
    secrets: Shared,
    changes: Arc<Mutex<Vec<GithubStatus>>>,
    http: Arc<FakeHttp>,
    me: Arc<OnceLock<Weak<GitHubSession>>>,
}

impl Made {
    fn stored(&self) -> Option<SignIn> {
        KeptToken::new(self.secrets.clone()).read()
    }

    fn calls(&self) -> usize {
        self.http.calls.lock().expect("calls").len()
    }
}

fn session_with(script: Vec<Step>, dry: DryMode, can_keep: bool, kept: Option<SignIn>) -> Made {
    let secrets = Shared::default();
    secrets.0.unavailable.store(!can_keep, Ordering::SeqCst);
    if let Some(kept) = kept {
        KeptToken::new(secrets.clone()).write(&kept).expect("kept");
    }
    let c = client(script);
    let changes = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&changes);
    let s = Arc::new(GitHubSession::new(Box::new(KeptToken::new(secrets.clone())), c.gh, dry, Box::new(move |st| record.lock().expect("changes").push(st.clone()))));
    let me = Arc::new(OnceLock::new());
    let _ = me.set(Arc::downgrade(&s));
    Made { s, secrets, changes, http: c.http, me }
}

fn session(script: Vec<Step>) -> Made {
    session_with(script, DryMode::Off, true, None)
}

fn kept_session(script: Vec<Step>) -> Made {
    session_with(script, DryMode::Off, true, Some(sign_in("old", "me")))
}

fn with_session(me: &Arc<OnceLock<Weak<GitHubSession>>>, act: impl Fn(&GitHubSession)) {
    if let Some(s) = me.get().and_then(Weak::upgrade) {
        act(&s);
    }
}

#[test]
fn request_code_posts_the_client_id_and_scope_and_reads_the_device_code() {
    let c =
        client(vec![reply(200, json!({ "device_code": "dc", "user_code": "ABCD-1234", "verification_uri": "https://web.test/login/device", "expires_in": 900, "interval": 5 }))]);
    let r = c.gh.request_code().expect("a code");
    assert_eq!(
        r,
        DeviceCode {
            device_code: "dc".to_owned(),
            user_code: "ABCD-1234".to_owned(),
            verification_uri: "https://web.test/login/device".to_owned(),
            expires_at: 1_000_000 + 900_000,
            interval_ms: 5000
        }
    );
    let calls = c.calls();
    assert_eq!(calls[0].url, "https://web.test/login/device/code");
    assert_eq!(calls[0].body.as_deref(), Some("client_id=cid&scope=repo"));
    assert_eq!(calls[0].header("Accept"), Some("application/json"));
}

#[test]
fn request_code_offline_a_refusal_and_an_incomplete_answer_each_give_plain_words() {
    assert_eq!(client(vec![Step::Throws]).gh.request_code(), Err("Notes could not reach GitHub. Check the connection and try again.".to_owned()));
    assert_eq!(client(vec![reply(404, json!({ "message": "Not Found" }))]).gh.request_code(), Err("GitHub said: Not Found".to_owned()));
    assert_eq!(client(vec![reply(200, json!({ "user_code": "x" }))]).gh.request_code(), Err("GitHub gave an incomplete sign-in code.".to_owned()));
    assert_eq!(client(vec![reply_text(200, "not json")]).gh.request_code(), Err("GitHub did not give a sign-in code (200).".to_owned()));
}

#[test]
fn wait_for_token_polls_through_pending_and_slow_down_then_fetches_the_login() {
    let c = client(vec![
        reply(200, json!({ "error": "authorization_pending" })),
        reply(200, json!({ "error": "slow_down" })),
        reply(200, json!({ "error": "authorization_pending" })),
        reply(200, json!({ "access_token": "tok", "token_type": "bearer", "scope": "repo" })),
        reply_then(200, json!({ "login": "celestin" }), |r| {
            assert_eq!(r.url, "https://api.test/user");
            assert_eq!(r.header("Authorization"), Some("Bearer tok"));
        }),
    ]);
    assert_eq!(c.gh.wait_for_token(&code(), &|| false), Ok(sign_in("tok", "celestin")));
    let calls = c.calls();
    assert_eq!(calls.len(), 5);
    let body = calls[0].body.clone().unwrap_or_default();
    assert!(body.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"), "{body}");
    assert!(body.contains("device_code=dc"), "{body}");
}

#[test]
fn wait_for_token_expiry_denial_cancel_an_unknown_error_and_going_offline_all_stop_with_their_own_words() {
    let wait = |script: Vec<Step>| client(script).gh.wait_for_token(&code(), &|| false);
    assert_eq!(wait(vec![reply(200, json!({ "error": "expired_token" }))]), Err("The code expired before it was entered. Try again for a new code.".to_owned()));
    assert_eq!(wait(vec![reply(200, json!({ "error": "access_denied" }))]), Err("The sign-in was cancelled on github.com. Nothing changed.".to_owned()));
    assert_eq!(wait(vec![reply(200, json!({ "error": "incorrect_device_code", "error_description": "bad" }))]), Err("GitHub said: bad".to_owned()));
    assert_eq!(wait(vec![reply(200, json!({ "error": "incorrect_device_code" }))]), Err("GitHub refused the sign-in (incorrect_device_code).".to_owned()));
    assert_eq!(
        wait(vec![Step::Throws, reply_text(502, "<html>"), reply(200, json!({ "access_token": "tok" })), reply(200, json!({ "login": "me" }))]),
        Ok(sign_in("tok", "me")),
        "two failed polls are ridden out"
    );
    assert_eq!(wait(vec![Step::Throws, Step::Throws, Step::Throws]), Err("Notes could not reach GitHub. Check the connection and try again.".to_owned()));
    assert_eq!(wait(vec![reply_text(502, "<html>"), reply_text(502, "<html>"), reply_text(502, "<html>")]), Err("GitHub gave an unreadable answer (502).".to_owned()));
    assert_eq!(
        wait(vec![reply(200, json!({ "error": "device_flow_disabled", "error_description": "Device Flow must be explicitly enabled for this App" }))]),
        Err("GitHub said: Device Flow must be explicitly enabled for this App".to_owned())
    );
    let c = client(vec![]);
    c.tick(900_001);
    assert_eq!(c.gh.wait_for_token(&code(), &|| false), Err("The code expired before it was entered. Try again for a new code.".to_owned()));
    let polls = AtomicUsize::new(0);
    let cancelled = client(vec![reply(200, json!({ "error": "authorization_pending" }))]);
    assert_eq!(cancelled.gh.wait_for_token(&code(), &|| polls.fetch_add(1, Ordering::SeqCst) > 1), Err("The sign-in was cancelled.".to_owned()));
}

#[test]
fn a_token_github_no_longer_accepts_is_reported_as_such_by_who_am_i_repos_and_create_repo() {
    let rejected = Refusal { error: "GitHub no longer accepts this sign-in. Sign in again.".to_owned(), rejected: true };
    assert_eq!(client(vec![reply(401, json!({ "message": "Bad credentials" }))]).gh.who_am_i("t"), Err(rejected.clone()));
    assert_eq!(client(vec![reply(401, json!({}))]).gh.private_repos("t"), Err(rejected.clone()));
    assert_eq!(client(vec![reply(401, json!({}))]).gh.create_private_repo("t", "notes"), Err(rejected));
}

fn repo(name: &str, from_notes: bool) -> Repo {
    Repo { name: name.to_owned(), full_name: format!("me/{name}"), clone_url: format!("https://github.com/me/{name}.git"), from_notes }
}

#[test]
fn private_repos_asks_for_owned_private_repositories_by_last_push_and_follows_pages() {
    let page1: Vec<Value> = (0..100).map(|i| json!({ "name": format!("r{i}"), "full_name": format!("me/r{i}"), "clone_url": format!("https://github.com/me/r{i}.git") })).collect();
    let c = client(vec![
        reply(200, Value::Array(page1)),
        reply(
            200,
            json!([{ "name": "last", "full_name": "me/last", "clone_url": "https://github.com/me/last.git", "private": true, "description": "Notes, synced by the Notes app" }, { "name": "broken" }]),
        ),
    ]);
    let repos = c.gh.private_repos("t").expect("repositories");
    assert_eq!(repos.len(), 101);
    assert_eq!(repos[100], repo("last", true));
    assert!(!repos[0].from_notes, "a repository without the Notes description was not made by Notes");
    let calls = c.calls();
    assert_eq!(calls[0].url, "https://api.test/user/repos?affiliation=owner&visibility=private&sort=pushed&per_page=100&page=1");
    assert!(calls[1].url.ends_with("page=2"));
    assert_eq!(client(vec![reply(200, json!({ "message": "nope" }))]).gh.private_repos("t"), Err(Refusal::plain("GitHub said: nope")));
}

#[test]
fn create_private_repo_validates_the_name_posts_private_and_explains_a_taken_name() {
    let c = client(vec![reply(201, json!({ "name": "notes", "full_name": "me/notes", "clone_url": "https://github.com/me/notes.git" }))]);
    assert_eq!(c.gh.create_private_repo("t", "notes"), Ok(repo("notes", false)));
    let calls = c.calls();
    assert_eq!(calls[0].url, "https://api.test/user/repos");
    let sent: Value = serde_json::from_str(calls[0].body.as_deref().unwrap_or_default()).expect("json");
    assert_eq!(sent, json!({ "name": "notes", "private": true, "auto_init": false, "description": "Notes, synced by the Notes app" }));
    let taken = client(vec![reply(422, json!({ "message": "Repository creation failed.", "errors": [{ "message": "name already exists on this account" }] }))])
        .gh
        .create_private_repo("t", "notes");
    assert_eq!(taken, Err(Refusal::plain("You already have a repository called notes. Pick it from the list or choose another name.")));
    assert_eq!(
        client(vec![]).gh.create_private_repo("t", "my notes"),
        Err(Refusal::plain("A repository name uses letters, digits, dots, dashes and underscores, and does not end in .git."))
    );
    assert_eq!(client(vec![]).gh.create_private_repo("t", ""), Err(Refusal::plain("Give the repository a name.")));
    assert_eq!(
        client(vec![reply(403, json!({ "message": "Resource not accessible" }))]).gh.create_private_repo("t", "ok"),
        Err(Refusal::plain("GitHub said: Resource not accessible"))
    );
}

#[test]
fn valid_repo_name_and_is_github_https() {
    assert!(valid_repo_name("notes"));
    assert!(valid_repo_name("my.notes-2_x"));
    assert!(!valid_repo_name(".."));
    assert!(!valid_repo_name(""));
    assert!(!valid_repo_name("a/b"));
    assert!(!valid_repo_name("notes.git"));
    assert!(is_github_https("https://github.com/me/notes.git"));
    assert!(is_github_https("  https://github.com/me/notes"));
    assert!(!is_github_https("git@github.com:me/notes.git"));
    assert!(!is_github_https("https://gitlab.com/me/notes.git"));
    assert!(!is_github_https("https://github.com.evil.test/x"));
    assert!(!is_github_https("https://example.com/github.com-mirror.git"));
}

#[test]
fn github_button_label_and_account_sentence_follow_the_sign_in_state_with_no_status_as_signed_out() {
    let out = status(false, None, None);
    let on = status(true, Some("celes"), None);
    assert_eq!(github_button_label(None, ""), "Sync with GitHub…");
    assert_eq!(github_button_label(Some(&out), ""), "Sync with GitHub…");
    assert_eq!(github_button_label(None, REMOTE), "Sign in with GitHub…");
    assert_eq!(github_button_label(Some(&out), REMOTE), "Sign in with GitHub…");
    assert_eq!(github_button_label(Some(&on), ""), "Choose a repository…");
    assert_eq!(github_button_label(Some(&on), REMOTE), "Change repository…");
    assert!(account_sentence(None).starts_with("Not signed in to GitHub. Sign in so Notes can sync"));
    assert_eq!(account_sentence(Some(&out)), account_sentence(None));
    assert_eq!(account_sentence(Some(&on)), "Signed in to GitHub as celes.");
}

fn env_of(pairs: &[(String, String)], key: &str) -> Option<String> {
    pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
}

#[test]
fn git_auth_env_hands_the_token_to_git_through_config_variables_never_arguments() {
    let env = git_auth_env("tok");
    let basic = base64::engine::general_purpose::STANDARD.encode("x-access-token:tok");
    assert_eq!(env_of(&env, "GIT_CONFIG_COUNT").as_deref(), Some("2"));
    assert_eq!(env_of(&env, "GIT_CONFIG_KEY_0").as_deref(), Some("http.https://github.com/.extraheader"));
    assert_eq!(env_of(&env, "GIT_CONFIG_VALUE_0"), Some(format!("Authorization: Basic {basic}")));
    assert_eq!(env_of(&env, "GIT_CONFIG_KEY_1").as_deref(), Some("credential.helper"));
    assert_eq!(env_of(&env, "GIT_CONFIG_VALUE_1").as_deref(), Some(""));
    assert_eq!(env_of(&env, "GIT_TERMINAL_PROMPT").as_deref(), Some("0"));
    assert_eq!(env.len(), 6);
}

#[test]
fn the_default_client_id_is_the_registered_oauth_app_and_an_option_overrides_it() {
    assert_eq!(DEFAULT_CLIENT_ID, "Ov23linEmloxI2IlHYcD");
    if std::env::var_os("NOTES_APP_GITHUB_CLIENT_ID").is_none() {
        assert_eq!(GitHub::new(GitHubOptions::default()).client_id(), DEFAULT_CLIENT_ID);
    }
    assert_eq!(GitHub::new(GitHubOptions { client_id: Some("other".to_owned()), ..GitHubOptions::default() }).client_id(), "other");
}

#[test]
fn the_token_store_keeps_the_sign_in_reads_it_back_and_refuses_without_a_credential_store() {
    let secrets = Shared::default();
    let store = KeptToken::new(secrets.clone());
    assert_eq!(store.read(), None);
    assert_eq!(store.write(&sign_in("tok", "me")), Ok(()));
    let kept: Value = serde_json::from_str(secrets.0.value.lock().expect("value").as_deref().unwrap_or_default()).expect("json");
    assert_eq!(kept, json!({ "token": "tok", "login": "me" }));
    assert_eq!(store.read(), Some(sign_in("tok", "me")));
    store.clear();
    assert_eq!(store.read(), None);
    let off = Shared::default();
    off.0.unavailable.store(true, Ordering::SeqCst);
    let refusing = KeptToken::new(off.clone());
    assert_eq!(refusing.write(&sign_in("t", "l")), Err(CANNOT_KEEP.to_owned()));
    assert!(!refusing.can_keep());
    assert_eq!(*off.0.value.lock().expect("value"), None, "a store that refuses keeps nothing");
}

#[test]
fn the_token_store_treats_an_unreadable_or_malformed_entry_as_no_sign_in() {
    let secrets = Shared::default();
    let store = KeptToken::new(secrets.clone());
    for raw in ["garbage", "not json", r#"{"token":"","login":"x"}"#, "[1]", r#"{"token":"t"}"#, r#"{"token":1,"login":"x"}"#] {
        *secrets.0.value.lock().expect("value") = Some(raw.to_owned());
        assert_eq!(store.read(), None, "{raw}");
    }
}

#[test]
fn a_sign_in_keeps_the_token_reports_the_login_and_gives_git_the_auth_env_for_github_com() {
    let m = session(vec![
        reply(200, json!({ "device_code": "dc", "user_code": "ABCD-1234", "verification_uri": "https://web.test/login/device", "expires_in": 900, "interval": 5 })),
        reply(200, json!({ "access_token": "tok" })),
        reply(200, json!({ "login": "me" })),
    ]);
    assert_eq!(m.s.status(), status(false, None, None));
    assert_eq!(m.s.auth_env_for(REMOTE), None);
    let started = m.s.start_sign_in().expect("a code");
    assert_eq!(started.user_code, "ABCD-1234");
    assert_eq!(started.verification_uri, "https://web.test/login/device");
    assert_eq!(started.expires_at - m.s.now(), 900_000, "the session reads the same clock the code's expiry was set by");
    assert_eq!(m.s.wait_sign_in(), Ok("me".to_owned()));
    assert_eq!(m.s.status(), status(true, Some("me"), None));
    assert_eq!(m.stored(), Some(sign_in("tok", "me")));
    assert_eq!(*m.changes.lock().expect("changes"), [status(true, Some("me"), None)]);
    let basic = base64::engine::general_purpose::STANDARD.encode("x-access-token:tok");
    assert_eq!(m.s.auth_env_for(REMOTE).and_then(|e| env_of(&e, "GIT_CONFIG_VALUE_0")), Some(format!("Authorization: Basic {basic}")));
    assert_eq!(m.s.auth_env_for("git@github.com:me/notes.git"), None);
    assert_eq!(m.s.auth_env_for(""), None);
    m.s.sign_out();
    assert_eq!(m.s.status(), status(false, None, None));
    assert_eq!(m.stored(), None);
    assert_eq!(m.s.auth_env_for(REMOTE), None);
    assert_eq!(m.s.wait_sign_in(), Err("No sign-in is waiting.".to_owned()));
}

#[test]
fn a_sign_in_is_refused_up_front_when_the_computer_cannot_protect_it_and_a_denied_one_keeps_nothing() {
    let off = session_with(vec![], DryMode::Off, false, None);
    assert_eq!(off.s.start_sign_in(), Err(CANNOT_KEEP.to_owned()));
    let denied = session(vec![device_code("dc", "C"), reply(200, json!({ "error": "access_denied" }))]);
    assert!(denied.s.start_sign_in().is_ok());
    assert_eq!(denied.s.wait_sign_in(), Err("The sign-in was cancelled on github.com. Nothing changed.".to_owned()));
    assert!(!denied.s.status().signed_in);
    assert_eq!(denied.stored(), None);
    assert!(denied.changes.lock().expect("changes").is_empty());
}

#[test]
fn cancelling_a_wait_ends_it_and_a_second_start_replaces_the_first() {
    let me: Arc<OnceLock<Weak<GitHubSession>>> = Arc::new(OnceLock::new());
    let hook = Arc::clone(&me);
    let m = session(vec![
        device_code("dc1", "ONE"),
        device_code("dc2", "TWO"),
        reply_then(200, json!({ "error": "authorization_pending" }), move |r| {
            assert!(r.body.as_deref().unwrap_or_default().contains("device_code=dc2"), "the second code is the one polled");
            with_session(&hook, GitHubSession::cancel_sign_in);
        }),
    ]);
    let _ = me.set(m.me.get().cloned().expect("session"));
    assert_eq!(m.s.start_sign_in().map(|c| c.user_code), Ok("ONE".to_owned()));
    assert_eq!(m.s.start_sign_in().map(|c| c.user_code), Ok("TWO".to_owned()));
    assert_eq!(m.s.wait_sign_in(), Err("The sign-in was cancelled.".to_owned()));
    assert!(!m.s.has_pending());
}

#[test]
fn a_cancel_that_lands_while_a_poll_is_in_flight_keeps_nothing() {
    let me: Arc<OnceLock<Weak<GitHubSession>>> = Arc::new(OnceLock::new());
    let hook = Arc::clone(&me);
    let ran = Arc::new(AtomicBool::new(false));
    let saw = Arc::clone(&ran);
    let m = session(vec![
        device_code("dc", "C"),
        reply_then(200, json!({ "access_token": "tok" }), move |_| {
            saw.store(true, Ordering::SeqCst);
            with_session(&hook, GitHubSession::cancel_sign_in);
        }),
        reply(200, json!({ "login": "me" })),
    ]);
    let _ = me.set(m.me.get().cloned().expect("session"));
    assert!(m.s.start_sign_in().is_ok());
    assert_eq!(m.s.wait_sign_in(), Err("The sign-in was cancelled.".to_owned()));
    assert!(ran.load(Ordering::SeqCst), "the poll ran");
    assert!(!m.s.status().signed_in);
    assert_eq!(m.stored(), None);
}

#[test]
fn the_kept_sign_in_is_read_lazily_and_github_rejecting_the_token_drops_it_and_names_the_account() {
    let m = kept_session(vec![reply(401, json!({}))]);
    assert_eq!(m.secrets.0.reads.load(Ordering::SeqCst), 0, "nothing is read before the first use");
    assert_eq!(m.s.status(), status(true, Some("me"), None));
    assert!(m.s.repos().is_err());
    assert_eq!(m.s.status(), status(false, None, Some("me")));
    assert_eq!(m.stored(), None);
    assert_eq!(m.s.create_repo("x"), Err(Refusal::plain("Sign in with GitHub first.")));
}

#[test]
fn dry_modes_a_fixed_code_that_waits_and_a_signed_in_account_with_fake_repositories() {
    let coded = session_with(vec![], DryMode::Code, true, None);
    assert_eq!(coded.s.start_sign_in().map(|c| c.user_code), Ok("WDJB-MJHT".to_owned()));
    let waiting = Arc::clone(&coded.s);
    let waiter = std::thread::spawn(move || waiting.wait_sign_in());
    std::thread::sleep(std::time::Duration::from_millis(50));
    coded.s.cancel_sign_in();
    assert!(waiter.join().expect("the wait ends").is_err());
    assert_eq!(coded.calls(), 0);
    let signed = session_with(vec![], DryMode::SignedIn, true, None);
    assert_eq!(signed.s.status(), status(true, Some("you"), None));
    let names: Vec<String> = signed.s.repos().expect("fake repositories").into_iter().map(|r| r.name).collect();
    assert_eq!(names, ["notes", "journal"]);
    assert_eq!(
        signed.s.create_repo("mine"),
        Ok(Repo { name: "mine".to_owned(), full_name: "you/mine".to_owned(), clone_url: "https://github.com/you/mine.git".to_owned(), from_notes: true })
    );
    assert_eq!(signed.s.auth_env_for("https://github.com/you/mine.git"), None, "dry mode never builds a real header");
    assert_eq!(signed.stored(), None, "dry mode writes nothing");
    assert_eq!(signed.calls(), 0);
}

#[test]
fn recheck_a_token_github_refuses_is_dropped_names_the_account_and_is_not_checked_again() {
    let m = kept_session(vec![reply_then(401, json!({ "message": "Bad credentials" }), |r| {
        assert_eq!(r.url, "https://api.test/user");
        assert_eq!(r.header("Authorization"), Some("Bearer old"));
    })]);
    assert!(m.s.recheck(REMOTE));
    assert_eq!(m.s.status(), status(false, None, Some("me")));
    assert_eq!(m.stored(), None);
    assert_eq!(*m.changes.lock().expect("changes"), [status(false, None, Some("me"))]);
    assert_eq!(m.s.auth_env_for(REMOTE), None, "git falls back to the credentials it has");
    assert!(!m.s.recheck(REMOTE));
    assert_eq!(m.calls(), 1);
}

#[test]
fn recheck_keeps_the_sign_in_when_github_accepts_it_cannot_be_reached_or_answers_with_another_error() {
    let answers: Vec<fn() -> Step> = vec![|| reply(200, json!({ "login": "me" })), || Step::Throws, || reply(500, json!({})), || reply(403, json!({ "message": "rate limited" }))];
    for (i, answer) in answers.into_iter().enumerate() {
        let m = kept_session(vec![answer()]);
        assert!(!m.s.recheck(REMOTE), "answer {i}");
        assert_eq!(m.s.status(), status(true, Some("me"), None));
        assert_eq!(m.stored(), Some(sign_in("old", "me")));
        assert!(m.changes.lock().expect("changes").is_empty());
    }
}

#[test]
fn recheck_asks_github_only_for_an_https_github_com_remote_while_a_sign_in_is_kept() {
    for remote in ["git@github.com:me/notes.git", "https://gitlab.com/me/notes.git", "C:\\backups\\notes.git", ""] {
        let m = kept_session(vec![]);
        assert!(!m.s.recheck(remote), "{remote}");
        assert!(m.s.status().signed_in);
        assert_eq!(m.calls(), 0);
    }
    let none = session(vec![]);
    assert!(!none.s.recheck(REMOTE));
    assert_eq!(none.calls(), 0);
}

#[test]
fn recheck_never_drops_a_sign_in_that_changed_while_github_was_answering() {
    let me: Arc<OnceLock<Weak<GitHubSession>>> = Arc::new(OnceLock::new());
    let hook = Arc::clone(&me);
    let m = kept_session(vec![reply_then(401, json!({}), move |_| with_session(&hook, GitHubSession::sign_out))]);
    let _ = me.set(m.me.get().cloned().expect("session"));
    assert!(!m.s.recheck(REMOTE));
    assert_eq!(m.s.status(), status(false, None, None), "a deliberate sign-out is not reported as a refusal");
}

#[test]
fn recheck_never_drops_a_new_sign_in_made_while_github_was_answering() {
    let me: Arc<OnceLock<Weak<GitHubSession>>> = Arc::new(OnceLock::new());
    let hook = Arc::clone(&me);
    let m = kept_session(vec![
        reply_then(401, json!({}), move |_| {
            with_session(&hook, |s| {
                assert!(s.start_sign_in().is_ok());
                assert_eq!(s.wait_sign_in(), Ok("other".to_owned()));
            })
        }),
        device_code("dc", "C"),
        reply(200, json!({ "access_token": "new" })),
        reply(200, json!({ "login": "other" })),
    ]);
    let _ = me.set(m.me.get().cloned().expect("session"));
    assert!(!m.s.recheck(REMOTE));
    assert_eq!(m.s.status(), status(true, Some("other"), None));
    assert_eq!(m.stored(), Some(sign_in("new", "other")));
    assert_eq!(m.calls(), 4);
}

#[test]
fn signing_in_again_or_signing_out_clears_the_refused_account() {
    let m = kept_session(vec![
        reply(401, json!({})),
        device_code("dc", "C"),
        reply(200, json!({ "access_token": "new" })),
        reply(200, json!({ "login": "me" })),
        reply(401, json!({})),
    ]);
    m.s.recheck(REMOTE);
    assert_eq!(m.s.status().rejected_login.as_deref(), Some("me"));
    assert!(m.s.start_sign_in().is_ok());
    assert_eq!(m.s.wait_sign_in(), Ok("me".to_owned()));
    assert_eq!(m.s.status(), status(true, Some("me"), None));
    assert_eq!(m.stored(), Some(sign_in("new", "me")));
    assert!(m.s.recheck(REMOTE));
    m.s.sign_out();
    assert_eq!(m.s.status().rejected_login, None);
}

#[test]
fn repos_and_create_repo_report_a_refused_token_the_same_way_recheck_does() {
    let listed = kept_session(vec![reply(401, json!({}))]);
    assert!(listed.s.repos().is_err_and(|r| r.rejected));
    assert_eq!(listed.s.status().rejected_login.as_deref(), Some("me"));
    let created = kept_session(vec![reply(401, json!({}))]);
    assert!(created.s.create_repo("notes").is_err_and(|r| r.rejected));
    assert_eq!(created.s.status().rejected_login.as_deref(), Some("me"));
    assert!(client(vec![reply(401, json!({}))]).gh.who_am_i("t").is_err_and(|r| r.rejected));
}

#[test]
fn the_rejected_dry_mode_refuses_the_fake_account_on_the_first_recheck_without_a_request() {
    let m = session_with(vec![], DryMode::Rejected, true, None);
    assert_eq!(m.s.status(), status(true, Some("you"), None));
    assert!(m.s.recheck("https://github.com/you/notes.git"));
    assert_eq!(m.s.status(), status(false, None, Some("you")));
    assert_eq!(m.stored(), None);
    assert_eq!(m.calls(), 0);
}

#[test]
fn dry_mode_reads_only_the_known_modes() {
    assert_eq!(dry_mode(Some("code")), DryMode::Code);
    assert_eq!(dry_mode(Some("signed-in")), DryMode::SignedIn);
    assert_eq!(dry_mode(Some("rejected")), DryMode::Rejected);
    assert_eq!(dry_mode(Some("Rejected")), DryMode::Off);
    assert_eq!(dry_mode(Some("yes")), DryMode::Off);
    assert_eq!(dry_mode(Some("")), DryMode::Off);
    assert_eq!(dry_mode(None), DryMode::Off);
}

#[test]
fn is_auth_failure_matches_git_refusing_the_credentials_and_nothing_else() {
    let refused = [
        "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
        "remote: Invalid username or token. Password authentication is not supported for Git operations.\nfatal: Authentication failed for 'https://github.com/me/notes.git/'",
        "fatal: unable to access 'https://github.com/me/notes.git/': The requested URL returned error: 401",
        "git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.",
    ];
    for raw in refused {
        assert!(is_auth_failure(raw), "{raw}");
    }
    let other = [
        "remote: Permission to me/notes.git denied to someone.\nfatal: unable to access 'https://github.com/me/notes.git/': The requested URL returned error: 403",
        "fatal: unable to access 'https://github.com/me/notes.git/': Could not resolve host: github.com",
        "error: unable to create 'C:/Users/me/history/.git/index.lock': Permission denied",
        " ! [rejected]        HEAD -> main (fetch first)",
        "",
    ];
    for raw in other {
        assert!(!is_auth_failure(raw), "{raw}");
    }
}

#[test]
fn git_error_text_tells_a_refused_sign_in_from_an_account_that_cannot_write_and_a_local_permission_error_from_both() {
    let text = |raw: &str| git_error_text(raw).map(|e| e.text).unwrap_or_default();
    assert_eq!(
        text("push failed: fatal: could not read Username for 'https://github.com': terminal prompts disabled"),
        "GitHub did not accept the sign-in, so Notes could not sync."
    );
    assert!(text("push failed: remote: Permission to me/notes.git denied to someone.").starts_with("GitHub did not let this account write to the repository."));
    assert!(text("push failed: The requested URL returned error: 403").contains("did not let this account write"));
    assert!(!text("commit failed: unable to create '.git/index.lock': Permission denied").contains("GitHub"));
}

#[test]
fn account_sentence_names_the_account_whose_sign_in_github_stopped_accepting() {
    let refused = status(false, None, Some("celes"));
    assert_eq!(account_sentence(Some(&refused)), "Sign in again as celes to keep syncing.");
    assert_eq!(github_button_label(Some(&refused), REMOTE), "Sign in with GitHub…");
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git").args(args).current_dir(dir).output().expect("git runs");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn every_file(dir: &Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .expect("read dir")
        .flat_map(|e| {
            let path = e.expect("entry").path();
            if path.is_dir() { every_file(&path) } else { vec![path] }
        })
        .collect()
}

#[test]
fn a_push_with_the_auth_env_leaves_the_token_in_no_file_of_either_repository() {
    let token = "ghp_notreallyatoken0123456789abcdefABCDEF";
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"));
    let work = tempfile::tempdir().expect("a temp dir");
    let bare = tempfile::tempdir().expect("a temp dir");
    git(bare.path(), &["init", "-q", "--bare", "-b", "main"]);
    git(work.path(), &["init", "-q", "-b", "main"]);
    std::fs::write(work.path().join("Note.md"), "words\n").expect("write");
    git(work.path(), &["add", "Note.md"]);
    git(work.path(), &["-c", "user.name=Notes", "-c", "user.email=notes@localhost", "commit", "-q", "-m", "first"]);
    git(work.path(), &["remote", "add", "origin", &bare.path().to_string_lossy()]);
    let env = git_auth_env(token);
    let pairs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let pushed = Git::find().run(&["push", "-q", "-u", "origin", "HEAD:main"], work.path(), RunOptions { env: &pairs, ..RunOptions::default() });
    assert!(pushed.ok(), "{:?}", pushed.error);
    let files: Vec<_> = every_file(&work.path().join(".git")).into_iter().chain(every_file(bare.path())).collect();
    assert!(files.len() > 10);
    for file in files {
        let bytes = std::fs::read(&file).expect("read");
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains(token) && !text.contains(&basic), "{} holds the token", file.display());
    }
}

fn one_answer_server(status_line: &'static str, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("address"));
    let served = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut head = String::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).expect("read") == 0 || line == "\r\n" {
                break;
            }
            head.push_str(&line);
        }
        let mut out = stream;
        write!(out, "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).expect("write");
        head
    });
    (base, served)
}

#[test]
fn the_real_http_client_hands_back_an_error_status_as_an_answer_and_sends_the_bearer_token() {
    let (base, served) = one_answer_server("401 Unauthorized", r#"{"message":"Bad credentials"}"#);
    let gh = GitHub::new(GitHubOptions { api_base: Some(base), ..GitHubOptions::default() });
    assert_eq!(gh.who_am_i("tok"), Err(Refusal { error: "GitHub no longer accepts this sign-in. Sign in again.".to_owned(), rejected: true }));
    let head = served.join().expect("served").to_ascii_lowercase();
    assert!(head.starts_with("get /user http/1.1"), "{head}");
    assert!(head.contains("authorization: bearer tok"), "{head}");
    assert!(head.contains("user-agent: notes-desktop"), "{head}");
}

#[test]
fn the_real_http_client_reports_a_closed_port_as_unreachable() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").expect("bind").local_addr().expect("address").port();
    let gh = GitHub::new(GitHubOptions { web_base: Some(format!("http://127.0.0.1:{port}")), ..GitHubOptions::default() });
    assert_eq!(gh.request_code(), Err("Notes could not reach GitHub. Check the connection and try again.".to_owned()));
}
