use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value};

use super::http::{Http, HttpRequest, HttpResponse, UreqHttp};
use super::token::SignIn;
use super::{GITHUB_CANCELLED, repo_name_problem};

pub const DEFAULT_CLIENT_ID: &str = "Ov23linEmloxI2IlHYcD";
const SCOPE: &str = "repo";
const MAX_INTERVAL_MS: i64 = 60_000;
const MAX_POLL_FAILURES: u32 = 3;
const MADE_BY_NOTES: &str = "Notes, synced by the Notes app";
const REPO_PAGES: u32 = 5;
const PAGE_SIZE: usize = 100;

pub const UNREACHABLE: &str = "Notes could not reach GitHub. Check the connection and try again.";
pub const EXPIRED: &str = "The code expired before it was entered. Try again for a new code.";
pub const DENIED: &str = "The sign-in was cancelled on github.com. Nothing changed.";
pub const REJECTED: &str = "GitHub no longer accepts this sign-in. Sign in again.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_at: i64,
    pub interval_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repo {
    pub name: String,
    pub full_name: String,
    pub clone_url: String,
    pub from_notes: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedRepo {
    pub repo: Repo,
    pub private: bool,
    pub empty: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoList {
    pub repos: Vec<ListedRepo>,
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub error: String,
    pub rejected: bool,
}

impl Refusal {
    pub fn plain(error: impl Into<String>) -> Self {
        Self { error: error.into(), rejected: false }
    }

    pub(super) fn rejected() -> Self {
        Self { error: REJECTED.to_owned(), rejected: true }
    }
}

type Sleep = Box<dyn Fn(Duration) + Send + Sync>;
type Clock = Box<dyn Fn() -> i64 + Send + Sync>;

pub struct GitHubOptions {
    pub http: Arc<dyn Http>,
    pub sleep: Sleep,
    pub now: Clock,
    pub client_id: Option<String>,
    pub web_base: Option<String>,
    pub api_base: Option<String>,
}

fn epoch_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

impl Default for GitHubOptions {
    fn default() -> Self {
        Self { http: Arc::new(UreqHttp::default()), sleep: Box::new(std::thread::sleep), now: Box::new(epoch_ms), client_id: None, web_base: None, api_base: None }
    }
}

pub struct GitHub {
    http: Arc<dyn Http>,
    sleep: Sleep,
    now: Clock,
    client_id: String,
    web_base: String,
    api_base: String,
}

fn from_env(given: Option<String>, name: &str, fallback: &str) -> String {
    given.filter(|v| !v.is_empty()).or_else(|| std::env::var(name).ok().filter(|v| !v.is_empty())).unwrap_or_else(|| fallback.to_owned())
}

fn str_of(r: &Map<String, Value>, key: &str) -> String {
    r.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn num_of(r: &Map<String, Value>, key: &str) -> f64 {
    r.get(key).and_then(Value::as_f64).filter(|f| f.is_finite()).unwrap_or(0.0)
}

fn parse_object(text: &str) -> Option<Map<String, Value>> {
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map)) => Some(map),
        _ => None,
    }
}

fn parse_repo(v: &Value) -> Option<Repo> {
    let Value::Object(r) = v else { return None };
    let (name, full_name, clone_url) = (str_of(r, "name"), str_of(r, "full_name"), str_of(r, "clone_url"));
    (!name.is_empty() && !full_name.is_empty() && !clone_url.is_empty()).then(|| Repo { name, full_name, clone_url, from_notes: str_of(r, "description") == MADE_BY_NOTES })
}

fn parse_listed(v: &Value) -> Option<ListedRepo> {
    let flag = |key: &str| v.get(key).and_then(Value::as_bool);
    Some(ListedRepo { repo: parse_repo(v)?, private: flag("private") == Some(true), empty: v.get("size").and_then(Value::as_u64) == Some(0) })
}

fn api_message(body: Option<&Map<String, Value>>, fallback: String) -> String {
    let message = body.map(|b| Some(str_of(b, "message")).filter(|m| !m.is_empty()).unwrap_or_else(|| str_of(b, "error_description"))).unwrap_or_default();
    if message.is_empty() { fallback } else { format!("GitHub said: {message}") }
}

