use std::sync::Arc;

use serde::Serialize;
use serde_json::{Map, Value, json};

use super::{BAD_REMOTE, ControlHost, GIVE_URL, Reply, parse_history_remote};
use crate::git::RemoteRefs;
use crate::github::{GitHubSession, ListedRepo, TokenCheck, account_sentence, git_error_text, is_github_https, is_linked_notice, is_sync_error, remote_problem, repo_name_problem};
use crate::history::HistoryState;

pub const GIVE_NAME: &str = "Give name: the name of the new repository.";
pub const PRIVATE_NOT_FLAG: &str = "private must be true or false.";
pub const CONFIRMED_NOT_FLAG: &str = "confirmed must be true or false.";
pub const HAS_COMMITS: &str = "That repository already has commits. Notes would bring its files into the notes folder and add the notes to it. Ask the person whether to use it, then send the command again with confirmed: true.";
pub const IS_PUBLIC: &str =
    "That repository is public, so anyone could read the notes in it. Ask the person whether they want that, then send the command again with confirmed: true.";
pub const MAY_BE_PUBLIC: &str = "Notes could not see whether that repository is public. If it is, anyone could read the notes in it. Ask the person whether to use it, then send the command again with confirmed: true.";
pub const ASK_ANYWAY: &str =
    "Notes could not see whether that repository already has commits. Ask the person whether to use it anyway, then send the command again with confirmed: true.";
