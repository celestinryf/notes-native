use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};

use async_channel::Sender;
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{NotificationSetting, ToastDismissalReason, ToastDismissedEventArgs, ToastFailedEventArgs, ToastNotification, ToastNotificationManager};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    GetCurrentProcessExplicitAppUserModelID, IShellItem, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW,
    SHCreateItemFromParsingName, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HICON, HWND_MESSAGE, IDI_APPLICATION, LoadIconW, MSG, PostMessageW, PostQuitMessage,
    RegisterClassW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW,
};
use windows::core::{HSTRING, IInspectable, PCWSTR, h, w};

use super::{Notice, Notifier, Told, fill_wide};

const BALLOON_EVENT: u32 = WM_APP + 1;
const BALLOON_CLASS: PCWSTR = w!("notes_reminder");
const BALLOON_ID: u32 = 1;
const CLICKED: i32 = 1;
const CLOSED: i32 = 0;
const EXE_ICON: usize = 1;
const OFF_FOR_NOTES: &str = "Notifications from Notes are off in Windows Settings.";
const OFF_FOR_USER: &str = "Notifications are off in Windows Settings.";
const OFF_BY_POLICY: &str = "A policy on this PC keeps notifications off.";
const NOT_TAKEN: &str = "Windows did not take the notification.";

enum Ended {
    Clicked,
    Closed,
    Refused(String),
}

#[derive(Clone, Default)]
struct Balloons(Arc<Mutex<Vec<(String, usize)>>>);

impl Balloons {
    fn open(&self) -> MutexGuard<'_, Vec<(String, usize)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take_away(&self, goes: impl Fn(&str) -> bool) {
        for (_, window) in self.open().extract_if(.., |(id, _)| goes(id)) {
            let window = HWND(std::ptr::with_exposed_provenance_mut(window));
            let icon = icon_of(window);
            let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &raw const icon) };
            let _ = unsafe { PostMessageW(Some(window), BALLOON_EVENT, WPARAM(0), LPARAM(isize::try_from(WM_RBUTTONUP).unwrap_or_default())) };
        }
    }
}

pub struct SystemNotifier {
    tell: Sender<Told>,
    balloons: Balloons,
}

impl SystemNotifier {
    pub fn new(tell: Sender<Told>) -> Self {
        Self { tell, balloons: Balloons::default() }
    }
}

fn refusal(err: &windows::core::Error) -> Ended {
    Ended::Refused(format!("Windows did not show the notification: {}", err.message()))
}

fn app_id() -> Option<HSTRING> {
    let text = unsafe { GetCurrentProcessExplicitAppUserModelID() }.ok()?;
    let id = unsafe { text.to_hstring() };
    unsafe { CoTaskMemFree(Some(text.0.cast())) };
    (!id.is_empty()).then_some(id)
}

fn in_start_menu(id: &HSTRING) -> bool {
    let name = HSTRING::from(format!("shell:AppsFolder\\{id}"));
    unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(&name, None) }.is_ok()
}

fn toast_text(notice: &Notice) -> windows::core::Result<XmlDocument> {
    let document = XmlDocument::new()?;
    let toast = document.CreateElement(h!("toast"))?;
    document.AppendChild(&toast)?;
    let visual = document.CreateElement(h!("visual"))?;
    toast.AppendChild(&visual)?;
    let binding = document.CreateElement(h!("binding"))?;
    binding.SetAttribute(h!("template"), h!("ToastGeneric"))?;
    visual.AppendChild(&binding)?;
    for line in [&notice.title, &notice.body] {
        let text = document.CreateElement(h!("text"))?;
        text.SetInnerText(&HSTRING::from(line.as_str()))?;
        binding.AppendChild(&text)?;
    }
    Ok(document)
}

fn toast(id: &HSTRING, notice: &Notice) -> windows::core::Result<Ended> {
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(id)?;
    match notifier.Setting() {
        Ok(NotificationSetting::DisabledForApplication) => return Ok(Ended::Refused(OFF_FOR_NOTES.to_owned())),
        Ok(NotificationSetting::DisabledForUser) => return Ok(Ended::Refused(OFF_FOR_USER.to_owned())),
        Ok(NotificationSetting::DisabledByGroupPolicy) => return Ok(Ended::Refused(OFF_BY_POLICY.to_owned())),
        _ => {}
    }
    let toast = ToastNotification::CreateToastNotification(&toast_text(notice)?)?;
    let (send, ended) = mpsc::channel();
    let clicked = send.clone();
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
        let _ = clicked.send(Ended::Clicked);
        Ok(())
    }))?;
    let closed = send.clone();
    toast.Dismissed(&TypedEventHandler::<ToastNotification, ToastDismissedEventArgs>::new(move |_, args| {
        let waits_in_the_notification_center = args.as_ref().is_some_and(|args| args.Reason().is_ok_and(|reason| reason == ToastDismissalReason::TimedOut));
        if !waits_in_the_notification_center {
            let _ = closed.send(Ended::Closed);
        }
        Ok(())
    }))?;
    toast.Failed(&TypedEventHandler::<ToastNotification, ToastFailedEventArgs>::new(move |_, args| {
        let code = args.as_ref().and_then(|args| args.ErrorCode().ok());
        let _ = send.send(code.map_or_else(|| Ended::Refused(NOT_TAKEN.to_owned()), |code| refusal(&windows::core::Error::from_hresult(code))));
        Ok(())
    }))?;
    notifier.Show(&toast)?;
    Ok(ended.recv().unwrap_or(Ended::Closed))
}

