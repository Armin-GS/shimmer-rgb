//! The UI's way to act on devices: commands in, events out. They travel to the `rgbd` daemon, which
//! owns the devices, over two one-way local named pipes as JSON lines; `Daemon` is the UI's end.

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

/// Pipe names under `\\.\pipe\`. The daemon creates the event pipe first, so a client that finds
/// the command pipe also finds the event pipe.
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
/// `shimmerctl`'s pipe: one line of its words at a time (`scene Evening`, `brightness 40`), read by
/// the daemon while it runs, whether a window is open or not.
pub const CONTROL_PIPE: &str = if cfg!(feature = "sim") {
    "shimmer-sim-control"
} else {
    "shimmer-rgb-control"
};
/// Raised whenever a message changes shape.
pub const API_VERSION: u32 = 68;

/// The Task Scheduler task that starts `rgbd` at logon with administrator rights; the UI starts
/// it through the task too when it exists.
pub const LOGON_TASK: &str = "Shimmer RGB";
/// The logon task of the app's former name, replaced by `LOGON_TASK`.
pub const FORMER_LOGON_TASK: &str = "Glint RGB";

/// What else the UI and the daemon must agree on beyond the message shapes: the effects each
/// knows (a hash of their names in order).
pub fn build_id() -> u64 {
    format!("{:?}", Kind::ALL)
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        })
}
/// What each place of the hotkey list does: lights off and back on (brightness 0 and back),
/// the next scene, brightness up and down by 10, back to the schedule.
pub const HOTKEY_ACTIONS: usize = 5;
/// How long "Preview now" shows a period.
pub const PREVIEW: std::time::Duration = std::time::Duration::from_secs(10);

/// The colour `name` stands for: a hex code ("#FF8000", the # optional) or one of the picker's
/// names, whatever their case.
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

