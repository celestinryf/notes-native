use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::agent::{self, NotesCtl};
use crate::claude_bin::{self, Launch, Spec, check_subscription_auth, launch_spec, resolve_claude, resolve_node, subscription_env};
use crate::process::hide_console;
use crate::store::Store;

pub const CLAUDE_BIN_VAR: &str = "NOTES_APP_CLAUDE_BIN";
pub const AUTH_TIMEOUT: Duration = Duration::from_secs(20);
pub const AUTH_REMEMBERED: Duration = Duration::from_secs(60);
pub const AUTH_POLL: Duration = Duration::from_millis(20);
pub const DRAIN: Duration = Duration::from_millis(500);

pub const IN_PROGRESS: &str = "A run is already in progress.";
pub const EMPTY_PROMPT: &str = "Type what you want done.";
pub const NOT_FOUND: &str = "Claude Code was not found. Install it (npm i -g @anthropic-ai/claude-code, or the native installer) and make sure \"claude\" is on your PATH.";
pub const NEEDS_NODE: &str = "Claude Code is a Node.js script here, and Node.js was not found. Install Node.js and make sure \"node\" is on your PATH.";
pub const READ_ONLY: &str = "This library is open read-only, so Claude Code cannot run in it.";
pub const NO_FOLDER: &str = "Could not find the folder to work in: the notes folder is not set up";
pub const INTRO: &str = "You are working inside the user's notes folder. Each Markdown file is a note. Files ending in .mdlock are encrypted notes: never open or change them. Leave the .trash folder alone.";
pub const READ_TOOLS: &str = "Read,Glob,Grep";
pub const EDIT_TOOLS: &str = "Read,Glob,Grep,Edit,Write,MultiEdit";

