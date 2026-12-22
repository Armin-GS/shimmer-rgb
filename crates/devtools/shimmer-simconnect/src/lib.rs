//! A stand-in for the simulator's `SimConnect.dll`, for the simulation (`docs/simulation.md`):
//! the simulator "runs" while the world file has a `flight` entry, a list of the values the
//! client defined, in its order. `SimConnect_Open` fails without one; once it goes, the next
//! message says the simulator quit. Every other call gives the newest values, then nothing.

#![allow(non_snake_case)] // named as the library it stands in for

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

const E_FAIL: i32 = 0x8000_4005_u32 as i32;
const RECV_QUIT: u32 = 3;
const RECV_SIMOBJECT_DATA: u32 = 8;

/// Values defined, the request asked for, whether the next call gives nothing, and the message
/// handed out last (kept until the next call, as the real library does).
static DEFINED: AtomicU32 = AtomicU32::new(0);
static REQUEST: AtomicU32 = AtomicU32::new(0);
static GAP: AtomicBool = AtomicBool::new(false);
static MESSAGE: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// The world file's `flight` entry, if the simulator "runs".
fn flight() -> Option<Vec<f64>> {
    let dir = std::env::var_os("SHIMMER_SIM").map_or_else(
        || {
            std::env::current_exe()
                .unwrap_or_default()
                .with_file_name("sim-data")
        },
        PathBuf::from,
    );
    let text = std::fs::read_to_string(dir.join("world.json")).ok()?;
    let world: serde_json::Value = serde_json::from_str(&text).ok()?;
    let values = world.get("flight")?.as_array()?;
    Some(values.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect())
}

/// A message of kind `id` with `body` after its header (size, version, kind).
fn message(id: u32, body: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(12 + body.len());
    for v in [12 + body.len() as u32, 6, id] {
        m.extend(v.to_le_bytes());
    }
    m.extend(body);
    m
}

/// # Safety
/// `handle` points to a writable handle.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn SimConnect_Open(
    handle: *mut isize,
    _name: *const u8,
    _window: isize,
    _message: u32,
    _event: isize,
    _config: u32,
) -> i32 {
    if flight().is_none() {
        return E_FAIL;
    }
    DEFINED.store(0, Relaxed);
    // SAFETY: the caller's handle
    unsafe { *handle = 1 };
    0
}

#[unsafe(no_mangle)]
pub extern "system" fn SimConnect_Close(_handle: isize) -> i32 {
    0
}

#[unsafe(no_mangle)]
pub extern "system" fn SimConnect_AddToDataDefinition(
    _handle: isize,
    _definition: u32,
    _name: *const u8,
    _units: *const u8,
    _kind: u32,
    _epsilon: f32,
    _datum: u32,
) -> i32 {
    DEFINED.fetch_add(1, Relaxed);
    0
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn SimConnect_RequestDataOnSimObject(
    _handle: isize,
    request: u32,
    _definition: u32,
    _object: u32,
    _period: u32,
    _flags: u32,
    _origin: u32,
    _interval: u32,
    _limit: u32,
) -> i32 {
    REQUEST.store(request, Relaxed);
    0
}

#[unsafe(no_mangle)]
pub extern "system" fn SimConnect_SubscribeToSystemEvent(
    _handle: isize,
    _event: u32,
    _name: *const u8,
) -> i32 {
    0
}

/// # Safety
/// `data` and `size` point to writable places.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn SimConnect_GetNextDispatch(
    _handle: isize,
    data: *mut *const u8,
    size: *mut u32,
) -> i32 {
    if GAP.fetch_xor(true, Relaxed) {
        return E_FAIL;
    }
    let mut m = MESSAGE.lock().unwrap();
    *m = match flight() {
        None => message(RECV_QUIT, &[]),
        Some(values) => {
            let n = DEFINED.load(Relaxed);
            let mut body = Vec::new();
            for v in [REQUEST.load(Relaxed), 0, 1, 0, 1, 1, n] {
                body.extend(v.to_le_bytes());
            }
            for i in 0..n as usize {
                body.extend(values.get(i).copied().unwrap_or(0.0).to_le_bytes());
            }
            message(RECV_SIMOBJECT_DATA, &body)
        }
    };
    // SAFETY: the caller's places; the message stays in MESSAGE until the next call
    unsafe {
        *data = m.as_ptr();
        *size = m.len() as u32;
    }
    0
}