pub fn git_auth_env(token: &str) -> Vec<(String, String)> {
    use base64::Engine as _;
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"));
    [
        ("GIT_CONFIG_COUNT", "2".to_owned()),
        ("GIT_CONFIG_KEY_0", "http.https://github.com/.extraheader".to_owned()),
        ("GIT_CONFIG_VALUE_0", format!("Authorization: Basic {basic}")),
        ("GIT_CONFIG_KEY_1", "credential.helper".to_owned()),
        ("GIT_CONFIG_VALUE_1", String::new()),
        ("GIT_TERMINAL_PROMPT", "0".to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}

#[derive(serde::Serialize)]
struct NewRepo<'a> {
    name: &'a str,
    private: bool,
    auto_init: bool,
    description: &'a str,
}

struct Posted {
    status: u16,
    body: Option<Map<String, Value>>,
}

impl GitHub {
    pub fn new(options: GitHubOptions) -> Self {
        let trim = |s: String| s.trim_end_matches('/').to_owned();
        Self {
            http: options.http,
            sleep: options.sleep,
            now: options.now,
            client_id: from_env(options.client_id, "NOTES_APP_GITHUB_CLIENT_ID", DEFAULT_CLIENT_ID),
            web_base: trim(from_env(options.web_base, "NOTES_APP_GITHUB_WEB", "https://github.com")),
            api_base: trim(from_env(options.api_base, "NOTES_APP_GITHUB_API", "https://api.github.com")),
        }
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    pub fn now(&self) -> i64 {
        (self.now)()
    }

    fn post(&self, url: String, form: &[(&str, &str)]) -> Option<Posted> {
        let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(form).finish();
        let headers = vec![("Accept", "application/json".to_owned()), ("Content-Type", "application/x-www-form-urlencoded".to_owned())];
        let r = self.http.send(&HttpRequest { method: "POST", url, headers, body: Some(body) }).ok()?;
        Some(Posted { status: r.status, body: parse_object(&r.text) })
    }

    fn api(&self, token: Option<&str>, method: &'static str, path: &str, body: Option<String>) -> Option<HttpResponse> {
        let mut headers = vec![("Accept", "application/vnd.github+json".to_owned()), ("X-GitHub-Api-Version", "2022-11-28".to_owned()), ("User-Agent", "notes-desktop".to_owned())];
        if let Some(token) = token {
            headers.push(("Authorization", format!("Bearer {token}")));
        }
        if body.is_some() {
            headers.push(("Content-Type", "application/json".to_owned()));
        }
        self.http.send(&HttpRequest { method, url: format!("{}{path}", self.api_base), headers, body }).ok()
    }

    pub fn request_code(&self) -> Result<DeviceCode, String> {
        let Some(r) = self.post(format!("{}/login/device/code", self.web_base), &[("client_id", &self.client_id), ("scope", SCOPE)]) else {
            return Err(UNREACHABLE.to_owned());
        };
        let b = match (&r.body, r.status) {
            (Some(b), 200) => b,
            _ => return Err(api_message(r.body.as_ref(), format!("GitHub did not give a sign-in code ({}).", r.status))),
        };
        let (device_code, user_code, verification_uri) = (str_of(b, "device_code"), str_of(b, "user_code"), str_of(b, "verification_uri"));
        let (expires_in, interval) = (num_of(b, "expires_in"), num_of(b, "interval"));
        if device_code.is_empty() || user_code.is_empty() || verification_uri.is_empty() || expires_in <= 0.0 {
            return Err("GitHub gave an incomplete sign-in code.".to_owned());
        }
        let every = if interval == 0.0 { 5.0 } else { interval };
        Ok(DeviceCode { device_code, user_code, verification_uri, expires_at: self.now() + (expires_in * 1000.0) as i64, interval_ms: (every.max(1.0) * 1000.0) as i64 })
    }

    pub fn wait_for_token(&self, code: &DeviceCode, cancelled: &dyn Fn() -> bool) -> Result<SignIn, String> {
        let mut interval_ms = code.interval_ms;
        let mut failures = 0;
        while !cancelled() {
            if self.now() >= code.expires_at {
                return Err(EXPIRED.to_owned());
            }
            (self.sleep)(Duration::from_millis(u64::try_from(interval_ms).unwrap_or(0)));
            if cancelled() {
                break;
            }
            let r = self.post(
                format!("{}/login/oauth/access_token", self.web_base),
                &[("client_id", &self.client_id), ("device_code", &code.device_code), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")],
            );
            let Some(b) = r.as_ref().and_then(|r| r.body.as_ref()) else {
                failures += 1;
                if failures >= MAX_POLL_FAILURES {
                    return Err(r.map_or_else(|| UNREACHABLE.to_owned(), |r| format!("GitHub gave an unreadable answer ({}).", r.status)));
                }
                continue;
            };
            failures = 0;
            let token = str_of(b, "access_token");
            if !token.is_empty() {
                return self.who_am_i(&token).map(|login| SignIn { token, login }).map_err(|r| r.error);
            }
            let error = str_of(b, "error");
            match error.as_str() {
                "authorization_pending" => continue,
                "slow_down" => {
                    interval_ms = MAX_INTERVAL_MS.min(interval_ms + 5000);
                    continue;
                }
                "expired_token" => return Err(EXPIRED.to_owned()),
                "access_denied" => return Err(DENIED.to_owned()),
                _ => {}
            }
            let status = r.as_ref().map_or(0, |r| r.status);
            let what = if error.is_empty() { status.to_string() } else { error };
            return Err(api_message(Some(b), format!("GitHub refused the sign-in ({what}).")));
        }
        Err(GITHUB_CANCELLED.to_owned())
    }

    pub fn who_am_i(&self, token: &str) -> Result<String, Refusal> {
        let Some(r) = self.api(Some(token), "GET", "/user", None) else { return Err(Refusal::plain(UNREACHABLE)) };
        let b = parse_object(&r.text);
        if r.status == 401 {
            return Err(Refusal::rejected());
        }
        let login = b.as_ref().map(|b| str_of(b, "login")).unwrap_or_default();
        if r.status != 200 || login.is_empty() {
            return Err(Refusal::plain(api_message(b.as_ref(), format!("GitHub did not say who signed in ({}).", r.status))));
        }
        Ok(login)
    }

    fn owned_repos(&self, token: &str, visibility: &str) -> Result<(Vec<Value>, bool), Refusal> {
        let mut repos = Vec::new();
        let mut more = true;
        for page in 1..=REPO_PAGES {
            let path = format!("/user/repos?affiliation=owner&visibility={visibility}&sort=pushed&per_page=100&page={page}");
            let Some(r) = self.api(Some(token), "GET", &path, None) else { return Err(Refusal::plain(UNREACHABLE)) };
            if r.status == 401 {
                return Err(Refusal::rejected());
            }
            let list = match (r.status, serde_json::from_str::<Value>(&r.text)) {
                (200, Ok(Value::Array(list))) => list,
                _ => return Err(Refusal::plain(api_message(parse_object(&r.text).as_ref(), format!("GitHub did not list the repositories ({}).", r.status)))),
            };
            more = list.len() >= PAGE_SIZE;
            repos.extend(list);
            if !more {
                break;
            }
        }
        Ok((repos, more))
    }

    pub fn anyone_can_read(&self, owner_and_name: &str) -> Option<bool> {
        match self.api(None, "GET", &format!("/repos/{owner_and_name}"), None)?.status {
            200 => Some(true),
            404 => Some(false),
            _ => None,
        }
    }

    pub fn private_repos(&self, token: &str) -> Result<Vec<Repo>, Refusal> {
        self.owned_repos(token, "private").map(|(repos, _)| repos.iter().filter_map(parse_repo).collect())
    }

    pub fn all_repos(&self, token: &str) -> Result<RepoList, Refusal> {
        self.owned_repos(token, "all").map(|(repos, more)| RepoList { repos: repos.iter().filter_map(parse_listed).collect(), more })
    }

    pub fn create_private_repo(&self, token: &str, name: &str) -> Result<Repo, Refusal> {
        self.create_repo(token, name, true).map(|made| made.repo)
    }

    pub fn create_repo(&self, token: &str, name: &str, private: bool) -> Result<ListedRepo, Refusal> {
        let problem = repo_name_problem(name);
        if !problem.is_empty() {
            return Err(Refusal::plain(problem));
        }
        let body = serde_json::to_string(&NewRepo { name, private, auto_init: false, description: MADE_BY_NOTES }).unwrap_or_default();
        let Some(r) = self.api(Some(token), "POST", "/user/repos", Some(body)) else { return Err(Refusal::plain(UNREACHABLE)) };
        if r.status == 401 {
            return Err(Refusal::rejected());
        }
        let body = parse_object(&r.text);
        if r.status == 422 && crate::js::js_regex!(r"already exists", "i").is_match(&r.text) {
            return Err(Refusal::plain(format!("You already have a repository called {name}. Pick it from the list or choose another name.")));
        }
        let repo = if r.status == 201 { body.as_ref().and_then(|b| parse_listed(&Value::Object(b.clone()))) } else { None };
        repo.ok_or_else(|| Refusal::plain(api_message(body.as_ref(), format!("GitHub did not create the repository ({}).", r.status))))
    }
}
