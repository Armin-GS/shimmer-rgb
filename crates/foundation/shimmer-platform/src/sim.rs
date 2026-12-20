//! The simulated PC of a `sim` build (`docs/simulation.md`): what is plugged in, running and
//! happening comes from `world.json` in the simulation's folder instead of from Windows, and
//! whatever the app would change or open on the PC is written to files there.

use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

/// How often a changed world file is looked for.
const LOOK: Duration = Duration::from_millis(20);

/// The simulation's folder: `SHIMMER_SIM`, else `sim-data` beside the program.
pub fn dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        std::env::var_os("SHIMMER_SIM").map_or_else(
            || {
                let exe = std::env::current_exe().unwrap_or_default();
                exe.with_file_name("sim-data")
            },
            PathBuf::from,
        )
    })
    .clone()
}

struct Cache {
    looked: Option<Instant>,
    changed: Option<SystemTime>,
    world: Arc<Value>,
}

/// The world as its file describes it now; the last readable one while the file is being
/// written, and an empty PC without one.
pub fn world() -> Arc<Value> {
    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let c = cache.get_or_insert_with(|| Cache {
        looked: None,
        changed: None,
        world: Arc::default(),
    });
    if c.looked.is_none_or(|t| t.elapsed() >= LOOK) {
        c.looked = Some(Instant::now());
        let path = dir().join("world.json");
        let changed = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if changed.is_some() && changed != c.changed {
            let read = std::fs::read(&path).ok();
            if let Some(w) = read.and_then(|b| serde_json::from_slice(&b).ok()) {
                (c.world, c.changed) = (Arc::new(w), changed);
            }
        }
    }
    c.world.clone()
}

/// The text at `key` of the world, empty without it.
pub fn text(key: &str) -> String {
    world()[key].as_str().unwrap_or_default().to_string()
}

/// The list of texts at `key` of the world.
pub fn list(key: &str) -> Vec<String> {
    let w = world();
    let all = w[key].as_array().into_iter().flatten();
    all.filter_map(|v| v.as_str().map(String::from)).collect()
}

/// Adds a line to `file` in the simulation's folder: what the app would have done on the PC.
pub fn record(file: &str, line: &str) {
    let _ = std::fs::create_dir_all(dir());
    let f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir().join(file));
    if let Ok(mut f) = f {
        let _ = writeln!(f, "{line}");
    }
}

/// The world's `events` ("sleep", "wake", "quit", "item 3000", "key 0.5 0.5"...), each handed to
/// a reader once; those there when the reader starts are past.
pub struct Events(usize);

impl Default for Events {
    fn default() -> Self {
        Self(list("events").len())
    }
}

impl Events {
    pub fn take(&mut self) -> Vec<String> {
        let all = list("events");
        let new = all.get(self.0..).unwrap_or_default().to_vec();
        self.0 = all.len();
        new
    }
}
