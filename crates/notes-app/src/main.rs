use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use gpui_kit::{App, KeyBinding};
use notes_app::args::{self, Launch};
use notes_app::assets::{Assets, load_fonts};
use notes_app::background::{Background, HIDES_ON_CLOSE, Quit, Wake, system_shower};
use notes_app::hotkey::SystemHotkeys;
use notes_app::library::{open, write_sample_library};
use notes_app::window;
use tempfile::TempDir;

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn sample_folder() -> std::io::Result<TempDir> {
    let dir = tempfile::Builder::new().prefix("notes-sample-").tempdir()?;
    write_sample_library(dir.path(), now_ms())?;
    Ok(dir)
}

fn main() -> ExitCode {
    let launch = match args::parse(std::env::args().skip(1)) {
        Ok(launch) => launch,
        Err(err) => {
            eprintln!("notes: {err}\n{}", args::USAGE);
            return ExitCode::from(2);
        }
    };
    let (dir, mut sample) = match launch {
        Launch { dir: Some(dir) } => (dir, None),
        Launch { dir: None } => match sample_folder() {
            Ok(sample) => (sample.path().to_path_buf(), Some(sample)),
            Err(err) => {
                eprintln!("notes: could not write the sample library: {err}");
                return ExitCode::FAILURE;
            }
        },
    };
    let is_sample = sample.is_some();
    gpui_kit::application().with_assets(Assets).run(move |cx: &mut App| {
        gpui_kit::init(cx);
        if let Err(err) = load_fonts(cx) {
            eprintln!("notes: could not load the bundled fonts: {err}");
        }
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.on_app_quit(move |_| {
            drop(sample.take());
            async {}
        })
        .detach();
        let library = open(dir, is_sample);
        let preferred = library.store.settings().hotkey.clone();
        let data_dir = library.store.dir.clone();
        Background::install(Box::new(SystemHotkeys::new()), system_shower(), HIDES_ON_CLOSE, cx);
        if cfg!(target_os = "macos") {
            cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        }
        cx.on_action(|_: &Quit, cx| Background::quit(cx));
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
            if let Some(tray) = Tray::create(&HotkeyState::none(&preferred)) {
                cx.set_global(tray);
                Background::on_hotkey_change(
                    |state, cx| {
                        if let Some(tray) = cx.try_global::<Tray>() {
                            tray.refresh(state);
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
        let options = window::window_options(cx);
        let opening = window::open(library, options, cx);
        cx.spawn(async move |cx| match opening.await {
            Ok((handle, _)) => cx.update(|cx| Background::set_window(handle, data_dir, cx)),
            Err(err) => eprintln!("notes: could not open the window: {err}"),
        })
        .detach();
    });
    ExitCode::SUCCESS
}
