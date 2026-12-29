use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::js::js_regex;
use crate::process::hide_console;

pub const AUTHOR: [&str; 4] = ["-c", "user.name=Notes", "-c", "user.email=notes@localhost"];
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(20);
pub const MAX_BUFFER: usize = 64 * 1024 * 1024;
pub const GIT_OVERRIDE: &str = "NOTES_GIT";
const FIRST_POLL: Duration = Duration::from_millis(1);
const LONGEST_POLL: Duration = Duration::from_millis(20);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitCode {
    Exit(i32),
    Signal,
    Spawn(String),
    TimedOut,
    TooMuchOutput(Stream),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitRun {
    pub code: GitCode,
    pub stdout: String,
    pub stderr: String,
    pub error: Option<String>,
}

impl GitRun {
    pub fn ok(&self) -> bool {
        self.error.is_none()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RunOptions<'a> {
    pub timeout: Option<Duration>,
    pub input: Option<&'a str>,
    pub env: &'a [(&'a str, &'a str)],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct GitVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteRefs {
    pub main: Option<String>,
    pub any: bool,
}

pub fn parse_remote_refs(text: &str) -> RemoteRefs {
    let refs: Vec<(&str, &str)> = text.lines().filter_map(|line| line.split_once('\t')).collect();
    RemoteRefs { main: refs.iter().find(|(_, name)| *name == "refs/heads/main").map(|(oid, _)| (*oid).to_owned()), any: !refs.is_empty() }
}

pub const MERGE_TREE_VERSION: GitVersion = GitVersion { major: 2, minor: 38, patch: 0 };

pub fn parse_git_version(text: &str) -> Option<GitVersion> {
    let caps = js_regex!(r"^git version (\d+)\.(\d+)(?:\.(\d+))?(?:[.\s(]|$)").captures(text.trim())?;
    let part = |i: usize| caps.get(i).map_or(Some(0), |m| m.as_str().parse().ok());
    Some(GitVersion { major: part(1)?, minor: part(2)?, patch: part(3)? })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Git {
    program: OsString,
}

impl Git {
    pub fn find() -> Self {
        Self::from_override(std::env::var_os(GIT_OVERRIDE))
    }

    pub fn from_override(value: Option<OsString>) -> Self {
        Self { program: value.filter(|v| !v.is_empty()).unwrap_or_else(|| OsString::from("git")) }
    }

    pub fn at(program: impl Into<OsString>) -> Self {
        Self { program: program.into() }
    }

    pub fn program(&self) -> &OsStr {
        &self.program
    }

    pub fn run(&self, args: &[&str], cwd: &Path, options: RunOptions<'_>) -> GitRun {
        let output = self.execute(args, cwd, options.timeout.unwrap_or(DEFAULT_TIMEOUT), MAX_BUFFER, options.input, options.env);
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if output.code == GitCode::Exit(0) {
            return GitRun { code: output.code, stdout, stderr, error: None };
        }
        let message = if stderr.is_empty() { self.failure_message(args, &output.code) } else { stderr.clone() };
        GitRun { code: output.code, stdout, stderr, error: Some(message.trim().to_owned()) }
    }

    pub fn run_bytes(&self, args: &[&str], cwd: &Path, max_buffer: usize) -> Option<Vec<u8>> {
        let output = self.execute(args, cwd, DEFAULT_TIMEOUT, max_buffer, None, &[]);
        (output.code == GitCode::Exit(0)).then_some(output.stdout)
    }

    pub fn remote_refs(&self, url: &str, cwd: &Path, env: &[(&str, &str)]) -> Result<RemoteRefs, String> {
        let r = self.run(&["ls-remote", "--", url], cwd, RunOptions { timeout: None, input: None, env });
        r.error.map_or_else(|| Ok(parse_remote_refs(&r.stdout)), Err)
    }

    pub fn head(&self, git_dir: &Path, cwd: &Path) -> Option<String> {
        let git_dir = git_dir.to_string_lossy();
        let r = self.run(&["--git-dir", &git_dir, "rev-parse", "--verify", "-q", "HEAD"], cwd, RunOptions::default());
        r.ok().then(|| r.stdout.trim().to_owned())
    }

    pub fn spawn(&self, args: &[&str], cwd: &Path) -> io::Result<Child> {
        self.command(args, cwd, &[]).spawn()
    }

    pub fn version(&self, cwd: &Path) -> Option<GitVersion> {
        let r = self.run(&["--version"], cwd, RunOptions::default());
        if r.ok() { parse_git_version(&r.stdout) } else { None }
    }

    fn command_line(&self, args: &[&str]) -> String {
        std::iter::once(self.program.to_string_lossy().into_owned()).chain(args.iter().map(|a| (*a).to_owned())).collect::<Vec<_>>().join(" ")
    }

    fn failure_message(&self, args: &[&str], code: &GitCode) -> String {
        match code {
            GitCode::Spawn(name) => format!("spawn {} {name}", self.program.to_string_lossy()),
            GitCode::TooMuchOutput(Stream::Stdout) => "stdout maxBuffer length exceeded".to_owned(),
            GitCode::TooMuchOutput(Stream::Stderr) => "stderr maxBuffer length exceeded".to_owned(),
            GitCode::Exit(_) | GitCode::Signal | GitCode::TimedOut => format!("Command failed: {}", self.command_line(args)),
        }
    }

    fn command(&self, args: &[&str], cwd: &Path, env: &[(&str, &str)]) -> Command {
        let mut command = Command::new(&self.program);
        command.args(args).current_dir(cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        for (key, value) in env {
            command.env(key, value);
        }
        hide_console(&mut command);
        command
    }

    fn execute(&self, args: &[&str], cwd: &Path, timeout: Duration, max_buffer: usize, input: Option<&str>, env: &[(&str, &str)]) -> Output {
        let mut child = match self.command(args, cwd, env).spawn() {
            Ok(child) => child,
            Err(err) => return Output { code: GitCode::Spawn(spawn_error_name(&err)), stdout: Vec::new(), stderr: Vec::new() },
        };
        let overflow = Arc::new(AtomicBool::new(false));
        let stdout = child.stdout.take().map(|pipe| collect(pipe, max_buffer, Arc::clone(&overflow)));
        let stderr = child.stderr.take().map(|pipe| collect(pipe, max_buffer, Arc::clone(&overflow)));
        let mut stdin = child.stdin.take();
        let writer = input.and_then(|text| stdin.take().map(|pipe| feed(pipe, text.as_bytes().to_vec())));
        let code = wait(&mut child, timeout, &overflow);
        drop(stdin);
        if let Some(writer) = writer {
            let _ = writer.join();
        }
        let (stdout, stdout_over) = joined(stdout);
        let (stderr, stderr_over) = joined(stderr);
        let code = match code {
            GitCode::TimedOut | GitCode::Spawn(_) => code,
            _ if stdout_over => GitCode::TooMuchOutput(Stream::Stdout),
            _ if stderr_over => GitCode::TooMuchOutput(Stream::Stderr),
            _ => code,
        };
        Output { code, stdout, stderr }
    }
}

struct Output {
    code: GitCode,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn spawn_error_name(err: &io::Error) -> String {
    match err.kind() {
        io::ErrorKind::NotFound => "ENOENT".to_owned(),
        io::ErrorKind::PermissionDenied => "EACCES".to_owned(),
        _ => err.to_string(),
    }
}

fn collect(mut pipe: impl Read + Send + 'static, max_buffer: usize, overflow: Arc<AtomicBool>) -> JoinHandle<(Vec<u8>, bool)> {
    thread::spawn(move || {
        let mut out = Vec::new();
        let mut over = false;
        let mut chunk = [0_u8; 64 * 1024];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = max_buffer.saturating_sub(out.len());
                    out.extend_from_slice(&chunk[..n.min(room)]);
                    if n > room {
                        over = true;
                        overflow.store(true, Ordering::SeqCst);
                        break;
                    }
                }
            }
        }
        (out, over)
    })
}

fn feed(mut pipe: ChildStdin, bytes: Vec<u8>) -> JoinHandle<()> {
    thread::spawn(move || {
        let _ = pipe.write_all(&bytes);
    })
}

fn joined(handle: Option<JoinHandle<(Vec<u8>, bool)>>) -> (Vec<u8>, bool) {
    handle.and_then(|h| h.join().ok()).unwrap_or_default()
}

fn wait(child: &mut Child, timeout: Duration, overflow: &AtomicBool) -> GitCode {
    let deadline = Instant::now() + timeout;
    let mut pause = FIRST_POLL;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code().map_or(GitCode::Signal, GitCode::Exit),
            Ok(None) => {}
            Err(err) => return GitCode::Spawn(err.to_string()),
        }
        if overflow.load(Ordering::SeqCst) {
            stop(child);
            return GitCode::Signal;
        }
        let now = Instant::now();
        if now >= deadline {
            stop(child);
            return GitCode::TimedOut;
        }
        thread::sleep(pause.min(deadline - now));
        pause = (pause * 2).min(LONGEST_POLL);
    }
}

fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

pub fn run(args: &[&str], cwd: &Path, options: RunOptions<'_>) -> GitRun {
    Git::find().run(args, cwd, options)
}

pub fn run_bytes(args: &[&str], cwd: &Path, max_buffer: usize) -> Option<Vec<u8>> {
    Git::find().run_bytes(args, cwd, max_buffer)
}