const SESSION_VARS: [&str; 3] = ["CLAUDECODE", "CLAUDE_PID", "CLAUDE_EFFORT"];
const SESSION_CODE_VARS: [&str; 7] = ["ENTRYPOINT", "EXECPATH", "SESSION_ID", "SESSION_ATTENDED", "CHILD_SESSION", "MESSAGING_SOCKET", "MESSAGING_TOKEN"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeKind {
    Home,
    Vault,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub cwd: PathBuf,
    pub kind: ScopeKind,
    pub focus: Option<String>,
    pub vault_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotEvent {
    Start { cwd: PathBuf, focus: Option<String>, plan: Option<String> },
    Out(String),
    Err(String),
    End { code: Option<i32>, error: Option<String> },
}

pub fn claude_override() -> Option<PathBuf> {
    std::env::var_os(CLAUDE_BIN_VAR).filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn find_claude(override_path: Option<&Path>) -> Option<Spec> {
    resolve_claude(override_path, &claude_bin::path_dirs(), claude_bin::home_dir().as_deref())
}

pub fn scope_line(kind: ScopeKind) -> &'static str {
    match kind {
        ScopeKind::Home => "Scope: your notes folder",
        ScopeKind::Vault => "Scope: this note\u{2019}s vault folder",
        ScopeKind::File => "Scope: the folder containing this file",
    }
}

fn relative(base: &Path, file: &Path) -> String {
    file.strip_prefix(base).map_or_else(|_| file.to_string_lossy().into_owned(), |p| p.to_string_lossy().into_owned())
}

pub fn bot_cwd_for(store: &Store, note_id: Option<&str>) -> Result<Target, String> {
    let note = note_id.and_then(|id| store.get(id));
    if let Some(note) = note {
        if let (Some(vault_id), Some(file)) = (note.vault_id.as_deref(), note.file_path.as_deref())
            && let Some(vault) = store.get_vault(vault_id)
        {
            let kind = if vault.home { ScopeKind::Home } else { ScopeKind::Vault };
            return Ok(Target { cwd: PathBuf::from(&vault.path), kind, focus: Some(relative(Path::new(&vault.path), Path::new(file))), vault_id: Some(vault.id.clone()) });
        }
        if let Some(file) = note.file_path.as_deref() {
            let file = Path::new(file);
            let cwd = file.parent().map(Path::to_path_buf).unwrap_or_default();
            return Ok(Target { cwd, kind: ScopeKind::File, focus: file.file_name().map(|n| n.to_string_lossy().into_owned()), vault_id: None });
        }
    }
    let home = store.home_vault().ok_or_else(|| NO_FOLDER.to_owned())?;
    Ok(Target { cwd: PathBuf::from(&home.path), kind: ScopeKind::Home, focus: None, vault_id: Some(home.id.clone()) })
}

fn is_session_var(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    SESSION_VARS.contains(&upper.as_str()) || upper.strip_prefix("CLAUDE_CODE_").is_some_and(|rest| SESSION_CODE_VARS.contains(&rest))
}

pub fn clean_env(env: impl IntoIterator<Item = (String, String)>) -> Vec<(String, String)> {
    subscription_env(env.into_iter().filter(|(k, _)| !is_session_var(k)))
}

pub fn process_env() -> Vec<(String, String)> {
    std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect()
}

pub fn full_prompt(prompt: &str, focus: Option<&str>, drive: Option<&str>) -> String {
    let drive = drive.map(|lines| format!(" {lines}")).unwrap_or_default();
    let focus = focus.map(|f| format!(" The user is currently looking at \"{f}\".")).unwrap_or_default();
    format!("{INTRO}{drive}{focus}\n\nTask: {prompt}")
}

pub fn run_args(prompt: &str, focus: Option<&str>, allow_edits: bool, backs_up: Option<bool>) -> Vec<String> {
    let mut tools = vec![if allow_edits { EDIT_TOOLS } else { READ_TOOLS }.to_owned()];
    let mut refused = Vec::new();
    if let Some(backs_up) = backs_up {
        tools.extend(agent::allowed_commands(allow_edits, backs_up, cfg!(windows)));
        refused = vec!["--disallowedTools".to_owned(), agent::refused_commands(allow_edits, backs_up, cfg!(windows)).join(",")];
    }
    let drive = backs_up.map(|backs_up| agent::drive_lines(allow_edits, backs_up, cfg!(windows)));
    let mut args = vec![
        "-p".to_owned(),
        full_prompt(prompt, focus, drive.as_deref()),
        "--output-format".to_owned(),
        "text".to_owned(),
        "--permission-mode".to_owned(),
        "dontAsk".to_owned(),
        "--allowedTools".to_owned(),
        tools.join(","),
    ];
    args.extend(refused);
    args
}

pub fn plan_name(plan: &str) -> String {
    let mut chars = plan.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

pub fn start_line(plan: Option<&str>) -> String {
    format!("Claude Code, on your Claude {}subscription (no API credits)\n", plan.map(|p| format!("{} ", plan_name(p))).unwrap_or_default())
}

pub fn working_line(cwd: &Path, focus: Option<&str>) -> String {
    format!("Working in {}{}\n", cwd.display(), focus.map(|f| format!("  (looking at {f})")).unwrap_or_default())
}

pub fn end_line(code: Option<i32>) -> String {
    match code {
        Some(0) => "\nDone.\n".to_owned(),
        Some(code) => format!("\nDone (exit code {code}).\n"),
        None => "\nDone (stopped).\n".to_owned(),
    }
}

fn kept_unicode_less(env: &[(String, String)]) -> Vec<(String, OsString)> {
    std::env::vars_os()
        .filter_map(|(k, v)| {
            let key = k.into_string().ok()?;
            let unreadable = v.to_str().is_none();
            let named = env.iter().any(|(have, _)| have.eq_ignore_ascii_case(&key));
            let refused = is_session_var(&key) || claude_bin::API_BILLING_VARS.iter().any(|b| key.eq_ignore_ascii_case(b));
            (unreadable && !named && !refused).then_some((key, v))
        })
        .collect()
}

fn command(launch: &Launch, cwd: Option<&Path>, env: &[(String, String)]) -> Command {
    let mut command = Command::new(&launch.file);
    command.args(&launch.args).env_clear().envs(env.iter().map(|(k, v)| (k, v))).envs(kept_unicode_less(env)).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    hide_console(&mut command);
    command
}

fn read_all(mut pipe: impl Read + Send + 'static) -> Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut out = Vec::new();
        let _ = pipe.read_to_end(&mut out);
        let _ = sender.send(out);
    });
    receiver
}

fn auth_status(launch: &Launch, env: &[(String, String)], timeout: Duration) -> String {
    let Ok(mut child) = command(launch, None, env).spawn() else { return String::new() };
    let stdout = child.stdout.take().map(read_all);
    let stderr = child.stderr.take().map(read_all);
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => break,
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            Ok(None) => thread::sleep(AUTH_POLL),
        }
    }
    drop(stderr.map(|r| r.recv_timeout(DRAIN)));
    stdout.and_then(|r| r.recv_timeout(DRAIN).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

#[derive(Default)]
struct Remembered {
    until: Option<Instant>,
    plan: Option<String>,
}

#[derive(Clone, Default)]
pub struct AuthCheck(Arc<Mutex<Remembered>>);

impl AuthCheck {
    pub fn ensure(&self, spec: &Spec, node: Option<&Path>, env: &[(String, String)]) -> Result<Option<String>, String> {
        {
            let held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if held.until.is_some_and(|until| Instant::now() < until) {
                return Ok(held.plan.clone());
            }
        }
        let launch = launch_spec(spec, &["auth".to_owned(), "status".to_owned()], node).ok_or_else(|| NEEDS_NODE.to_owned())?;
        let plan = check_subscription_auth(&auth_status(&launch, env, AUTH_TIMEOUT))?;
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.until = Instant::now().checked_add(AUTH_REMEMBERED);
        held.plan.clone_from(&plan);
        Ok(plan)
    }
}

#[derive(Default)]
struct Utf8Stream {
    held: Vec<u8>,
}

impl Utf8Stream {
    fn push(&mut self, bytes: &[u8]) -> String {
        self.held.extend_from_slice(bytes);
        let mut text = String::new();
        let mut at = 0;
        while at < self.held.len() {
            match std::str::from_utf8(&self.held[at..]) {
                Ok(valid) => {
                    text.push_str(valid);
                    at = self.held.len();
                }
                Err(err) => {
                    let good = at + err.valid_up_to();
                    text.push_str(&String::from_utf8_lossy(&self.held[at..good]));
                    match err.error_len() {
                        Some(bad) => {
                            text.push(char::REPLACEMENT_CHARACTER);
                            at = good + bad;
                        }
                        None => {
                            at = good;
                            break;
                        }
                    }
                }
            }
        }
        self.held.drain(..at);
        text
    }

    fn finish(&mut self) -> String {
        let text = String::from_utf8_lossy(&self.held).into_owned();
        self.held.clear();
        text
    }
}

pub fn decode_stream(chunks: &[&[u8]]) -> Vec<String> {
    let mut stream = Utf8Stream::default();
    let mut out: Vec<String> = chunks.iter().map(|c| stream.push(c)).collect();
    out.push(stream.finish());
    out.into_iter().filter(|s| !s.is_empty()).collect()
}

fn stream(mut pipe: impl Read + Send + 'static, events: Sender<BotEvent>, wrap: fn(String) -> BotEvent, closed: Sender<()>) {
    thread::spawn(move || {
        let mut decoder = Utf8Stream::default();
        let mut chunk = [0_u8; 8 * 1024];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let text = decoder.push(&chunk[..n]);
                    if !text.is_empty() {
                        let _ = events.send(wrap(text));
                    }
                }
            }
        }
        let rest = decoder.finish();
        if !rest.is_empty() {
            let _ = events.send(wrap(rest));
        }
        let _ = closed.send(());
    });
}

