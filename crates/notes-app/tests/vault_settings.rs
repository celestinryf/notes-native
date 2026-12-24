use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext, Window, px, size};
use notes_app::background::Background;
use notes_app::data_folder::{Env, Os};
use notes_app::hotkey::Registrar;
use notes_app::library::{LIBRARY_FILE, OpenLibrary, open, open_read_only};
use notes_app::settings_dialog::SettingsDialog;
use notes_app::sidebar::View;
use notes_app::vault_settings::{CloneDialog, VaultPanel};
use notes_app::vaults::{
    Asked, Found, NEED_DEST, NEED_URL, NO_VAULTS, REMOVED, Remote, SYNCED, Snapshot, added_toast, apply, clone_dest, cloned_toast, describe_status, documents_dir, rescan_toast,
    status_is_error, sync_toast, taken_text, user_dirs_documents,
};
use notes_app::window::NotesWindow;
use notes_core::dates::Dates;
use notes_core::model::Vault;
use notes_core::store::{Store, VaultScan};
use notes_core::vault_repos::{CONFLICTING_CHANGES, NOT_A_URL, SyncResult, VaultLibrary, VaultStatus};
use proptest::prelude::*;
use serde_json::json;

const NOW: i64 = 1_797_724_800_000;
const PRIMARY: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

struct NoKeys;

impl Registrar for NoKeys {
    fn unregister_all(&mut self) {}

    fn register(&mut self, _: &str) -> bool {
        true
    }
}

fn temp() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("notes-vault-settings-").tempdir().expect("a scratch folder")
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(dir).output().expect("git runs");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn as_user(dir: &Path, args: &[&str]) {
    let all: Vec<&str> = ["-c", "user.name=t", "-c", "user.email=t@t"].iter().copied().chain(args.iter().copied()).collect();
    git(dir, &all);
}

fn commit_all(dir: &Path, message: &str) {
    as_user(dir, &["add", "-A"]);
    as_user(dir, &["commit", "-q", "-m", message]);
}

fn bare() -> tempfile::TempDir {
    let dir = temp();
    git(dir.path(), &["init", "-q", "--bare", "-b", "main", "."]);
    dir
}

fn clone_of(bare: &Path) -> (tempfile::TempDir, PathBuf) {
    let holder = temp();
    git(holder.path(), &["clone", "-q", &bare.to_string_lossy(), "v"]);
    let dir = holder.path().join("v");
    git(&dir, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    git(&dir, &["config", "core.autocrlf", "false"]);
    (holder, dir)
}

fn seeded_remote() -> tempfile::TempDir {
    let remote = bare();
    let (_seed, dir) = clone_of(remote.path());
    fs::write(dir.join("Start.md"), "start\n").expect("write");
    commit_all(&dir, "init");
    git(&dir, &["push", "-q", "-u", "origin", "main"]);
    remote
}

fn library_json() -> serde_json::Value {
    json!({
        "schemaVersion": 1,
        "settings": {},
        "folders": [],
        "vaults": [],
        "notes": [{ "id": "n1", "title": "First", "body": "Hello", "tags": [], "folderId": null, "pinned": false, "createdAt": NOW, "updatedAt": NOW }],
    })
}

struct Opened<'a> {
    cx: &'a mut VisualTestContext,
    view: Entity<NotesWindow>,
    _data: tempfile::TempDir,
}

fn start<'a>(cx: &'a mut TestAppContext, read_only: bool, vaults: &[(&Path, &str)]) -> Opened<'a> {
    let data = temp();
    fs::write(data.path().join(LIBRARY_FILE), library_json().to_string()).expect("the library is written");
    if read_only && !vaults.is_empty() {
        let mut store = Store::new(data.path()).load();
        for (path, remote) in vaults {
            store.add_vault(&json!({ "path": path.to_string_lossy(), "remote": remote })).expect("a vault");
        }
        store.flush().expect("the library is saved");
    }
    let opened: OpenLibrary = if read_only {
        open_read_only(data.path())
    } else {
        let mut opened = open(data.path(), false);
        assert!(opened.is_writable(), "the test library opens writable");
        let store = std::mem::replace(&mut opened.store, Store::new(data.path()));
        opened.store = store.with_clock(Arc::new(|| NOW));
        for (path, remote) in vaults {
            opened.store.add_vault(&json!({ "path": path.to_string_lossy(), "remote": remote })).expect("a vault");
        }
        opened
    };
    cx.update(|cx| {
        gpui_kit::init(cx);
        Background::install(Box::new(NoKeys), Rc::new(|_, _: &mut Window, _: &mut App| {}), true, cx);
    });
    let (view, cx) = cx.add_window_view(move |window, cx| NotesWindow::new(opened, window, cx));
    cx.simulate_resize(size(px(1280.0), px(800.0)));
    cx.run_until_parked();
    Opened { cx, view, _data: data }
}

fn settings(o: &mut Opened<'_>) -> Entity<SettingsDialog> {
    o.view.read_with(o.cx, |w, _| w.settings_dialog().clone())
}

fn panel(o: &mut Opened<'_>) -> Entity<VaultPanel> {
    let d = settings(o);
    d.read_with(o.cx, |d, _| d.vault_panel().clone())
}