/// Every device has its own chain of commands: a command takes over
/// at once on the LEDs it touches, and never ends or waits on what another device is doing. Of a
/// run of queued commands that replace each other, only the newest is sent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    /// Blink LEDs `first..first + count` of a header (1 per second, 8 s), then put back what was
    /// showing on them.
    Identify { header: u8, first: u16, count: u16 },
    /// End the Identify blinks on those LEDs now.
    StopIdentify { header: u8, first: u16, count: u16 },
    /// Light a header from LED `first` to the end, the rest dark (finding the LED count). Test
    /// lights: they replace the header's lighting for 10 s after the last one, then it comes back.
    LightFrom { header: u8, first: u16 },
    /// Light one LED of a header, the rest dark (mapping where each LED sits); test lights too.
    LightOne { header: u8, index: u16 },
    /// Send the LEDs of a header from `first` on these values as they are (no gamma, balance or
    /// channel order; brightness counts), the rest dark: matching colours by eye. Test lights too.
    Show {
        header: u8,
        first: u16,
        values: Vec<[u8; 3]>,
    },
    /// End the test lights now (every other board command ends them too).
    EndTest,
    /// Show a colour on LEDs `first..first + count` of a header.
    Colour {
        header: u8,
        first: u16,
        count: u16,
        rgb: [u8; 3],
    },
    /// Every output off and the effect or scene ended.
    AllOff,
    /// Every device dark in so many minutes, keeping what it showed, until something is picked by
    /// hand, the PC wakes or this program starts again; 0 ends the wait or the dark.
    OffIn(u16),
    /// The brightness to 0, and back to where it was; also ends the dark of `OffIn`.
    ToggleLights,
    /// Shows effects and scenes in turn, or stops; the daemon keeps the choice and when the last
    /// turn came (`turned` is not read). Turned on, the first turn comes at once.
    SetShuffle(Shuffle),
    /// Every device dark, keeping what it showed: used for sleep.
    Pause,
    /// Every device back to what it showed before `Pause`.
    Resume,
    /// Quit the background program as Quit in its tray icon does (lights off).
    Quit,
    /// Turn every device dark while the display is off (or dimmed) and back on with it; the
    /// daemon keeps the choice.
    OffWithDisplay(bool),
    /// Hold every device to one flash a second instead of three; the daemon keeps the choice.
    ReduceFlashing(bool),
    /// Tell problems in a Windows notification while no window is open; the daemon keeps the choice.
    Notify(bool),
    /// Light RAM over the SMBus (only when the daemon runs with administrator rights); the daemon
    /// keeps the choice. The modules are looked for once per start.
    RamLighting(bool),
    /// Also look for memory with ENE controllers, whose detection moves the modules to new
    /// addresses (the Risky tier, docs/safety.md rule 13); the daemon keeps the choice.
    EneMemory(bool),
    /// Effect frames a second on every device, 10 to 60 (clamped); the daemon keeps it.
    FrameRate(u8),
    /// Send `Rates` every second (Settings, Diagnostics is open), or stop.
    Diagnostics(bool),
    /// Writes the config file that makes the game (Counter-Strike 2 or Dota 2) send its game state
    /// to Shimmer RGB into the game's folder (found through Steam); answered with a `Status` or a
    /// `Problem`.
    SetUpGame(Kind),
    /// Deletes the config file `SetUpGame` wrote for that game; answered like `SetUpGame`.
    RemoveGame(Kind),
    /// The output the audio effects listen to, by endpoint id (empty: the default); answered with
    /// `InputChoices`.
    AudioOutput(String),
    /// How strongly the audio effects react, in percent (50 to 200).
    Sensitivity(u8),
    /// The display the Screen effect follows, by device name (empty: the main one).
    Display(String),
    /// Whether a picture sent to this PC is read as HDR: 0 as its sender says, 1 always, 2 never; answered with
    /// `InputChoices`.
    RemoteHdr(u8),
    /// List the USB lighting devices plugged in (`Event::Detected`); nothing is sent to them.
    Detect,
    /// The daemon's own word to its workers (ignored from a UI): the lighting app that owns the
    /// devices now, by its image name without ".exe" (none: Shimmer RGB drives them itself). The
    /// USB worker lets go of its devices after turning them dark, or opens them again; the
    /// OpenRGB worker connects only while it is "openrgb", the Dynamic Lighting worker only while
    /// it is none.
    Owner(Option<String>),
    /// Global hotkeys by action (`HOTKEY_ACTIONS`), as "Ctrl+Alt+L"; empty is none. The daemon
    /// keeps them and they work while the window is closed.
    SetHotkeys(Vec<String>),
    /// Runs an effect on every output that follows it, or ends it; all off also ends it, and a
    /// colour set on an output shows there over it.
    Effect(Option<Effect>),
    /// Runs effect `kind` with the settings it last ran with by hand, its defaults the first
    /// time; the daemon answers with `Event::Effect`.
    Pick(Kind),
    /// The canvases of saved layout `layout` (empty: the one in use): where each sits on the
    /// engine's canvas (`Setup::tiles_of`, empty for one canvas) and, for the one in use, the
    /// effect each space runs in place of the running one. Sent when they change and when the UI
    /// starts, with the `Layout` points they place.
    Spaces {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        layout: String,
        tiles: Vec<(u16, [f32; 4])>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        effects: Vec<(u16, Effect)>,
    },
    /// Plays one round of a game's event (`Kind::events`) in place of the game's state, or ends
    /// the one playing.
    Demo { game: Kind, event: Option<u8> },
    /// Runs a scene (its layers on the outputs) in place of the effect, or ends it; an effect or
    /// all off also ends it, and a colour set on an output shows there over it.
    Scene(Option<Scene>),
    /// Where each LED of a header sits on the canvas, in chain order (pixels); LEDs past the end
    /// keep the default row; `sizes` the radius in pixels of the patch each LED averages (none or
    /// 0: one pixel), `slices` the zone an LED averages instead (`Setup`'s
    /// `HeaderSetup::slices`). Sent when the layout changes and when the UI starts.
    /// `layout` names the saved layout the places come from (for a scene that follows it); empty
    /// is the one in use.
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
    /// White balance of each LED of a header, in chain order (percent red, green, blue), and how
    /// many LEDs each address lights (fans on a splitter), for the current limit, and the channel
    /// each LED takes from red, green and blue (`shimmer_config::channels`), and each LED's gamma in
    /// tenths (10 to 30); LEDs past the end stay at full, count once, keep the header's order and
    /// a gamma of 1. `tuned`: what matching the screen changes, by component. Sent with `Layout`.
    Balance {
        header: u8,
        gains: Vec<[u8; 3]>,
        copies: Vec<u8>,
        channels: Vec<[u8; 3]>,
        gamma: Vec<u8>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tuned: Vec<shimmer_config::tune::Tuned>,
    },
    /// The network devices (WLED), OpenRGB zones and Dynamic Lighting arrays to stream to: each
    /// one's number (4 on, as in `Layout` and `Balance`) and host name or IP address, "openrgb:"
    /// and the zone's key (`Event::OpenRgb`), or "lamparray:" and the array's key
    /// (`Event::Lamps`). Sent when the UI starts and when one changes.
    Network(Vec<(u8, String)>),
    /// The USB devices (each one's key, as in `Event::Usb`) that write their memory: each is
    /// sent its save packets once while lit. Sent when the UI starts and when one changes.
    Writes(Vec<String>),
    /// The model each USB device that several models share is driven as: its key (as in
    /// `Event::Usb`) and the model's name. Sent when the UI starts and when one changes.
    Models(Vec<(String, String)>),
    /// A setting a Slash bar keeps itself (its key, as in `Event::Usb`), sent to it once, with
    /// its next frame; sent when the user changes it.
    Slash { key: String, setting: SlashSetting },
    /// Replaces the week schedule (the daemon keeps it and runs it).
    SetSchedule(Schedule),
    /// Ends the hold a change by hand put on the schedule.
    BackToSchedule,
    /// Shows the lighting of the schedule's period with this index for `PREVIEW`, then what showed
    /// before.
    PreviewPeriod(usize),
    /// Ends a preview now.
    EndPreview,
    /// Brightness over every device, 0 to 100, on top of the schedule's; the daemon keeps it.
    Brightness(u8),
    /// Replaces the user's scenes (the daemon keeps them, so the schedule can run one).
    SetScenes(Vec<Scene>),
    /// The scene set by hand was edited (renamed, or its layers changed): the devices draw it from
    /// now on, and it does not count as a change by hand (the schedule's lighting stays).
    SceneEdited(Scene),
    /// From the daemon's schedule to a device worker: show this lighting at this brightness
    /// instead of the colours set by hand, or (none) go back to them. Not sent by the UI.
    Scheduled(Option<(Shown, u8)>),
}

