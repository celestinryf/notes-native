use std::cell::Cell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, SystemTime};

use icu_normalizer::ComposingNormalizerBorrowed;
use notes_core::disk::RealDisk;
use notes_core::files::is_recycle_bin_path;
use notes_core::recycle_bin::{
    Bin, BinHost, BinRecord, Recycled, SystemBin, bin_reachable, bin_record_of, find_in_mac_trash, mac_trash_dir, read_bin_record, recycle, remove_from_bin, restore_from_bin,
    sends_to_bin, system_bin_of,
};
use proptest::prelude::*;
use tempfile::TempDir;

#[path = "support/library.rs"]
mod library;

#[path = "recycle_bin/store.rs"]
mod store;

#[path = "recycle_bin/real_os.rs"]
mod real_os;

fn s(path: impl AsRef<Path>) -> String {
    path.as_ref().to_string_lossy().into_owned()
}

struct MacSetup {
    root: TempDir,
    trash: PathBuf,
    vault: PathBuf,
    host: BinHost,
}

fn mac_setup() -> MacSetup {
    let root = tempfile::Builder::new().prefix("notes-mac-trash-").tempdir().expect("a temp dir");
    let home = root.path().join("home");
    let trash = home.join(".Trash");
    let vault = home.join("Notes");
    fs::create_dir_all(&trash).expect("trash");
    fs::create_dir_all(&vault).expect("vault");
    let host = BinHost { platform: "darwin", home: s(&home), uid: 501 };
    MacSetup { root, trash, vault, host }
}

fn at(iso: &str) -> SystemTime {
    let stamp: jiff::Timestamp = iso.parse().expect("a time");
    SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(stamp.as_millisecond()).expect("after 1970"))
}

fn write(file: PathBuf, text: &str, mtime: Option<SystemTime>) -> PathBuf {
    fs::write(&file, text).expect("write");
    if let Some(mtime) = mtime {
        fs::OpenOptions::new().write(true).open(&file).expect("open").set_modified(mtime).expect("mtime");
    }
    file
}

fn move_into(dir: &Path, name: Option<&str>) -> impl FnOnce(&Path) -> io::Result<()> {
    let dir = dir.to_path_buf();
    let name = name.map(str::to_owned);
    move |p: &Path| fs::rename(p, dir.join(name.unwrap_or_else(|| p.file_name().expect("name").to_string_lossy().into_owned())))
}

fn same_path(found: Option<String>, expected: &Path) {
    assert_eq!(found.as_deref().map(Path::new), Some(expected));
}

#[test]
fn system_bin_of_the_recycle_bin_on_windows_the_trash_on_a_mac_none_elsewhere() {
    assert_eq!(system_bin_of("win32"), Some("Recycle Bin"));
    assert_eq!(system_bin_of("Win32"), Some("Recycle Bin"));
    assert_eq!(system_bin_of("darwin"), Some("Trash"));
    assert_eq!(system_bin_of("MacIntel"), Some("Trash"));
    assert_eq!(system_bin_of("linux"), None);
    assert_eq!(system_bin_of("Linux x86_64"), None);
    assert_eq!(system_bin_of(""), None);
}

#[test]
fn is_recycle_bin_path_knows_the_recycle_bin_and_the_macos_trash_of_the_home_and_of_other_volumes() {
    assert!(is_recycle_bin_path("C:\\$Recycle.Bin\\S-1-5\\$RAB12.md"));
    assert!(is_recycle_bin_path("d:/$recycle.bin/S-1/$R1.md"));
    assert!(is_recycle_bin_path("/Users/ana/.Trash/Plan.md"));
    assert!(is_recycle_bin_path("/Volumes/Work/.Trashes/501/Plan 2.md"));
}

#[test]
fn is_recycle_bin_path_is_false_for_notes_own_trash_a_deeper_path_a_lookalike_and_nothing() {
    for p in [
        "/Users/ana/Notes/.trash/Plan.md",
        "/Users/ana/.Trash/folder/Plan.md",
        "/Users/ana/.Trashy/Plan.md",
        "/Volumes/Work/.Trashes/abc/Plan.md",
        "C:\\Notes\\Plan.md",
        "C:\\Notes\\$Recycle.Bin\\x.md",
        "",
    ] {
        assert!(!is_recycle_bin_path(p), "{p}");
    }
}

