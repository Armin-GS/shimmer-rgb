//! Shimmer RGB daemon: owns the devices and takes commands over named pipes (`shimmer-api`), one UI
//! at a time. It keeps running when the UI closes; quit, shutdown, logoff and sleep turn the lights
//! off.
#![windows_subsystem = "windows"]

#[cfg(all(feature = "sim", not(debug_assertions)))]
compile_error!("a simulated build is never a release");

mod devices;

use devices::Job;
use devices::network::Through;
use shimmer_api::{
    API_VERSION, COMMAND_PIPE, CONTROL_PIPE, Command, EVENT_PIPE, Effect, Event, Kind, Layer,
    Lighting, Scene, Schedule, Shown, Shuffle,
};
use shimmer_config::{EffectSettings, Preferences, Scenes};
use shimmer_platform::{
    Tray, TrayAction, TrayItem, Way, disconnect_client, pipe_server, wait_for_client,
};
use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

// Reasons for the lights to be dark; `DARK` is what the workers were last told.
static ASLEEP: AtomicBool = AtomicBool::new(false);
static DISPLAY_OFF: AtomicBool = AtomicBool::new(false);
static OFF_WITH_DISPLAY: AtomicBool = AtomicBool::new(false);
static DARK: AtomicBool = AtomicBool::new(false);
/// `Event::Rates` goes out every second.
static DIAGNOSTICS: AtomicBool = AtomicBool::new(false);
/// Whether this daemon opens devices itself (OpenRGB does not run).
static DIRECT: AtomicBool = AtomicBool::new(true);

/// Shows a Windows notification: title, text, whether it is a problem.
static NOTIFIER: std::sync::OnceLock<Box<dyn Fn(&str, &str, bool) + Send + Sync>> =
    std::sync::OnceLock::new();
static NOTIFY: AtomicBool = AtomicBool::new(false);

/// When the lights go dark by `Command::OffIn`, and the full wait.
static OFF_AT: Mutex<Option<(Instant, Duration)>> = Mutex::new(None);
/// Dark since `OFF_AT` passed.
static TIMED_OFF: AtomicBool = AtomicBool::new(false);

/// The state of `Command::OffIn`, in seconds.
fn off_in() -> Event {
    let secs = |d: Duration| d.as_secs_f32().round() as u32;
    let (left, of) = OFF_AT.lock().unwrap().map_or((0, 0), |(at, of)| {
        (
            secs(at.saturating_duration_since(Instant::now())).max(1),
            secs(of),
        )
    });
    Event::OffIn {
        left,
        of,
        dark: TIMED_OFF.load(Relaxed),
    }
}

/// One turn of the shuffle.
#[derive(Clone, Debug, PartialEq)]
enum Turn {
    Effect(Kind),
    Scene(String),
}

impl Turn {
    fn name(&self) -> &str {
        match self {
            Turn::Effect(k) => k.name(),
            Turn::Scene(name) => name,
        }
    }

    /// What a command by hand shows; `None` when it leaves the effect or scene as it is.
    fn of(command: &Command) -> Option<Option<Self>> {
        match command {
            Command::Effect(e) => Some(e.map(|e| Turn::Effect(e.kind))),
            Command::Scene(s) => Some(s.as_ref().map(|s| Turn::Scene(s.name.clone()))),
            Command::AllOff => Some(None),
            _ => None,
        }
    }

    fn showing<W>(o: &Outbox<W>) -> Option<Self> {
        let scene = o.scene.clone().flatten().map(Turn::Scene);
        scene.or_else(|| Some(Turn::Effect(o.effect.flatten()?.kind)))
    }
}

/// The shuffle: its settings, the turns left in this round, the last turn shown, and whether it was
/// just started.
#[derive(Default)]
struct ShuffleRun {
    set: Shuffle,
    queue: Vec<Turn>,
    shown: Option<Turn>,
    start: bool,
}

static SHUFFLE: std::sync::LazyLock<Mutex<ShuffleRun>> = std::sync::LazyLock::new(Mutex::default);

impl ShuffleRun {
    /// The turn after `now` among the chosen ones that exist; `None` with fewer than two.
    fn next(&mut self, now: Option<&Turn>, scenes: &[Scene]) -> Option<&Turn> {
        let there = |n: &&String| scenes.iter().any(|s| s.name == **n);
        let own = |k: &&Kind| {
            **k != Kind::User || shimmer_api::user_effect_loaded(&shimmer_api::user_effect(0))
        };
        let (named, kinds) = (&self.set.scenes, &self.set.effects);
        let mut all: Vec<_> = named
            .iter()
            .filter(there)
            .cloned()
            .map(Turn::Scene)
            .collect();
        all.extend(kinds.iter().filter(own).copied().map(Turn::Effect));
        if all.len() < 2 {
            return None;
        }
        self.queue.retain(|t| all.contains(t));
        if self.queue.is_empty() {
            if self.set.random {
                use std::hash::{BuildHasher, RandomState};
                let dice = RandomState::new();
                all.sort_by_cached_key(|t| dice.hash_one(t.name()));
                if all.first() == now {
                    all.rotate_left(1);
                }
            } else if let Some(i) = all.iter().position(|t| Some(t) == now) {
                all.rotate_left(i + 1);
            }
            self.queue = all;
        }
        self.queue.first()
    }
}

/// Shows the shuffle's next turn when it is due (called every second) and tells the UI the one
/// after. Turns wait while the lights are dark or the schedule shows, except the first after a
/// start.
fn turn_shuffle(
    outbox: &Mutex<Outbox<&File>>,
    queues: &Mutex<Option<Queues>>,
    schedule: &Sender<ScheduleMsg>,
    prefs: &Path,
) {
    let clock = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = clock.unwrap_or_default().as_secs();
    let command = {
        let mut o = outbox.lock().unwrap();
        let mut run = SHUFFLE.lock().unwrap();
        let ready = o.ready && o.scenes.is_some();
        if !ready && run.set.on {
            return;
        }
        let minute = if cfg!(feature = "sim") { 1 } else { 60 }; // a simulated minute is a second
        let wait = u64::from(run.set.every.max(1)) * minute;
        run.set.turned = run.set.turned.min(now); // the clock went back
        let scheduled =
            matches!(o.schedule_state, Some((p, None, r)) if p.is_some() || r.is_some());
        let showing = Turn::showing(&o);
        let scenes = o.scenes.clone().unwrap_or_default();
        let due = run.start || (!scheduled && !DARK.load(Relaxed) && now >= run.set.turned + wait);
        let turn = if run.set.on && due {
            run.next(showing.as_ref(), &scenes).cloned()
        } else {
            None
        };
        run.start = false;
        let after = turn.clone().or(showing);
        if let Some(turn) = &turn {
            run.queue.remove(0);
            run.shown = Some(turn.clone());
            run.set.turned = now;
            shimmer_platform::note(LOG, &format!("shuffle: {}", turn.name()));
        }
        let next = if run.set.on {
            let next = run.next(after.as_ref(), &scenes);
            next.map_or(String::new(), |t| t.name().into())
        } else {
            String::new()
        };
        let waits = scheduled && turn.is_none();
        let event = Event::Shuffle {
            at: (!next.is_empty() && !waits).then_some(run.set.turned + wait),
            set: run.set.clone(),
            next,
        };
        if o.shuffle.as_ref() != Some(&event) {
            o.send(event);
        }
        turn.map(|t| {
            (
                t.clone(),
                run.set.clone(),
                scenes
                    .into_iter()
                    .find(|s| t == Turn::Scene(s.name.clone())),
            )
        })
    };
    if let Some((turn, set, scene)) = command {
        change_prefs(prefs, outbox, |p| p.shuffle = set);
        let command = match turn {
            Turn::Effect(kind) => Command::Pick(kind),
            Turn::Scene(_) => Command::Scene(scene),
        };
        handle(command, outbox, queues, schedule, prefs);
    }
}

/// Sends Pause or Resume when the reasons to be dark changed; `done` is dropped once carried out.
fn follow_power(queues: &Mutex<Option<Queues>>, done: Option<&Sender<()>>) {
    let dark = ASLEEP.load(Relaxed)
        || TIMED_OFF.load(Relaxed)
        || (DISPLAY_OFF.load(Relaxed) && OFF_WITH_DISPLAY.load(Relaxed));
    if DARK.swap(dark, Relaxed) != dark {
        let why = if ASLEEP.load(Relaxed) {
            "the PC sleeps"
        } else if TIMED_OFF.load(Relaxed) {
            "the off timer ended"
        } else if dark {
            "the display is off"
        } else {
            "awake, display on"
        };
        shimmer_platform::note(
            LOG,
            &format!(
                "{} ({why})",
                if dark {
                    "lights paused"
                } else {
                    "lights resumed"
                }
            ),
        );
        if let Some(q) = &*queues.lock().unwrap() {
            q.send(
                if dark {
                    Command::Pause
                } else {
                    Command::Resume
                },
                done,
            );
        }
    }
}

use shimmer_platform::LOG;

/// Changes the preferences file.
fn change_prefs(path: &Path, outbox: &Mutex<Outbox<&File>>, change: impl FnOnce(&mut Preferences)) {
    let mut p: Preferences = shimmer_config::load_or_default(path, "the preferences", |p| {
        outbox.lock().unwrap().send(Event::Problem(p))
    });
    change(&mut p);
    if let Err(e) = shimmer_config::save(path, &p) {
        outbox.lock().unwrap().send(Event::Problem(format!(
            "Could not save the preferences.\n{e}"
        )));
    }
}

/// The workers' queues; dropping them tells each worker to finish.
struct Queues {
    /// Keeps the effect or scene set by hand.
    lighting: Sender<Job>,
    /// The network workers, in the order of `NETWORKS`.
    networks: Vec<Sender<Job>>,
}

/// What each network worker serves.
const NETWORKS: [Through; 5] = [
    Through::Wled,
    Through::OpenRgb,
    Through::Lamps,
    Through::Usb,
    Through::Smart,
];

impl Queues {
    /// Sends a command to every network worker, and to the lighting worker unless it names an
    /// output. Each worker drops its copy of `done` once the command is carried out.
    fn send(&self, command: Command, done: Option<&Sender<()>>) {
        let to = |queue: &Sender<Job>, command| drop(queue.send((command, done.cloned())));
        let networks = |command: Command| self.networks.iter().for_each(|q| to(q, command.clone()));
        if !devices::for_network(&command) {
            to(&self.lighting, command.clone());
        }
        networks(command);
    }
}

fn main() {
    shimmer_platform::safe_dll_search();
    shimmer_platform::keep_crashes("rgbd");
    shimmer_platform::dpi_aware(); // before the tray makes a window
    if let Err(e) = run() {
        shimmer_platform::record_crash("rgbd", &format!("stopped: {e}"));
    }
}

