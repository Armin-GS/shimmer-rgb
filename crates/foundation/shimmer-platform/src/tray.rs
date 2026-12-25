//! A notification-area (tray) icon with "open", the caller's quick menu and "quit". Its hidden window also hears
//! about sleep, wake, shutdown and logoff. Everything is handled on the thread that creates it.

use std::cell::RefCell;
use std::io;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::{
    POWERBROADCAST_SETTING, RegisterPowerSettingNotification, RegisterSuspendResumeNotification,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_RESPECT_QUIET_TIME, NIIF_WARNING,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// What happened. The handler runs before Windows goes on, so the work for `Sleep` and
/// `EndSession` is done before the PC sleeps or the session ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrayAction {
    /// "Open" in the menu, or a click on the icon.
    Open,
    /// The last notification was clicked.
    Notice,
    Quit,
    /// The PC is going to sleep or hibernate.
    Sleep,
    /// An item of the quick menu, by the id the caller gave it.
    Item(u32),
    /// The PC woke up.
    Wake,
    /// Shutdown, restart or logoff: the process ends right after the handler returns.
    EndSession,
    /// The display turned on (true) or off (false); a dimmed display counts as on.
    Display(bool),
    /// Hotkey `n` of the list given to `Tray::hotkeys` was pressed.
    Hotkey(u32),
    /// Hotkey `n` could not be set: another app holds that combination.
    HotkeyTaken(u32),
}

const CALLBACK: u32 = WM_APP; // mouse events on the icon
const READD: u32 = WM_APP + 1; // the icon is to be added (again)
const RETRY: usize = 1; // the timer that asks for `READD`
const RETRY_MS: u32 = 1000;
const QUIT_ASKED: u32 = WM_APP + 2; // `Tray::quitter` was called
const HOTKEYS: u32 = WM_APP + 3; // `Tray::hotkeys` was called
const NOTIFY: u32 = WM_APP + 4; // `Tray::notifier` was called
const CLICKED: u32 = WM_USER + 5; // NIN_BALLOONUSERCLICK: the notification was clicked
const OPEN: usize = 1;
const QUIT: usize = 2;
const FIRST_ITEM: usize = 16; // the quick menu's ids start here
/// Explorer broadcasts this when the taskbar is recreated; icons must then be added again.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// The notifications to show (title, text, whether it tells a problem), kept until the taskbar has the icon they belong to.
static NOTICES: std::sync::Mutex<Vec<(String, String, bool)>> = std::sync::Mutex::new(Vec::new());

/// The hotkeys asked for last (modifier flags, virtual key), set on the tray thread.
static WANTED: std::sync::Mutex<Vec<Option<(u32, u32)>>> = std::sync::Mutex::new(Vec::new());
/// How many hotkey ids the tray may hold; ids are indexes into the list.
const MAX_HOTKEYS: usize = 32;

/// Menu labels for the window procedure, set once per process (only one tray per process).
static LABELS: std::sync::OnceLock<[Vec<u16>; 2]> = std::sync::OnceLock::new();