/// The schedule's lighting made ready for a device worker: a scene or effect as its layers.
/// A setting a Slash bar keeps itself.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum SlashSetting {
    /// Lit on battery power.
    Battery(bool),
    /// Lit with the lid closed.
    Lid(bool),
    /// Dimmed below a battery level in percent (100: always), and whether the switch itself
    /// changed (false: only the level).
    Dim { on: bool, level: u8, switched: bool },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shown {
    Off,
    /// What the user set by hand.
    Own,
    /// Layers, and the saved layout they are drawn on (empty: the one in use).
    Layers(Vec<Layer>, String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// The daemon's first event to each UI; a UI only talks to a daemon with its own
    /// `API_VERSION` and `build_id()` (a daemon from before `build` existed sends none: 0).
    Hello {
        api: u32,
        #[serde(default)]
        build: u64,
    },
    /// Whether the background program starts when the user signs in (sent on connect and after
    /// each change).
    StartAtLogin(bool),
    /// The effect running now (none: the devices show their own colours).
    Effect(Option<Effect>),
    /// The name of the scene running now, if one is.
    Scene(Option<String>),
    /// The daemon's resources, once a minute: committed memory in MB, its samples over the last
    /// hour (oldest first), the slope over that hour in MB/h once a full hour is in (the leak rule
    /// fails above 1, docs/testing.md), CPU use in percent of the whole machine, and the effect frames
    /// drawn per second (0 while colours stand still), and the open handles.
    Memory {
        mb: f32,
        history: Vec<f32>,
        growth: Option<f32>,
        cpu: f32,
        fps: f32,
        handles: u32,
    },
    /// The brightness over every device, 0 to 100, on connect and after each change.
    Brightness(u8),
    /// The wait of `Command::OffIn`: seconds left and in all (both 0: none), and whether the lights
    /// went dark at its end. On connect, on each change and every 30 s.
    OffIn {
        left: u32,
        of: u32,
        dark: bool,
    },
    /// Whether the lights go off with the display, on connect and after each change.
    OffWithDisplay(bool),
    /// Whether flashing is reduced, on connect and after each change.
    ReduceFlashing(bool),
    /// The daemon found a newer version of Shimmer RGB while no window was open, on connect; `show` when
    /// its notification was clicked.
    UpdateOut {
        show: bool,
    },
    /// The effects and scenes shown in turn, on connect and after each change: the one that comes
    /// next (empty while off) and when, in seconds since 1970; `None` while it waits for the
    /// schedule's period or rule to end.
    Shuffle {
        set: Shuffle,
        next: String,
        at: Option<u64>,
    },
    /// Whether problems are told while the window is closed, on connect and after each change.
    Notify(bool),
    /// Whether RAM lighting is on, on connect and after each change.
    RamLighting(bool),
    /// Whether memory with ENE controllers is looked for, on connect and after each change.
    EneMemory(bool),
    /// The firmware's SPD write protection, once RAM lighting has opened the memory bus (on
    /// connect after that): on or off as an Intel bus reports it, none where the bus does not.
    SpdProtection(Option<bool>),
    /// The effect frame-rate cap, on connect and after each change.
    FrameRate(u8),
    /// The user's scenes, on connect and after each change.
    Scenes(Vec<Scene>),
    /// The week schedule, on connect and after each change.
    Schedule(Schedule),
    /// The period on now (index into the schedule), since when (minutes after midnight) a change
    /// by hand holds the schedule, and the rule that holds now (index into its rules), which
    /// shows over the period unless held.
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
    /// The answer to `Detect`: lighting devices plugged in, one per product.
    Detected(Vec<Found>),
    /// Sent only while OpenRGB runs, when Shimmer RGB drives no device itself: OpenRGB's zones that
    /// have LEDs, as (key, name, LEDs, spots), on connect and when its list changes; empty while
    /// its SDK server cannot be reached. The spots place each LED in mm from the zone's centre
    /// where OpenRGB maps it on a grid (a keyboard), else they are empty.
    OpenRgb(Vec<(String, String, u16, Vec<[f32; 2]>)>),
    /// Sent only while Shimmer RGB drives the devices itself: the Windows Dynamic Lighting arrays
    /// it does not drive directly, as (key, name, lamps, spots) like `OpenRgb`, on start and when
    /// the list changes, and whether Windows lets Shimmer RGB light them now (false while another
    /// app has them, or Shimmer RGB has no package identity for background lighting).
    Lamps {
        arrays: Vec<(String, String, u16, Vec<[f32; 2]>)>,
        available: bool,
    },
    /// Sent only while Shimmer RGB drives the devices itself: the USB devices plugged in that a
    /// protocol file drives, as (key, name, LEDs, spots) like `OpenRgb`, on start and when the list
    /// changes, the keys of those no test on the device has confirmed yet, and those in the
    /// Risky tier (docs/safety.md rule 13) with the warning that names their known case.
    Usb {
        devices: Vec<(String, String, u16, Vec<[f32; 2]>)>,
        untested: Vec<String>,
        risky: Vec<(String, String)>,
        /// Each output's source rank (`shimmer_devices::protocols::Driven::source`).
        sources: Vec<(String, u8)>,
        /// The outputs that can write the device's memory apart from their colours, and whether
        /// an established lighting app sends that write (`Protocol::save_known`).
        saves: Vec<(String, bool)>,
        /// The devices whose product ID several models share: each one's key and the models'
        /// names, the one driven when none was picked first.
        #[serde(default)]
        models: Vec<(String, Vec<String>)>,
        /// The outputs that take one brightness per LED and no colour, and whether each is a
        /// Slash bar (which keeps the settings of `Command::Slash`).
        #[serde(default)]
        mono: Vec<(String, bool)>,
    },
    /// The lighting app that owns the devices now, by its image name without ".exe" (none: Shimmer
    /// RGB drives them itself), on connect and on change.
    Owner(Option<String>),
    /// The games whose data arrives now (a match or race is on), on connect and on change.
    Receiving(Vec<Kind>),
    /// What the inputs give the effects, about ten times a second while effects follow them and
    /// a UI is connected, so the window draws its previews with the same numbers; `running` holds
    /// the `source` bits of the inputs in use, sent once more as 0 when the
    /// last one stops.
    Inputs {
        inputs: Inputs,
        running: u8,
    },
    /// The games set up to send their state (`SetUpGame`), on connect and after each change.
    GamesSetUp(Vec<Kind>),
    /// What the devices' effect clock reads (`effect_time`), on connect: the window's previews
    /// draw at the same time, so they show what the LEDs show.
    EffectTime(f64),
    /// The audio outputs and displays to choose from, as (id, name), with the choices made; on
    /// connect and after each change.
    InputChoices {
        outputs: Vec<(String, String)>,
        displays: Vec<(String, String)>,
        output: String,
        display: String,
        sensitivity: u8,
        /// Where a picture is sent to (this PC's address and the port), and `RemoteHdr`.
        remote_address: (String, u16),
        remote_hdr: u8,
    },
    /// The global hotkeys, on connect and after each change.
    Hotkeys(Vec<String>),
    /// Every second while `Diagnostics` asked for it: for each device that drew effect frames
    /// ("Motherboard", "Mouse" or a network address), the frames drawn, shown and failed in
    /// that second.
    Rates(Vec<(String, [u32; 3])>),
    Status(String),
    Problem(String),
    /// An output at `address` (as the setup has it) started failing, as `problem` in a few words,
    /// or works again (empty).
    Trouble {
        address: String,
        problem: String,
    },
    /// The daemon is quitting (from its tray icon); the UI closes with it.
    Quit,
}

/// A device plugged in that has or may have lighting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub name: String,
    pub vid: u16,
    pub pid: u16,
    /// What it is (keyboard, mouse, motherboard, ...) when the device list knows it.
    pub kind: String,
    pub status: FoundStatus,
    /// Its HID collections as `[usage page, usage]`, for the device report.
    pub usages: Vec<[u16; 2]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FoundStatus {
    /// Shimmer RGB drives it.
    Controlled,
    /// In the device list, with the protocol family a driver would implement; not driven yet.
    Known(String),
    /// A Windows Dynamic Lighting device (lighting usage page), not driven yet.
    DynamicLighting,
    /// Not in the device list, with a vendor-defined collection, where lighting usually sits.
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

/// The messages in `r`, one JSON line each, until it ends; a malformed or longer than
/// `MAX_MESSAGE` one ends the stream with an error.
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

/// The UI's connection to `rgbd`. Dropping it closes the command pipe; the daemon keeps the
/// lighting and waits for the next UI (it stops from its tray icon).
pub struct Daemon {
    commands: OnceLock<File>,
}

impl Daemon {
    /// A handle that sends nothing until `connect` (the first run asks before any device is touched).
    pub fn idle() -> Self {
        Self {
            commands: OnceLock::new(),
        }
    }

    /// Connects to `rgbd`, starting it from this program's folder when it is not running. Events,
    /// including a failure to connect, arrive through `on_event` on a reader thread.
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

/// Connects and checks that the daemon is this build's. One of another build (left running by
/// an older or newer copy) is asked to quit, which turns its lights off as Quit does, and this
/// build's is started in its place.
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
                // wait for its process to end (opening its pipe would look like a new window)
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

/// A UI with no daemon to talk to shows no devices and why.
fn failed(on_event: &impl Fn(Event), problem: String) {
    on_event(Event::Status("Not running".into())); // the status corner leaves "Starting"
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
    // the daemon takes a UI's two pipes one after the other, so the event pipe can be busy for a moment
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
            // not running: start it, and again every 2 s in case it met an old copy still closing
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
                // through the logon task when it starts this copy: administrator rights without asking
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
            // busy for a moment while the daemon lets the previous UI go; busy for longer: another UI has it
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

/// The commands that hand the daemon a setup: the outputs to light, their memory writes and
/// models, and each output's places and colour calibration, in the layout in use and, by name, in
/// every saved layout (a scene may name one). The UI sends them when it connects; the daemon sends
/// them to itself at start, so every device resumes before a window opens.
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

        // an endless message is cut at the limit, never read whole
        let long = std::io::repeat(b'[').take(MAX_MESSAGE * 4);
        let got: Vec<_> = read::<Command>(long).collect();
        assert_eq!(got.len(), 1);
        assert!(got[0].is_err());

        // arbitrary bytes never panic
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
