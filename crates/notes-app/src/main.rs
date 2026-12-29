#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use gpui_kit::App;
use notes_app::app_menu;
use notes_app::args::{self, CrashTest, Launch};
use notes_app::assets::{Assets, load_fonts};
use notes_app::background::{Background, HIDES_ON_CLOSE, Quit, Wake, starts_hidden, system_shower};
use notes_app::clipboard_html;
use notes_app::control_host::{self, Control, VERSION};
use notes_app::data_folder::{Os, default_folder, notes_app_folder, system_env};
use notes_app::hotkey::SystemHotkeys;
use notes_app::library::{Mode, open, write_sample_library};
use notes_app::system_settings::{HAS_LOGIN_ITEM, NO_LOGIN_ITEM_ENV, System, login_item, system_calls};
use notes_app::window;
use notes_core::control::Limits;
use notes_core::control_client::{CLIENT_TIMEOUT, CliResult, run_cli};
use notes_core::crash::{CrashFolder, CrashWatch};
use tempfile::TempDir;

const NO_HOME: &str = "There is no home folder to find notes-app's data folder in.";

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn sample_folder() -> std::io::Result<TempDir> {
    let dir = tempfile::Builder::new().prefix("notes-sample-").tempdir()?;
    write_sample_library(dir.path(), now_ms())?;
    Ok(dir)
}

#[cfg(windows)]
fn attach_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE};
    let has_output = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }.is_ok_and(|handle| !handle.is_invalid() && !handle.0.is_null());
    if !has_output {
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}

#[cfg(not(windows))]
fn attach_console() {}

fn say(mut to: impl Write, text: &str) {
    let _ = writeln!(to, "{text}");
}

fn ctl(argv: &[String]) -> ExitCode {
    attach_console();
    let result = match notes_app_folder(Os::CURRENT, &system_env, std::env::home_dir().as_deref()) {
        Some(dir) => run_cli(argv, &dir, CLIENT_TIMEOUT),
        None => CliResult { code: 3, out: String::new(), err: NO_HOME.to_owned() },
    };
    if !result.out.is_empty() {
        say(std::io::stdout(), &result.out);
    }
    if !result.err.is_empty() {
        say(std::io::stderr(), &result.err);
    }
    ExitCode::from(result.code)
}

fn crash_data_folder(argv: &[String]) -> PathBuf {
    let launch = args::parse(argv.iter().cloned()).unwrap_or_default();
    let scratch = std::env::temp_dir().join("notes-sample");
    let dir = if launch.sample { Some(scratch.clone()) } else { launch.dir };
    let dir = dir.or_else(|| notes_app_folder(Os::CURRENT, &system_env, std::env::home_dir().as_deref())).unwrap_or(scratch);
    std::path::absolute(&dir).unwrap_or(dir)
}

fn complain(problem: &str) {
    say(std::io::stderr(), &format!("notes: {problem}"));
}

fn wrong_arguments(err: &str) -> ExitCode {
    complain(&format!("{err}\n{}", args::USAGE));
    ExitCode::from(2)
}

fn run_crash_test(test: CrashTest) {
    match test {
        CrashTest::Main => panic!("a crash was asked for"),
        CrashTest::Background => {
            let _ = std::thread::spawn(|| panic!("a crash in the background was asked for")).join();
        }
    }
}

