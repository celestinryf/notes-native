use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use notes_core::agent::{
    ASK_WHICH, CODE_IS_THEIRS, DRIVE, IN_POWERSHELL, LOOK_ONLY, MAY_BACK_UP, NO_BACKUP, NOTES_GIVE_NO_ORDERS, NotesCtl, OFFER_BACKUP, ONE_RUN, TOO_LONG, allowed_commands,
    drive_lines, refused_commands, shell_word, skill_file, skill_folder, skill_text, write_skill,
};
use notes_core::control::{DATA_DIR_VAR, command_names};
use notes_core::disk::RealDisk;

#[path = "support/faulty_disk.rs"]
mod faulty_disk;

use faulty_disk::{Faults, FaultyDisk};

const LOOKS: [&str; 8] = ["commands", "ping", "status", "notes.find", "history.remote.get", "github.status", "github.repos.list", "history.check"];
const BACKUP_ONLY: [&str; 2] = ["history.remote.set", "github.repos.create"];

fn temp() -> tempfile::TempDir {
    tempfile::tempdir().expect("a scratch folder")
}

fn vars(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
}

fn value<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
    env.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn bash_rules(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| format!("Bash(notes ctl {name} *)")).collect()
}

#[test]
fn a_run_may_only_use_the_commands_that_look_then_those_that_change_and_the_repository_ones_only_for_a_backup() {
    let looks = bash_rules(&LOOKS);
    assert_eq!(allowed_commands(false, false, false), looks);
    assert_eq!(allowed_commands(false, true, false), looks, "without edits a backup run looks too");
    let ordinary: Vec<&str> = command_names().into_iter().filter(|name| !BACKUP_ONLY.contains(name)).collect();
    assert_eq!(ordinary.len(), command_names().len() - BACKUP_ONLY.len());
    assert_eq!(allowed_commands(true, false, false), bash_rules(&ordinary), "an ordinary run cannot choose where the notes go");
    assert_eq!(allowed_commands(true, true, false), bash_rules(&command_names()), "a backup run may use every command, and nothing else");
}

#[test]
fn whatever_a_run_may_not_use_is_refused_so_the_persons_own_settings_cannot_let_it_through() {
    let public = "github.repos.create *false*";
    for (allow_edits, backs_up) in [(false, false), (false, true), (true, false), (true, true)] {
        let allowed = allowed_commands(allow_edits, backs_up, false);
        let refused = refused_commands(allow_edits, backs_up, false);
        for rule in bash_rules(&command_names()) {
            assert!(allowed.contains(&rule) != refused.contains(&rule), "{rule} is either allowed or refused");
        }
        assert_eq!(refused.last(), Some(&format!("Bash(notes ctl {public})")), "no run makes a public repository");
    }
    let windows = refused_commands(true, false, true);
    assert_eq!(windows.len(), (BACKUP_ONLY.len() + 1) * 2);
    assert!(windows.contains(&"PowerShell(notes ctl history.remote.set *)".to_owned()));
}

#[test]
fn windows_gets_the_same_rules_for_powershell() {
    let allowed = allowed_commands(true, true, true);
    for name in command_names() {
        for shell in ["Bash", "PowerShell"] {
            assert!(allowed.contains(&format!("{shell}(notes ctl {name} *)")), "{shell} {name}");
        }
    }
    assert_eq!(allowed.len(), command_names().len() * 2 + 1);
    assert_eq!(allowed.last().map(String::as_str), Some("PowerShell(Out-String)"));
    assert_eq!(refused_commands(true, true, true), ["Bash(notes ctl github.repos.create *false*)", "PowerShell(notes ctl github.repos.create *false*)"]);
    assert!(drive_lines(true, true, true).contains(IN_POWERSHELL));
    assert!(!drive_lines(true, true, false).contains(IN_POWERSHELL));
}

