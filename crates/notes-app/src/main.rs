use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::{App, TaskExt as _};
use notes_app::args::{self, Launch};
use notes_app::assets::{Assets, load_fonts};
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
        let options = window::window_options(cx);
        window::open(open(dir, is_sample), options, cx).detach_and_log_err(cx);
    });
    ExitCode::SUCCESS
}
