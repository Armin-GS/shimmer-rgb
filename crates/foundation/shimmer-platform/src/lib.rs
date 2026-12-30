//! Windows wrappers used across the project: the running-app scan, the per-user settings folder,
//! local named pipes, named mutexes shared with other apps, the tray icon, the file dialogs and
//! the start-at-login task.

// in a simulated build the calls to Windows end in `sim`, so what follows them is unused
#![cfg_attr(feature = "sim", allow(unused, unreachable_code))]

mod activity;
mod autostart;
mod dialog;
mod hotkey;
pub mod http;
pub mod releases;
mod service;
#[cfg(feature = "sim")]
pub mod sim;
mod tray;
mod zones;
pub use activity::{
    Activity, activity, apps_with_windows, bring_to_front, display_corner, displays, sdr_white,
};
pub use autostart::{login_task_runs, run_login_task, set_start_at_login, starts_at_login};
pub use dialog::pick_file;
pub use hotkey::hotkey;
pub use service::{DDR4, DDR5, Firmware, as_user, firmware, is_elevated, run_elevated};
pub use tray::{Item as TrayItem, Tray, TrayAction};

use std::fs::File;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Path, PathBuf};

/// Lighting apps that stop Shimmer RGB: they would fight it over the same devices (lower-case
/// image names).
pub const BLOCKING_APPS: [&str; 11] = [
    "signalrgb.exe",
    "armourycrate",
    "ghelper.exe",
    "icue.exe",
    "nzxt cam",
    "ledkeeper",
    "lightkeeperservice",
    "dcv2.exe",
    "awcc",
    "alienfx",
    "alienrgb",
];
/// While OpenRGB runs, Shimmer RGB opens no device itself and lights them through OpenRGB's SDK
/// server.
pub const OPENRGB: &str = "openrgb.exe";
/// Every app that drives the same devices; the probe tools refuse to run beside any of them.
pub const CONFLICTING_APPS: [&str; 12] = [
    OPENRGB,
    BLOCKING_APPS[0],
    BLOCKING_APPS[1],
    BLOCKING_APPS[2],
    BLOCKING_APPS[3],
    BLOCKING_APPS[4],
    BLOCKING_APPS[5],
    BLOCKING_APPS[6],
    BLOCKING_APPS[7],
    BLOCKING_APPS[8],
    BLOCKING_APPS[9],
    BLOCKING_APPS[10],
];

/// The first of `apps` (lower-case parts of image names) with a running process.
pub fn running(apps: &[&str]) -> io::Result<Option<String>> {
    let on = images()?;
    let first = apps.iter().find(|a| on.iter().any(|o| o.contains(*a)));
    Ok(first.map(|a| a.trim_end_matches(".exe").to_string()))
}

/// The program file name of every running process in lower case, from a snapshot of the process
/// list.
pub fn images() -> io::Result<Vec<String>> {
    #[cfg(feature = "sim")]
    return Ok(sim::list("apps").iter().map(|a| a.to_lowercase()).collect());
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    // SAFETY: the snapshot handle is checked and closed below; the entry is a plain struct sized as the API asks
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let mut e: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut all = Vec::new();
    let mut more = unsafe { Process32FirstW(snap, &mut e) } != 0;
    while more {
        let len = (e.szExeFile.iter().position(|&c| c == 0)).unwrap_or(e.szExeFile.len());
        all.push(String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase());
        more = unsafe { Process32NextW(snap, &mut e) } != 0;
    }
    unsafe { CloseHandle(snap) };
    Ok(all)
}

/// The name a person knows a lighting app by, from what `running` returns.
pub fn app_name(app: &str) -> &str {
    match app {
        "openrgb" => "OpenRGB",
        "signalrgb" => "SignalRGB",
        "armourycrate" => "Armoury Crate",
        "ghelper" => "G-Helper",
        "icue" => "iCUE",
        "nzxt cam" => "NZXT CAM",
        "ledkeeper" | "lightkeeperservice" => "MSI Center (Mystic Light)",
        "dcv2" => "MSI Dragon Center",
        "awcc" => "Alienware Command Center",
        "alienfx" | "alienrgb" => "AlienFX tools",
        other => other,
    }
}

