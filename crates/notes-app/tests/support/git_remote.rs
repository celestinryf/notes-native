use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn temp() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("notes-vault-settings-").tempdir().expect("a scratch folder")
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(dir).output().expect("git runs");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn as_user(dir: &Path, args: &[&str]) {
    let all: Vec<&str> = ["-c", "user.name=t", "-c", "user.email=t@t"].iter().copied().chain(args.iter().copied()).collect();
    git(dir, &all);
}

pub fn commit_all(dir: &Path, message: &str) {
    as_user(dir, &["add", "-A"]);
    as_user(dir, &["commit", "-q", "-m", message]);
}

fn bare() -> tempfile::TempDir {
    let dir = temp();
    git(dir.path(), &["init", "-q", "--bare", "-b", "main", "."]);
    dir
}

pub fn clone_of(bare: &Path) -> (tempfile::TempDir, PathBuf) {
    let holder = temp();
    git(holder.path(), &["-c", "core.autocrlf=false", "clone", "-q", &bare.to_string_lossy(), "v"]);
    let dir = holder.path().join("v");
    git(&dir, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    git(&dir, &["config", "core.autocrlf", "false"]);
    (holder, dir)
}

pub fn seeded_remote() -> tempfile::TempDir {
    let remote = bare();
    let (_seed, dir) = clone_of(remote.path());
    fs::write(dir.join("Start.md"), "start\n").expect("write");
    commit_all(&dir, "init");
    git(&dir, &["push", "-q", "-u", "origin", "main"]);
    remote
}
