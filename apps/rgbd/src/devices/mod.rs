//! Device workers: one thread and command queue per device controller, so no device waits for
//! another.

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

/// Lights LEDs for Identify and the LED finder: first white, last red, the rest blue.
fn identify(leds: &mut [[u8; 3]]) {
    leds.fill([0, 0, 48]);
    if let Some(last) = leds.last_mut() {
        *last = [48, 0, 0];
    }
    if let Some(first) = leds.first_mut() {
        *first = [48, 48, 48];
    }
}
/// Identify: on and off every half second for 8 s.
const BLINK: Duration = Duration::from_millis(500);
const BLINK_STEPS: u8 = 16;
/// How long test lights stay after the last command.
const TEST: Duration = Duration::from_secs(10);
/// The longest a system wait ends late: one timer tick.
const TICK: Duration = Duration::from_millis(17);
/// The default gap between effect frames, about 30 FPS.
const FRAME: Duration = Duration::from_millis(33);
/// Milliseconds between effect frames.
static GAP_MS: AtomicU32 = AtomicU32::new(FRAME.as_millis() as u32);

/// Sets the effect frame rate, clamped to 10 to 60 a second, and returns it.
pub fn set_frame_rate(fps: u8) -> u8 {
    let fps = fps.clamp(10, 60);
    GAP_MS.store(1000 / u32::from(fps), Relaxed);
    fps
}

pub fn frame_gap() -> Duration {
    Duration::from_millis(GAP_MS.load(Relaxed).into())
}

/// Effect frames each network worker drew since `take_frames`.
static FRAMES: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];

/// Effect frames since the last call, from the worker that drew the most.
pub fn take_frames() -> u32 {
    FRAMES.iter().map(|f| f.swap(0, Relaxed)).max().unwrap_or(0)
}

/// Effect frames of one device: drawn, shown (sent or unchanged) and failed. The rest were held
/// back by the device's pace.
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

/// The meter of the output at address `name`, one per name, kept for the process's life.
pub fn meter(name: &str) -> &'static Meter {
    let mut all = METERS.lock().unwrap();
    if let Some((_, m)) = all.iter().find(|(n, _)| n == name) {
        return m;
    }
    let m: &'static Meter = Box::leak(Box::default());
    all.push((name.to_string(), m));
    m
}

/// Each meter's counts since the last call (drawn, shown, failed), without idle devices.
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

/// A command, with a token the worker drops once it is carried out.
pub type Job = (Command, Option<Sender<()>>);

/// The daemon is quitting: every sender is gone.
pub struct Quit;

/// Whether a command goes only to the network workers.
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
        | Command::LightOne { header, .. }
        | Command::Show { header, .. } => net(header),
        _ => false,
    }
}

/// Whether a command changes the lighting by hand, which holds the schedule.
pub fn by_hand(command: &Command) -> bool {
    matches!(
        command,
        Command::Colour { .. } | Command::AllOff | Command::Effect(_) | Command::Scene(_)
    )
}

/// The next command, or `None` once `due` passes. Of queued commands that replace each other
/// (`same`), only the newest is returned; the first other one waits in `pending`.
fn next(
    rx: &Receiver<Job>,
    pending: &mut Option<Job>,
    due: Instant,
    same: fn(&Command, &Command) -> bool,
) -> Result<Option<Job>, Quit> {
    let mut job = match pending.take() {
        Some(j) => j,
        // a channel wait ends up to a tick late, so the last tick before `due` is slept precisely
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

/// Keeps the inputs running that the visible layers follow.
fn listen(layers: &[shimmer_scenes::Layer]) {
    use shimmer_scenes::Follows;
    let shown = || layers.iter().filter(|l| l.visible).map(|l| l.effect.kind);
    let follows = |f: Follows| layers.iter().any(|l| l.visible && l.follows == f);
    // the inputs the visible user effects read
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
    let sees = |remote| {
        let mut all = layers.iter().filter(|l| l.visible);
        all.any(|l| l.effect.kind.sees() && l.effect.sees_remote() == remote)
    };
    if sees(false) || user & shimmer_api::source::SCREEN != 0 {
        shimmer_inputs::screen::want();
    }
    if sees(true) {
        shimmer_inputs::remote_picture::want();
    }
    if user_games
        || shown().any(|k| {
            matches!(
                k,
                shimmer_api::Kind::CounterStrike | shimmer_api::Kind::Dota2
            )
        })
    {
        shimmer_inputs::game_state::want();
    }
    if shown().any(|k| k == shimmer_api::Kind::Typing) {
        shimmer_inputs::keys::want();
    }
    if user_games || shown().any(|k| k == shimmer_api::Kind::Forza) {
        shimmer_inputs::forza::want();
    }
    // user effects have no flight input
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

/// The lighting a device follows: what was set by hand and the schedule's over it.
#[derive(Default)]
pub(super) struct Follow {
    pub(super) on: bool,
    hand: Vec<Layer>,
    /// The effect set by hand, and the spaces that run their own in the layout in use.
    effect: Option<shimmer_api::Effect>,
    space_effects: Vec<(u16, shimmer_api::Effect)>,
    /// Each saved layout's canvas tiles by name (empty: the one in use).
    tiles: std::collections::HashMap<String, Vec<(u16, [f32; 4])>>,
    /// The name of the scene `hand` comes from.
    hand_scene: Option<String>,
    /// The saved layout of that scene (empty: the one in use).
    hand_layout: String,
    scheduled: Option<(Shown, u8)>,
}

impl Follow {
    /// Takes in a change to the lighting.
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
            // editing or deleting the scene set by hand does not end the schedule's lighting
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
            self.scheduled = None;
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

    /// The saved layout of the lighting shown (empty: the one in use).
    pub(super) fn layout(&self) -> &str {
        match &self.scheduled {
            Some((Shown::Layers(_, layout), _)) => layout,
            Some((Shown::Off, _)) => "",
            _ => &self.hand_layout,
        }
    }

    /// The layers on every output, with their brightness.
    #[cfg(test)]
    pub(super) fn layers(&self) -> Option<(Vec<Layer>, u8)> {
        self.layers_where(|t| t == Target::All)
    }

    /// The layers whose target passes `keep`, with their brightness; `None` shows the device's own
    /// colours. "Off" gives no layers, which is dark.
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