/// Opens `url` in the default browser; false if Windows could not.
pub fn open_link(url: &str) -> bool {
    #[cfg(feature = "sim")]
    {
        sim::record("links.log", url);
        return true;
    }
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, url) = (wide("open"), wide(url));
    // SAFETY: null-terminated strings that live through the call
    let done = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // values up to 32 are errors
    done as isize > 32
}

/// Puts `text` on the clipboard; false if another program holds it.
pub fn copy_text(text: &str) -> bool {
    #[cfg(feature = "sim")]
    {
        sim::record("clipboard.log", text);
        return true;
    }
    use windows_sys::Win32::{Foundation::GlobalFree, System::DataExchange::*, System::Memory::*};
    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // SAFETY: the clipboard is opened and closed here; the memory has room for `wide`, and the
    // clipboard owns it once SetClipboardData succeeds, otherwise it is freed here
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        let mut done = false;
        if !mem.is_null() {
            let to = GlobalLock(mem).cast::<u16>();
            if !to.is_null() {
                to.copy_from_nonoverlapping(wide.as_ptr(), wide.len());
                GlobalUnlock(mem);
                done = !SetClipboardData(CF_UNICODETEXT, mem).is_null();
            }
            if !done {
                GlobalFree(mem);
            }
        }
        CloseClipboard();
        done
    }
}

/// The text value `name` under `key` of `root` (`HKEY_LOCAL_MACHINE` or `HKEY_CURRENT_USER`);
/// none when it is missing or empty.
fn reg_string(
    root: windows_sys::Win32::System::Registry::HKEY,
    key: &str,
    name: &str,
) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RRF_RT_REG_SZ, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name) = (wide(key), wide(name));
    let mut text = vec![0u16; 260];
    loop {
        let mut size = (text.len() * 2) as u32;
        // SAFETY: the buffer has the length passed
        let read = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                text.as_mut_ptr().cast(),
                &mut size,
            )
        };
        match read {
            0 => {
                let len = (size as usize / 2).saturating_sub(1);
                let value = String::from_utf16_lossy(&text[..len]);
                return (!value.is_empty()).then_some(value);
            }
            // ERROR_MORE_DATA: `size` is the length it needs
            234 => text.resize(size as usize / 2 + 1, 0),
            _ => return None,
        }
    }
}