fn run() -> std::io::Result<()> {
    if shimmer_platform::running(&shimmer_platform::BLOCKING_APPS)?.is_some() {
        return Ok(());
    }
    // beside OpenRGB everything is lit through its SDK server
    let owner = shimmer_platform::running(&[shimmer_platform::OPENRGB])?;
    let direct = owner.is_none();
    DIRECT.store(direct, Relaxed);
    // event pipe first: a client that finds the command pipe also finds this one
    let events: &'static File = Box::leak(Box::new(pipe_server(EVENT_PIPE, Way::Out)?));
    let commands = pipe_server(COMMAND_PIPE, Way::In)?; // fails when another daemon is serving
    let control = pipe_server(CONTROL_PIPE, Way::Both); // optional: only shimmerctl needs it
    let tray = Tray::new("Shimmer RGB", "Open Shimmer RGB", "Quit")?;

    let outbox = Arc::new(Mutex::new(Outbox::new(events)));
    let (lighting, lighting_rx) = mpsc::channel();
    let (networks, network_rxs): (Vec<_>, Vec<_>) =
        NETWORKS.iter().map(|_| mpsc::channel()).unzip();
    let queues = Arc::new(Mutex::new(Some(Queues { lighting, networks })));
    let o1 = outbox.clone();
    let dir = shimmer_platform::config_dir()?;
    if let Err(e) = shimmer_config::copy_for_update(&dir, env!("CARGO_PKG_VERSION")) {
        shimmer_platform::note(LOG, &format!("settings not copied for this version: {e}"));
    }
    devices::starting::read(dir.join("devices-starting.txt"));
    let effects = dir.join("effects");
    let _ = shimmer_platform::as_user(|| std::fs::create_dir_all(&effects));
    let problems = shimmer_platform::as_user(|| Ok(shimmer_api::load_user_effects(&effects)));
    for problem in problems.ok().flatten().unwrap_or_default() {
        outbox.lock().unwrap().send(Event::Problem(problem));
    }
    let running = dir.join("lighting.toml");
    if !running.exists() {
        let _ = shimmer_platform::as_user(|| {
            std::fs::rename(dir.join("board-lighting.toml"), &running)
        });
    }
    let net_state = running.clone();
    let prefs_path = dir.join("preferences.toml");
    let prefs: Preferences = shimmer_config::load_or_default(&prefs_path, "the preferences", |p| {
        outbox.lock().unwrap().send(Event::Problem(p))
    });
    outbox
        .lock()
        .unwrap()
        .send(Event::Brightness(prefs.brightness));
    outbox
        .lock()
        .unwrap()
        .send(Event::OffWithDisplay(prefs.off_with_display));
    outbox
        .lock()
        .unwrap()
        .send(Event::RamLighting(prefs.ram_lighting));
    outbox
        .lock()
        .unwrap()
        .send(Event::EneMemory(prefs.ene_memory));
    outbox
        .lock()
        .unwrap()
        .send(Event::FrameRate(devices::set_frame_rate(prefs.frame_rate)));
    OFF_WITH_DISPLAY.store(prefs.off_with_display, Relaxed);
    devices::smbus::ON.store(prefs.ram_lighting, Relaxed);
    devices::smbus::ENE_ON.store(prefs.ene_memory, Relaxed);
    let _ = NOTIFIER.set(Box::new(tray.notifier()));
    outbox.lock().unwrap().send(Event::Notify(!prefs.quiet));
    shimmer_safety::reduce_flashing(prefs.reduce_flashing);
    let _ = HOTKEYS.set(Box::new(tray.hotkeys()));
    set_hotkeys(&prefs.hotkeys);
    shimmer_inputs::audio::choose(&prefs.audio_output);
    shimmer_inputs::audio::set_sensitivity(prefs.sensitivity);
    shimmer_inputs::screen::choose(&prefs.display);
    shimmer_inputs::remote_picture::read_as_hdr(prefs.remote_hdr);
    outbox
        .lock()
        .unwrap()
        .send(Event::Hotkeys(prefs.hotkeys.clone()));
    let mut workers = vec![thread::spawn(move || {
        devices::lighting::run(lighting_rx, |event| o1.lock().unwrap().send(event), running)
    })];
    for (rx, serves) in network_rxs.into_iter().zip(NETWORKS) {
        let (o, state) = (outbox.clone(), net_state.clone());
        workers.push(thread::spawn(move || {
            devices::network::run(
                rx,
                |event| o.lock().unwrap().send(event),
                &state,
                prefs.brightness,
                serves,
            )
        }));
    }
    let mut workers = Some(workers);
    if let Some(q) = &*queues.lock().unwrap() {
        q.send(Command::Owner(owner.clone()), None);
        // the saved setup; nothing before the first-run steps are done
        let welcomed =
            shimmer_config::load::<shimmer_config::WindowState>(&dir.join("window.toml"))
                .is_ok_and(|w| w.welcomed);
        let setup: shimmer_config::Setup =
            shimmer_config::load_or_default(&dir.join("setup.toml"), "the device setup", |p| {
                outbox.lock().unwrap().send(Event::Problem(p))
            });
        if welcomed {
            for c in shimmer_api::setup_commands(&setup) {
                q.send(c, None);
            }
        }
    }
    outbox.lock().unwrap().send(Event::Owner(owner.clone()));
    let (o, q) = (outbox.clone(), queues.clone());
    thread::spawn(move || watch_apps(&o, &q, owner));
    let o = outbox.clone();
    shimmer_inputs::on_problem(move |p| o.lock().unwrap().send(Event::Problem(p)));
    shimmer_inputs::game_state::set_token(&prefs.game_token);
    let (to_schedule, schedule_rx) = mpsc::channel();
    let (o, q, s) = (outbox.clone(), queues.clone(), to_schedule.clone());
    thread::spawn(move || run_schedule(schedule_rx, &dir, &o, &q));
    let (o, p) = (outbox.clone(), prefs_path.clone());
    thread::spawn(move || keep_rocket_league(&o, &p));
    let (o, p) = (outbox.clone(), prefs_path.clone());
    thread::spawn(move || watch_releases(&o, &p));
    let (o, q) = (outbox.clone(), queues.clone());
    let p = prefs_path.clone();
    let quit = tray.quitter();
    thread::spawn(move || serve(&commands, events, &o, &q, &s, &p, &quit));
    if let Ok(control) = control {
        let (o, q, s, p) = (
            outbox.clone(),
            queues.clone(),
            to_schedule.clone(),
            prefs_path.clone(),
        );
        thread::spawn(move || serve_control(&control, &o, &q, &s, &p));
    }
    let o = outbox.clone();
    thread::spawn(move || watch_memory(&o));
    SHUFFLE.lock().unwrap().set = prefs.shuffle.clone();
    let (o, q, s, p) = (
        outbox.clone(),
        queues.clone(),
        to_schedule.clone(),
        prefs_path.clone(),
    );
    thread::spawn(move || watch_inputs(&o, &q, &s, &p));

    let ui = std::env::current_exe()?.with_file_name("shimmer-ui.exe");
    let o = outbox.clone();
    tray.run(move || tray_menu(&o.lock().unwrap()), move |action| {
        match action {
            TrayAction::Item(id) => {
                let scenes = outbox.lock().unwrap().scenes.clone().unwrap_or_default();
                for command in tray_commands(id, &scenes) {
                    handle(command, &outbox, &queues, &to_schedule, &prefs_path);
                }
                return true;
            }
            TrayAction::Hotkey(id) => {
                let commands = hotkey_commands(id, &outbox.lock().unwrap());
                for command in commands {
                    handle(command, &outbox, &queues, &to_schedule, &prefs_path);
                }
                return true;
            }
            TrayAction::HotkeyTaken(id) => {
                let keys = outbox.lock().unwrap().hotkeys.clone().unwrap_or_default();
                let key = keys.get(id as usize).cloned().unwrap_or_default();
                outbox.lock().unwrap().send(Event::Problem(format!("{key} is already used by another app, so it does nothing in Shimmer RGB. Pick other keys in Settings, Shortcuts.")));
                return true;
            }
            TrayAction::Open | TrayAction::Notice => {
                if action == TrayAction::Notice {
                    let mut o = outbox.lock().unwrap();
                    o.update_clicked = o.update_noticed;
                }
                #[cfg(feature = "sim")]
                shimmer_platform::sim::record("opened.log", "open");
                if cfg!(feature = "sim") {
                } else if outbox.lock().unwrap().connected {
                    shimmer_platform::bring_to_front("shimmer-ui.exe");
                } else {
                    // through Explorer: the window runs without this process's administrator rights
                    let _ = std::process::Command::new("explorer.exe").arg(&ui).spawn(); // shortcut: a failed start shows nothing
                }
                return true;
            }
            TrayAction::Sleep | TrayAction::Wake => {
                let sleep = action == TrayAction::Sleep;
                ASLEEP.store(sleep, Relaxed);
                if !sleep {
                    // waking clears the off timer
                    OFF_AT.lock().unwrap().take();
                    TIMED_OFF.store(false, Relaxed);
                    outbox.lock().unwrap().send(off_in());
                }
                let (done, all_done) = mpsc::channel();
                follow_power(&queues, Some(&done));
                drop(done);
                if sleep {
                    // the PC sleeps when this returns: wait for the dark, at most 3 s
                    let _ = all_done.recv_timeout(Duration::from_secs(3));
                } else {
                    devices::smbus::woke();
                    devices::usb::woke();
                    let _ = to_schedule.send(ScheduleMsg::Check);
                }
                return true;
            }
            TrayAction::Display(on) => {
                DISPLAY_OFF.store(!on, Relaxed);
                follow_power(&queues, None);
                return true;
            }
            TrayAction::Quit | TrayAction::EndSession => {}
        }
        // on shutdown or logoff the process ends when this closure returns
        outbox.lock().unwrap().send(Event::Quit);
        queues.lock().unwrap().take(); // each worker finishes its queue, then turns its lights off
        for w in workers.take().into_iter().flatten() {
            let _ = w.join();
        }
        false
    });
    Ok(())
}

/// Serves one UI at a time: its commands go to `handle`, events go back through the outbox. `quit`
/// does what Quit in the tray does.
fn serve(
    commands: &File,
    events: &File,
    outbox: &Mutex<Outbox<&File>>,
    queues: &Mutex<Option<Queues>>,
    schedule: &Sender<ScheduleMsg>,
    prefs: &Path,
    quit: &dyn Fn(),
) {
    loop {
        if wait_for_client(commands)
            .and_then(|()| wait_for_client(events))
            .is_err()
        {
            return;
        }
        outbox.lock().unwrap().connect();
        report_start_at_login(outbox);
        outbox.lock().unwrap().send(games_set_up());
        outbox
            .lock()
            .unwrap()
            .send(Event::EffectTime(shimmer_api::effect_time()));
        outbox.lock().unwrap().send(input_choices(prefs));
        for command in shimmer_api::read::<Command>(commands) {
            let Ok(command) = command else { break };
            if command == Command::Quit {
                quit();
                continue;
            }
            handle(command, outbox, queues, schedule, prefs);
        }
        outbox.lock().unwrap().connected = false;
        handle(Command::EndTest, outbox, queues, schedule, prefs); // test lights end with the UI
        DIAGNOSTICS.store(false, Relaxed);
        let _ = disconnect_client(commands);
        let _ = disconnect_client(events);
    }
}

/// Serves `shimmerctl`, one client at a time, at most 4 KiB each: one command per line; `status` is
/// answered with one line of JSON.
fn serve_control(
    pipe: &File,
    outbox: &Mutex<Outbox<&File>>,
    queues: &Mutex<Option<Queues>>,
    schedule: &Sender<ScheduleMsg>,
    prefs: &Path,
) {
    use std::io::{BufRead, Read};
    while shimmer_platform::wait_for_client(pipe).is_ok() {
        for line in std::io::BufReader::new(pipe.take(4096)).lines() {
            let Ok(line) = line else { break };
            if line.trim() == "status" {
                use std::io::Write;
                let answer = status(&outbox.lock().unwrap());
                let _ = (&mut &*pipe).write_all(format!("{answer}\n").as_bytes());
                continue;
            }
            let commands = control_commands(&line, &outbox.lock().unwrap());
            for command in commands {
                handle(command, outbox, queues, schedule, prefs);
            }
        }
        let _ = shimmer_platform::disconnect_client(pipe);
    }
}

