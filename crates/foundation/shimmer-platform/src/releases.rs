//! Looks for a newer release of Shimmer RGB on GitHub: the release list is the only thing asked
//! for, with a generic client name and nothing about the user or the devices. Windows' own
//! curl.exe fetches.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const RELEASES: &str = "https://api.github.com/repos/Armin-GS/shimmer-rgb/releases?per_page=30";
/// Where a release's files are fetched from; a list naming any other place offers nothing.
const FILES: &str = "https://github.com/Armin-GS/";
const NO_WINDOW: u32 = 0x0800_0000;

/// A release newer than this version.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// The release page with its notes.
    pub page: String,
    /// The package and its checksum file: the installer for an installed copy, else the zip.
    pub package: String,
    pub checksum: String,
}

/// A version's order: major, minor, patch, then pre-release (beta below rc below none).
fn order(v: &str) -> Option<([u64; 3], (u8, u64))> {
    let v = v.trim_start_matches('v');
    let (core, pre) = v.split_once('-').map_or((v, None), |(c, p)| (c, Some(p)));
    let mut n = core.split('.').map(|p| p.parse().ok());
    let core = [n.next()??, n.next()??, n.next()??];
    let pre = match pre {
        None => (3, 0),
        Some(p) => {
            let (kind, num) = p.split_once('.').unwrap_or((p, "0"));
            let rank = match kind {
                "rc" => 2,
                "beta" => 1,
                _ => 0,
            };
            (rank, num.parse().unwrap_or(0))
        }
    };
    Some((core, pre))
}

/// Whether version `a` comes after version `b`.
pub fn newer(a: &str, b: &str) -> bool {
    matches!((order(a), order(b)), (Some(a), Some(b)) if a > b)
}

/// The newest release after `current` in GitHub's release list (JSON), betas and release
/// candidates only with `betas`; the installer for an installed copy (`installed`), else the zip.
pub fn pick(list: &str, current: &str, betas: bool, installed: bool) -> Option<Release> {
    let list: serde_json::Value = serde_json::from_str(list).ok()?;
    let want = if installed {
        "-setup.msi"
    } else {
        "-portable.zip"
    };
    list.as_array()?
        .iter()
        .filter(|r| !r["draft"].as_bool().unwrap_or(true))
        .filter(|r| betas || !r["prerelease"].as_bool().unwrap_or(true))
        .filter_map(|r| {
            let version = r["tag_name"].as_str()?.trim_start_matches('v').to_string();
            let assets = r["assets"].as_array()?;
            let url = |end: &str| {
                assets
                    .iter()
                    .find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(end)))
                    .and_then(|a| a["browser_download_url"].as_str())
                    .filter(|u| u.starts_with(FILES))
                    .map(str::to_string)
            };
            Some(Release {
                page: r["html_url"].as_str()?.to_string(),
                package: url(want)?,
                checksum: url(&format!("{want}.sha256"))?,
                version,
            })
        })
        .filter(|r| newer(&r.version, current))
        .max_by(|a, b| order(&a.version).cmp(&order(&b.version)))
}

/// Windows' own curl.exe fetching `url`, into `to` or returned.
pub fn fetch(url: &str, to: Option<&Path>) -> Result<Vec<u8>, String> {
    let curl = system_dir().join("curl.exe");
    let mut c = Command::new(curl);
    c.args(["-sSfL", "--proto", "=https", "--proto-redir", "=https"]);
    c.args(["--max-time", "900", "-A", "Shimmer-RGB", url]);
    if let Some(to) = to {
        c.arg("-o").arg(to);
    }
    let out = c
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(out.stdout)
}

/// The folder this program runs from.
pub fn app_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

/// Whether this copy was installed rather than unzipped: it runs from Program Files, or from the
/// folder the installer wrote down.
pub fn installed() -> bool {
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    let Some(dir) = app_dir() else { return false };
    let chosen = crate::reg_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\Shimmer RGB", "InstallFolder");
    let programs = ["ProgramFiles", "ProgramW6432"].map(|v| std::env::var(v).ok());
    is_installed(&dir, chosen.as_deref(), programs.iter().flatten())
}

fn is_installed<'a>(
    dir: &Path,
    chosen: Option<&str>,
    mut programs: impl Iterator<Item = &'a String>,
) -> bool {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    let dir = lower(dir);
    chosen.is_some_and(|c| dir == lower(Path::new(c)))
        || programs.any(|p| dir.starts_with(lower(Path::new(p))))
}

