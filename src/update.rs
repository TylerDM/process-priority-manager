//! Checks GitHub for a newer release and installs its MSI.
//!
//! The calls block, so the window runs them with `spawn_background`.

use crate::http;
use serde::Deserialize;
use std::path::{Path, PathBuf};

const LATEST_RELEASE: &str =
    "https://api.github.com/repos/TylerDM/process-priority-manager/releases/latest";
/// The release workflow always names the installer this.
const ASSET_NAME: &str = "ProcessPriorityManager.msi";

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
    #[derive(Deserialize)]
    struct Asset {
        name: String,
        browser_download_url: String,
    }
    #[derive(Deserialize)]
    struct GitHubRelease {
        tag_name: String,
        assets: Vec<Asset>,
    }

    let (status, body) = http::get(LATEST_RELEASE)?;
    match status {
        200 => {}
        // No releases published yet.
        404 => return Ok(None),
        _ => return Err(format!("GitHub returned HTTP {status}")),
    }
    let release: GitHubRelease =
        serde_json::from_slice(&body).map_err(|e| format!("Unexpected reply from GitHub: {e}"))?;
    let (Some(latest), Some(current)) = (
        parse_version(&release.tag_name),
        parse_version(CURRENT_VERSION),
    ) else {
        return Ok(None);
    };
    if latest <= current {
        return Ok(None);
    }
    let msi = release
        .assets
        .into_iter()
        .find(|asset| asset.name.eq_ignore_ascii_case(ASSET_NAME))
        .ok_or_else(|| format!("Release {} has no {ASSET_NAME}", release.tag_name))?;
    Ok(Some(Release {
        version: release.tag_name.trim_start_matches('v').to_string(),
        msi_url: msi.browser_download_url,
    }))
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
    use super::parse_version;

    /// Talks to GitHub, so it only runs when asked:
    /// `cargo test -- --ignored live_check`.
    #[test]
    #[ignore]
    fn live_check() {
        let result = super::check();
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(parse_version("v0.10.2"), Some((0, 10, 2)));
        assert!(parse_version("v0.10.0") > parse_version("0.9.9"));
        assert_eq!(parse_version("latest"), None);
    }
}