pub const HISTORY_OFF: &str = "History is off, so nothing is backed up. The person can turn it on in Notes, under History and sync.";
pub const NO_GIT: &str = "Notes keeps history with git, but could not start it. Install Git, then restart Notes.";
pub const NO_REMOTE: &str = "No repository is set. Ask the person whether to use an existing one or make a new one, then set it with history.remote.set.";
pub const NOTHING_PUSHED: &str = "Notes has not sent anything to this repository yet. history.sync does it now.";
pub const NEVER_SAVED: &str = "History could not save a version.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    SignInStopped,
    RepoMade { name: String, private: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryNow {
    pub enabled: bool,
    pub remote: String,
    pub head: Option<String>,
    pub state: HistoryState,
    pub syncing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LastPush {
    pub at: Option<String>,
    pub ok: Option<bool>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryCheck {
    pub history_on: bool,
    pub saves_versions: bool,
    pub signed_in: bool,
    pub login: Option<String>,
    pub token_accepted: Option<bool>,
    pub remote_set: bool,
    pub remote_reachable: Option<bool>,
    pub last_push: LastPush,
    pub linked_files_saved: Option<bool>,
    pub changes_waiting: Option<bool>,
    pub syncing: bool,
    pub problem: Option<&'static str>,
    pub message: Option<String>,
}

struct Account {
    signed_in: bool,
    login: Option<String>,
    token_accepted: Option<bool>,
    error: Option<String>,
}

impl From<TokenCheck> for Account {
    fn from(check: TokenCheck) -> Self {
        match check {
            TokenCheck::SignedOut => Self { signed_in: false, login: None, token_accepted: None, error: None },
            TokenCheck::Accepted { login } => Self { signed_in: true, login: Some(login), token_accepted: Some(true), error: None },
            TokenCheck::Rejected { login } => Self {
                signed_in: false,
                error: Some(format!("GitHub no longer accepts the sign-in of {login}. Ask the person to sign in again.")),
                login: Some(login),
                token_accepted: Some(false),
            },
            TokenCheck::Unknown { login, error } => Self { signed_in: true, login: Some(login), token_accepted: None, error: Some(error) },
        }
    }
}

fn with_github<T>(host: &dyn ControlHost, act: impl FnOnce(&GitHubSession) -> T) -> Result<T, String> {
    let session: Arc<GitHubSession> = host.github()?;
    let before = session.status().signed_in;
    let answer = act(&session);
    if before && session.status().rejected_login.is_some() {
        host.tell(News::SignInStopped);
    }
    Ok(answer)
}

fn flag(args: &Map<String, Value>, name: &str, unset: bool, wrong: &str) -> Result<bool, Reply> {
    args.get(name).map_or(Ok(unset), |value| value.as_bool().ok_or_else(|| Reply::fail(wrong)))
}

fn repo_value(listed: &ListedRepo) -> Value {
    json!({
        "name": listed.repo.name,
        "url": listed.repo.clone_url,
        "private": listed.private,
        "empty": listed.empty,
        "madeByNotes": listed.repo.from_notes,
    })
}

pub(super) fn github_status(_: &Map<String, Value>, host: &dyn ControlHost) -> Reply {
    let asked = with_github(host, |session| {
        let waiting = session.has_pending();
        (Account::from(session.check_token()), waiting)
    });
    match asked {
        Ok((account, waiting)) => Reply::Done(json!({
            "signedIn": account.signed_in,
            "login": account.login,
            "tokenAccepted": account.token_accepted,
            "waitingForPerson": waiting,
            "error": account.error,
        })),
        Err(error) => Reply::fail(error),
    }
}

pub(super) fn start_sign_in(_: &Map<String, Value>, host: &dyn ControlHost) -> Reply {
    let status = match host.github() {
        Ok(session) => session.status(),
        Err(error) => return Reply::fail(error),
    };
    if status.signed_in {
        return Reply::fail(already_signed_in(status.login.as_deref().unwrap_or_default()));
    }
    host.start_sign_in().map_or_else(Reply::fail, |()| Reply::Done(json!({ "started": true })))
}

pub fn already_signed_in(login: &str) -> String {
    format!("Notes is already signed in to GitHub as {login}. github.status says whether GitHub still accepts that sign-in.")
}

pub(super) fn list_repos(_: &Map<String, Value>, host: &dyn ControlHost) -> Reply {
    match with_github(host, GitHubSession::all_repos) {
        Ok(Ok(list)) => Reply::Done(json!({ "repos": list.repos.iter().map(repo_value).collect::<Vec<_>>(), "more": list.more })),
        Ok(Err(refusal)) => Reply::fail(refusal.error),
        Err(error) => Reply::fail(error),
    }
}

pub(super) fn create_repo(args: &Map<String, Value>, host: &dyn ControlHost) -> Reply {
    let Some(name) = args.get("name").and_then(Value::as_str) else { return Reply::fail(GIVE_NAME) };
    let private = match flag(args, "private", true, PRIVATE_NOT_FLAG) {
        Ok(private) => private,
        Err(reply) => return reply,
    };
    let problem = repo_name_problem(name);
    if !problem.is_empty() {
        return Reply::fail(problem);
    }
    if let Err(error) = host.can_change() {
        return Reply::fail(error);
    }
    match with_github(host, |session| session.create_repo_as(name, private)) {
        Ok(Ok(made)) => {
            host.tell(News::RepoMade { name: made.repo.name.clone(), private: made.private });
            Reply::Done(repo_value(&made))
        }
        Ok(Err(refusal)) => Reply::fail(refusal.error),
        Err(error) => Reply::fail(error),
    }
}

fn question_about(remote: &str, host: &dyn ControlHost) -> Option<String> {
    if parse_history_remote(&host.remote()).is_some_and(|current| current.eq_ignore_ascii_case(remote)) {
        return None;
    }
    let readable = host.github().map_or(Some(false), |session| session.anyone_can_read(remote));
    let looked = host.look_at_remote(remote);
    let public = match readable {
        Some(true) => Some(IS_PUBLIC.to_owned()),
        None if looked.is_ok() => Some(MAY_BE_PUBLIC.to_owned()),
        _ => None,
    };
    let filled = match looked {
        Ok(refs) => refs.any.then(|| HAS_COMMITS.to_owned()),
        Err(error) => Some(format!("{} {ASK_ANYWAY}", remote_problem(&error))),
    };
    let questions: Vec<String> = public.into_iter().chain(filled).collect();
    (!questions.is_empty()).then(|| questions.join(" "))
}

pub(super) fn set_remote(args: &Map<String, Value>, host: &dyn ControlHost) -> Reply {
    let Some(url) = args.get("url").and_then(Value::as_str) else { return Reply::fail(GIVE_URL) };
    let Some(remote) = parse_history_remote(url) else { return Reply::fail(BAD_REMOTE) };
    let confirmed = match flag(args, "confirmed", false, CONFIRMED_NOT_FLAG) {
        Ok(confirmed) => confirmed,
        Err(reply) => return reply,
    };
    if let Err(error) = host.can_change() {
        return Reply::fail(error);
    }
    if !confirmed
        && !remote.is_empty()
        && let Some(error) = question_about(&remote, host)
    {
        return Reply::Failed { error, candidates: None, pending: true };
    }
    match host.set_remote(&remote) {
        Ok(()) => Reply::Done(json!({ "remote": remote })),
        Err(error) => Reply::fail(error),
    }
}

fn iso(at: i64) -> Option<String> {
    jiff::Timestamp::from_millisecond(at).ok().map(|t| t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
}

struct Errors<'a> {
    save: Option<&'a str>,
    push: Option<&'a str>,
    linked: Option<&'a str>,
}

impl<'a> Errors<'a> {
    fn of(last: Option<&'a str>) -> Self {
        let only = |kind: fn(&str) -> bool| last.filter(|e| kind(e));
        Self { save: only(|e| !is_sync_error(e) && !is_linked_notice(e)), push: only(is_sync_error), linked: only(is_linked_notice) }
    }
}

fn wording(raw: &str) -> String {
    git_error_text(raw).map_or(NEVER_SAVED, |e| e.text).to_owned()
}

fn account_problem(account: &Account) -> Option<(&'static str, String)> {
    let part = match account {
        Account { token_accepted: Some(true), .. } => return None,
        Account { signed_in: false, token_accepted: None, .. } => "signedIn",
        _ => "tokenAccepted",
    };
    Some((part, account.error.clone().unwrap_or_else(|| account_sentence(None))))
}

fn first_problem(account: &Account, now: &HistoryNow, looked: Option<&Result<RemoteRefs, String>>, pushed: bool, errors: &Errors<'_>) -> Option<(&'static str, String)> {
    if !now.enabled {
        return Some(("historyOn", HISTORY_OFF.to_owned()));
    }
    if now.state.available == Some(false) {
        return Some(("savesVersions", NO_GIT.to_owned()));
    }
    if let Some(raw) = errors.save {
        return Some(("savesVersions", wording(raw)));
    }
    let own_credentials_work = account.token_accepted.is_none() && !account.signed_in && pushed && errors.push.is_none();
    let needs_account = looked.is_none() || is_github_https(&now.remote);
    if needs_account
        && !own_credentials_work
        && let Some(problem) = account_problem(account)
    {
        return Some(problem);
    }
    match looked {
        None => Some(("remoteSet", NO_REMOTE.to_owned())),
        Some(Err(raw)) => Some(("remoteReachable", remote_problem(raw).to_owned())),
        Some(Ok(refs)) => errors
            .push
            .map(wording)
            .or_else(|| refs.main.is_none().then(|| NOTHING_PUSHED.to_owned()))
            .map(|message| ("lastPush", message))
            .or_else(|| errors.linked.map(|raw| ("linkedFilesSaved", wording(raw)))),
    }
}

fn check(host: &dyn ControlHost) -> Result<HistoryCheck, String> {
    let account = with_github(host, |session| Account::from(session.check_token()))?;
    let now = host.history()?;
    let remote = now.remote.trim();
    let looked = (!remote.is_empty()).then(|| host.look_at_remote(remote));
    let same_remote = now.state.remote == remote;
    let errors = Errors::of(now.state.last_error.as_deref().filter(|e| same_remote || !is_sync_error(e)));
    let pushed_at = now.state.last_push_at.filter(|_| same_remote);
    let changes_waiting = match &looked {
        None => None,
        Some(_) if now.state.pending => Some(true),
        Some(Ok(refs)) => Some(refs.main != now.head),
        Some(Err(_)) => None,
    };
    let (problem, message) = first_problem(&account, &now, looked.as_ref(), pushed_at.is_some(), &errors).map_or((None, None), |(part, message)| (Some(part), Some(message)));
    Ok(HistoryCheck {
        history_on: now.enabled,
        saves_versions: now.enabled && now.state.available != Some(false) && errors.save.is_none(),
        signed_in: account.signed_in,
        login: account.login,
        token_accepted: account.token_accepted,
        remote_set: looked.is_some(),
        remote_reachable: looked.as_ref().map(Result::is_ok),
        last_push: LastPush { at: pushed_at.and_then(iso), ok: if errors.push.is_some() { Some(false) } else { pushed_at.map(|_| true) }, error: errors.push.map(wording) },
        linked_files_saved: if errors.linked.is_some() { Some(false) } else { (errors.save.is_none() && errors.push.is_none()).then_some(true) },
        changes_waiting,
        syncing: now.syncing,
        problem,
        message,
    })
}

pub(super) fn check_history(_: &Map<String, Value>, host: &dyn ControlHost) -> Reply {
    match check(host).map(serde_json::to_value) {
        Ok(Ok(answer)) => Reply::Done(answer),
        Ok(Err(error)) => Reply::fail(error.to_string()),
        Err(error) => Reply::fail(error),
    }
}

pub(super) fn sync_history(args: &Map<String, Value>, host: &dyn ControlHost) -> Reply {
    match host.sync() {
        Ok(()) => check_history(args, host),
        Err(error) => Reply::fail(error),
    }
}
