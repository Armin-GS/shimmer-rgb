//! Input sources for the effects: sound, screen, a picture from the network, games, key presses,
//! processor and graphics load. Each runs only while frames ask for it (`want`), all but
//! `processor` on their own thread.

// in a simulated build the captures end in `sim`, leaving the rest unused
#![cfg_attr(feature = "sim", allow(unused, unreachable_code))]

pub mod audio;
pub mod flight;
pub mod forza;
pub mod game_state;
pub mod graphics;
mod grid;
pub mod keys;
pub mod league;
pub mod processor;
pub mod remote_picture;
pub mod rocket;
pub mod screen;
#[cfg(feature = "sim")]
mod sim;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

/// The inputs asked for since the last `asked_since`, one bit for each kind.
static ASKED: AtomicU8 = AtomicU8::new(0);
pub use shimmer_effects::source::{
    AUDIO, GAMES, KEYS, REMOTE, REMOTE_CONNECTED, REMOTE_HDR, SCREEN, SENSORS,
};

/// The inputs asked for since the last call, as bits; 0 for none.
pub fn asked_since() -> u8 {
    ASKED.swap(0, Relaxed)
}

/// Marks the inputs `bits` as asked for.
fn ask(bits: u8) {
    ASKED.fetch_or(bits, Relaxed);
}

static REPORT: OnceLock<Box<dyn Fn(String) + Send + Sync>> = OnceLock::new();

/// Sets where sources report why they cannot run; only the first call counts.
pub fn on_problem(report: impl Fn(String) + Send + Sync + 'static) {
    let _ = REPORT.set(Box::new(report));
}

/// The games whose data is arriving.
pub fn receiving() -> Vec<shimmer_effects::Kind> {
    use shimmer_effects::Kind;
    [
        Kind::CounterStrike,
        Kind::Dota2,
        Kind::League,
        Kind::Forza,
        Kind::RocketLeague,
        Kind::FlightSim,
    ]
    .into_iter()
    .filter(|&k| shimmer_effects::game(k).live)
    .collect()
}

/// Keeps a source running while frames ask for it.
struct Lease {
    asked: AtomicBool,
    started: AtomicBool,
    /// Its bit in `asked_since`.
    bit: u8,
}

impl Lease {
    const fn new(bit: u8) -> Self {
        Lease {
            asked: AtomicBool::new(false),
            started: AtomicBool::new(false),
            bit,
        }
    }

    /// Renews the lease, starting `run` on its own thread the first time; one atomic store after
    /// that.
    fn want(&'static self, name: &str, run: fn()) {
        self.asked.store(true, Relaxed);
        ask(self.bit);
        if !self.started.swap(true, Relaxed) {
            let _ = std::thread::Builder::new().name(name.into()).spawn(run);
        }
    }

    /// Whether a frame asked since the last call.
    fn asked(&self) -> bool {
        self.asked.swap(false, Relaxed)
    }
}

/// A capture that ran longer than this restarts the count of failures.
const RAN: Duration = Duration::from_secs(10);

/// A source's thread: runs `capture` while asked for. After a failure it calls `clear` and tries
/// again a second later; the third failure in a row is reported, unless access was denied (a
/// locked desktop).
fn serve(what: &str, lease: &Lease, capture: fn() -> windows::core::Result<()>, clear: fn()) {
    // SAFETY: once per thread, before any other COM call on it
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut failed = 0;
    loop {
        if lease.asked() {
            let started = Instant::now();
            match capture() {
                Ok(()) => failed = 0,
                Err(e) => {
                    failed = if started.elapsed() > RAN {
                        1
                    } else {
                        failed + 1
                    };
                    if failed == 3 && e.code() != E_ACCESSDENIED {
                        if let Some(report) = REPORT.get() {
                            report(format!("{what} not available: {e}"));
                        }
                    }
                    clear();
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}
