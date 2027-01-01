//! The simulated PC (`World`), its daemon (`Rgbd`) and its window (`Window`). Only programs started
//! here are stopped here.

use serde_json::{Value, json};
use shimmer_api::{Command, Daemon, Event};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type Outcome<T = ()> = Result<T, String>;

/// Calls `check` every 20 ms until it returns something, for at most `seconds`.
pub fn until<T>(what: &str, seconds: f32, mut check: impl FnMut() -> Option<T>) -> Outcome<T> {
    let start = Instant::now();
    loop {
        if let Some(t) = check() {
            return Ok(t);
        }
        if start.elapsed().as_secs_f32() > seconds {
            return Err(format!("{what}: not within {seconds} s"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The PC that `world.json` in `dir` describes.
pub struct World {
    pub dir: PathBuf,
    now: Value,
}

impl World {
    /// An empty PC in the emptied folder `dir`, with the first-run steps done.
    pub fn new(dir: &Path) -> Outcome<Self> {
        let all = |e: std::io::Error| format!("{}: {e}", dir.display());
        if dir.exists() {
            std::fs::remove_dir_all(dir).map_err(all)?;
        }
        std::fs::create_dir_all(dir.join("settings")).map_err(all)?;
        let mut w = Self {
            dir: dir.into(),
            now: json!({"devices": [], "apps": [], "events": [], "board": "B850 SIMULATED"}),
        };
        w.settings(
            "window.toml",
            "welcomed = true\nclose_note_shown = true\nno_update_check = true\n",
        )?;
        w.save()?;
        Ok(w)
    }

    /// The PC in `dir` as an earlier run left it, without its events.
    pub fn open(dir: &Path) -> Outcome<Self> {
        let text = std::fs::read_to_string(dir.join("world.json")).map_err(|e| e.to_string())?;
        let mut now: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        now["events"] = json!([]);
        let w = Self {
            dir: dir.into(),
            now,
        };
        w.save()?;
        Ok(w)
    }

    /// Writes a settings file; programs read it when they start.
    pub fn settings(&mut self, file: &str, text: &str) -> Outcome {
        std::fs::write(self.dir.join("settings").join(file), text).map_err(|e| e.to_string())
    }

    /// Replaces the world file in one step, so a reader never sees half of it.
    fn save(&self) -> Outcome {
        let (new, file) = (self.dir.join("world.new"), self.dir.join("world.json"));
        std::fs::write(&new, self.now.to_string()).map_err(|e| e.to_string())?;
        // the rename fails while a reader has the file open
        until("the world file", 2.0, || std::fs::rename(&new, &file).ok())
    }

    pub fn set(&mut self, key: &str, value: Value) -> Outcome {
        self.now[key] = value;
        self.save()
    }

    /// Plugs in exactly these devices.
    pub fn plug(&mut self, devices: &[&crate::devices::Device]) -> Outcome {
        let all = devices.iter().flat_map(|d| d.collections.clone()).collect();
        self.set("devices", Value::Array(all))
    }

    /// Gives every collection this fault ("" for none).
    pub fn fault(&mut self, fault: &str) -> Outcome {
        for d in self.now["devices"].as_array_mut().into_iter().flatten() {
            d["fault"] = json!(fault);
        }
        self.save()
    }

    /// Adds an event (`docs/simulation.md`).
    pub fn event(&mut self, event: &str) -> Outcome {
        if let Some(all) = self.now["events"].as_array_mut() {
            all.push(json!(event));
        }
        self.save()
    }

    /// The reports sent to product `vid`, `pid`, in order: milliseconds, kind ("out", "feature",
    /// "open") and bytes.
    pub fn sent(&self, vid: u16, pid: u16) -> Vec<(u64, String, Vec<u8>)> {
        let start = format!("{vid:04x}-{pid:04x}-");
        let files = std::fs::read_dir(self.dir.join("sent"))
            .into_iter()
            .flatten();
        let mut all: Vec<_> = files
            .flatten()
            .filter(|f| f.file_name().to_string_lossy().starts_with(&start))
            .filter_map(|f| std::fs::read_to_string(f.path()).ok())
            .flat_map(|t| t.lines().filter_map(line).collect::<Vec<_>>())
            .collect();
        all.sort_by_key(|l| l.0);
        all
    }

    /// The text of a file in the simulation's folder, or empty.
    pub fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }
}

fn line(l: &str) -> Option<(u64, String, Vec<u8>)> {
    let mut words = l.split(' ');
    let (ms, kind) = (words.next()?.parse().ok()?, words.next()?.to_string());
    let hex = words.next()?;
    let bytes = (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok())
        .collect::<Option<_>>()?;
    Some((ms, kind, bytes))
}

/// Starts the program `name` from this program's folder in world `w`.
pub fn start(w: &World, name: &str, headless: bool) -> Outcome<Child> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut c = std::process::Command::new(exe.with_file_name(name));
    c.env("SHIMMER_SIM", &w.dir);
    if headless {
        c.env("SHIMMER_SIM_HEADLESS", "1");
    }
    c.spawn().map_err(|e| format!("{name}: {e}"))
}

/// Whether a simulated daemon serves its pipe.
pub fn serving() -> bool {
    std::fs::read_dir(r"\\.\pipe\")
        .into_iter()
        .flatten()
        .flatten()
        .any(|p| p.file_name() == shimmer_api::COMMAND_PIPE)
}

/// The daemon, killed when dropped.
pub struct Rgbd(Child);

impl Rgbd {
    pub fn start(w: &World) -> Outcome<Self> {
        if serving() {
            return Err("a simulation already runs".into());
        }
        let me = Self(start(w, "rgbd.exe", false)?);
        until("the background program", 10.0, || serving().then_some(()))?;
        Ok(me)
    }

    /// Quits it from its tray menu and waits for it to end.
    pub fn quit(mut self, w: &mut World) -> Outcome {
        w.event("quit")?;
        let status = until("quitting", 10.0, || self.0.try_wait().ok().flatten())?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| format!("the background program ended with {status}"))
    }

    pub fn runs(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}

impl Drop for Rgbd {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A connection to the daemon in place of the window (one at a time) that keeps every event.
pub struct Link {
    daemon: Daemon,
    pub events: Arc<Mutex<Vec<Event>>>,
}

impl Link {
    pub fn open() -> Self {
        let (daemon, events) = (Daemon::idle(), Arc::<Mutex<Vec<Event>>>::default());
        let kept = events.clone();
        daemon.connect(move |e| kept.lock().unwrap().push(e));
        Self { daemon, events }
    }

    pub fn send(&self, c: Command) {
        self.daemon.send(c);
    }

    /// Waits for an event that `pick` takes, newest first, including those already received.
    pub fn wait<T>(&self, what: &str, pick: impl Fn(&Event) -> Option<T>) -> Outcome<T> {
        until(what, 15.0, || {
            self.events.lock().unwrap().iter().rev().find_map(&pick)
        })
    }
}

/// The window, drawn off screen and driven by orders (`apps/shimmer-ui/src/sim.rs`); killed when
/// dropped.
pub struct Window {
    child: Child,
    stream: BufReader<TcpStream>,
}

impl Window {
    pub fn open(w: &World) -> Outcome<Self> {
        let port = w.dir.join("ui.port");
        let _ = std::fs::remove_file(&port);
        let mut child = start(w, "shimmer-ui.exe", true)?;
        let stream = until("the window", 20.0, || {
            let port = std::fs::read_to_string(&port).ok()?.parse::<u16>().ok()?;
            TcpStream::connect(("127.0.0.1", port)).ok()
        });
        match stream {
            Ok(s) => Ok(Self {
                child,
                stream: BufReader::new(s),
            }),
            Err(e) => {
                let _ = child.kill();
                Err(e)
            }
        }
    }

    pub fn order(&mut self, order: &str) -> Outcome<Value> {
        let sent = self
            .stream
            .get_mut()
            .write_all(format!("{order}\n").as_bytes());
        sent.map_err(|e| format!("{order}: {e}"))?;
        let mut reply = String::new();
        self.stream
            .read_line(&mut reply)
            .map_err(|e| format!("{order}: {e}"))?;
        let reply: Value =
            serde_json::from_str(&reply).map_err(|e| format!("{order}: no answer ({e})"))?;
        match reply["error"].as_str() {
            Some(e) => Err(format!("{order}: {e}")),
            None => Ok(reply),
        }
    }

    /// The visible elements, as `tree` lists them.
    pub fn tree(&mut self) -> Outcome<Vec<Value>> {
        Ok(self.order("tree")?.as_array().cloned().unwrap_or_default())
    }

    /// Clicks the middle of the first element labelled `label`.
    pub fn click(&mut self, label: &str) -> Outcome {
        let at = until(&format!("\"{label}\" on show"), 5.0, || {
            let all = self.tree().ok()?;
            let e = all.iter().find(|e| e["label"] == label)?;
            let n = |i: usize| e["at"][i].as_f64().unwrap_or(0.0);
            Some((n(0) + n(2) / 2.0, n(1) + n(3) / 2.0))
        })?;
        self.order(&format!("press {} {}", at.0, at.1))?;
        self.order(&format!("release {} {}", at.0, at.1))?;
        Ok(())
    }

    pub fn shot(&mut self, path: &Path) -> Outcome {
        self.order(&format!("shot {}", path.display())).map(|_| ())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
