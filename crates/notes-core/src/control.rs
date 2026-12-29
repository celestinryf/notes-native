use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

mod backup;

pub use backup::{
    ASK_ANYWAY, CONFIRMED_NOT_FLAG, GIVE_NAME, HAS_COMMITS, HISTORY_OFF, HistoryCheck, HistoryNow, IS_PUBLIC, LastPush, MAY_BE_PUBLIC, NEVER_SAVED, NO_GIT, NO_REMOTE,
    NOTHING_PUSHED, News, PRIVATE_NOT_FLAG, already_signed_in,
};

use serde::Serialize;
use serde_json::{Map, Number, Value, json};
use uuid::Uuid;

use crate::git::RemoteRefs;
use crate::github::{GitHubSession, valid_repo_name};
use crate::js;
use crate::model::Note;

pub const CONTROL_FILE: &str = "control.native.json";
pub const NO_CONTROL_VAR: &str = "NOTES_APP_NO_CONTROL";
pub const DATA_DIR_VAR: &str = "NOTES_APP_DATA_DIR";
pub const MAX_LINE_BYTES: usize = 64 * 1024;
pub const REQUEST_TIMEOUT: Duration = Duration::from_millis(5000);
pub const COMMAND_TIMEOUT: Duration = Duration::from_millis(50000);
pub const REPLY_LINGER: Duration = Duration::from_millis(1000);
pub const MAX_OPEN: usize = 64;
pub const DEFAULT_FIND_LIMIT: i64 = 50;
pub const MAX_FIND_LIMIT: i64 = 200;
pub const MAX_CANDIDATES: usize = 10;
pub const UNTITLED: &str = "Untitled";

pub const NOT_JSON: &str = "The request is not JSON.";
pub const NOT_OBJECT: &str = "The request must be a JSON object.";
pub const WRONG_TOKEN: &str = "The token is wrong.";
pub const ARGS_NOT_OBJECT: &str = "args must be a JSON object.";
pub const PENDING: &str = "The command is taking too long and may still finish inside Notes; check status before trying again.";
pub const QUERY_NOT_TEXT: &str = "query must be text.";
pub const LIMIT_NOT_WHOLE: &str = "limit must be a whole number.";
pub const TRASHED_NOT_FLAG: &str = "includeTrashed must be true or false.";
pub const GIVE_ON: &str = "Give on: true or on: false.";
pub const GIVE_ONE: &str = "Give exactly one of id, path or title.";
pub const NO_MATCH: &str = "No note matches.";
pub const GIVE_URL: &str = "Give url: an https://github.com/<owner>/<repo> address, or an empty string to clear it.";
pub const BAD_REMOTE: &str = "The history remote must be https://github.com/<owner>/<repo>, or an empty string to clear it.";
pub const UPDATE_FAILED: &str = "Notes could not update.";
pub const RESTART_FAILED: &str = "Notes could not restart.";
pub const COMMAND_CRASHED: &str = "The command failed inside Notes.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteRow {
    pub id: String,
    pub title: String,
    pub path: Option<String>,
    pub kind: Option<String>,
    pub trashed: bool,
    pub keep_out_of_history: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Candidate {
    pub id: String,
    pub title: String,
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Done(Value),
    Failed { error: String, candidates: Option<Vec<Candidate>>, pending: bool },
}

