//! The network worker, on its own thread: one runs for WLED devices, one for OpenRGB's zones while
//! OpenRGB owns the devices, and one for Windows Dynamic Lighting arrays while Shimmer RGB does
//! (`Through`). WLED packets go out on one UDP socket that never waits for a device, and names
//! are looked up on threads of their own, so one device never holds up another.
//! Each device follows the running effect or scene where its LEDs sit on the canvas, or shows
//! the colours set on it by hand. While the PC sleeps and after Quit nothing is sent, and WLED goes back to its
//! own lighting when its timeout runs out (`docs/hardware/wled.md`).

use super::Follow;
use super::{BLINK, BLINK_STEPS, FRAMES, TEST, frame_gap, identify};
use super::{lamps, openrgb, smart, usb};
use shimmer_api::{Command, Event};
use shimmer_canvas::{Canvas, Samples, Zone};
use shimmer_config::tune::{self, Tuned};
use shimmer_config::{LAMPS, NetworkColours, NetworkLighting, OPENRGB, Running, USB};
use shimmer_devices::providers::wled;
use shimmer_scenes::{Layer, Target};
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::ops::Range;
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// How long after a change the colours set by hand are written to their file.
const SAVE_AFTER: Duration = Duration::from_secs(2);
/// The gap between the dark frames of a paused WLED device, within the 2 s it waits for one.
const DARK: Duration = Duration::from_secs(1);
/// How long the worker waits with nothing to send.
const IDLE: Duration = Duration::from_secs(3600);
/// Once no light changed for `STILL`, frames are drawn every `STILL_GAP` (10 a second, the
/// slowest rate Performance offers) until one changes again.
const STILL: Duration = Duration::from_secs(1);
const STILL_GAP: Duration = Duration::from_millis(100);

/// The address WLED packets are sent from; a simulation stays on this PC.
const FROM: &str = if cfg!(feature = "sim") {
    "127.0.0.1"
} else {
    "0.0.0.0"
};

/// How long another effect takes to blend in.
const BLEND: Duration = Duration::from_millis(400);

/// Test lights: a range of LEDs lit to be found, or values from an LED on; the rest dark.
enum Test {
    Find(Range<usize>),
    Show(usize, Vec<[u8; 3]>),
}

/// One network device and its buffers, sized when its layout arrives.
struct Light {
    number: u8,
    address: String,
    /// Where a WLED device's packets go, once its address is looked up (a name can take seconds,
    /// so the lookup runs on a thread of its own); `None` inside when it was not found.
    to: Arc<OnceLock<Option<SocketAddr>>>,
    /// Whether the UI was told the address was not found.
    told: bool,
    samples: Samples,
    /// Colours set by hand, shown while nothing runs or `fixed` is set.
    chosen: Vec<[u8; 3]>,
    /// Shows `chosen` over the running effect or scene until the next one is chosen.
    fixed: bool,
    gains: Vec<[u8; 3]>,
    channels: Vec<[u8; 3]>,
    gamma: Vec<u8>,
    tuned: Vec<Tuned>,
    /// LEDs blinking for Identify, steps left and when the next step is due.
    blink: Option<(Range<usize>, u8, Instant)>,
    /// What test lights show and when that ends.
    test: Option<(Test, Instant)>,
    /// LEDs per address (fans on a splitter), for the current limit of a header.
    copies: Vec<u8>,
    /// An ARGB header or channel of a board or hub: held to a header's current budget.
    header: bool,
    /// The last effect frame drawn and when, for the flash limit.
    drawn: Vec<[u8; 3]>,
    drawn_at: Instant,
    /// The last frame of the lighting followed before and when it was changed for the present one,
    /// while that blends in.
    before: Vec<[u8; 3]>,
    changed: Option<Instant>,
    scratch: Vec<[u8; 3]>,
    out: Vec<[u8; 3]>,
    /// The frame before, to tell whether anything moves.
    last: Vec<[u8; 3]>,
    failing: bool,
    /// Its frames, counted for Settings, Diagnostics (by address).
    meter: &'static super::Meter,
    /// The layers it follows (on every output or on it alone) at their brightness; none: its
    /// own colours.
    follows: Option<(Vec<Layer>, u8)>,
    /// Its LED places in each saved layout sent (`Command::Layout`), by name (empty: the one in
    /// use), and the layout `samples` was made from.
    layouts: Vec<(String, Vec<[f32; 2]>, Vec<f32>, Vec<Option<Zone>>)>,
    shown_layout: Option<String>,
}

