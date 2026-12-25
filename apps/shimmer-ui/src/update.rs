// ── Updates ─────────────────────────────────────────────────────────
//
// Installs a release `shimmer_platform::releases` found: a small PowerShell script does it once
// this window and the background program have closed, then starts the new version and deletes the
// download.

use shimmer_platform::releases::{Release, app_dir, fetch};
use std::os::windows::process::CommandExt;
use std::process::Command;

const NO_WINDOW: u32 = 0x0800_0000;

/// Downloads `r` and starts the script that installs it once this window and the background
/// program have quit; the caller then quits both.
pub fn start_install(r: &Release) -> Result<(), String> {
    if cfg!(feature = "sim") {
        return Err("not in a simulation".into());
    }
    let app = app_dir().ok_or("The program folder is unknown")?;
    let dir = std::env::temp_dir().join("Shimmer RGB update");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = |url: &str| url.rsplit('/').next().unwrap_or("package").to_string();
    let (package, sum) = (dir.join(name(&r.package)), dir.join(name(&r.checksum)));
    fetch(&r.package, Some(&package))?;
    fetch(&r.checksum, Some(&sum))?;
    let script = dir.join("update.ps1");
    std::fs::write(&script, include_str!("update.ps1")).map_err(|e| e.to_string())?;
    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(&script)
        .arg("-App")
        .arg(&app)
        .arg("-Package")
        .arg(&package)
        .arg("-Sum")
        .arg(&sum)
        .creation_flags(NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
