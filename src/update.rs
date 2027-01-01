//! Checks GitHub for a newer release and installs its MSI.
//!
//! The calls block, so the window runs them with `spawn_background`.

use crate::http;
use std::path::{Path, PathBuf};

/// Redirects to the newest release's installer, whose address names the
/// version: `.../releases/download/v1.2.3/ProcessPriorityManager.msi`. The
/// release workflow always gives the installer this name. GitHub's API would
/// say the same, but it allows only 60 requests an hour per network.
const LATEST_MSI: &str = "https://github.com/TylerDM/process-priority-manager/releases/latest/download/ProcessPriorityManager.msi";

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// Without the leading "v", e.g. "0.2.0".
    pub version: String,
    pub msi_url: String,
}

fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.trim_start_matches('v').splitn(3, '.');
    let mut next = || parts.next()?.parse().ok();
    Some((next()?, next()?, next()?))
}

/// The latest release, if it's newer than this build.
pub fn check() -> Result<Option<Release>, String> {
    Ok(latest()?.filter(|release| is_newer(&release.version, CURRENT_VERSION)))
}

fn is_newer(version: &str, current: &str) -> bool {
    parse_version(version) > parse_version(current)
}

fn latest() -> Result<Option<Release>, String> {
    let (status, location) = http::redirect(LATEST_MSI).map_err(|e| {
        format!("GitHub couldn't be reached. Check your internet connection and try again. ({e})")
    })?;
    release_from(status, location)
}

/// Reads the release from GitHub's answer to `LATEST_MSI`.
fn release_from(status: u32, location: Option<String>) -> Result<Option<Release>, String> {
    match (status, location) {
        (301 | 302 | 303 | 307 | 308, Some(msi_url)) => {
            let version = msi_url
                .split_once("/releases/download/v")
                .and_then(|(_, rest)| rest.split_once('/'))
                .map(|(version, _)| version)
                .filter(|version| parse_version(version).is_some())
                .ok_or("GitHub sent an unexpected reply. Try again later.")?
                .to_string();
            Ok(Some(Release { version, msi_url }))
        }
        // No releases published yet.
        (404, _) => Ok(None),
        (403 | 429, _) => Err(
            "GitHub is getting too many requests from your network. Try again in an hour.".into(),
        ),
        _ => Err(format!(
            "GitHub is having a problem (HTTP {status}). Try again later."
        )),
    }
}
/// Downloads the release's MSI into the temp folder.
pub fn download(release: &Release) -> Result<PathBuf, String> {
    let (status, body) = http::get(&release.msi_url)?;
    if status != 200 {
        return Err(format!("Downloading the installer returned HTTP {status}"));
    }
    let path = std::env::temp_dir().join(format!("ProcessPriorityManager-{}.msi", release.version));
    std::fs::write(&path, body).map_err(|e| format!("Couldn't save the installer: {e}"))?;
    Ok(path)
}

/// Starts the installer; the caller exits so it can replace the exe. The MSI
/// is per-machine, so Windows asks for admin rights unless the app already
/// has them; when it's done it starts the new version (see
/// installer/ProcessPriorityManager.wxs).
pub fn install(msi: &Path) -> std::io::Result<()> {
    std::process::Command::new("msiexec.exe")
        .arg("/i")
        .arg(msi)
        .args(["/passive", "/norestart"])
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Talks to GitHub, so it only runs when asked:
    /// `cargo test -- --ignored live_check`.
    #[test]
    #[ignore]
    fn live_check() {
        let release = latest().unwrap().unwrap();
        let (status, body) = http::get(&release.msi_url).unwrap();
        assert_eq!(status, 200);
        // The signature every MSI starts with.
        assert!(body.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]));
    }

    #[test]
    fn reads_the_release_from_the_redirect() {
        let url = "https://github.com/o/r/releases/download/v1.10.2/ProcessPriorityManager.msi";
        let release = release_from(302, Some(url.into())).unwrap().unwrap();
        assert_eq!(release.version, "1.10.2");
        assert_eq!(release.msi_url, url);
        assert!(is_newer(&release.version, "1.9.9"));
        assert!(!is_newer(&release.version, "1.10.2"));
    }

    #[test]
    fn other_answers_are_no_release_or_an_error() {
        assert_eq!(release_from(404, None), Ok(None));
        assert!(release_from(302, Some("https://github.com/login".into())).is_err());
        for status in [200, 302, 403, 429, 500] {
            assert!(release_from(status, None).is_err());
        }
    }

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(parse_version("v0.10.2"), Some((0, 10, 2)));
        assert!(parse_version("v0.10.0") > parse_version("0.9.9"));
        assert_eq!(parse_version("latest"), None);
    }
}