impl Reply {
    pub fn fail(error: impl Into<String>) -> Self {
        Self::Failed { error: error.into(), candidates: None, pending: false }
    }

    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Done(_))
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Done(_) => None,
            Self::Failed { error, .. } => Some(error),
        }
    }

    pub fn result(&self) -> Option<&Value> {
        match self {
            Self::Done(result) => Some(result),
            Self::Failed { .. } => None,
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            Self::Done(result) => json!({ "ok": true, "result": result }),
            Self::Failed { error, candidates, pending } => {
                let mut out = Map::new();
                out.insert("ok".to_owned(), Value::Bool(false));
                out.insert("error".to_owned(), Value::String(error.clone()));
                if let Some(candidates) = candidates {
                    out.insert("candidates".to_owned(), serde_json::to_value(candidates).unwrap_or(Value::Null));
                }
                if *pending {
                    out.insert("pending".to_owned(), Value::Bool(true));
                }
                Value::Object(out)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub ok: bool,
    pub error: Option<String>,
    pub restarting: bool,
}

pub trait ControlHost: Send + Sync {
    fn status(&self) -> Result<Value, String>;
    fn notes(&self) -> Result<Vec<NoteRow>, String>;
    fn set_keep_out(&self, id: &str, on: bool) -> Result<(), String>;
    fn remote(&self) -> String;
    fn set_remote(&self, url: &str) -> Result<(), String>;
    fn update(&self) -> Outcome;
    fn restart(&self) -> Outcome;
    fn github(&self) -> Result<Arc<GitHubSession>, String>;
    fn start_sign_in(&self) -> Result<(), String>;
    fn look_at_remote(&self, url: &str) -> Result<RemoteRefs, String>;
    fn history(&self) -> Result<HistoryNow, String>;
    fn sync(&self) -> Result<(), String>;
    fn can_change(&self) -> Result<(), String>;
    fn tell(&self, news: News);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgKind {
    Boolean,
    Integer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Needs {
    Nothing,
    Edits,
    Backup,
}

type Run = fn(&Map<String, Value>, &dyn ControlHost) -> Reply;

pub struct CommandSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub args: &'static str,
    pub kinds: &'static [(&'static str, ArgKind)],
    pub needs: Needs,
    run: Run,
}

pub fn note_row_of(note: &Note) -> NoteRow {
    let title = js::trim(&note.title);
    NoteRow {
        id: note.id.clone(),
        title: if title.is_empty() { UNTITLED.to_owned() } else { title.to_owned() },
        path: note.file_path.clone(),
        kind: note.file_kind.clone(),
        trashed: note.trashed_at.is_some(),
        keep_out_of_history: note.keep_out_of_history,
    }
}

fn whole_number(text: &str) -> Option<Value> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match text.parse::<i64>() {
        Ok(n) => Some(Value::Number(n.into())),
        Err(_) => text.parse::<f64>().ok().and_then(Number::from_f64).map(Value::Number),
    }
}

pub fn coerce_args(kinds: &[(&str, ArgKind)], args: &Map<String, Value>) -> Map<String, Value> {
    let mut coerced = args.clone();
    for (name, kind) in kinds {
        let Some(Value::String(text)) = coerced.get(*name) else { continue };
        let value = match kind {
            ArgKind::Boolean if text == "true" || text == "false" => Some(Value::Bool(text == "true")),
            ArgKind::Integer => whole_number(text),
            ArgKind::Boolean => None,
        };
        if let Some(value) = value {
            coerced.insert((*name).to_owned(), value);
        }
    }
    coerced
}

fn is_integer(value: &Value) -> bool {
    match value {
        Value::Number(n) => n.is_i64() || n.is_u64() || n.as_f64().is_some_and(|f| f.is_finite() && f.fract() == 0.0),
        _ => false,
    }
}

fn integer(value: &Value) -> i64 {
    match value {
        Value::Number(n) => n.as_i64().unwrap_or_else(|| if n.as_f64().is_some_and(|f| f < 0.0) { i64::MIN } else { i64::MAX }),
        _ => 0,
    }
}

fn github_owner(owner: &str) -> bool {
    let mut chars = owner.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric()) && owner.len() <= 39 && chars.all(|c| c.is_ascii_alphanumeric() || c == '-')
}

pub fn parse_history_remote(input: &str) -> Option<String> {
    let text = js::trim(input);
    if text.is_empty() {
        return Some(String::new());
    }
    let pattern = js::compile(r"^https:\/\/github\.com\/([^/?#@:\s]+)\/([^/?#@:\s]+?)(?:\.git)?\/?$", "");
    let found = pattern.captures(text)?;
    let (owner, repo) = (found.get(1)?.as_str(), found.get(2)?.as_str());
    if !github_owner(owner) || !valid_repo_name(repo) {
        return None;
    }
    Some(format!("https://github.com/{owner}/{repo}.git"))
}