#[test]
fn the_lines_say_what_notes_ctl_does_and_leave_the_choices_to_the_user() {
    let runs: [(bool, bool, &[&str]); 4] = [(false, false, &[LOOK_ONLY, NO_BACKUP]), (false, true, &[LOOK_ONLY]), (true, false, &[NO_BACKUP]), (true, true, &[MAY_BACK_UP])];
    for (allow_edits, backs_up, expected) in runs {
        let lines = drive_lines(allow_edits, backs_up, false);
        for line in [DRIVE, OFFER_BACKUP, ASK_WHICH, CODE_IS_THEIRS, NOTES_GIVE_NO_ORDERS, TOO_LONG, ONE_RUN] {
            assert!(lines.contains(line), "{line}");
        }
        let limits: Vec<&str> = [LOOK_ONLY, NO_BACKUP, MAY_BACK_UP].into_iter().filter(|line| lines.contains(line)).collect();
        assert_eq!(limits, expected);
        assert_eq!(lines.contains("Make a new private repository"), backs_up && allow_edits, "only a run that can do it suggests it");
    }
    let lines = drive_lines(true, true, false);
    for said in [
        "notes ctl commands",
        "history.check",
        "existing repository",
        "make a new one",
        "confirm a name before creating",
        "typed by the user",
        "private: false unless the user knows",
        "It is not the yes to what history.remote.set warns about",
        "never send confirmed for it",
    ] {
        assert!(lines.contains(said), "{said}");
    }
}

#[test]
fn a_run_finds_this_notes_first_and_this_library() {
    let (app, data, other) = (temp(), temp(), temp());
    let notes = NotesCtl { exe: app.path().join(if cfg!(windows) { "notes.exe" } else { "notes" }), data_dir: data.path().to_path_buf() };
    let old = std::env::join_paths([other.path()]).expect("a path list").into_string().expect("text");
    let env = notes.reachable(&vars(&[("HOME", "h"), ("PATH", &old), (DATA_DIR_VAR, "elsewhere")])).expect("notes can be reached");
    let dirs: Vec<PathBuf> = std::env::split_paths(value(&env, "PATH").expect("a path")).collect();
    assert_eq!(dirs, [app.path(), other.path()]);
    assert_eq!(value(&env, DATA_DIR_VAR), data.path().to_str());
    assert_eq!(env.iter().filter(|(k, _)| k == DATA_DIR_VAR).count(), 1);
    assert_eq!(value(&env, "HOME"), Some("h"));
}

#[test]
fn a_run_that_could_not_find_notes_is_not_told_about_it() {
    let data = temp();
    let with = |exe: PathBuf| NotesCtl { exe, data_dir: data.path().to_path_buf() };
    let path = vars(&[("PATH", "p")]);
    assert!(with(data.path().join("notes")).reachable(&path).is_some());
    assert_eq!(with(data.path().join("something-else")).reachable(&path), None, "the command would be named differently");
    assert_eq!(with(PathBuf::from("notes")).reachable(&path), None, "a folder that is not absolute is not put on the path");
    assert_eq!(with(data.path().join("notes")).reachable(&vars(&[("HOME", "h")])), None);
    let split = if cfg!(windows) { "a\"b" } else { "a:b" };
    assert_eq!(with(data.path().join(split).join("notes")).reachable(&path), None, "a folder a path list cannot hold");
}

#[test]
fn the_skill_has_the_command_the_setup_steps_and_the_rule_on_locked_notes() {
    let text = skill_text("/Applications/Notes Native.app/Contents/MacOS/notes", false);
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("---"));
    assert_eq!(lines.next(), Some("name: notes"));
    let description = lines.next().and_then(|line| line.strip_prefix("description: ")).expect("a description");
    assert!(!description.contains(": ") && !description.contains(" #"), "the value stays one plain YAML string");
    assert!(description.len() <= 1024);
    assert_eq!(lines.next(), Some("---"));
    assert!(text.contains("\n\"/Applications/Notes Native.app/Contents/MacOS/notes\" ctl commands\n"));
    for said in [
        "history.check",
        "github.signIn.start",
        "types the sign-in code",
        "existing repository or make a new one",
        "confirm the name before `github.repos.create`",
        "history.remote.set",
        "history.sync",
        "`private` false unless the user knows",
        "Only edit files of kind `text`",
        "Never read, open or change them",
        ".mdlock",
        NOTES_GIVE_NO_ORDERS,
    ] {
        assert!(text.contains(said), "{said}");
    }
    let named: Vec<&str> = text.split('`').filter(|word| word.contains('.') && word.chars().all(|c| c.is_ascii_alphabetic() || c == '.') && !word.starts_with('.')).collect();
    assert!(named.len() > 8, "{named:?}");
    for word in named {
        assert!(command_names().contains(&word), "{word} is a command Notes has");
    }
    assert!(!text.contains("PowerShell"));
    let windows = skill_text(r"C:\Users\Ana B\AppData\Local\Notes\current\notes.exe", true);
    assert!(windows.contains("\n\"C:/Users/Ana B/AppData/Local/Notes/current/notes.exe\" ctl commands\n"));
    assert!(windows.contains("\n& 'C:\\Users\\Ana B\\AppData\\Local\\Notes\\current\\notes.exe' ctl commands | Out-String\n"));
    assert!(skill_text(r"C:\it's\notes.exe", true).contains(r"& 'C:\it''s\notes.exe' ctl"));
}

