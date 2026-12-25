use std::io;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, App, Global, Task, WeakEntity};
use notes_core::control::{ControlHost, ControlServer, Limits, NO_CONTROL_VAR, NoteRow, Outcome, StartOptions, start_control};
use serde_json::Value;

use crate::window::NotesWindow;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const POLL: Duration = Duration::from_millis(100);
pub const CLOSING: &str = "Notes is closing.";
pub const NO_UPDATE: &str = "This version of Notes does not update itself. Install the new version by hand.";
pub const NO_RESTART: &str = "This version of Notes does not restart itself. Quit it and start it again.";

pub enum HostCall {
    Status(mpsc::Sender<Value>),
    Notes(mpsc::Sender<Vec<NoteRow>>),
    KeepOut(String, bool, mpsc::Sender<Result<(), String>>),
    Remote(mpsc::Sender<String>),
    SetRemote(String, mpsc::Sender<Result<(), String>>),
}

pub struct AppHost {
    calls: Mutex<mpsc::Sender<HostCall>>,
}

impl AppHost {
    fn ask<T>(&self, call: impl FnOnce(mpsc::Sender<T>) -> HostCall) -> Option<T> {
        let (reply, answer) = mpsc::channel();
        self.calls.lock().unwrap_or_else(PoisonError::into_inner).send(call(reply)).ok()?;
        answer.recv().ok()
    }
}

impl ControlHost for AppHost {
    fn status(&self) -> Result<Value, String> {
        self.ask(HostCall::Status).ok_or_else(|| CLOSING.to_owned())
    }

    fn notes(&self) -> Result<Vec<NoteRow>, String> {
        self.ask(HostCall::Notes).ok_or_else(|| CLOSING.to_owned())
    }

    fn set_keep_out(&self, id: &str, on: bool) -> Result<(), String> {
        self.ask(|reply| HostCall::KeepOut(id.to_owned(), on, reply)).unwrap_or_else(|| Err(CLOSING.to_owned()))
    }

    fn remote(&self) -> String {
        self.ask(HostCall::Remote).unwrap_or_default()
    }

    fn set_remote(&self, url: &str) -> Result<(), String> {
        self.ask(|reply| HostCall::SetRemote(url.to_owned(), reply)).unwrap_or_else(|| Err(CLOSING.to_owned()))
    }

    fn update(&self) -> Outcome {
        Outcome { ok: false, error: Some(NO_UPDATE.to_owned()), restarting: false }
    }

    fn restart(&self) -> Outcome {
        Outcome { ok: false, error: Some(NO_RESTART.to_owned()), restarting: false }
    }
}

pub struct Control {
    server: ControlServer,
    _answers: Task<()>,
}

impl Global for Control {}

impl Control {
    pub fn server(&self) -> &ControlServer {
        &self.server
    }

    pub fn close(&self) {
        self.server.close();
    }
}

pub fn wanted(holds_lock: bool, no_control: Option<&str>) -> bool {
    holds_lock && no_control != Some("1")
}

pub fn no_control_setting() -> Option<String> {
    std::env::var(NO_CONTROL_VAR).ok()
}

pub fn serve(handle: AnyWindowHandle, view: WeakEntity<NotesWindow>, data_dir: PathBuf, limits: Limits, cx: &mut App) -> io::Result<Control> {
    let (calls, incoming) = mpsc::channel::<HostCall>();
    let server = start_control(StartOptions { data_dir, host: Arc::new(AppHost { calls: Mutex::new(calls) }), token: None, version: VERSION.to_owned(), limits })?;
    let answers = cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(POLL).await;
            loop {
                match incoming.try_recv() {
                    Ok(call) => {
                        let view = view.clone();
                        let _ = handle.update(cx, move |_, window, cx| {
                            if let Some(view) = view.upgrade() {
                                view.update(cx, |view, cx| view.control_call(call, window, cx));
                            }
                        });
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => return,
                }
            }
        }
    });
    Ok(Control { server, _answers: answers })
}
