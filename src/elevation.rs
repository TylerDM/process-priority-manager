//! Whether the app runs with administrator rights, and restarting it with
//! them. The app starts unelevated (see app.manifest) so it opens without a
//! UAC prompt; saving to HKLM is what needs the rights.

use crate::package;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

pub fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut returned = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(std::ptr::from_mut(&mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
        .is_ok();
        _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

/// Starts a second, elevated copy of the app. Returns false if it didn't
/// start, which includes the user choosing No at the UAC prompt; the caller
/// exits only on true.
pub fn relaunch_elevated() -> bool {
    // Packaged, the exe must be started through the execution alias, or the
    // elevated copy would run without package identity.
    let exe = if package::is_packaged() {
        package::alias_path()
    } else {
        std::env::current_exe().ok()
    };
    let Some(exe) = exe else {
        return false;
    };
    let exe = HSTRING::from(exe.as_os_str());
    // ShellExecute returns a value above 32 on success.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            &exe,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    result.0 as usize > 32
}
