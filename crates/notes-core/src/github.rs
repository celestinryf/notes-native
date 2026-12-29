mod client;
mod http;
mod session;
mod token;

pub use client::{DEFAULT_CLIENT_ID, DENIED, DeviceCode, EXPIRED, GitHub, GitHubOptions, ListedRepo, REJECTED, Refusal, Repo, RepoList, UNREACHABLE, git_auth_env};
pub use http::{Http, HttpRequest, HttpResponse, UreqHttp};
pub use session::{CodeShown, DryMode, GitHubSession, SIGN_IN_FIRST, TokenCheck, dry_mode};
pub use token::{CANNOT_KEEP, KeptToken, SecretError, Secrets, SignIn, SystemSecrets, TokenStore, sign_in_from_text, sign_in_text, system_token_store};

use crate::js;
use crate::js::js_regex;

pub const GITHUB_CANCELLED: &str = "The sign-in was cancelled.";

const LINKED_NOTICE: &str = "Files outside the notes folder were not saved to history";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GithubStatus {
    pub signed_in: bool,
    pub login: Option<String>,
    pub can_keep: bool,
    pub rejected_login: Option<String>,
}

pub fn valid_repo_name(name: &str) -> bool {
    js_regex!(r"^[A-Za-z0-9._-]{1,100}$").is_match(name) && name != "." && name != ".." && !js_regex!(r"\.git$", "i").is_match(name)
}

pub fn repo_name_problem(name: &str) -> &'static str {
    if name.is_empty() {
        "Give the repository a name."
    } else if valid_repo_name(name) {
        ""
    } else {
        "A repository name uses letters, digits, dots, dashes and underscores, and does not end in .git."
    }
}

pub fn is_github_https(url: &str) -> bool {
    js_regex!(r"^https://github\.com/", "i").is_match(js::trim(url))
}

pub fn github_button_label(status: Option<&GithubStatus>, remote: &str) -> &'static str {
    match (status.is_some_and(|s| s.signed_in), remote.is_empty()) {
        (false, false) => "Sign in with GitHub…",
        (false, true) => "Sync with GitHub…",
        (true, false) => "Change repository…",
        (true, true) => "Choose a repository…",
    }
}

pub fn account_sentence(status: Option<&GithubStatus>) -> String {
    match status {
        Some(s) if s.signed_in => format!("Signed in to GitHub as {}.", s.login.as_deref().unwrap_or_default()),
        Some(GithubStatus { rejected_login: Some(login), .. }) if !login.is_empty() => format!("Sign in again as {login} to keep syncing."),
        _ => "Not signed in to GitHub. Sign in so Notes can sync with your account and choose the repository.".to_owned(),
    }
}

const AUTH_FAILED: &str = r"Authentication failed|could not read Username|Invalid username or (password|token)|returned error: 401|Permission denied \(publickey\)";

fn auth_failed() -> &'static regex::Regex {
    js_regex!(AUTH_FAILED, "i")
}

pub fn is_auth_failure(raw: &str) -> bool {
    auth_failed().is_match(raw)
}

pub fn is_linked_notice(raw: &str) -> bool {
    raw.starts_with(LINKED_NOTICE)
}

pub fn is_sync_error(raw: &str) -> bool {
    raw.starts_with("push failed") || raw.starts_with("sync failed")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitError {
    pub text: &'static str,
    pub details: String,
}

fn known_git_error(raw: &str) -> Option<&'static str> {
    let rules: [(&regex::Regex, &'static str); 7] = [
        (
            js_regex!(r"GH001|exceeds GitHub's file size limit", "i"),
            "A file is over GitHub's 100 MB limit, so GitHub refused the backup. Make the file smaller or move it out of the notes folder.",
        ),
        (auth_failed(), "GitHub did not accept the sign-in, so Notes could not sync."),
        (
            js_regex!(r"Permission to \S+ denied|returned error: 403", "i"),
            "GitHub did not let this account write to the repository. Choose a repository the account owns, or sign in with the account that owns this one.",
        ),
        (
            js_regex!(r"Could not resolve host|Failed to connect|timed out|Connection (reset|refused)|unable to access", "i"),
            "Notes could not reach GitHub. Check the connection; Notes tries again in a few minutes.",
        ),
        (
            js_regex!(r"\[rejected\]|fetch first|non-fast-forward", "i"),
            "GitHub has versions from another computer that Notes has not brought in yet. Notes tries again with the next sync.",
        ),
        (js_regex!(r"too old to merge", "i"), "Syncing needs git 2.41 or newer. Run pnpm rebuild dugite in the Notes folder, or update the git on this PC, then restart Notes."),
        (js_regex!(r"^Files outside the notes folder were not saved to history"), "Some files outside the notes folder were not saved to history."),
    ];
    rules.iter().find(|(re, _)| re.is_match(raw)).map(|(_, text)| *text)
}

pub const NO_REPOSITORY: &str = "No repository answered at that address, or this account cannot see it.";
pub const REPOSITORY_UNREACHABLE: &str = "Notes could not reach the repository.";

pub fn remote_problem(raw: &str) -> &'static str {
    if js_regex!(r"repository .*not found|does not appear to be a git repository|does not exist", "i").is_match(raw) {
        return NO_REPOSITORY;
    }
    known_git_error(raw).unwrap_or(REPOSITORY_UNREACHABLE)
}

pub fn git_error_text(raw: &str) -> Option<GitError> {
    if raw.is_empty() {
        return None;
    }
    let text = known_git_error(raw).unwrap_or(if is_sync_error(raw) { "The sync failed." } else { "History could not save a version." });
    Some(GitError { text, details: raw.to_owned() })
}