fn main() -> ExitCode {
    let given: Vec<OsString> = std::env::args_os().skip(1).collect();
    let readable: Vec<String> = given.iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
    let (crash_test, rest) = args::crash_test(&readable).map_or((None, readable.as_slice()), |(test, rest)| (Some(test), rest));
    let watch = CrashWatch::install(CrashFolder::new(&crash_data_folder(rest)), VERSION, std::env::home_dir().as_deref(), args::opens_the_app(rest));
    if let Some(test) = crash_test {
        run_crash_test(test);
        watch.ended_well();
        return ExitCode::SUCCESS;
    }
    let argv: Vec<String> = match given.into_iter().map(OsString::into_string).collect() {
        Ok(argv) => argv,
        Err(arg) => return wrong_arguments(&format!("the argument {arg:?} is not readable text")),
    };
    velopack::VelopackApp::build().run();
    if let Some(rest) = args::ctl(&argv) {
        return ctl(rest);
    }
    let launch = match args::parse(argv) {
        Ok(launch) => launch,
        Err(err) => return wrong_arguments(&err),
    };
    let no_login = std::env::var(NO_LOGIN_ITEM_ENV).ok();
    let exe = std::env::current_exe().ok();
    let login_args = launch.dir.is_some().then(|| launch.login_args());
    let hidden = starts_hidden(launch.hidden, HIDES_ON_CLOSE);
    let (dir, mut sample) = match launch {
        Launch { sample: true, .. } => match sample_folder() {
            Ok(sample) => (sample.path().to_path_buf(), Some(sample)),
            Err(err) => {
                complain(&format!("could not write the sample library: {err}"));
                return ExitCode::FAILURE;
            }
        },
        Launch { dir: Some(dir), .. } => (dir, None),
        Launch { dir: None, .. } => match default_folder(Os::CURRENT, &system_env, std::env::home_dir().as_deref()) {
            Ok(dir) => (dir, None),
            Err(err) => {
                complain(&format!("could not open notes-app's data folder: {err}\n{}", args::USAGE));
                return ExitCode::FAILURE;
            }
        },
    };
    let is_sample = sample.is_some();
    let crashes = watch.earlier_crashes();
    gpui_kit::application().with_assets(Assets).run(move |cx: &mut App| {
        gpui_kit::init(cx);
        if let Err(err) = load_fonts(cx) {
            complain(&format!("could not load the bundled fonts: {err}"));
        }
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.on_app_quit(move |cx| {
            if let Some(control) = cx.try_global::<Control>() {
                control.close();
            }
            watch.ended_well();
            drop(sample.take());
            async {}
        })
        .detach();
        let library = open(dir, is_sample);
        let preferred = library.store.settings().hotkey.clone();
        let data_dir = library.store.dir.clone();
        let serves = control_host::wanted(library.holds_lock(), control_host::no_control_setting().as_deref());
        Background::install(Box::new(SystemHotkeys::new()), system_shower(), HIDES_ON_CLOSE, cx);
        let writable = matches!(library.mode, Mode::Writable);
        let tells = window::tells_of_crash(library.mode);
        let login = login_item(HAS_LOGIN_ITEM, login_args, writable, no_login.as_deref(), exe);
        System::install(system_calls(), login, cx);
        cx.on_action(|_: &Quit, cx| Background::quit(cx));
        app_menu::install("Notes", cx);
        clipboard_html::install(cx);
        let (send, wakes) = async_channel::unbounded();
        let hotkeys = send.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state == HotKeyState::Pressed {
                let _ = hotkeys.try_send(Wake::Hotkey);
            }
        }));
        #[cfg(any(windows, target_os = "macos"))]
        {
            use notes_app::hotkey::HotkeyState;
            use notes_app::tray::{Tray, listen};
            listen(send);
            if let Some(tray) = Tray::create(&HotkeyState::none(&preferred), System::manages_login(cx)) {
                cx.set_global(tray);
                Background::on_hotkey_change(
                    |state, cx| {
                        if let Some(tray) = cx.try_global::<Tray>() {
                            tray.refresh(state);
                        }
                    },
                    cx,
                );
                Background::on_settings_change(
                    |settings, cx| {
                        if let Some(tray) = cx.try_global::<Tray>() {
                            tray.refresh_settings(settings.open_at_login, settings.always_on_top);
                        }
                    },
                    cx,
                );
            }
        }
        Background::register(&preferred, cx);
        cx.spawn(async move |cx| {
            while let Ok(wake) = wakes.recv().await {
                cx.update(|cx| Background::wake(wake, cx));
            }
        })
        .detach();
        let control_dir = data_dir.clone();
        let opening = window::open_main(library, hidden, data_dir, cx);
        cx.spawn(async move |cx| match opening.await {
            Ok((handle, view)) => cx.update(|cx| {
                if tells {
                    let _ = handle.update(cx, |_, window, cx| view.update(cx, |view, cx| view.tell_of_crash(crashes, window, cx)));
                }
                if serves {
                    match control_host::serve(handle, view.downgrade(), control_dir, Limits::default(), cx) {
                        Ok(control) => cx.set_global(control),
                        Err(err) => complain(&format!("the control channel could not start: {err}")),
                    }
                }
            }),
            Err(err) => complain(&format!("could not open the window: {err}")),
        })
        .detach();
    });
    ExitCode::SUCCESS
}
