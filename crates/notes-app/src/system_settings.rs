use std::path::{Path, PathBuf};

use gpui_kit::{App, Global, Window};
use notes_core::model::Settings;

pub const NO_LOGIN_ITEM_ENV: &str = "NOTES_NO_LOGIN_ITEM";
pub const LOGIN_NAME: &str = "Notes (native)";
pub const RUN_VALUE_MAX: usize = 260;
pub const LAUNCH_AGENT_LABEL: &str = "com.celestinryf.notes";
pub const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
pub const HAS_LOGIN_ITEM: bool = cfg!(any(windows, target_os = "macos"));
pub const HAS_ON_TOP: bool = cfg!(any(windows, target_os = "macos"));

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginItem {
    pub exe: PathBuf,
    pub args: Vec<String>,
}

pub trait SystemCalls {
    fn set_login_item(&mut self, item: Option<&LoginItem>) -> Result<(), String>;
    fn set_on_top(&mut self, on: bool, window: &mut Window);
}

pub struct System {
    calls: Box<dyn SystemCalls>,
    login: Option<LoginItem>,
    login_applied: Option<bool>,
    on_top_applied: Option<bool>,
}

impl Global for System {}

pub fn manages_login(env: Option<&str>) -> bool {
    env != Some("1")
}

pub fn login_item(has_login: bool, args: Option<Vec<String>>, writable: bool, env: Option<&str>, exe: Option<PathBuf>) -> Option<LoginItem> {
    if !has_login || !writable || !manages_login(env) {
        return None;
    }
    Some(LoginItem { exe: exe?, args: args? })
}

impl System {
    pub fn install(calls: Box<dyn SystemCalls>, login: Option<LoginItem>, cx: &mut App) {
        cx.set_global(Self { calls, login, login_applied: None, on_top_applied: None });
    }

    pub fn manages_login(cx: &App) -> bool {
        cx.try_global::<Self>().is_some_and(|this| this.login.is_some())
    }

    pub fn reassert_on_top(window: &mut Window, cx: &mut App) {
        if !cx.has_global::<Self>() {
            return;
        }
        let this = cx.global_mut::<Self>();
        if this.on_top_applied == Some(true) {
            this.calls.set_on_top(true, window);
        }
    }

    pub fn apply(settings: &Settings, window: &mut Window, cx: &mut App) {
        if !cx.has_global::<Self>() {
            return;
        }
        let this = cx.global_mut::<Self>();
        if let Some(item) = this.login.clone()
            && this.login_applied != Some(settings.open_at_login)
        {
            this.login_applied = Some(settings.open_at_login);
            if let Err(err) = this.calls.set_login_item(settings.open_at_login.then_some(&item)) {
                eprintln!("notes: could not change the login item: {err}");
            }
        }
        if this.on_top_applied != Some(settings.always_on_top) {
            this.on_top_applied = Some(settings.always_on_top);
            this.calls.set_on_top(settings.always_on_top, window);
        }
    }
}

fn quoted(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_owned();
    }
    let mut out = String::from('"');
    let mut slashes = 0;
    for ch in arg.chars() {
        match ch {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                out.push(ch);
                slashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

pub fn command_line(item: &LoginItem) -> String {
    let exe = item.exe.to_string_lossy();
    let mut out = format!("\"{exe}\"");
    for arg in &item.args {
        out.push(' ');
        out.push_str(&quoted(arg));
    }
    out
}

pub fn run_value(item: &LoginItem) -> Result<String, String> {
    let value = command_line(item);
    if value.encode_utf16().count() > RUN_VALUE_MAX {
        return Err(format!("the command line is longer than {RUN_VALUE_MAX} characters, which Windows ignores at login"));
    }
    Ok(value)
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn launch_agent_plist(item: &LoginItem) -> String {
    let mut program = format!("    <string>{}</string>\n", xml(&item.exe.to_string_lossy()));
    for arg in &item.args {
        program.push_str(&format!("    <string>{}</string>\n", xml(arg)));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key>\n  <string>{LAUNCH_AGENT_LABEL}</string>\n  <key>ProgramArguments</key>\n  <array>\n{program}  </array>\n  <key>RunAtLoad</key>\n  <true/>\n  <key>ProcessType</key>\n  <string>Interactive</string>\n</dict>\n</plist>\n"
    )
}

pub fn launch_agent_path(home: &Path) -> PathBuf {
    home.join("Library").join("LaunchAgents").join(format!("{LAUNCH_AGENT_LABEL}.plist"))
}

pub fn write_launch_agent(home: &Path, item: Option<&LoginItem>) -> std::io::Result<()> {
    let path = launch_agent_path(home);
    match item {
        Some(item) => {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&path, launch_agent_plist(item))
        }
        None => match std::fs::remove_file(&path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        },
    }
}

pub fn system_calls() -> Box<dyn SystemCalls> {
    Box::new(platform::Native)
}

#[cfg(target_os = "macos")]
mod platform {
    use gpui_kit::Window;
    use objc2_app_kit::{NSFloatingWindowLevel, NSNormalWindowLevel, NSView};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::{LoginItem, SystemCalls, write_launch_agent};

    pub struct Native;

    impl SystemCalls for Native {
        fn set_login_item(&mut self, item: Option<&LoginItem>) -> Result<(), String> {
            let home = std::env::var_os("HOME").ok_or_else(|| "no home folder".to_owned())?;
            write_launch_agent(std::path::Path::new(&home), item).map_err(|err| err.to_string())
        }

        fn set_on_top(&mut self, on: bool, window: &mut Window) {
            let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
            let RawWindowHandle::AppKit(handle) = handle.as_raw() else { return };
            let view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
            if let Some(ns_window) = view.window() {
                ns_window.setLevel(if on { NSFloatingWindowLevel } else { NSNormalWindowLevel });
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use gpui_kit::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND};
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW};
    use windows::Win32::UI::WindowsAndMessaging::{HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos};
    use windows::core::HSTRING;

    use super::{LOGIN_NAME, LoginItem, RUN_KEY, SystemCalls, run_value};

    pub struct Native;

    impl SystemCalls for Native {
        fn set_login_item(&mut self, item: Option<&LoginItem>) -> Result<(), String> {
            let key = HSTRING::from(RUN_KEY);
            let name = HSTRING::from(LOGIN_NAME);
            let value = item.map(run_value).transpose();
            if value.is_err() {
                let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &name) };
            }
            let status = match value? {
                Some(value) => {
                    let value: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
                    let bytes = u32::try_from(value.len() * 2).map_err(|err| err.to_string())?;
                    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, &name, REG_SZ.0, Some(value.as_ptr().cast()), bytes) }
                }
                None => match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &name) } {
                    ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
                    other => other,
                },
            };
            if status == ERROR_SUCCESS { Ok(()) } else { Err(format!("registry error {}", status.0)) }
        }

        fn set_on_top(&mut self, on: bool, window: &mut Window) {
            let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
            let RawWindowHandle::Win32(handle) = handle.as_raw() else { return };
            let hwnd = HWND(handle.hwnd.get() as *mut std::ffi::c_void);
            let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
            let _ = unsafe { SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use gpui_kit::Window;

    use super::{LoginItem, SystemCalls};

    pub struct Native;

    impl SystemCalls for Native {
        fn set_login_item(&mut self, _: Option<&LoginItem>) -> Result<(), String> {
            Ok(())
        }

        fn set_on_top(&mut self, _: bool, _: &mut Window) {}
    }
}