type Handler = Box<dyn FnMut(TrayAction) -> bool>;
type Menu = Box<dyn Fn() -> Vec<Item>>;
thread_local! {
    /// When the icon was last clicked.
    static OPENED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The handler passed to `Tray::run`, called from the window procedure.
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
    /// Builds the quick menu each time it opens, so it shows the state of that moment.
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

/// A line of the quick menu, between "open" and "quit".
pub enum Item {
    /// Picking it sends `TrayAction::Item(id)`.
    Action {
        label: String,
        id: u32,
        checked: bool,
    },
    Separator,
    /// A submenu.
    Menu(String, Vec<Item>),
}

pub struct Tray {
    hwnd: HWND,
    data: NOTIFYICONDATAW,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

impl Tray {
    /// Adds the icon with tooltip `tip` and menu items `open` and `quit`. While the taskbar takes
    /// no icon (it starts beside this program at sign-in), `run` tries again every second.
    pub fn new(tip: &str, open: &str, quit: &str) -> io::Result<Self> {
        if LABELS.set([wide(open), wide(quit)]).is_err() {
            return Err(io::Error::other(
                "a tray icon already exists in this process",
            ));
        }
        let class = wide("ShimmerRgbTray");
        // SAFETY: plain Win32 calls with NUL-terminated strings that outlive them; the window is
        // owned by the returned Tray and destroyed in Drop
        unsafe {
            let instance = GetModuleHandleW(null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..zeroed()
            };
            if RegisterClassW(&wc) == 0 {
                return Err(io::Error::last_os_error());
            }
            TASKBAR_CREATED.store(
                RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
                Relaxed,
            );
            // a hidden top-level window: message-only windows miss the TaskbarCreated, power and
            // end-session broadcasts
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            #[cfg(not(feature = "sim"))]
            // Modern Standby PCs announce sleep only to windows that ask; the display state is sent
            // once now and on every change
            RegisterSuspendResumeNotification(hwnd, DEVICE_NOTIFY_WINDOW_HANDLE);
            #[cfg(not(feature = "sim"))]
            RegisterPowerSettingNotification(
                hwnd,
                &GUID_CONSOLE_DISPLAY_STATE,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            );
            let mut data: NOTIFYICONDATAW = zeroed();
            data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = hwnd;
            data.uID = 1;
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            data.uCallbackMessage = CALLBACK;
            // the executable's icon (resource 1) at the tray's size, else the stock one
            let own = LoadImageW(
                instance,
                1 as _,
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                0,
            );
            data.hIcon = if own.is_null() {
                LoadIconW(null_mut(), IDI_APPLICATION)
            } else {
                own as _
            };
            for (d, s) in data.szTip.iter_mut().zip(tip.encode_utf16().take(127)) {
                *d = s;
            }
            let tray = Self { hwnd, data };
            // Windows keeps a broadcast of the taskbar's from an elevated program unless it asks
            ChangeWindowMessageFilterEx(
                hwnd,
                TASKBAR_CREATED.load(Relaxed),
                MSGFLT_ALLOW,
                null_mut(),
            );
            tray.add();
            Ok(tray)
        }
    }

    /// Puts the icon in the taskbar, or sets the timer that asks again.
    fn add(&self) {
        #[cfg(feature = "sim")]
        let added = crate::sim::world()["taskbar"].as_bool() != Some(false);
        // an icon already there cannot be added, only changed
        // SAFETY: the data names this Tray's window
        #[cfg(not(feature = "sim"))]
        let added = unsafe {
            Shell_NotifyIconW(NIM_ADD, &self.data) != 0
                || Shell_NotifyIconW(NIM_MODIFY, &self.data) != 0
        };
        #[cfg(feature = "sim")]
        crate::sim::record("tray.log", if added { "added" } else { "refused" });
        // SAFETY: this Tray's window; stopping a timer that is not set fails harmlessly
        unsafe {
            if added {
                KillTimer(self.hwnd, RETRY);
                self.notify();
            } else {
                SetTimer(self.hwnd, RETRY, RETRY_MS, None);
            }
        }
    }

    /// Shows the notifications that wait; those the taskbar does not take stay.
    fn notify(&self) {
        NOTICES.lock().unwrap().retain(|(title, text, problem)| {
            #[cfg(feature = "sim")]
            {
                crate::sim::record("notices.log", &format!("{title}: {text}"));
                false
            }
            #[cfg(not(feature = "sim"))]
            {
                let mut data = self.data;
                data.uFlags = NIF_INFO;
                let icon = if *problem { NIIF_WARNING } else { NIIF_INFO };
                data.dwInfoFlags = icon | NIIF_RESPECT_QUIET_TIME;
                for (d, s) in data
                    .szInfoTitle
                    .iter_mut()
                    .zip(title.encode_utf16().take(63))
                {
                    *d = s;
                }
                for (d, s) in data.szInfo.iter_mut().zip(text.encode_utf16().take(255)) {
                    *d = s;
                }
                // SAFETY: a copy of this Tray's data, both texts ended by the zeros after them
                unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) == 0 }
            }
        });
    }

    /// Handles one message of the loop.
    fn handle(&self, msg: &MSG) {
        match msg.message {
            READD => return self.add(),
            NOTIFY => return self.notify(),
            _ => {}
        }
        // SAFETY: a message this thread's queue gave
        unsafe {
            TranslateMessage(msg);
            DispatchMessageW(msg);
        }
    }

    /// A function that asks the tray, from any thread, to act as if Quit was picked.
    pub fn quitter(&self) -> impl Fn() + Send + Sync + 'static {
        let hwnd = self.hwnd as usize; // a window handle may be posted to from any thread
        // SAFETY: posting to a window that is already gone fails harmlessly
        move || unsafe {
            PostMessageW(hwnd as HWND, QUIT_ASKED, 0, 0);
        }
    }

    /// A function that shows, from any thread, a Windows notification (title, text, whether
    /// it tells a problem) from the icon;
    /// a click on it opens the window. Windows holds it back while the user is not to be disturbed.
    pub fn notifier(&self) -> impl Fn(&str, &str, bool) + Send + Sync + 'static {
        let hwnd = self.hwnd as usize;
        move |title, text, problem| {
            NOTICES
                .lock()
                .unwrap()
                .push((title.into(), text.into(), problem));
            // SAFETY: posting to a window that is already gone fails harmlessly
            unsafe { PostMessageW(hwnd as HWND, NOTIFY, 0, 0) };
        }
    }

    /// A function that sets, from any thread, the hotkeys (modifier flags and virtual key, see
    /// `hotkey`) in place of the last ones; none leaves that place empty. A press sends
    /// `TrayAction::Hotkey` with its place; one another app holds sends `HotkeyTaken`.
    pub fn hotkeys(&self) -> impl Fn(Vec<Option<(u32, u32)>>) + Send + Sync + 'static {
        let hwnd = self.hwnd as usize;
        move |keys| {
            *WANTED.lock().unwrap() = keys;
            // SAFETY: posting to a window that is already gone fails harmlessly
            unsafe { PostMessageW(hwnd as HWND, HOTKEYS, 0, 0) };
        }
    }

    /// Runs this thread's message loop, handing everything that happens to `on_action` until it
    /// returns false; `menu` builds the quick menu each time it opens.
    pub fn run(
        &self,
        menu: impl Fn() -> Vec<Item> + 'static,
        on_action: impl FnMut(TrayAction) -> bool + 'static,
    ) {
        HANDLER.with(|h| *h.borrow_mut() = Some(Box::new(on_action)));
        MENU.with(|m| *m.borrow_mut() = Some(Box::new(menu)));
        #[cfg(feature = "sim")]
        return self.simulate();
        // SAFETY: standard message loop on the thread that created the window
        unsafe {
            let mut msg: MSG = zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                self.handle(&msg);
            }
        }
        HANDLER.with(|h| h.borrow_mut().take());
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: the icon and window were created by this Tray
        unsafe {
            #[cfg(not(feature = "sim"))]
            Shell_NotifyIconW(NIM_DELETE, &self.data);
            DestroyWindow(self.hwnd);
        }
    }
}