fn clone_dialog(o: &mut Opened<'_>) -> Entity<CloneDialog> {
    let d = settings(o);
    d.read_with(o.cx, |d, _| d.clone_dialog().clone())
}

fn settings_open(o: &mut Opened<'_>) -> bool {
    let d = settings(o);
    d.read_with(o.cx, |d, _| d.is_open())
}

fn open_vaults(o: &mut Opened<'_>) {
    o.cx.simulate_keystrokes(&format!("{PRIMARY}-,"));
    o.cx.run_until_parked();
    assert!(settings_open(o), "Settings opens");
    click(o, "nav-set-vaults");
}

fn click(o: &mut Opened<'_>, selector: &'static str) {
    let at = o.cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn")).center();
    o.cx.simulate_click(at, Modifiers::none());
    o.cx.run_until_parked();
}

fn vaults(o: &mut Opened<'_>) -> Vec<Vault> {
    o.view.read_with(o.cx, |w, _| w.library().store.vaults().iter().filter(|v| !v.home).cloned().collect())
}

fn toast(o: &mut Opened<'_>) -> Option<String> {
    o.view.read_with(o.cx, |w, cx| w.toast().read(cx).message().map(str::to_owned))
}

fn note_at(o: &mut Opened<'_>, file: &Path) -> bool {
    let key = file.to_string_lossy().into_owned();
    o.view.read_with(o.cx, |w, _| w.library().store.find_by_path(&key).is_some())
}

fn status_line(o: &mut Opened<'_>, at: usize) -> String {
    let id = vaults(o)[at].id.clone();
    let p = panel(o);
    p.read_with(o.cx, |p, _| p.status_line(&id))
}

fn dates() -> Dates {
    Dates::system()
}

fn repo_status() -> VaultStatus {
    VaultStatus { is_repo: true, branch: "main".to_owned(), remote: "git@github.com:you/notes.git".to_owned(), ..VaultStatus::default() }
}

#[test]
fn a_plain_folder_reads_as_a_folder_with_no_git() {
    let plain = VaultStatus { dirty: true, ahead: 3, conflict: true, last_error: Some("x".to_owned()), ..VaultStatus::default() };
    assert_eq!(describe_status(&plain, NOW, &dates()), "Plain folder: notes mirror the files, no git. Add a remote URL to start syncing.");
}

#[test]
fn a_repository_names_its_branch_and_how_it_stands_with_the_remote() {
    let d = dates();
    assert_eq!(describe_status(&repo_status(), NOW, &d), "git on main · in sync with remote");
    let ahead = VaultStatus { ahead: 2, behind: 1, ..repo_status() };
    assert_eq!(describe_status(&ahead, NOW, &d), "git on main · 2 ahead, 1 behind");
    let local = VaultStatus { remote: String::new(), branch: String::new(), ..repo_status() };
    assert_eq!(describe_status(&local, NOW, &d), "git on ? · no remote (local history only)");
}

#[test]
fn every_flag_on_a_repository_adds_its_part_in_order() {
    let all = VaultStatus { dirty: true, syncing: true, last_sync_at: Some(NOW), conflict: true, last_error: Some("pull failed".to_owned()), ..repo_status() };
    let text = describe_status(&all, NOW, &dates());
    let parts: Vec<&str> = text.split(" · ").collect();
    assert_eq!(parts[..4], ["git on main", "in sync with remote", "uncommitted changes", "syncing…"]);
    assert!(parts[4].starts_with("last sync "), "{text}");
    assert_eq!(parts[5..], ["CONFLICT: resolve in the folder", "error: pull failed"]);
    assert!(status_is_error(&all));
    assert!(!status_is_error(&repo_status()));
}

proptest! {
    #![proptest_config(ProptestConfig { rng_seed: proptest::test_runner::RngSeed::Fixed(74), ..ProptestConfig::default() })]

    #[test]
    fn the_remote_part_says_ahead_and_behind_only_when_there_is_a_remote_and_a_difference(ahead in 0u64..50, behind in 0u64..50, remote in "[a-z]{0,6}", dirty: bool) {
        let s = VaultStatus { is_repo: true, branch: "main".to_owned(), remote: remote.clone(), ahead, behind, dirty, ..VaultStatus::default() };
        let text = describe_status(&s, NOW, &dates());
        let counted = text.contains(&format!("{ahead} ahead, {behind} behind"));
        prop_assert_eq!(counted, !remote.is_empty() && (ahead > 0 || behind > 0));
        prop_assert_eq!(text.contains("no remote (local history only)"), remote.is_empty());
        prop_assert_eq!(text.ends_with("uncommitted changes"), dirty);
    }

    #[test]
    fn a_plain_folder_reads_the_same_whatever_else_is_set(ahead in 0u64..9, dirty: bool, conflict: bool, branch in "[a-z]{0,5}") {
        let s = VaultStatus { is_repo: false, branch, ahead, dirty, conflict, ..VaultStatus::default() };
        prop_assert!(describe_status(&s, NOW, &dates()).starts_with("Plain folder"));
    }

    #[test]
    fn a_clone_lands_beside_its_parent_under_a_safe_name(name in "[A-Za-z0-9 ./:*?]{0,12}") {
        let parent = Path::new("parent");
        let (safe, dest) = clone_dest(parent, "https://github.com/you/notes.git", &name);
        prop_assert_eq!(dest.parent(), Some(parent));
        prop_assert!(!safe.is_empty());
        prop_assert!(!safe.contains(['/', '\\', ':', '*', '?']), "{}", safe);
    }
}