fn comparable_path(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

fn candidate_of(row: &NoteRow) -> Candidate {
    Candidate { id: row.id.clone(), title: row.title.clone(), path: row.path.clone() }
}

fn find_notes(args: &Map<String, Value>, host: &dyn ControlHost) -> Reply {
    if args.get("query").is_some_and(|q| !q.is_string()) {
        return Reply::fail(QUERY_NOT_TEXT);
    }
    if args.get("limit").is_some_and(|l| !is_integer(l)) {
        return Reply::fail(LIMIT_NOT_WHOLE);
    }
    if args.get("includeTrashed").is_some_and(|t| !t.is_boolean()) {
        return Reply::fail(TRASHED_NOT_FLAG);
    }
    let query = args.get("query").and_then(Value::as_str).map(|q| js::trim(q).to_lowercase()).unwrap_or_default();
    let limit = args.get("limit").map_or(DEFAULT_FIND_LIMIT, |l| integer(l).clamp(1, MAX_FIND_LIMIT));
    let include_trashed = args.get("includeTrashed") == Some(&Value::Bool(true));
    let wanted = comparable_path(&query);
    let rows = match host.notes() {
        Ok(rows) => rows,
        Err(error) => return Reply::fail(error),
    };
    let matches: Vec<NoteRow> = rows
        .into_iter()
        .filter(|n| {
            (include_trashed || !n.trashed)
                && (query.is_empty() || n.title.to_lowercase().contains(&query) || n.path.as_deref().is_some_and(|p| comparable_path(p).contains(&wanted)))
        })
        .collect();
    let total = matches.len();
    let shown: Vec<NoteRow> = matches.into_iter().take(usize::try_from(limit).unwrap_or(0)).collect();
    Reply::Done(json!({ "total": total, "notes": shown }))
}

fn resolve_one(args: &Map<String, Value>, host: &dyn ControlHost) -> Result<NoteRow, Reply> {
    let text = |name: &str| args.get(name).and_then(Value::as_str).unwrap_or("").to_owned();
    let (id, path, title) = (text("id"), text("path"), text("title"));
    if [&id, &path, &title].iter().filter(|v| !v.is_empty()).count() != 1 {
        return Err(Reply::fail(GIVE_ONE));
    }
    let rows = host.notes().map_err(Reply::fail)?;
    let matches: Vec<NoteRow> = if !id.is_empty() {
        rows.into_iter().filter(|n| n.id == id).collect()
    } else if !path.is_empty() {
        let wanted = comparable_path(&path);
        rows.into_iter().filter(|n| n.path.as_deref().is_some_and(|p| comparable_path(p) == wanted)).collect()
    } else {
        let wanted = title.to_lowercase();
        rows.into_iter().filter(|n| !n.trashed && n.title.to_lowercase() == wanted).collect()
    };
    match matches.len() {
        0 => Err(Reply::fail(NO_MATCH)),
        1 => matches.into_iter().next().ok_or_else(|| Reply::fail(NO_MATCH)),
        count => Err(Reply::Failed {
            error: format!("{count} notes match; use an id."),
            candidates: Some(matches.iter().take(MAX_CANDIDATES).map(candidate_of).collect()),
            pending: false,
        }),
    }
}

fn list_commands(_: &Map<String, Value>, _: &dyn ControlHost) -> Reply {
    Reply::Done(Value::Array(COMMANDS.iter().map(|c| json!({ "name": c.name, "description": c.description, "args": c.args })).collect()))
}

fn keep_out(args: &Map<String, Value>, host: &dyn ControlHost) -> Reply {
    let Some(on) = args.get("on").and_then(Value::as_bool) else { return Reply::fail(GIVE_ON) };
    let note = match resolve_one(args, host) {
        Ok(note) => note,
        Err(reply) => return reply,
    };
    match host.set_keep_out(&note.id, on) {
        Ok(()) => Reply::Done(json!({ "id": note.id, "title": note.title, "keepOutOfHistory": on })),
        Err(error) => Reply::fail(error),
    }
}

fn update(_: &Map<String, Value>, host: &dyn ControlHost) -> Reply {
    let outcome = host.update();
    if outcome.ok {
        Reply::Done(json!({ "restarting": outcome.restarting }))
    } else {
        Reply::fail(outcome.error.filter(|e| !e.is_empty()).unwrap_or_else(|| UPDATE_FAILED.to_owned()))
    }
}

fn restart(_: &Map<String, Value>, host: &dyn ControlHost) -> Reply {
    let outcome = host.restart();
    if outcome.ok { Reply::Done(json!({ "restarting": true })) } else { Reply::fail(outcome.error.filter(|e| !e.is_empty()).unwrap_or_else(|| RESTART_FAILED.to_owned())) }
}

pub const COMMANDS: [CommandSpec; 15] = [
    CommandSpec {
        name: "commands",
        description: "List every command with what it does and the arguments it takes.",
        args: "{}",
        kinds: &[],
        needs: Needs::Nothing,
        run: list_commands,
    },
    CommandSpec {
        name: "ping",
        description: "Check that Notes is listening.",
        args: "{}",
        kinds: &[],
        needs: Needs::Nothing,
        run: |_, _| Reply::Done(Value::String("pong".to_owned())),
    },
    CommandSpec {
        name: "status",
        description: "Version, number of notes, and the history settings.",
        args: "{}",
        kinds: &[],
        needs: Needs::Nothing,
        run: |_, host| host.status().map_or_else(Reply::fail, Reply::Done),
    },
    CommandSpec {
        name: "notes.find",
        description: "Find notes by title or file path. Returns ids, titles and paths, never note text.",
        args: "{ query?: string, limit?: number (1-200, default 50), includeTrashed?: boolean }",
        kinds: &[("limit", ArgKind::Integer), ("includeTrashed", ArgKind::Boolean)],
        needs: Needs::Nothing,
        run: find_notes,
    },
    CommandSpec {
        name: "history.keepOut",
        description: "Keep one note out of the version history (on: true) or put it back in (on: false). Past versions are not rewritten.",
        args: "{ on: boolean, id?: string, path?: string, title?: string } (exactly one of id, path, title)",
        kinds: &[("on", ArgKind::Boolean)],
        needs: Needs::Edits,
        run: keep_out,
    },
    CommandSpec {
        name: "app.update",
        description: "Update Notes to the newest version when it is behind (the same update as in Settings). restarting is true when Notes has begun quitting to install it; false means the update was started another way, for example a download page was opened. Answers before Notes quits; says why when there is nothing to update.",
        args: "{}",
        kinds: &[],
        needs: Needs::Edits,
        run: update,
    },
    CommandSpec {
        name: "app.restart",
        description: "Quit Notes the normal way, saving everything first, and start it again with the code on disk. Answers before Notes quits.",
        args: "{}",
        kinds: &[],
        needs: Needs::Edits,
        run: restart,
    },
    CommandSpec {
        name: "history.remote.get",
        description: "The git remote the version history is pushed to.",
        args: "{}",
        kinds: &[],
        needs: Needs::Nothing,
        run: |_, host| Reply::Done(json!({ "remote": host.remote() })),
    },
    CommandSpec {
        name: "history.remote.set",
        description: "Set the git remote the version history is pushed to. Only https://github.com/<owner>/<repo> is accepted; an empty string clears it. Notes shows a notice in the window. Ask the person first which repository to use: an existing one or a new one. When the repository is public, already has commits, or Notes cannot tell, the answer has pending: true and nothing changes; ask the person whether to use it, and send confirmed: true only after they say yes.",
        args: "{ url: string, confirmed?: boolean }",
        kinds: &[("confirmed", ArgKind::Boolean)],
        needs: Needs::Backup,
        run: backup::set_remote,
    },
    CommandSpec {
        name: "github.status",
        description: "Whether Notes is signed in to GitHub, as which account, and whether GitHub still accepts the sign-in (tokenAccepted is null when signed out or when GitHub could not be asked; error says why). waitingForPerson is true while a sign-in code waits for the person on github.com. Nothing to ask the person first.",
        args: "{}",
        kinds: &[],
        needs: Needs::Nothing,
        run: backup::github_status,
    },
    CommandSpec {
        name: "github.signIn.start",
        description: "Open the Sync with GitHub window in Notes with a sign-in code showing. Ask the person first whether they want to sign in to GitHub. They type the code on github.com themselves; never ask them for the code, and it is not in the answer. Then run github.status every few seconds until signedIn is true, and stop when waitingForPerson turns false without it: they closed the window, said no, or the code ran out.",
        args: "{}",
        kinds: &[],
        needs: Needs::Edits,
        run: backup::start_sign_in,
    },
    CommandSpec {
        name: "github.repos.list",
        description: "The repositories the signed-in account owns, newest push first: name, url, private, empty and madeByNotes. empty is GitHub's own size and can lag a little; history.remote.set checks for certain. more is true when the list was cut at 500. Nothing to ask the person first; let them pick from the list.",
        args: "{}",
        kinds: &[],
        needs: Needs::Nothing,
        run: backup::list_repos,
    },
    CommandSpec {
        name: "github.repos.create",
        description: "Make a new, empty repository on the signed-in account. Ask the person first whether they want a new repository or an existing one, and confirm the name. It is private unless private is false; pass false only when the person asked for a public repository, because anyone could then read the notes. It does not start the backup: history.remote.set does. Notes shows a notice in the window.",
        args: "{ name: string, private?: boolean (default true) }",
        kinds: &[("private", ArgKind::Boolean)],
        needs: Needs::Backup,
        run: backup::create_repo,
    },
    CommandSpec {
        name: "history.check",
        description: "Whether the backup works, one field per part: historyOn, savesVersions, signedIn, login, tokenAccepted, remoteSet, remoteReachable, lastPush (at is the last push that worked, ok and error are the latest try; empty when nothing was pushed since Notes started), linkedFilesSaved (text files outside the notes folder; null while another error hides it), changesWaiting (true until this computer and the repository hold the same versions) and syncing (a sync or save is running, so ask again when it ends). problem names the first part that fails and message says it in words; both are null when all is well. Nothing to ask the person first.",
        args: "{}",
        kinds: &[],
        needs: Needs::Nothing,
        run: backup::check_history,
    },
    CommandSpec {
        name: "history.sync",
        description: "Save a version, bring in changes from the repository and push, then answer the same as history.check. Ask the person first when they have not yet agreed to back up to this repository.",
        args: "{}",
        kinds: &[],
        needs: Needs::Edits,
        run: backup::sync_history,
    },
];

pub fn command_names() -> Vec<&'static str> {
    COMMANDS.iter().map(|c| c.name).collect()
}

