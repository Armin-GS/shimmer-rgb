//! What the user is doing, for the automatic rules: the program in front, how long since the last
//! mouse or keyboard input, whether the session is locked, a program fills the screen, the PC
//! runs on its battery, the microphone or camera is in use, and the displays in use. Only names, times and yes or no
//! are read; no other process is opened beyond asking its program file name.

use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows_sys::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTSFreeMemory,
    WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetForegroundWindow, GetWindow, GetWindowTextLengthW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_RESTORE, SetForegroundWindow,
    ShowWindow,
};
use windows_sys::core::BOOL;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    /// The program file name of the window in front ("RocketLeague.exe"); empty when none.
    pub app: String,
    /// Seconds since the last mouse or keyboard input.
    pub idle: u64,
    pub locked: bool,
    /// A game or another program fills the screen (Windows holds notifications back).
    pub full_screen: bool,
    /// On battery power, unplugged.
    pub battery: bool,
    /// A program uses the microphone or the camera, by Windows' own privacy record.
    pub call: bool,
    /// The program file names of every running program, in lower case; read only when asked for.
    pub running: Vec<String>,
    /// The displays in use (`displays`); read only when asked for.
    pub displays: Vec<String>,
}

/// What the user is doing now; the running programs only `with_running`, the displays only
/// `with_displays`.
pub fn activity(with_running: bool, with_displays: bool) -> Activity {
    let displays = if with_displays {
        displays()
    } else {
        Vec::new()
    };
    let running = if with_running {
        crate::images().unwrap_or_default()
    } else {
        Vec::new()
    };
    #[cfg(feature = "sim")]
    {
        let w = crate::sim::world();
        return Activity {
            app: crate::sim::text("front"),
            idle: w["idle"].as_u64().unwrap_or(0),
            locked: w["locked"] == true,
            full_screen: w["full_screen"] == true,
            battery: w["battery"] == true,
            call: w["call"] == true,
            running,
            displays,
        };
    }
    Activity {
        app: front_app(),
        idle: idle_seconds(),
        locked: locked(),
        full_screen: full_screen(),
        battery: on_battery(),
        call: in_use("microphone") || in_use("webcam"),
        running,
        displays,
    }
}

/// The displays Windows shows a picture on, extended or mirrored, by the name each gives ("LG TV"),
/// sorted, each name once. While Windows does not answer, as last read, so a rule does not end
/// over it.
pub fn displays() -> Vec<String> {
    #[cfg(feature = "sim")]
    return crate::sim::list("displays");
    static LAST: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut last = LAST.lock().unwrap();
    if let Some(now) = active_displays() {
        *last = now;
    }
    last.clone()
}

/// How Windows sends a picture to each display in use; none while it does not answer.
fn paths() -> Option<Vec<windows_sys::Win32::Devices::Display::DISPLAYCONFIG_PATH_INFO>> {
    use windows_sys::Win32::Devices::Display::{
        GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
    };
    // SAFETY: Windows fills the buffers up to the lengths given, which it writes back; every struct
    // is plain data for which zero is a value
    unsafe {
        let (mut paths, mut modes) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes) != 0 {
            return None;
        }
        let mut path = vec![std::mem::zeroed(); paths as usize];
        let mut mode = vec![std::mem::zeroed(); modes as usize];
        // fails too when a display came in between; the next look has it
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut paths,
            path.as_mut_ptr(),
            &mut modes,
            mode.as_mut_ptr(),
            std::ptr::null_mut(),
        ) != 0
        {
            return None;
        }
        path.truncate(paths as usize);
        Some(path)
    }
}

/// How bright Windows shows ordinary white on the display with this device name
/// (`\\.\DISPLAY1`), in units of 80 nits: 1 without HDR, else as the "SDR content brightness"
/// setting says. 1 while Windows does not answer.
pub fn sdr_white(device: &str) -> f32 {
    use windows_sys::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
        DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        DisplayConfigGetDeviceInfo,
    };
    let level = paths().unwrap_or_default().iter().find_map(|p| {
        // SAFETY: each header says what is asked and how large the struct is that Windows fills
        unsafe {
            let mut s: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
            s.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            s.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            s.header.adapterId = p.sourceInfo.adapterId;
            s.header.id = p.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut s.header) != 0
                || text(&s.viewGdiDeviceName) != device
            {
                return None;
            }
            let mut w: DISPLAYCONFIG_SDR_WHITE_LEVEL = std::mem::zeroed();
            w.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL;
            w.header.size = size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32;
            w.header.adapterId = p.targetInfo.adapterId;
            w.header.id = p.targetInfo.id;
            (DisplayConfigGetDeviceInfo(&mut w.header) == 0).then_some(w.SDRWhiteLevel)
        }
    });
    // in thousandths of 80 nits
    level.map_or(1.0, |l| (l as f32 / 1000.0).max(1.0))
}

