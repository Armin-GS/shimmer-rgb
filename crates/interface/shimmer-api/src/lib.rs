//! Commands in, events out between the UI and the `rgbd` daemon, as JSON lines over two one-way
//! local named pipes; `Daemon` is the UI's end.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
pub use shimmer_config::{Lighting, Period, Rule, Schedule, Shuffle, Sun, When};
pub use shimmer_effects::{
    Effect, Inputs, Kind, PICTURE, PICTURE_FRAMES, Param, SCREEN, demo, effect_time, inputs,
    load_user_effects, picture_module, remote_at, sample_when_idle, screen_at, set_effect_time,
    set_inputs, set_time_of_day, source, user_effect, user_effect_in, user_effect_loaded,
    user_effect_problems, user_inputs,
};
pub use shimmer_scenes::{Blend, Follows, Layer, Scene, Target};
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

fn no_slices(s: &[Option<shimmer_canvas::Zone>]) -> bool {
    s.iter().all(Option::is_none)
}

/// Pipe names under `\\.\pipe\`.
pub const COMMAND_PIPE: &str = if cfg!(feature = "sim") {
    "shimmer-sim-commands"
} else {
    "shimmer-rgb-commands"
};
pub const EVENT_PIPE: &str = if cfg!(feature = "sim") {
    "shimmer-sim-events"
} else {
    "shimmer-rgb-events"
};
/// `shimmerctl`'s pipe: one line of words per command.
pub const CONTROL_PIPE: &str = if cfg!(feature = "sim") {
    "shimmer-sim-control"
} else {
    "shimmer-rgb-control"
};
/// Raised whenever a message changes shape.
pub const API_VERSION: u32 = 68;

/// The Task Scheduler task that starts `rgbd` at logon with administrator rights.
pub const LOGON_TASK: &str = "Shimmer RGB";
/// The logon task of the app's former name, replaced by `LOGON_TASK`.
pub const FORMER_LOGON_TASK: &str = "Glint RGB";

/// A hash of the effect names in order, which the UI and the daemon must share.
pub fn build_id() -> u64 {
    format!("{:?}", Kind::ALL)
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        })
}
/// The number of hotkeys: lights off and on, next scene, brighter, dimmer, back to the schedule.
pub const HOTKEY_ACTIONS: usize = 5;
/// How long "Preview now" shows a period.
pub const PREVIEW: std::time::Duration = std::time::Duration::from_secs(10);

/// The colour of a hex code (the # optional) or a picker name, in any case.
pub fn colour_named(name: &str) -> Option<[u8; 3]> {
    const NAMED: [(&str, [u8; 3]); 8] = [
        ("red", [255, 0, 0]),
        ("green", [0, 255, 0]),
        ("blue", [0, 0, 255]),
        ("cyan", [34, 211, 238]),
        ("amber", [255, 176, 32]),
        ("violet", [168, 85, 247]),
        ("white", [255; 3]),
        ("black", [0; 3]),
    ];
    if let Some((_, rgb)) = NAMED.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
        return Some(*rgb);
    }
    let hex = name.strip_prefix('#').unwrap_or(name);
    let v = (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(hex, 16).ok())??;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// What the UI asks of the daemon. Each device runs its own chain of commands. The daemon keeps the
