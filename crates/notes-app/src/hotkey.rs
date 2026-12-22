use notes_core::accelerator::display_accelerator;

pub const HOTKEY_FALLBACKS: [&str; 4] = ["CommandOrControl+Alt+N", "CommandOrControl+Shift+Alt+N", "CommandOrControl+Alt+J", "CommandOrControl+Alt+F12"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyState {
    pub hotkey: String,
    pub registered: bool,
    pub fallback: bool,
}

impl HotkeyState {
    pub fn none(preferred: &str) -> Self {
        Self { hotkey: preferred.to_owned(), registered: false, fallback: false }
    }

    pub fn tooltip(&self, mac: bool) -> String {
        let shown = if self.registered { display_accelerator(&self.hotkey, mac) } else { "hotkey unavailable".to_owned() };
        format!("Notes  ({shown})")
    }
}

pub trait Registrar {
    fn unregister_all(&mut self);
    fn register(&mut self, accelerator: &str) -> bool;
}

pub fn register_hotkey(registrar: &mut dyn Registrar, preferred: &str) -> HotkeyState {
    registrar.unregister_all();
    let candidates = std::iter::once(preferred).chain(HOTKEY_FALLBACKS.into_iter().filter(|k| *k != preferred));
    for accelerator in candidates {
        if registrar.register(accelerator) {
            return HotkeyState { hotkey: accelerator.to_owned(), registered: true, fallback: accelerator != preferred };
        }
    }
    HotkeyState::none(preferred)
}

pub struct SystemHotkeys {
    manager: Option<global_hotkey::GlobalHotKeyManager>,
    registered: Vec<global_hotkey::hotkey::HotKey>,
}

impl SystemHotkeys {
    pub fn new() -> Self {
        Self { manager: global_hotkey::GlobalHotKeyManager::new().ok(), registered: Vec::new() }
    }
}

impl Default for SystemHotkeys {
    fn default() -> Self {
        Self::new()
    }
}

impl Registrar for SystemHotkeys {
    fn unregister_all(&mut self) {
        if let Some(manager) = &self.manager {
            let _ = manager.unregister_all(&self.registered);
        }
        self.registered.clear();
    }

    fn register(&mut self, accelerator: &str) -> bool {
        let (Some(manager), Ok(hotkey)) = (&self.manager, accelerator.parse::<global_hotkey::hotkey::HotKey>()) else { return false };
        if manager.register(hotkey).is_err() {
            return false;
        }
        self.registered.push(hotkey);
        true
    }
}