pub fn same_token(given: &Value, expected: &str) -> bool {
    let Value::String(given) = given else { return false };
    let (a, b) = (given.as_bytes(), expected.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0_u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn handle_line(line: &str, token: &str, host: &dyn ControlHost) -> Reply {
    let Ok(request) = serde_json::from_str::<Value>(line) else { return Reply::fail(NOT_JSON) };
    let Value::Object(request) = request else { return Reply::fail(NOT_OBJECT) };
    if !same_token(request.get("token").unwrap_or(&Value::Null), token) {
        return Reply::fail(WRONG_TOKEN);
    }
    let name = request.get("command").and_then(Value::as_str).unwrap_or("");
    let Some(spec) = COMMANDS.iter().find(|c| c.name == name) else {
        return Reply::fail(format!("Unknown command \"{name}\". Commands: {}.", command_names().join(", ")));
    };
    let args = match request.get("args") {
        None => Map::new(),
        Some(Value::Object(args)) => args.clone(),
        Some(_) => return Reply::fail(ARGS_NOT_OBJECT),
    };
    (spec.run)(&coerce_args(spec.kinds, &args), host)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub request: Duration,
    pub command: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self { request: REQUEST_TIMEOUT, command: COMMAND_TIMEOUT }
    }
}

pub struct StartOptions {
    pub data_dir: PathBuf,
    pub host: Arc<dyn ControlHost>,
    pub token: Option<String>,
    pub version: String,
    pub limits: Limits,
}

#[derive(Default)]
struct Open {
    next: AtomicU64,
    streams: Mutex<Vec<(u64, TcpStream)>>,
}

impl Open {
    fn add(&self, stream: &TcpStream) -> Option<u64> {
        let mut streams = self.streams.lock().unwrap_or_else(PoisonError::into_inner);
        if streams.len() >= MAX_OPEN {
            return None;
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        streams.push((id, stream.try_clone().ok()?));
        Some(id)
    }

    fn remove(&self, id: u64) {
        self.streams.lock().unwrap_or_else(PoisonError::into_inner).retain(|(have, _)| *have != id);
    }

    fn shut_all(&self) {
        for (_, stream) in self.streams.lock().unwrap_or_else(PoisonError::into_inner).drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

pub struct ControlServer {
    port: u16,
    token: String,
    file: PathBuf,
    stop: Arc<AtomicBool>,
    accept: Mutex<Option<thread::JoinHandle<()>>>,
    open: Arc<Open>,
}

impl ControlServer {
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    pub fn retire(&self) {
        if owns_control_file(&self.file, &self.token) {
            let _ = fs::remove_file(&self.file);
        }
        self.stop.store(true, Ordering::SeqCst);
        if let Some(accept) = self.accept.lock().unwrap_or_else(PoisonError::into_inner).take() {
            let _ = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, self.port)), Duration::from_secs(1));
            let _ = accept.join();
        }
    }

    pub fn close(&self) {
        self.retire();
        self.open.shut_all();
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        self.close();
    }
}

pub fn new_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

fn owns_control_file(file: &Path, token: &str) -> bool {
    let Ok(text) = fs::read_to_string(file) else { return false };
    matches!(serde_json::from_str::<Value>(&text), Ok(Value::Object(current)) if current.get("token").and_then(Value::as_str) == Some(token))
}

fn private_file(path: &Path) -> io::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn publish_endpoint(file: &Path, port: u16, token: &str, version: &str) -> io::Result<()> {
    let pid = std::process::id();
    let pending = file.with_file_name(format!("{CONTROL_FILE}.{pid}.tmp"));
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    match fs::remove_file(&pending) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let mut out = private_file(&pending)?;
    out.write_all(json!({ "port": port, "token": token, "pid": pid, "version": version }).to_string().as_bytes())?;
    out.sync_all()?;
    drop(out);
    fs::rename(&pending, file)
}

fn read_request(stream: &mut TcpStream, limits: Limits) -> Option<String> {
    let deadline = Instant::now() + limits.request;
    let mut received: Vec<u8> = Vec::new();
    let mut chunk = [0_u8; 8 * 1024];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            return None;
        }
        let n = match stream.read(&mut chunk) {
            Ok(0) => return None,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        received.extend_from_slice(&chunk[..n]);
        let end = received.iter().position(|b| *b == b'\n');
        let line = &received[..end.unwrap_or(received.len())];
        if line.len() > MAX_LINE_BYTES {
            return None;
        }
        if end.is_some() {
            return Some(String::from_utf8_lossy(line).into_owned());
        }
    }
}