#[test]
fn the_toasts_use_notes_apps_words() {
    assert_eq!(sync_toast(&SyncResult::Synced { reason: "manual".to_owned() }), SYNCED);
    assert_eq!(sync_toast(&SyncResult::Skipped("not a git repository".to_owned())), "This vault is a plain folder (not a git repository). Add a remote in Settings to sync it.");
    assert_eq!(sync_toast(&SyncResult::Failed("boom".to_owned())), "Vault sync failed: boom");
    let scan = VaultScan { added: 2, updated: 1, removed: 3, ..VaultScan::default() };
    assert_eq!(rescan_toast(&scan), "Rescanned: +2 changed 1 removed 3");
    assert_eq!(added_toast("Work", &VaultStatus::default()), "Vault \"Work\" added");
    assert_eq!(added_toast("Work", &VaultStatus { remote: String::new(), ..repo_status() }), "Vault \"Work\" added (git repository, no remote)");
    assert_eq!(added_toast("Work", &repo_status()), "Vault \"Work\" added (git repository, syncing with git@github.com:you/notes.git)");
    assert_eq!(cloned_toast("notes"), "Cloned \"notes\". Changes will sync automatically.");
    assert_eq!(taken_text("notes"), "A folder named \"notes\" already exists there.");
}

#[test]
fn a_clone_is_named_from_the_url_unless_a_name_is_given() {
    let parent = Path::new("docs");
    assert_eq!(clone_dest(parent, "https://github.com/you/notes.git", ""), ("notes".to_owned(), parent.join("notes")));
    assert_eq!(clone_dest(parent, " git@github.com:you/journal.git ", "  Diary "), ("Diary".to_owned(), parent.join("Diary")));
}

fn found<'a>(env: Env<'a>, home: Option<&'a Path>, user_dirs: Option<&'a str>, known: Option<PathBuf>) -> Found<'a> {
    Found { env, home, user_dirs, known }
}

#[test]
fn clones_go_to_the_documents_folder_the_system_names() {
    let home = Path::new("/home/me");
    let none = |_: &str| None;
    let known = PathBuf::from("D:/OneDrive/Documents");
    assert_eq!(documents_dir(Os::Windows, found(&none, Some(home), None, Some(known.clone()))), Some(known.clone()), "Windows uses its Documents known folder");
    assert_eq!(documents_dir(Os::Windows, found(&none, Some(home), None, None)), Some(home.join("Documents")));
    assert_eq!(documents_dir(Os::MacOs, found(&none, Some(home), None, Some(known))), Some(home.join("Documents")));
    let dirs = "# written by xdg-user-dirs-update\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOCUMENTS_DIR=\"$HOME/Papers\"\n";
    assert_eq!(documents_dir(Os::Linux, found(&none, Some(home), Some(dirs), None)), Some(home.join("Papers")), "Linux reads user-dirs.dirs");
    let xdg = |name: &str| (name == "XDG_DOCUMENTS_DIR").then(|| "/data/docs".into());
    assert_eq!(documents_dir(Os::Linux, found(&xdg, Some(home), Some(dirs), None)), Some(PathBuf::from("/data/docs")), "the environment wins");
    assert_eq!(documents_dir(Os::Windows, found(&xdg, Some(home), None, None)), Some(home.join("Documents")), "only Linux reads the XDG folder");
    assert_eq!(documents_dir(Os::Linux, found(&none, None, None, None)), None);
}

#[test]
fn user_dirs_names_documents_only_when_it_is_a_real_folder_other_than_home() {
    let home = Path::new("/home/me");
    assert_eq!(user_dirs_documents("XDG_DOCUMENTS_DIR=\"/mnt/docs\"", Some(home)), Some(PathBuf::from("/mnt/docs")));
    assert_eq!(user_dirs_documents("XDG_DOCUMENTS_DIR=\"$HOME/\"", Some(home)), None, "a Documents dir set to home means none");
    assert_eq!(user_dirs_documents("XDG_DOCUMENTS_DIR=\"relative\"", Some(home)), None);
    assert_eq!(user_dirs_documents("XDG_MUSIC_DIR=\"$HOME/Music\"", Some(home)), None);
    assert_eq!(user_dirs_documents("XDG_DOCUMENTS_DIR=\"$HOME/Docs\"", None), None);
}

