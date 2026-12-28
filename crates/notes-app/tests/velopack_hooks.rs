use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const HOOKS: [&str; 4] = ["--veloapp-install", "--veloapp-updated", "--veloapp-obsolete", "--veloapp-uninstall"];
const LIMIT: Duration = Duration::from_secs(60);

fn run(args: &[&str], library: &Path) -> ExitStatus {
    let mut child = Command::new(env!("CARGO_BIN_EXE_notes"))
        .args(args)
        .env("NOTES_APP_DATA_DIR", library)
        .env_remove("VELOPACK_DEBUG")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the program starts");
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().expect("the program can be waited on") {
            return status;
        }
        if started.elapsed() > LIMIT {
            let _ = child.kill();
            panic!("notes {args:?} was still running after {LIMIT:?}, so it opened instead of ending");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn each_of_velopacks_own_arguments_ends_the_program_without_opening_the_library() {
    let scratch = tempfile::tempdir().expect("a scratch folder");
    let library = scratch.path().join("library");
    let dir = scratch.path().join("chosen");
    for hook in HOOKS {
        let status = run(&[hook, "0.1.0"], &library);
        assert!(status.success(), "{hook} ends cleanly: {status:?}");
        let with_dir = run(&[hook, "0.1.0", "--dir", &dir.to_string_lossy()], &library);
        assert!(with_dir.success(), "{hook} with --dir ends cleanly: {with_dir:?}");
        assert!(!library.exists(), "{hook} did not create the default library folder");
        assert!(!dir.exists(), "{hook} did not open the folder given with --dir");
    }
}

#[test]
fn an_unknown_argument_still_reaches_the_programs_own_parser() {
    let scratch = tempfile::tempdir().expect("a scratch folder");
    let library = scratch.path().join("library");
    let status = run(&["--not-an-option"], &library);
    assert_eq!(status.code(), Some(2), "the program's own usage error, so Velopack let it through");
    assert!(!library.exists());
}
