//! Input sources for the effects: sound, screen, a picture from the network, games, key presses,
//! processor and graphics load. Each runs only while frames ask for it (`want`), all but
//! `processor` on their own thread.

// in a simulated build the captures end in `sim`, leaving the rest unused
#![cfg_attr(feature = "sim", allow(unused, unreachable_code))]

pub mod audio;
pub mod flight;
pub mod forza;
mod game_files;
pub mod game_state;
pub mod graphics;
mod grid;
mod http_post;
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
use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL};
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

    /// Renews the lease, starting the source's thread (`serve`) the first time; one atomic store
    /// after that.
    fn want(
        &'static self,
        what: &'static str,
        capture: fn() -> windows::core::Result<()>,
        clear: fn(),
    ) {
        self.asked.store(true, Relaxed);
        ask(self.bit);
        if !self.started.swap(true, Relaxed) {
            let _ = std::thread::Builder::new()
                .name(what.into())
                .spawn(move || self.serve(what, capture, clear));
        }
    }

    /// A count of the time since a frame asked, for one run of a source.
    fn run(&self) -> Run<'_> {
        Run(self, Instant::now())
    }

    /// Runs `capture` while asked for and calls `clear` after it. A failure is tried again a
    /// second later; the third in a row is reported, unless access was denied (a locked desktop).
    fn serve(&self, what: &str, capture: fn() -> windows::core::Result<()>, clear: fn()) {
        // SAFETY: once per thread, before any other COM call on it
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut failed = 0;
        loop {
            if self.asked.swap(false, Relaxed) {
                let started = Instant::now();
                let result = capture();
                clear();
                match result {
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
                        std::thread::sleep(Duration::from_secs(1));
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// A capture that ran longer than this restarts the count of failures.
const RAN: Duration = Duration::from_secs(10);

/// A source's lease and when a frame last asked.
struct Run<'a>(&'a Lease, Instant);

impl Run<'_> {
    /// Whether a frame asked within the last second.
    fn on(&mut self) -> bool {
        if self.0.asked.swap(false, Relaxed) {
            self.1 = Instant::now();
        }
        self.1.elapsed() <= Duration::from_secs(1)
    }
}

/// A source's failure.
fn failed(why: impl std::fmt::Display) -> windows::core::Error {
    windows::core::Error::new(E_FAIL, why.to_string())
}

/// A failure to open `port`.
fn at_port(port: u16) -> impl Fn(std::io::Error) -> windows::core::Error {
    move |e| failed(format!("port {port}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    #[test]
    fn a_source_starts_when_asked_ends_a_second_later_and_is_cleared_each_time() {
        static LEASE: Lease = Lease::new(0);
        static RUNS: AtomicU32 = AtomicU32::new(0);
        static CLEARED: AtomicU32 = AtomicU32::new(0);
        fn want() {
            let capture = || {
                RUNS.fetch_add(1, Relaxed);
                let mut run = LEASE.run();
                while run.on() {
                    std::thread::sleep(Duration::from_millis(20));
                }
                match RUNS.load(Relaxed) {
                    1 => Ok(()),
                    _ => Err(failed("broken")),
                }
            };
            LEASE.want("a test source", capture, || {
                CLEARED.fetch_add(1, Relaxed);
            });
        }
        let counts = || (RUNS.load(Relaxed), CLEARED.load(Relaxed));
        let reach = |to: (u32, u32)| {
            let start = Instant::now();
            while counts() != to {
                assert!(start.elapsed() < Duration::from_secs(5), "{:?}", counts());
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let mut last = Instant::now();
        for _ in 0..15 {
            last = Instant::now();
            want();
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(counts(), (1, 0), "still running while asked");
        reach((1, 1));
        assert!(last.elapsed() > Duration::from_secs(1), "a second more");
        want();
        reach((2, 2)); // cleared after a failure too
    }
}
