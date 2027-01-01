//! Whether this copy runs from an MSIX package (the Microsoft Store build)
//! or was installed by the MSI.
//!
//! The same exe goes into both. Packaged, the Store installs updates and the
//! Windows App Runtime, and "Restart as administrator" goes through the
//! package's execution alias so the elevated copy keeps its package identity.

use std::path::PathBuf;
use std::sync::OnceLock;
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;

/// The execution alias in installer/msix/AppxManifest.xml.
const ALIAS: &str = "process-priority-manager.exe";

pub fn is_packaged() -> bool {
    static PACKAGED: OnceLock<bool> = OnceLock::new();
    *PACKAGED.get_or_init(|| {
        let mut length = 0u32;
        // Fails with APPMODEL_ERROR_NO_PACKAGE when there is no package, and
        // asks for a bigger buffer when there is one.
        let status = unsafe { GetCurrentPackageFullName(&mut length, None) };
        status == ERROR_INSUFFICIENT_BUFFER
    })
}

/// The name to show. "Process Priority Manager" was taken in the Store, so the
/// package has its own: `displayName` in installer/msix/store.json.
pub fn app_name() -> &'static str {
    if is_packaged() {
        "Launch Priority Manager"
    } else {
        "Process Priority Manager"
    }
}

/// Where Windows puts the package's execution alias. Starting the alias,
/// unlike the exe inside the package folder, starts the app as the package.
pub fn alias_path() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join(r"Microsoft\WindowsApps")
        .join(ALIAS);
    path.exists().then_some(path)
}