#[test]
fn mac_trash_dir_the_home_trash_for_files_on_the_start_up_disk_the_volumes_own_trash_for_others() {
    let host = BinHost { platform: "darwin", home: "/Users/ana".to_owned(), uid: 501 };
    assert_eq!(mac_trash_dir("/Users/ana/Notes/Plan.md", &host), "/Users/ana/.Trash");
    assert_eq!(mac_trash_dir("/Volumes/Work/Notes/Plan.md", &host), "/Volumes/Work/.Trashes/501");
    assert_eq!(mac_trash_dir("/Volumes/Work", &host), "/Volumes/Work/.Trashes/501");
}

#[test]
fn bin_record_of_names_the_windows_i_record_of_an_r_file_and_nothing_for_a_mac_trash_file() {
    let in_bin = |name: &str| s(Path::new("C:\\$Recycle.Bin\\S-1").join(name));
    assert_eq!(bin_record_of(&in_bin("$RAB12.md")), Some(in_bin("$IAB12.md")));
    assert_eq!(bin_record_of("/Users/ana/.Trash/Plan.md"), None);
    assert_eq!(bin_record_of("/Users/ana/.Trash/$Plan.md"), None);
    assert_eq!(bin_record_of("/Users/ana/.Trash/$Rent.md"), None, "a Mac file named like a Windows bin file has no record");
    assert_eq!(bin_record_of(&s(Path::new("C:\\Notes").join("$Rent.md"))), None, "outside the Recycle Bin a $R name is just a name");
}

#[test]
fn recycle_on_a_mac_the_file_goes_to_the_trash_and_notes_knows_where_it_landed() {
    let m = mac_setup();
    let file = write(m.vault.join("Plan.md"), "plan text", Some(at("2026-12-01T10:00:00Z")));
    let result = recycle(&s(&file), move_into(&m.trash, None), &m.host);
    let Recycled::Sent { from, bin_path } = result else { panic!("not recycled: {result:?}") };
    assert_eq!(from, s(&file));
    same_path(bin_path, &m.trash.join("Plan.md"));
    assert!(!file.exists());
}

#[test]
fn recycle_on_a_mac_finds_the_file_when_the_trash_renamed_it_and_not_an_older_file_of_the_same_name() {
    let m = mac_setup();
    write(m.trash.join("Plan.md"), "an older plan", Some(at("2025-01-01T00:00:00Z")));
    let file = write(m.vault.join("Plan.md"), "plan text", Some(at("2026-12-01T10:00:00Z")));
    let Recycled::Sent { bin_path, .. } = recycle(&s(&file), move_into(&m.trash, Some("Plan 10.24.31 AM.md")), &m.host) else { panic!("not recycled") };
    same_path(bin_path, &m.trash.join("Plan 10.24.31 AM.md"));
}

#[test]
fn recycle_on_a_mac_reports_the_file_as_sent_but_not_found_when_the_trash_cannot_be_read() {
    let m = mac_setup();
    let file = write(m.vault.join("Plan.md"), "plan text", None);
    let elsewhere = m.root.path().join("unreadable");
    fs::create_dir(&elsewhere).expect("dir");
    assert_eq!(recycle(&s(&file), move_into(&elsewhere, None), &m.host), Recycled::Sent { from: s(&file), bin_path: None });
}

#[test]
fn recycle_on_a_mac_is_not_a_recycle_when_the_move_fails_the_file_stays_or_the_file_is_gone_already() {
    let m = mac_setup();
    let file = write(m.vault.join("Plan.md"), "plan text", None);
    assert_eq!(recycle(&s(&file), |_| Err(io::Error::other("denied")), &m.host), Recycled::Kept);
    assert_eq!(recycle(&s(&file), |_| Ok(()), &m.host), Recycled::Kept);
    assert!(file.exists());
    assert_eq!(recycle(&s(m.vault.join("missing.md")), move_into(&m.trash, None), &m.host), Recycled::Kept);
}

