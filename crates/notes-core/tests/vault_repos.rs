use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use notes_core::store::{NoteInput, Store};
use notes_core::vault_repos::{
    CONFLICTING_CHANGES, DueSync, MERGE_IN_PROGRESS, NOT_A_REPOSITORY, NOT_A_URL, SyncResult, VaultHooks, VaultLibrary, VaultRepos, VaultReposOptions, VaultStatus,
};
use notes_core::version_timing::DEFAULT_TIMING;
use serde_json::json;
use tempfile::TempDir;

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
    git(holder.path(), &["clone", "-q", &bare.to_string_lossy(), "v"]);
    git(&dir, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    git(&dir, &["config", "core.autocrlf", "false"]);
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