/// preferences these set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    /// Blink LEDs `first..first + count` of a header for 8 s, then restore them.
    Identify {
        header: u8,
        first: u16,
        count: u16,
    },
    /// End the Identify blinks on those LEDs.
    StopIdentify {
        header: u8,
        first: u16,
        count: u16,
    },
    /// Test lights: light a header from LED `first` to the end, the rest dark, for 10 s.
    LightFrom {
        header: u8,
        first: u16,
    },
    /// Test lights: one LED of a header, the rest dark.
    LightOne {
        header: u8,
        index: u16,
    },
    /// Test lights: these values from LED `first` on, with only the brightness applied, the rest
    /// dark.
    Show {
        header: u8,
        first: u16,
        values: Vec<[u8; 3]>,
    },
    EndTest,
    /// Show a colour on LEDs `first..first + count` of a header.
    Colour {
        header: u8,
        first: u16,
        count: u16,
        rgb: [u8; 3],
    },
    /// Every output off; ends the effect or scene.
    AllOff,
    /// Every device dark in so many minutes, until something is picked by hand, the PC wakes or the
    /// daemon restarts; 0 ends the wait or the dark.
    OffIn(u16),
    /// The brightness to 0 and back; also ends the dark of `OffIn`.
    ToggleLights,
    /// Show effects and scenes in turn, or stop; `turned` is ignored. The first turn comes at once.
    SetShuffle(Shuffle),
    /// Every device dark, keeping what it showed.
    Pause,
    /// Every device back to what it showed before `Pause`.
    Resume,
    /// Quit the daemon, lights off.
    Quit,
    /// Turn every device dark while the display is off.
    OffWithDisplay(bool),
    /// Limit every device to one flash a second instead of three.
    ReduceFlashing(bool),
    /// Show problems in a Windows notification while no window is open.
    Notify(bool),
    /// Light RAM over the SMBus, which needs administrator rights. The modules are looked for once
    /// per start.
    RamLighting(bool),
    /// Also look for memory with ENE controllers, whose detection moves the modules to new
    /// addresses (the Risky tier, docs/safety.md rule 13).
    EneMemory(bool),
    /// Effect frames a second on every device, clamped to 10 to 60.
    FrameRate(u8),
    /// Send `Rates` every second, or stop.
    Diagnostics(bool),
    /// Write the config file that makes a game send its state into the game's folder; answered with
    /// a `Status` or a `Problem`.
    SetUpGame(Kind),
    /// Delete the config file of `SetUpGame`; answered like it.
    RemoveGame(Kind),
    /// The output the audio effects listen to, by endpoint id (empty: the default); answered with
    /// `InputChoices`.
    AudioOutput(String),
    /// How strongly the audio effects react, in percent (50 to 200).
    Sensitivity(u8),
    /// The display the Screen effect follows, by device name (empty: the main one).
    Display(String),
    /// How a picture sent to this PC is read: 0 as its sender says, 1 as HDR, 2 as SDR; answered
    /// with `InputChoices`.
    RemoteHdr(u8),
    /// List the USB lighting devices plugged in (`Event::Detected`); nothing is sent to them.
    Detect,
    /// From the daemon to its workers, ignored from a UI: the lighting app that owns the devices,
    /// by its image name without ".exe"; `None` when Shimmer RGB drives them.
    Owner(Option<String>),
    /// Global hotkeys by action (`HOTKEY_ACTIONS`), as "Ctrl+Alt+L"; empty is none.
    SetHotkeys(Vec<String>),
    /// Run an effect on every output, or end it. A colour set on an output shows over it.
    Effect(Option<Effect>),
    /// Run effect `kind` with the settings it last ran with by hand, or its defaults.
    Pick(Kind),
    /// The canvases of saved layout `layout` (empty: the one in use): each one's tile on the
    /// engine's canvas (`Setup::tiles_of`, empty for one canvas), and the effects that spaces run
    /// in place of the running one (only for the layout in use).
    Spaces {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        layout: String,
        tiles: Vec<(u16, [f32; 4])>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        effects: Vec<(u16, Effect)>,
    },
    /// Play one round of a game's event (`Kind::events`) in place of the game's state, or end it.
    Demo {
        game: Kind,
        event: Option<u8>,
    },
    /// Run a scene in place of the effect, or end it. A colour set on an output shows over it.
    Scene(Option<Scene>),
    /// Where each LED of a header sits on the canvas, in chain order, in pixels. `sizes`: the
    /// radius each LED averages (0: one pixel). `slices`: the zone an LED averages instead.
    /// `layout`: the saved layout the places come from (empty: the one in use).
    Layout {
        header: u8,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        layout: String,
        points: Vec<[f32; 2]>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sizes: Vec<f32>,
        #[serde(default, skip_serializing_if = "no_slices")]
        slices: Vec<Option<shimmer_canvas::Zone>>,
    },
    /// The calibration of a header's LEDs, in chain order. `gains`: white balance in percent red,
    /// green, blue. `copies`: LEDs each address lights, for the current limit. `channels`: the
    /// channel each LED takes from red, green and blue. `gamma`: in tenths, 10 to 30. `tuned`:
    /// changes from matching the screen, by component. LEDs past the end keep the defaults.
    Balance {
        header: u8,
        gains: Vec<[u8; 3]>,
        copies: Vec<u8>,
        channels: Vec<[u8; 3]>,
        gamma: Vec<u8>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tuned: Vec<shimmer_config::tune::Tuned>,
    },
    /// The outputs to stream to: each one's number (as in `Layout` and `Balance`) and address: a
    /// host name or IP address, or a prefix and the key from `Event::OpenRgb`, `Event::Lamps` or
    /// `Event::Usb`.
    Network(Vec<(u8, String)>),
    /// The keys (`Event::Usb`) of the USB devices that write their memory; each is sent its save
    /// packets once while lit.
    Writes(Vec<String>),
    /// The model picked for each USB device whose ID several models share: its key and the model's
    /// name.
    Models(Vec<(String, String)>),
    /// A setting a Slash bar stores (its key, as in `Event::Usb`), sent once with its next frame.
    Slash {
        key: String,
        setting: SlashSetting,
    },
    SetSchedule(Schedule),
    /// End the hold a change by hand put on the schedule.
    BackToSchedule,
    /// Show the schedule's period with this index for `PREVIEW`.
    PreviewPeriod(usize),
    EndPreview,
    /// Brightness over every device, 0 to 100, on top of the schedule's.
    Brightness(u8),
    SetScenes(Vec<Scene>),
    /// The scene set by hand was edited; this does not hold the schedule.
    SceneEdited(Scene),
    /// From the daemon to its workers: show this lighting at this brightness, or (none) what was
    /// set by hand.
    Scheduled(Option<(Shown, u8)>),
}

