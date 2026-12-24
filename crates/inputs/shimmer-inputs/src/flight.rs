//! Microsoft Flight Simulator (2020 and 2024) through SimConnect, the simulator's interface for
//! other programs. Its client library, `SimConnect.dll`, comes with the simulator's free SDK
//! (installed from the simulator's developer mode); it is loaded from there at run time
//! (`dll`), and only while an effect follows the simulator. The user's aircraft is read every
//! simulated frame: its lights, warnings, gear, throttle and airspeed.

use shimmer_effects::{Game, Kind, set_game};
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{E_FAIL, FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
};
use windows::core::{HSTRING, PCSTR};

/// With no data for this long the simulator is paused, in a menu or closed.
const QUIET: Duration = Duration::from_secs(2);
/// Steam's numbers for the simulator (2020, 2024), and its Microsoft Store packages.
const STEAM_APPS: [&str; 2] = ["1250410", "2537590"];
const STORE_PACKAGES: [&str; 2] = [
    "Microsoft.FlightSimulator_8wekyb3d8bbwe",
    "Microsoft.Limitless_8wekyb3d8bbwe",
];

/// The simulation variables read, with their units: first the flags in `Game::status` bit
/// order (`Game::NAV` to `Game::AUTOPILOT`), then the gear down and the throttle (0 to 1) and
/// the indicated airspeed.
const VARS: [(&CStr, &CStr); 11] = [
    (c"LIGHT NAV", c"Bool"),
    (c"LIGHT BEACON", c"Bool"),
    (c"LIGHT STROBE", c"Bool"),
    (c"LIGHT LANDING", c"Bool"),
    (c"STALL WARNING", c"Bool"),
    (c"OVERSPEED WARNING", c"Bool"),
    (c"SIM ON GROUND", c"Bool"),
    (c"AUTOPILOT MASTER", c"Bool"),
    (c"GEAR TOTAL PCT EXTENDED", c"Percent Over 100"),
    (
        c"GENERAL ENG THROTTLE LEVER POSITION:1",
        c"Percent Over 100",
    ),
    (c"AIRSPEED INDICATED", c"Knots"),
];

static LEASE: crate::Lease = crate::Lease::new(crate::GAMES);

/// Keeps the simulator read for about the next second.
pub fn want() {
    LEASE.want("flight", || {
        crate::serve("Flight Simulator", &LEASE, capture, || {
            set_game(Kind::FlightSim, Game::default())
        })
    });
}

/// Whether the simulator is installed: from Steam (in any of its libraries) or the Microsoft
/// Store.
pub fn installed() -> bool {
    let steam = shimmer_platform::steam_folder();
    let on_steam = steam.as_deref().is_some_and(|s| {
        crate::game::libraries(s).any(|lib| {
            let apps = lib.join("steamapps");
            (STEAM_APPS.iter()).any(|id| apps.join(format!("appmanifest_{id}.acf")).is_file())
        })
    });
    #[cfg(feature = "sim")]
    let packages = Some(shimmer_platform::sim::dir().join("Packages"));
    #[cfg(not(feature = "sim"))]
    let packages = std::env::var_os("LOCALAPPDATA").map(|l| Path::new(&l).join("Packages"));
    on_steam || packages.is_some_and(|p| STORE_PACKAGES.iter().any(|k| p.join(k).is_dir()))
}

/// Where `SimConnect.dll` may be: in the SDK folders named by the SDK installers' variables,
/// then in their default folders on the system drive. A simulation has a stand-in beside the
/// program.
fn places() -> Vec<PathBuf> {
    #[cfg(feature = "sim")]
    if shimmer_platform::sim::world()["sdk"].as_bool() == Some(false) {
        return Vec::new();
    }
    #[cfg(feature = "sim")]
    return std::env::current_exe()
        .map(|e| e.with_file_name("SimConnect.dll"))
        .into_iter()
        .collect();
    let lib = |root: PathBuf| {
        root.join("SimConnect SDK")
            .join("lib")
            .join("SimConnect.dll")
    };
    let mut v: Vec<PathBuf> = (["MSFS2024_SDK", "MSFS_SDK"].into_iter())
        .filter_map(std::env::var_os)
        .map(|r| lib(r.into()))
        .collect();
    if let Some(drive) = std::env::var_os("SystemDrive") {
        let root = PathBuf::from(format!("{}\\", drive.to_string_lossy()));
        v.extend(["MSFS 2024 SDK", "MSFS SDK"].map(|d| lib(root.join(d))));
    }
    v
}