#[test]
fn a_snapshot_keeps_the_last_remote_asked_and_each_rescan_once() {
    let data = temp();
    let folder = temp();
    let mut store = Store::new(data.path()).load();
    let id = store.add_vault(&json!({ "path": folder.path().to_string_lossy() })).expect("a vault").id;
    let snap = Snapshot::of(&store);
    snap.set_remote(&id, "first");
    snap.set_remote(&id, "second");
    assert!(snap.rescan(&id).expect("recorded").is_none());
    assert!(snap.rescan(&id).expect("recorded").is_none());
    assert_eq!(snap.vault(&id).map(|v| v.remote), Some("second".to_owned()));
    let asked = snap.asked();
    assert_eq!(asked, Asked { remotes: vec![Remote { id: id.clone(), before: String::new(), after: "second".to_owned() }], rescans: vec![id.clone()] });
    fs::write(folder.path().join("New.md"), "new\n").expect("write");
    let applied = apply(&mut store, &asked).expect("applied");
    assert_eq!(store.get_vault(&id).map(|v| v.remote.clone()), Some("second".to_owned()));
    assert_eq!(applied.remotes, 1);
    assert_eq!(applied.scans.iter().map(|s| s.added).sum::<usize>(), 1);
    assert!(applied.changed());
    let again = apply(&mut store, &asked).expect("applied");
    assert_eq!(again.remotes, 0, "the remote is already there");
    assert!(!again.changed(), "a rescan that finds nothing new changes nothing");
    snap.set_remote("missing", "x");
    assert!(snap.vault("missing").is_none());
    assert!(apply(&mut store, &snap.asked()).is_ok(), "a remote for a vault that is gone is skipped");
}

#[test]
fn a_late_snapshot_does_not_put_back_a_remote_set_after_it_was_taken() {
    let data = temp();
    let folder = temp();
    let mut store = Store::new(data.path()).load();
    let id = store.add_vault(&json!({ "path": folder.path().to_string_lossy(), "remote": "old" })).expect("a vault").id;
    let early = Snapshot::of(&store);
    let late = Snapshot::of(&store);
    late.set_remote(&id, "new");
    apply(&mut store, &late.asked()).expect("applied");
    early.set_remote(&id, "old-origin");
    assert!(!apply(&mut store, &early.asked()).expect("applied").changed());
    assert_eq!(store.get_vault(&id).map(|v| v.remote.clone()), Some("new".to_owned()), "the stale snapshot is dropped");
}

#[gpui_kit::test]
fn the_vaults_section_says_when_there_are_none(cx: &mut TestAppContext) {
    let mut o = start(cx, false, &[]);
    open_vaults(&mut o);
    assert!(o.cx.debug_bounds("vault-empty").is_some(), "{NO_VAULTS}");
    assert!(o.cx.debug_bounds("vault-item-0").is_none());
}

#[gpui_kit::test]
fn adding_a_folder_lists_its_notes_and_shows_the_folder(cx: &mut TestAppContext) {
    let folder = temp();
    fs::write(folder.path().join("Inbox.md"), "# Inbox\n").expect("write");
    let mut o = start(cx, false, &[]);
    open_vaults(&mut o);
    click(&mut o, "vault-add");
    assert!(o.cx.did_prompt_for_paths(), "the native folder picker opens");
    let chosen = folder.path().to_path_buf();
    o.cx.simulate_path_prompt_response(move |options| {
        assert!(options.directories && !options.files && !options.multiple);
        Some(vec![chosen])
    });
    o.cx.run_until_parked();
    let added = vaults(&mut o);
    assert_eq!(added.len(), 1);
    assert!(note_at(&mut o, &folder.path().join("Inbox.md")), "the folder's notes are read in");
    let name = added[0].name.clone();
    assert_eq!(toast(&mut o), Some(added_toast(&name, &VaultStatus::default())));
    assert!(!settings_open(&mut o), "Settings closes to show the new folder");
    let root = o.view.read_with(o.cx, |w, _| w.library().store.vault_root_folder(&added[0].id).map(|f| f.id.clone())).expect("a root folder");
    let shown = o.view.read_with(o.cx, |w, cx| w.sidebar().read(cx).view().clone());
    assert_eq!(shown, View::Folder(root.clone()));
    let listed = o.view.read_with(o.cx, |w, cx| w.sidebar().read(cx).tree().find(&root).is_some());
    assert!(listed, "the sidebar lists the vault's folder");
}

#[gpui_kit::test]
fn a_folder_that_is_gone_or_a_cancelled_picker_adds_nothing(cx: &mut TestAppContext) {
    let mut o = start(cx, false, &[]);
    open_vaults(&mut o);
    click(&mut o, "vault-add");
    o.cx.simulate_path_prompt_response(|_| None);
    o.cx.run_until_parked();
    assert!(vaults(&mut o).is_empty());
    assert!(settings_open(&mut o));
    click(&mut o, "vault-add");
    let missing = temp().path().join("nowhere");
    let shown = missing.to_string_lossy().into_owned();
    o.cx.simulate_path_prompt_response(move |_| Some(vec![missing]));
    o.cx.run_until_parked();
    assert!(vaults(&mut o).is_empty());
    assert_eq!(toast(&mut o), Some(format!("Could not add vault: Folder not found: {shown}")));
    assert!(settings_open(&mut o), "Settings stays open after a failed add");
}