/// The names of the keys directly under `key`.
fn reg_keys(root: windows_sys::Win32::System::Registry::HKEY, key: &str) -> Vec<String> {
    use windows_sys::Win32::System::Registry::{
        HKEY, KEY_READ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW,
    };
    let key: Vec<u16> = key.encode_utf16().chain([0]).collect();
    let (mut h, mut names): (HKEY, _) = (std::ptr::null_mut(), Vec::new());
    // SAFETY: the opened key is closed below; each name is read only up to the length written
    unsafe {
        if RegOpenKeyExW(root, key.as_ptr(), 0, KEY_READ, &mut h) != 0 {
            return names;
        }
        for i in 0.. {
            let (mut name, mut len) = ([0u16; 256], 256u32);
            let read = RegEnumKeyExW(
                h,
                i,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if read != 0 {
                break;
            }
            names.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        RegCloseKey(h);
    }
    names
}

/// A 64-bit number of the registry; none where there is none.
fn reg_number(
    root: windows_sys::Win32::System::Registry::HKEY,
    key: &str,
    name: &str,
) -> Option<u64> {
    use windows_sys::Win32::System::Registry::{RRF_RT_REG_QWORD, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (mut v, mut size) = (0u64, 8u32);
    // SAFETY: the number and its size are ours and as large as passed
    let read = unsafe {
        RegGetValueW(
            root,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_QWORD,
            std::ptr::null_mut(),
            (&raw mut v).cast(),
            &mut size,
        )
    };
    (read == 0).then_some(v)
}

/// Windows' build number (22000 and up is Windows 11); none if the registry does not say.
pub fn windows_build() -> Option<u32> {
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    reg_string(HKEY_LOCAL_MACHINE, key, "CurrentBuild")?
        .parse()
        .ok()
}

/// Windows' name, release and build as a report shows them, for example "Windows 11 24H2
/// (build 26100)".
pub fn windows_version() -> String {
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build = windows_build().unwrap_or(0);
    let release = reg_string(HKEY_LOCAL_MACHINE, key, "DisplayVersion").unwrap_or_default();
    let name = if build >= 22000 {
        "Windows 11"
    } else {
        "Windows 10"
    };
    format!("{name} {release} (build {build})").replace("  ", " ")
}

/// PawnIO's install folder: the `InstallLocation` its uninstall entry holds, else the fixed
/// folder its installer uses.
pub fn pawnio_folder() -> PathBuf {
    #[cfg(feature = "sim")]
    return sim::dir().join("PawnIO");
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    let key = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO";
    reg_string(HKEY_LOCAL_MACHINE, key, "InstallLocation").map_or_else(
        || {
            PathBuf::from(
                std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into()),
            )
            .join("PawnIO")
        },
        PathBuf::from,
    )
}

/// Whether PawnIO is installed: its library is in its install folder.
pub fn pawnio_installed() -> bool {
    pawnio_folder().join("PawnIOLib.dll").exists()
}

/// Steam's own folder: the path Steam keeps for this user, else the one its installer keeps for
/// the PC; none without Steam.
pub fn steam_folder() -> Option<PathBuf> {
    #[cfg(feature = "sim")]
    return Some(sim::dir().join("Steam")).filter(|d| d.is_dir());
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    reg_string(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath")
        .or_else(|| {
            let key = r"SOFTWARE\WOW6432Node\Valve\Steam";
            reg_string(HKEY_LOCAL_MACHINE, key, "InstallPath")
        })
        .map(PathBuf::from)
}

/// The install folder Windows' list of installed programs gives for entry `key` (for example
/// `EpicGames-Sugar`, as the Epic Games launcher names a game's entry), for this user or the
/// whole PC; none when no entry names a folder.
pub fn installed_at(key: &str) -> Option<PathBuf> {
    #[cfg(feature = "sim")]
    return Some(sim::dir().join(key)).filter(|d| d.is_dir());
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let path =
        |view: &str| format!(r"SOFTWARE\{view}Microsoft\Windows\CurrentVersion\Uninstall\{key}");
    [
        (HKEY_CURRENT_USER, path("")),
        (HKEY_LOCAL_MACHINE, path("")),
        (HKEY_LOCAL_MACHINE, path(r"WOW6432Node\")),
    ]
    .into_iter()
    .find_map(|(root, key)| reg_string(root, &key, "InstallLocation"))
    .map(PathBuf::from)
}

/// Whether Windows Dynamic Lighting drives the device whose instance path contains `device` (for
/// example `VID_048D&PID_5711`): its main switch is on, and the device's own switch is on or was
/// never set. Unreadable settings count as off.
pub fn dynamic_lighting_uses(device: &str) -> bool {
    #[cfg(feature = "sim")]
    return sim::list("dynamic_lighting").iter().any(|d| d == device);
    let mut found = Vec::new();
    registry_switches(
        windows_sys::Win32::System::Registry::HKEY_CURRENT_USER,
        r"Software\Microsoft\Lighting",
        0,
        &mut found,
    );
    lighting_uses(&found, device)
}

/// Every `AmbientLightingEnabled` under `path` (subkeys too, to a depth of 4) with its key's
/// path below `path`, upper case ("" for `path` itself).
fn registry_switches(
    parent: windows_sys::Win32::System::Registry::HKEY,
    path: &str,
    depth: u8,
    found: &mut Vec<(String, bool)>,
) {
    use windows_sys::Win32::System::Registry::*;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let mut key = std::ptr::null_mut();
    // SAFETY: a key opened for reading here and closed below; buffers have the lengths passed
    unsafe {
        if RegOpenKeyExW(parent, wide(path).as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return;
        }
        let (mut value, mut size) = (0u32, 4u32);
        if RegGetValueW(
            key,
            std::ptr::null(),
            wide("AmbientLightingEnabled").as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut value).cast(),
            &mut size,
        ) == 0
        {
            found.push((String::new(), value != 0));
        }
        if depth < 4 {
            let mut name = [0u16; 256];
            for i in 0.. {
                let mut len = name.len() as u32;
                if RegEnumKeyExW(
                    key,
                    i,
                    name.as_mut_ptr(),
                    &mut len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                ) != 0
                {
                    break;
                }
                let sub = String::from_utf16_lossy(&name[..len as usize]);
                let before = found.len();
                registry_switches(key, &sub, depth + 1, found);
                for f in &mut found[before..] {
                    f.0 = if f.0.is_empty() {
                        sub.to_uppercase()
                    } else {
                        format!(r"{}\{}", sub.to_uppercase(), f.0)
                    };
                }
            }
        }
        RegCloseKey(key);
    }
}

/// `dynamic_lighting_uses` on the switches found: the main one has key "", the device's own
/// ones a key path containing the device.
fn lighting_uses(switches: &[(String, bool)], device: &str) -> bool {
    let device = device.to_uppercase();
    let main = switches.iter().any(|(k, on)| k.is_empty() && *on);
    // Windows may keep an old entry per instance: any one on counts
    let own: Vec<bool> = switches
        .iter()
        .filter(|(k, _)| !k.is_empty() && k.contains(&device))
        .map(|&(_, on)| on)
        .collect();
    main && (own.is_empty() || own.contains(&true))
}

/// Sleeps `d` to within about a millisecond, on a high-resolution waitable timer: an ordinary
/// sleep or wait wakes up to a system timer tick (about 16 ms) late, and this does not raise the
/// system's timer rate. Falls back to an ordinary sleep where such a timer cannot be made.
pub fn sleep_precise(d: std::time::Duration) {
    use windows_sys::Win32::System::Threading::{
        CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, INFINITE, SetWaitableTimer,
        TIMER_ALL_ACCESS, WaitForSingleObject,
    };
    thread_local! {
        // one timer per thread, kept for the thread's life
        static TIMER: usize = unsafe {
            // SAFETY: no name or attributes; a null handle means no timer
            CreateWaitableTimerExW(std::ptr::null(), std::ptr::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS) as usize
        };
    }
    if d.is_zero() {
        return;
    }
    let timer = TIMER.with(|t| *t);
    // relative due time in 100 ns units
    let due = -i64::try_from(d.as_nanos() / 100).unwrap_or(i64::MAX);
    // SAFETY: the timer handle is this thread's own and stays open
    let set = timer != 0
        && unsafe { SetWaitableTimer(timer as _, &due, 0, None, std::ptr::null(), 0) } != 0;
    if set {
        // SAFETY: as above
        unsafe { WaitForSingleObject(timer as _, INFINITE) };
    } else {
        std::thread::sleep(d);
    }
}

/// Per-user settings folder, `%APPDATA%\Shimmer RGB`. The folder of the app's former name,
/// `Glint RGB`, becomes it the first time; while it cannot be moved (a file in it open), it is used
/// as it is.
pub fn config_dir() -> io::Result<PathBuf> {
    #[cfg(feature = "sim")]
    return Ok(sim::dir().join("settings"));
    let base = PathBuf::from(
        std::env::var_os("APPDATA").ok_or_else(|| io::Error::other("APPDATA is not set"))?,
    );
    Ok(settings_in(&base))
}

fn settings_in(base: &Path) -> PathBuf {
    let (dir, former) = (base.join("Shimmer RGB"), base.join("Glint RGB"));
    if !dir.exists() && former.is_dir() && as_user(|| std::fs::rename(&former, &dir)).is_err() {
        return former;
    }
    dir
}

/// Makes this process per-monitor DPI aware, as screen duplication needs and so display sizes
/// come in real pixels. Works only before the process makes its first window.
pub fn dpi_aware() {
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    // SAFETY: no pointers; it fails harmlessly once a window exists or the awareness is set
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Libraries loaded by name come only from System32 and the program's own folder, never from
/// the current folder or `PATH`, so no other folder can slip one in.
pub fn safe_dll_search() {
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
    };
    // SAFETY: flags only
    unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_APPLICATION_DIR)
    };
}

/// Writes every panic of this program to `crash.txt` in the settings folder (the programs have
/// no console to show it), then reports it as usual.
pub fn keep_crashes(program: &'static str) {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        record_crash(program, &info.to_string());
        usual(info);
    }));
}