/// The answer to `shimmerctl status`; `off_in` is in minutes.
fn status<W>(o: &Outbox<W>) -> serde_json::Value {
    let (period, held, rule) = o.schedule_state.unwrap_or_default();
    let period = period.and_then(|i| Some(o.schedule.as_ref()?.period.get(i)?.name.clone()));
    let (off_in, dark) = match off_in() {
        Event::OffIn { left, dark, .. } => (left.div_ceil(60), dark),
        _ => (0, false),
    };
    serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "scene": o.scene.clone().flatten(),
        "effect": o.effect.flatten().map(|e| e.kind.name()),
        "brightness": o.brightness.unwrap_or(100),
        "period": period,
        "rule": rule.map(|i| i + 1),
        "held": held.is_some(),
        "off_in": off_in,
        "dark": dark || DARK.load(Relaxed),
        "trouble": o.trouble.iter().map(|t| t.1.lines().next()).collect::<Vec<_>>(),
    })
}

/// The commands for one `shimmerctl` line; names ignore case, an unknown line gives none.
fn control_commands<W>(line: &str, o: &Outbox<W>) -> Vec<Command> {
    let (word, name) = line
        .trim()
        .split_once(' ')
        .map_or((line.trim(), ""), |(w, n)| (w, n.trim()));
    let one = |c: Option<Command>| c.into_iter().collect();
    match word {
        "scene" if name.is_empty() => vec![Command::Scene(None)],
        "scene" => one(o
            .scenes
            .iter()
            .flatten()
            .find(|s| s.name.eq_ignore_ascii_case(name))
            .map(|s| Command::Scene(Some(s.clone())))),
        "effect" if name.is_empty() => vec![Command::Effect(None)],
        "effect" => one(Kind::ALL
            .iter()
            .find(|k| k.name().eq_ignore_ascii_case(name))
            .map(|&k| Command::Pick(k))),
        "brightness" => one(name
            .parse::<u8>()
            .ok()
            .map(|v| Command::Brightness(v.min(100)))),
        "colour" | "color" => one(shimmer_api::colour_named(name).map(|rgb| {
            let mut e = Kind::Solid.defaults();
            e.colour = rgb;
            Command::Effect(Some(e))
        })),
        "off-in" => one(name
            .parse::<u16>()
            .ok()
            .filter(|m| *m <= 1440)
            .map(Command::OffIn)),
        "toggle" => hotkey_commands(0, o),
        "next" => hotkey_commands(1, o),
        "brighter" => hotkey_commands(2, o),
        "dimmer" => hotkey_commands(3, o),
        "schedule" => hotkey_commands(4, o),
        _ => Vec::new(),
    }
}

/// 32 random hex digits.
fn new_token() -> String {
    use std::hash::{BuildHasher, RandomState};
    let half = || RandomState::new().hash_one(std::time::SystemTime::now());
    format!("{:016x}{:016x}", half(), half())
}

/// Turns `Pick` into the effect with its kept settings (or defaults), and keeps each effect run by
/// hand in `path`.
fn remember<W: Write>(command: Command, path: &Path, outbox: &Mutex<Outbox<W>>) -> Command {
    let mut kept: EffectSettings =
        shimmer_config::load_or_default(path, "the effects' settings", |p| {
            outbox.lock().unwrap().send(Event::Problem(p))
        });
    let effect = match command {
        Command::Pick(kind) => kept
            .effect
            .iter()
            .find(|e| e.kind == kind)
            .copied()
            .unwrap_or_else(|| kind.defaults()),
        Command::Effect(Some(e)) => e,
        other => return other,
    };
    if kept.effect.contains(&effect) {
        return Command::Effect(Some(effect));
    }
    kept.effect.retain(|e| e.kind != effect.kind);
    kept.effect.push(effect);
    if let Err(e) = shimmer_config::save(path, &kept) {
        let problem = format!("Could not keep the effect's settings.\n{e}");
        outbox.lock().unwrap().send(Event::Problem(problem));
    }
    Command::Effect(Some(effect))
}

/// Carries out one command.
fn handle(
    command: Command,
    outbox: &Mutex<Outbox<&File>>,
    queues: &Mutex<Option<Queues>>,
    schedule: &Sender<ScheduleMsg>,
    prefs: &Path,
) {
    // load an effect file added since the folder was last read
    if let Command::Effect(Some(e)) = &command
        && e.kind == Kind::User
        && !shimmer_api::user_effect_loaded(e)
    {
        let problems = shimmer_api::load_user_effects(&prefs.with_file_name("effects"));
        for p in problems.unwrap_or_default() {
            outbox.lock().unwrap().send(Event::Problem(p));
        }
    }
    let command = remember(
        command,
        &prefs.with_file_name("effect-settings.toml"),
        outbox,
    );
    if (devices::by_hand(&command)
        || matches!(command, Command::Brightness(_) | Command::BackToSchedule))
        && TIMED_OFF.swap(false, Relaxed)
    {
        follow_power(queues, None);
        outbox.lock().unwrap().send(off_in());
    }
    // another effect or scene picked by hand, or all off, stops the shuffle
    if let Some(what) = Turn::of(&command) {
        let showing = Turn::showing(&outbox.lock().unwrap());
        let mut run = SHUFFLE.lock().unwrap();
        if run.set.on && (what.is_none() || (what != run.shown && what != showing)) {
            run.set.on = false;
            let set = run.set.clone();
            drop(run);
            change_prefs(prefs, outbox, |p| p.shuffle = set);
        }
    }
    match command {
        Command::ToggleLights => {
            let commands = hotkey_commands(0, &outbox.lock().unwrap());
            for c in commands {
                handle(c, outbox, queues, schedule, prefs);
            }
        }
        Command::SetShuffle(new) => {
            let set = {
                let mut run = SHUFFLE.lock().unwrap();
                run.start = new.on && !run.set.on;
                run.set = Shuffle {
                    turned: run.set.turned,
                    ..new
                };
                run.queue.clear();
                run.set.clone()
            };
            change_prefs(prefs, outbox, |p| p.shuffle = set);
            turn_shuffle(outbox, queues, schedule, prefs);
        }
        Command::OffIn(minutes) => {
            let wait = Duration::from_secs(u64::from(minutes) * 60);
            #[cfg(feature = "sim")]
            let wait = wait / 60; // a simulated minute is a second
            *OFF_AT.lock().unwrap() = (minutes > 0).then(|| (Instant::now() + wait, wait));
            TIMED_OFF.store(false, Relaxed);
            follow_power(queues, None);
            outbox.lock().unwrap().send(off_in());
        }
        Command::SetHotkeys(keys) => {
            set_hotkeys(&keys);
            change_prefs(prefs, outbox, |p| p.hotkeys = keys.clone());
            outbox.lock().unwrap().send(Event::Hotkeys(keys));
        }
        // Flight Simulator needs no config file
        Command::SetUpGame(shimmer_api::Kind::FlightSim) => {
            let event = match shimmer_inputs::flight::ready() {
                Ok(_) => Event::Status("Flight Simulator found: start a flight".into()),
                Err(e) => Event::Problem(format!("Flight Simulator cannot be read yet.\n{e}")),
            };
            outbox.lock().unwrap().send(event);
            outbox.lock().unwrap().send(games_set_up());
        }
        Command::SetUpGame(game) => {
            let mut token = shimmer_config::load::<Preferences>(prefs)
                .unwrap_or_default()
                .game_token;
            if token.is_empty() {
                token = new_token();
                change_prefs(prefs, outbox, |p| p.game_token = token.clone());
            }
            shimmer_inputs::game_state::set_token(&token);
            let done = shimmer_inputs::game_state::install(
                shimmer_platform::steam_folder().as_deref(),
                &token,
                game,
            );
            if done.is_ok() && game == shimmer_api::Kind::RocketLeague {
                change_prefs(prefs, outbox, |p| p.rocket_league = true);
            }
            let event = match done {
                Ok(_) if game == shimmer_api::Kind::Dota2 => Event::Status("Dota 2 set up: add -gamestateintegration to its launch options in Steam, then start or restart the game".into()),
                Ok(_) => Event::Status(format!("{} set up: start the game, or restart it if it runs", game.name())),
                Err(e) => Event::Problem(format!("Could not set up {}.\n{e}", game.name())),
            };
            outbox.lock().unwrap().send(event);
            outbox.lock().unwrap().send(games_set_up());
        }
        Command::RemoveGame(game) => {
            let done = shimmer_inputs::game_state::remove(
                shimmer_platform::steam_folder().as_deref(),
                game,
            );
            if done.is_ok() && game == shimmer_api::Kind::RocketLeague {
                change_prefs(prefs, outbox, |p| p.rocket_league = false);
            }
            let event = match done {
                Ok(()) => Event::Status(format!(
                    "{} no longer sends its state to Shimmer RGB",
                    game.name()
                )),
                Err(e) => Event::Problem(format!(
                    "Could not remove the set-up of {}.\n{e}",
                    game.name()
                )),
            };
            outbox.lock().unwrap().send(event);
            outbox.lock().unwrap().send(games_set_up());
        }
        Command::Detect if !DIRECT.load(Relaxed) => {
            outbox.lock().unwrap().send(Event::Detected(Vec::new()))
        } // OpenRGB lists them
        Command::Detect => {
            let event = match shimmer_transport::hid_list() {
                Ok(list) => Event::Detected(devices::detect::found(&list)),
                Err(e) => Event::Problem(format!("Could not list the USB devices.\n{e}")),
            };
            outbox.lock().unwrap().send(event);
        }
        Command::SetSchedule(s) => drop(schedule.send(ScheduleMsg::Set(s))),
        Command::SetScenes(s) => {
            // the workers first: they drop a deleted scene before the schedule looks again
            if let Some(q) = &*queues.lock().unwrap() {
                q.send(Command::SetScenes(s.clone()), None);
            }
            drop(schedule.send(ScheduleMsg::Scenes(s)));
        }
        Command::BackToSchedule => drop(schedule.send(ScheduleMsg::Back)),
        Command::PreviewPeriod(i) => drop(schedule.send(ScheduleMsg::Preview(i))),
        Command::EndPreview => drop(schedule.send(ScheduleMsg::EndPreview)),
        Command::Brightness(v) => {
            let v = v.min(100);
            if let Some(q) = &*queues.lock().unwrap() {
                q.send(Command::Brightness(v), None);
            }
            // shortcut: saved on every slider step
            change_prefs(prefs, outbox, |p| p.brightness = v);
            outbox.lock().unwrap().send(Event::Brightness(v));
        }
        Command::RamLighting(on) => {
            devices::smbus::ON.store(on, Relaxed);
            if !on {
                devices::starting::release(devices::starting::RAM);
            }
            change_prefs(prefs, outbox, |p| p.ram_lighting = on);
            outbox.lock().unwrap().send(Event::RamLighting(on));
        }
        Command::EneMemory(on) => {
            devices::smbus::ENE_ON.store(on, Relaxed);
            change_prefs(prefs, outbox, |p| p.ene_memory = on);
            outbox.lock().unwrap().send(Event::EneMemory(on));
        }
        Command::OffWithDisplay(on) => {
            OFF_WITH_DISPLAY.store(on, Relaxed);
            change_prefs(prefs, outbox, |p| p.off_with_display = on);
            outbox.lock().unwrap().send(Event::OffWithDisplay(on));
            follow_power(queues, None);
        }
        Command::ReduceFlashing(on) => {
            shimmer_safety::reduce_flashing(on);
            change_prefs(prefs, outbox, |p| p.reduce_flashing = on);
            outbox.lock().unwrap().send(Event::ReduceFlashing(on));
        }
        Command::Notify(on) => {
            change_prefs(prefs, outbox, |p| p.quiet = !on);
            outbox.lock().unwrap().send(Event::Notify(on));
        }
        Command::Diagnostics(on) => DIAGNOSTICS.store(on, Relaxed),
        Command::FrameRate(fps) => {
            let fps = devices::set_frame_rate(fps);
            change_prefs(prefs, outbox, |p| p.frame_rate = fps);
            outbox.lock().unwrap().send(Event::FrameRate(fps));
        }
        Command::AudioOutput(id) => {
            shimmer_inputs::audio::choose(&id);
            change_prefs(prefs, outbox, |p| p.audio_output = id);
            outbox.lock().unwrap().send(input_choices(prefs));
        }
        Command::Demo { game, event } => shimmer_api::demo(game, event),
        Command::Sensitivity(v) => {
            let v = v.clamp(50, 200);
            shimmer_inputs::audio::set_sensitivity(v);
            change_prefs(prefs, outbox, |p| p.sensitivity = v);
            outbox.lock().unwrap().send(input_choices(prefs));
        }
        Command::Display(name) => {
            shimmer_inputs::screen::choose(&name);
            change_prefs(prefs, outbox, |p| p.display = name);
            outbox.lock().unwrap().send(input_choices(prefs));
        }
        Command::RemoteHdr(v) => {
            shimmer_inputs::remote_picture::read_as_hdr(v);
            change_prefs(prefs, outbox, |p| p.remote_hdr = v);
            outbox.lock().unwrap().send(input_choices(prefs));
        }
        Command::Scheduled(_) | Command::Owner(_) => {} // sent only by the daemon
        command => {
            let by_hand = devices::by_hand(&command);
            if let Some(q) = &*queues.lock().unwrap() {
                q.send(command, None);
            }
            if by_hand {
                let _ = schedule.send(ScheduleMsg::Hold);
            }
        }
    }
}