impl Light {
    fn new(number: u8, address: &str) -> Self {
        let to = Arc::new(OnceLock::new());
        if through(address) == Through::Wled {
            let (to, address) = (to.clone(), address.to_string());
            std::thread::spawn(move || to.set(resolve(&address)));
        } else {
            let _ = to.set(None);
        }
        Self {
            number,
            address: address.into(),
            to,
            told: false,
            samples: Samples::new([]),
            chosen: Vec::new(),
            fixed: false,
            gains: Vec::new(),
            channels: Vec::new(),
            gamma: Vec::new(),
            tuned: Vec::new(),
            blink: None,
            test: None,
            copies: Vec::new(),
            header: is_header(address),
            drawn: Vec::new(),
            drawn_at: Instant::now(),
            before: Vec::new(),
            changed: None,
            scratch: Vec::new(),
            last: Vec::new(),
            out: Vec::new(),
            failing: false,
            meter: super::meter(address),
            follows: None,
            layouts: Vec::new(),
            shown_layout: None,
        }
    }

    /// Samples the LEDs where layout `name` puts them (the one in use where it was not sent),
    /// unless they already are.
    fn use_layout(&mut self, name: &str) {
        let i = (self.layouts.iter().position(|l| l.0 == name))
            .or_else(|| self.layouts.iter().position(|l| l.0.is_empty()));
        let Some(i) = i.filter(|&i| self.shown_layout.as_ref() != Some(&self.layouts[i].0)) else {
            return;
        };
        let (name, points, sizes, slices) = self.layouts[i].clone();
        self.set_points(&points, &sizes, &slices);
        self.shown_layout = Some(name);
    }

    /// Sizes every buffer for `points` (one per LED, at most `wled::MAX_LEDS`), each LED averaging
    /// a patch of the radius `sizes` gives it or its zone in `slices`; colours set by hand keep
    /// their LEDs.
    fn set_points(&mut self, points: &[[f32; 2]], sizes: &[f32], slices: &[Option<Zone>]) {
        let points = &points[..points.len().min(wled::MAX_LEDS)];
        let n = points.len();
        self.samples = Samples::zoned(
            points
                .iter()
                .enumerate()
                .map(|(i, p)| (p[0], p[1], sizes.get(i).copied().unwrap_or(0.0))),
            slices,
        );
        self.chosen.resize(n, [0; 3]);
        self.gains.resize(n, [100; 3]);
        self.channels.resize(n, [0, 1, 2]);
        self.gamma.resize(n, 10);
        self.copies.resize(n, 1);
        self.drawn.resize(n, [0; 3]);
        self.before.resize(n, [0; 3]);
        self.scratch.resize(n, [0; 3]);
        self.out.resize(n, [0; 3]);
        (self.blink, self.test) = (None, None);
    }

    /// Follows `next` from now on; other effects than those followed before blend in from the
    /// frame shown last, changed settings of the same ones show at once.
    fn follow(&mut self, next: Option<(Vec<Layer>, u8)>, now: Instant) {
        let effects = |l: &Layer| (l.effect.kind, l.space, l.visible);
        if let (Some((old, _)), Some((new, _))) = (&self.follows, &next)
            && !self.fixed
            && !old.iter().map(effects).eq(new.iter().map(effects))
        {
            self.before.copy_from_slice(&self.drawn);
            self.changed = Some(now);
        }
        self.follows = next;
    }