/// The upper left corner on the desktop of the display with this device name (empty: the main one).
pub fn display_corner(device: &str) -> Option<(i32, i32)> {
    use windows_sys::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW,
    };
    if device.is_empty() {
        return Some((0, 0));
    }
    let name: Vec<u16> = device.encode_utf16().chain([0]).collect();
    // SAFETY: the name ends with 0 and the struct says how large it is; it holds plain data, and
    // for a display the position is the part of the union Windows fills
    unsafe {
        let mut mode: DEVMODEW = std::mem::zeroed();
        mode.dmSize = size_of::<DEVMODEW>() as u16;
        (EnumDisplaySettingsW(name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0).then(|| {
            let at = mode.Anonymous1.Anonymous2.dmPosition;
            (at.x, at.y)
        })
    }
}

fn active_displays() -> Option<Vec<String>> {
    use windows_sys::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
        DisplayConfigGetDeviceInfo,
    };
    let mut names: Vec<String> = paths()?
        .iter()
        .filter_map(|p| {
            // SAFETY: the header says what is asked and how large the struct is that Windows fills
            unsafe {
                let mut d: DISPLAYCONFIG_TARGET_DEVICE_NAME = std::mem::zeroed();
                d.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
                d.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
                d.header.adapterId = p.targetInfo.adapterId;
                d.header.id = p.targetInfo.id;
                (DisplayConfigGetDeviceInfo(&mut d.header) == 0).then(|| {
                    display_name(
                        &text(&d.monitorFriendlyDeviceName),
                        &text(&d.monitorDevicePath),
                        d.outputTechnology,
                    )
                })
            }
        })
        .collect();
    names.sort();
    names.dedup();
    Some(names)
}

fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

/// The name a display gives itself; a laptop's own panel often gives none, and another display
/// without one goes by its model code, the second part of its path (`\\?\DISPLAY#GSM5B09#...`).
fn display_name(name: &str, path: &str, output: i32) -> String {
    use windows_sys::Win32::Devices::Display::{
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED as EMBEDDED,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL as INTERNAL,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS as LVDS,
    };
    match (name.trim(), path.split('#').nth(1)) {
        ("", _) if [INTERNAL, EMBEDDED, LVDS].contains(&output) => "Built-in display".into(),
        ("", Some(code)) => format!("Display {code}"),
        ("", None) => "Unnamed display".into(),
        (name, _) => name.into(),
    }
}

fn full_screen() -> bool {
    use windows_sys::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
        SHQueryUserNotificationState,
    };
    let mut state = 0;
    // SAFETY: writes only the state it is given
    let ok = unsafe { SHQueryUserNotificationState(&mut state) } == 0;
    ok && [
        QUNS_BUSY,
        QUNS_RUNNING_D3D_FULL_SCREEN,
        QUNS_PRESENTATION_MODE,
    ]
    .contains(&state)
}

fn on_battery() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    // SAFETY: fills the plain struct it is given
    unsafe {
        let mut s: SYSTEM_POWER_STATUS = std::mem::zeroed();
        GetSystemPowerStatus(&mut s) != 0 && s.ACLineStatus == 0
    }
}

/// Whether a program uses `device` ("microphone", "webcam") now: Windows notes for each program
/// when it last stopped, 0 while it has not.
fn in_use(device: &str) -> bool {
    use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;
    let root = format!(
        r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\{device}"
    );
    // packaged programs sit at the top, all others under NonPackaged
    [root.clone(), root + r"\NonPackaged"].iter().any(|key| {
        crate::reg_keys(HKEY_CURRENT_USER, key).iter().any(|k| {
            crate::reg_number(
                HKEY_CURRENT_USER,
                &format!(r"{key}\{k}"),
                "LastUsedTimeStop",
            ) == Some(0)
        })
    })
}

fn front_app() -> String {
    let mut pid = 0;
    // SAFETY: plain Win32 calls on the window in front
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    app_of(pid)
}

