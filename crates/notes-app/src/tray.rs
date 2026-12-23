use gpui_kit::Global;
use tray_icon::menu::accelerator::Accelerator;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::background::{MENU_ALWAYS_ON_TOP, MENU_OPEN_AT_LOGIN, MENU_OPEN_DATA_FOLDER, MENU_QUIT, MENU_TOGGLE, TrayClick, Wake, click_action, menu_action};
use crate::hotkey::HotkeyState;
use crate::icon::{bgra_to_rgba, draw_icon_bitmap};

pub const TRAY_ICON_SIZE: u32 = 32;
const MAC: bool = cfg!(target_os = "macos");

pub const OPEN_AT_LOGIN: &str = "Start at login";
pub const ALWAYS_ON_TOP: &str = "Always on top";

pub struct Tray {
    icon: TrayIcon,
    toggle: MenuItem,
    open_at_login: CheckMenuItem,
    always_on_top: CheckMenuItem,
}

impl Global for Tray {}

fn accelerator(state: &HotkeyState) -> Option<Accelerator> {
    state.registered.then(|| state.hotkey.parse().ok()).flatten()
}

impl Tray {
    pub fn create(state: &HotkeyState, manages_login: bool) -> Option<Self> {
        let toggle = MenuItem::with_id(MENU_TOGGLE, "Show / hide notes", true, accelerator(state));
        let open_at_login = CheckMenuItem::with_id(MENU_OPEN_AT_LOGIN, OPEN_AT_LOGIN, manages_login, false, None);
        let always_on_top = CheckMenuItem::with_id(MENU_ALWAYS_ON_TOP, ALWAYS_ON_TOP, true, false, None);
        let menu = Menu::new();
        menu.append_items(&[
            &toggle,
            &PredefinedMenuItem::separator(),
            &open_at_login,
            &always_on_top,
            &MenuItem::with_id(MENU_OPEN_DATA_FOLDER, "Open data folder", true, None),
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(MENU_QUIT, "Quit Notes", true, None),
        ])
        .ok()?;
        let size = usize::try_from(TRAY_ICON_SIZE).ok()?;
        let icon = Icon::from_rgba(bgra_to_rgba(draw_icon_bitmap(size)), TRAY_ICON_SIZE, TRAY_ICON_SIZE).ok()?;
        let icon = TrayIconBuilder::new().with_icon(icon).with_tooltip(state.tooltip(MAC)).with_menu(Box::new(menu)).with_menu_on_left_click(MAC).build().ok()?;
        Some(Self { icon, toggle, open_at_login, always_on_top })
    }

    pub fn refresh(&self, state: &HotkeyState) {
        let _ = self.icon.set_tooltip(Some(state.tooltip(MAC)));
        let _ = self.toggle.set_accelerator(accelerator(state));
    }

    pub fn refresh_settings(&self, open_at_login: bool, always_on_top: bool) {
        self.open_at_login.set_checked(open_at_login);
        self.always_on_top.set_checked(always_on_top);
    }
}

pub fn listen(send: async_channel::Sender<Wake>) {
    let clicks = send.clone();
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        let click = match event {
            TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => TrayClick::Click,
            TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => TrayClick::DoubleClick,
            _ => return,
        };
        if let Some(action) = click_action(click, MAC) {
            let _ = clicks.try_send(Wake::Tray(action));
        }
    }));
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        if let Some(action) = menu_action(event.id.as_ref()) {
            let _ = send.try_send(Wake::Tray(action));
        }
    })));
}