unsafe extern "system" fn balloon_window(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message != BALLOON_EVENT {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match u32::try_from(lparam.0) {
        Ok(NIN_BALLOONUSERCLICK | WM_LBUTTONUP) => unsafe { PostQuitMessage(CLICKED) },
        Ok(WM_RBUTTONUP) => unsafe { PostQuitMessage(CLOSED) },
        _ => {}
    }
    LRESULT(0)
}

fn exe_icon() -> HICON {
    let own = unsafe { GetModuleHandleW(None) }.and_then(|exe| unsafe { LoadIconW(Some(exe.into()), PCWSTR(std::ptr::without_provenance(EXE_ICON))) });
    own.or_else(|_| unsafe { LoadIconW(None, IDI_APPLICATION) }).unwrap_or_default()
}

fn icon_of(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: u32::try_from(size_of::<NOTIFYICONDATAW>()).unwrap_or_default(), hWnd: window, uID: BALLOON_ID, ..NOTIFYICONDATAW::default() }
}

fn balloon(notice: &Notice, balloons: &Balloons) -> windows::core::Result<Ended> {
    let exe = unsafe { GetModuleHandleW(None) }?;
    let class = WNDCLASSW { lpfnWndProc: Some(balloon_window), hInstance: exe.into(), lpszClassName: BALLOON_CLASS, ..WNDCLASSW::default() };
    unsafe { RegisterClassW(&raw const class) };
    let window =
        unsafe { CreateWindowExW(WINDOW_EX_STYLE::default(), BALLOON_CLASS, None, WINDOW_STYLE::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(exe.into()), None) }?;
    let mut data = NOTIFYICONDATAW { uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_INFO, uCallbackMessage: BALLOON_EVENT, hIcon: exe_icon(), ..icon_of(window) };
    fill_wide(&mut data.szTip, &notice.title);
    fill_wide(&mut data.szInfoTitle, &notice.title);
    fill_wide(&mut data.szInfo, &notice.body);
    let ended = if unsafe { Shell_NotifyIconW(NIM_ADD, &raw const data) }.as_bool() {
        let exposed = window.0.expose_provenance();
        balloons.open().push((notice.id.clone(), exposed));
        let mut message = MSG::default();
        while unsafe { GetMessageW(&raw mut message, None, 0, 0) }.0 > 0 {
            unsafe { DispatchMessageW(&raw const message) };
        }
        balloons.open().retain(|(_, open)| *open != exposed);
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &raw const data) };
        if message.wParam.0 == usize::try_from(CLICKED).unwrap_or_default() { Ended::Clicked } else { Ended::Closed }
    } else {
        Ended::Refused(NOT_TAKEN.to_owned())
    };
    let _ = unsafe { DestroyWindow(window) };
    Ok(ended)
}

fn show(notice: &Notice, balloons: &Balloons) -> Ended {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let shown = match app_id().filter(in_start_menu) {
        Some(id) => toast(&id, notice),
        None => balloon(notice, balloons),
    };
    shown.unwrap_or_else(|err| refusal(&err))
}

impl Notifier for SystemNotifier {
    fn prepare(&self) {}

    fn show(&self, notice: Notice) {
        let tell = self.tell.clone();
        let balloons = self.balloons.clone();
        let (id, at) = (notice.id.clone(), notice.at);
        let started = std::thread::Builder::new().name("reminder".to_owned()).spawn(move || {
            let told = match show(&notice, &balloons) {
                Ended::Clicked => Told::Clicked { id: notice.id },
                Ended::Refused(reason) => Told::Refused { id: notice.id, at, reason },
                Ended::Closed => return,
            };
            let _ = tell.try_send(told);
        });
        if let Err(err) = started {
            let _ = self.tell.try_send(Told::Refused { id, at, reason: err.to_string() });
        }
    }

    fn forget(&self, id: &str) {
        self.balloons.take_away(|open| open == id);
    }

    fn close(&self) {
        self.balloons.take_away(|_| true);
    }
}