#[gpui_kit::test]
fn removing_a_vault_asks_first_and_keeps_the_files(cx: &mut TestAppContext) {
    let folder = temp();
    fs::write(folder.path().join("Keep.md"), "keep\n").expect("write");
    let mut o = start(cx, false, &[(folder.path(), "")]);
    open_vaults(&mut o);
    assert!(o.cx.debug_bounds("vault-item-0").is_some());
    click(&mut o, "vault-remove-0");
    assert!(o.cx.has_pending_prompt(), "removing asks first");
    o.cx.simulate_prompt_answer("Cancel");
    o.cx.run_until_parked();
    assert_eq!(vaults(&mut o).len(), 1, "Cancel keeps the vault");
    click(&mut o, "vault-remove-0");
    o.cx.simulate_prompt_answer("Remove");
    o.cx.run_until_parked();
    assert!(vaults(&mut o).is_empty());
    assert!(folder.path().join("Keep.md").exists(), "the files stay on disk");
    assert_eq!(toast(&mut o), Some(REMOVED.to_owned()));
    assert!(o.cx.debug_bounds("vault-empty").is_some());
}

#[gpui_kit::test]
fn rescan_reads_new_changed_and_removed_files_and_reports_the_counts(cx: &mut TestAppContext) {
    let folder = temp();
    fs::write(folder.path().join("Old.md"), "old\n").expect("write");
    fs::write(folder.path().join("Gone.md"), "gone\n").expect("write");
    let mut o = start(cx, false, &[(folder.path(), "")]);
    open_vaults(&mut o);
    click(&mut o, "vault-rescan-0");
    assert_eq!(toast(&mut o), Some("Rescanned: +2 changed 0 removed 0".to_owned()));
    fs::write(folder.path().join("New.md"), "new\n").expect("write");
    fs::write(folder.path().join("Old.md"), "old, edited later\n").expect("write");
    fs::remove_file(folder.path().join("Gone.md")).expect("remove");
    click(&mut o, "vault-rescan-0");
    assert_eq!(toast(&mut o), Some("Rescanned: +1 changed 1 removed 1".to_owned()));
    assert!(note_at(&mut o, &folder.path().join("New.md")));
    assert!(!note_at(&mut o, &folder.path().join("Gone.md")));
    let all = o.view.read_with(o.cx, |w, cx| w.sidebar().read(cx).counts().all);
    assert_eq!(all, 3, "the sidebar counts follow the rescan");
}

#[gpui_kit::test]
fn auto_sync_and_the_remote_are_stored_on_the_vault(cx: &mut TestAppContext) {
    let folder = temp();
    let remote = seeded_remote();
    let url = remote.path().to_string_lossy().into_owned();
    let mut o = start(cx, false, &[(folder.path(), "")]);
    open_vaults(&mut o);
    let before = vaults(&mut o)[0].auto_sync;
    click(&mut o, "vault-auto-0");
    assert_eq!(vaults(&mut o)[0].auto_sync, !before);
    click(&mut o, "vault-auto-0");
    assert_eq!(vaults(&mut o)[0].auto_sync, before);
    let id = vaults(&mut o)[0].id.clone();
    let p = panel(&mut o);
    o.cx.update(|window, cx| p.update(cx, |p, cx| p.type_remote(&id, "--upload-pack=evil", window, cx)));
    o.cx.run_until_parked();
    assert_eq!(toast(&mut o), Some(NOT_A_URL.to_owned()));
    assert_eq!(vaults(&mut o)[0].remote, "", "an option-looking remote is refused");
    o.cx.update(|window, cx| p.update(cx, |p, cx| p.type_remote(&id, &url, window, cx)));
    o.cx.run_until_parked();
    assert_eq!(vaults(&mut o)[0].remote, url);
    assert_eq!(git(folder.path(), &["remote", "get-url", "origin"]), url, "the folder became a repository with that remote");
    assert!(status_line(&mut o, 0).starts_with("git on "), "{}", status_line(&mut o, 0));
}

#[gpui_kit::test]
fn sync_now_reports_a_conflict_in_notes_apps_words_and_keeps_the_local_file(cx: &mut TestAppContext) {
    let remote = seeded_remote();
    let url = remote.path().to_string_lossy().into_owned();
    let (_a, a_dir) = clone_of(remote.path());
    let mut o = start(cx, false, &[(&a_dir, &url)]);
    open_vaults(&mut o);
    fs::write(a_dir.join("Local.md"), "local\n").expect("write");
    click(&mut o, "vault-sync-0");
    assert_eq!(toast(&mut o), Some(SYNCED.to_owned()));
    assert!(note_at(&mut o, &a_dir.join("Local.md")));
    let (_b, b_dir) = clone_of(remote.path());
    fs::write(b_dir.join("Start.md"), "b version\n").expect("write");
    commit_all(&b_dir, "b");
    git(&b_dir, &["push", "-q"]);
    fs::write(a_dir.join("Start.md"), "a version\n").expect("write");
    click(&mut o, "vault-sync-0");
    assert_eq!(toast(&mut o), Some(format!("Vault sync failed: {CONFLICTING_CHANGES}")));
    assert_eq!(fs::read_to_string(a_dir.join("Start.md")).expect("read").replace("\r\n", "\n"), "a version\n");
    let line = status_line(&mut o, 0);
    assert!(line.contains(&format!("error: pull: {CONFLICTING_CHANGES}")), "{line}");
}