// ── Tray quick menu ──────────────────────────────────────────────────
// Item ids: a scene by its index, then these.
const STOP_SCENE: u32 = 1000;
const BRIGHTNESS: u32 = 2000; // plus the percentage
const LIGHTS_OFF: u32 = 3000;
const BACK: u32 = 3001;
const EFFECT: u32 = 4000; // plus the index in `Kind::ALL`
const STOP_EFFECT: u32 = 3002;
const OFF_IN: u32 = 5000; // plus the minutes; 0 ends it

/// Sets the tray's hotkeys from their text; an empty or invalid one is off.
static HOTKEYS: std::sync::OnceLock<Box<dyn Fn(Vec<Option<(u32, u32)>>) + Send + Sync>> =
    std::sync::OnceLock::new();
/// The brightness before the lights were toggled off.
static LIT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(100);

fn set_hotkeys(keys: &[String]) {
    if let Some(set) = HOTKEYS.get() {
        set(keys.iter().map(|k| shimmer_platform::hotkey(k)).collect());
    }
}

/// The commands for hotkey `id` (`shimmer_api::HOTKEY_ACTIONS`).
fn hotkey_commands<W>(id: u32, o: &Outbox<W>) -> Vec<Command> {
    let now = o.brightness.unwrap_or(100);
    match id {
        0 if TIMED_OFF.load(Relaxed) => vec![Command::OffIn(0)],
        0 if now > 0 => {
            LIT.store(now, Relaxed);
            vec![Command::Brightness(0)]
        }
        0 => vec![Command::Brightness(LIT.load(Relaxed).max(10))],
        1 => {
            let scenes = o.scenes.clone().unwrap_or_default();
            let running = o.scene.clone().flatten();
            let at = running
                .and_then(|n| scenes.iter().position(|s| s.name == n))
                .map_or(0, |i| i + 1);
            scenes
                .get(at % scenes.len().max(1))
                .map(|s| vec![Command::Scene(Some(s.clone()))])
                .unwrap_or_default()
        }
        2 => vec![Command::Brightness(now.saturating_add(10).min(100))],
        3 => vec![Command::Brightness(now.saturating_sub(10))],
        4 => vec![Command::BackToSchedule],
        _ => Vec::new(),
    }
}

/// The quick menu for the current state.
fn tray_menu<W>(o: &Outbox<W>) -> Vec<TrayItem> {
    let action = |label: &str, id, checked| TrayItem::Action {
        label: label.into(),
        id,
        checked,
    };
    let running = o.scene.clone().flatten();
    let mut scenes: Vec<_> = o
        .scenes
        .iter()
        .flatten()
        .enumerate()
        .map(|(i, s)| action(&s.name, i as u32, running.as_ref() == Some(&s.name)))
        .collect();
    if running.is_some() {
        scenes.extend([
            TrayItem::Separator,
            action("Stop the scene", STOP_SCENE, false),
        ]);
    }
    let shown = o.effect.flatten().map(|e| e.kind);
    let mut effects = Vec::new();
    for group in 0..4 {
        if group > 0 {
            effects.push(TrayItem::Separator);
        }
        effects.extend(
            Kind::ALL
                .iter()
                .enumerate()
                .filter(|(_, k)| k.group() == group)
                .map(|(i, k)| action(k.name(), EFFECT + i as u32, shown == Some(*k))),
        );
    }
    if shown.is_some() {
        effects.extend([
            TrayItem::Separator,
            action("Stop the effect", STOP_EFFECT, false),
        ]);
    }
    let now = o.brightness.unwrap_or(100);
    let mut items = vec![
        TrayItem::Menu(
            "Scenes".into(),
            if scenes.is_empty() {
                vec![action("No scenes yet", u32::MAX, false)]
            } else {
                scenes
            },
        ),
        TrayItem::Menu("Effects".into(), effects),
        TrayItem::Menu(
            "Brightness".into(),
            [100, 75, 50, 25]
                .map(|v| action(&format!("{v}%"), BRIGHTNESS + v, now == v as u8))
                .into(),
        ),
        action("Lights off", LIGHTS_OFF, false),
    ];
    let mut waits: Vec<_> = [
        (15, "15 minutes"),
        (30, "30 minutes"),
        (60, "1 hour"),
        (120, "2 hours"),
    ]
    .map(|(m, name)| action(name, OFF_IN + m, false))
    .into();
    match off_in() {
        Event::OffIn { dark: true, .. } => items.push(action("Lights back on", OFF_IN, false)),
        Event::OffIn { left, .. } => {
            if left > 0 {
                let name = format!("Stay on ({} min left)", left.div_ceil(60));
                waits.extend([TrayItem::Separator, action(&name, OFF_IN, false)]);
            }
            items.push(TrayItem::Menu("Lights off in".into(), waits));
        }
        _ => {}
    }
    if o.schedule_state.is_some_and(|(_, held, _)| held.is_some()) {
        items.push(action("Back to schedule", BACK, false));
    }
    items
}

/// The commands for a quick-menu item.
fn tray_commands(id: u32, scenes: &[Scene]) -> Vec<Command> {
    match id {
        STOP_SCENE => vec![Command::Scene(None)],
        LIGHTS_OFF => vec![Command::AllOff],
        BACK => vec![Command::BackToSchedule],
        STOP_EFFECT => vec![Command::Effect(None)],
        v if (EFFECT..EFFECT + Kind::ALL.len() as u32).contains(&v) => {
            vec![Command::Pick(Kind::ALL[(v - EFFECT) as usize])]
        }
        v if (OFF_IN..=OFF_IN + 120).contains(&v) => vec![Command::OffIn((v - OFF_IN) as u16)],
        v if (BRIGHTNESS..=BRIGHTNESS + 100).contains(&v) => {
            vec![Command::Brightness((v - BRIGHTNESS) as u8)]
        }
        i => scenes
            .get(i as usize)
            .map(|s| vec![Command::Scene(Some(s.clone()))])
            .unwrap_or_default(),
    }
}

enum ScheduleMsg {
    Set(Schedule),
    Scenes(Vec<Scene>),
    /// A change by hand.
    Hold,
    Back,
    /// The period's index.
    Preview(usize),
    EndPreview,
    /// Look at the clock now.
    Check,
}

/// The schedule's state.
#[derive(Default)]
struct ScheduleRun {
    /// The period that is on.
    period: Option<usize>,
    /// The rule that holds, and since when.
    rule: Option<(usize, Instant)>,
    /// The minute a change by hand took over.
    held_at: Option<u16>,
    /// The lighting and brightness last sent.
    sent: Option<(Lighting, u8)>,
    /// The period previewed, and until when.
    preview: Option<(usize, Instant)>,
}

impl ScheduleRun {
    /// Finds the first rule whose condition `a` meets. A change of rule ends a hold, unless holds
    /// last until going back.
    fn follow_rules(&mut self, s: &Schedule, a: &shimmer_platform::Activity, now: Instant) {
        let on = s
            .rule
            .iter()
            .position(|r| !s.rules_paused && r.on && r.when.holds(a));
        if on != self.rule.map(|(i, _)| i) {
            self.rule = on.map(|i| (i, now));
            if !s.hold_until_back {
                self.held_at = None;
            }
        }
    }

    /// Carries the rule and period over to an edited schedule, whose indexes may differ; the rule
    /// keeps its start and a hold stays.
    fn edited(&mut self, old: &Schedule, new: &Schedule, day: u8, minute: u16) {
        self.rule = self.rule.and_then(|(i, at)| {
            old.rule
                .get(i)
                .and_then(|r| {
                    new.rule
                        .iter()
                        .position(|n| !new.rules_paused && n.on && n.when == r.when)
                })
                .map(|j| (j, at))
        });
        self.period = if new.on {
            new.active(day, minute)
        } else {
            None
        };
    }

    /// Works out the period and its faded brightness from the clock; returns the lighting when it
    /// must change. Priority: preview, hold by hand, rule, period.
    fn step(
        &mut self,
        s: &Schedule,
        day: u8,
        minute: u16,
        second: u8,
        now: Instant,
    ) -> Option<Option<(Lighting, u8)>> {
        let on = if s.on { s.active(day, minute) } else { None };
        if on != self.period {
            self.period = on;
            if !s.hold_until_back {
                self.held_at = None;
            }
        }
        if !s.on && self.rule.is_none() {
            self.held_at = None;
        }
        self.preview = self
            .preview
            .filter(|&(i, until)| now < until && i < s.period.len());
        let want = if let Some((i, _)) = self.preview {
            Some((s.period[i].lighting.clone(), s.period[i].brightness))
        } else if self.held_at.is_some() {
            None
        } else if let Some((i, at)) = self.rule.filter(|&(i, _)| i < s.rule.len()) {
            Some((
                s.rule[i].lighting.clone(),
                s.rule[i].brightness_after(now.duration_since(at).as_secs() as u32),
            ))
        } else {
            self.period.map(|i| {
                let p = &s.period[i];
                let seconds = u32::from(p.since(day, minute).unwrap_or(0)) * 60 + u32::from(second);
                (
                    p.lighting.clone(),
                    if p.lighting == Lighting::Off {
                        p.brightness
                    } else {
                        p.brightness_after(seconds)
                    },
                )
            })
        };
        (want != self.sent).then(|| {
            self.sent.clone_from(&want);
            want
        })
    }