/// Adds a line to `crash.txt` in the settings folder.
pub fn record_crash(program: &str, what: &str) {
    note("crash.txt", &format!("{program}: {what}"));
}

/// The log both programs write to in the settings folder (`note`): what the lighting did and
/// every problem shown, for a problem report.
pub const LOG: &str = "log.txt";

/// Adds a line, after the local date and time, to `file` in the settings folder; past 256 KB the
/// file is first renamed `<file>.old` (replacing an older one), so it never grows without end.
pub fn note(file: &str, line: &str) {
    use std::io::Write;
    use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};
    let Ok(dir) = config_dir() else { return };
    let path = dir.join(file);
    // SAFETY: GetLocalTime fills the struct it is given and cannot fail
    let t = unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    let _ = as_user(|| {
        std::fs::create_dir_all(&dir)?;
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
            let _ = std::fs::rename(&path, dir.join(format!("{file}.old")));
        }
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        writeln!(
            f,
            "{}-{:02}-{:02} {:02}:{:02}:{:02} {line}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        )
    });
}

/// Shows the crash report left since the last start in a message box, once: it then moves to the
/// end of `crash-seen.txt`, for sending on.
pub fn show_last_crash() {
    let Ok(dir) = config_dir() else { return };
    let Ok(text) = std::fs::read_to_string(dir.join("crash.txt")) else {
        return;
    };
    let seen = std::fs::read_to_string(dir.join("crash-seen.txt")).unwrap_or_default();
    if std::fs::write(dir.join("crash-seen.txt"), seen + &text).is_ok() {
        let _ = std::fs::remove_file(dir.join("crash.txt"));
    }
    alert(&format!(
        "Shimmer RGB stopped after an error. The report is kept as crash-seen.txt in {}.\n\n{}",
        dir.display(),
        text.trim()
    ));
}