/// The client library to load: the first in `places` that is there.
pub fn dll() -> Option<PathBuf> {
    places().into_iter().find(|p| p.is_file())
}

/// The library to read the simulator with, or why it cannot be read.
pub fn ready() -> Result<PathBuf, String> {
    if !installed() {
        return Err("Microsoft Flight Simulator is not installed.".into());
    }
    dll().ok_or_else(|| {
        "SimConnect.dll was not found. Install the simulator's free SDK: in the simulator, turn \
         on Developer Mode, then choose Help, SDK Installer."
            .into()
    })
}

// SimConnect's calls (`SimConnect.h` in the SDK); every one returns an HRESULT
type Proc = unsafe extern "system" fn() -> isize;
type Open = unsafe extern "system" fn(*mut isize, *const u8, isize, u32, isize, u32) -> i32;
type Close = unsafe extern "system" fn(isize) -> i32;
type AddToDataDefinition =
    unsafe extern "system" fn(isize, u32, *const u8, *const u8, u32, f32, u32) -> i32;
type RequestDataOnSimObject =
    unsafe extern "system" fn(isize, u32, u32, u32, u32, u32, u32, u32, u32) -> i32;
type SubscribeToSystemEvent = unsafe extern "system" fn(isize, u32, *const u8) -> i32;
type GetNextDispatch = unsafe extern "system" fn(isize, *mut *const u8, *mut u32) -> i32;

const DATATYPE_FLOAT64: u32 = 4;
const OBJECT_USER: u32 = 0;
const PERIOD_SIM_FRAME: u32 = 3;
const UNUSED: u32 = u32::MAX;
const RECV_QUIT: u32 = 3;
const RECV_EVENT: u32 = 4;
const RECV_SIMOBJECT_DATA: u32 = 8;
/// The client's own numbers for its data definition, request and events.
const DEFINITION: u32 = 1;
const REQUEST: u32 = 1;
const EVENT_SIM: u32 = 1;
const EVENT_PAUSE: u32 = 2;

/// The loaded library and its calls; unloaded when dropped.
struct Library {
    module: HMODULE,
    open: Open,
    close: Close,
    add: AddToDataDefinition,
    request: RequestDataOnSimObject,
    subscribe: SubscribeToSystemEvent,
    next: GetNextDispatch,
}

impl Library {
    fn load(path: &Path) -> windows::core::Result<Self> {
        // SAFETY: the SDK's own client library; its dependencies resolve from its own folder
        let module =
            unsafe { LoadLibraryExW(&HSTRING::from(path), None, LOAD_WITH_ALTERED_SEARCH_PATH) }?;
        let call = |name: &CStr| {
            // SAFETY: a name from SimConnect.h, looked up in the module just loaded
            unsafe { GetProcAddress(module, PCSTR(name.as_ptr().cast())) }.ok_or_else(|| {
                let name = name.to_string_lossy();
                windows::core::Error::new(E_FAIL, format!("SimConnect.dll has no {name}"))
            })
        };
        // SAFETY: each call cast to its signature in SimConnect.h
        let lib = unsafe {
            Library {
                module,
                open: std::mem::transmute::<Proc, Open>(call(c"SimConnect_Open")?),
                close: std::mem::transmute::<Proc, Close>(call(c"SimConnect_Close")?),
                add: std::mem::transmute::<Proc, AddToDataDefinition>(call(
                    c"SimConnect_AddToDataDefinition",
                )?),
                request: std::mem::transmute::<Proc, RequestDataOnSimObject>(call(
                    c"SimConnect_RequestDataOnSimObject",
                )?),
                subscribe: std::mem::transmute::<Proc, SubscribeToSystemEvent>(call(
                    c"SimConnect_SubscribeToSystemEvent",
                )?),
                next: std::mem::transmute::<Proc, GetNextDispatch>(call(
                    c"SimConnect_GetNextDispatch",
                )?),
            }
        };
        Ok(lib)
    }