    /// Fills `out` with what the device shows now, calibrated: the layers drawn under its LEDs
    /// within the flash limit (none: the colours set by hand), an Identify or the LED finder over
    /// them, then colour order, gamma, white balance, brightness and, on a header, the current
    /// limit. Returns the target of an Identify that just ended.
    fn draw(&mut self, t: f64, master: u8, canvas: &mut Canvas, now: Instant) -> Option<[u16; 3]> {
        let brightness = match &self.follows {
            Some((layers, v)) if !self.fixed && !self.out.is_empty() => {
                super::listen(layers);
                shimmer_scenes::draw(
                    layers,
                    t,
                    &self.samples,
                    self.out.len(),
                    canvas,
                    &mut self.scratch,
                    &mut self.out,
                    None,
                );
                for t in &self.tuned {
                    if let Some(zones) = self.out.get_mut(leds(t)) {
                        tune::mix_zones(&t.neighbours, zones, &mut self.scratch);
                    }
                }
                if let Some(at) = self.changed {
                    let p = now.saturating_duration_since(at).as_secs_f32() / BLEND.as_secs_f32();
                    if p >= 1.0 {
                        self.changed = None;
                    } else {
                        let part = (p * 256.0) as i32;
                        for (o, b) in
                            (self.out.iter_mut().flatten()).zip(self.before.iter().flatten())
                        {
                            *o = (i32::from(*b) + (i32::from(*o) - i32::from(*b)) * part / 256)
                                as u8;
                        }
                    }
                }
                let dt = now.saturating_duration_since(self.drawn_at).as_secs_f32();
                shimmer_safety::limit_flashes(&mut self.out, &self.drawn, dt);
                self.drawn.copy_from_slice(&self.out);
                self.drawn_at = now;
                *v
            }
            _ => {
                let n = self.out.len(); // colours kept from the last run wait for the layout
                self.out.copy_from_slice(&self.chosen[..n]);
                100
            }
        };
        let mut ended = None;
        // LEDs lit to be found, as bright whatever their gamma, and those sent values as they are
        let mut found = 0..0;
        let mut shown = false;
        if let Some((leds, steps, next)) = &mut self.blink {
            if *next <= now {
                (*steps, *next) = (steps.saturating_sub(1), *next + BLINK);
            }
            let leds = leds.start.min(self.out.len())..leds.end.min(self.out.len());
            if *steps == 0 {
                ended = Some([u16::from(self.number), leds.start as u16, leds.len() as u16]);
                self.blink = None;
            } else {
                if *steps % 2 == 1 {
                    identify(&mut self.out[leds.clone()]);
                } else {
                    self.out[leds.clone()].fill([0; 3]);
                }
                found = leds;
            }
        }
        match &self.test {
            Some((_, until)) if *until <= now => self.test = None,
            Some((test, _)) => {
                let n = self.out.len();
                self.out.fill([0; 3]);
                match test {
                    Test::Find(leds) => {
                        identify(&mut self.out[leds.start.min(n)..leds.end.min(n)]);
                    }
                    Test::Show(first, values) => {
                        for (o, v) in self.out.iter_mut().skip(*first).zip(values) {
                            *o = *v;
                        }
                        shown = true;
                    }
                }
                found = 0..n;
            }
            None => {}
        }
        let dim = u32::from(brightness.min(100)) * u32::from(master.min(100));
        for (i, (((px, &gain), &ch), &gamma)) in self
            .out
            .iter_mut()
            .zip(&self.gains)
            .zip(&self.channels)
            .zip(&self.gamma)
            .enumerate()
        {
            if shown {
                let most = gain.into_iter().max().unwrap_or(0);
                tune::calibrate(px, [0, 1, 2], None, 10, [most; 3], dim);
                continue;
            }
            let found = found.contains(&i);
            let light = (self.tuned.iter())
                .find(|t| !found && leds(t).contains(&i))
                .and_then(|t| t.light.as_ref());
            let gamma = if found { 10 } else { gamma };
            tune::calibrate(px, ch, light, gamma, gain, dim);
        }
        if self.header {
            shimmer_safety::limit_current(
                &mut self.out,
                &self.copies,
                shimmer_safety::HEADER_BUDGET_MA,
            );
        }
        ended
    }
}

/// The LEDs of a component that was matched to the screen.
fn leds(t: &Tuned) -> Range<usize> {
    usize::from(t.first)..usize::from(t.first) + usize::from(t.count)
}

/// Whether `address` is an ARGB header or channel of a USB board or hub ("usb:VVVV:PPPP:n").
fn is_header(address: &str) -> bool {
    address.starts_with(USB)
        && address
            .rsplit(':')
            .next()
            .is_some_and(|p| p.parse::<u8>().is_ok())
}

/// The first IPv4 address of `address` ("192.168.1.20", "wled-desk.local", either with ":port"),
/// on WLED's port unless one is given; none for an empty address.
fn resolve(address: &str) -> Option<SocketAddr> {
    let address = address.trim();
    if address.is_empty() {
        return None;
    }
    let found = address
        .to_socket_addrs()
        .or_else(|_| (address, wled::PORT).to_socket_addrs())
        .ok()?;
    found
        .into_iter()
        .find(|a| a.is_ipv4() && (cfg!(not(feature = "sim")) || a.ip().is_loopback()))
}

/// The layers device `n` follows: those on every output and those on it alone, the latter drawn
/// over all its LEDs.
fn follows(follow: &Follow, n: u8) -> Option<(Vec<Layer>, u8)> {
    let (layers, v) = follow.layers_where(|t| t == Target::All || t == Target::Header(n))?;
    Some((
        layers
            .into_iter()
            .map(|l| Layer {
                target: Target::All,
                ..l
            })
            .collect(),
        v,
    ))
}

/// Turns every zone of `lights` dark through `link` (a WLED device goes back to its own lighting
/// by itself).
/// Tells the UI when output `l` starts failing (as `problem`) or works again.
fn trouble(l: &mut Light, failing: bool, problem: &str, on_event: &impl Fn(Event)) {
    if failing != l.failing {
        l.failing = failing;
        let problem = if failing { problem } else { "" }.to_string();
        let address = l.address.clone();
        on_event(Event::Trouble { address, problem });
    }
}

fn dark(link: &mut Option<Link>, lights: &[Light], on_event: &impl Fn(Event)) {
    if let Some(k) = link {
        for l in lights {
            k.send(&l.address, &[], on_event);
        }
    }
}

