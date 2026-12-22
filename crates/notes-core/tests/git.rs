use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, Instant};

use notes_core::git::{AUTHOR, Git, GitCode, GitVersion, MERGE_TREE_VERSION, RunOptions, parse_git_version, run, run_bytes};

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir");
    let r = run(&["init", "-q"], dir.path(), RunOptions::default());
    assert!(r.ok(), "git init: {:?}", r.error);
    dir
}

fn version(major: u32, minor: u32, patch: u32) -> GitVersion {
    GitVersion { major, minor, patch }
}

#[test]
fn git_runs_in_a_new_repository_and_reports_its_status() {
    let dir = repo();
    let r = run(&["status", "--porcelain=v1", "--branch"], dir.path(), RunOptions::default());
    assert!(r.ok());
    assert_eq!(r.code, GitCode::Exit(0));
    assert_eq!(r.error, None);
    assert!(r.stdout.starts_with("## "), "{:?}", r.stdout);
}

#[test]
fn a_failing_command_returns_its_stderr_trimmed_as_the_error() {
    let dir = repo();
    let r = run(&["rev-parse", "--verify", "HEAD"], dir.path(), RunOptions::default());
    assert!(!r.ok());
    assert_eq!(r.code, GitCode::Exit(128));
    let error = r.error.expect("an error");
    assert_eq!(error, r.stderr.trim());
    assert!(error.starts_with("fatal:"), "{error}");
}

#[test]
fn a_failure_with_nothing_on_stderr_names_the_command() {
    let dir = repo();
    let plain_line_ends = run(&["config", "core.autocrlf", "false"], dir.path(), RunOptions::default());
    assert!(plain_line_ends.ok(), "git config: {:?}", plain_line_ends.error);
    std::fs::write(dir.path().join("a"), "one\n").expect("write a");
    std::fs::write(dir.path().join("b"), "two\n").expect("write b");
    let r = run(&["diff", "--quiet", "--no-index", "--", "a", "b"], dir.path(), RunOptions::default());
    assert_eq!(r.code, GitCode::Exit(1));
    assert!(r.stderr.is_empty(), "{:?}", r.stderr);
    assert_eq!(r.error.as_deref(), Some("Command failed: git diff --quiet --no-index -- a b"));
}

#[test]
fn a_command_past_its_timeout_is_killed_and_reported() {
    let dir = repo();
    let started = Instant::now();
    let r = run(&["hash-object", "--stdin"], dir.path(), RunOptions { timeout: Some(Duration::from_millis(300)), ..RunOptions::default() });
    assert!(started.elapsed() < Duration::from_secs(15));
    assert_eq!(r.code, GitCode::TimedOut);
    assert_eq!(r.error.as_deref(), Some("Command failed: git hash-object --stdin"));
}

#[test]
fn input_reaches_git_on_stdin() {
    let dir = repo();
    let r = run(&["hash-object", "--stdin"], dir.path(), RunOptions { input: Some("hello\n"), ..RunOptions::default() });
    assert!(r.ok(), "{:?}", r.error);
    assert_eq!(r.stdout.trim(), "ce013625030ba8dba906f756967f9e9ca394464a");
}

#[test]
fn extra_env_reaches_git() {
    let dir = repo();
    let env = [("GIT_AUTHOR_NAME", "Env Person"), ("GIT_AUTHOR_EMAIL", "env@example.invalid"), ("GIT_AUTHOR_DATE", "1700000000 +0000")];
    let r = run(&["var", "GIT_AUTHOR_IDENT"], dir.path(), RunOptions { env: &env, ..RunOptions::default() });
    assert!(r.ok(), "{:?}", r.error);
    assert_eq!(r.stdout.trim(), "Env Person <env@example.invalid> 1700000000 +0000");
}

#[test]
fn the_author_flags_name_notes() {
    let dir = repo();
    let args: Vec<&str> = AUTHOR.iter().copied().chain(["var", "GIT_AUTHOR_IDENT"]).collect();
    let env = [("GIT_AUTHOR_DATE", "1700000000 +0000")];
    let r = run(&args, dir.path(), RunOptions { env: &env, ..RunOptions::default() });
    assert!(r.ok(), "{:?}", r.error);
    assert_eq!(r.stdout.trim(), "Notes <notes@localhost> 1700000000 +0000");
}

