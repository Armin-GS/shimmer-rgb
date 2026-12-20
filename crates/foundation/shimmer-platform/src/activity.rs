//! What the user is doing, for the automatic rules: the program in front, how long since the last
//! mouse or keyboard input, and whether the session is locked. Only names and times are read;
//! no other process is opened beyond asking its program file name.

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
    GetWindowThreadProcessId, IsWindowVisible,
};
use windows_sys::core::BOOL;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    /// The program file name of the window in front ("RocketLeague.exe"); empty when none.
    pub app: String,
    /// Seconds since the last mouse or keyboard input.
    pub idle: u64,
    pub locked: bool,
}

/// What the user is doing now.
pub fn activity() -> Activity {
    #[cfg(feature = "sim")]
    {
        let w = crate::sim::world();
        return Activity {
            app: crate::sim::text("front"),
            idle: w["idle"].as_u64().unwrap_or(0),
            locked: w["locked"].as_bool().unwrap_or(false),
        };
    }
    Activity {
        app: front_app(),
        idle: idle_seconds(),
        locked: locked(),
    }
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
    fn reads_without_failing() {
        // the values depend on this PC and whether its session is locked; the calls must answer
        let a = super::activity();
        assert!(!a.app.contains('\\'), "{a:?}");
        let apps = super::apps_with_windows();
        assert!(
            apps.iter().all(|a| !a.is_empty() && !a.contains('\\')),
            "{apps:?}"
        );
    }
}