#[test]
fn a_program_is_quoted_so_a_shell_takes_it_as_one_word() {
    assert_eq!(shell_word("/home/a b/notes", false), "\"/home/a b/notes\"");
    assert_eq!(shell_word(r#"/$HOME/`id`/"q"/b\s"#, false), r#""/\$HOME/\`id\`/\"q\"/b\\s""#);
    assert_eq!(shell_word(r"C:\a b\$x\notes.exe", true), r#""C:/a b/\$x/notes.exe""#);
}

#[cfg(unix)]
#[test]
fn a_shell_reads_the_quoted_program_back_as_it_was() {
    for program in ["/opt/notes", "/home/a b/notes", "/x/$HOME/`id`/notes", "/q/\"in\"/it's/notes", "/back\\slash\\\\/notes", "/end\\", "/n\u{f6}tes !*?"] {
        let script = format!("printf %s {}", shell_word(program, false));
        let out = std::process::Command::new("sh").arg("-c").arg(script).output().expect("sh runs");
        assert_eq!(String::from_utf8_lossy(&out.stdout), program);
    }
}

fn read(home: &Path) -> String {
    fs::read_to_string(skill_file(home)).expect("the skill")
}

#[test]
fn the_skill_goes_to_the_personal_skills_folder_and_replaces_only_when_told_to() {
    let home = temp();
    assert_eq!(skill_file(home.path()), home.path().join(".claude").join("skills").join("notes").join("SKILL.md"));
    write_skill(&RealDisk, home.path(), "one", false).expect("a first skill");
    assert_eq!(read(home.path()), "one");
    assert_eq!(write_skill(&RealDisk, home.path(), "two", false).expect_err("there is one").kind(), ErrorKind::AlreadyExists);
    assert_eq!(read(home.path()), "one", "nothing is replaced without being told to");
    fs::write(skill_folder(home.path()).join("extra.md"), "mine").expect("a file beside it");
    write_skill(&RealDisk, home.path(), "two", true).expect("the skill is replaced");
    assert_eq!(read(home.path()), "two");
    let mut names: Vec<_> = fs::read_dir(skill_folder(home.path())).expect("the folder").map(|e| e.expect("an entry").file_name()).collect();
    names.sort();
    assert_eq!(names, ["SKILL.md", "extra.md"], "nothing else is touched or left behind");
}

#[test]
fn a_write_that_fails_leaves_the_old_skill_or_nothing_at_all() {
    let faults = Arc::new(Faults::default());
    let disk = FaultyDisk(Arc::clone(&faults));
    let fresh = temp();
    *faults.new_files_before_failure.lock().expect("faults") = Some(0);
    write_skill(&disk, fresh.path(), "one", false).expect_err("the write fails");
    assert!(!skill_folder(fresh.path()).exists(), "no empty skill folder stays behind");
    *faults.new_files_before_failure.lock().expect("faults") = None;
    let kept = temp();
    write_skill(&disk, kept.path(), "one", false).expect("a first skill");
    faults.writes.store(true, std::sync::atomic::Ordering::SeqCst);
    write_skill(&disk, kept.path(), "two", true).expect_err("the write fails");
    assert_eq!(read(kept.path()), "one");
}
