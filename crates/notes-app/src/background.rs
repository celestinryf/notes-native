use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::{AnyWindowHandle, App, Global, WeakEntity, Window, actions};

use notes_core::model::Settings;

use crate::hotkey::{HotkeyState, Registrar, register_hotkey};
use crate::window::NotesWindow;

pub const HIDES_ON_CLOSE: bool = cfg!(any(windows, target_os = "macos"));

pub const FIRST_SHOW_PLACES_ITSELF: bool = cfg!(windows);

pub fn starts_hidden(asked: bool, hides_on_close: bool) -> bool {
    asked && hides_on_close
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Hide,
    Show,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseAction {
    Hide,
    Close,
}

actions!(notes, [Quit]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    Toggle,
    Show,
    OpenDataFolder,
    Quit,
    Setting(SystemToggle),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemToggle {
    OpenAtLogin,
    AlwaysOnTop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayClick {
    Click,
    DoubleClick,
}

pub const MENU_TOGGLE: &str = "toggle";
pub const MENU_OPEN_DATA_FOLDER: &str = "open-data-folder";
pub const MENU_QUIT: &str = "quit";
pub const MENU_OPEN_AT_LOGIN: &str = "open-at-login";
pub const MENU_ALWAYS_ON_TOP: &str = "always-on-top";

pub fn menu_action(id: &str) -> Option<TrayAction> {
    match id {
        MENU_TOGGLE => Some(TrayAction::Toggle),
        MENU_OPEN_DATA_FOLDER => Some(TrayAction::OpenDataFolder),
        MENU_QUIT => Some(TrayAction::Quit),
        MENU_OPEN_AT_LOGIN => Some(TrayAction::Setting(SystemToggle::OpenAtLogin)),
        MENU_ALWAYS_ON_TOP => Some(TrayAction::Setting(SystemToggle::AlwaysOnTop)),
        _ => None,
    }
}

pub fn click_action(click: TrayClick, mac: bool) -> Option<TrayAction> {
    match (mac, click) {
        (true, _) => None,
        (false, TrayClick::Click) => Some(TrayAction::Toggle),
        (false, TrayClick::DoubleClick) => Some(TrayAction::Show),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    Hotkey,
    Tray(TrayAction),
}

pub fn toggle_action(visible: bool, focused: bool) -> Shown {
    if visible && focused { Shown::Hide } else { Shown::Show }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Quitting {
    #[default]
    No,
    Waiting,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuitStep {
    SaveTyping,
    SaveVersion,
}

pub const QUIT_STEPS: [QuitStep; 2] = [QuitStep::SaveTyping, QuitStep::SaveVersion];

pub fn close_action(hides_on_close: bool, quitting: bool) -> CloseAction {
    if hides_on_close && !quitting { CloseAction::Hide } else { CloseAction::Close }
}

pub type Shower = Rc<dyn Fn(Shown, &mut Window, &mut App)>;

type HotkeyCallback = Rc<dyn Fn(&HotkeyState, &mut App)>;

type SettingsCallback = Rc<dyn Fn(&Settings, &mut App)>;

pub struct Background {
    hides_on_close: bool,
    quitting: Quitting,
    hidden: bool,
    window: Option<AnyWindowHandle>,
    view: Option<WeakEntity<NotesWindow>>,
    first_show: bool,
    data_dir: Option<PathBuf>,
    hotkey: HotkeyState,
    registrar: Box<dyn Registrar>,
    shower: Shower,
    on_hotkey: Option<HotkeyCallback>,
    on_settings: Option<SettingsCallback>,
}

impl Global for Background {}

impl Background {
    fn state(cx: &mut App) -> Option<&mut Self> {
        if cx.has_global::<Self>() { Some(cx.global_mut::<Self>()) } else { None }
    }

    pub fn install(registrar: Box<dyn Registrar>, shower: Shower, hides_on_close: bool, cx: &mut App) {
        cx.set_global(Self {
            hides_on_close,
            quitting: Quitting::No,
            hidden: false,
            window: None,
            view: None,
            first_show: false,
            data_dir: None,
            hotkey: HotkeyState::none(""),
            registrar,
            shower,
            on_hotkey: None,
            on_settings: None,
        });
    }

    pub fn hotkey(cx: &App) -> Option<HotkeyState> {
        cx.try_global::<Self>().map(|this| this.hotkey.clone())
    }

    pub fn is_hidden(cx: &App) -> bool {
        cx.try_global::<Self>().is_some_and(|this| this.hidden)
    }

    pub fn is_quitting(cx: &App) -> bool {
        Self::quitting(cx) != Quitting::No
    }

    pub fn quitting(cx: &App) -> Quitting {
        cx.try_global::<Self>().map_or(Quitting::No, |this| this.quitting)
    }

    pub fn has_quit(cx: &App) -> bool {
        cx.try_global::<Self>().is_none_or(|this| this.quitting == Quitting::Done)
    }

    pub fn on_hotkey_change(callback: impl Fn(&HotkeyState, &mut App) + 'static, cx: &mut App) {
        if let Some(this) = Self::state(cx) {
            this.on_hotkey = Some(Rc::new(callback));
        }
    }

    pub fn on_settings_change(callback: impl Fn(&Settings, &mut App) + 'static, cx: &mut App) {
        if let Some(this) = Self::state(cx) {
            this.on_settings = Some(Rc::new(callback));
        }
    }

    pub fn settings_changed(settings: &Settings, cx: &mut App) {
        if let Some(callback) = Self::state(cx).and_then(|this| this.on_settings.clone()) {
            callback(settings, cx);
        }
    }

    pub fn start_hidden(cx: &mut App) {
        if let Some(this) = Self::state(cx) {
            this.hidden = true;
            this.first_show = true;
        }
    }

    pub fn set_view(view: WeakEntity<NotesWindow>, cx: &mut App) {
        if let Some(this) = Self::state(cx) {
            this.view = Some(view);
        }
    }

    pub fn register(preferred: &str, cx: &mut App) -> Option<HotkeyState> {
        let this = Self::state(cx)?;
        this.hotkey = register_hotkey(this.registrar.as_mut(), preferred);
        let state = this.hotkey.clone();
        if let Some(callback) = this.on_hotkey.clone() {
            callback(&state, cx);
        }
        Some(state)
    }

    pub fn set_window(window: AnyWindowHandle, data_dir: PathBuf, cx: &mut App) {
        if let Some(this) = Self::state(cx) {
            this.window = Some(window);
            this.data_dir = Some(data_dir);
        }
    }

    pub fn wake(wake: Wake, cx: &mut App) {
        match wake {
            Wake::Hotkey | Wake::Tray(TrayAction::Toggle) => Self::with_window(None, cx),
            Wake::Tray(TrayAction::Show) => Self::with_window(Some(Shown::Show), cx),
            Wake::Tray(TrayAction::OpenDataFolder) => {
                if let Some(dir) = cx.try_global::<Self>().and_then(|this| this.data_dir.clone()) {
                    cx.open_with_system(&dir);
                }
            }
            Wake::Tray(TrayAction::Quit) => Self::quit(cx),
            Wake::Tray(TrayAction::Setting(toggle)) => {
                let Some((handle, view)) = cx.try_global::<Self>().and_then(|this| Some((this.window?, this.view.clone()?))) else { return };
                let _ = handle.update(cx, |_, window, cx| view.update(cx, |view, cx| view.toggle_system_setting(toggle, window, cx)));
            }
        }
    }

    pub fn close_action(cx: &App) -> CloseAction {
        cx.try_global::<Self>().map_or(CloseAction::Close, |this| close_action(this.hides_on_close, this.quitting != Quitting::No))
    }

    pub fn close_requested(window: &mut Window, cx: &mut App) -> bool {
        match Self::close_action(cx) {
            CloseAction::Close => {
                if !Self::is_quitting(cx) {
                    Self::quit(cx);
                }
                Self::has_quit(cx)
            }
            CloseAction::Hide => {
                Self::hide(window, cx);
                false
            }
        }
    }

    fn set(shown: Shown, window: &mut Window, cx: &mut App) {
        let Some(this) = Self::state(cx) else { return };
        this.hidden = shown == Shown::Hide;
        let first = shown == Shown::Show && std::mem::take(&mut this.first_show);
        if first && FIRST_SHOW_PLACES_ITSELF {
            window.activate_window();
            return;
        }
        let shower = Rc::clone(&this.shower);
        shower(shown, window, cx);
    }

    pub fn hide(window: &mut Window, cx: &mut App) {
        Self::set(Shown::Hide, window, cx);
    }

    pub fn show(window: &mut Window, cx: &mut App) {
        Self::set(Shown::Show, window, cx);
    }

    pub fn toggle(window: &mut Window, cx: &mut App) {
        let visible = !Self::is_hidden(cx);
        Self::set(toggle_action(visible, window.is_window_active()), window, cx);
    }

    pub fn with_window(shown: Option<Shown>, cx: &mut App) {
        let Some(handle) = cx.try_global::<Self>().and_then(|this| this.window) else { return };
        let _ = handle.update(cx, |_, window, cx| match shown {
            Some(shown) => Self::set(shown, window, cx),
            None => Self::toggle(window, cx),
        });
    }

    pub fn quit(cx: &mut App) {
        let Some(this) = Self::state(cx) else {
            cx.quit();
            return;
        };
        if this.quitting != Quitting::No {
            return;
        }
        this.quitting = Quitting::Waiting;
        let view = this.view.clone();
        Self::run_quit_steps(view, &QUIT_STEPS, cx);
    }

    fn run_quit_steps(view: Option<WeakEntity<NotesWindow>>, steps: &'static [QuitStep], cx: &mut App) {
        for (i, step) in steps.iter().enumerate() {
            let waits = view.as_ref().and_then(|view| view.update(cx, |view, cx| view.quit_step(*step, cx)).ok().flatten());
            if let Some(waits) = waits {
                let rest = &steps[i + 1..];
                cx.spawn(async move |cx| {
                    waits.await;
                    cx.update(|cx| Self::run_quit_steps(view, rest, cx));
                })
                .detach();
                return;
            }
        }
        if let Some(this) = Self::state(cx) {
            this.quitting = Quitting::Done;
        }
        cx.quit();
    }
}

pub fn system_shower() -> Shower {
    Rc::new(platform::show)
}

#[cfg(target_os = "macos")]
mod platform {
    use gpui_kit::{App, Window};

    use super::Shown;

    pub fn show(shown: Shown, window: &mut Window, cx: &mut App) {
        match shown {
            Shown::Hide => cx.hide(),
            Shown::Show => {
                cx.activate(true);
                window.activate_window();
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use gpui_kit::{App, Window};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOW, ShowWindow};

    use super::Shown;

    fn hwnd(window: &Window) -> Option<HWND> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut std::ffi::c_void)),
            _ => None,
        }
    }

    pub fn show(shown: Shown, window: &mut Window, _: &mut App) {
        let Some(hwnd) = hwnd(window) else { return };
        match shown {
            Shown::Hide => {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            Shown::Show => {
                let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
                window.activate_window();
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use gpui_kit::{App, Window};

    use super::Shown;

    pub fn show(shown: Shown, window: &mut Window, _: &mut App) {
        match shown {
            Shown::Hide => window.minimize_window(),
            Shown::Show => window.activate_window(),
        }
    }
}