/// A plain message box with an OK button.
pub fn alert(text: &str) {
    #[cfg(feature = "sim")]
    return sim::record("alerts.log", text);
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide("Shimmer RGB"));
    // SAFETY: both strings are NUL-terminated and live across the call
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONWARNING,
        )
    };
}

/// Local wall-clock time: weekday (0 Monday to 6 Sunday), minutes since midnight and the second.
pub fn local_time() -> (u8, u16, u8) {
    #[cfg(feature = "sim")]
    if let Some(at) = sim::world()["clock"].as_u64() {
        // seconds since Monday 0:00
        return (
            (at / 86400 % 7) as u8,
            (at % 86400 / 60) as u16,
            (at % 60) as u8,
        );
    }
    use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};
    // SAFETY: GetLocalTime fills the struct it is given and cannot fail
    let t = unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    (
        ((t.wDayOfWeek + 6) % 7) as u8,
        t.wHour * 60 + t.wMinute,
        t.wSecond as u8,
    ) // Windows counts from Sunday
}

/// The day of the year (1 to 366) and the minutes local time is ahead of UTC, summer time in it.
pub fn local_date() -> (u16, i16) {
    #[cfg(feature = "sim")]
    {
        let d = &sim::world()["date"];
        return (
            d[0].as_u64().unwrap_or(172) as u16,
            d[1].as_i64().unwrap_or(-240) as i16,
        );
    }
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::{
        SystemInformation::GetLocalTime,
        Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION},
    };
    // SAFETY: both fill the plain structs they are given
    let (t, z, bias) = unsafe {
        let (mut t, mut z): (SYSTEMTIME, TIME_ZONE_INFORMATION) = std::mem::zeroed();
        GetLocalTime(&mut t);
        let bias = match GetTimeZoneInformation(&mut z) {
            2 => z.DaylightBias, // summer time now
            _ => z.StandardBias,
        };
        (t, z, bias)
    };
    let leap = t.wYear % 4 == 0 && (t.wYear % 100 != 0 || t.wYear % 400 == 0);
    let days = [
        31,
        28 + u16::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let before: u16 = days[..usize::from(t.wMonth.clamp(1, 12)) - 1].iter().sum();
    (before + t.wDay, -(z.Bias + bias) as i16)
}