#[test]
fn recycle_on_linux_never_moves_the_file() {
    let m = mac_setup();
    let file = write(m.vault.join("Plan.md"), "plan text", None);
    let called = Cell::new(0);
    let linux = BinHost { platform: "linux", ..m.host.clone() };
    assert_eq!(
        recycle(
            &s(&file),
            |_| {
                called.set(called.get() + 1);
                Ok(())
            },
            &linux
        ),
        Recycled::Kept
    );
    assert_eq!(called.get(), 0);
}

#[test]
fn find_in_mac_trash_matches_name_extension_size_and_modified_time_and_takes_the_newest_match() {
    let m = mac_setup();
    let when = Some(at("2026-12-01T10:00:00Z"));
    let original = write(m.vault.join("Plan.md"), "plan text", when);
    let before = fs::metadata(&original).expect("stat");
    write(m.trash.join("Plan.txt"), "plan text", when);
    write(m.trash.join("Planner.md"), "plan text", when);
    write(m.trash.join("Plan copy.md"), "other size text", when);
    write(m.trash.join("Plan 2.md"), "plan text", Some(at("2026-11-01T10:00:00Z")));
    fs::create_dir(m.trash.join("Plan 3.md")).expect("dir");
    let trash = s(&m.trash);
    assert_eq!(find_in_mac_trash(&trash, &s(&original), &before), None);
    write(m.trash.join("Plan 4.md"), "plan text", when);
    same_path(find_in_mac_trash(&trash, &s(&original), &before), &m.trash.join("Plan 4.md"));
    assert_eq!(find_in_mac_trash(&s(m.root.path().join("no-such-trash")), &s(&original), &before), None);
}

#[test]
fn restore_from_bin_and_remove_from_bin_work_on_a_mac_trash_file_which_has_no_i_record() {
    let m = mac_setup();
    let bin = SystemBin::new(false);
    let in_trash = write(m.trash.join("Plan.md"), "plan text", None);
    let back = m.vault.join("sub").join("Plan.md");
    restore_from_bin(&bin, &RealDisk, &s(&in_trash), &s(&back)).expect("restore");
    assert_eq!(fs::read_to_string(&back).expect("back"), "plan text");
    assert!(!in_trash.exists());
    let again = write(m.trash.join("Plan 2.md"), "x", None);
    let neighbour = write(m.trash.join("$I Plan.md"), "not ours", None);
    remove_from_bin(&bin, &RealDisk, &s(&again)).expect("remove");
    assert!(!again.exists());
    assert!(neighbour.exists(), "no stray record file is removed next to it");
}

#[test]
fn bin_reachable_is_true_only_while_the_bin_folder_can_be_opened() {
    let m = mac_setup();
    assert!(bin_reachable(&s(m.trash.join("Plan.md"))));
    assert!(!bin_reachable(&s(m.root.path().join("gone").join("Plan.md"))));
}

#[cfg(unix)]
const BIN_REACHABLE_PROBE: &str = "NOTES_BIN_REACHABLE_PROBE";

#[cfg(unix)]
const ORDINARY_USER: u32 = 65534;

#[cfg(unix)]
#[test]
fn bin_reachable_probe_for_an_ordinary_user() {
    if let Ok(bin_path) = std::env::var(BIN_REACHABLE_PROBE) {
        println!("bin_reachable={}", bin_reachable(&bin_path));
    }
}

#[cfg(unix)]
fn bin_reachable_without_root_reads(bin_path: &Path, owned_dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::process::CommandExt;
    if fs::metadata(owned_dir).expect("stat").uid() != 0 {
        return bin_reachable(&s(bin_path));
    }
    let probe_exe = owned_dir.join("probe");
    fs::copy(std::env::current_exe().expect("this test binary"), &probe_exe).expect("a copy an ordinary user may run");
    let probe = std::process::Command::new(&probe_exe)
        .args(["--exact", "bin_reachable_probe_for_an_ordinary_user", "--nocapture", "--test-threads=1"])
        .env(BIN_REACHABLE_PROBE, bin_path)
        .uid(ORDINARY_USER)
        .gid(ORDINARY_USER)
        .output()
        .expect("run the probe as an ordinary user");
    let out = String::from_utf8_lossy(&probe.stdout);
    assert!(probe.status.success(), "the probe failed: {out}{}", String::from_utf8_lossy(&probe.stderr));
    match (out.contains("bin_reachable=true"), out.contains("bin_reachable=false")) {
        (true, false) => true,
        (false, true) => false,
        _ => panic!("the probe gave no answer: {out}"),
    }
}

