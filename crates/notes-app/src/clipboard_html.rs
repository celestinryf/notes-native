use std::rc::Rc;

use gpui_kit::{App, Global, Task};

pub type ReadHtml = Rc<dyn Fn(&mut App) -> Task<Option<String>>>;

pub struct HtmlSource(pub ReadHtml);

impl Global for HtmlSource {}

pub fn clipboard_html(cx: &mut App) -> Task<Option<String>> {
    match cx.try_global::<HtmlSource>().map(|source| Rc::clone(&source.0)) {
        Some(read) => read(cx),
        None => Task::ready(None),
    }
}

pub fn install(cx: &mut App) {
    cx.set_global(HtmlSource(Rc::new(system::read)));
}

#[cfg(target_os = "linux")]
mod system {
    use std::time::Duration;

    use gpui_kit::{App, Task};

    const LONGEST_WAIT: Duration = Duration::from_secs(2);

    pub fn read(cx: &mut App) -> Task<Option<String>> {
        let (send, answer) = async_channel::bounded(1);
        let late = send.clone();
        std::thread::spawn(move || {
            let html = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get().html());
            let _ = send.send_blocking(html.ok());
        });
        cx.spawn(async move |cx| {
            cx.background_executor().timer(LONGEST_WAIT).await;
            let _ = late.try_send(None);
        })
        .detach();
        cx.spawn(async move |_| answer.recv().await.ok().flatten())
    }
}

#[cfg(target_os = "macos")]
mod system {
    use gpui_kit::{App, Task};
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeHTML};

    pub fn read(_: &mut App) -> Task<Option<String>> {
        let kind = unsafe { NSPasteboardTypeHTML };
        Task::ready(NSPasteboard::generalPasteboard().stringForType(kind).map(|html| html.to_string()))
    }
}

#[cfg(windows)]
mod system {
    use gpui_kit::{App, Task};
    use notes_core::clipboard_html::windows_clipboard_html;
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW};
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::core::w;

    struct Opened;

    impl Opened {
        fn new() -> Option<Self> {
            unsafe { OpenClipboard(None) }.ok().map(|()| Self)
        }
    }

    impl Drop for Opened {
        fn drop(&mut self) {
            let _ = unsafe { CloseClipboard() };
        }
    }

    fn bytes() -> Option<Vec<u8>> {
        let _opened = Opened::new()?;
        let format = unsafe { RegisterClipboardFormatW(w!("HTML Format")) };
        let held = HGLOBAL(unsafe { GetClipboardData(format) }.ok()?.0);
        let size = unsafe { GlobalSize(held) };
        let start = unsafe { GlobalLock(held) }.cast::<u8>();
        if start.is_null() {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(start, size) }.to_vec();
        let _ = unsafe { GlobalUnlock(held) };
        Some(bytes)
    }

    pub fn read(_: &mut App) -> Task<Option<String>> {
        Task::ready(bytes().as_deref().and_then(windows_clipboard_html))
    }
}
