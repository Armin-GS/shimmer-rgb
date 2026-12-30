//! Device workers: one thread and one command queue per device controller, so a command for one
//! device never waits behind or interrupts another. Within a worker, state is kept per target too
//! (each header's Identify runs on its own).

pub mod detect;
pub mod lamps;
pub mod lighting;
pub mod network;
pub mod openrgb;
pub mod smart;
pub mod smbus;
pub mod starting;
pub mod usb;

use shimmer_api::{Command, Shown};
use shimmer_scenes::{Layer, Target};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

/// LEDs lit by Identify and the LED finder: the first white, the last red and the rest blue, so
/// both ends of the strip show and which way it runs.
fn identify(leds: &mut [[u8; 3]]) {
    leds.fill([0, 0, 48]);
    if let Some(last) = leds.last_mut() {
        *last = [48, 0, 0];
    }
    if let Some(first) = leds.first_mut() {
        *first = [48, 48, 48];
    }
}
/// Identify: on and off every half second, eight times (8 s).
const BLINK: Duration = Duration::from_millis(500);
const BLINK_STEPS: u8 = 16;
/// How long LED finder lights (LightFrom, LightOne) stay after the last one.
const TEST: Duration = Duration::from_secs(10);
/// The longest a system wait wakes up late (one timer tick at the default rate).
const TICK: Duration = Duration::from_millis(17);
/// One effect frame per 33 ms, about 30 FPS, the default.
const FRAME: Duration = Duration::from_millis(33);
/// Milliseconds between effect frames (`set_frame_rate`).
static GAP_MS: AtomicU32 = AtomicU32::new(FRAME.as_millis() as u32);

/// Sets the effect frame rate, clamped to 10 to 60 a second, and returns the rate set. Each
/// frame waits for the last transfer, so a device slower than the rate draws fewer frames.
pub fn set_frame_rate(fps: u8) -> u8 {
    let fps = fps.clamp(10, 60);
    GAP_MS.store(1000 / u32::from(fps), Relaxed);
    fps
}

/// Time between effect frames at the rate set.
pub fn frame_gap() -> Duration {
    Duration::from_millis(GAP_MS.load(Relaxed).into())
}

/// Effect frames each network worker drew since the resource watcher last read them.
static FRAMES: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];

/// Effect frames drawn since the last call, by the worker that drew the most.
pub fn take_frames() -> u32 {
    FRAMES.iter().map(|f| f.swap(0, Relaxed)).max().unwrap_or(0)
}

/// Effect frames counted for one device, for Settings, Diagnostics: frames drawn for it, those
/// it now shows (sent, or nothing changed), and those whose send failed. A drawn frame neither
/// shown nor failed was held back by the device's own pace.
#[derive(Default)]
pub struct Meter {
    drawn: AtomicU32,
    shown: AtomicU32,
    failed: AtomicU32,
}

impl Meter {
    /// Counts one drawn frame: `Some(true)` shown, `Some(false)` failed, `None` held back.
    pub fn count(&self, result: Option<bool>) {
        self.drawn.fetch_add(1, Relaxed);
        match result {
            Some(true) => self.shown.fetch_add(1, Relaxed),
            Some(false) => self.failed.fetch_add(1, Relaxed),
            None => 0,
        };
    }
}

static METERS: Mutex<Vec<(String, &'static Meter)>> = Mutex::new(Vec::new());

/// The meter of the output at address `name`, made the first
/// time; kept for the daemon's life, one per name, so workers hold it without a lock.
pub fn meter(name: &str) -> &'static Meter {
    let mut all = METERS.lock().unwrap();
    if let Some((_, m)) = all.iter().find(|(n, _)| n == name) {
        return m;
    }
    let m: &'static Meter = Box::leak(Box::default());
    all.push((name.to_string(), m));
    m
}

/// Each meter's counts since the last call (drawn, shown, failed), for devices that drew any.
pub fn take_meters() -> Vec<(String, [u32; 3])> {
    let all = METERS.lock().unwrap();
    all.iter()
        .map(|(n, m)| {
            (
                n.clone(),
                [
                    m.drawn.swap(0, Relaxed),
                    m.shown.swap(0, Relaxed),
                    m.failed.swap(0, Relaxed),
                ],
            )
        })
        .filter(|(_, c)| c[0] > 0)
        .collect()
}