/// Writes the colours set by hand on `lights` into `saved` and its file; devices not in `lights`
/// (turned off) keep theirs.
fn save(path: &Path, saved: &mut NetworkLighting, lights: &[Light], on_event: &impl Fn(Event)) {
    for l in lights {
        let entry = NetworkColours {
            address: l.address.clone(),
            colours: l.chosen.clone(),
            fixed: l.fixed,
        };
        match saved.device.iter_mut().find(|d| d.address == l.address) {
            Some(d) => *d = entry,
            None => saved.device.push(entry),
        }
    }
    if let Err(e) = shimmer_config::save(path, saved) {
        on_event(Event::Problem(format!(
            "Could not save the colours of the network devices.\n{e}"
        )));
    }
}

/// Sets `v` to the first `n` of `from`, the rest `none`.
fn fill<T: Copy>(v: &mut Vec<T>, from: &[T], n: usize, none: T) {
    v.clear();
    v.extend(from.iter().take(n).copied());
    v.resize(n, none);
}

/// How a worker's devices are reached.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Through {
    Wled,
    /// OpenRGB's SDK server, while OpenRGB owns the devices.
    OpenRgb,
    /// Windows Dynamic Lighting, while Shimmer RGB drives the devices itself.
    Lamps,
    /// USB devices driven from protocol files, while Shimmer RGB drives the devices itself.
    Usb,
    /// The makers' own ways to their lights on the network (`shimmer_devices::smart`).
    Smart,
}

/// How the device at `address` is reached.
fn through(address: &str) -> Through {
    if address.starts_with(OPENRGB) {
        Through::OpenRgb
    } else if address.starts_with(LAMPS) {
        Through::Lamps
    } else if address.starts_with(USB) {
        Through::Usb
    } else if shimmer_devices::smart::Maker::of(address).is_some() {
        Through::Smart
    } else {
        Through::Wled
    }
}

/// The link of a worker that does not send to WLED, open while its owner has the devices.
enum Link {
    OpenRgb(openrgb::Link),
    Lamps(lamps::Link),
    Usb(usb::Link),
    Smart(smart::Link),
}

impl Link {
    fn upkeep(&mut self, now: Instant, on_event: &impl Fn(Event)) -> Instant {
        match self {
            Self::OpenRgb(k) => k.upkeep(now, on_event),
            Self::Lamps(k) => k.upkeep(now, on_event),
            Self::Usb(k) => k.upkeep(now, on_event),
            Self::Smart(_) => now + IDLE, // each light's thread sees to it
        }
    }

    fn send(
        &mut self,
        address: &str,
        colours: &[[u8; 3]],
        on_event: &impl Fn(Event),
    ) -> Option<bool> {
        match self {
            Self::OpenRgb(k) => k.send(address, colours, on_event),
            Self::Lamps(k) => k.send(address, colours, on_event),
            Self::Usb(k) => k.send(address, colours, on_event),
            Self::Smart(k) => k.send(address, colours),
        }
    }

    /// Why the last send to `address` failed, for the Devices page.
    fn why(&self, address: &str) -> &'static str {
        match self {
            Self::Smart(k) => k.why(address),
            _ => "Not answering",
        }
    }
}