/// About where the PC is, from its time zone alone: the zone's main city, or for a zone not listed
/// the longitude its clock stands for at a middle latitude (latitude, longitude in degrees).
pub fn rough_place() -> [f32; 2] {
    #[cfg(feature = "sim")]
    let (key, bias) = (sim::text("zone"), 300);
    #[cfg(not(feature = "sim"))]
    let (key, bias) = {
        use windows_sys::Win32::System::Time::{
            DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation,
        };
        // SAFETY: fills the plain struct it is given
        let z = unsafe {
            let mut z: DYNAMIC_TIME_ZONE_INFORMATION = std::mem::zeroed();
            GetDynamicTimeZoneInformation(&mut z);
            z
        };
        let end = z.TimeZoneKeyName.iter().position(|&c| c == 0);
        let key = String::from_utf16_lossy(&z.TimeZoneKeyName[..end.unwrap_or(0)]);
        (key, z.Bias)
    };
    zones::CITIES
        .iter()
        .find(|c| c.0.eq_ignore_ascii_case(&key))
        .map_or([40.0, bias as f32 / -4.0], |c| [c.1, c.2])
}

/// Which way a pipe from `pipe_server` goes.
#[derive(Clone, Copy, PartialEq)]
pub enum Way {
    /// The server reads.
    In,
    /// The server writes.
    Out,
    Both,
}

/// The server end of a local named pipe `\\.\pipe\<name>`.
/// One client at a time; fails when another process already serves the name.
pub fn pipe_server(name: &str, way: Way) -> io::Result<File> {
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE, Storage::FileSystem::*, System::Pipes::*,
    };
    let path: Vec<u16> = format!(r"\\.\pipe\{name}")
        .encode_utf16()
        .chain([0])
        .collect();
    let access = match way {
        Way::In => PIPE_ACCESS_INBOUND,
        Way::Out => PIPE_ACCESS_OUTBOUND,
        Way::Both => PIPE_ACCESS_DUPLEX,
    };
    // SYSTEM, administrators and the signed-in user only; remote clients refused
    let mode = PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    let sd = service::pipe_security()?;
    let attrs = windows_sys::Win32::Security::SECURITY_ATTRIBUTES {
        nLength: size_of::<windows_sys::Win32::Security::SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    // SAFETY: `path` and `attrs` outlive the call; a valid handle is then owned by the File
    let h = unsafe {
        CreateNamedPipeW(
            path.as_ptr(),
            access | FILE_FLAG_FIRST_PIPE_INSTANCE,
            mode,
            1,
            4096,
            4096,
            0,
            &attrs,
        )
    };
    // SAFETY: `sd` came from `pipe_security`
    unsafe { windows_sys::Win32::Foundation::LocalFree(sd) };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_handle(h) })
}

