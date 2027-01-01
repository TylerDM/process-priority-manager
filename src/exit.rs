//! Makes sure the process ends when its window closes.
//!
//! WinUI can crash while it tears a window down with a dialog open, and
//! `windows-reactor` then quits through a chain of queued callbacks; if one
//! is lost, the message loop runs on with no window. Either leaves a hidden
//! process behind. Nothing here needs the teardown, so the window's close
//! request ends the process before it starts. In case the window goes some
//! other way, a thread also watches it and ends the process once it's gone.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::thread;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, TerminateProcess};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, EnumWindows, GWLP_WNDPROC, GetClassNameW, GetWindowThreadProcessId, IsWindow,
    SetWindowLongPtrW, WM_CLOSE, WM_DESTROY, WNDPROC,
};
use windows::core::BOOL;

/// The class WinUI gives a desktop app's main window.
const WINDOW_CLASS: &str = "WinUIDesktopWin32WindowClass";
const POLL: Duration = Duration::from_millis(250);
/// How long the normal way out gets once the window is gone.
const GRACE: Duration = Duration::from_secs(3);

/// Ends the process at once. `std::process::exit` runs every DLL's shutdown
/// code after stopping the other threads, which can hang. Nothing needs that
/// code: settings are written to the registry as they change.
pub fn now(code: u32) -> ! {
    unsafe {
        _ = TerminateProcess(GetCurrentProcess(), code);
    }
    // Not reached: ending the current process doesn't return.
    std::process::abort()
}

/// The window procedure `on_close_request` replaced.
static PREVIOUS: AtomicIsize = AtomicIsize::new(0);

/// Ends the process as soon as `window` is asked to close. Call it once, on
/// the window's own thread.
pub fn on_close_request(window: HWND) {
    unsafe extern "system" fn procedure(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if matches!(message, WM_CLOSE | WM_DESTROY) {
            now(0);
        }
        // SAFETY: the value SetWindowLongPtrW returned for this window, which
        // is either null or its previous window procedure.
        unsafe {
            let previous: WNDPROC = std::mem::transmute(PREVIOUS.load(Ordering::Relaxed));
            CallWindowProcW(previous, window, message, wparam, lparam)
        }
    }

    // No message can arrive in between: they come in on this same thread.
    let previous =
        unsafe { SetWindowLongPtrW(window, GWLP_WNDPROC, procedure as *const () as isize) };
    PREVIOUS.store(previous, Ordering::Relaxed);
}

/// Starts the thread that ends the process once its window is gone.
pub fn when_window_closes() {
    thread::spawn(|| {
        wait_for_close(WINDOW_CLASS);
        thread::sleep(GRACE);
        now(0);
    });
}

/// Waits for this process to open a window of `class`, then for that window
/// to be destroyed. A hidden or minimized window still counts as open.
fn wait_for_close(class: &str) {
    let window = loop {
        if let Some(window) = find_window(class) {
            break window;
        }
        thread::sleep(POLL);
    };
    while is_ours(window) {
        thread::sleep(POLL);
    }
}

/// Whether `window` exists and belongs to this process. Windows can give a
/// destroyed window's handle to another program's new one.
fn is_ours(window: HWND) -> bool {
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        IsWindow(Some(window)).as_bool() && process == GetCurrentProcessId()
    }
}

fn find_window(class: &str) -> Option<HWND> {
    struct Search<'a> {
        class: &'a str,
        found: Option<HWND>,
    }

    unsafe extern "system" fn check(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `search` is the `Search` below, which outlives EnumWindows.
        let search = unsafe { &mut *(search.0 as *mut Search) };
        let mut name = [0; 64];
        let length = unsafe { GetClassNameW(window, &mut name) } as usize;
        if is_ours(window) && String::from_utf16_lossy(&name[..length]) == search.class {
            search.found = Some(window);
        }
        search.found.is_none().into()
    }

    let mut search = Search { class, found: None };
    // Stopping early, once found, also reports an error.
    unsafe {
        _ = EnumWindows(
            Some(check),
            LPARAM(std::ptr::from_mut(&mut search) as isize),
        );
    }
    search.found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
    };
    use windows::core::w;

    #[test]
    fn returns_only_once_the_window_is_destroyed() {
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("never shown"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                10,
                10,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();
        let (sender, closed) = mpsc::channel();
        thread::spawn(move || {
            wait_for_close("Static");
            sender.send(()).unwrap();
        });
        // Hidden, but still open.
        assert!(closed.recv_timeout(POLL * 3).is_err());
        unsafe { DestroyWindow(window) }.unwrap();
        closed.recv_timeout(Duration::from_secs(5)).unwrap();
    }
}