/// The message loop of a simulation: what the world's events say happens to the tray and the PC.
#[cfg(feature = "sim")]
impl Tray {
    fn simulate(&self) {
        let mut events = crate::sim::Events::default();
        loop {
            // SAFETY: standard message handling on the thread that created the window
            unsafe {
                let mut msg: MSG = zeroed();
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if msg.message == WM_QUIT {
                        HANDLER.with(|h| h.borrow_mut().take());
                        return;
                    }
                    self.handle(&msg);
                }
            }
            for e in events.take() {
                let (word, n) = e.split_once(' ').unwrap_or((&e, ""));
                let n = n.parse().unwrap_or(0);
                match word {
                    "open" => act(TrayAction::Open),
                    "notice" => act(TrayAction::Notice),
                    // a mouse button let go over the icon, through the window procedure
                    "click" => unsafe {
                        PostMessageW(self.hwnd, CALLBACK, 0, WM_LBUTTONUP as LPARAM);
                    },
                    "quit" => act(TrayAction::Quit),
                    "shutdown" => act(TrayAction::EndSession),
                    "sleep" => act(TrayAction::Sleep),
                    "wake" => act(TrayAction::Wake),
                    "display" => act(TrayAction::Display(n != 0)),
                    "item" => act(TrayAction::Item(n)),
                    "hotkey" => act(TrayAction::Hotkey(n)),
                    "menu" => {
                        let items = MENU.with(|m| m.borrow().as_ref().map(|f| f()));
                        written(&items.unwrap_or_default(), "");
                    }
                    _ => {}
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

/// Writes the quick menu to `menu.log`: each item's id, tick and label after its submenu.
#[cfg(feature = "sim")]
fn written(items: &[Item], under: &str) {
    for i in items {
        match i {
            Item::Action { label, id, checked } => {
                let tick = if *checked { "x" } else { " " };
                crate::sim::record("menu.log", &format!("{id} [{tick}] {under}{label}"));
            }
            Item::Separator => {}
            Item::Menu(label, items) => written(items, &format!("{under}{label} > ")),
        }
    }
}

/// Calls the handler; ends the message loop when it says so.
fn act(action: TrayAction) {
    // a handler already running (re-entered through a nested message loop) skips the new action
    let go_on = HANDLER
        .with(|h| {
            h.try_borrow_mut()
                .ok()
                .and_then(|mut h| h.as_mut().map(|f| f(action)))
        })
        .unwrap_or(true);
    if !go_on {
        // SAFETY: posts WM_QUIT to this thread's queue
        unsafe { PostQuitMessage(0) };
    }
}

/// Adds `items` to `menu`.
///
/// # Safety
/// `menu` is a menu handle; submenus are destroyed with it.
unsafe fn append(menu: HMENU, items: &[Item]) {
    // "&" marks a mnemonic in a menu label; "&&" shows one
    let label = |s: &str| wide(&s.replace('&', "&&"));
    // SAFETY: the caller's menu; labels outlive each call
    unsafe {
        for item in items {
            match item {
                Item::Action {
                    label: l,
                    id,
                    checked,
                } => {
                    AppendMenuW(
                        menu,
                        MF_STRING | if *checked { MF_CHECKED } else { 0 },
                        FIRST_ITEM + *id as usize,
                        label(l).as_ptr(),
                    );
                }
                Item::Separator => {
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                }
                Item::Menu(l, items) => {
                    let sub = CreatePopupMenu();
                    append(sub, items);
                    AppendMenuW(menu, MF_STRING | MF_POPUP, sub as usize, label(l).as_ptr());
                }
            }
        }
    }
}

/// Turns icon clicks, power and session messages into actions.
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: called by Windows on the tray thread with a valid window
    unsafe {
        match msg {
            CALLBACK => match lparam as u32 {
                // the second click of a double-click ends with another button-up
                CLICKED => act(TrayAction::Notice),
                WM_LBUTTONUP => {
                    let last = OPENED.replace(GetTickCount64());
                    if GetTickCount64() - last > u64::from(GetDoubleClickTime()) {
                        act(TrayAction::Open);
                    }
                }
                WM_RBUTTONUP => {
                    let [open, quit] = LABELS.get().expect("set before the window exists");
                    let menu = CreatePopupMenu();
                    AppendMenuW(menu, MF_STRING, OPEN, open.as_ptr());
                    let items = MENU
                        .with(|m| m.borrow().as_ref().map(|f| f()))
                        .unwrap_or_default();
                    if !items.is_empty() {
                        AppendMenuW(menu, MF_SEPARATOR, 0, null());
                        append(menu, &items);
                    }
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                    AppendMenuW(menu, MF_STRING, QUIT, quit.as_ptr());
                    let mut at = zeroed();
                    GetCursorPos(&mut at);
                    SetForegroundWindow(hwnd); // otherwise the menu does not close when clicking elsewhere
                    let picked = TrackPopupMenu(
                        menu,
                        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                        at.x,
                        at.y,
                        0,
                        hwnd,
                        null(),
                    );
                    DestroyMenu(menu);
                    PostMessageW(hwnd, WM_NULL, 0, 0);
                    match picked as usize {
                        OPEN => act(TrayAction::Open),
                        QUIT => act(TrayAction::Quit),
                        id if id >= FIRST_ITEM => act(TrayAction::Item((id - FIRST_ITEM) as u32)),
                        _ => {}
                    }
                }
                _ => {}
            },
            // wake is announced once with PBT_APMRESUMEAUTOMATIC (also when the user wakes it)
            WM_POWERBROADCAST => match wparam as u32 {
                PBT_APMSUSPEND => act(TrayAction::Sleep),
                PBT_APMRESUMEAUTOMATIC => act(TrayAction::Wake),
                PBT_POWERSETTINGCHANGE => {
                    let s = &*(lparam as *const POWERBROADCAST_SETTING);
                    if (s.PowerSetting.data1, s.PowerSetting.data2)
                        == (
                            GUID_CONSOLE_DISPLAY_STATE.data1,
                            GUID_CONSOLE_DISPLAY_STATE.data2,
                        )
                    {
                        act(TrayAction::Display(s.Data[0] != 0)); // 0 off, 1 on, 2 dimmed
                    }
                }
                _ => {}
            },
            QUIT_ASKED => act(TrayAction::Quit),
            WM_TIMER if wparam == RETRY => {
                PostMessageW(hwnd, READD, 0, 0);
            }
            HOTKEYS => {
                let keys = WANTED.lock().unwrap().clone();
                for id in 0..MAX_HOTKEYS as i32 {
                    UnregisterHotKey(hwnd, id);
                }
                for (id, (mods, vk)) in keys
                    .iter()
                    .enumerate()
                    .take(MAX_HOTKEYS)
                    .filter_map(|(i, k)| Some((i, (*k)?)))
                {
                    if cfg!(not(feature = "sim"))
                        && RegisterHotKey(hwnd, id as i32, mods | MOD_NOREPEAT, vk) == 0
                    {
                        act(TrayAction::HotkeyTaken(id as u32));
                    }
                }
            }
            WM_HOTKEY => act(TrayAction::Hotkey(wparam as u32)),
            WM_QUERYENDSESSION => return 1, // never holds up shutdown or logoff
            WM_ENDSESSION if wparam != 0 => act(TrayAction::EndSession),
            m if m != 0 && m == TASKBAR_CREATED.load(Relaxed) => {
                PostMessageW(hwnd, READD, 0, 0);
            }
            _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
        }
        if msg == WM_POWERBROADCAST { 1 } else { 0 }
    }
}