/// A setting a Slash bar stores.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum SlashSetting {
    /// Lit on battery power.
    Battery(bool),
    /// Lit with the lid closed.
    Lid(bool),
    /// Dimmed below a battery level in percent (100: always); `switched` is false when only the
    /// level changed.
    Dim { on: bool, level: u8, switched: bool },
}

/// The schedule's lighting, resolved for the workers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shown {
    Off,
    /// What the user set by hand.
    Own,
    /// Layers, and the saved layout they are drawn on (empty: the one in use).
    Layers(Vec<Layer>, String),
}

/// What the daemon tells the UI. A state is sent on connect and after each change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// The first event to each UI, which must match its `API_VERSION` and `build_id()`; a missing
    /// `build` reads as 0.
    Hello {
        api: u32,
        #[serde(default)]
        build: u64,
    },
    /// Whether the daemon starts when the user signs in; sent on connect.
    StartAtLogin(bool),
    /// The effect running; none when the devices show their own colours.
    Effect(Option<Effect>),
    /// The name of the scene running.
    Scene(Option<String>),
    /// The daemon's resources, every 10 s: committed memory in MB, its samples over the last hour
    /// (oldest first), their slope in MB/h once an hour is in, CPU use in percent of the whole
    /// machine, effect frames drawn per second, and open handles.
    Memory {
        mb: f32,
        history: Vec<f32>,
        growth: Option<f32>,
        cpu: f32,
        fps: f32,
        handles: u32,
    },
    /// The brightness over every device, 0 to 100.
    Brightness(u8),
    /// The wait of `Command::OffIn`: seconds left and in all (both 0: none), and whether the lights
    /// went dark at its end; also sent every 30 s.
    OffIn {
        left: u32,
        of: u32,
        dark: bool,
    },
    /// Whether the lights go off with the display.
    OffWithDisplay(bool),
    ReduceFlashing(bool),
    /// On connect: a newer version of Shimmer RGB is out; `show` when its notification was clicked.
    UpdateOut {
        show: bool,
    },
    /// The shuffle's settings, the next turn (empty while off) and when it comes, in seconds since
    /// 1970; `None` while the schedule shows.
    Shuffle {
        set: Shuffle,
        next: String,
        at: Option<u64>,
    },
    /// Whether problems are notified while no window is open.
    Notify(bool),
    RamLighting(bool),
    /// Whether memory with ENE controllers is looked for.
    EneMemory(bool),
    /// The firmware's SPD write protection, once the memory bus is open; none where the bus does
    /// not report it.
    SpdProtection(Option<bool>),
    FrameRate(u8),
    Scenes(Vec<Scene>),
    Schedule(Schedule),
    /// The period on (index), since when a change by hand holds the schedule (minutes after
    /// midnight), and the rule that holds (index), which shows over the period.
    ScheduleState {
        period: Option<usize>,
        held_at: Option<u16>,
        rule: Option<usize>,
    },
    /// An Identify, as `[header, first LED, count]`, started or ended.
    Identifying {
        target: [u16; 3],
        on: bool,
    },
    /// The answer to `Detect`, one per product.
    Detected(Vec<Found>),
    /// OpenRGB's zones while OpenRGB runs, as (key, name, LEDs, spots); empty while its SDK server
    /// does not answer. Spots place each LED in mm from the zone's centre when OpenRGB maps it on a
    /// grid, else they are empty.
    OpenRgb(Vec<(String, String, u16, Vec<[f32; 2]>)>),
    /// The Windows Dynamic Lighting arrays Shimmer RGB does not drive directly, as (key, name,
    /// lamps, spots), and whether Windows lets it light them.
    Lamps {
        arrays: Vec<(String, String, u16, Vec<[f32; 2]>)>,
        available: bool,
    },
    /// The outputs Shimmer RGB drives over USB and the SMBus, as (key, name, LEDs, spots), the keys
    /// of those not confirmed on hardware, and those in the Risky tier (docs/safety.md rule 13)
    /// with their warning.
    Usb {
        devices: Vec<(String, String, u16, Vec<[f32; 2]>)>,
        untested: Vec<String>,
        risky: Vec<(String, String)>,
        /// Each output's source rank (`shimmer_devices::protocols::Driven::source`).
        sources: Vec<(String, u8)>,
        /// The outputs that can write the device's memory, and whether that write is an established
        /// one (`Protocol::save_known`).
        saves: Vec<(String, bool)>,
        /// The devices whose product ID several models share: each key and the models' names, the
        /// default first.
        #[serde(default)]
        models: Vec<(String, Vec<String>)>,
        /// The outputs that take brightness and no colour, and whether each is a Slash bar.
        #[serde(default)]
        mono: Vec<(String, bool)>,
    },
    /// The lighting app that owns the devices, by its image name without ".exe"; none when Shimmer
    /// RGB drives them.
    Owner(Option<String>),
    /// The games whose data arrives.
    Receiving(Vec<Kind>),
    /// The inputs' values, about ten times a second while effects follow them. `running` holds the
    /// `source` bits of the inputs in use, sent once more as 0 when the last one stops.
    Inputs {
        inputs: Inputs,
        running: u8,
    },
    /// The games set up to send their state.
    GamesSetUp(Vec<Kind>),
    /// The devices' effect clock (`effect_time`), on connect.
    EffectTime(f64),
    /// The audio outputs and displays as (id, name), with the choices made.
    InputChoices {
        outputs: Vec<(String, String)>,
        displays: Vec<(String, String)>,
        output: String,
        display: String,
        sensitivity: u8,
        /// The address and port a picture is sent to, and `RemoteHdr`.
        remote_address: (String, u16),
        remote_hdr: u8,
    },
    Hotkeys(Vec<String>),
    /// Every second while `Diagnostics` is on: the effect frames drawn, shown and failed in that
    /// second, by output address.
    Rates(Vec<(String, [u32; 3])>),
    Status(String),
    Problem(String),
    /// The output at `address` started failing with `problem`, or works again (empty).
    Trouble {
        address: String,
        problem: String,
    },
    /// The daemon is quitting; the UI closes with it.
    Quit,
}

