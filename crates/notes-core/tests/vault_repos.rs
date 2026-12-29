use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use notes_core::git::Git;
use notes_core::store::{NoteInput, Store};
use notes_core::vault_repos::{
    CONFLICTING_CHANGES, DueSync, MERGE_IN_PROGRESS, NOT_A_REPOSITORY, NOT_A_URL, SyncResult, VaultHooks, VaultLibrary, VaultRepos, VaultReposOptions, VaultStatus,
};
use notes_core::version_timing::DEFAULT_TIMING;
use serde_json::json;
use tempfile::TempDir;

#[cfg(any(windows, target_os = "macos"))]
#[path = "support/faulty_disk.rs"]
mod faulty_disk;

const T0: i64 = 1_700_000_000_000;

fn temp() -> TempDir {
    tempfile::Builder::new().prefix("notes-vault-repos-").tempdir().expect("a temp dir")
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(dir).output().expect("git runs");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn git_may_fail(dir: &Path, args: &[&str]) -> bool {
    Command::new("git").args(args).current_dir(dir).output().expect("git runs").status.success()
}

fn as_user(dir: &Path, args: &[&str]) -> String {
    let all: Vec<&str> = ["-c", "user.name=t", "-c", "user.email=t@t"].iter().copied().chain(args.iter().copied()).collect();
    git(dir, &all)
}

fn bare() -> TempDir {
    let dir = temp();
    git(dir.path(), &["init", "-q", "--bare", "-b", "main", "."]);
    dir
}

fn clone_of(bare: &Path) -> (TempDir, PathBuf) {
    let holder = temp();
    let dir = holder.path().join("v");
    git(holder.path(), &["clone", "-q", "-c", "core.autocrlf=false", "-c", "commit.gpgSign=false", &bare.to_string_lossy(), "v"]);
    git(&dir, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    (holder, dir)
}

fn commit_all(dir: &Path, message: &str) {
    as_user(dir, &["add", "-A"]);
    as_user(dir, &["commit", "-q", "-m", message]);
}

fn count(bare: &Path) -> String {
    git(bare, &["rev-list", "--count", "main"])
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("a file").replace("\r\n", "\n")
}

fn library() -> (TempDir, Mutex<Store>) {
    let data = temp();
    let store = Store::new(data.path()).load();
    (data, Mutex::new(store))
}

fn add(store: &Mutex<Store>, dir: &Path, remote: &str, auto_sync: bool) -> String {
    store.lock().expect("store").add_vault(&json!({ "path": dir.to_string_lossy(), "remote": remote, "autoSync": auto_sync })).expect("a vault").id
}

fn repos() -> VaultRepos {
    VaultRepos::new(VaultReposOptions { debounce_ms: Some(50), ..VaultReposOptions::default() })
}

fn has_note(store: &Mutex<Store>, file: &Path) -> bool {
    store.lock().expect("store").find_by_path(&file.to_string_lossy()).is_some()
}

fn vault_dir() -> TempDir {
    let dir = temp();
    fs::create_dir_all(dir.path().join("Projects").join("Deep")).expect("mkdir");
    fs::create_dir_all(dir.path().join(".obsidian")).expect("mkdir");
    fs::write(dir.path().join("Inbox.md"), "# Inbox\n\nhello\n").expect("write");
    fs::write(dir.path().join("Projects").join("Plan.md"), "plan\n").expect("write");
    fs::write(dir.path().join("Projects").join("Deep").join("notes.txt"), "deep\n").expect("write");
    fs::write(dir.path().join(".obsidian").join("app.json"), "{}").expect("write");
    dir
}

fn synced(reason: &str) -> SyncResult {
    SyncResult::Synced { reason: reason.to_owned() }
}

#[test]
fn a_vault_syncs_with_a_bare_remote_and_a_conflict_leaves_the_local_work_alone() {
    let remote = bare();
    let (_a, a_dir) = clone_of(remote.path());
    fs::write(a_dir.join("Start.md"), "start\n").expect("write");
    commit_all(&a_dir, "init");
    git(&a_dir, &["push", "-q", "-u", "origin", "main"]);

    let (_data, store) = library();
    let id = add(&store, &a_dir, &remote.path().to_string_lossy(), false);
    let vm = repos();
    assert_eq!(vm.open(&store, &id, false, T0), None);
    assert!(vm.status_of(&id).is_repo);
    assert_eq!(vm.status_of(&id).branch, "main");
    assert!(has_note(&store, &a_dir.join("Start.md")));

    let root = store.lock().expect("store").vault_root_folder(&id).expect("a root").id.clone();
    store.lock().expect("store").create_vault_note(&root, NoteInput { title: Some("Local".to_owned()), body: Some("local\n".to_owned()), ..NoteInput::default() }).expect("a note");
    assert_eq!(vm.sync(&store, &id, "test", T0), synced("test"));
    assert_eq!(count(remote.path()), "2");
    assert!(!vm.status_of(&id).dirty);
    assert_eq!(git(&a_dir, &["log", "-1", "--format=%an <%ae> %s"]), "Notes <notes@localhost> notes: 2023-11-14 22:13:20");

    let (_b, b_dir) = clone_of(remote.path());
    fs::write(b_dir.join("Remote.md"), "from b\n").expect("write");
    commit_all(&b_dir, "b");
    git(&b_dir, &["push", "-q"]);
    assert_eq!(vm.sync(&store, &id, "test", T0), synced("test"));
    assert!(a_dir.join("Remote.md").exists());
    assert!(has_note(&store, &a_dir.join("Remote.md")), "the pulled file became a note");

    fs::write(b_dir.join("Start.md"), "b version\n").expect("write");
    commit_all(&b_dir, "b2");
    git(&b_dir, &["push", "-q"]);
    fs::write(a_dir.join("Start.md"), "a version\n").expect("write");
    assert_eq!(vm.sync(&store, &id, "test", T0), SyncResult::Failed(CONFLICTING_CHANGES.to_owned()));
    assert_eq!(read(&a_dir.join("Start.md")), "a version\n", "the local work is kept");
    assert!(!a_dir.join(".git").join("rebase-merge").exists(), "no rebase is left in progress");
    assert_eq!(vm.status_of(&id).last_error.as_deref(), Some(format!("pull: {CONFLICTING_CHANGES}").as_str()));
    assert_eq!(read(&b_dir.join("Start.md")), "b version\n");
    vm.close_all();
}

#[test]
fn init_repo_turns_a_plain_folder_into_a_repository_with_a_remote_and_ignores_the_trash() {
    let dir = vault_dir();
    let remote = bare();
    let (_data, store) = library();
    let id = add(&store, dir.path(), "", false);
    let vm = repos();
    vm.open(&store, &id, false, T0);
    assert!(!vm.status_of(&id).is_repo);
    let url = remote.path().to_string_lossy().into_owned();
    assert_eq!(vm.init_repo(&store, &id, Some(&url)), Ok(()));
    assert!(vm.status_of(&id).is_repo);
    assert_eq!(store.vault(&id).expect("the vault").remote, url);
    assert!(read(&dir.path().join(".gitignore")).contains(".trash"));
    assert_eq!(vm.sync(&store, &id, "test", T0), synced("test"));
    assert_eq!(count(remote.path()), "1");
    assert_eq!(vm.init_repo(&store, &id, Some("--upload-pack=touch x")), Err(NOT_A_URL.to_owned()));
    let moved = bare();
    let moved_url = moved.path().to_string_lossy().into_owned();
    assert_eq!(vm.init_repo(&store, &id, Some(&format!("  {moved_url}  "))), Ok(()));
    assert_eq!(git(dir.path(), &["remote", "get-url", "origin"]), moved_url, "origin points at the new address");
    assert_eq!(store.vault(&id).expect("the vault").remote, moved_url);
}

#[test]
fn clearing_a_vault_remote_detaches_origin_so_nothing_is_pushed_any_more() {
    let remote = bare();
    let dir = vault_dir();
    let (_data, store) = library();
    let id = add(&store, dir.path(), "", false);
    let vm = repos();
    vm.open(&store, &id, false, T0);
    assert_eq!(vm.init_repo(&store, &id, Some(&remote.path().to_string_lossy())), Ok(()));
    assert_eq!(vm.sync(&store, &id, "test", T0), synced("test"));
    assert_eq!(count(remote.path()), "1");
    assert_eq!(vm.init_repo(&store, &id, Some("")), Ok(()));
    assert_eq!(store.vault(&id).expect("the vault").remote, "");
    assert_eq!(git(dir.path(), &["remote"]), "", "origin is removed");
    fs::write(dir.path().join("Later.md"), "later\n").expect("write");
    assert_eq!(vm.sync(&store, &id, "test", T0), synced("test"), "a local commit is still fine");
    assert_eq!(count(remote.path()), "1", "nothing is pushed after detaching");
    assert_eq!(vm.status_of(&id).remote, "", "the status does not bring back the old address");
}

#[test]
fn unmerged_paths_with_no_merge_marker_block_every_sync_until_resolved() {
    let remote = bare();
    let dir = vault_dir();
    let (_data, store) = library();
    let id = add(&store, dir.path(), "", false);
    let vm = repos();
    vm.open(&store, &id, false, T0);
    vm.init_repo(&store, &id, Some(&remote.path().to_string_lossy())).expect("a repository");
    git(dir.path(), &["config", "core.autocrlf", "false"]);
    assert_eq!(vm.sync(&store, &id, "test", T0), synced("test"));
    let pushed = count(remote.path());
    as_user(dir.path(), &["checkout", "-q", "-b", "other"]);
    fs::write(dir.path().join("Inbox.md"), "other side\n").expect("write");
    as_user(dir.path(), &["commit", "-qam", "other"]);
    as_user(dir.path(), &["checkout", "-q", "main"]);
    fs::write(dir.path().join("Inbox.md"), "main side\n").expect("write");
    as_user(dir.path(), &["commit", "-qam", "main"]);
    assert!(!git_may_fail(dir.path(), &["-c", "user.name=t", "-c", "user.email=t@t", "merge", "other"]));
    fs::remove_file(dir.path().join(".git").join("MERGE_HEAD")).expect("remove the marker");
    assert!(git(dir.path(), &["status", "--porcelain"]).lines().any(|l| l.starts_with("UU ")));
    for _ in 0..2 {
        assert_eq!(vm.sync(&store, &id, "test", T0), SyncResult::Failed(MERGE_IN_PROGRESS.to_owned()));
        assert!(vm.status_of(&id).conflict);
        assert!(!vm.status_of(&id).syncing);
    }
    assert_eq!(count(remote.path()), pushed, "nothing is pushed while unresolved");
}

#[test]
fn a_vault_waits_the_same_quiet_as_note_history_unless_a_debounce_is_given() {
    assert_eq!(VaultRepos::new(VaultReposOptions::default()).debounce_ms(), DEFAULT_TIMING.quiet_ms);
    assert_eq!(VaultRepos::new(VaultReposOptions { debounce_ms: Some(50), ..VaultReposOptions::default() }).debounce_ms(), 50);
}

struct Pair {
    remote: TempDir,
    _a: TempDir,
    a_dir: PathBuf,
    _b: TempDir,
    b_dir: PathBuf,
    _data: TempDir,
    store: Mutex<Store>,
    a: String,
    b: String,
}

fn pair() -> Pair {
    let remote = bare();
    let (a_holder, a_dir) = clone_of(remote.path());
    fs::write(a_dir.join("Shared.md"), "shared\n").expect("write");
    commit_all(&a_dir, "init");
    git(&a_dir, &["push", "-q", "-u", "origin", "main"]);
    let (b_holder, b_dir) = clone_of(remote.path());
    let (data, store) = library();
    let url = remote.path().to_string_lossy().into_owned();
    let a = add(&store, &a_dir, &url, false);
    let b = add(&store, &b_dir, &url, false);
    Pair { remote, _a: a_holder, a_dir, _b: b_holder, b_dir, _data: data, store, a, b }
}

#[test]
fn two_clones_of_a_vault_each_get_the_other_sides_edits() {
    let p = pair();
    let vm = repos();
    fs::write(p.a_dir.join("From A.md"), "a\n").expect("write");
    fs::write(p.b_dir.join("From B.md"), "b\n").expect("write");
    assert_eq!(vm.sync(&p.store, &p.a, "test", T0), synced("test"));
    assert_eq!(vm.sync(&p.store, &p.b, "test", T0), synced("test"));
    assert_eq!(vm.sync(&p.store, &p.a, "test", T0), synced("test"));
    for dir in [&p.a_dir, &p.b_dir] {
        assert_eq!(read(&dir.join("From A.md")), "a\n");
        assert_eq!(read(&dir.join("From B.md")), "b\n");
    }
    assert!(has_note(&p.store, &p.a_dir.join("From B.md")) && has_note(&p.store, &p.b_dir.join("From A.md")));
    assert_eq!(count(p.remote.path()), "3");
}

#[test]
fn a_conflicting_pull_aborts_the_rebase_and_leaves_both_files_as_they_were() {
    let p = pair();
    let vm = repos();
    fs::write(p.b_dir.join("Shared.md"), "b side\n").expect("write");
    assert_eq!(vm.sync(&p.store, &p.b, "test", T0), synced("test"));
    fs::write(p.a_dir.join("Shared.md"), "a side\n").expect("write");
    let a_head = git(&p.a_dir, &["rev-parse", "HEAD"]);
    assert_eq!(vm.sync(&p.store, &p.a, "test", T0), SyncResult::Failed(CONFLICTING_CHANGES.to_owned()));
    assert_eq!(read(&p.a_dir.join("Shared.md")), "a side\n");
    assert_eq!(read(&p.b_dir.join("Shared.md")), "b side\n");
    let git_dir = p.a_dir.join(".git");
    assert!(!git_dir.join("rebase-merge").exists() && !git_dir.join("rebase-apply").exists(), "the rebase is aborted");
    assert_ne!(git(&p.a_dir, &["rev-parse", "HEAD"]), a_head, "the local edit was committed before the pull");
    assert!(!vm.status_of(&p.a).conflict);
    assert_eq!(count(p.remote.path()), "2", "nothing from a was pushed");
}

fn pushing_from(b_dir: PathBuf, on: &'static [usize]) -> VaultHooks {
    let made = AtomicUsize::new(0);
    VaultHooks {
        before_push: Box::new(move |_, attempt| {
            if on.contains(&attempt) {
                let n = made.fetch_add(1, Ordering::SeqCst);
                fs::write(b_dir.join(format!("Race {n}.md")), "race\n").expect("write");
                commit_all(&b_dir, "race");
                git(&b_dir, &["pull", "-q", "--rebase", "origin", "main"]);
                git(&b_dir, &["push", "-q", "origin", "HEAD:main"]);
            }
        }),
        ..VaultHooks::default()
    }
}

#[test]
fn a_rejected_push_pulls_and_pushes_once_more() {
    let p = pair();
    let vm = VaultRepos::new(VaultReposOptions { debounce_ms: Some(50), hooks: pushing_from(p.b_dir.clone(), &[0]), ..VaultReposOptions::default() });
    fs::write(p.a_dir.join("Mine.md"), "mine\n").expect("write");
    assert_eq!(vm.sync(&p.store, &p.a, "test", T0), synced("test"));
    assert!(p.a_dir.join("Race 0.md").exists(), "the second pull brought the other push");
    assert_eq!(count(p.remote.path()), "3");
    assert_eq!(git(&p.a_dir, &["rev-parse", "HEAD"]), git(p.remote.path(), &["rev-parse", "main"]));
}

#[test]
fn a_push_rejected_twice_is_not_tried_a_third_time() {
    let p = pair();
    let vm = VaultRepos::new(VaultReposOptions { debounce_ms: Some(50), hooks: pushing_from(p.b_dir.clone(), &[0, 1]), ..VaultReposOptions::default() });
    fs::write(p.a_dir.join("Mine.md"), "mine\n").expect("write");
    let SyncResult::Failed(error) = vm.sync(&p.store, &p.a, "test", T0) else { panic!("the sync fails") };
    assert!(error.contains("rejected") || error.contains("failed to push"), "{error}");
    assert!(vm.status_of(&p.a).last_error.as_deref().is_some_and(|e| e.starts_with("push: ")));
    assert!(!git(p.remote.path(), &["log", "--format=%s", "main"]).lines().any(|s| s.starts_with("notes: ")), "nothing from a reached the remote");
}

#[test]
fn a_vault_with_no_remote_only_commits_and_a_plain_folder_is_skipped() {
    let dir = vault_dir();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    let plain = vault_dir();
    let (_data, store) = library();
    let id = add(&store, dir.path(), "", false);
    let skipped = add(&store, plain.path(), "", false);
    let vm = repos();
    assert_eq!(vm.sync(&store, &id, "test", T0), synced("test"));
    assert_eq!(git(dir.path(), &["rev-list", "--count", "main"]), "1");
    assert_eq!(git(dir.path(), &["status", "--porcelain"]), "");
    assert_eq!(vm.sync(&store, &skipped, "test", T0), SyncResult::Skipped(NOT_A_REPOSITORY.to_owned()));
    assert!(!plain.path().join(".git").exists());
    assert!(!vm.status_of(&skipped).syncing);
    assert_eq!(vm.sync(&store, "missing", "test", T0), SyncResult::Failed("Vault not found".to_owned()));
}

fn frozen(dir: &Path) -> (String, String, Vec<u8>) {
    (git(dir, &["rev-parse", "HEAD"]), git(dir, &["status", "--porcelain"]), fs::read(dir.join(".git").join("index")).expect("the index"))
}

#[test]
fn a_merge_in_progress_refuses_before_any_git_command_that_changes_files() {
    let p = pair();
    let vm = repos();
    fs::write(p.b_dir.join("Shared.md"), "b side\n").expect("write");
    commit_all(&p.b_dir, "b");
    git(&p.b_dir, &["push", "-q"]);
    fs::write(p.a_dir.join("Shared.md"), "a side\n").expect("write");
    commit_all(&p.a_dir, "a");
    git(&p.a_dir, &["fetch", "-q", "origin"]);
    assert!(!git_may_fail(&p.a_dir, &["-c", "user.name=t", "-c", "user.email=t@t", "merge", "origin/main"]));
    assert!(p.a_dir.join(".git").join("MERGE_HEAD").exists());
    fs::write(p.a_dir.join("Loose.md"), "loose\n").expect("write");
    let before = frozen(&p.a_dir);
    assert_eq!(vm.sync(&p.store, &p.a, "test", T0), SyncResult::Failed(MERGE_IN_PROGRESS.to_owned()));
    assert_eq!(frozen(&p.a_dir), before);
    assert_eq!(count(p.remote.path()), "2");
}

#[test]
fn a_rebase_in_progress_refuses_before_any_git_command_that_changes_files() {
    let p = pair();
    let vm = repos();
    fs::create_dir_all(p.a_dir.join(".git").join("rebase-merge")).expect("a rebase marker");
    fs::write(p.a_dir.join("Loose.md"), "loose\n").expect("write");
    let before = frozen(&p.a_dir);
    assert_eq!(vm.sync(&p.store, &p.a, "test", T0), SyncResult::Failed(MERGE_IN_PROGRESS.to_owned()));
    assert_eq!(frozen(&p.a_dir), before);
    assert!(vm.status_of(&p.a).conflict);
    assert_eq!(count(p.remote.path()), "1");
}

#[test]
fn a_vault_clones_into_a_new_folder_and_refuses_a_folder_that_is_there_already() {
    let remote = bare();
    let (_seed_holder, seed) = clone_of(remote.path());
    fs::write(seed.join("Welcome.md"), "welcome\n").expect("write");
    commit_all(&seed, "init");
    git(&seed, &["push", "-q", "-u", "origin", "main"]);
    let parent = temp();
    let (_data, store) = library();
    let vm = repos();
    let url = remote.path().to_string_lossy().into_owned();
    let vault = vm.clone_vault(&store, &url, parent.path(), Some("Garden"), T0).expect("cloned");
    let dest = parent.path().join("Garden");
    assert_eq!((vault.name.as_str(), vault.remote.as_str(), Path::new(&vault.path)), ("Garden", url.as_str(), dest.as_path()));
    assert_eq!(read(&dest.join("Welcome.md")), "welcome\n");
    assert!(has_note(&store, &dest.join("Welcome.md")));
    assert!(vm.status_of(&vault.id).is_repo);
    assert_eq!(vm.clone_vault(&store, &url, parent.path(), Some("Garden"), T0), Err("A folder named \"Garden\" already exists there.".to_owned()));
    assert_eq!(vm.clone_vault(&store, "-x", parent.path(), Some("Dash"), T0), Err(NOT_A_URL.to_owned()));
    assert!(!parent.path().join("Dash").exists());

    let full = parent.path().join("Full");
    fs::create_dir_all(&full).expect("mkdir");
    fs::write(full.join("keep.md"), "keep\n").expect("write");
    let refused = vm.clone(&url, &full).expect_err("git refuses a folder that is not empty");
    assert!(!refused.is_empty());
    assert_eq!(read(&full.join("keep.md")), "keep\n");
    assert_eq!(VaultRepos::clone_name("https://example.com/me/notes.git", None), "notes");
    assert_eq!(VaultRepos::clone_name("https://example.com/me/notes/", None), "notes");
    assert_eq!(VaultRepos::clone_name("https://example.com/me/x", Some("a:b?")), "a-b-");
}

fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(30), "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn one_sync_runs_at_a_time_and_syncs_asked_during_it_share_one_run_after_it() {
    let p = Arc::new(pair());
    let me: Arc<OnceLock<Arc<VaultRepos>>> = Arc::new(OnceLock::new());
    let pushes = Arc::new(Mutex::new(Vec::<String>::new()));
    let waiters: Arc<Mutex<Vec<thread::JoinHandle<SyncResult>>>> = Arc::new(Mutex::new(Vec::new()));
    let hooks = {
        let (me, pushes, waiters, p) = (Arc::clone(&me), Arc::clone(&pushes), Arc::clone(&waiters), Arc::clone(&p));
        VaultHooks {
            before_push: Box::new(move |id, _| {
                let first = pushes.lock().expect("pushes").is_empty();
                if first {
                    let vm = Arc::clone(me.get().expect("the repos"));
                    for (n, reason) in ["second", "third"].into_iter().enumerate() {
                        let (runner, p) = (Arc::clone(&vm), Arc::clone(&p));
                        waiters.lock().expect("waiters").push(thread::spawn(move || runner.sync(&p.store, &p.a, reason, T0)));
                        until("a queued sync", || vm.queued(id) == n + 1);
                    }
                }
                pushes.lock().expect("pushes").push(if first { "first".to_owned() } else { "queued".to_owned() });
            }),
            ..VaultHooks::default()
        }
    };
    let vm = Arc::new(VaultRepos::new(VaultReposOptions { debounce_ms: Some(50), hooks, ..VaultReposOptions::default() }));
    assert!(me.set(Arc::clone(&vm)).is_ok());
    fs::write(p.a_dir.join("First.md"), "first\n").expect("write");
    assert_eq!(vm.sync(&p.store, &p.a, "first", T0), synced("first"));
    let handles: Vec<_> = waiters.lock().expect("waiters").drain(..).collect();
    let results: Vec<SyncResult> = handles.into_iter().map(|h| h.join().expect("a sync")).collect();
    assert_eq!(results, [synced("second"), synced("second")], "both waiting callers got the one queued run, with the first queued reason");
    assert_eq!(*pushes.lock().expect("pushes"), ["first", "queued"], "the queued run starts after the first ends, and only once");
    assert_eq!(vm.queued(&p.a), 0);
}

#[test]
fn a_sync_that_panics_lets_the_next_sync_run() {
    let p = pair();
    let calls = AtomicUsize::new(0);
    let hooks = VaultHooks {
        before_push: Box::new(move |_, _| {
            assert!(calls.fetch_add(1, Ordering::SeqCst) > 0, "the first push hook fails");
        }),
        ..VaultHooks::default()
    };
    let vm = VaultRepos::new(VaultReposOptions { debounce_ms: Some(50), hooks, ..VaultReposOptions::default() });
    fs::write(p.a_dir.join("Mine.md"), "mine\n").expect("write");
    assert!(catch_unwind(AssertUnwindSafe(|| vm.sync(&p.store, &p.a, "test", T0))).is_err());
    assert_eq!(vm.sync(&p.store, &p.a, "again", T0), synced("again"), "the vault is not left waiting for the run that failed");
    assert_eq!(count(p.remote.path()), "2");
}

#[test]
fn a_retry_after_a_rejected_push_pulls_the_branch_that_appeared_on_an_empty_remote() {
    let remote = bare();
    let (_a, a_dir) = clone_of(remote.path());
    let (_b, b_dir) = clone_of(remote.path());
    let (_data, store) = library();
    let id = add(&store, &a_dir, &remote.path().to_string_lossy(), false);
    let hooks = VaultHooks {
        before_push: Box::new(move |_, attempt| {
            if attempt == 0 {
                fs::write(b_dir.join("Other.md"), "other\n").expect("write");
                commit_all(&b_dir, "b");
                git(&b_dir, &["push", "-q", "origin", "HEAD:main"]);
            }
        }),
        ..VaultHooks::default()
    };
    let vm = VaultRepos::new(VaultReposOptions { debounce_ms: Some(50), hooks, ..VaultReposOptions::default() });
    fs::write(a_dir.join("Mine.md"), "mine\n").expect("write");
    assert_eq!(vm.sync(&store, &id, "test", T0), synced("test"));
    assert_eq!(read(&a_dir.join("Other.md")), "other\n");
    assert_eq!(count(remote.path()), "2");
}

#[test]
fn opening_a_vault_with_a_remote_and_auto_sync_syncs_it_when_asked_to_pull() {
    let p = pair();
    p.store.lock().expect("store").update_vault(&p.a, &json!({ "autoSync": true })).expect("updated");
    fs::write(p.b_dir.join("News.md"), "news\n").expect("write");
    commit_all(&p.b_dir, "news");
    git(&p.b_dir, &["push", "-q", "origin", "HEAD:main"]);
    let vm = repos();
    assert_eq!(vm.open(&p.store, &p.b, true, T0), None, "a vault without auto sync only opens");
    assert_eq!(vm.open(&p.store, &p.a, true, T0), Some(synced("startup")));
    assert!(has_note(&p.store, &p.a_dir.join("News.md")));
    vm.close(&p.a);
    assert_eq!(vm.status_of(&p.a), VaultStatus::default());
    assert_eq!(vm.next_due(), None);
}

#[test]
fn timers_say_when_the_next_commit_or_pull_is_due_and_run_what_is_due() {
    let p = pair();
    let vm = repos();
    p.store.lock().expect("store").update_vault(&p.a, &json!({ "autoSync": true, "syncMinutes": 7 })).expect("updated");
    assert_eq!(vm.next_due(), None);
    vm.note_changed(&p.store, &p.b, T0);
    assert_eq!(vm.next_due(), None, "a vault without auto sync does not commit on its own");
    vm.note_changed(&p.store, &p.a, T0);
    assert_eq!(vm.next_due(), Some(T0 + 50));
    fs::write(p.a_dir.join("Changed.md"), "changed\n").expect("write");
    assert_eq!(vm.run_due(&p.store, T0 + 49), Vec::new());
    assert_eq!(vm.run_due(&p.store, T0 + 50), vec![(p.a.clone(), DueSync::Change, synced("change"))]);
    assert_eq!(count(p.remote.path()), "2");
    assert_eq!(vm.next_due(), None);

    let minutes = 7 * 60 * 1000;
    vm.schedule_pull(&p.store, &p.a, T0);
    assert_eq!(vm.next_due(), Some(T0 + minutes));
    assert_eq!(vm.run_due(&p.store, T0 + minutes), vec![(p.a.clone(), DueSync::Interval, synced("interval"))]);
    assert_eq!(vm.next_due(), Some(T0 + 2 * minutes), "the next pull is set after each interval sync");
    vm.schedule_pull(&p.store, &p.b, T0);
    assert_eq!(vm.next_due(), Some(T0 + 2 * minutes), "no pull for a vault without auto sync");

    fs::write(p.a_dir.join("Pending.md"), "pending\n").expect("write");
    vm.note_changed(&p.store, &p.a, T0);
    assert_eq!(vm.flush_all(&p.store, T0), vec![(p.a.clone(), synced("quit"))]);
    assert_eq!(count(p.remote.path()), "3");
    assert_eq!(vm.flush_all(&p.store, T0), Vec::new(), "nothing is pending after a flush");
    let status = vm.status_of(&p.a);
    assert_eq!((status.is_repo, status.dirty, status.syncing, status.last_sync_at, status.last_error), (true, false, false, Some(T0), None));
}

#[test]
fn what_is_due_is_handed_over_once_and_a_waiting_change_is_seen_only_with_auto_sync_on() {
    let p = pair();
    let vm = repos();
    p.store.lock().expect("store").update_vault(&p.a, &json!({ "autoSync": true, "syncMinutes": 7 })).expect("updated");
    assert!(!vm.change_waits(&p.store));
    vm.schedule_pull(&p.store, &p.a, T0);
    assert!(!vm.change_waits(&p.store), "a pull is no change");
    vm.note_changed(&p.store, &p.a, T0);
    assert!(vm.change_waits(&p.store));
    p.store.lock().expect("store").update_vault(&p.a, &json!({ "autoSync": false })).expect("updated");
    assert!(!vm.change_waits(&p.store), "flush_all skips it too");
    p.store.lock().expect("store").update_vault(&p.a, &json!({ "autoSync": true })).expect("updated");
    let minutes = 7 * 60 * 1000;
    assert_eq!(vm.begin_due(&p.store, T0 + minutes), vec![(p.a.clone(), DueSync::Change), (p.a.clone(), DueSync::Interval)]);
    assert_eq!(vm.begin_due(&p.store, T0 + minutes), Vec::new());
    assert_eq!(vm.next_due(), Some(T0 + 2 * minutes), "the next pull is set as the interval starts");
    assert!(!vm.change_waits(&p.store));
    vm.scan_failed(&p.a, "no room");
    assert_eq!(vm.status_of(&p.a).last_error.as_deref(), Some("scan: no room"));
}

fn put(dir: &Path, rel: &str, text: &str) {
    let file = dir.join(rel);
    fs::create_dir_all(file.parent().expect("a parent")).expect("mkdir");
    fs::write(file, text).expect("write");
}

fn respell(dir: &Path, from: &str, to: &str) {
    fs::rename(dir.join(from), dir.join(to)).expect("rename");
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut open = vec![String::new()];
    while let Some(at) = open.pop() {
        for entry in fs::read_dir(dir.join(&at)).expect("a folder").map(|e| e.expect("an entry")) {
            let rel = format!("{at}{}", entry.file_name().to_string_lossy());
            if rel == ".git" {
                continue;
            }
            if entry.file_type().expect("a type").is_dir() {
                open.push(format!("{rel}/"));
            } else {
                found.push(rel);
            }
        }
    }
    found.sort();
    found
}

fn pushed_files(remote: &Path) -> Vec<String> {
    let mut names: Vec<String> = git(remote, &["-c", "core.quotePath=false", "ls-tree", "-r", "--name-only", "main"]).lines().map(str::to_owned).collect();
    names.sort();
    names
}

fn pair_with(notes: &[(&str, &str)]) -> Pair {
    let p = pair();
    for (rel, text) in notes {
        put(&p.a_dir, rel, text);
    }
    sync_both(&repos(), &p, 1);
    p
}

fn sync_both(vm: &VaultRepos, p: &Pair, rounds: i64) {
    for round in 0..rounds {
        for id in [&p.a, &p.b] {
            assert_eq!(vm.sync(&p.store, id, "test", T0 + 1000 * round), synced("test"), "{:?}", vm.status_of(id).last_error);
        }
    }
}

fn settles_on(p: &Pair, vm: &VaultRepos, names: &[&str]) {
    let sync = |id: &str| assert_eq!(vm.sync(&p.store, id, "test", T0), synced("test"), "{:?}", vm.status_of(id).last_error);
    for id in [&p.a, &p.b, &p.a] {
        sync(id);
    }
    let head = git(p.remote.path(), &["rev-parse", "main"]);
    sync(&p.b);
    assert_eq!(git(p.remote.path(), &["rev-parse", "main"]), head, "the syncs settle");
    assert_eq!(pushed_files(p.remote.path()), names);
    assert_eq!(files_in(&p.a_dir), names);
    assert_eq!(files_in(&p.b_dir), names);
}

#[test]
fn a_note_renamed_by_capitals_alone_reaches_the_other_computer() {
    let p = pair_with(&[("note.md", "one\n")]);
    let vm = repos();
    let id = p.store.lock().expect("store").find_by_path(&p.b_dir.join("note.md").to_string_lossy()).expect("the note").id.clone();
    respell(&p.a_dir, "note.md", "Note.md");
    assert_eq!(vm.sync(&p.store, &p.a, "test", T0), synced("test"));
    assert_eq!(pushed_files(p.remote.path()), ["Note.md", "Shared.md"], "one sync is enough");
    settles_on(&p, &vm, &["Note.md", "Shared.md"]);
    assert_eq!(read(&p.b_dir.join("Note.md")), "one\n");
    let store = p.store.lock().expect("store");
    let note = store.find_by_path(&p.b_dir.join("Note.md").to_string_lossy()).expect("the note");
    assert_eq!(note.id, id, "it is still the same note");
}

#[test]
fn a_folder_renamed_by_capitals_alone_takes_its_notes_along_on_the_other_computer() {
    let p = pair_with(&[("work/plan.md", "plan\n"), ("work/deep/list.md", "list\n"), ("workshop.md", "shop\n")]);
    respell(&p.a_dir, "work", "Work");
    respell(&p.a_dir, "Work/deep", "Work/Deep");
    settles_on(&p, &repos(), &["Shared.md", "Work/Deep/list.md", "Work/plan.md", "workshop.md"]);
    assert_eq!(read(&p.b_dir.join("Work").join("Deep").join("list.md")), "list\n");
}

#[test]
fn an_empty_folder_renamed_by_capitals_alone_leaves_nothing_to_commit() {
    let p = pair();
    let vm = repos();
    fs::create_dir(p.a_dir.join("later")).expect("mkdir");
    sync_both(&vm, &p, 1);
    respell(&p.a_dir, "later", "Later");
    settles_on(&p, &vm, &["Shared.md"]);
    assert_eq!(count(p.remote.path()), "1");
    assert!(fs::read_dir(&p.a_dir).expect("a folder").any(|e| e.expect("an entry").file_name() == "Later"));
}

#[test]
fn a_name_outside_ascii_renamed_by_capitals_alone_reaches_the_other_computer() {
    let p = pair_with(&[("école.md", "school\n"), ("été/plage.md", "beach\n")]);
    respell(&p.a_dir, "école.md", "École.md");
    respell(&p.a_dir, "été", "Été");
    settles_on(&p, &repos(), &["Shared.md", "École.md", "Été/plage.md"]);
    assert_eq!(read(&p.b_dir.join("École.md")), "school\n");
}

#[test]
fn a_rename_by_capitals_and_an_edit_travel_together() {
    let p = pair_with(&[("note.md", "one\ntwo\nthree\n"), ("école.md", "un\ndeux\ntrois\n")]);
    respell(&p.a_dir, "note.md", "Note.md");
    put(&p.a_dir, "Note.md", "one\ntwo\nthree\nfour\n");
    respell(&p.a_dir, "école.md", "École.md");
    put(&p.a_dir, "École.md", "un\ndeux\ntrois\nquatre\n");
    settles_on(&p, &repos(), &["Note.md", "Shared.md", "École.md"]);
    assert_eq!(read(&p.b_dir.join("Note.md")), "one\ntwo\nthree\nfour\n");
    assert_eq!(read(&p.b_dir.join("École.md")), "un\ndeux\ntrois\nquatre\n");
}

const LINES: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n";

#[test]
fn a_rename_by_capitals_elsewhere_meets_an_edit_of_the_same_note_here() {
    let p = pair_with(&[("note.md", LINES), ("work/plan.md", &LINES.replace("one", "plan"))]);
    let vm = repos();
    respell(&p.a_dir, "note.md", "Note.md");
    respell(&p.a_dir, "work", "Work");
    put(&p.a_dir, "Note.md", &LINES.replace("one", "ONE"));
    put(&p.b_dir, "note.md", &LINES.replace("eight", "EIGHT"));
    put(&p.b_dir, "work/plan.md", &LINES.replace("one", "plan").replace("eight", "PLAN"));
    settles_on(&p, &vm, &["Note.md", "Shared.md", "Work/plan.md"]);
    for dir in [&p.a_dir, &p.b_dir] {
        assert_eq!(read(&dir.join("Note.md")), LINES.replace("one", "ONE").replace("eight", "EIGHT"));
        assert_eq!(read(&dir.join("Work").join("plan.md")), LINES.replace("one", "plan").replace("eight", "PLAN"));
    }
}

#[test]
fn a_rename_by_capitals_here_meets_news_from_the_other_computer() {
    let p = pair_with(&[("école.md", LINES)]);
    respell(&p.b_dir, "école.md", "École.md");
    put(&p.a_dir, "école.md", &LINES.replace("one", "ONE"));
    put(&p.a_dir, "news.md", "news\n");
    settles_on(&p, &repos(), &["Shared.md", "news.md", "École.md"]);
    assert_eq!(read(&p.b_dir.join("École.md")), LINES.replace("one", "ONE"));
}

#[cfg(target_os = "linux")]
#[test]
fn two_notes_whose_names_differ_only_in_capitals_stay_two_where_the_disk_keeps_both() {
    let p = pair_with(&[("a.md", "lower\n")]);
    let vm = repos();
    put(&p.a_dir, "A.md", "upper\n");
    settles_on(&p, &vm, &["A.md", "Shared.md", "a.md"]);
    put(&p.b_dir, "a.md", "lower\nmore\n");
    settles_on(&p, &vm, &["A.md", "Shared.md", "a.md"]);
    for dir in [&p.a_dir, &p.b_dir] {
        assert_eq!((read(&dir.join("A.md")), read(&dir.join("a.md"))), ("upper\n".to_owned(), "lower\nmore\n".to_owned()));
    }
}

#[cfg(any(windows, target_os = "macos"))]
mod where_the_disk_ignores_capitals {
    use super::faulty_disk::{Faults, FaultyDisk};
    use super::*;
    use notes_core::store::NotePatch;
    use proptest::prelude::*;
    use proptest::test_runner::RngSeed;

    #[derive(Clone, Debug)]
    enum Act {
        RenameNote { note: usize, spelling: usize },
        RenameFolder { spelling: usize },
        Edit { note: usize },
        Add,
        Sync,
    }

    fn acts() -> impl Strategy<Value = Vec<(bool, Act)>> {
        let act = prop_oneof![
            3 => (0..3_usize, 0..3_usize).prop_map(|(note, spelling)| Act::RenameNote { note, spelling }),
            2 => (0..3_usize).prop_map(|spelling| Act::RenameFolder { spelling }),
            2 => (0..3_usize).prop_map(|note| Act::Edit { note }),
            1 => Just(Act::Add),
            2 => Just(Act::Sync),
        ];
        prop::collection::vec((any::<bool>(), act), 6..12)
    }

    fn spelled(dir: &Path, wanted: &str) -> String {
        files_in(dir).into_iter().find(|f| f.to_lowercase() == wanted.to_lowercase()).expect("the note")
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 2, max_shrink_iters: 0, rng_seed: RngSeed::Fixed(20_261_228), failure_persistence: None, ..ProptestConfig::default() })]
        #[test]
        fn renames_by_capitals_edits_and_new_notes_in_any_order_lose_and_double_nothing(acts in acts()) {
            const NOTES: [[&str; 3]; 3] = [["one.md", "One.md", "ONE.md"], ["work/été.md", "work/Été.md", "work/ÉTÉ.md"], ["work/two.md", "work/Two.md", "work/TWO.md"]];
            let p = pair_with(&[(NOTES[0][0], "top 0\nmiddle 0\nend 0\n"), (NOTES[1][0], "top 1\nmiddle 1\nend 1\n"), (NOTES[2][0], "top 2\nmiddle 2\nend 2\n")]);
            let vm = repos();
            let mut wanted: std::collections::BTreeMap<String, String> = [("shared.md".to_owned(), "shared\n".to_owned())].into();
            for (n, note) in NOTES.iter().enumerate() {
                wanted.insert(note[0].to_owned(), format!("top {n}\nmiddle {n}\nend {n}\n"));
            }
            for (step, (on_a, act)) in acts.iter().enumerate() {
                let (dir, id) = if *on_a { (&p.a_dir, &p.a) } else { (&p.b_dir, &p.b) };
                match act {
                    Act::RenameNote { note, spelling } => {
                        let now = spelled(dir, NOTES[*note][0]);
                        let leaf = NOTES[*note][*spelling].rsplit('/').next().expect("a name");
                        let to = now.rsplit_once('/').map_or_else(|| leaf.to_owned(), |(folder, _)| format!("{folder}/{leaf}"));
                        respell(dir, &now, &to);
                    }
                    Act::RenameFolder { spelling } => respell(dir, "work", ["work", "Work", "WORK"][*spelling]),
                    Act::Edit { note } => {
                        let (was, now) = if *on_a { (format!("top {note}"), format!("top {note} a")) } else { (format!("end {note}"), format!("end {note} b")) };
                        let file = dir.join(spelled(dir, NOTES[*note][0]));
                        fs::write(&file, read(&file).replace(&format!("{was}\n"), &format!("{now}\n"))).expect("write");
                        let text = wanted.get_mut(NOTES[*note][0]).expect("the note");
                        *text = text.replace(&format!("{was}\n"), &format!("{now}\n"));
                    }
                    Act::Add => {
                        put(dir, &format!("work/new {step}.md"), "new\n");
                        wanted.insert(format!("work/new {step}.md"), "new\n".to_owned());
                    }
                    Act::Sync => prop_assert_eq!(vm.sync(&p.store, id, "test", T0), synced("test")),
                }
            }
            sync_both(&vm, &p, 3);
            let names = pushed_files(p.remote.path());
            for dir in [&p.a_dir, &p.b_dir] {
                prop_assert_eq!(&files_in(dir), &names);
                let texts: std::collections::BTreeMap<String, String> = names.iter().map(|name| (name.to_lowercase(), read(&dir.join(name)))).collect();
                prop_assert_eq!(names.len(), wanted.len());
                prop_assert_eq!(&texts, &wanted);
            }
        }
    }

    #[test]
    fn an_edit_on_the_other_computer_keeps_the_new_capitals() {
        let p = pair_with(&[("note.md", "one\n"), ("work/plan.md", "plan\n")]);
        let vm = repos();
        respell(&p.a_dir, "note.md", "Note.md");
        respell(&p.a_dir, "work", "Work");
        sync_both(&vm, &p, 1);
        for (rel, text) in [("Note.md", "one\ntwo\n"), ("Work/plan.md", "plan\nmore\n")] {
            let mut store = p.store.lock().expect("store");
            let id = store.find_by_path(&p.b_dir.join(rel).to_string_lossy()).expect("the note").id.clone();
            store.update(&id, NotePatch { body: Some(text.to_owned()), ..NotePatch::default() }).expect("saved");
        }
        settles_on(&p, &vm, &["Note.md", "Shared.md", "Work/plan.md"]);
        assert_eq!(read(&p.a_dir.join("Note.md")), "one\ntwo\n");
        assert_eq!(read(&p.a_dir.join("Work").join("plan.md")), "plan\nmore\n");
    }

    #[test]
    fn a_tracked_note_that_is_now_ignored_stays_through_a_rename_by_capitals() {
        let p = pair_with(&[("note.md", "one\n")]);
        let vm = repos();
        put(&p.a_dir, ".gitignore", "note.md\nNote.md\n");
        sync_both(&vm, &p, 1);
        respell(&p.a_dir, "note.md", "Note.md");
        settles_on(&p, &vm, &[".gitignore", "Note.md", "Shared.md"]);
        assert_eq!(read(&p.b_dir.join("Note.md")), "one\n");
    }

    #[test]
    fn a_note_deleted_on_one_computer_stays_deleted_when_the_other_only_changed_its_capitals() {
        for (renames_first, folder_too) in [(true, false), (true, true), (false, false), (false, true)] {
            let p = pair_with(&[("note.md", LINES), ("work/plan.md", "plan\n")]);
            let (renaming, deleting) = if renames_first { (&p.a_dir, &p.b_dir) } else { (&p.b_dir, &p.a_dir) };
            respell(renaming, "note.md", "Note.md");
            fs::remove_file(deleting.join("note.md")).expect("delete");
            if folder_too {
                respell(&p.a_dir, "work", "Work");
            }
            settles_on(&p, &repos(), &["Shared.md", if folder_too { "Work/plan.md" } else { "work/plan.md" }]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_deleted_note_stays_deleted_when_the_whole_sync_runs_within_one_second() {
        let p = pair_with(&[("note.md", LINES)]);
        let holder = temp();
        let same_second = "export GIT_AUTHOR_DATE='1700000000 +0000' GIT_COMMITTER_DATE='1700000000 +0000'";
        let vm = VaultRepos::new(VaultReposOptions { git: git_after(holder.path(), same_second), ..VaultReposOptions::default() });
        fs::remove_file(p.a_dir.join("note.md")).expect("delete");
        respell(&p.b_dir, "note.md", "Note.md");
        settles_on(&p, &vm, &["Shared.md"]);
    }

    #[test]
    fn a_note_renamed_and_edited_on_one_computer_and_deleted_on_the_other_is_a_conflict_that_keeps_both_as_they_were() {
        let p = pair_with(&[("note.md", LINES)]);
        let vm = repos();
        fs::remove_file(p.a_dir.join("note.md")).expect("delete");
        assert_eq!(vm.sync(&p.store, &p.a, "test", T0), synced("test"));
        respell(&p.b_dir, "note.md", "Note.md");
        put(&p.b_dir, "Note.md", &LINES.replace("one", "ONE"));
        assert_eq!(vm.sync(&p.store, &p.b, "test", T0), SyncResult::Failed(CONFLICTING_CHANGES.to_owned()));
        assert_eq!(files_in(&p.b_dir), ["Note.md", "Shared.md"]);
        assert_eq!(read(&p.b_dir.join("Note.md")), LINES.replace("one", "ONE"));
        assert_eq!(pushed_files(p.remote.path()), ["Shared.md"]);
    }

    fn add_elsewhere(remote: &Path, notes: &[&str]) {
        let texts = temp();
        fs::write(texts.path().join("text"), "elsewhere\n").expect("write");
        let blob = git(remote, &["hash-object", "-w", "--no-filters", &texts.path().join("text").to_string_lossy()]);
        git(remote, &["read-tree", "main"]);
        for note in notes {
            git(remote, &["-c", "core.ignorecase=false", "update-index", "--add", "--cacheinfo", &format!("100644,{blob},{note}")]);
        }
        let tree = git(remote, &["write-tree"]);
        let commit = as_user(remote, &["commit-tree", &tree, "-p", "main", "-m", "elsewhere"]);
        git(remote, &["update-ref", "refs/heads/main", &commit]);
    }

    #[test]
    fn a_folder_the_repository_holds_under_two_spellings_becomes_one_while_more_notes_arrive() {
        let p = pair_with(&[("work/plan.md", "plan\n")]);
        let vm = repos();
        add_elsewhere(p.remote.path(), &["Work/a.md"]);
        assert_eq!(vm.sync(&p.store, &p.b, "test", T0), synced("test"));
        assert_eq!(pushed_files(p.remote.path()), ["Shared.md", "Work/a.md", "work/plan.md"]);
        add_elsewhere(p.remote.path(), &["Work/c.md"]);
        sync_both(&vm, &p, 1);
        let folder = pushed_files(p.remote.path())[1][..5].to_owned();
        settles_on(&p, &vm, &[&["Shared.md"][..], &["a.md", "c.md", "plan.md"].map(|name| format!("{folder}{name}")).each_ref().map(String::as_str)].concat());
    }

    #[test]
    fn a_folder_renamed_and_renamed_back_while_offline_takes_in_a_new_note() {
        let p = pair_with(&[("work/plan.md", "plan\n")]);
        for (from, to) in [("work", "Work"), ("Work", "work")] {
            git(&p.b_dir, &["mv", from, "between"]);
            git(&p.b_dir, &["mv", "between", to]);
            commit_all(&p.b_dir, to);
        }
        put(&p.a_dir, "work/new.md", "new\n");
        settles_on(&p, &repos(), &["Shared.md", "work/new.md", "work/plan.md"]);
    }

    #[test]
    fn a_rename_taken_back_before_it_was_committed_leaves_nothing_to_commit() {
        let p = pair_with(&[("note.md", "one\n")]);
        let pushed = count(p.remote.path());
        git(&p.a_dir, &["mv", "-f", "note.md", "Note.md"]);
        respell(&p.a_dir, "Note.md", "note.md");
        settles_on(&p, &repos(), &["Shared.md", "note.md"]);
        assert_eq!(count(p.remote.path()), pushed);
        assert_eq!(git(&p.a_dir, &["ls-files"]), "Shared.md\nnote.md");
    }

    #[test]
    fn a_new_note_joins_a_folder_that_was_renamed_by_capitals_elsewhere() {
        let p = pair_with(&[("work/plan.md", "plan\n")]);
        respell(&p.a_dir, "work", "Work");
        put(&p.b_dir, "work/new.md", "new\n");
        settles_on(&p, &repos(), &["Shared.md", "Work/new.md", "Work/plan.md"]);
    }

    #[test]
    fn one_folder_made_with_other_capitals_on_two_computers_settles_on_one_name() {
        let p = pair();
        put(&p.a_dir, "Work/a.md", "a\n");
        put(&p.b_dir, "work/b.md", "b\n");
        settles_on(&p, &repos(), &["Shared.md", "work/a.md", "work/b.md"]);
    }

    #[test]
    fn a_rename_to_two_spellings_settles_on_the_one_that_synced_last() {
        let p = pair_with(&[("note.md", LINES), ("école.md", "un\n"), ("work/plan.md", "plan\n")]);
        for (dir, note, school, folder, edit) in [(&p.a_dir, "Note.md", "École.md", "Work", ("one", "ONE")), (&p.b_dir, "NOTE.md", "ÉCOLE.md", "WORK", ("eight", "EIGHT"))] {
            respell(dir, "note.md", note);
            respell(dir, "école.md", school);
            respell(dir, "work", folder);
            put(dir, note, &LINES.replace(edit.0, edit.1));
        }
        settles_on(&p, &repos(), &["NOTE.md", "Shared.md", "WORK/plan.md", "ÉCOLE.md"]);
        assert_eq!(read(&p.a_dir.join("NOTE.md")), LINES.replace("one", "ONE").replace("eight", "EIGHT"));
    }

    #[test]
    fn versions_waiting_here_keep_their_author_and_message_when_a_rename_arrives() {
        let p = pair_with(&[("note.md", LINES)]);
        respell(&p.a_dir, "note.md", "Note.md");
        put(&p.b_dir, "note.md", &LINES.replace("one", "1"));
        commit_all(&p.b_dir, "first\n\nwith a body");
        put(&p.b_dir, "note.md", &LINES.replace("one", "1").replace("eight", "8"));
        commit_all(&p.b_dir, "second");
        settles_on(&p, &repos(), &["Note.md", "Shared.md"]);
        let log = git(p.remote.path(), &["log", "-2", "--format=%an|%s|%b"]);
        assert_eq!(log.lines().filter(|l| !l.is_empty()).collect::<Vec<_>>(), ["t|second|", "t|first|with a body"]);
        assert_eq!(read(&p.a_dir.join("Note.md")), LINES.replace("one", "1").replace("eight", "8"));
    }

    fn as_it_was(dir: &Path) -> (Vec<String>, String, String) {
        (files_in(dir), git(dir, &["rev-parse", "HEAD"]), git(dir, &["ls-files", "-s"]))
    }

    #[test]
    fn a_conflict_beside_a_rename_by_capitals_puts_names_and_texts_back() {
        let p = pair_with(&[("note.md", "one\n"), ("work/plan.md", "plan\n")]);
        let vm = repos();
        respell(&p.a_dir, "note.md", "Note.md");
        respell(&p.a_dir, "work", "Work");
        put(&p.a_dir, "Shared.md", "a side\n");
        assert_eq!(vm.sync(&p.store, &p.a, "test", T0), synced("test"));
        put(&p.b_dir, "Shared.md", "b side\n");
        commit_all(&p.b_dir, "b side");
        let before = as_it_was(&p.b_dir);
        assert_eq!(vm.sync(&p.store, &p.b, "test", T0), SyncResult::Failed(CONFLICTING_CHANGES.to_owned()));
        assert_eq!(as_it_was(&p.b_dir), before);
        assert_eq!(before.0, ["Shared.md", "note.md", "work/plan.md"]);
        assert_eq!(read(&p.b_dir.join("Shared.md")), "b side\n");
        let status = vm.status_of(&p.b);
        assert_eq!((status.dirty, status.conflict, status.syncing), (false, false, false));
        put(&p.b_dir, "Shared.md", "shared\n");
        commit_all(&p.b_dir, "give way");
        assert_eq!(as_user(&p.b_dir, &["reset", "-q", "--soft", "HEAD~2"]), "");
        settles_on(&p, &vm, &["Note.md", "Shared.md", "Work/plan.md"]);
    }

    #[test]
    fn a_name_the_disk_will_not_change_stops_the_pull_and_puts_the_others_back() {
        let p = pair_with(&[("note.md", "one\n"), ("work/plan.md", "plan\n")]);
        let faults = Arc::new(Faults::default());
        let vm = VaultRepos::new(VaultReposOptions { disk: Arc::new(FaultyDisk(Arc::clone(&faults))), ..VaultReposOptions::default() });
        respell(&p.a_dir, "note.md", "Note.md");
        respell(&p.a_dir, "work", "Work");
        assert_eq!(vm.sync(&p.store, &p.a, "test", T0), synced("test"));
        put(&p.b_dir, "mine.md", "mine\n");
        commit_all(&p.b_dir, "mine");
        let before = as_it_was(&p.b_dir);
        *faults.refused_moves.lock().expect("faults") = Some("Work");
        assert_eq!(vm.sync(&p.store, &p.b, "test", T0), SyncResult::Failed("EPERM: locked".to_owned()));
        assert_eq!(vm.status_of(&p.b).last_error.as_deref(), Some("pull: EPERM: locked"));
        assert_eq!(as_it_was(&p.b_dir), before);
        *faults.refused_moves.lock().expect("faults") = None;
        settles_on(&p, &vm, &["Note.md", "Shared.md", "Work/plan.md", "mine.md"]);
    }

    #[test]
    fn an_edit_made_during_the_sync_is_kept_when_a_rename_arrives() {
        let p = pair_with(&[("note.md", LINES)]);
        let (a_dir, b_dir) = (p.a_dir.clone(), p.b_dir.clone());
        let hooks = VaultHooks {
            before_push: Box::new(move |_, attempt| {
                if attempt == 0 && files_in(&a_dir).contains(&"note.md".to_owned()) {
                    git(&a_dir, &["mv", "-f", "note.md", "Note.md"]);
                    as_user(&a_dir, &["commit", "-qm", "rename"]);
                    git(&a_dir, &["push", "-q", "origin", "HEAD:main"]);
                    put(&b_dir, "note.md", &LINES.replace("one", "typing"));
                }
            }),
            ..VaultHooks::default()
        };
        let vm = VaultRepos::new(VaultReposOptions { hooks, ..VaultReposOptions::default() });
        put(&p.b_dir, "mine.md", "mine\n");
        assert_eq!(vm.sync(&p.store, &p.b, "test", T0), synced("test"));
        assert_eq!(files_in(&p.b_dir), ["Note.md", "Shared.md", "mine.md"]);
        assert_eq!(read(&p.b_dir.join("Note.md")), LINES.replace("one", "typing"));
        settles_on(&p, &repos(), &["Note.md", "Shared.md", "mine.md"]);
        assert_eq!(read(&p.a_dir.join("Note.md")), LINES.replace("one", "typing"));
    }
}

#[cfg(unix)]
fn git_after(dir: &Path, line: &str) -> Git {
    let script = dir.join("git-with-a-first-step");
    let written =
        Command::new("sh").args(["-c", "printf '%s\\n' '#!/bin/sh' \"$1\" 'exec git \"$@\"' > \"$0\" && chmod 755 \"$0\""]).arg(&script).arg(line).status().expect("sh runs");
    assert!(written.success());
    Git::at(script)
}

#[cfg(unix)]
#[test]
fn a_large_vault_where_nothing_was_renamed_pays_a_few_more_git_calls_per_sync() {
    let p = pair();
    for n in 0..3000 {
        put(&p.a_dir, &format!("folder {}/note {n}.md", n % 40), "text\n");
    }
    sync_both(&repos(), &p, 1);
    let holder = temp();
    let log = holder.path().join("calls");
    let vm = VaultRepos::new(VaultReposOptions { git: git_after(holder.path(), &format!("echo \"$*\" >> '{}'", log.display())), ..VaultReposOptions::default() });
    let calls_of_a_sync = |id: &str| {
        let _ = fs::remove_file(&log);
        assert_eq!(vm.sync(&p.store, id, "test", T0), synced("test"));
        read(&log)
    };
    let ignores_capitals = cfg!(target_os = "macos");
    let quiet = calls_of_a_sync(&p.b);
    assert_eq!(quiet.lines().count(), 15 + if ignores_capitals { 2 } else { 1 }, "{quiet}");
    put(&p.a_dir, "news.md", "news\n");
    assert_eq!(repos().sync(&p.store, &p.a, "test", T0), synced("test"));
    let with_news = calls_of_a_sync(&p.b);
    assert_eq!(with_news.lines().count(), 15 + if ignores_capitals { 7 } else { 1 }, "{with_news}");
}
