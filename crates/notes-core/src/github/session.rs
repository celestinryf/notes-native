use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::client::{DeviceCode, GitHub, ListedRepo, Refusal, Repo, RepoList, git_auth_env};
use super::token::{CANNOT_KEEP, SignIn, TokenStore};
use super::{GITHUB_CANCELLED, GithubStatus, is_github_https};

const DRY_POLL: Duration = Duration::from_millis(200);
const DRY_CODE_MS: i64 = 15 * 60_000;
const DRY_INTERVAL_MS: i64 = 5000;
pub const SIGN_IN_FIRST: &str = "Sign in with GitHub first.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DryMode {
    Off,
    Code,
    SignedIn,
    Rejected,
}

pub fn dry_mode(value: Option<&str>) -> DryMode {
    match value {
        Some("code") => DryMode::Code,
        Some("signed-in") => DryMode::SignedIn,
        Some("rejected") => DryMode::Rejected,
        _ => DryMode::Off,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeShown {
    pub user_code: String,
    pub verification_uri: String,
    pub expires_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenCheck {
    SignedOut,
    Accepted { login: String },
    Rejected { login: String },
    Unknown { login: String, error: String },
}

struct Pending {
    id: u64,
    code: DeviceCode,
    cancelled: Arc<AtomicBool>,
}

struct State {
    sign_in: Option<SignIn>,
    loaded: bool,
    pending: Option<Pending>,
    generation: u64,
    next_pending: u64,
    rejected_login: Option<String>,
    version: u64,
}

type OnChange = Box<dyn FnMut(&GithubStatus) + Send>;

pub struct GitHubSession {
    store: Box<dyn TokenStore>,
    github: GitHub,
    dry: DryMode,
    on_change: Mutex<OnChange>,
    state: Mutex<State>,
}

fn dry_sign_in() -> SignIn {
    SignIn { token: "dry".to_owned(), login: "you".to_owned() }
}

fn dry_repo(name: &str, from_notes: bool) -> Repo {
    Repo { name: name.to_owned(), full_name: format!("you/{name}"), clone_url: format!("https://github.com/you/{name}.git"), from_notes }
}

impl GitHubSession {
    pub fn new(store: Box<dyn TokenStore>, github: GitHub, dry: DryMode, on_change: OnChange) -> Self {
        let signed = matches!(dry, DryMode::SignedIn | DryMode::Rejected);
        Self {
            store,
            github,
            dry,
            on_change: Mutex::new(on_change),
            state: Mutex::new(State {
                sign_in: signed.then(dry_sign_in),
                loaded: dry != DryMode::Off,
                pending: None,
                generation: 0,
                next_pending: 0,
                rejected_login: None,
                version: 0,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn changed(&self) {
        let status = self.status();
        (self.on_change.lock().unwrap_or_else(PoisonError::into_inner))(&status);
    }

    fn current(&self) -> (Option<SignIn>, u64) {
        let mut state = self.lock();
        if !state.loaded {
            state.sign_in = self.store.read();
            state.loaded = true;
        }
        (state.sign_in.clone(), state.version)
    }

    pub fn status(&self) -> GithubStatus {
        let (sign_in, _) = self.current();
        let rejected_login = if sign_in.is_some() { None } else { self.lock().rejected_login.clone() };
        GithubStatus { signed_in: sign_in.is_some(), login: sign_in.map(|s| s.login), can_keep: self.dry != DryMode::Off || self.store.can_keep(), rejected_login }
    }

    pub fn now(&self) -> i64 {
        self.github.now()
    }

    pub fn token(&self) -> Option<String> {
        self.current().0.map(|s| s.token)
    }

    pub fn auth_env_for(&self, remote_url: &str) -> Option<Vec<(String, String)>> {
        let sign_in = self.current().0?;
        (self.dry == DryMode::Off && is_github_https(remote_url)).then(|| git_auth_env(&sign_in.token))
    }

    pub fn start_sign_in(&self) -> Result<CodeShown, String> {
        if self.dry == DryMode::Off && !self.store.can_keep() {
            return Err(CANNOT_KEEP.to_owned());
        }
        self.cancel_sign_in();
        let generation = {
            let mut state = self.lock();
            state.generation += 1;
            state.generation
        };
        let code = if self.dry == DryMode::Off {
            self.github.request_code()?
        } else {
            DeviceCode {
                device_code: "dry".to_owned(),
                user_code: "WDJB-MJHT".to_owned(),
                verification_uri: "https://github.com/login/device".to_owned(),
                expires_at: self.github.now() + DRY_CODE_MS,
                interval_ms: DRY_INTERVAL_MS,
            }
        };
        let mut state = self.lock();
        if generation != state.generation {
            return Err(GITHUB_CANCELLED.to_owned());
        }
        state.next_pending += 1;
        let shown = CodeShown { user_code: code.user_code.clone(), verification_uri: code.verification_uri.clone(), expires_at: code.expires_at };
        state.pending = Some(Pending { id: state.next_pending, code, cancelled: Arc::new(AtomicBool::new(false)) });
        Ok(shown)
    }

    pub fn has_pending(&self) -> bool {
        self.lock().pending.is_some()
    }

    pub fn wait_sign_in(&self) -> Result<String, String> {
        let (id, code, cancelled) = {
            let state = self.lock();
            let Some(p) = &state.pending else { return Err("No sign-in is waiting.".to_owned()) };
            (p.id, p.code.clone(), Arc::clone(&p.cancelled))
        };
        let outcome = if self.dry == DryMode::Off {
            self.github.wait_for_token(&code, &|| cancelled.load(Ordering::SeqCst))
        } else {
            while !cancelled.load(Ordering::SeqCst) {
                std::thread::sleep(DRY_POLL);
            }
            Err(GITHUB_CANCELLED.to_owned())
        };
        let mut state = self.lock();
        if state.pending.as_ref().is_some_and(|p| p.id == id) {
            state.pending = None;
        }
        if cancelled.load(Ordering::SeqCst) {
            return Err(GITHUB_CANCELLED.to_owned());
        }
        let sign_in = outcome?;
        self.store.write(&sign_in)?;
        let login = sign_in.login.clone();
        state.sign_in = Some(sign_in);
        state.loaded = true;
        state.rejected_login = None;
        state.version += 1;
        drop(state);
        self.changed();
        Ok(login)
    }

    pub fn cancel_sign_in(&self) {
        if let Some(p) = self.lock().pending.take() {
            p.cancelled.store(true, Ordering::SeqCst);
        }
    }

    pub fn sign_out(&self) {
        self.cancel_sign_in();
        {
            let mut state = self.lock();
            state.generation += 1;
            if self.dry == DryMode::Off {
                self.store.clear();
            }
            state.sign_in = None;
            state.loaded = true;
            state.rejected_login = None;
            state.version += 1;
        }
        self.changed();
    }

    pub fn recheck(&self, remote_url: &str) -> bool {
        let (Some(sign_in), version) = self.current() else { return false };
        if !is_github_https(remote_url) {
            return false;
        }
        if self.dry != DryMode::Off {
            return self.dry == DryMode::Rejected && self.rejected(version);
        }
        matches!(self.github.who_am_i(&sign_in.token), Err(Refusal { rejected: true, .. })) && self.rejected(version)
    }

    fn rejected(&self, version: u64) -> bool {
        {
            let mut state = self.lock();
            if state.version != version {
                return false;
            }
            let Some(sign_in) = state.sign_in.take() else { return false };
            if self.dry == DryMode::Off {
                self.store.clear();
            }
            state.rejected_login = Some(sign_in.login);
            state.version += 1;
        }
        self.changed();
        true
    }

    pub fn check_token(&self) -> TokenCheck {
        loop {
            let (sign_in, version) = self.current();
            let Some(SignIn { token, login }) = sign_in else {
                return self.status().rejected_login.map_or(TokenCheck::SignedOut, |login| TokenCheck::Rejected { login });
            };
            let answer = match self.dry {
                DryMode::Off => self.github.who_am_i(&token),
                DryMode::Rejected => Err(Refusal::rejected()),
                DryMode::Code | DryMode::SignedIn => Ok(login.clone()),
            };
            match answer {
                Ok(login) => return TokenCheck::Accepted { login },
                Err(Refusal { error, rejected: false }) => return TokenCheck::Unknown { login, error },
                Err(_) if self.rejected(version) => return TokenCheck::Rejected { login },
                Err(_) => {}
            }
        }
    }

    fn after_refusal<T>(&self, version: u64, r: Result<T, Refusal>) -> Result<T, Refusal> {
        if let Err(Refusal { rejected: true, .. }) = &r {
            self.rejected(version);
        }
        r
    }

    pub fn repos(&self) -> Result<Vec<Repo>, Refusal> {
        let (Some(sign_in), version) = self.current() else { return Err(Refusal::plain(SIGN_IN_FIRST)) };
        if self.dry != DryMode::Off {
            return Ok(vec![dry_repo("notes", true), dry_repo("journal", false)]);
        }
        let r = self.github.private_repos(&sign_in.token);
        self.after_refusal(version, r)
    }

    pub fn anyone_can_read(&self, remote: &str) -> Option<bool> {
        if self.dry != DryMode::Off {
            return Some(false);
        }
        let path = remote.strip_prefix("https://github.com/")?;
        self.github.anyone_can_read(path.strip_suffix(".git").unwrap_or(path))
    }

    pub fn all_repos(&self) -> Result<RepoList, Refusal> {
        let (Some(sign_in), version) = self.current() else { return Err(Refusal::plain(SIGN_IN_FIRST)) };
        if self.dry != DryMode::Off {
            let listed = |repo| ListedRepo { repo, private: true, empty: false };
            return Ok(RepoList { repos: vec![listed(dry_repo("notes", true)), listed(dry_repo("journal", false))], more: false });
        }
        let r = self.github.all_repos(&sign_in.token);
        self.after_refusal(version, r)
    }

    pub fn create_repo(&self, name: &str) -> Result<Repo, Refusal> {
        self.create_repo_as(name, true).map(|made| made.repo)
    }

    pub fn create_repo_as(&self, name: &str, private: bool) -> Result<ListedRepo, Refusal> {
        let (Some(sign_in), version) = self.current() else { return Err(Refusal::plain(SIGN_IN_FIRST)) };
        if self.dry != DryMode::Off {
            return Ok(ListedRepo { repo: dry_repo(name, true), private, empty: true });
        }
        let r = self.github.create_repo(&sign_in.token, name, private);
        self.after_refusal(version, r)
    }
}
