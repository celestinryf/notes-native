use std::io;

#[cfg(unix)]
pub fn is_alive(pid: u32) -> io::Result<bool> {
    let Some(pid) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) else { return Ok(false) };
    match rustix::process::test_kill_process(pid) {
        Ok(()) | Err(rustix::io::Errno::PERM) => Ok(true),
        Err(rustix::io::Errno::SRCH) => Ok(false),
        Err(err) => Err(err.into()),
    }
}

#[cfg(windows)]
pub fn is_alive(pid: u32) -> io::Result<bool> {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    if pid == 0 {
        return Ok(false);
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        let err = io::Error::last_os_error();
        return if err.raw_os_error().and_then(|code| u32::try_from(code).ok()) == Some(ERROR_INVALID_PARAMETER) { Ok(false) } else { Err(err) };
    }
    let mut code = 0_u32;
    let read = unsafe { GetExitCodeProcess(handle, &raw mut code) };
    let failed = (read == 0).then(io::Error::last_os_error);
    unsafe { CloseHandle(handle) };
    match failed {
        Some(err) => Err(err),
        None => Ok(i32::try_from(code).is_ok_and(|code| code == STILL_ACTIVE)),
    }
}