#[cfg(unix)]
fn own_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

#[cfg(not(unix))]
fn own_group(_command: &mut Command) {}

#[cfg(unix)]
fn kill_tree(pid: u32) {
    if let Some(pid) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::TERM);
    }
}

#[cfg(windows)]
fn kill_tree(pid: u32) {
    let mut taskkill = Command::new("taskkill");
    taskkill.args(["/pid", &pid.to_string(), "/T", "/F"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    hide_console(&mut taskkill);
    let _ = taskkill.spawn();
}

pub struct Run {
    pid: u32,
    done: Arc<Mutex<bool>>,
    pub events: Receiver<BotEvent>,
}

impl Run {
    pub fn stop(&self) {
        if !*self.done.lock().unwrap_or_else(PoisonError::into_inner) {
            kill_tree(self.pid);
        }
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn spawn_run(launch: &Launch, target: &Target, plan: Option<String>, env: &[(String, String)]) -> io::Result<Run> {
    let mut env = env.to_vec();
    env.push(("CLAUDE_CODE_NONINTERACTIVE".to_owned(), "1".to_owned()));
    let mut command = command(launch, Some(&target.cwd), &env);
    own_group(&mut command);
    let mut child: Child = command.spawn()?;
    let (events, receiver) = mpsc::channel();
    let _ = events.send(BotEvent::Start { cwd: target.cwd.clone(), focus: target.focus.clone(), plan });
    let (closed, readers_closed) = mpsc::channel();
    let mut readers = 0;
    if let Some(pipe) = child.stdout.take() {
        stream(pipe, events.clone(), BotEvent::Out, closed.clone());
        readers += 1;
    }
    if let Some(pipe) = child.stderr.take() {
        stream(pipe, events.clone(), BotEvent::Err, closed.clone());
        readers += 1;
    }
    drop(closed);
    let pid = child.id();
    let done = Arc::new(Mutex::new(false));
    let finished = Arc::clone(&done);
    thread::spawn(move || {
        let status = child.wait();
        *finished.lock().unwrap_or_else(PoisonError::into_inner) = true;
        let until = Instant::now() + DRAIN;
        for _ in 0..readers {
            if readers_closed.recv_timeout(until.saturating_duration_since(Instant::now())).is_err() {
                break;
            }
        }
        let end = match status {
            Ok(status) => BotEvent::End { code: status.code(), error: None },
            Err(err) => BotEvent::End { code: None, error: Some(err.to_string()) },
        };
        let _ = events.send(end);
    });
    Ok(Run { pid, done, events: receiver })
}

pub struct Prepared {
    pub launch: Launch,
    pub target: Target,
    pub plan: Option<String>,
    pub env: Vec<(String, String)>,
}

pub struct Request<'a> {
    pub prompt: &'a str,
    pub allow_edits: bool,
    pub writable: bool,
    pub running: bool,
    pub claude: Option<Spec>,
    pub node: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub notes: Option<NotesCtl>,
    pub backs_up: bool,
}

pub fn prepare(request: Request<'_>, target: Result<Target, String>, auth: &AuthCheck) -> Result<Prepared, String> {
    if request.running {
        return Err(IN_PROGRESS.to_owned());
    }
    if !request.writable {
        return Err(READ_ONLY.to_owned());
    }
    let prompt = request.prompt.trim();
    if prompt.is_empty() {
        return Err(EMPTY_PROMPT.to_owned());
    }
    let spec = request.claude.ok_or_else(|| NOT_FOUND.to_owned())?;
    let env = clean_env(request.env);
    let plan = auth.ensure(&spec, request.node.as_deref(), &env)?;
    let target = target?;
    let reachable = request.notes.and_then(|notes| notes.reachable(&env));
    let args = run_args(prompt, target.focus.as_deref(), request.allow_edits, reachable.is_some().then_some(request.backs_up));
    let env = reachable.unwrap_or(env);
    let launch = launch_spec(&spec, &args, request.node.as_deref()).ok_or_else(|| NEEDS_NODE.to_owned())?;
    Ok(Prepared { launch, target, plan, env })
}

pub fn node_for(spec: Option<&Spec>) -> Option<PathBuf> {
    spec.filter(|s| s.is_script).and_then(|_| resolve_node(&claude_bin::path_dirs()))
}
