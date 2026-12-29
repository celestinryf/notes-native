use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

pub use notes_core::control::DATA_DIR_VAR as DATA_DIR_ENV;

pub const APP_FOLDER: &str = "notes-app";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    MacOs,
    Linux,
}

impl Os {
    pub const CURRENT: Self = if cfg!(windows) {
        Self::Windows
    } else if cfg!(target_os = "macos") {
        Self::MacOs
    } else {
        Self::Linux
    };
}

pub type Env<'a> = &'a dyn Fn(&str) -> Option<OsString>;

fn set(env: Env<'_>, name: &str) -> Option<PathBuf> {
    env(name).filter(|value| !value.is_empty()).map(PathBuf::from)
}

pub fn app_data(os: Os, env: Env<'_>, home: Option<&Path>) -> Option<PathBuf> {
    match os {
        Os::Windows => set(env, "APPDATA").or_else(|| home.map(|home| home.join("AppData").join("Roaming"))),
        Os::MacOs => home.map(|home| home.join("Library").join("Application Support")),
        Os::Linux => set(env, "XDG_CONFIG_HOME").or_else(|| home.map(|home| home.join(".config"))),
    }
}

pub fn notes_app_folder(os: Os, env: Env<'_>, home: Option<&Path>) -> Option<PathBuf> {
    set(env, DATA_DIR_ENV).or_else(|| app_data(os, env, home).map(|dir| dir.join(APP_FOLDER)))
}

pub fn default_folder(os: Os, env: Env<'_>, home: Option<&Path>) -> io::Result<PathBuf> {
    let dir = notes_app_folder(os, env, home).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "there is no home folder to find notes-app's data folder in"))?;
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn system_env(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}