/// A device plugged in that has or may have lighting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub name: String,
    pub vid: u16,
    pub pid: u16,
    /// What it is, when the device list knows it.
    pub kind: String,
    pub status: FoundStatus,
    /// Its HID collections as `[usage page, usage]`.
    pub usages: Vec<[u16; 2]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FoundStatus {
    /// Shimmer RGB drives it.
    Controlled,
    /// In the device list with this protocol family, but not driven.
    Known(String),
    /// A Windows Dynamic Lighting device that is not driven.
    DynamicLighting,
    /// Not in the device list, with a vendor-defined collection.
    Unknown,
}

/// Writes one message as a JSON line, in a single write.
pub fn write<T: Serialize>(mut w: impl Write, message: &T) -> io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    w.write_all(&line)
}

/// Longest message `read` accepts, newline included.
pub const MAX_MESSAGE: u64 = 1 << 20;

/// The messages in `r`, one JSON line each; a malformed or too long one ends the stream with an
/// error.
pub fn read<T: DeserializeOwned>(r: impl Read) -> impl Iterator<Item = io::Result<T>> {
    use std::io::BufRead;
    let mut r = BufReader::new(r);
    let mut line = Vec::new();
    let mut failed = false;
    std::iter::from_fn(move || {
        if failed {
            return None;
        }
        line.clear();
        let got = (&mut r).take(MAX_MESSAGE).read_until(b'\n', &mut line);
        let message = match got {
            Ok(0) => return None,
            Ok(_) if line.last() != Some(&b'\n') && line.len() as u64 == MAX_MESSAGE => {
                Err(io::Error::other("message too long"))
            }
            Ok(_) => serde_json::from_slice(&line).map_err(io::Error::from),
            Err(e) => Err(e),
        };
        failed = message.is_err();
        Some(message)
    })
}