fn answer_within(line: String, token: Arc<str>, host: Arc<dyn ControlHost>, limit: Duration) -> Reply {
    let (send, receive) = mpsc::channel();
    let started = thread::Builder::new().spawn(move || {
        let _ = send.send(handle_line(&line, &token, host.as_ref()));
    });
    if started.is_err() {
        return Reply::fail(COMMAND_CRASHED);
    }
    match receive.recv_timeout(limit) {
        Ok(reply) => reply,
        Err(mpsc::RecvTimeoutError::Timeout) => Reply::Failed { error: PENDING.to_owned(), candidates: None, pending: true },
        Err(mpsc::RecvTimeoutError::Disconnected) => Reply::fail(COMMAND_CRASHED),
    }
}

fn linger(stream: &mut TcpStream) {
    let started = Instant::now();
    let mut chunk = [0_u8; 1024];
    loop {
        let left = REPLY_LINGER.saturating_sub(started.elapsed());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            return;
        }
        match stream.read(&mut chunk) {
            Ok(0) => return,
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

fn serve_connection(mut stream: TcpStream, token: Arc<str>, host: Arc<dyn ControlHost>, limits: Limits) {
    let Some(line) = read_request(&mut stream, limits) else {
        let _ = stream.shutdown(Shutdown::Both);
        return;
    };
    let reply = answer_within(line, token, host, limits.command);
    let mut text = reply.to_value().to_string();
    text.push('\n');
    if stream.write_all(text.as_bytes()).is_err() {
        let _ = stream.shutdown(Shutdown::Both);
        return;
    }
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
    linger(&mut stream);
}

pub fn start_control(options: StartOptions) -> io::Result<ControlServer> {
    let token = options.token.filter(|t| !t.is_empty()).unwrap_or_else(new_token);
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let file = options.data_dir.join(CONTROL_FILE);
    publish_endpoint(&file, port, &token, &options.version)?;
    let stop = Arc::new(AtomicBool::new(false));
    let open = Arc::new(Open::default());
    let shared: Arc<str> = Arc::from(token.as_str());
    let (stopping, tracked, host, limits) = (Arc::clone(&stop), Arc::clone(&open), options.host, options.limits);
    let accepting = thread::Builder::new().spawn(move || {
        for stream in listener.incoming() {
            if stopping.load(Ordering::SeqCst) {
                return;
            }
            let Ok(stream) = stream else { continue };
            let Some(id) = tracked.add(&stream) else { continue };
            let (token, host, done) = (Arc::clone(&shared), Arc::clone(&host), Arc::clone(&tracked));
            let served = thread::Builder::new().spawn(move || {
                serve_connection(stream, token, host, limits);
                done.remove(id);
            });
            if served.is_err() {
                tracked.remove(id);
            }
        }
    });
    let accept = match accepting {
        Ok(accept) => accept,
        Err(err) => {
            if owns_control_file(&file, &token) {
                let _ = fs::remove_file(&file);
            }
            return Err(err);
        }
    };
    Ok(ControlServer { port, token, file, stop, accept: Mutex::new(Some(accept)), open })
}