    /// The time until the next look: 1 s during a fade or with rules on, until a preview ends, else
    /// 20 s.
    fn wait(&self, s: &Schedule, now: Instant) -> Duration {
        let target = self
            .rule
            .and_then(|(i, _)| s.rule.get(i))
            .map(|r| r.brightness)
            .or_else(|| {
                self.period
                    .and_then(|i| s.period.get(i))
                    .map(|p| p.brightness)
            });
        let fading = self.preview.is_none()
            && self.held_at.is_none()
            && target
                .zip(self.sent.as_ref())
                .is_some_and(|(b, (_, v))| *v < b);
        let wait = Duration::from_secs(if fading || s.rules_on() { 1 } else { 20 });
        self.preview.map_or(wait, |(_, until)| {
            wait.min(until.saturating_duration_since(now))
        })
    }

    /// A change by hand: ends a preview and holds the period or rule. The workers have already
    /// dropped the schedule's lighting.
    fn hold(&mut self, minute: u16) {
        self.preview = None;
        if self.sent.take().is_some() && (self.period.is_some() || self.rule.is_some()) {
            self.held_at = Some(minute);
        }
    }
}

/// The lighting resolved for the workers; a missing scene gives the user's own lighting.
fn shown(lighting: &Lighting, scenes: &Scenes) -> Shown {
    match lighting {
        Lighting::Off => Shown::Off,
        Lighting::Own => Shown::Own,
        Lighting::Effect(e) => Shown::Layers(vec![Layer::whole(*e)], String::new()),
        Lighting::Scene(name) => scenes
            .scene
            .iter()
            .find(|s| &s.name == name)
            .map_or(Shown::Own, |s| {
                Shown::Layers(s.layer.clone(), s.layout.clone())
            }),
    }
}

/// Runs the week schedule (`schedule.toml` in `dir`) with the scenes of `scenes.toml`.
fn run_schedule(
    rx: Receiver<ScheduleMsg>,
    dir: &Path,
    outbox: &Mutex<Outbox<&File>>,
    queues: &Mutex<Option<Queues>>,
) {
    let send = |event| outbox.lock().unwrap().send(event);
    let (path, scenes_path) = (dir.join("schedule.toml"), dir.join("scenes.toml"));
    let problem = |p| send(Event::Problem(p));
    let mut s: Schedule = shimmer_config::load_or_default(&path, "the schedule", problem);
    let mut scenes: Scenes = shimmer_config::load_or_default(&scenes_path, "the scenes", problem);
    send(Event::Scenes(scenes.scene.clone()));
    send(Event::Schedule(s.clone()));
    let (mut run, mut state) = (ScheduleRun::default(), None);
    loop {
        let ((day, minute, second), now) = (shimmer_platform::local_time(), Instant::now());
        shimmer_api::set_time_of_day(u32::from(minute) * 60 + u32::from(second));
        if s.follow_sun() {
            send(Event::Schedule(s.clone()));
        }
        let activity = if s.rules_on() {
            use shimmer_api::When;
            let asks = |of: fn(&When) -> bool| s.rule.iter().any(|r| r.on && of(&r.when));
            shimmer_platform::activity(
                asks(|w| matches!(w, When::Running(_))),
                asks(|w| matches!(w, When::Display(_))),
            )
        } else {
            shimmer_platform::Activity::default()
        };
        run.follow_rules(&s, &activity, now);
        if let Some(lighting) = run.step(&s, day, minute, second, now) {
            if let Some(q) = &*queues.lock().unwrap() {
                q.send(
                    Command::Scheduled(lighting.map(|(l, v)| (shown(&l, &scenes), v))),
                    None,
                );
            }
        }
        let rule = run.rule.map(|(i, _)| i);
        if state != Some((run.period, rule, run.held_at)) {
            state = Some((run.period, rule, run.held_at));
            let what = match run.period.and_then(|i| s.period.get(i)) {
                _ if let Some((i, r)) = rule.and_then(|i| Some((i, s.rule.get(i)?))) => {
                    let how = if run.held_at.is_some() {
                        "is held by a change by hand"
                    } else {
                        "shows"
                    };
                    format!(
                        "schedule: rule {} ({:?}) {how} {:?} at {}%",
                        i + 1,
                        r.when,
                        r.lighting,
                        r.brightness
                    )
                }
                Some(p) if run.held_at.is_none() => format!(
                    "schedule: period \"{}\" shows {:?} at {}%",
                    p.name, p.lighting, p.brightness
                ),
                Some(p) => format!("schedule: period \"{}\" held by a change by hand", p.name),
                None => "schedule: no period, own lighting".into(),
            };
            shimmer_platform::note(LOG, &what);
            send(Event::ScheduleState {
                period: run.period,
                held_at: run.held_at,
                rule,
            });
        }
        // messages sent together apply as one change
        let mut next = rx.recv_timeout(run.wait(&s, now));
        while let Ok(msg) = next {
            match msg {
                ScheduleMsg::Set(mut new) => {
                    new.follow_sun();
                    let (day, minute, _) = shimmer_platform::local_time();
                    run.edited(&s, &new, day, minute);
                    s = new;
                    if let Err(e) = shimmer_config::save(&path, &s) {
                        send(Event::Problem(format!("Could not save the schedule.\n{e}")));
                    }
                    send(Event::Schedule(s.clone()));
                }
                ScheduleMsg::Scenes(new) => {
                    scenes.scene = new;
                    if run.held_at.is_none() {
                        run.sent = None; // the period's scene may have changed
                    }
                    if let Err(e) = shimmer_config::save(&scenes_path, &scenes) {
                        send(Event::Problem(format!("Could not save the scenes.\n{e}")));
                    }
                    send(Event::Scenes(scenes.scene.clone()));
                }
                ScheduleMsg::Hold => run.hold(shimmer_platform::local_time().1),
                ScheduleMsg::Back => run.held_at = None,
                ScheduleMsg::EndPreview => run.preview = None,
                ScheduleMsg::Preview(i) => {
                    shimmer_platform::note(LOG, &format!("schedule: preview of period {}", i + 1));
                    run.preview = Some((i, Instant::now() + shimmer_api::PREVIEW));
                }
                ScheduleMsg::Check => {}
            }
            next = rx.recv_timeout(Duration::from_millis(30));
        }
        if matches!(next, Err(RecvTimeoutError::Disconnected)) {
            return;
        }
    }
}

/// Watches for other lighting apps and tells the workers and the UI who owns the devices: beside a
/// blocking app they are released, beside OpenRGB they are lit through it.
fn watch_apps(
    outbox: &Mutex<Outbox<&File>>,
    queues: &Mutex<Option<Queues>>,
    mut owner: Option<String>,
) {
    const WATCH: Duration = Duration::from_secs(5);
    loop {
        thread::sleep(WATCH);
        let now = shimmer_platform::running(&shimmer_platform::BLOCKING_APPS)
            .and_then(|app| Ok(app.or(shimmer_platform::running(&[shimmer_platform::OPENRGB])?)));
        let Ok(now) = now.map_err(|e| {
            outbox.lock().unwrap().send(Event::Problem(format!(
                "Could not look for other lighting apps.\n{e}"
            )))
        }) else {
            continue;
        };
        if now == owner {
            continue;
        }
        let was = std::mem::replace(&mut owner, now);
        DIRECT.store(owner.is_none(), Relaxed);
        match &*queues.lock().unwrap() {
            Some(q) => q.send(Command::Owner(owner.clone()), None),
            None => return, // quitting
        }
        let mut o = outbox.lock().unwrap();
        o.send(Event::Owner(owner.clone()));
        if let Some(app) = owner.as_deref().filter(|&a| a != "openrgb") {
            o.send(Event::Problem(format!("{} is running, so Shimmer RGB has let go of your lights; it takes them back when {0} quits.", shimmer_platform::app_name(app))));
        } else if was.is_some_and(|a| a != "openrgb") {
            // clears the problem shown
            o.send(Event::Problem(String::new()));
        }
    }
}

/// Looks for a newer version after the start and once a day, unless a window is open or the check
/// or notifications are off. Each version is told once.
fn watch_releases(outbox: &Mutex<Outbox<&File>>, prefs: &Path) {
    const SECOND: Duration = Duration::from_secs(1);
    let (first, again) = match cfg!(feature = "sim") {
        true => (SECOND, SECOND),
        false => (180 * SECOND, 24 * 3600 * SECOND),
    };
    let window = prefs.with_file_name("window.toml");
    thread::sleep(first);
    loop {
        let chosen = shimmer_config::load::<shimmer_config::WindowState>(&window);
        if let Ok(chosen) = chosen
            && !chosen.no_update_check
            && NOTIFY.load(Relaxed)
            && !outbox.lock().unwrap().connected
        {
            // a failed look is ignored
            let found = shimmer_platform::releases::check(env!("CARGO_PKG_VERSION"), chosen.betas);
            let told = shimmer_config::load::<Preferences>(prefs).unwrap_or_default();
            if let Ok(Some(r)) = found {
                outbox.lock().unwrap().update_out = true;
                if told.update_told != r.version
                    && let Some(notify) = NOTIFIER.get()
                {
                    let text = format!("Version {} is out. Click to see it.", r.version);
                    notify("Shimmer RGB update", &text, false);
                    outbox.lock().unwrap().update_noticed = true;
                    change_prefs(prefs, outbox, |p| p.update_told = r.version);
                }
            }
        }
        thread::sleep(again);
    }
}

/// Keeps Rocket League's Stats API on while it is set up: a game update resets its ini.
fn keep_rocket_league(outbox: &Mutex<Outbox<&File>>, prefs: &Path) {
    use shimmer_api::Kind::RocketLeague;
    let set_up = |p: &Path| shimmer_config::load::<Preferences>(p).is_ok_and(|p| p.rocket_league);
    let steam = shimmer_platform::steam_folder();
    // installed without the preference set
    if !set_up(prefs) && shimmer_inputs::game_state::installed(steam.as_deref(), RocketLeague) {
        change_prefs(prefs, outbox, |p| p.rocket_league = true);
    }
    // one try each time it is found off
    let mut tried = false;
    loop {
        thread::sleep(Duration::from_secs(5));
        if !set_up(prefs) || shimmer_inputs::game_state::installed(steam.as_deref(), RocketLeague) {
            tried = false;
            continue;
        }
        if std::mem::replace(&mut tried, true) {
            continue;
        }
        let token = shimmer_config::load::<Preferences>(prefs)
            .unwrap_or_default()
            .game_token;
        let mut o = outbox.lock().unwrap();
        match shimmer_inputs::game_state::install(steam.as_deref(), &token, RocketLeague) {
            Ok(_) => o.send(Event::Status(
                "Rocket League's update turned its game data off; Shimmer RGB turned it on again"
                    .into(),
            )),
            Err(e) => o.send(Event::Problem(format!(
                "Could not turn Rocket League's game data on again.\n{e}"
            ))),
        }
        o.send(games_set_up());
    }
}