#[cfg(unix)]
#[test]
fn bin_reachable_is_false_for_a_bin_folder_this_user_may_not_read_as_with_a_trash_behind_full_disk_access() {
    use std::os::unix::fs::PermissionsExt;
    let m = mac_setup();
    fs::set_permissions(m.root.path(), fs::Permissions::from_mode(0o755)).expect("open the temp dir");
    let plan = m.trash.join("Plan.md");
    assert!(bin_reachable_without_root_reads(&plan, m.root.path()));
    fs::set_permissions(&m.trash, fs::Permissions::from_mode(0o000)).expect("lock");
    let reachable = bin_reachable_without_root_reads(&plan, m.root.path());
    fs::set_permissions(&m.trash, fs::Permissions::from_mode(0o755)).expect("unlock");
    assert!(!reachable);
}

#[test]
fn find_in_mac_trash_takes_the_match_the_trash_changed_last_when_two_look_the_same() {
    let m = mac_setup();
    let when = Some(at("2026-12-01T10:00:00Z"));
    let original = write(m.vault.join("Plan.md"), "plan text", when);
    let before = fs::metadata(&original).expect("stat");
    write(m.trash.join("Plan 1.md"), "plan text", when);
    sleep(Duration::from_millis(50));
    write(m.trash.join("Plan 2.md"), "plan text", when);
    same_path(find_in_mac_trash(&s(&m.trash), &s(&original), &before), &m.trash.join("Plan 2.md"));
}

#[test]
fn find_in_mac_trash_matches_a_name_the_trash_lists_in_decomposed_form() {
    let m = mac_setup();
    let when = Some(at("2026-12-01T10:00:00Z"));
    let original = write(m.vault.join("Caf\u{e9}.md"), "menu", when);
    let before = fs::metadata(&original).expect("stat");
    write(m.trash.join("Cafe\u{301} 2.md"), "menu", when);
    let found = find_in_mac_trash(&s(&m.trash), &s(&original), &before).expect("found the decomposed name");
    let name = Path::new(&found).file_name().expect("name").to_string_lossy().into_owned();
    assert_eq!(ComposingNormalizerBorrowed::new_nfc().normalize(&name), "Caf\u{e9} 2.md");
}

fn record_bytes(version: i64, deleted_at_ms: i64, original: &str, declared_chars: Option<i32>) -> Vec<u8> {
    let ticks = u64::try_from(deleted_at_ms + 11_644_473_600_000).expect("after 1601") * 10_000;
    let units: Vec<u16> = original.encode_utf16().collect();
    let mut out = Vec::new();
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(&123_i64.to_le_bytes());
    out.extend_from_slice(&ticks.to_le_bytes());
    if version == 2 {
        let chars = declared_chars.unwrap_or_else(|| i32::try_from(units.len() + 1).expect("short"));
        out.extend_from_slice(&chars.to_le_bytes());
        units.iter().chain(&[0]).for_each(|u| out.extend_from_slice(&u.to_le_bytes()));
    } else {
        let mut path = vec![0u16; 260];
        path[..units.len()].copy_from_slice(&units);
        path.iter().for_each(|u| out.extend_from_slice(&u.to_le_bytes()));
    }
    out
}

fn record_file(dir: &TempDir, bytes: &[u8]) -> PathBuf {
    let file = dir.path().join("$IAB12.md");
    fs::write(&file, bytes).expect("record");
    file
}

