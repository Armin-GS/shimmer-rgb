//! Input sources that effects react to: `audio` listens to what Windows plays, `game` receives
//! the state Counter-Strike 2 and Dota 2 post, `league` reads League of Legends' live data,
//! `forza` receives Forza's Data Out, `flight` reads Microsoft Flight Simulator over SimConnect, `keys` when a key goes down (never which), `screen` looks
//! at the main display, `remote_picture` receives one sent over the network, `rocket` reads Rocket League's Stats API, `processor` and `graphics`
//! measure how busy the processor and the graphics card are (and how warm the card is). Each runs only while frames keep
//! asking for it (`want`); all but `processor` on a thread of their own.

// in a simulated build the captures end in `sim`, so what follows them is unused
#![cfg_attr(feature = "sim", allow(unused, unreachable_code))]

pub mod audio;
pub mod flight;
pub mod forza;
pub mod game;
pub mod graphics;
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

/// The inputs asked for since `asked_since()` last read them: a bit for each kind.
static ASKED: AtomicU8 = AtomicU8::new(0);
pub use shimmer_effects::source::{
    AUDIO, GAMES, KEYS, REMOTE, REMOTE_CONNECTED, REMOTE_HDR, SCREEN, SENSORS,
};

/// The inputs frames asked for since the last call (they ask every frame while an effect that
/// follows one is shown), as bits; 0 for none.
pub fn asked_since() -> u8 {
    ASKED.swap(0, Relaxed)
}

/// Marks inputs `bits` as asked for.
fn ask(bits: u8) {
    ASKED.fetch_or(bits, Relaxed);
}

static REPORT: OnceLock<Box<dyn Fn(String) + Send + Sync>> = OnceLock::new();

/// Where the sources say why they cannot run (set once, by the program that draws the effects).
pub fn on_problem(report: impl Fn(String) + Send + Sync + 'static) {
    let _ = REPORT.set(Box::new(report));
}

/// The games whose data arrives now (a match or race is on), for the effects that follow them.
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

/// A source's thread runs while frames keep asking for it; about a second after the last ask
/// the source closes its device and the thread sleeps.
struct Lease {
    asked: AtomicBool,
    started: AtomicBool,
    /// Its bit of `asked_since`.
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

    /// Renews the lease, starting `run` on a thread of its own the first time. One atomic store
    /// after that, so frames can call it every time.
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

/// A capture that ran this long before it failed was working: its failure starts the count anew.
const RAN: Duration = Duration::from_secs(10);

/// A source's thread: runs `capture` whenever asked; when it fails (no device, the device went
/// away, the desktop is locked) clears what the effects see and tries again a second later. The
/// third failure in a row is reported once (not a refusal while the desktop is locked); a capture
/// that ran a while before it failed (the lock screen, a full-screen game starting) counts anew.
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