    /// A connection to the running simulator asking for the aircraft every simulated frame,
    /// and for the simulation starting, stopping and pausing; none while it is not running.
    fn connect(&self) -> Option<isize> {
        let mut h = 0;
        // SAFETY: the calls as SimConnect.h declares them, with NUL-terminated names; the
        // handle is closed by `Drop for Connection`
        unsafe {
            let ok = (self.open)(&mut h, c"Shimmer RGB".as_ptr().cast(), 0, 0, 0, 0) >= 0;
            if !ok || h == 0 {
                return None;
            }
            for (name, unit) in VARS {
                let (n, u) = (name.as_ptr().cast(), unit.as_ptr().cast());
                (self.add)(h, DEFINITION, n, u, DATATYPE_FLOAT64, 0.0, UNUSED);
            }
            (self.request)(
                h,
                REQUEST,
                DEFINITION,
                OBJECT_USER,
                PERIOD_SIM_FRAME,
                0,
                0,
                0,
                0,
            );
            (self.subscribe)(h, EVENT_SIM, c"Sim".as_ptr().cast());
            (self.subscribe)(h, EVENT_PAUSE, c"Pause".as_ptr().cast());
        }
        Some(h)
    }

    /// The next message waiting on connection `h`, copied out of the library's buffer.
    fn next(&self, h: isize, into: &mut [u8; 512]) -> Option<usize> {
        let (mut data, mut size) = (std::ptr::null(), 0u32);
        // SAFETY: the library keeps `size` bytes at `data` until the next call on `h`
        unsafe {
            if (self.next)(h, &mut data, &mut size) < 0 || data.is_null() {
                return None;
            }
            let n = (size as usize).min(into.len());
            std::ptr::copy_nonoverlapping(data, into.as_mut_ptr(), n);
            Some(n)
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: loaded by `load`; no call into it follows
        let _ = unsafe { FreeLibrary(self.module) };
    }
}

/// What one message from the simulator says.
#[derive(Debug, PartialEq)]
enum Message {
    /// The aircraft's values, in `VARS` order.
    Data([f64; VARS.len()]),
    /// A subscribed event and its data (1 for started or paused, 0 for stopped or going on).
    Event(u32, u32),
    Quit,
    Other,
}

/// Reads a message: a header of its size, version and kind (u32 each, little endian); an event
/// adds its group, number and data; aircraft data adds its request, object, definition, flags,
/// entry, count and value count, then the values from byte 40.
fn message(m: &[u8]) -> Message {
    let u32_at = |i: usize| {
        m.get(i..i + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    match u32_at(8) {
        Some(RECV_QUIT) => Message::Quit,
        Some(RECV_EVENT) => match (u32_at(16), u32_at(20)) {
            (Some(id), Some(data)) => Message::Event(id, data),
            _ => Message::Other,
        },
        Some(RECV_SIMOBJECT_DATA) if u32_at(12) == Some(REQUEST) => {
            let mut v = [0.0; VARS.len()];
            for (i, out) in v.iter_mut().enumerate() {
                let Some(b) = m.get(40 + i * 8..48 + i * 8) else {
                    return Message::Other;
                };
                *out = f64::from_le_bytes(b.try_into().unwrap_or_default());
            }
            Message::Data(v)
        }
        _ => Message::Other,
    }
}

/// The aircraft as the effects see it, from its values in `VARS` order.
fn state(v: &[f64; VARS.len()]) -> Game {
    let status = (0..8).filter(|&i| v[i] > 0.5).fold(0u8, |s, i| s | 1 << i);
    Game {
        live: true,
        status,
        gear: v[8].clamp(0.0, 1.0) as f32,
        throttle: v[9].clamp(0.0, 1.0) as f32,
        speed: v[10].max(0.0) as f32,
        ..Game::default()
    }
}

/// The connection, closed when dropped.
struct Connection<'a>(&'a Library, isize);

impl Drop for Connection<'_> {
    fn drop(&mut self) {
        // SAFETY: a handle `connect` opened, closed once
        let _ = unsafe { (self.0.close)(self.1) };
    }
}

/// Reads the simulator until no frame asked for it for a second; while it is not running, tries
/// to connect every two seconds.
fn capture() -> windows::core::Result<()> {
    let lib = Library::load(&ready().map_err(|e| windows::core::Error::new(E_FAIL, e))?)?;
    let mut asked = Instant::now();
    let mut buffer = [0u8; 512];
    loop {
        let Some(h) = lib.connect() else {
            for _ in 0..10 {
                if LEASE.asked() {
                    asked = Instant::now();
                } else if asked.elapsed() > Duration::from_secs(1) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            continue;
        };
        let connection = Connection(&lib, h);
        // in a flight unless told otherwise; live while the aircraft keeps coming
        let (mut running, mut paused, mut heard) = (true, false, None::<Instant>);
        loop {
            if LEASE.asked() {
                asked = Instant::now();
            } else if asked.elapsed() > Duration::from_secs(1) {
                set_game(Kind::FlightSim, Game::default());
                return Ok(());
            }
            let mut quit = false;
            while let Some(n) = lib.next(connection.1, &mut buffer) {
                match message(&buffer[..n]) {
                    Message::Data(v) if running && !paused => {
                        set_game(Kind::FlightSim, state(&v));
                        heard = Some(Instant::now());
                    }
                    Message::Event(EVENT_SIM, on) => running = on == 1,
                    Message::Event(EVENT_PAUSE, on) => paused = on == 1,
                    Message::Quit => quit = true,
                    _ => {}
                }
            }
            if quit {
                break;
            }
            if heard.is_some_and(|t| t.elapsed() > QUIET) || !running || paused {
                heard = None;
                set_game(Kind::FlightSim, Game::default());
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        set_game(Kind::FlightSim, Game::default());
        drop(connection);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(values: [f64; VARS.len()]) -> Vec<u8> {
        let mut m = Vec::new();
        let size = 40 + 8 * VARS.len() as u32;
        for v in [
            size,
            6,
            RECV_SIMOBJECT_DATA,
            REQUEST,
            0,
            DEFINITION,
            0,
            1,
            1,
            11,
        ] {
            m.extend(v.to_le_bytes());
        }
        values.iter().for_each(|v| m.extend(v.to_le_bytes()));
        m
    }

    #[test]
    fn the_aircraft_comes_as_lights_warnings_gear_and_throttle() {
        let mut v = [0.0; VARS.len()];
        (v[0], v[1], v[4], v[7]) = (1.0, 1.0, 1.0, 1.0);
        (v[8], v[9], v[10]) = (0.5, 1.2, 140.0);
        let Message::Data(got) = message(&data(v)) else {
            panic!("aircraft data")
        };
        let g = state(&got);
        assert_eq!(
            (g.live, g.status, g.gear, g.throttle, g.speed),
            (
                true,
                Game::NAV | Game::BEACON | Game::STALL | Game::AUTOPILOT,
                0.5,
                1.0,
                140.0
            )
        );
        assert_eq!(message(&data(v)[..60]), Message::Other, "cut short");
        let mut event = Vec::new();
        for x in [24, 6, RECV_EVENT, 0, EVENT_PAUSE, 1] {
            event.extend(x.to_le_bytes());
        }
        assert_eq!(message(&event), Message::Event(EVENT_PAUSE, 1));
        let quit: Vec<u8> = [12u32, 6, RECV_QUIT]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        assert_eq!(message(&quit), Message::Quit);
    }

    #[test]
    #[cfg(not(feature = "sim"))]
    fn the_library_is_looked_for_only_in_the_sdk_folders() {
        let p = places();
        assert!(p.len() >= 2, "{p:?}");
        assert!(
            p.iter()
                .all(|f| f.ends_with(r"SimConnect SDK\lib\SimConnect.dll")),
            "{p:?}"
        );
    }
}