/// A command for a worker, with a token it drops once the command is carried out (the daemon
/// waits on that before letting the PC sleep).
pub type Job = (Command, Option<Sender<()>>);

/// The daemon is quitting: every sender is gone.
pub struct Quit;

/// Whether a command goes only to the network workers: the device list, or a command naming an
/// output.
pub fn for_network(command: &Command) -> bool {
    let net = |h: &u8| *h >= shimmer_config::FIRST_NETWORK;
    match command {
        Command::Network(_) | Command::Writes(_) | Command::Models(_) | Command::Slash { .. } => {
            true
        }
        Command::Layout { header, .. }
        | Command::Balance { header, .. }
        | Command::Colour { header, .. } => net(header),
        Command::Identify { header, .. }
        | Command::StopIdentify { header, .. }
        | Command::LightFrom { header, .. }
        | Command::LightOne { header, .. } => net(header),
        _ => false,
    }
}

/// Whether a command is a change to the lighting by hand, which holds the schedule.
pub fn by_hand(command: &Command) -> bool {
    matches!(
        command,
        Command::Colour { .. } | Command::AllOff | Command::Effect(_) | Command::Scene(_)
    )
}

/// The next command, or `None` once `due` passes with nothing queued. Of a run of queued commands
/// that replace each other (`same`), only the newest is returned; the first other one waits in
/// `pending`.
fn next(
    rx: &Receiver<Job>,
    pending: &mut Option<Job>,
    due: Instant,
    same: fn(&Command, &Command) -> bool,
) -> Result<Option<Job>, Quit> {
    let mut job = match pending.take() {
        Some(j) => j,
        // a channel wait wakes up to a timer tick late, so the last tick before `due` is slept
        // precisely and a command coming in then waits for the frame
        None => loop {
            let left = due.saturating_duration_since(Instant::now());
            let got = if left > TICK {
                rx.recv_timeout(left - TICK)
            } else {
                rx.try_recv().map_err(|e| match e {
                    TryRecvError::Empty => RecvTimeoutError::Timeout,
                    TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
                })
            };
            match got {
                Ok(j) => break j,
                Err(RecvTimeoutError::Disconnected) => return Err(Quit),
                Err(RecvTimeoutError::Timeout) if left > TICK => {}
                Err(RecvTimeoutError::Timeout) => {
                    shimmer_platform::sleep_precise(left);
                    return Ok(None);
                }
            }
        },
    };
    while let Ok(newer) = rx.try_recv() {
        if same(&job.0, &newer.0) {
            job = newer;
        } else {
            *pending = Some(newer);
            break;
        }
    }
    Ok(Some(job))
}