#[gpui_kit::test]
fn sync_now_on_a_plain_folder_says_to_add_a_remote(cx: &mut TestAppContext) {
    let folder = temp();
    let mut o = start(cx, false, &[(folder.path(), "")]);
    open_vaults(&mut o);
    click(&mut o, "vault-sync-0");
    let said = toast(&mut o).expect("a toast");
    assert!(said.starts_with("This vault is a plain folder (") && said.ends_with("). Add a remote in Settings to sync it."), "{said}");
}

#[gpui_kit::test]
fn open_folder_opens_the_vault_in_the_file_manager(cx: &mut TestAppContext) {
    let folder = temp();
    let mut o = start(cx, false, &[(folder.path(), "")]);
    open_vaults(&mut o);
    click(&mut o, "vault-open-0");
    let path = vaults(&mut o)[0].path.clone();
    assert_eq!(o.cx.opened_path(), Some(PathBuf::from(path)));
}

#[gpui_kit::test]
fn a_read_only_library_lists_vaults_but_changes_nothing(cx: &mut TestAppContext) {
    let folder = temp();
    let mut o = start(cx, true, &[(folder.path(), "")]);
    open_vaults(&mut o);
    assert!(o.cx.debug_bounds("vault-item-0").is_some());
    click(&mut o, "vault-remove-0");
    assert!(!o.cx.has_pending_prompt());
    click(&mut o, "vault-add");
    assert!(!o.cx.did_prompt_for_paths());
    let before = vaults(&mut o)[0].auto_sync;
    click(&mut o, "vault-auto-0");
    assert_eq!(vaults(&mut o)[0].auto_sync, before);
    click(&mut o, "vault-clone");
    let c = clone_dialog(&mut o);
    assert!(!c.read_with(o.cx, |c, _| c.is_open()));
    click(&mut o, "vault-open-0");
    assert!(o.cx.opened_path().is_some(), "opening the folder still works");
}

fn open_clone(o: &mut Opened<'_>) -> Entity<CloneDialog> {
    open_vaults(o);
    click(o, "vault-clone");
    let c = clone_dialog(o);
    assert!(c.read_with(o.cx, |c, _| c.is_open()), "the clone dialog opens");
    assert!(o.cx.debug_bounds("clone-dialog").is_some());
    c
}

fn fill(o: &mut Opened<'_>, c: &Entity<CloneDialog>, url: &str, dest: &str, name: &str) {
    o.cx.update(|window, cx| c.update(cx, |c, cx| c.set_fields(url, dest, name, window, cx)));
    o.cx.run_until_parked();
}

fn clone_error(o: &mut Opened<'_>, c: &Entity<CloneDialog>) -> String {
    c.read_with(o.cx, |c, _| c.error().to_owned())
}

#[gpui_kit::test]
fn cloning_checks_the_url_the_place_and_the_name_first(cx: &mut TestAppContext) {
    let parent = temp();
    fs::create_dir_all(parent.path().join("notes")).expect("mkdir");
    let mut o = start(cx, false, &[]);
    let c = open_clone(&mut o);
    let dest = parent.path().to_string_lossy().into_owned();
    fill(&mut o, &c, "", &dest, "");
    click(&mut o, "clone-submit");
    assert_eq!(clone_error(&mut o, &c), NEED_URL);
    fill(&mut o, &c, "https://github.com/you/notes.git", "", "");
    click(&mut o, "clone-submit");
    assert_eq!(clone_error(&mut o, &c), NEED_DEST);
    fill(&mut o, &c, "https://github.com/you/notes.git", &dest, "");
    click(&mut o, "clone-submit");
    assert_eq!(clone_error(&mut o, &c), taken_text("notes"));
    assert!(vaults(&mut o).is_empty());
    click(&mut o, "clone-cancel");
    assert!(!c.read_with(o.cx, |c, _| c.is_open()));
    assert!(settings_open(&mut o), "Cancel goes back to Settings");
}

#[gpui_kit::test]
fn choose_picks_where_to_clone_with_the_folder_picker(cx: &mut TestAppContext) {
    let parent = temp();
    let mut o = start(cx, false, &[]);
    let c = open_clone(&mut o);
    click(&mut o, "clone-choose");
    let chosen = parent.path().to_path_buf();
    o.cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
    o.cx.run_until_parked();
    assert_eq!(c.read_with(o.cx, |c, _| c.dest().to_owned()), parent.path().to_string_lossy());
}

#[gpui_kit::test]
fn a_clone_adds_a_vault_that_syncs_with_its_source_and_shows_it(cx: &mut TestAppContext) {
    let remote = seeded_remote();
    let url = remote.path().to_string_lossy().into_owned();
    let parent = temp();
    let mut o = start(cx, false, &[]);
    let c = open_clone(&mut o);
    fill(&mut o, &c, &url, &parent.path().to_string_lossy(), "Diary");
    click(&mut o, "clone-submit");
    o.cx.run_until_parked();
    let added = vaults(&mut o);
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].name, "Diary");
    assert_eq!(added[0].remote, url);
    assert!(note_at(&mut o, &parent.path().join("Diary").join("Start.md")));
    assert_eq!(toast(&mut o), Some(cloned_toast("Diary")));
    assert!(!c.read_with(o.cx, |c, _| c.is_open()));
    assert!(!settings_open(&mut o), "Settings closes to show the cloned folder");
    let root = o.view.read_with(o.cx, |w, _| w.library().store.vault_root_folder(&added[0].id).map(|f| f.id.clone())).expect("a root folder");
    let shown = o.view.read_with(o.cx, |w, cx| w.sidebar().read(cx).view().clone());
    assert_eq!(shown, View::Folder(root));
}