#[test]
fn run_bytes_returns_raw_output_and_nothing_on_failure_or_past_its_limit() {
    let dir = repo();
    let blob = "caf\u{e9}\0\u{1}\n";
    let oid = run(&["hash-object", "-w", "--stdin"], dir.path(), RunOptions { input: Some(blob), ..RunOptions::default() }).stdout.trim().to_owned();
    assert_eq!(run_bytes(&["cat-file", "blob", &oid], dir.path(), 1024).as_deref(), Some(blob.as_bytes()));
    assert_eq!(run_bytes(&["cat-file", "blob", &oid], dir.path(), blob.len()).as_deref(), Some(blob.as_bytes()));
    assert_eq!(run_bytes(&["cat-file", "blob", &oid], dir.path(), blob.len() - 1), None);
    assert_eq!(run_bytes(&["cat-file", "blob", "0000000000000000000000000000000000000000"], dir.path(), 1024), None);
}

#[test]
fn output_past_the_buffer_is_refused() {
    let dir = repo();
    let big = "x".repeat(200_000);
    let oid = run(&["hash-object", "-w", "--stdin"], dir.path(), RunOptions { input: Some(&big), ..RunOptions::default() }).stdout.trim().to_owned();
    assert_eq!(run_bytes(&["cat-file", "blob", &oid], dir.path(), 100_000), None);
    assert_eq!(run_bytes(&["cat-file", "blob", &oid], dir.path(), 200_000).map(|b| b.len()), Some(200_000));
    let r = Git::find().run(&["cat-file", "blob", &oid], dir.path(), RunOptions::default());
    assert!(r.ok());
    assert_eq!(r.stdout.len(), 200_000);
}

#[test]
fn a_missing_git_is_a_plain_error_not_a_panic() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let missing = dir.path().join("no-such-git");
    let git = Git::from_override(Some(missing.clone().into_os_string()));
    let r = git.run(&["--version"], dir.path(), RunOptions::default());
    assert!(!r.ok());
    assert_eq!(r.code, GitCode::Spawn("ENOENT".to_owned()));
    assert_eq!(r.error, Some(format!("spawn {} ENOENT", missing.display())));
    assert_eq!(git.run_bytes(&["--version"], dir.path(), 1024), None);
    assert_eq!(git.version(dir.path()), None);
}

#[test]
fn notes_git_overrides_path_and_an_empty_override_is_ignored() {
    assert_eq!(Git::from_override(Some(OsString::from("/opt/git/bin/git"))).program(), Path::new("/opt/git/bin/git").as_os_str());
    assert_eq!(Git::from_override(Some(OsString::new())).program(), "git");
    assert_eq!(Git::from_override(None).program(), "git");
    assert_eq!(Git::at("custom").program(), "custom");
}

#[test]
fn git_version_reads_platform_builds_and_refuses_garbage() {
    assert_eq!(parse_git_version("git version 2.47.1.windows.2"), Some(version(2, 47, 1)));
    assert_eq!(parse_git_version("git version 2.39.5 (Apple Git-154)"), Some(version(2, 39, 5)));
    assert_eq!(parse_git_version("git version 2.43.0\n"), Some(version(2, 43, 0)));
    assert_eq!(parse_git_version("git version 2.38"), Some(version(2, 38, 0)));
    for garbage in ["", "git", "git version", "git version x.y.z", "hub version 2.40.0", "git version 2.", "git version 2.40x", "version 2.40.0", "git version 99999999999.0.0"] {
        assert_eq!(parse_git_version(garbage), None, "{garbage:?}");
    }
    assert!(version(2, 38, 0) == MERGE_TREE_VERSION && version(2, 37, 9) < MERGE_TREE_VERSION && version(3, 0, 0) > MERGE_TREE_VERSION);
}

#[test]
fn the_git_on_this_machine_can_run_merge_tree() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let found = Git::find().version(dir.path()).expect("git is installed and reports its version");
    assert!(found >= MERGE_TREE_VERSION, "git {found:?} is older than 2.38, which merge-tree --write-tree needs");
}