/// Blocks until a client opens a pipe from `pipe_server`.
pub fn wait_for_client(pipe: &File) -> io::Result<()> {
    use windows_sys::Win32::{Foundation::ERROR_PIPE_CONNECTED, System::Pipes::ConnectNamedPipe};
    // SAFETY: the handle is a pipe owned by `pipe`; no overlapped I/O
    if unsafe { ConnectNamedPipe(pipe.as_raw_handle(), std::ptr::null_mut()) } != 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    // a client that opened the pipe before this call is already connected
    if e.raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32) {
        Ok(())
    } else {
        Err(e)
    }
}

/// Drops the current client of a pipe from `pipe_server`, so `wait_for_client` can take the next.
pub fn disconnect_client(pipe: &File) -> io::Result<()> {
    // SAFETY: the handle is a pipe owned by `pipe`
    if unsafe { windows_sys::Win32::System::Pipes::DisconnectNamedPipe(pipe.as_raw_handle()) } != 0
    {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// A named system-wide mutex that apps sharing a device take before each command, so their
/// commands never interleave.
pub struct NamedMutex(windows_sys::Win32::Foundation::HANDLE);

// the handle is only waited on and released, which Windows allows from any thread
unsafe impl Send for NamedMutex {}

/// Held until dropped.
pub struct Held<'a>(&'a NamedMutex);

impl NamedMutex {
    /// Opens the mutex `name` (for example `Global\Name`), creating it open to every account
    /// when no app has yet, as services that share it must reach it too.
    pub fn open(name: &str) -> io::Result<Self> {
        #[cfg(feature = "sim")]
        let name = &format!("Local\\shimmer-sim-{}", name.replace('\\', "-"));
        use windows_sys::Win32::Security::{
            InitializeSecurityDescriptor, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR,
            SetSecurityDescriptorDacl,
        };
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: the descriptor and attributes outlive the call; a null DACL lets every
        // account open the mutex.
        let handle = unsafe {
            let mut sd: SECURITY_DESCRIPTOR = std::mem::zeroed();
            InitializeSecurityDescriptor(&mut sd as *mut _ as *mut _, 1);
            SetSecurityDescriptorDacl(&mut sd as *mut _ as *mut _, 1, std::ptr::null(), 0);
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: &mut sd as *mut _ as *mut _,
                bInheritHandle: 0,
            };
            CreateMutexW(&sa, 0, wide.as_ptr())
        };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle))
    }

    /// Takes the mutex, waiting up to `timeout_ms`; one left behind by an app that ended counts
    /// as taken.
    pub fn lock(&self, timeout_ms: u32) -> io::Result<Held<'_>> {
        use windows_sys::Win32::Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        // SAFETY: the handle is open while `self` lives.
        match unsafe { WaitForSingleObject(self.0, timeout_ms) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Held(self)),
            _ => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "another app holds the device",
            )),
        }
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        // SAFETY: this thread holds the mutex.
        unsafe { windows_sys::Win32::System::Threading::ReleaseMutex((self.0).0) };
    }
}

impl Drop for NamedMutex {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed once.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_date_and_a_rough_place_are_read() {
        let (day, ahead) = super::local_date();
        assert!((1..=366).contains(&day) && (-720..=840).contains(&ahead));
        let [lat, lon] = super::rough_place();
        assert!((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon));
    }