#[test]
fn read_bin_record_reads_the_original_path_and_deletion_time_of_both_record_versions() {
    let dir = tempfile::tempdir().expect("dir");
    let v2 = record_file(&dir, &record_bytes(2, 1_765_000_000_000, "C:\\Notes\\Plan.md", None));
    assert_eq!(read_bin_record(&v2), Some(BinRecord { original: "C:\\Notes\\Plan.md".to_owned(), deleted_at: 1_765_000_000_000 }));
    let v1 = record_file(&dir, &record_bytes(1, 1_765_000_000_000, "C:\\Notes\\Caf\u{e9}.md", None));
    assert_eq!(read_bin_record(&v1), Some(BinRecord { original: "C:\\Notes\\Caf\u{e9}.md".to_owned(), deleted_at: 1_765_000_000_000 }));
}

#[test]
fn read_bin_record_refuses_a_short_file_an_unknown_version_a_bad_length_and_no_file() {
    let dir = tempfile::tempdir().expect("dir");
    let good = record_bytes(2, 1_765_000_000_000, "C:\\Notes\\Plan.md", None);
    assert_eq!(read_bin_record(&record_file(&dir, &good[..27])), None);
    assert_eq!(read_bin_record(&record_file(&dir, &record_bytes(3, 1_765_000_000_000, "C:\\x.md", None))), None);
    assert_eq!(read_bin_record(&record_file(&dir, &record_bytes(2, 1_765_000_000_000, "C:\\x.md", Some(0)))), None);
    assert_eq!(read_bin_record(&record_file(&dir, &record_bytes(2, 1_765_000_000_000, "C:\\x.md", Some(500)))), None);
    assert_eq!(read_bin_record(&dir.path().join("missing")), None);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, rng_seed: proptest::test_runner::RngSeed::Fixed(4), ..ProptestConfig::default() })]

    #[test]
    fn read_bin_record_gives_back_what_a_record_holds(original in "[^\u{0}]{0,200}", deleted_at in 0i64..4_000_000_000_000, version in 1i64..=2) {
        prop_assume!(version == 2 || original.encode_utf16().count() < 260);
        let dir = tempfile::tempdir().expect("dir");
        let file = record_file(&dir, &record_bytes(version, deleted_at, &original, None));
        prop_assert_eq!(read_bin_record(&file), Some(BinRecord { original, deleted_at }));
    }
}

#[test]
fn recycle_on_windows_leaves_a_file_alone_that_is_not_on_a_drive_with_a_recycle_bin() {
    let windows = BinHost { platform: "win32", home: "C:\\Users\\ana".to_owned(), uid: -1 };
    let called = Cell::new(false);
    let send = |_: &Path| {
        called.set(true);
        Ok(())
    };
    for file in ["/home/ana/Notes/Plan.md", "Q:\\no\\such\\drive\\Plan.md", "\\\\server\\share\\Plan.md", "C:/Notes/Plan.md", "Notes\\Plan.md"] {
        assert_eq!(recycle(file, send, &windows), Recycled::Kept, "{file}");
    }
    assert!(!called.get());
}

#[test]
fn the_recycle_bin_is_off_when_notes_app_no_recycle_bin_is_1_and_on_otherwise() {
    assert!(!sends_to_bin(Some("1".as_ref())));
    assert!(sends_to_bin(None));
    assert!(sends_to_bin(Some("0".as_ref())));
    assert!(sends_to_bin(Some("".as_ref())));
}

#[test]
fn a_system_bin_that_is_off_keeps_the_file_and_still_knows_the_bins_of_this_system() {
    let m = mac_setup();
    let file = write(m.vault.join("Plan.md"), "plan text", None);
    let bin = SystemBin::new(false);
    assert_eq!(bin.recycle(&s(&file)), Recycled::Kept);
    assert!(file.exists());
    assert!(bin.holds("/Users/ana/.Trash/Plan.md"));
    assert!(bin.holds("C:\\$Recycle.Bin\\S-1\\$R1.md"));
    assert!(!bin.holds(&s(&file)));
    assert_eq!(bin.name(), if cfg!(target_os = "macos") { "Trash" } else { "Recycle Bin" });
}