#[gpui_kit::test]
fn a_failed_clone_says_why_and_leaves_the_dialog_open(cx: &mut TestAppContext) {
    let parent = temp();
    let missing = temp().path().join("no-such-repo.git");
    let mut o = start(cx, false, &[]);
    let c = open_clone(&mut o);
    fill(&mut o, &c, &missing.to_string_lossy(), &parent.path().to_string_lossy(), "");
    click(&mut o, "clone-submit");
    o.cx.run_until_parked();
    let error = clone_error(&mut o, &c);
    assert!(!error.is_empty() && error != "Cloning…", "{error}");
    assert!(c.read_with(o.cx, |c, _| c.is_open() && !c.is_busy()));
    assert!(vaults(&mut o).is_empty());
    assert!(!parent.path().join("no-such-repo").exists());
}

#[gpui_kit::test]
fn escape_closes_the_clone_dialog_and_leaves_settings_open(cx: &mut TestAppContext) {
    let mut o = start(cx, false, &[]);
    let c = open_clone(&mut o);
    o.cx.simulate_keystrokes("escape");
    o.cx.run_until_parked();
    assert!(!c.read_with(o.cx, |c, _| c.is_open()));
    assert!(settings_open(&mut o));
}

#[gpui_kit::test]
fn a_read_only_library_never_writes_the_remote_git_reports(cx: &mut TestAppContext) {
    let remote = seeded_remote();
    let (_a, a_dir) = clone_of(remote.path());
    let mut o = start(cx, true, &[(&a_dir, "")]);
    open_vaults(&mut o);
    assert_eq!(toast(&mut o), None, "opening Settings shows no refused write");
    assert_eq!(vaults(&mut o)[0].remote, "");
    click(&mut o, "vault-sync-0");
    click(&mut o, "vault-rescan-0");
    assert_eq!(toast(&mut o), None, "Sync now and Rescan do nothing read-only");
    let id = vaults(&mut o)[0].id.clone();
    let p = panel(&mut o);
    o.cx.update(|window, cx| p.update(cx, |p, cx| p.type_remote(&id, "https://example.com/x.git", window, cx)));
    o.cx.run_until_parked();
    assert_eq!(vaults(&mut o)[0].remote, "");
    let shown = p.read_with(o.cx, |p, cx| p.remote_input(&id).map(|i| i.read(cx).value().to_string()));
    assert_eq!(shown.as_deref(), Some(remote.path().to_string_lossy().as_ref()), "the field goes back to what git has");
}

#[gpui_kit::test]
fn a_git_folder_added_with_no_remote_takes_the_remote_git_has(cx: &mut TestAppContext) {
    let remote = seeded_remote();
    let (_a, a_dir) = clone_of(remote.path());
    let mut o = start(cx, false, &[(&a_dir, "")]);
    open_vaults(&mut o);
    assert_eq!(vaults(&mut o)[0].remote, remote.path().to_string_lossy());
}

#[gpui_kit::test]
fn pressing_enter_in_the_remote_field_stores_it_and_clearing_it_detaches_origin(cx: &mut TestAppContext) {
    let folder = temp();
    let mut o = start(cx, false, &[(folder.path(), "")]);
    open_vaults(&mut o);
    click(&mut o, "vault-remote-0");
    o.cx.simulate_input("https://example.com/notes.git");
    o.cx.simulate_keystrokes("enter");
    o.cx.run_until_parked();
    assert_eq!(vaults(&mut o)[0].remote, "https://example.com/notes.git");
    assert_eq!(git(folder.path(), &["remote", "get-url", "origin"]), "https://example.com/notes.git");
    let id = vaults(&mut o)[0].id.clone();
    let p = panel(&mut o);
    o.cx.update(|window, cx| p.update(cx, |p, cx| p.type_remote(&id, "", window, cx)));
    o.cx.run_until_parked();
    assert_eq!(vaults(&mut o)[0].remote, "");
    assert_eq!(git(folder.path(), &["remote"]), "", "origin is gone, so nothing is pushed any more");
}

#[gpui_kit::test]
fn the_vault_toast_is_the_last_word_when_settings_saves_on_the_way_out(cx: &mut TestAppContext) {
    let folder = temp();
    let mut o = start(cx, false, &[]);
    open_vaults(&mut o);
    click(&mut o, "nav-set-general");
    click(&mut o, "hide-sidebar");
    click(&mut o, "nav-set-vaults");
    click(&mut o, "vault-add");
    let chosen = folder.path().to_path_buf();
    o.cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
    o.cx.run_until_parked();
    assert!(!settings_open(&mut o));
    let saved = o.view.read_with(o.cx, |w, _| w.library().store.settings().sidebar_collapsed);
    assert!(saved, "the changed setting was saved on the way out");
    let name = vaults(&mut o)[0].name.clone();
    assert_eq!(toast(&mut o), Some(added_toast(&name, &VaultStatus::default())));
}