/// The program file names of the programs with a visible, titled window, sorted, each once (for
/// picking the app of a rule).
pub fn apps_with_windows() -> Vec<String> {
    #[cfg(feature = "sim")]
    return crate::sim::list("windows");
    unsafe extern "system" fn each(window: HWND, list: LPARAM) -> BOOL {
        // SAFETY: `list` is the Vec passed to EnumWindows below, alive for the whole call
        unsafe {
            if IsWindowVisible(window) != 0
                && GetWindowTextLengthW(window) > 0
                && GetWindow(window, GW_OWNER).is_null()
            {
                let mut pid = 0;
                GetWindowThreadProcessId(window, &mut pid);
                (*(list as *mut Vec<u32>)).push(pid);
            }
        }
        1
    }
    let mut pids: Vec<u32> = Vec::new();
    // SAFETY: the callback only pushes to `pids`, which outlives the call
    unsafe { EnumWindows(Some(each), &raw mut pids as LPARAM) };
    pids.sort_unstable();
    pids.dedup();
    let mut apps: Vec<String> = pids
        .into_iter()
        .map(app_of)
        .filter(|a| !a.is_empty())
        .collect();
    apps.sort_by_key(|a| a.to_lowercase());
    apps.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    apps
}

/// Brings the window of the running program `app` ("shimmer-ui.exe") to the front, restored when
/// minimized; false when it has none. Windows allows it to the program the user just clicked.
pub fn bring_to_front(app: &str) -> bool {
    unsafe extern "system" fn each(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the pair passed to EnumWindows below, alive for the whole call
        unsafe {
            let (app, at) = &mut *(found as *mut (&str, HWND));
            let mut pid = 0;
            GetWindowThreadProcessId(window, &mut pid);
            if IsWindowVisible(window) != 0
                && GetWindow(window, GW_OWNER).is_null()
                && app_of(pid).eq_ignore_ascii_case(app)
            {
                *at = window;
                return 0; // found: no further windows
            }
        }
        1
    }
    let mut found: (&str, HWND) = (app, std::ptr::null_mut());
    // SAFETY: the callback only writes to `found`, which outlives the call; the window may be gone
    // by the time it is shown, which fails harmlessly
    unsafe {
        EnumWindows(Some(each), &raw mut found as LPARAM);
        if found.1.is_null() {
            return false;
        }
        if IsIconic(found.1) != 0 {
            ShowWindow(found.1, SW_RESTORE);
        }
        SetForegroundWindow(found.1);
    }
    true
}

/// The program file name of process `pid` ("" when it cannot be asked).
fn app_of(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    // SAFETY: plain Win32 calls; the process handle is closed before returning and the name is
    // read only up to the length the call wrote
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return String::new();
        }
        let (mut path, mut len) = ([0u16; 1024], 1024u32);
        let ok =
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut len)
                != 0;
        CloseHandle(process);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&path[..len as usize]);
        path.rsplit('\\').next().unwrap_or_default().to_string()
    }
}

fn idle_seconds() -> u64 {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: the struct is ours and sized as the call expects
    unsafe {
        if GetLastInputInfo(&mut info) == 0 {
            return 0;
        }
        u64::from(GetTickCount().wrapping_sub(info.dwTime) / 1000)
    }
}

fn locked() -> bool {
    // SAFETY: the buffer the call allocates is read as the WTSINFOEXW it returns for this class,
    // only when it is at least that large, and freed with WTSFreeMemory
    unsafe {
        let (mut buf, mut bytes) = (std::ptr::null_mut(), 0u32);
        if WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buf,
            &mut bytes,
        ) == 0
            || buf.is_null()
        {
            return false;
        }
        let info = (bytes as usize >= size_of::<WTSINFOEXW>()).then(|| *(buf as *const WTSINFOEXW));
        WTSFreeMemory(buf.cast());
        info.is_some_and(|i| {
            i.Level == 1 && i.Data.WTSInfoExLevel1.SessionFlags as u32 == WTS_SESSIONSTATE_LOCK
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_display_without_a_name_of_its_own_still_gets_one() {
        let path = r"\\?\DISPLAY#GSM5B09#5&1a2b3c&0&UID4352#{e6f07b5f}";
        assert_eq!(super::display_name("LG TV", path, 5), "LG TV");
        assert_eq!(super::display_name("", path, 5), "Display GSM5B09");
        assert_eq!(super::display_name(" ", path, i32::MIN), "Built-in display");
        assert_eq!(super::display_name("", "", 5), "Unnamed display");
    }

    #[test]
    fn reads_without_failing() {
        // the values depend on this PC and whether its session is locked; the calls must answer
        let a = super::activity(true, true);
        assert!(a.running.iter().any(|r| r.ends_with(".exe")), "{a:?}");
        assert!(!a.app.contains('\\'), "{a:?}");
        assert!(a.displays.iter().all(|d| !d.is_empty()), "{a:?}");
        let apps = super::apps_with_windows();
        assert!(
            apps.iter().all(|a| !a.is_empty() && !a.contains('\\')),
            "{apps:?}"
        );
    }
}