/// Keeps the audio, screen, game, processor and graphics inputs running while a layer drawn
/// follows them, through its effect or its opacity.
fn listen(layers: &[shimmer_scenes::Layer]) {
    use shimmer_scenes::Follows;
    let shown = || layers.iter().filter(|l| l.visible).map(|l| l.effect.kind);
    let follows = |f: Follows| layers.iter().any(|l| l.visible && l.follows == f);
    // the inputs the shown user effects say they read
    let user = layers
        .iter()
        .filter(|l| l.visible)
        .fold(0, |bits, l| bits | shimmer_api::user_inputs(&l.effect));
    let user_games = user & shimmer_api::source::GAMES != 0;
    if shown().any(|k| k.hears())
        || layers.iter().any(|l| l.visible && l.follows.hears())
        || user & shimmer_api::source::AUDIO != 0
    {
        shimmer_inputs::audio::want();
    }
    if shown().any(|k| k.sees()) || user & shimmer_api::source::SCREEN != 0 {
        shimmer_inputs::screen::want();
    }
    if user_games
        || shown().any(|k| {
            matches!(
                k,
                shimmer_api::Kind::CounterStrike | shimmer_api::Kind::Dota2
            )
        })
    {
        shimmer_inputs::game::want();
    }
    if shown().any(|k| k == shimmer_api::Kind::Typing) {
        shimmer_inputs::keys::want();
    }
    if user_games || shown().any(|k| k == shimmer_api::Kind::Forza) {
        shimmer_inputs::forza::want();
    }
    // not in the user effects' input block: only for its own effect
    if shown().any(|k| k == shimmer_api::Kind::FlightSim) {
        shimmer_inputs::flight::want();
    }
    if user_games || shown().any(|k| k == shimmer_api::Kind::RocketLeague) {
        shimmer_inputs::rocket::want();
    }
    if user_games || shown().any(|k| k == shimmer_api::Kind::League) {
        shimmer_inputs::league::want();
    }
    if shown().any(|k| {
        matches!(
            k,
            shimmer_api::Kind::GraphicsLoad | shimmer_api::Kind::GraphicsTemperature
        )
    }) || follows(Follows::Graphics)
    {
        shimmer_inputs::graphics::want();
    }
    if shown().any(|k| k == shimmer_api::Kind::ProcessorLoad) || follows(Follows::Processor) {
        shimmer_inputs::processor::want();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_dim_colour_keeps_its_weaker_channels() {
        let mut orange = [255, 120, 40];
        calibrate(&mut orange, [0, 1, 2], 10, [100; 3], 200); // 2%
        assert_eq!(orange, [5, 2, 1]);
        let mut full = [255; 3];
        calibrate(&mut full, [0, 1, 2], 10, [100; 3], 10_000);
        assert_eq!(full, [255; 3]);
        // gamma, white balance and brightness in one step: 40 on the curve is 4.33 of 255
        let mut dark = [40; 3];
        calibrate(&mut dark, [0, 1, 2], 22, [100, 90, 80], 10_000);
        assert_eq!(dark, [4, 4, 3]);
    }

    #[test]
    fn identify_lights_the_first_led_white_and_the_last_red() {
        let mut leds = [[9; 3]; 4];
        super::identify(&mut leds);
        assert_eq!(leds, [[48, 48, 48], [0, 0, 48], [0, 0, 48], [48, 0, 0]]);
        let mut one = [[9; 3]; 1];
        super::identify(&mut one);
        assert_eq!(one, [[48, 48, 48]], "a single LED shows the start");
    }

    #[test]
    fn meters_count_per_device_and_start_again_when_taken() {
        let m = meter("test device");
        assert!(std::ptr::eq(m, meter("test device")), "one meter per name");
        for r in [Some(true), Some(true), Some(false), None] {
            m.count(r);
        }
        let mine = |all: Vec<(String, [u32; 3])>| {
            all.into_iter()
                .find(|(n, _)| n == "test device")
                .map(|(_, c)| c)
        };
        assert_eq!(mine(take_meters()), Some([4, 2, 1]));
        assert_eq!(mine(take_meters()), None, "nothing drawn since: left out");
    }

    #[test]
    fn a_frame_wait_ends_on_time_not_a_timer_tick_late() {
        let (_tx, rx) = mpsc::channel::<Job>();
        let (start, gap) = (Instant::now(), Duration::from_millis(30));
        assert!(matches!(
            next(&rx, &mut None, start + gap, |_, _| false),
            Ok(None)
        ));
        let took = start.elapsed();
        assert!(
            took >= gap && took < gap + Duration::from_millis(5),
            "{took:?}"
        );
    }

    #[test]
    fn keeps_the_newest_of_a_run_and_the_order_of_the_rest() {
        let (tx, rx) = mpsc::channel();
        let colour = Command::Brightness;
        for c in [colour(1), colour(2), Command::AllOff, colour(3)] {
            tx.send((c, None)).unwrap();
        }
        let same = |a: &Command, b: &Command| {
            matches!((a, b), (Command::Brightness(_), Command::Brightness(_)))
        };
        let mut pending = None;
        let mut got = Vec::new();
        while let Ok(Some(c)) = next(&rx, &mut pending, Instant::now(), same) {
            got.push(c.0);
        }
        assert_eq!(got, [colour(2), Command::AllOff, colour(3)]);
        drop(tx);
        assert!(matches!(
            next(&rx, &mut pending, Instant::now(), same),
            Err(Quit)
        ));
    }

    #[test]
    fn editing_or_deleting_the_scene_set_by_hand_leaves_the_schedule_alone() {
        use shimmer_api::{Kind, Scene};
        let scene = |name: &str, kind: Kind| Scene {
            name: name.into(),
            layer: vec![Layer::whole(kind.defaults())],
            ..Default::default()
        };
        let mut f = Follow {
            on: true,
            ..Follow::default()
        };
        f.take(&Command::Scene(Some(scene("A", Kind::Fire))));
        f.take(&Command::Scheduled(Some((Shown::Own, 80))));
        f.take(&Command::SceneEdited(scene("A2", Kind::Plasma)));
        assert_eq!(
            f.layers(),
            Some((vec![Layer::whole(Kind::Plasma.defaults())], 80)),
            "a rename or edit keeps the period's brightness"
        );
        f.take(&Command::SetScenes(vec![scene("B", Kind::Fire)]));
        assert_eq!(
            f.layers(),
            None,
            "the deleted scene is no longer drawn under the period"
        );
        f.take(&Command::Scene(Some(scene("B", Kind::Fire))));
        f.take(&Command::SetScenes(vec![scene("B", Kind::Fire)]));
        assert_eq!(
            f.layers(),
            Some((vec![Layer::whole(Kind::Fire.defaults())], 100)),
            "a scene still listed stays"
        );
    }

    #[test]
    fn each_canvas_draws_its_own_effect_on_its_tile() {
        use shimmer_api::Kind;
        let mut f = Follow {
            on: true,
            ..Follow::default()
        };
        let tiles = vec![
            (0, [0.0, 0.0, 160.0, 200.0]),
            (2, [160.0, 0.0, 160.0, 200.0]),
        ];
        f.take(&Command::Spaces {
            layout: String::new(),
            tiles,
            effects: vec![(2, Kind::Plasma.defaults())],
        });
        assert_eq!(f.layers(), None, "no effect: nothing");
        f.take(&Command::Effect(Some(Kind::Fire.defaults())));
        let (layers, _) = f.layers().unwrap();
        let drawn: Vec<_> = layers
            .iter()
            .map(|l| (l.effect.kind, l.area.unwrap()[0]))
            .collect();
        assert_eq!(
            drawn,
            [
                (Kind::Plasma, 160.0),
                (Kind::Fire, 0.0),
                (Kind::Fire, 160.0)
            ],
            "the space's own effect over the running one, which runs on both canvases"
        );
    }
}

/// What a device can follow: the effect or scene set by hand and the schedule's lighting over it.
#[derive(Default)]
pub(super) struct Follow {
    pub(super) on: bool,
    hand: Vec<Layer>,
    /// The effect set by hand, and the spaces of the layout in use that run their own.
    effect: Option<shimmer_api::Effect>,
    space_effects: Vec<(u16, shimmer_api::Effect)>,
    /// Each saved layout's canvas tiles by name (empty: the one in use).
    tiles: std::collections::HashMap<String, Vec<(u16, [f32; 4])>>,
    /// The name of the scene `hand` comes from, if it does.
    hand_scene: Option<String>,
    /// The saved layout of that scene (empty: the one in use).
    hand_layout: String,
    scheduled: Option<(Shown, u8)>,
}

impl Follow {
    /// Takes in a change to the lighting (an effect, a scene, another change by hand, the schedule's).
    pub(super) fn take(&mut self, command: &Command) {
        match command {
            Command::Scheduled(s) => self.scheduled = s.clone(),
            Command::Effect(e) => {
                self.effect = *e;
                self.hand = self.effect_layers();
            }
            Command::Spaces {
                layout,
                tiles,
                effects,
            } => {
                self.tiles.insert(layout.clone(), tiles.clone());
                if layout.is_empty() {
                    self.space_effects.clone_from(effects);
                    if self.effect.is_some() {
                        self.hand = self.effect_layers();
                    }
                }
                return;
            }
            Command::Scene(s) => {
                self.effect = None;
                self.hand = s.as_ref().map_or_else(Vec::new, |s| s.layer.clone());
            }
            // edits of the scene set by hand, and its deletion, are not changes by hand
            Command::SceneEdited(s) => {
                self.effect = None;
                (self.hand, self.hand_scene) = (s.layer.clone(), Some(s.name.clone()));
                self.hand_layout.clone_from(&s.layout);
                return;
            }
            Command::SetScenes(all) => {
                if self
                    .hand_scene
                    .as_ref()
                    .is_some_and(|n| all.iter().all(|s| &s.name != n))
                {
                    (self.hand, self.hand_scene) = (Vec::new(), None);
                }
                return;
            }
            _ => {
                // a colour or all off ends the effect
                self.effect = None;
                self.hand.clear();
            }
        }
        if !matches!(command, Command::Scheduled(_)) {
            (self.hand_scene, self.hand_layout) = match command {
                Command::Scene(Some(s)) => (Some(s.name.clone()), s.layout.clone()),
                _ => (None, String::new()),
            };
        }
        if by_hand(command) {
            self.scheduled = None; // a change by hand ends the schedule's lighting
        }
    }

    /// The effect set by hand on every canvas, under the spaces' own effects.
    fn effect_layers(&self) -> Vec<Layer> {
        self.effect.map_or_else(Vec::new, |e| {
            self.space_effects
                .iter()
                .map(|&(id, e)| Layer {
                    space: Some(id),
                    ..Layer::whole(e)
                })
                .chain([Layer::whole(e)])
                .collect()
        })
    }

    /// The saved layout the lighting shown now is drawn on (empty: the one in use).
    pub(super) fn layout(&self) -> &str {
        match &self.scheduled {
            Some((Shown::Layers(_, layout), _)) => layout,
            Some((Shown::Off, _)) => "",
            _ => &self.hand_layout,
        }
    }

    /// The layers on every output to draw, at their brightness (`layers_where`).
    #[cfg(test)]
    pub(super) fn layers(&self) -> Option<(Vec<Layer>, u8)> {
        self.layers_where(|t| t == Target::All)
    }

    /// The layers whose target `keep` takes, at their brightness; none: the device shows its own
    /// colours. The schedule's "off" is drawn as no layers, which is dark.
    pub(super) fn layers_where(&self, keep: impl Fn(Target) -> bool) -> Option<(Vec<Layer>, u8)> {
        let all =
            |l: &[Layer]| -> Vec<Layer> { l.iter().filter(|l| keep(l.target)).copied().collect() };
        let (layers, brightness) = match &self.scheduled {
            _ if !self.on => return None,
            Some((Shown::Off, v)) => return Some((Vec::new(), *v)),
            Some((Shown::Layers(l, _), v)) => (all(l), *v),
            Some((Shown::Own, v)) => (all(&self.hand), *v),
            None => (all(&self.hand), 100),
        };
        let tiles = self.tiles.get(self.layout()).map_or(&[][..], |t| t);
        let layers = shimmer_scenes::on_tiles(&layers, tiles);
        (!layers.is_empty()).then_some((layers, brightness))
    }
}

/// Calibrates one LED in place: takes its channels in the order `channels` names, applies its
/// gamma (tenths, 10 for none), then its white balance and `dim` (brightness times brightness,
/// out of 10,000).
fn calibrate(px: &mut [u8; 3], channels: [u8; 3], gamma: u8, gains: [u8; 3], dim: u32) {
    *px = channels.map(|c| px[usize::from(c.min(2))]);
    for (c, g) in px.iter_mut().zip(gains) {
        let mut v = f32::from(*c);
        if gamma != 10 {
            v = (v / 255.0).powf(f32::from(gamma) / 10.0) * 255.0;
        }
        // rounded once, to the nearest: a dim colour cut down would lose its weaker channels and
        // shift in hue
        *c = (v * (dim * u32::from(g.min(100))) as f32 / 1e6).round() as u8;
    }
}