/// Asks GitHub for the newest release after `current`; `Ok(None)` when this is the newest.
pub fn check(current: &str, betas: bool) -> Result<Option<Release>, String> {
    // a simulation stays off the internet: the world says what is out
    #[cfg(feature = "sim")]
    let list = crate::sim::world()["releases"].to_string();
    #[cfg(not(feature = "sim"))]
    let list = String::from_utf8_lossy(&fetch(RELEASES, None)?).into_owned();
    Ok(pick(&list, current, betas, installed()))
}

/// Windows' System32 folder as Windows gives it, whatever the environment says.
fn system_dir() -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut dir = [0u16; 260];
    // SAFETY: writes at most the length given
    let n = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
    std::ffi::OsString::from_wide(&dir[..n.min(dir.len())]).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_installed_copy_is_known_in_program_files_and_in_a_folder_of_the_users_choice() {
        let programs = [r"C:\Program Files".to_string()];
        let installed = |dir: &str, chosen| is_installed(Path::new(dir), chosen, programs.iter());
        assert!(installed(r"c:\program files\Shimmer RGB", None));
        // the installer writes the folder with a backslash at its end
        assert!(installed(
            r"D:\Apps\Shimmer RGB",
            Some(r"d:\apps\shimmer rgb\")
        ));
        // unzipped, also beside an installed copy
        assert!(!installed(r"D:\Apps\Shimmer RGB", None));
        assert!(!installed(
            r"D:\Zip\Shimmer RGB",
            Some(r"D:\Apps\Shimmer RGB\")
        ));
        assert!(!installed(r"C:\Program Files (x86)\Shimmer RGB", None));
    }

    #[test]
    fn versions_order_by_semver_with_betas_before_release_candidates_before_releases() {
        assert!(newer("0.1.0-beta.5", "0.1.0-beta.4"));
        assert!(newer("0.1.0-beta.10", "0.1.0-beta.9"));
        assert!(newer("0.1.0-rc.1", "0.1.0-beta.9"));
        assert!(newer("0.1.0", "0.1.0-rc.3"));
        assert!(newer("v0.2.0-beta.1", "0.1.9"));
        assert!(!newer("0.1.0-beta.4", "0.1.0-beta.4"));
        assert!(!newer("0.1.0", "0.1.1-beta.1"));
        assert!(!newer("nonsense", "0.1.0"));
    }

    #[test]
    fn the_newest_wanted_release_and_its_package_are_picked() {
        let rel = |tag: &str, pre: bool| {
            format!(
                r#"{{"tag_name":"{tag}","draft":false,"prerelease":{pre},"html_url":"https://x/{tag}","assets":[
                {{"name":"Shimmer-RGB-{tag}-portable.zip","browser_download_url":"https://github.com/Armin-GS/x/{tag}.zip"}},
                {{"name":"Shimmer-RGB-{tag}-portable.zip.sha256","browser_download_url":"https://github.com/Armin-GS/x/{tag}.zip.sha256"}},
                {{"name":"Shimmer-RGB-{tag}-setup.msi","browser_download_url":"https://github.com/Armin-GS/x/{tag}.msi"}},
                {{"name":"Shimmer-RGB-{tag}-setup.msi.sha256","browser_download_url":"https://github.com/Armin-GS/x/{tag}.msi.sha256"}}]}}"#
            )
        };
        let list = format!(
            "[{},{},{}]",
            rel("v0.2.0-beta.1", true),
            rel("v0.1.0", false),
            rel("v0.1.0-beta.4", true)
        );
        // betas off: the newest full release
        let r = pick(&list, "0.1.0-beta.4", false, false).unwrap();
        assert_eq!(
            (r.version.as_str(), r.package.as_str()),
            ("0.1.0", "https://github.com/Armin-GS/x/v0.1.0.zip")
        );
        // betas on, installed: the newest beta's installer and its checksum
        let r = pick(&list, "0.1.0-beta.4", true, true).unwrap();
        assert_eq!(r.version, "0.2.0-beta.1");
        assert_eq!(
            r.checksum,
            "https://github.com/Armin-GS/x/v0.2.0-beta.1.msi.sha256"
        );
        // a file kept anywhere else is not fetched
        let other = list.replace("https://github.com/Armin-GS/", "https://example.com/");
        assert_eq!(pick(&other, "0.1.0-beta.4", true, true), None);
        // already the newest
        assert_eq!(pick(&list, "0.2.0-beta.1", true, false), None);
        assert_eq!(pick("not json", "0.1.0", true, false), None);
    }
}