    #[test]
    fn settings_under_the_former_name_move_once() {
        let base = std::env::temp_dir().join(format!("shimmer-names-{}", std::process::id()));
        let (new, old) = (base.join("Shimmer RGB"), base.join("Glint RGB"));
        std::fs::create_dir_all(old.join("effects")).unwrap();
        std::fs::write(old.join("scenes.toml"), "kept").unwrap();
        assert_eq!(super::settings_in(&base), new);
        assert_eq!(
            std::fs::read_to_string(new.join("scenes.toml")).unwrap(),
            "kept"
        );
        assert!(new.join("effects").is_dir() && !old.exists());
        // an old folder beside the new one is left alone
        std::fs::create_dir(&old).unwrap();
        assert_eq!(super::settings_in(&base), new);
        assert!(old.is_dir());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_named_mutex_is_taken_and_given_back() {
        let name = format!("Local\\shimmer-test-{}", std::process::id());
        let m = super::NamedMutex::open(&name).unwrap();
        let held = m.lock(100).unwrap();
        drop(held);
        assert!(m.lock(100).is_ok());
    }

    #[test]
    fn registry_text_is_read_whole_and_missing_values_are_none() {
        use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
        assert!(super::windows_build().is_some_and(|b| b >= 10240));
        let key = r"SOFTWARE\Microsoft\Windows\CurrentVersion";
        let dir = super::reg_string(HKEY_LOCAL_MACHINE, key, "ProgramFilesDir");
        assert!(dir.is_some_and(|d| d.ends_with("Program Files")));
        assert_eq!(
            super::reg_string(HKEY_LOCAL_MACHINE, key, "NoSuchValueHere"),
            None
        );
        assert_eq!(super::installed_at("NoSuchProgramHere"), None);
    }

    #[test]
    fn dynamic_lighting_needs_the_main_and_the_device_switch() {
        let reg = |main: bool, own: &[bool]| {
            let mut s = vec![
                (String::new(), main),
                (r"DEVICES\OTHER#VID_1234&PID_0001".to_string(), true),
            ];
            s.extend(
                own.iter()
                    .enumerate()
                    .map(|(i, &on)| (format!(r"DEVICES\HID#VID_048D&PID_5711&MI_00#{i}"), on)),
            );
            s
        };
        let uses = |r: Vec<(String, bool)>| super::lighting_uses(&r, "vid_048d&pid_5711");
        assert!(!uses(reg(false, &[false, false])), "this PC: all off");
        assert!(!uses(reg(false, &[true])), "main switch off");
        assert!(uses(reg(true, &[])), "on, device never set");
        assert!(uses(reg(true, &[false, true])), "one entry on");
        assert!(!uses(reg(true, &[false])), "device switched off");
        assert!(!uses(Vec::new()), "unreadable");
        // the reader runs on this PC's settings without failing (what it finds is not checked)
        let _ = super::dynamic_lighting_uses("VID_048D&PID_5711");
    }

    #[test]
    fn pipe_carries_bytes_and_refuses_a_second_server() {
        use std::io::{Read, Write};
        let name = format!("shimmer-test-{}", std::process::id());
        let server = super::pipe_server(&name, super::Way::In).unwrap();
        assert!(super::pipe_server(&name, super::Way::In).is_err());
        let path = format!(r"\\.\pipe\{name}");
        let client = std::thread::spawn(move || {
            std::fs::OpenOptions::new()
                .write(true)
                .open(path)?
                .write_all(b"hello")
        });
        super::wait_for_client(&server).unwrap();
        let mut got = String::new();
        (&server).read_to_string(&mut got).unwrap(); // the client closing ends the stream
        client.join().unwrap().unwrap();
        assert_eq!(got, "hello");
    }

    #[test]
    fn finds_a_running_process_by_image_name() {
        let me = std::env::current_exe()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_lowercase();
        assert_eq!(
            super::running(&["nothing-by-this-name.exe", &me]).unwrap(),
            Some(me.trim_end_matches(".exe").to_string())
        );
        assert_eq!(super::running(&["nothing-by-this-name.exe"]).unwrap(), None);
    }
}