#[gpui_kit::test]
fn removing_a_vault_saves_the_typing_in_its_open_note_first(cx: &mut TestAppContext) {
    let folder = temp();
    let file = folder.path().join("Draft.md");
    fs::write(&file, "draft\n").expect("write");
    let mut o = start(cx, false, &[(folder.path(), "")]);
    open_vaults(&mut o);
    click(&mut o, "vault-rescan-0");
    click(&mut o, "settings-cancel");
    let key = file.to_string_lossy().into_owned();
    let id = o.view.read_with(o.cx, |w, _| w.library().store.find_by_path(&key).map(|n| n.id.clone())).expect("the note");
    o.view.update_in(o.cx, |w, window, cx| w.open_note(&id, false, window, cx));
    o.cx.run_until_parked();
    let live = o.view.read_with(o.cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note opens to edit");
    live.update(o.cx, |live, cx| live.type_text(" kept", cx));
    open_vaults(&mut o);
    click(&mut o, "vault-remove-0");
    o.cx.simulate_prompt_answer("Remove");
    o.cx.run_until_parked();
    assert!(vaults(&mut o).is_empty());
    assert!(fs::read_to_string(&file).expect("read").contains("kept"), "the typed text reached the file");
}

#[gpui_kit::test]
fn a_clone_into_a_folder_inside_another_vault_is_refused_and_cleaned_up(cx: &mut TestAppContext) {
    let remote = seeded_remote();
    let outer = temp();
    let mut o = start(cx, false, &[(outer.path(), "")]);
    let c = open_clone(&mut o);
    fill(&mut o, &c, &remote.path().to_string_lossy(), &outer.path().to_string_lossy(), "inner");
    click(&mut o, "clone-submit");
    o.cx.run_until_parked();
    let error = clone_error(&mut o, &c);
    assert!(!error.is_empty() && error != "Cloning…", "{error}");
    assert!(c.read_with(o.cx, |c, _| c.is_open() && !c.is_busy()));
    assert_eq!(vaults(&mut o).len(), 1);
    assert!(!outer.path().join("inner").exists(), "the cloned folder is taken away again");
}

#[gpui_kit::test]
fn a_clone_cancelled_while_it_runs_is_still_added_but_leaves_settings_where_it_is(cx: &mut TestAppContext) {
    let remote = seeded_remote();
    let parent = temp();
    let mut o = start(cx, false, &[]);
    let c = open_clone(&mut o);
    fill(&mut o, &c, &remote.path().to_string_lossy(), &parent.path().to_string_lossy(), "Late");
    o.cx.update(|window, cx| {
        c.update(cx, |c, cx| {
            c.submit(window, cx);
            c.close(cx);
        });
    });
    o.cx.run_until_parked();
    assert_eq!(vaults(&mut o).len(), 1, "the finished clone is kept");
    assert_eq!(toast(&mut o), Some(cloned_toast("Late")));
    assert!(settings_open(&mut o), "Settings is not closed under the person");
    assert!(!c.read_with(o.cx, |c, _| c.is_open()));
}

#[gpui_kit::test]
fn a_clone_that_fails_after_the_dialog_closed_says_so_in_a_toast(cx: &mut TestAppContext) {
    let parent = temp();
    let missing = temp().path().join("no-such-repo.git");
    let mut o = start(cx, false, &[]);
    let c = open_clone(&mut o);
    fill(&mut o, &c, &missing.to_string_lossy(), &parent.path().to_string_lossy(), "");
    o.cx.update(|window, cx| {
        c.update(cx, |c, cx| {
            c.submit(window, cx);
            c.close(cx);
        });
    });
    o.cx.run_until_parked();
    assert!(toast(&mut o).is_some_and(|t| !t.is_empty()), "the failure is not lost");
    assert!(vaults(&mut o).is_empty());
}

#[gpui_kit::test]
fn a_clone_that_finishes_after_settings_closed_leaves_the_caret_in_the_note(cx: &mut TestAppContext) {
    let remote = seeded_remote();
    let parent = temp();
    let mut o = start(cx, false, &[]);
    o.view.update_in(o.cx, |w, window, cx| w.open_note("n1", false, window, cx));
    o.cx.run_until_parked();
    let c = open_clone(&mut o);
    fill(&mut o, &c, &remote.path().to_string_lossy(), &parent.path().to_string_lossy(), "Later");
    o.cx.update(|window, cx| {
        c.update(cx, |c, cx| {
            c.submit(window, cx);
            c.close(cx);
        });
    });
    let d = settings(&mut o);
    o.cx.update(|window, cx| d.update(cx, |d, cx| d.request_close(window, cx)));
    o.cx.run_until_parked();
    assert!(!settings_open(&mut o));
    assert_eq!(vaults(&mut o).len(), 1);
    let live = o.view.read_with(o.cx, |w, cx| w.note_view().read(cx).live_note().cloned()).expect("the note is open");
    assert!(o.cx.update(|window, cx| live.read(cx).focus_handle(cx).is_focused(window)), "the late clone does not take the caret");
}