/// `running` is the saved effect or scene, which the devices follow from the start (`lighting`
/// keeps it); `serves` says which devices the worker streams to.
pub fn run(
    rx: Receiver<super::Job>,
    on_event: impl Fn(Event),
    running: &Path,
    mut master: u8,
    serves: Through,
) {
    // while its owner has the devices (`Command::Owner`); smart lights have none
    let mut link = (serves == Through::Smart).then(|| {
        Link::Smart(smart::Link::new(
            &running.with_file_name(shimmer_config::KEYS),
        ))
    });
    let mut writes = Vec::new(); // `Command::Writes`, kept while the link is closed
    let mut models = Vec::new(); // `Command::Models`, likewise
    let socket = (serves == Through::Wled)
        .then(|| UdpSocket::bind((FROM, 0)).and_then(|s| s.set_nonblocking(true).map(|_| s)));
    if let Some(Err(e)) = &socket {
        on_event(Event::Problem(format!(
            "Network devices are not available.\n{e}"
        )));
    }
    let board = shimmer_config::load::<Running>(running).unwrap_or_default();
    let mut follow = Follow {
        on: true,
        ..Follow::default()
    };
    follow.take(
        &board
            .scene
            .map_or(Command::Effect(board.effect), |s| Command::Scene(Some(s))),
    );
    // colours set by hand, kept 2 s after the last change and at Quit
    let colours_file = running.with_file_name(match serves {
        Through::Wled => "network-lighting.toml",
        Through::OpenRgb => "openrgb-lighting.toml",
        Through::Lamps => "lamps-lighting.toml",
        Through::Usb => "usb-lighting.toml",
        Through::Smart => "smart-lighting.toml",
    });
    let mut saved: NetworkLighting =
        shimmer_config::load_or_default(&colours_file, "the colours set by hand", |p| {
            on_event(Event::Problem(p))
        });
    let mut save_due: Option<Instant> = None;

    let mut lights: Vec<Light> = Vec::new();
    let (mut canvas, mut buf) = (Canvas::default(), [0; wled::PACKET]);
    let (mut paused, mut due, mut pending) = (false, Instant::now() + IDLE, None);
    let (mut frame, mut still_since) = (Instant::now(), None::<Instant>);
    loop {
        let (command, _done) = match super::next(&rx, &mut pending, due, |_, _| false) {
            Err(super::Quit) => break,
            Ok(Some(job)) => job,
            Ok(None) => {
                let now = Instant::now();
                // a wake for upkeep or saving before the frame is due draws nothing
                let early = now < frame;
                if !early {
                    let gap = if paused && serves == Through::Wled {
                        DARK
                    } else if paused || lights.is_empty() {
                        IDLE
                    } else if still_since.is_some_and(|t| now - t >= STILL) {
                        frame_gap().max(STILL_GAP)
                    } else {
                        frame_gap()
                    };
                    frame = next_frame(frame, now, gap);
                }
                due = frame;
                if save_due.is_some_and(|t| t <= now) {
                    save_due = None;
                    save(&colours_file, &mut saved, &lights, &on_event);
                }
                due = save_due.map_or(due, |t| due.min(t));
                if let Some(k) = &mut link {
                    due = due.min(k.upkeep(now, &on_event));
                }
                if early {
                    continue;
                }
                if paused {
                    // a WLED device left without frames goes back to its own lighting
                    for l in lights.iter_mut().filter(|_| serves == Through::Wled) {
                        l.out.fill([0; 3]);
                        if let (Some(Ok(socket)), Some(Some(to))) = (&socket, l.to.get()) {
                            let _ = wled::send_frame(&l.out, &mut buf, |p| {
                                socket.send_to(p, *to).map(drop)
                            });
                        }
                    }
                    continue;
                }
                if lights.iter().any(|l| l.follows.is_some() && !l.fixed) {
                    FRAMES[serves as usize].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                let mut moved = false;
                for l in &mut lights {
                    if let Some((layers, _)) = &l.follows {
                        super::listen(layers);
                    }
                    if let Some(target) =
                        l.draw(shimmer_api::effect_time(), master, &mut canvas, now)
                    {
                        on_event(Event::Identifying { target, on: false });
                    }
                    if l.last != l.out {
                        l.last.clone_from(&l.out);
                        moved = true;
                    }
                    if let Some(k) = &mut link {
                        let sent = k.send(&l.address, &l.out, &on_event);
                        trouble(l, sent == Some(false), k.why(&l.address), &on_event);
                        l.meter.count(sent);
                        continue;
                    }
                    let to = match l.to.get() {
                        Some(None)
                            if !l.told
                                && !l.address.trim().is_empty()
                                && through(&l.address) == Through::Wled =>
                        {
                            l.told = true;
                            trouble(l, true, "Not found at its address", &on_event);
                            on_event(Event::Problem(format!(
                                "Could not find the network device at \"{}\"; check its address on the Devices page.",
                                l.address
                            )));
                            None
                        }
                        found => found.copied().flatten(),
                    };
                    let (Some(Ok(socket)), Some(to)) = (&socket, to) else {
                        continue;
                    };
                    let sent =
                        wled::send_frame(&l.out, &mut buf, |p| socket.send_to(p, to).map(drop));
                    // a full send buffer only drops this frame; anything else is reported once
                    let failed = sent
                        .as_ref()
                        .is_err_and(|e| e.kind() != std::io::ErrorKind::WouldBlock);
                    if failed && !l.failing {
                        on_event(Event::Problem(format!(
                            "Could not send to the network device at \"{}\".\n{}",
                            l.address,
                            sent.as_ref().unwrap_err()
                        )));
                    }
                    trouble(l, failed, "Does not take frames", &on_event);
                    l.meter.count(if failed {
                        Some(false)
                    } else {
                        sent.is_ok().then_some(true)
                    }); // a full buffer held it back
                }
                if moved {
                    still_since = None;
                } else {
                    still_since.get_or_insert(now);
                }
                continue;
            }
        };
        let light = |lights: &mut Vec<Light>, n: u8| lights.iter_mut().position(|l| l.number == n);
        match command {
            Command::Network(mut list) => {
                list.retain(|(_, a)| through(a) == serves);
                // a device turned off goes dark before it is let go
                if let Some(k) = &mut link {
                    for l in lights
                        .iter()
                        .filter(|l| !list.iter().any(|(n, _)| *n == l.number))
                    {
                        if let Link::Smart(k) = k {
                            k.release(&l.address); // back to what it showed before
                            continue;
                        }
                        k.send(&l.address, &[], &on_event);
                        if let Link::Usb(k) = k {
                            k.release(&l.address);
                        }
                    }
                }
                for l in lights
                    .iter_mut()
                    .filter(|l| !list.iter().any(|(n, _)| *n == l.number))
                {
                    trouble(l, false, "", &on_event);
                }
                lights.retain(|l| list.iter().any(|(n, _)| *n == l.number));
                for (n, address) in &list {
                    match light(&mut lights, *n) {
                        None => {
                            let mut l = Light::new(*n, address);
                            if let Some(s) = saved.device.iter().find(|d| d.address == *address) {
                                (l.chosen, l.fixed) = (s.colours.clone(), s.fixed);
                            }
                            lights.push(l);
                        }
                        Some(i) if lights[i].address != *address => {
                            trouble(&mut lights[i], false, "", &on_event);
                            if let Some(Link::Smart(k)) = &mut link {
                                k.release(&lights[i].address);
                            }
                            let fresh = Light::new(*n, address);
                            (
                                lights[i].to,
                                lights[i].address,
                                lights[i].failing,
                                lights[i].told,
                                lights[i].meter,
                            ) = (fresh.to, fresh.address, false, false, fresh.meter);
                        }
                        Some(_) => {}
                    }
                }
            }
            Command::Layout {
                header,
                layout,
                points,
                sizes,
                slices,
            } => {
                if let Some(l) = light(&mut lights, header).map(|i| &mut lights[i]) {
                    if l.shown_layout.as_ref() == Some(&layout) {
                        l.shown_layout = None; // its places changed: sample them again
                    }
                    l.layouts.retain(|s| s.0 != layout);
                    l.layouts.push((layout, points, sizes, slices));
                    l.use_layout(follow.layout());
                }
            }
            Command::Balance {
                header,
                gains,
                channels,
                gamma,
                copies,
                tuned,
            } => {
                if let Some(l) = light(&mut lights, header).map(|i| &mut lights[i]) {
                    let n = l.out.len();
                    fill(&mut l.copies, &copies, n, 1);
                    fill(&mut l.gains, &gains, n, [100; 3]);
                    fill(&mut l.channels, &channels, n, [0, 1, 2]);
                    fill(&mut l.gamma, &gamma, n, 10);
                    l.tuned = tuned;
                }
            }
            Command::Colour {
                header,
                first,
                count,
                rgb,
            } if lights.iter().any(|l| l.number == header) => {
                if let Some(l) = light(&mut lights, header).map(|i| &mut lights[i]) {
                    let n = l.chosen.len();
                    let from = usize::from(first).min(n);
                    l.chosen[from..(from + usize::from(count)).min(n)].fill(rgb);
                    l.fixed = true;
                    save_due = Some(Instant::now() + SAVE_AFTER);
                }
            }
            // a colour on an output of another worker leaves these as they are
            Command::Colour { .. } => {}
            Command::Identify {
                header,
                first,
                count,
            } => {
                if let Some(l) = light(&mut lights, header).map(|i| &mut lights[i]) {
                    let leds = usize::from(first)..usize::from(first) + usize::from(count);
                    l.blink = Some((leds, BLINK_STEPS, Instant::now()));
                    on_event(Event::Identifying {
                        target: [u16::from(header), first, count],
                        on: true,
                    });
                }
            }
            Command::StopIdentify {
                header,
                first,
                count,
            } => {
                if let Some(l) = light(&mut lights, header).map(|i| &mut lights[i]) {
                    l.blink = None;
                    on_event(Event::Identifying {
                        target: [u16::from(header), first, count],
                        on: false,
                    });
                }
            }
            Command::LightFrom { header, first } => {
                if let Some(l) = light(&mut lights, header).map(|i| &mut lights[i]) {
                    l.test = Some((
                        Test::Find(usize::from(first)..usize::MAX),
                        Instant::now() + TEST,
                    ));
                }
            }
            Command::LightOne { header, index } => {
                if let Some(l) = light(&mut lights, header).map(|i| &mut lights[i]) {
                    let i = usize::from(index);
                    l.test = Some((Test::Find(i..i + 1), Instant::now() + TEST));
                }
            }
            Command::Show {
                header,
                first,
                values,
            } => {
                if let Some(l) = light(&mut lights, header).map(|i| &mut lights[i]) {
                    l.test = Some((Test::Show(first.into(), values), Instant::now() + TEST));
                }
            }
            Command::Writes(keys) => {
                if let Some(Link::Usb(k)) = &mut link {
                    k.writes.clone_from(&keys);
                }
                writes = keys;
            }
            Command::Slash { key, setting } => {
                use shimmer_api::SlashSetting as S;
                use shimmer_devices::vendors::asus_laptop::Kept;
                if let Some(Link::Usb(k)) = &mut link {
                    k.slash(
                        key,
                        match setting {
                            S::Battery(on) => Kept::Battery(on),
                            S::Lid(on) => Kept::Lid(on),
                            S::Dim {
                                on,
                                level,
                                switched,
                            } => Kept::Dim {
                                on,
                                level,
                                switched,
                            },
                        },
                    );
                }
            }
            Command::Models(chosen) => {
                if let Some(Link::Usb(k)) = &mut link {
                    k.set_models(chosen.clone());
                }
                models = chosen;
            }
            Command::EndTest => lights.iter_mut().for_each(|l| l.test = None),
            Command::Pause => {
                paused = true;
                dark(&mut link, &lights, &on_event);
            }
            Command::Resume => paused = false,
            Command::Owner(owner) => {
                let ours = match serves {
                    Through::OpenRgb => owner.as_deref() == Some("openrgb"),
                    Through::Lamps | Through::Usb => owner.is_none(),
                    Through::Wled => false,
                    Through::Smart => continue,
                };
                if ours && link.is_none() {
                    link = Some(match serves {
                        Through::OpenRgb => Link::OpenRgb(openrgb::Link::new(&on_event)),
                        Through::Usb => {
                            let mut k = usb::Link::new(&on_event, writes.clone());
                            k.set_models(models.clone());
                            Link::Usb(k)
                        }
                        _ => Link::Lamps(lamps::Link::new(&on_event)),
                    });
                } else if !ours && link.is_some() {
                    dark(&mut link, &lights, &on_event);
                    link = None;
                }
            }
            Command::Brightness(v) => master = v,
            command => {
                if matches!(command, Command::AllOff) {
                    lights.iter_mut().for_each(|l| l.chosen.fill([0; 3]));
                }
                if matches!(
                    command,
                    Command::Effect(_) | Command::Scene(_) | Command::AllOff
                ) {
                    lights.iter_mut().for_each(|l| l.fixed = false);
                    save_due = Some(Instant::now() + SAVE_AFTER);
                }
                follow.take(&command);
            }
        }
        for l in &mut lights {
            l.follow(follows(&follow, l.number), Instant::now());
            l.use_layout(follow.layout());
        }
        // a command shows its result at once and starts the frame schedule from now
        (due, frame, still_since) = (Instant::now(), Instant::now(), None);
    }
    if save_due.is_some() {
        save(&colours_file, &mut saved, &lights, &on_event);
    }
    // quitting: a smart light goes back to what it showed, any other device dark
    if serves != Through::Smart {
        dark(&mut link, &lights, &on_event);
    }
}

/// When the frame after one due at `frame` is due, drawn at `now`: a gap after it, so a wait
/// that ends late (Windows ends waits in steps of about 15.6 ms) does not lower the frame rate,
/// or a gap after `now` when a whole gap was missed.
fn next_frame(frame: Instant, now: Instant, gap: Duration) -> Instant {
    if frame + gap > now {
        frame + gap
    } else {
        now + gap
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn frames_keep_their_schedule_when_waits_end_late() {
        use std::time::{Duration, Instant};
        let (gap, t0) = (Duration::from_millis(25), Instant::now());
        let ms = |n| t0 + Duration::from_millis(n);
        // waits end on 15.6 ms steps: the schedule stays 25 ms apart
        assert_eq!(super::next_frame(ms(25), ms(31), gap), ms(50));
        assert_eq!(super::next_frame(ms(50), ms(62), gap), ms(75));
        // a whole gap missed: the next frame is a gap from now, not a burst to catch up
        assert_eq!(super::next_frame(ms(0), ms(100), gap), ms(125));
    }

    use super::*;
    use shimmer_api::{Effect, Kind};

    #[test]
    fn an_address_is_looked_up_beside_the_worker() {
        let l = Light::new(4, "127.0.0.1");
        let found = (0..100).find_map(|_| {
            l.to.get().copied().or_else(|| {
                std::thread::sleep(Duration::from_millis(10));
                None
            })
        });
        assert_eq!(
            found,
            Some(Some(SocketAddr::from(([127, 0, 0, 1], wled::PORT))))
        );
        assert_eq!(
            Light::new(5, "openrgb:Board/Z").to.get(),
            Some(&None),
            "only WLED addresses are looked up"
        );
    }

    #[test]
    fn a_light_follows_the_effect_or_its_fixed_colour_calibrated_and_blinks_for_identify() {
        let mut l = Light::new(4, "");
        l.set_points(&[[10.0, 10.0], [20.0, 10.0]], &[], &[]);
        let red = Effect {
            colour: [200, 0, 0],
            ..Kind::Solid.defaults()
        };
        l.follows = Some((vec![Layer::whole(red)], 50));
        let (mut canvas, now) = (Canvas::default(), Instant::now());
        l.draw(0.0, 100, &mut canvas, now);
        assert!(l.out[0][0] < 10, "from dark no faster than the flash limit");
        l.draw(0.0, 100, &mut canvas, now + Duration::from_secs(1));
        assert_eq!(
            l.out,
            vec![[100, 0, 0]; 2],
            "the effect at the schedule's brightness"
        );
        (l.chosen, l.fixed, l.channels) = (
            vec![[0, 0, 255], [10, 20, 30]],
            true,
            vec![[0, 1, 2], [1, 0, 2]],
        );
        l.draw(0.0, 100, &mut canvas, now);
        assert_eq!(
            l.out,
            vec![[0, 0, 255], [20, 10, 30]],
            "fixed colours over the effect, LED 1 in GRB"
        );
        l.blink = Some((0..1, 2, now));
        l.follows = None;
        l.draw(0.0, 100, &mut canvas, now);
        assert_eq!(l.out[0], [48, 48, 48], "one LED: white");
        assert_eq!(
            l.draw(0.0, 100, &mut canvas, now + BLINK),
            Some([4, 0, 1]),
            "Identify ended"
        );
        assert_eq!(l.out[0], [0, 0, 255], "back to its colour");
    }

    #[test]
    fn another_effect_blends_in_and_a_changed_setting_shows_at_once() {
        let mut l = Light::new(4, "");
        l.set_points(&[[10.0, 10.0]], &[], &[]);
        let layers = |kind: Kind, colour| {
            let e = Effect {
                colour,
                ..kind.defaults()
            };
            Some((vec![Layer::whole(e)], 100))
        };
        let (mut canvas, start) = (Canvas::default(), Instant::now());
        let at = |ms| start + Duration::from_millis(ms);
        l.follow(layers(Kind::Solid, [200, 0, 0]), start);
        l.draw(0.0, 100, &mut canvas, at(1000));
        assert_eq!(l.out[0], [200, 0, 0]);
        l.follow(layers(Kind::Solid, [180, 0, 0]), at(1000));
        l.draw(0.0, 100, &mut canvas, at(1100));
        assert_eq!(l.out[0], [180, 0, 0], "the same effect");
        l.follow(Some((Vec::new(), 100)), at(2000));
        l.draw(0.0, 100, &mut canvas, at(2200));
        assert_eq!(l.out[0], [90, 0, 0], "half way");
        l.draw(0.0, 100, &mut canvas, at(2400));
        assert_eq!(l.out[0], [0, 0, 0]);
    }

    #[test]
    fn a_device_follows_layers_on_every_output_and_on_it_alone() {
        let wave = Kind::RainbowWave.defaults();
        let on = |target| Layer {
            target,
            ..Layer::whole(wave)
        };
        let mut f = Follow {
            on: true,
            ..Follow::default()
        };
        f.take(&Command::Scene(Some(shimmer_scenes::Scene {
            name: "s".into(),
            layer: vec![
                on(Target::Header(4)),
                on(Target::Header(1)),
                Layer::whole(wave),
            ],
            ..Default::default()
        })));
        assert_eq!(
            follows(&f, 4),
            Some((vec![Layer::whole(wave); 2], 100)),
            "its own layer, drawn over it all, and the one on every output"
        );
        assert_eq!(follows(&f, 5), Some((vec![Layer::whole(wave)], 100)));
    }

    #[test]
    fn the_setup_and_the_stream_agree_on_the_led_limit() {
        assert_eq!(
            wled::MAX_LEDS,
            usize::from(shimmer_config::MAX_NETWORK_LEDS)
        );
    }

    #[test]
    fn colours_set_by_hand_are_kept_and_devices_turned_off_keep_theirs() {
        let path = std::env::temp_dir().join(format!(
            "shimmer-network-lighting-{}.toml",
            std::process::id()
        ));
        let gone = NetworkColours {
            address: "10.0.0.9".into(),
            colours: vec![[1, 2, 3]],
            fixed: true,
        };
        let mut saved = NetworkLighting {
            device: vec![gone.clone()],
        };
        let mut l = Light::new(4, "");
        (l.address, l.chosen, l.fixed) = ("lamparray:1234:5678".into(), vec![[9, 0, 0]; 2], true);
        save(&path, &mut saved, &[l], &|e| panic!("{e:?}"));
        let back = shimmer_config::load::<NetworkLighting>(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            back.device,
            vec![
                gone,
                NetworkColours {
                    address: "lamparray:1234:5678".into(),
                    colours: vec![[9, 0, 0]; 2],
                    fixed: true
                }
            ]
        );
        let mut l = Light::new(4, "");
        l.chosen = back.device[1].colours.clone();
        l.draw(0.0, 100, &mut Canvas::default(), Instant::now()); // before its layout: nothing to show yet
        l.set_points(&[[0.0, 0.0]; 3], &[], &[]);
        assert_eq!(
            l.chosen,
            vec![[9, 0, 0], [9, 0, 0], [0, 0, 0]],
            "kept colours fill the LEDs they had"
        );
    }

    #[test]
    fn addresses_resolve_to_ipv4_on_the_wled_port() {
        assert_eq!(
            resolve("192.168.1.20"),
            Some(SocketAddr::from(([192, 168, 1, 20], wled::PORT)))
        );
        assert_eq!(
            resolve("192.168.1.20:4048"),
            Some(SocketAddr::from(([192, 168, 1, 20], 4048)))
        );
        assert_eq!(resolve(""), None);
    }
}
