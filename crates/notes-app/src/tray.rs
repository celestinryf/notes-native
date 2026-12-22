use gpui_kit::Global;
use tray_icon::menu::accelerator::Accelerator;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::background::{MENU_OPEN_DATA_FOLDER, MENU_QUIT, MENU_TOGGLE, TrayClick, Wake, click_action, menu_action};
use crate::hotkey::HotkeyState;
use crate::icon::{bgra_to_rgba, draw_icon_bitmap};

pub const TRAY_ICON_SIZE: u32 = 32;
const MAC: bool = cfg!(target_os = "macos");

pub struct Tray {
    icon: TrayIcon,
    toggle: MenuItem,
}

impl Global for Tray {}

fn accelerator(state: &HotkeyState) -> Option<Accelerator> {
    state.registered.then(|| state.hotkey.parse().ok()).flatten()
}

impl Tray {
    pub fn create(state: &HotkeyState) -> Option<Self> {
        let toggle = MenuItem::with_id(MENU_TOGGLE, "Show / hide notes", true, accelerator(state));
        let menu = Menu::new();
        menu.append_items(&[
            &toggle,
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(MENU_OPEN_DATA_FOLDER, "Open data folder", true, None),
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(MENU_QUIT, "Quit Notes", true, None),
        ])
        .ok()?;
        let size = usize::try_from(TRAY_ICON_SIZE).ok()?;
        let icon = Icon::from_rgba(bgra_to_rgba(draw_icon_bitmap(size)), TRAY_ICON_SIZE, TRAY_ICON_SIZE).ok()?;
        let icon = TrayIconBuilder::new().with_icon(icon).with_tooltip(state.tooltip(MAC)).with_menu(Box::new(menu)).with_menu_on_left_click(MAC).build().ok()?;
        Some(Self { icon, toggle })
    }

    pub fn refresh(&self, state: &HotkeyState) {
        let _ = self.icon.set_tooltip(Some(state.tooltip(MAC)));
        let _ = self.toggle.set_accelerator(accelerator(state));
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