/// The UI's connection to `rgbd`. Dropping it leaves the daemon running.
pub struct Daemon {
    commands: OnceLock<File>,
}

impl Daemon {
    /// A handle that sends nothing until `connect`.
    pub fn idle() -> Self {
        Self {
            commands: OnceLock::new(),
        }
    }

    /// Connects to `rgbd`, starting it when it is not running. Events, including a failure to
    /// connect, arrive through `on_event` on a reader thread.
    pub fn connect(&self, on_event: impl Fn(Event) + Send + 'static) {
        let (commands, events) = match handshake() {
            Ok(pipes) => pipes,
            Err(problem) => {
                failed(&on_event, problem);
                return;
            }
        };
        thread::spawn(move || {
            for event in events {
                let Ok(event) = event else { break };
                let quit = event == Event::Quit;
                on_event(event);
                if quit {
                    return;
                }
            }
            failed(&on_event, STOPPED.into());
        });
        let _ = self.commands.set(commands);
    }

    pub fn send(&self, command: Command) {
        if let Some(c) = self.commands.get() {
            let _ = write(c, &command); // a stopped daemon is reported by the event reader
        }
    }
}

/// Connects to the daemon of this build; one of another build is asked to quit and replaced.
fn handshake() -> Result<(File, impl Iterator<Item = io::Result<Event>>), String> {
    let mut asked = false;
    loop {
        let (mut commands, events) = connect()?;
        let mut events = read::<Event>(events);
        match events.next() {
            Some(Ok(Event::Hello {
                api: API_VERSION,
                build,
            })) if build == build_id() => return Ok((commands, events)),
            Some(Ok(Event::Hello { .. })) if !asked => {
                asked = true;
                let _ = write(&mut commands, &Command::Quit);
                drop((commands, events));
                // wait for its process to end; opening its pipe would count as a new window
                for _ in 0..50 {
                    if shimmer_platform::running(&["rgbd.exe"]).is_ok_and(|r| r.is_none()) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
            Some(Ok(_)) => return Err(DIFFERENT_VERSION.into()),
            _ => return Err(STOPPED.into()),
        }
    }
}

/// Reports that there is no daemon, and why.
fn failed(on_event: &impl Fn(Event), problem: String) {
    on_event(Event::Status("Not running".into()));
    on_event(Event::Problem(problem));
}

const STOPPED: &str = "The Shimmer RGB background program stopped. Reopen Shimmer RGB.";
const DIFFERENT_VERSION: &str = "The Shimmer RGB background program is from a different version. Quit it from its tray icon, then reopen Shimmer RGB.";

fn connect() -> Result<(File, File), String> {
    let open = |name: &str, write: bool| {
        OpenOptions::new()
            .read(!write)
            .write(write)
            .open(format!(r"\\.\pipe\{name}"))
    };
    let unreachable =
        |e: io::Error| format!("Could not reach the Shimmer RGB background program: {e}");
    const PIPE_BUSY: Option<i32> = Some(231); // ERROR_PIPE_BUSY
    // the daemon takes a UI's two pipes one after the other, so the event pipe can be busy briefly
    let open_events = || {
        for _ in 0..20 {
            match open(EVENT_PIPE, false) {
                Err(e) if e.raw_os_error() == PIPE_BUSY => {
                    thread::sleep(Duration::from_millis(100))
                }
                r => return r,
            }
        }
        open(EVENT_PIPE, false)
    };
    let daemon = std::env::current_exe()
        .map_err(unreachable)?
        .with_file_name("rgbd.exe");
    for attempt in 0..50 {
        match open(COMMAND_PIPE, true) {
            Ok(commands) => return Ok((commands, open_events().map_err(unreachable)?)),
            // not running: start it, and again every 2 s in case an old copy was still closing
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if attempt == 0 {
                    if let Some(app) = shimmer_platform::running(&shimmer_platform::BLOCKING_APPS)
                        .map_err(unreachable)?
                    {
                        return Err(format!(
                            "{} is running and would fight over the same lights. Close it, then reopen Shimmer RGB.",
                            shimmer_platform::app_name(&app)
                        ));
                    }
                }
                // through the logon task when it starts this copy: administrator rights without a
                // prompt
                let by_task = attempt == 0
                    && shimmer_platform::login_task_runs(LOGON_TASK, &daemon)
                    && shimmer_platform::run_login_task(LOGON_TASK).is_ok();
                if attempt % 20 == 0 && !by_task {
                    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                    std::process::Command::new(&daemon)
                        .creation_flags(CREATE_NO_WINDOW)
                        .spawn()
                        .map_err(|e| {
                            format!(
                                "Could not start the Shimmer RGB background program {}: {e}",
                                daemon.display()
                            )
                        })?;
                }
                thread::sleep(Duration::from_millis(100));
            }
            // busy briefly while the daemon releases the previous UI; longer means another UI has
            // it
            Err(e) if e.raw_os_error() == PIPE_BUSY && attempt < 10 => {
                thread::sleep(Duration::from_millis(100))
            }
            Err(e) if e.raw_os_error() == PIPE_BUSY => {
                return Err("Shimmer RGB is already open in another window.".into());
            }
            Err(e) => return Err(unreachable(e)),
        }
    }
    Err("The Shimmer RGB background program did not start within 5 seconds.".into())
}

/// The colour calibration of an output, with the canvases at `placing`.
pub fn balance(h: &shimmer_config::HeaderSetup, placing: &[shimmer_config::Placing]) -> Command {
    Command::Balance {
        header: h.number,
        gains: h.balance(),
        copies: h.copies(),
        channels: h.channels(),
        gamma: h.gamma(),
        tuned: h.tuned(placing),
    }
}

/// The commands that hand the daemon a setup: outputs, memory writes, models, and each output's
/// places and calibration, for the layout in use and every saved one.
pub fn setup_commands(setup: &shimmer_config::Setup) -> Vec<Command> {
    let mut s = setup.clone();
    let mut out = vec![
        Command::Network(s.network()),
        Command::Writes(s.writes()),
        Command::Models(s.models()),
        Command::Spaces {
            layout: String::new(),
            tiles: setup.tiles_of(""),
            effects: setup.space_effects(),
        },
    ];
    let placing = setup.placing("");
    for n in s.numbers() {
        let h = s.header_mut(n);
        out.push(Command::Layout {
            header: n,
            layout: String::new(),
            points: h.points(&placing),
            sizes: h.sizes(&placing),
            slices: h.slices(&placing),
        });
        out.push(balance(h, &placing));
    }
    for saved in &setup.layouts {
        let mut s = setup.clone();
        if !s.switch_layout(&saved.name) {
            continue;
        }
        let tiles = s.tiles_of("");
        let placing = s.placing("");
        out.push(Command::Spaces {
            layout: saved.name.clone(),
            tiles: tiles.clone(),
            effects: Vec::new(),
        });
        for n in s.numbers() {
            let h = s.header_mut(n);
            out.push(Command::Layout {
                header: n,
                layout: saved.name.clone(),
                points: h.points(&placing),
                sizes: h.sizes(&placing),
                slices: h.slices(&placing),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setup_becomes_its_outputs_places_and_saved_layouts() {
        let mut setup = shimmer_config::Setup::default();
        setup.add_zones(
            shimmer_config::USB,
            &[("0B05:1ACE".into(), "Mouse".into(), 3, Vec::new())],
        );
        setup.new_layout();
        setup.rename_layout("Travel");
        let mouse = setup.header.iter_mut().find(|h| h.name == "Mouse").unwrap();
        mouse.off = false;
        let n = mouse.number;
        let c = setup_commands(&setup);
        assert!(matches!(&c[0], Command::Network(list) if list.iter().any(|(m, _)| *m == n)));
        let layouts: Vec<&str> = c
            .iter()
            .filter_map(|c| match c {
                Command::Layout { header, layout, .. } if *header == n => Some(layout.as_str()),
                _ => None,
            })
            .collect();
        assert!(layouts.contains(&"") && layouts.contains(&"Travel"));
        assert!(
            c.iter()
                .any(|c| matches!(c, Command::Balance { header, .. } if *header == n))
        );
    }

    #[test]
    fn bad_or_oversized_messages_end_the_stream() {
        let mut wire = Vec::new();
        write(&mut wire, &Command::FrameRate(30)).unwrap();
        wire.extend(b"{\"FrameRate\": 999}\n");
        write(&mut wire, &Command::AllOff).unwrap();
        let got: Vec<_> = read::<Command>(&wire[..]).collect();
        assert_eq!(got.len(), 2, "the bad message ends it");
        assert_eq!(got[0].as_ref().unwrap(), &Command::FrameRate(30));

        // cut at the limit
        let long = std::io::repeat(b'[').take(MAX_MESSAGE * 4);
        let got: Vec<_> = read::<Command>(long).collect();
        assert_eq!(got.len(), 1);
        assert!(got[0].is_err());

        let mut x = 0x2545_F491u32;
        let noise: Vec<u8> = (0..20_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        for chunk in noise.chunks(97) {
            read::<Command>(chunk).for_each(drop);
        }
    }

    #[test]
    fn messages_survive_the_wire() {
        let commands = [
            Command::Colour {
                header: 2,
                first: 8,
                count: 8,
                rgb: [255, 0, 10],
            },
            Command::AllOff,
            Command::SetUpGame(Kind::Dota2),
        ];
        let mut wire = Vec::new();
        for c in &commands {
            write(&mut wire, c).unwrap();
        }
        assert_eq!(
            read::<Command>(&wire[..])
                .collect::<io::Result<Vec<_>>>()
                .unwrap(),
            commands
        );
        let mut wire = Vec::new();
        write(&mut wire, &Event::Status("Ready \"now\"\n".into())).unwrap();
        assert_eq!(
            read::<Event>(&wire[..]).next().unwrap().unwrap(),
            Event::Status("Ready \"now\"\n".into())
        );
        assert!(
            read::<Command>(&b"{\"Nope\":1}\n"[..])
                .next()
                .unwrap()
                .is_err()
        );
    }
}