/// The 100 ms loop. Every tick: input values while effects follow them. Every second: the off
/// timer, the shuffle, the games received and the frame counts. Every 2 s: the user's effects
/// folder and its problems.
fn watch_inputs(
    outbox: &Mutex<Outbox<&File>>,
    queues: &Mutex<Option<Queues>>,
    schedule: &Sender<ScheduleMsg>,
    prefs: &Path,
) {
    let effects = &prefs.with_file_name("effects");
    let (mut told, mut was_running) = (Vec::new(), 0);
    for tick in 0u64.. {
        if tick % 10 == 0 {
            let due = OFF_AT.lock().unwrap().map(|(at, _)| at <= Instant::now());
            if due == Some(true) {
                OFF_AT.lock().unwrap().take();
                TIMED_OFF.store(true, Relaxed);
                follow_power(queues, None);
            }
            if due == Some(true) || (due.is_some() && tick % 300 == 0) {
                outbox.lock().unwrap().send(off_in());
            }
            turn_shuffle(outbox, queues, schedule, prefs);
            let now = shimmer_inputs::receiving();
            if now != told {
                outbox.lock().unwrap().send(Event::Receiving(now.clone()));
                told = now;
            }
            let rates = devices::take_meters(); // taken even when not shown: each count covers 1 s
            if DIAGNOSTICS.load(Relaxed) {
                let mut o = outbox.lock().unwrap();
                if o.connected {
                    o.send(Event::Rates(rates));
                }
            }
        }
        if tick % 20 == 5 {
            let problems = shimmer_api::load_user_effects(effects).unwrap_or_default();
            for p in problems
                .into_iter()
                .chain(shimmer_api::user_effect_problems())
            {
                outbox.lock().unwrap().send(Event::Problem(p));
            }
        }
        let running = shimmer_inputs::asked_since();
        let was = std::mem::replace(&mut was_running, running);
        if running != 0 || was != 0 {
            let mut o = outbox.lock().unwrap();
            if o.connected {
                o.send(Event::Inputs {
                    inputs: shimmer_api::inputs(),
                    running,
                });
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// The games set up: config file written, or Flight Simulator readable.
fn games_set_up() -> Event {
    let games = [
        shimmer_api::Kind::CounterStrike,
        shimmer_api::Kind::Dota2,
        shimmer_api::Kind::RocketLeague,
    ];
    let steam = shimmer_platform::steam_folder();
    Event::GamesSetUp(
        games
            .into_iter()
            .filter(|&g| shimmer_inputs::game_state::installed(steam.as_deref(), g))
            .chain(
                shimmer_inputs::flight::ready()
                    .is_ok()
                    .then_some(shimmer_api::Kind::FlightSim),
            )
            .collect(),
    )
}

/// The audio outputs and displays, with the saved choices.
fn input_choices(prefs: &Path) -> Event {
    let p = shimmer_config::load::<Preferences>(prefs).unwrap_or_default();
    let (outputs, displays) = (
        shimmer_inputs::audio::outputs(),
        shimmer_inputs::screen::displays(),
    );
    Event::InputChoices {
        outputs,
        displays,
        output: p.audio_output,
        display: p.display,
        sensitivity: p.sensitivity,
        remote_address: shimmer_inputs::remote_picture::address(),
        remote_hdr: p.remote_hdr,
    }
}

/// Memory watchdog: sends memory, CPU use and frame rate every 10 s, with one sample a minute over
/// the last hour and its slope in MB/h.
fn watch_memory(outbox: &Mutex<Outbox<&File>>) {
    const HOUR: usize = 60;
    let (start, mut samples) = (Instant::now(), VecDeque::with_capacity(HOUR + 1));
    let cores = thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let mut last_cpu = (Instant::now(), shimmer_diag::cpu_time().unwrap_or_default());
    for tick in 0u64.. {
        // share of all cores since the last sample
        let now = (Instant::now(), shimmer_diag::cpu_time().unwrap_or_default());
        let wall = now.0.duration_since(last_cpu.0).as_secs_f64();
        let cpu = if wall < 1.0 {
            0.0
        } else {
            (now.1.saturating_sub(last_cpu.1)).as_secs_f64() / wall / cores * 100.0
        };
        let frames = devices::take_frames();
        let fps = if wall < 1.0 {
            0.0
        } else {
            f64::from(frames) / wall
        };
        last_cpu = now;
        if let Some(bytes) = shimmer_diag::private_bytes() {
            let mb = bytes as f64 / (1024.0 * 1024.0); // MiB
            if tick % 6 == 0 {
                samples.push_back((start.elapsed().as_secs_f64() / 3600.0, mb));
                if samples.len() > HOUR {
                    samples.pop_front();
                }
            }
            let growth = (samples.len() == HOUR)
                .then(|| shimmer_diag::slope_per_hour(samples.make_contiguous()))
                .flatten()
                .map(|s| s as f32);
            let history = samples.iter().map(|&(_, mb)| mb as f32).collect();
            let handles = shimmer_diag::handles().unwrap_or(0);
            outbox.lock().unwrap().send(Event::Memory {
                mb: mb as f32,
                history,
                growth,
                cpu: cpu as f32,
                fps: fps as f32,
                handles,
            });
        }
        thread::sleep(Duration::from_secs(10));
    }
}

/// Tells the UI whether the logon task exists.
fn report_start_at_login(outbox: &Mutex<Outbox<&File>>) {
    use shimmer_api::{FORMER_LOGON_TASK, LOGON_TASK};
    // renames the task; an elevated process is not asked by Windows
    if shimmer_platform::is_elevated()
        && shimmer_platform::starts_at_login(FORMER_LOGON_TASK).unwrap_or(false)
        && let Ok(exe) = std::env::current_exe()
        && shimmer_platform::set_start_at_login(LOGON_TASK, &exe, true).is_ok()
    {
        let _ = shimmer_platform::set_start_at_login(FORMER_LOGON_TASK, &exe, false);
    }
    let on = shimmer_platform::starts_at_login(LOGON_TASK);
    // the task starts the copy that ran last
    static FOLLOWED: std::sync::Once = std::sync::Once::new();
    if matches!(on, Ok(true)) && shimmer_platform::is_elevated() {
        FOLLOWED.call_once(|| {
            drop(std::env::current_exe().and_then(|exe| {
                shimmer_platform::set_start_at_login(shimmer_api::LOGON_TASK, &exe, true)
            }))
        });
    }
    let event = match on {
        Ok(on) => Event::StartAtLogin(on),
        Err(e) => Event::Problem(format!("Could not check Start at login.\n{e}")),
    };
    outbox.lock().unwrap().send(event);
}

/// Events for the UI, sent while one is connected. Keeps the current state for the next UI that
/// connects.
struct Outbox<W> {
    pipe: W,
    connected: bool,
    /// The lighting worker is ready.
    ready: bool,
    identifying: Vec<[u16; 3]>,
    effect: Option<Option<Effect>>,
    scene: Option<Option<String>>,
    scenes: Option<Vec<Scene>>,
    memory: Option<Event>,
    shuffle: Option<Event>,
    brightness: Option<u8>,
    off_with_display: Option<bool>,
    ram_lighting: Option<bool>,
    ene_memory: Option<bool>,
    /// `Event::SpdProtection`, once the bus is open.
    spd: Option<Option<bool>>,
    frame_rate: Option<u8>,
    hotkeys: Option<Vec<String>>,
    schedule: Option<Schedule>,
    schedule_state: Option<(Option<usize>, Option<u16>, Option<usize>)>,
    openrgb: Option<Vec<(String, String, u16, Vec<[f32; 2]>)>>,
    lamps: Option<Event>,
    usb: Option<Event>,
    receiving: Vec<shimmer_api::Kind>,
    /// The failing outputs by address (`Event::Trouble`).
    trouble: Vec<(String, String)>,
    /// The first problem before any window, shown by the first one.
    early: Option<String>,
    greeted: bool,
    /// A newer version is out.
    update_out: bool,
    /// The last notification was about it.
    update_noticed: bool,
    /// That notification was clicked.
    update_clicked: bool,
    /// The problems notified since a window was last open.
    notified: Vec<String>,
    owner: Option<Option<String>>,
}

impl<W: Write> Outbox<W> {
    fn new(pipe: W) -> Self {
        Self {
            pipe,
            connected: false,
            ready: false,
            identifying: Vec::new(),
            effect: None,
            scene: None,
            scenes: None,
            memory: None,
            shuffle: None,
            brightness: None,
            off_with_display: None,
            ram_lighting: None,
            ene_memory: None,
            spd: None,
            frame_rate: None,
            hotkeys: None,
            schedule: None,
            schedule_state: None,
            openrgb: None,
            lamps: None,
            usb: None,
            receiving: Vec::new(),
            trouble: Vec::new(),
            early: None,
            greeted: false,
            update_out: false,
            update_noticed: false,
            update_clicked: false,
            notified: Vec::new(),
            owner: None,
        }
    }

    fn send(&mut self, event: Event) {
        if let Event::Problem(ref p) = event {
            shimmer_platform::note(LOG, &format!("problem: {}", p.replace('\n', " | ")));
            if !self.greeted {
                self.early.get_or_insert_with(|| p.clone());
            }
            // each problem is notified once
            let line = p.lines().next().unwrap_or_default();
            if !self.connected && !line.is_empty() && !self.notified.iter().any(|n| n == line) {
                self.notified.push(line.into());
                if let Some(notify) = NOTIFIER.get().filter(|_| NOTIFY.load(Relaxed)) {
                    notify("Shimmer RGB", line, true);
                    self.update_noticed = false;
                }
            }
        }
        match event {
            Event::Status(ref s) if s == "Ready" => self.ready = true,
            Event::Effect(e) => self.effect = Some(e),
            Event::Trouble {
                ref address,
                ref problem,
            } => {
                self.trouble.retain(|t| t.0 != *address);
                if !problem.is_empty() {
                    self.trouble.push((address.clone(), problem.clone()));
                }
            }
            Event::Scene(ref s) => self.scene = Some(s.clone()),
            Event::Scenes(ref s) => self.scenes = Some(s.clone()),
            Event::Memory { .. } => self.memory = Some(event.clone()),
            Event::Shuffle { .. } => self.shuffle = Some(event.clone()),
            Event::Brightness(v) => self.brightness = Some(v),
            Event::OffWithDisplay(on) => self.off_with_display = Some(on),
            Event::Notify(on) => NOTIFY.store(on, Relaxed),
            Event::RamLighting(on) => self.ram_lighting = Some(on),
            Event::EneMemory(on) => self.ene_memory = Some(on),
            Event::SpdProtection(on) => self.spd = Some(on),
            Event::FrameRate(fps) => self.frame_rate = Some(fps),
            Event::Hotkeys(ref k) => self.hotkeys = Some(k.clone()),
            Event::Schedule(ref s) => self.schedule = Some(s.clone()),
            Event::ScheduleState {
                period,
                held_at,
                rule,
            } => self.schedule_state = Some((period, held_at, rule)),
            Event::OpenRgb(ref z) => self.openrgb = Some(z.clone()),
            Event::Lamps { .. } => self.lamps = Some(event.clone()),
            Event::Usb { .. } => self.usb = Some(event.clone()),
            Event::Receiving(ref r) => self.receiving = r.clone(),
            Event::Owner(ref o) => self.owner = Some(o.clone()),
            Event::Identifying { target, on } => {
                self.identifying.retain(|&t| t != target);
                if on {
                    self.identifying.push(target);
                }
            }
            _ => {}
        }
        if self.connected && shimmer_api::write(&mut self.pipe, &event).is_err() {
            self.connected = false;
        }
    }

    fn connect(&mut self) {
        self.connected = true;
        self.notified.clear();
        self.send(Event::Hello {
            api: API_VERSION,
            build: shimmer_api::build_id(),
        });
        if self.ready {
            self.send(Event::Status("Ready".into()));
        }
        if let Some(e) = self.effect {
            self.send(Event::Effect(e));
        }
        if let Some(s) = self.scenes.clone() {
            self.send(Event::Scenes(s));
        }
        if let Some(s) = self.scene.clone() {
            self.send(Event::Scene(s));
        }
        if let Some(s) = self.schedule.clone() {
            self.send(Event::Schedule(s));
        }
        if let Some((period, held_at, rule)) = self.schedule_state {
            self.send(Event::ScheduleState {
                period,
                held_at,
                rule,
            });
        }
        if let Some(o) = self.owner.clone() {
            self.send(Event::Owner(o));
        }
        if let Some(z) = self.openrgb.clone() {
            self.send(Event::OpenRgb(z));
        }
        for (address, problem) in self.trouble.clone() {
            self.send(Event::Trouble { address, problem });
        }
        if !self.receiving.is_empty() {
            self.send(Event::Receiving(self.receiving.clone()));
        }
        if let Some(e) = self.lamps.clone() {
            self.send(e);
        }
        if let Some(e) = self.usb.clone() {
            self.send(e);
        }
        if let Some(v) = self.brightness {
            self.send(Event::Brightness(v));
        }
        self.send(Event::ReduceFlashing(shimmer_safety::flashing_reduced()));
        if self.update_out {
            let show = std::mem::take(&mut self.update_clicked);
            self.send(Event::UpdateOut { show });
        }
        if NOTIFIER.get().is_some() {
            self.send(Event::Notify(NOTIFY.load(Relaxed)));
        }
        if let Some(on) = self.off_with_display {
            self.send(Event::OffWithDisplay(on));
        }
        if let Some(on) = self.ram_lighting {
            self.send(Event::RamLighting(on));
        }
        if let Some(on) = self.ene_memory {
            self.send(Event::EneMemory(on));
        }
        if let Some(on) = self.spd {
            self.send(Event::SpdProtection(on));
        }
        if let Some(fps) = self.frame_rate {
            self.send(Event::FrameRate(fps));
        }
        if let Some(k) = self.hotkeys.clone() {
            self.send(Event::Hotkeys(k));
        }
        if let Some(shuffle) = self.shuffle.clone() {
            self.send(shuffle);
        }
        if let Some(memory) = self.memory.clone() {
            self.send(memory);
        }
        if off_in()
            != (Event::OffIn {
                left: 0,
                of: 0,
                dark: false,
            })
        {
            self.send(off_in());
        }
        self.greeted = true;
        if let Some(p) = self.early.take() {
            self.send(Event::Problem(p));
        }
        for target in self.identifying.clone() {
            self.send(Event::Identifying { target, on: true });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picked_effect_comes_back_with_the_settings_it_last_ran_with() {
        let path = std::env::temp_dir().join(format!("shimmer-picked-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let o = Mutex::new(Outbox::new(Vec::new()));
        let fire = Kind::Fire.defaults();
        assert_eq!(
            remember(Command::Pick(Kind::Fire), &path, &o),
            Command::Effect(Some(fire))
        );
        let blue = shimmer_api::Effect {
            colour: [0, 0, 255],
            ..fire
        };
        remember(Command::Effect(Some(blue)), &path, &o);
        remember(Command::Pick(Kind::Solid), &path, &o);
        assert_eq!(
            remember(Command::Pick(Kind::Fire), &path, &o),
            Command::Effect(Some(blue))
        );
        assert_eq!(
            remember(Command::Effect(None), &path, &o),
            Command::Effect(None)
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_shuffle_shows_everything_once_before_anything_comes_again() {
        let scene = |name: &str| Scene {
            name: name.into(),
            ..Default::default()
        };
        let scenes = [scene("Evening"), scene("Gaming")];
        let mut run = ShuffleRun {
            set: Shuffle {
                random: false,
                effects: vec![Kind::Fire, Kind::Plasma],
                scenes: vec!["Gaming".into(), "Deleted".into()],
                ..Default::default()
            },
            ..Default::default()
        };
        fn turns(
            run: &mut ShuffleRun,
            scenes: &[Scene],
            now: &mut Option<Turn>,
            n: usize,
        ) -> Vec<String> {
            (0..n)
                .map(|_| {
                    let turn = run.next(now.as_ref(), scenes).unwrap().clone();
                    run.queue.remove(0);
                    *now = Some(turn.clone());
                    turn.name().to_string()
                })
                .collect()
        }
        // in order, without the missing scene
        let mut now = Some(Turn::Effect(Kind::Fire));
        let got = turns(&mut run, &scenes, &mut now, 5);
        assert_eq!(got, ["Plasma", "Gaming", "Fire", "Plasma", "Gaming"]);
        run.set.random = true;
        run.queue.clear();
        for _ in 0..20 {
            let before = now.clone().unwrap().name().to_string();
            let mut got = turns(&mut run, &scenes, &mut now, 3);
            assert_ne!(got[0], before);
            got.sort();
            assert_eq!(got, ["Fire", "Gaming", "Plasma"]);
        }
        run.set.effects.pop();
        run.set.scenes.clear();
        assert!(run.next(None, &scenes).is_none());
    }

    #[test]
    fn lights_go_dark_with_the_display_only_when_chosen_and_once_with_sleep() {
        let (lighting, rx) = mpsc::channel();
        let queues = Mutex::new(Some(Queues {
            lighting,
            networks: Vec::new(),
        }));
        let sent = || rx.try_iter().map(|(c, _)| c).collect::<Vec<_>>();
        DISPLAY_OFF.store(true, Relaxed);
        follow_power(&queues, None);
        assert_eq!(sent(), []); // the option is off
        OFF_WITH_DISPLAY.store(true, Relaxed);
        follow_power(&queues, None);
        assert_eq!(sent(), [Command::Pause]);
        ASLEEP.store(true, Relaxed);
        follow_power(&queues, None);
        assert_eq!(sent(), []); // already dark
        ASLEEP.store(false, Relaxed);
        follow_power(&queues, None);
        assert_eq!(sent(), []); // the display is still off
        DISPLAY_OFF.store(false, Relaxed);
        follow_power(&queues, None);
        assert_eq!(sent(), [Command::Resume]);
    }

    #[test]
    fn a_change_by_hand_holds_the_period_until_it_ends_or_until_back() {
        use shimmer_api::Period;
        let p = |start, end, lighting| Period {
            name: String::new(),
            days: [true; 7],
            start,
            end,
            brightness: 50,
            fade: 0,
            fade_minutes: 0,
            start_sun: None,
            end_sun: None,
            lighting,
        };
        let mut s = Schedule {
            on: true,
            hold_until_back: false,
            rules_paused: false,
            rule: Vec::new(),
            period: vec![p(600, 700, Lighting::Off), p(700, 800, Lighting::Own)],
        };
        let (mut run, t) = (ScheduleRun::default(), Instant::now());
        assert_eq!(
            run.step(&s, 0, 599, 0, t),
            None,
            "a gap shows what was set by hand: nothing to send"
        );
        assert_eq!(
            run.step(&s, 0, 650, 0, t),
            Some(Some((Lighting::Off, 50))),
            "a missed start is caught up"
        );
        assert_eq!(run.step(&s, 0, 651, 0, t), None, "sent once");
        run.hold(652);
        assert_eq!(
            (run.step(&s, 0, 653, 0, t), run.held_at),
            (None, Some(652)),
            "held: the board keeps the change by hand"
        );
        assert_eq!(
            run.step(&s, 0, 700, 0, t),
            Some(Some((Lighting::Own, 50))),
            "the next period starts on time"
        );
        s.hold_until_back = true;
        run.hold(710);
        assert_eq!(run.step(&s, 0, 801, 0, t), None);
        assert_eq!(run.held_at, Some(710));
        run.held_at = None;
        assert_eq!(
            run.step(&s, 0, 802, 0, t),
            None,
            "no period at 802: nothing to show"
        );
        assert_eq!(run.step(&s, 1, 620, 0, t), Some(Some((Lighting::Off, 50))));
        s.on = false;
        assert_eq!(
            run.step(&s, 1, 621, 0, t),
            Some(None),
            "schedule off: back to what was set by hand"
        );
    }

    #[test]
    fn a_period_fades_in_from_its_start_and_a_preview_shows_for_a_while() {
        use shimmer_api::Period;
        let evening = Period {
            name: String::new(),
            days: [true; 7],
            start: 600,
            end: 700,
            brightness: 80,
            fade: 120,
            fade_minutes: 0,
            start_sun: None,
            end_sun: None,
            lighting: Lighting::Own,
        };
        let s = Schedule {
            on: true,
            hold_until_back: false,
            rules_paused: false,
            rule: Vec::new(),
            period: vec![evening],
        };
        let (mut run, t) = (ScheduleRun::default(), Instant::now());
        assert_eq!(
            run.step(&s, 0, 600, 0, t),
            Some(Some((Lighting::Own, 0))),
            "dark at the start"
        );
        assert_eq!(
            run.wait(&s, t),
            Duration::from_secs(1),
            "rising: looks every second"
        );
        assert_eq!(
            run.step(&s, 0, 601, 0, t),
            Some(Some((Lighting::Own, 40))),
            "half way after a minute"
        );
        assert_eq!(run.step(&s, 0, 650, 0, t), Some(Some((Lighting::Own, 80))));
        assert_eq!(
            run.wait(&s, t),
            Duration::from_secs(20),
            "risen: back to every 20 s"
        );
        assert_eq!(
            run.step(&s, 0, 800, 0, t),
            Some(None),
            "the period has ended"
        );
        run.preview = Some((0, t + shimmer_api::PREVIEW));
        assert_eq!(
            run.step(&s, 0, 800, 0, t),
            Some(Some((Lighting::Own, 80))),
            "shown at full brightness"
        );
        assert_eq!(run.wait(&s, t), shimmer_api::PREVIEW);
        assert_eq!(
            run.step(&s, 0, 800, 0, t + shimmer_api::PREVIEW),
            Some(None),
            "ended: back to what showed before"
        );
        run.preview = Some((0, t + shimmer_api::PREVIEW));
        run.step(&s, 0, 800, 0, t);
        run.hold(800);
        assert_eq!(
            (run.preview, run.held_at),
            (None, None),
            "a change by hand ends it; no period to hold"
        );
    }

    #[test]
    fn a_rule_wins_over_the_period_while_it_holds() {
        use shimmer_api::{Period, Rule, When};
        use shimmer_platform::Activity;
        let night = Period {
            name: String::new(),
            days: [true; 7],
            start: 0,
            end: 1440,
            brightness: 50,
            fade: 0,
            fade_minutes: 0,
            start_sun: None,
            end_sun: None,
            lighting: Lighting::Own,
        };
        let rule = |when, lighting, fade| Rule {
            on: true,
            when,
            lighting,
            brightness: 80,
            fade,
        };
        let s = Schedule {
            on: true,
            hold_until_back: false,
            rules_paused: false,
            rule: vec![
                rule(When::App("Game.exe".into()), Lighting::Off, 0),
                rule(When::Idle(10), Lighting::Own, 10),
            ],
            period: vec![night],
        };
        let (mut run, t) = (ScheduleRun::default(), Instant::now());
        let at = |app: &str, idle| Activity {
            app: app.into(),
            idle,
            ..Activity::default()
        };
        let step = |run: &mut ScheduleRun, a: Activity, after: u64| {
            let now = t + Duration::from_secs(after);
            run.follow_rules(&s, &a, now);
            run.step(&s, 0, 600, 0, now)
        };
        assert_eq!(
            step(&mut run, at("Code.exe", 0), 0),
            Some(Some((Lighting::Own, 50))),
            "no rule: the period"
        );
        assert_eq!(
            run.wait(&s, t),
            Duration::from_secs(1),
            "rules on: looks every second"
        );
        assert_eq!(
            step(&mut run, at("game.exe", 0), 1),
            Some(Some((Lighting::Off, 80))),
            "the game in front"
        );
        run.hold(600);
        assert_eq!(
            (step(&mut run, at("game.exe", 0), 2), run.held_at),
            (None, Some(600)),
            "a change by hand holds the rule"
        );
        assert_eq!(
            step(&mut run, at("Code.exe", 0), 3),
            Some(Some((Lighting::Own, 50))),
            "the rule ended: hold over, the period back"
        );
        assert_eq!(
            step(&mut run, at("Code.exe", 600), 10),
            Some(Some((Lighting::Own, 0)))
        );
        assert_eq!(
            step(&mut run, at("Code.exe", 605), 15),
            Some(Some((Lighting::Own, 40)))
        );
        assert_eq!(
            step(&mut run, at("Game.exe", 610), 20),
            Some(Some((Lighting::Off, 80))),
            "the top rule wins"
        );
        let locked = Activity {
            locked: true,
            ..at("Game.exe", 0)
        };
        assert_eq!(
            step(&mut run, locked, 21),
            Some(Some((Lighting::Own, 50))),
            "no app is in front while locked"
        );
        let paused = Schedule {
            rules_paused: true,
            ..s.clone()
        };
        let mut run = ScheduleRun::default();
        run.follow_rules(&paused, &at("Game.exe", 0), t);
        assert_eq!(
            (run.rule, run.wait(&paused, t)),
            (None, Duration::from_secs(20)),
            "paused rules never hold, and nothing looks every second"
        );
    }

    #[test]
    fn an_edit_of_the_schedule_ends_no_hold_and_starts_no_new_fade() {
        use shimmer_api::{Period, Rule, When};
        use shimmer_platform::Activity;
        let calm = Lighting::Scene("Calm".into());
        let day = Period {
            name: "Day".into(),
            days: [true; 7],
            start: 0,
            end: 1440,
            brightness: 50,
            fade: 0,
            fade_minutes: 0,
            start_sun: None,
            end_sun: None,
            lighting: calm.clone(),
        };
        let idle = Rule {
            on: true,
            when: When::Idle(10),
            lighting: calm,
            brightness: 80,
            fade: 10,
        };
        let s = Schedule {
            on: true,
            hold_until_back: false,
            rules_paused: false,
            period: vec![day],
            rule: vec![idle],
        };
        let mut renamed = s.clone();
        renamed.period[0].lighting = Lighting::Scene("Quiet".into());
        renamed.rule[0].lighting = Lighting::Scene("Quiet".into());
        let t = Instant::now();

        let mut held = ScheduleRun::default();
        held.step(&s, 0, 600, 0, t);
        held.hold(600);
        held.edited(&s, &renamed, 0, 600);
        assert_eq!(
            (held.step(&renamed, 0, 600, 0, t), held.held_at),
            (None, Some(600)),
            "the hold stays"
        );

        let mut fading = ScheduleRun::default();
        let away = Activity {
            idle: 600,
            ..Activity::default()
        };
        fading.follow_rules(&s, &away, t);
        fading.step(&s, 0, 600, 0, t + Duration::from_secs(5));
        fading.edited(&s, &renamed, 0, 600);
        fading.follow_rules(&renamed, &away, t + Duration::from_secs(5));
        assert_eq!(
            fading.step(&renamed, 0, 600, 0, t + Duration::from_secs(5)),
            Some(Some((Lighting::Scene("Quiet".into()), 40))),
            "the fade goes on from where it was"
        );
    }

    #[test]
    fn a_period_shows_its_scene_by_name() {
        let layer = Layer::whole(shimmer_api::Kind::Fire.defaults());
        let scenes = Scenes {
            scene: vec![Scene {
                name: "Evening".into(),
                layer: vec![layer],
                ..Default::default()
            }],
        };
        assert_eq!(
            shown(&Lighting::Scene("Evening".into()), &scenes),
            Shown::Layers(vec![layer], String::new())
        );
        assert_eq!(
            shown(&Lighting::Scene("Gone".into()), &scenes),
            Shown::Own,
            "a deleted scene shows the own lighting"
        );
    }

    #[test]
    fn a_ui_that_connects_later_gets_the_hello_and_the_current_state() {
        let mut o = Outbox::new(Vec::new());
        o.send(Event::Status("Ready".into()));
        o.send(Event::Identifying {
            target: [1, 0, 8],
            on: true,
        });
        o.send(Event::Identifying {
            target: [2, 0, 9],
            on: true,
        });
        o.send(Event::Identifying {
            target: [1, 0, 8],
            on: false,
        });
        assert!(o.pipe.is_empty());
        o.connect();
        o.send(Event::Brightness(40));
        let got = shimmer_api::read::<Event>(&o.pipe[..])
            .collect::<std::io::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            got,
            [
                Event::Hello {
                    api: API_VERSION,
                    build: shimmer_api::build_id()
                },
                Event::Status("Ready".into()),
                Event::ReduceFlashing(false),
                Event::Identifying {
                    target: [2, 0, 9],
                    on: true
                },
                Event::Brightness(40),
            ]
        );
    }

    #[test]
    fn the_tray_menu_follows_the_state_and_its_items_become_commands() {
        let label = |i: &TrayItem| match i {
            TrayItem::Action { label, .. } | TrayItem::Menu(label, _) => label.clone(),
            TrayItem::Separator => String::new(),
        };
        let evening = Scene {
            name: "Evening".into(),
            layer: vec![],
            ..Default::default()
        };
        let mut o = Outbox::new(Vec::new());
        o.send(Event::Scenes(vec![evening.clone()]));
        o.send(Event::Brightness(50));
        let menu = tray_menu(&o);
        assert_eq!(
            menu.iter().map(label).collect::<Vec<_>>(),
            [
                "Scenes",
                "Effects",
                "Brightness",
                "Lights off",
                "Lights off in"
            ],
            "no Back to schedule while nothing holds it"
        );
        let TrayItem::Menu(_, ref levels) = menu[2] else {
            panic!()
        };
        assert!(
            matches!(levels[2], TrayItem::Action { checked: true, id, .. } if id == BRIGHTNESS + 50)
        );

        o.send(Event::Scene(Some("Evening".into())));
        o.send(Event::ScheduleState {
            period: Some(0),
            held_at: Some(600),
            rule: None,
        });
        let menu = tray_menu(&o);
        let TrayItem::Menu(_, ref scenes) = menu[0] else {
            panic!()
        };
        assert!(
            matches!(
                scenes[0],
                TrayItem::Action {
                    checked: true,
                    id: 0,
                    ..
                }
            ) && scenes.len() == 3,
            "running scene ticked, then Stop"
        );
        assert_eq!(label(&menu[5]), "Back to schedule");

        assert_eq!(
            tray_commands(0, &[evening.clone()]),
            [Command::Scene(Some(evening))]
        );
        assert_eq!(
            tray_commands(BRIGHTNESS + 25, &[]),
            [Command::Brightness(25)]
        );
        let screen = Kind::ALL.iter().position(|&k| k == Kind::Screen).unwrap() as u32;
        assert_eq!(
            tray_commands(EFFECT + screen, &[]),
            [Command::Pick(Kind::Screen)]
        );
        assert_eq!(tray_commands(STOP_EFFECT, &[]), [Command::Effect(None)]);
        assert_eq!(tray_commands(LIGHTS_OFF, &[]), [Command::AllOff]);
        assert!(
            tray_commands(7, &[]).is_empty(),
            "a scene gone since the menu opened does nothing"
        );
    }

    #[test]
    fn hotkeys_toggle_the_lights_step_the_brightness_and_cycle_the_scenes() {
        let scene = |n: &str| Scene {
            name: n.into(),
            layer: vec![],
            ..Default::default()
        };
        let mut o = Outbox::new(Vec::new());
        o.send(Event::Brightness(60));
        assert_eq!(hotkey_commands(0, &o), [Command::Brightness(0)]);
        o.send(Event::Brightness(0));
        assert_eq!(
            hotkey_commands(0, &o),
            [Command::Brightness(60)],
            "back to where it was"
        );
        assert_eq!(hotkey_commands(2, &o), [Command::Brightness(10)]);
        o.send(Event::Brightness(95));
        assert_eq!(
            (hotkey_commands(2, &o), hotkey_commands(3, &o)),
            (
                vec![Command::Brightness(100)],
                vec![Command::Brightness(85)]
            )
        );
        assert!(
            hotkey_commands(1, &o).is_empty(),
            "no scenes, nothing to run"
        );
        o.send(Event::Scenes(vec![scene("A"), scene("B")]));
        assert_eq!(
            hotkey_commands(1, &o),
            [Command::Scene(Some(scene("A")))],
            "none running: the first"
        );
        o.send(Event::Scene(Some("B".into())));
        assert_eq!(
            hotkey_commands(1, &o),
            [Command::Scene(Some(scene("A")))],
            "after the last comes the first"
        );
        assert_eq!(hotkey_commands(4, &o), [Command::BackToSchedule]);
        assert!(hotkey_commands(9, &o).is_empty());
    }

    #[test]
    fn shimmerctl_lines_name_scenes_and_effects_and_reuse_the_hotkeys() {
        let scene = |n: &str| Scene {
            name: n.into(),
            layer: vec![],
            ..Default::default()
        };
        let mut o = Outbox::new(Vec::new());
        o.send(Event::Scenes(vec![scene("Evening glow")]));
        o.send(Event::Brightness(60));
        assert_eq!(
            control_commands("scene  evening GLOW ", &o),
            [Command::Scene(Some(scene("Evening glow")))]
        );
        assert_eq!(control_commands("scene", &o), [Command::Scene(None)]);
        assert!(
            control_commands("scene Morning", &o).is_empty(),
            "no such scene"
        );
        assert_eq!(
            control_commands("effect rainbow wave", &o),
            [Command::Pick(Kind::RainbowWave)]
        );
        assert_eq!(control_commands("effect", &o), [Command::Effect(None)]);
        assert_eq!(
            control_commands("brightness 140", &o),
            [Command::Brightness(100)]
        );
        assert!(control_commands("brightness half", &o).is_empty());
        assert_eq!(control_commands("dimmer", &o), [Command::Brightness(50)]);
        assert_eq!(control_commands("schedule", &o), [Command::BackToSchedule]);
        assert!(control_commands("format c:", &o).is_empty());
        assert_eq!(control_commands("off-in 30", &o), [Command::OffIn(30)]);
        assert!(control_commands("off-in 5000", &o).is_empty());
        let colour = |line: &str| match control_commands(line, &o)[..] {
            [Command::Effect(Some(e))] => Some((e.kind, e.colour)),
            _ => None,
        };
        assert_eq!(colour("colour #FF8000"), Some((Kind::Solid, [255, 128, 0])));
        assert_eq!(colour("color Red"), Some((Kind::Solid, [255, 0, 0])));
        assert_eq!(colour("colour reddish"), None);
        assert_eq!(status(&o)["off_in"], 0);
    }
}
