//! The link to smart lights on the network (`shimmer_devices::smart`): a thread for each, so one
//! that is slow or gone holds up nothing. Each shows the newest colours at the light's own pace,
//! and gives the light back as it was when it is let go.

use shimmer_config::NetworkKeys;
use shimmer_devices::smart::{self, Lamp, Rgb, UPKEEP};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Time between attempts to reach a light.
const RETRY: Duration = Duration::from_secs(5);
/// Longest wait at Quit for the lights to go back to what they showed.
const LEAVE: Duration = Duration::from_secs(3);

const FINE: u8 = 0;
const SILENT: u8 = 1;
const UNPAIRED: u8 = 2;

#[derive(Default)]
struct Want {
    colours: Vec<Rgb>,
    /// Counts the changes of `colours`.
    change: u64,
    end: bool,
}

#[derive(Default)]
struct Shared {
    want: Mutex<Want>,
    changed: Condvar,
    state: AtomicU8,
}

impl Shared {
    fn want(&self) -> MutexGuard<'_, Want> {
        self.want.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until `done` says so or `time` passes.
    fn wait(&self, time: Duration, done: impl Fn(&Want) -> bool) -> MutexGuard<'_, Want> {
        self.changed
            .wait_timeout_while(self.want(), time, |w| !done(w))
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }
}

struct Worker {
    shared: Arc<Shared>,
    thread: JoinHandle<()>,
}

pub struct Link {
    lights: HashMap<String, Worker>,
    /// Lights let go of whose threads may still be giving them back.
    leaving: HashMap<String, JoinHandle<()>>,
    keys: PathBuf,
}

impl Link {
    pub fn new(keys: &Path) -> Self {
        Self {
            lights: HashMap::new(),
            leaving: HashMap::new(),
            keys: keys.into(),
        }
    }

    /// Hands the light at `address` its newest colours (none: dark); false while it does not take
    /// any.
    pub fn send(&mut self, address: &str, colours: &[Rgb]) -> Option<bool> {
        let w = match self.lights.get(address) {
            Some(w) => w,
            None => {
                let shared = Arc::new(Shared::default());
                let (s, at, keys) = (shared.clone(), address.to_string(), self.keys.clone());
                let before = self.leaving.remove(address);
                let thread = std::thread::spawn(move || {
                    // the thread that had this light finishes with it first
                    let _ = before.map(JoinHandle::join);
                    drive(&s, &at, &keys);
                });
                let w = Worker { shared, thread };
                self.lights.entry(address.into()).or_insert(w)
            }
        };
        let mut want = w.shared.want();
        if colours.is_empty() {
            if want.colours.iter().any(|c| *c != [0; 3]) {
                want.colours.fill([0; 3]);
                want.change += 1;
            }
        } else if want.colours != colours {
            want.colours.clear();
            want.colours.extend_from_slice(colours);
            want.change += 1;
        }
        drop(want);
        w.shared.changed.notify_all();
        Some(w.shared.state.load(Relaxed) == FINE)
    }

    /// What keeps the light at `address` from taking colours.
    pub fn why(&self, address: &str) -> &'static str {
        match self
            .lights
            .get(address)
            .map(|w| w.shared.state.load(Relaxed))
        {
            Some(UNPAIRED) => "Has to be paired again: remove it and find it anew",
            _ => "Not answering",
        }
    }

    /// Lets go of the light at `address`, which goes back to what it showed before.
    pub fn release(&mut self, address: &str) {
        if let Some(w) = self.lights.remove(address) {
            w.shared.want().end = true;
            w.shared.changed.notify_all();
            self.leaving.insert(address.into(), w.thread);
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let all: Vec<String> = self.lights.keys().cloned().collect();
        all.iter().for_each(|a| self.release(a));
        let until = Instant::now() + LEAVE;
        while Instant::now() < until && self.leaving.values().any(|t| !t.is_finished()) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Keeps the light at `address` showing what is wanted until it is let go.
fn drive(s: &Shared, address: &str, keys: &Path) {
    while !s.want().end {
        let key = shimmer_config::load::<NetworkKeys>(keys)
            .map(|k| k.of(smart::key_name(address)))
            .unwrap_or_default();
        let done = smart::open(address, &key).and_then(|mut lamp| {
            s.state.store(FINE, Relaxed);
            let done = show(s, &mut *lamp);
            if s.want().end {
                lamp.restore();
            }
            done
        });
        if let Err(e) = done {
            let state = match e.kind() {
                io::ErrorKind::PermissionDenied => UNPAIRED,
                _ => SILENT,
            };
            s.state.store(state, Relaxed);
            drop(s.wait(RETRY, |w| w.end));
        }
    }
}

fn show(s: &Shared, lamp: &mut dyn Lamp) -> io::Result<()> {
    let (mut shown, mut whole, mut colours) = (0, true, Vec::new());
    let mut checked = Instant::now();
    loop {
        let left = UPKEEP.saturating_sub(checked.elapsed());
        let want = s.wait(left, |w| w.end || w.change != shown || !whole);
        if want.end {
            return Ok(());
        }
        whole &= want.change == shown;
        shown = want.change;
        colours.clone_from(&want.colours);
        drop(want);
        // on time also while the colours keep changing, as an effect's do
        if checked.elapsed() >= UPKEEP {
            checked = Instant::now();
            whole &= !lamp.check()?;
        }
        if !whole {
            whole = lamp.show(&colours)?;
        }
        std::thread::sleep(lamp.gap());
    }
}
