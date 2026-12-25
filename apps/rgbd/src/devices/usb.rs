//! USB devices driven from protocol files (`shimmer_devices::protocols`), and boards and hubs with
//! lighting channels (ASUS Aura USB, Gigabyte RGB Fusion 2, MSI Mystic Light, ASRock Polychrome,
//! NZXT, Corsair Lighting Node, Lian Li), plus Corsair RAM over the SMBus while RAM lighting is on (one board, a
//! stick per output), used while Shimmer RGB drives the devices itself. The link lists the matching
//! devices plugged in every few seconds and gives each device it sends to a thread of its own, so
//! a slow or unplugged device never holds up another. Each lighting channel of a board or hub
//! (its own LEDs, each ARGB header or channel) is an output of its own, all sent through its one
//! thread. A device is reached only once an output of it is turned on, and is sent its frame
//! when the colours change, at least every second while lit.

use shimmer_api::Event;
use shimmer_devices::protocols::{self, Driven};
use shimmer_devices::providers::lamparray;
use shimmer_devices::vendors::{
    asrock, asus::board as aura, asus::mouse, asus_laptop as laptop, corsair, gigabyte_fusion2,
    lianli, msi, nzxt,
};
use shimmer_transport::{Hid, HidInfo};
use std::io;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Time between looks for added or removed devices.
const RELIST: Duration = Duration::from_secs(10);
/// A frame that did not change is sent again after this long.
const REFRESH: Duration = Duration::from_secs(1);
/// Wait before opening a device again after it failed the first time.
const RETRY: Duration = Duration::from_secs(5);
/// The longest wait between starts of a device that keeps failing.
const RETRY_MAX: Duration = Duration::from_secs(160);

/// The wait before the next start of a device whose thread started `fails` times in a row
/// without showing a frame.
fn retry_after(fails: u32) -> Duration {
    (RETRY * 2u32.pow(fails.min(5))).min(RETRY_MAX)
}
/// HID usage page of Windows Dynamic Lighting: such devices are left to Windows.
const LIGHTING_PAGE: u16 = 0x59;
/// Least time between RAM frames (about 12 a second).
const RAM_FRAME_MS: u64 = 80;
/// Spacing of LEDs laid out on a grid, in mm.
const PITCH: f32 = 19.0;

/// Set when the PC wakes: the ROG Omni receiver is asked again which devices are paired.
static WOKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Called when the PC wakes.
pub fn woke() {
    WOKE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// What a device thread and the link share.
#[derive(Default)]
struct Mail {
    /// The colours of each channel (one on a device driven from a protocol file).
    colours: Vec<Vec<[u8; 3]>>,
    /// Which channels hold colours the thread has not taken yet.
    fresh: Vec<bool>,
    quit: bool,
    /// The last frame's result, and a failure not reported yet.
    sent: Option<bool>,
    error: Option<String>,
    done: bool,
    /// Whether the device writes its memory (`Command::Writes`).
    write: bool,
    /// Settings a Slash bar keeps, sent before the next frame (`Command::Slash`).
    once: Vec<laptop::Kept>,
    /// The device answered again after it did not (a wireless one woke).
    woke: bool,
}

type Shared = Arc<(Mutex<Mail>, Condvar)>;

struct Worker {
    key: String,
    mail: Shared,
    thread: Option<JoinHandle<()>>,
    /// When a failed device may be opened again.
    retry: Instant,
    /// Times in a row its thread started without a frame shown since: each doubles the wait
    /// before the next start, up to `RETRY_MAX`.
    fails: u32,
    /// Whether its failure was reported (once per device).
    told: bool,
    /// The protocol entry its thread drives (none for a board).
    driven: Option<&'static Driven>,
}

/// How a board is driven.
enum Family {
    /// An ASRock Polychrome USB board, with the zones it reported.
    Asrock(asrock::Layout),
    /// An ASUS Aura USB controller, with the channels it reported.
    Aura(aura::Layout),
    /// An MSI Mystic Light board, from the board table, and how it takes colours.
    Msi(msi::Board, msi::Mode),
    /// An NZXT controller with this many ARGB channels.
    Nzxt(u8),
    /// A Corsair hub with this many ARGB channels.
    Corsair(u8),
    /// A Gigabyte RGB Fusion 2 board: its zones, each header's colour order and LED limit.
    Fusion2 {
        zones: &'static [gigabyte_fusion2::Zone],
        orders: [Option<[usize; 3]>; 6],
        limits: [u16; 6],
    },
    /// A Lian Li fan hub (four channels) or Strimer (24-pin cable, then GPU cable).
    LianLi(lianli::Kind),
    /// RAM lighting modules on the SMBus.
    Ram(Arc<super::smbus::Ram>),
    /// A hub a protocol file drives, its channels set up by the user.
    Hub(&'static Driven),
    /// Lighting built into an ASUS laptop (keyboard, Slash, Matrix, rear light, dock).
    Laptop(laptop::Layout),
    /// The keyboard paired to a ROG Omni receiver, lit in one colour on its own channel.
    OmniKeyboard,
    /// Could not be read; not read again until it is plugged in again.
    Unread,
}

/// A motherboard or ARGB controller with channels of its own, read once when it was found.
pub(super) struct Board {
    vid: u16,
    pid: u16,
    name: &'static str,
    family: Family,
    /// Each channel's LEDs when fixed on the board, 0 for a header the user sets up.
    fixed: Vec<u16>,
}

/// The motherboard's product name the firmware gives (empty when unread), read once.
fn motherboard() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        shimmer_platform::firmware()
            .map(|f| f.board)
            .unwrap_or_default()
    })
}

/// The laptop's model as the firmware names it, read once.
fn model() -> &'static laptop::Model {
    static MODEL: OnceLock<laptop::Model> = OnceLock::new();
    MODEL.get_or_init(|| {
        shimmer_platform::firmware()
            .map(|f| laptop::Model::new(&f.product, &f.board))
            .unwrap_or_default()
    })
}

/// The name of the board `h` is a collection of, when one is driven here.
fn board_name(h: &HidInfo) -> Option<&'static str> {
    if let Some(name) = laptop::product(h.vid, h.pid, model()) {
        return Some(name);
    }
    if let Some((name, _)) = aura::product(h.vid, h.pid, h.usage_page, h.usage) {
        return Some(name);
    }
    msi::board(h.vid, h.pid, motherboard())
        .filter(|_| (h.usage_page, h.usage) == (msi::PAGE, msi::USAGE))
        .map(|_| "MSI Mystic Light motherboard")
        .or_else(|| nzxt::product(h.vid, h.pid).map(|p| p.0))
        .or_else(|| corsair::product(h.vid, h.pid).map(|p| p.0))
        .or_else(|| {
            ((h.vid, h.pid) == (asrock::VID, asrock::PID))
                .then_some("ASRock Polychrome motherboard")
        })
        .or_else(|| {
            (h.vid == gigabyte_fusion2::VID
                && gigabyte_fusion2::PIDS.contains(&h.pid)
                && (h.usage_page, h.usage)
                    == (gigabyte_fusion2::USAGE_PAGE, gigabyte_fusion2::USAGE))
                .then_some("Gigabyte RGB Fusion motherboard")
        })
        .or_else(|| {
            lianli::product(h.vid, h.pid)
                .filter(|_| h.interface == lianli::INTERFACE)
                .map(|p| p.0)
        })
        .or_else(|| hub(h).map(|d| d.name))
}

/// The hub a protocol file drives through collection `h`.
fn hub(h: &HidInfo) -> Option<&'static Driven> {
    protocols::driven(h.vid, h.pid)
        .iter()
        .find(|d| d.protocol.channels > 0 && fits(d, h))
}

impl Board {
    /// Opens the board of `h` and reads what it needs to be driven.
    fn read(h: &HidInfo, name: &'static str, on_event: &impl Fn(Event)) -> Self {
        let open = |page, usage| shimmer_transport::open_hid_match(h.vid, h.pid, None, page, usage);
        let family = match aura::product(h.vid, h.pid, h.usage_page, h.usage) {
            _ if laptop::product(h.vid, h.pid, model()).is_some() => {
                Ok(Family::Laptop(read_laptop(h.pid)))
            }
            Some((_, kind)) => {
                let (page, usage) = aura::collection(h.pid);
                open(page, usage)
                    .and_then(|mut dev| aura::read_layout(&mut dev, h.pid, kind, motherboard()))
                    .map(Family::Aura)
            }
            None if let Some((_, n)) = nzxt::product(h.vid, h.pid) => open(None, None)
                .and_then(|mut dev| nzxt::channels(&mut dev, h.pid, n))
                .map(Family::Nzxt),
            None if let Some((_, n)) = corsair::product(h.vid, h.pid) => Ok(Family::Corsair(n)),
            None if let Some((_, k)) = lianli::product(h.vid, h.pid) => Ok(Family::LianLi(k)),
            None if let Some(d) = hub(h) => Ok(Family::Hub(d)),
            None if h.vid == gigabyte_fusion2::VID => open(
                Some(gigabyte_fusion2::USAGE_PAGE),
                Some(gigabyte_fusion2::USAGE),
            )
            .and_then(|dev| gigabyte_fusion2::Fusion2::new(dev, h.pid).info())
            .map(|info| Family::Fusion2 {
                zones: gigabyte_fusion2::zones(h.pid, info.device_num, motherboard()),
                orders: info.channel_order,
                limits: info
                    .led_count_codes
                    .map(|c| 32 << [0, 1, 3, 4, 5][usize::from(c.min(4))]),
            }),
            None if h.vid == asrock::VID => open(None, None)
                .and_then(|mut dev| asrock::read_layout(&mut dev, motherboard()))
                .map(Family::Asrock),
            None => {
                let m = msi::board(h.vid, h.pid, motherboard()).expect("an MSI board");
                open(Some(msi::PAGE), Some(msi::USAGE))
                    .and_then(|mut dev| msi::probe(&mut dev, &m))
                    .map(|mode| Family::Msi(m, mode))
            }
        }
        .unwrap_or_else(|e| {
            on_event(Event::Problem(format!("Could not read {name}.\n{e}")));
            Family::Unread
        });
        let fixed = match &family {
            Family::Aura(l) => l.channels.iter().map(|c| c.fixed.into()).collect(),
            Family::Msi(m, mode) => msi::channels(m, *mode),
            Family::Nzxt(_) if !nzxt::parts(h.pid).is_empty() => {
                nzxt::parts(h.pid).iter().map(|p| p.0).collect()
            }
            Family::Nzxt(n) => vec![0; usize::from(*n)],
            Family::Corsair(n) => corsair::fixed(h.pid, *n),
            Family::LianLi(lianli::Kind::Strimer) => vec![lianli::STRIMER_24_PIN as u16, 0],
            Family::LianLi(_) => vec![0; 4],
            Family::Hub(d) => vec![0; d.protocol.channels.into()],
            Family::Laptop(l) => l.outputs.iter().map(|o| o.leds).collect(),
            Family::OmniKeyboard => vec![1],
            Family::Asrock(l) => std::iter::once(l.board_leds() as u16)
                .filter(|&n| n > 0)
                .chain(l.argb.iter().filter(|&&on| on).map(|_| 0))
                .collect(),
            Family::Ram(r) => r.modules.iter().map(|m| m.leds).collect(),
            Family::Fusion2 { zones, .. } => zones.iter().map(|z| u16::from(!z.argb)).collect(),
            Family::Unread => Vec::new(),
        };
        Self {
            vid: h.vid,
            pid: h.pid,
            name,
            family,
            fixed,
        }
    }

    fn key(&self) -> String {
        format!("{:04X}:{:04X}", self.vid, self.pid)
    }

    /// The protocol file of a hub.
    fn hub(&self) -> Option<&'static Driven> {
        match self.family {
            Family::Hub(d) => Some(d),
            _ => None,
        }
    }

    /// Each channel's output: key ("VVVV:PPPP:board" for the board's own LEDs, "VVVV:PPPP:n"
    /// for ARGB header n, "VVVV:PPPP:ring" for a named part, "0000:0001:stickN" for RAM), name and LEDs (0 for a header, set
    /// up by the user).
    fn outputs(&self) -> impl Iterator<Item = (String, String, u16)> + '_ {
        let mut header = 0;
        let named = |ch: usize| match &self.family {
            Family::Nzxt(_) => nzxt::parts(self.pid)
                .get(ch)
                .filter(|p| !p.1.is_empty())
                .map(|p| (p.1.to_string(), format!("{}, {}", self.name, p.1))),
            Family::Aura(l) => l
                .channels
                .get(ch)
                .filter(|c| c.fixed == aura::POLYMO_LEDS && c.direct == 0)
                .map(|_| ("polymo".to_string(), format!("{}, Polymo panel", self.name))),
            Family::Fusion2 { zones, .. } => zones.get(ch).filter(|z| !z.argb).map(|z| {
                (
                    format!("zone{}", z.led + 1),
                    format!("{}, {}", self.name, z.name),
                )
            }),
            Family::Laptop(l) => l.outputs.get(ch).map(|o| {
                let name = match l.outputs.len() {
                    1 => self.name.to_string(),
                    _ => format!("{}, {}", self.name, o.name),
                };
                (o.key.to_string(), name)
            }),
            Family::Ram(r) => r.modules.get(ch).map(|m| {
                (
                    format!("stick{}", ch + 1),
                    format!("{}, stick {}", m.name, ch + 1),
                )
            }),
            _ => None,
        };
        self.fixed.iter().enumerate().map(move |(ch, &fixed)| {
            let (part, name) = if let Some(named) = named(ch) {
                named
            } else if fixed > 0 {
                ("board".to_string(), self.name.to_string())
            } else {
                header += 1;
                let name = match self.family {
                    Family::LianLi(lianli::Kind::Strimer) => format!("{}, GPU cable", self.name),
                    Family::Nzxt(_) | Family::Corsair(_) | Family::LianLi(_) => {
                        format!("{}, channel {header}", self.name)
                    }
                    _ => format!("{}, header {header}", self.name),
                };
                (header.to_string(), name)
            };
            (format!("{}:{part}", self.key()), name, fixed)
        })
    }

    /// The places of output `ch`'s LEDs in mm, where the board knows them (empty: a strip).
    fn spots(&self, ch: usize) -> Vec<[f32; 2]> {
        match &self.family {
            Family::Laptop(l) => l
                .outputs
                .get(ch)
                .map(|o| o.spots.clone())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// The outputs in the Risky tier, with their warnings: (key, warning).
    fn risks(&self) -> Vec<(String, String)> {
        let board = match &self.family {
            Family::Msi(..) => msi::RISK,
            Family::Asrock(_) => asrock::RISK,
            Family::Hub(d) if !d.protocol.risk.is_empty() => d.protocol.risk,
            Family::Ram(r) => {
                return self
                    .outputs()
                    .zip(&r.modules)
                    .filter(|(_, m)| !m.risk.is_empty())
                    .map(|(o, m)| (o.0, m.risk.to_string()))
                    .collect();
            }
            _ => return Vec::new(),
        };
        self.outputs().map(|o| (o.0, board.to_string())).collect()
    }

    /// Whether a test on the device itself confirmed channel `ch`: the IT5711's ARGB headers.
    fn tested(&self, ch: usize) -> bool {
        matches!(self.family, Family::Fusion2 { .. }) && self.pid == 0x5711 && self.fixed[ch] == 0
    }

    /// The channel of an output key's last part.
    fn channel(&self, part: &str) -> Option<usize> {
        let key = format!("{}:{part}", self.key());
        self.outputs().position(|o| o.0 == key)
    }
}

pub(super) struct Link {
    found: Vec<&'static Driven>,
    /// Product IDs paired to the ROG Omni receiver (empty when it never answered); asked when it
    /// is plugged in, and again when the device list changes, the PC wakes or its mouse wakes.
    omni: Option<Vec<u16>>,
    /// The devices plugged in at the last look, by IDs.
    plugged: Vec<(u16, u16)>,
    boards: Vec<Arc<Board>>,
    workers: Vec<Worker>,
    /// The RAM modules, once the bus was searched (once per start).
    ram: Option<Option<Arc<Board>>>,
    relist: Instant,
    /// The device list being read on its own thread, so the frames do not wait for it.
    listing: Option<std::sync::mpsc::Receiver<Vec<HidInfo>>>,
    /// The keys of the devices that write their memory (`Command::Writes`).
    pub writes: Vec<String>,
    /// The model each device with several is driven as (`Command::Models`).
    pub models: Vec<(String, String)>,
    /// Settings for a Slash bar by its output key, handed to its thread with its next frame.
    kept: Vec<(String, laptop::Kept)>,
}

/// The key of a device's output: its IDs.
pub fn key(d: &Driven) -> String {
    format!("{:04X}:{:04X}", d.vid, d.pid)
}

/// Whether Windows Dynamic Lighting lights the device of `h`: such devices are left to it.
fn lamps(list: &[HidInfo], h: &HidInfo) -> bool {
    list.iter()
        .any(|o| (o.vid, o.pid) == (h.vid, h.pid) && o.usage_page == LIGHTING_PAGE)
}

/// Whether Shimmer RGB drives the device of collection `h` itself: a board or hub family, or a
/// protocol file matching the collection.
pub fn drives(h: &HidInfo) -> bool {
    board_name(h).is_some() || protocols::driven(h.vid, h.pid).iter().any(|d| fits(d, h))
}

/// Whether the protocol entry `d` is for collection `h`.
fn fits(d: &Driven, h: &HidInfo) -> bool {
    d.interface.is_none_or(|i| i == h.interface)
        && d.usage_page.is_none_or(|u| u == h.usage_page)
        && d.usage.is_none_or(|u| u == h.usage)
}

/// The devices in `list` a protocol file drives, one per product, except those Windows Dynamic
/// Lighting lights.
fn matching(list: &[HidInfo], models: &[(String, String)]) -> Vec<&'static Driven> {
    let mut out: Vec<&'static Driven> = Vec::new();
    for h in list {
        if lamps(list, h) || out.iter().any(|d| (d.vid, d.pid) == (h.vid, h.pid)) {
            continue;
        }
        let mut fit = protocols::driven(h.vid, h.pid)
            .iter()
            .filter(|d| d.protocol.channels == 0 && fits(d, h));
        let chosen = models
            .iter()
            .find(|m| m.0 == format!("{:04X}:{:04X}", h.vid, h.pid))
            .and_then(|m| fit.clone().find(|d| d.name == m.1));
        if let Some(d) = chosen.or_else(|| fit.next()) {
            out.push(d);
        }
    }
    out
}

/// The models a product's protocol files name, when more than one: the user picks the one it is.
/// The first (files in name order) is driven until one is picked.
fn models(d: &Driven) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for e in protocols::driven(d.vid, d.pid) {
        if e.protocol.channels == 0 && !names.iter().any(|n| n == e.name) {
            names.push(e.name.to_string());
        }
    }
    if names.len() < 2 { Vec::new() } else { names }
}

/// LED places in mm around the device's centre when its LEDs form a grid or have places of
/// their own (keys), else none (a strip).
fn spots(d: &Driven) -> Vec<[f32; 2]> {
    if !d.at.is_empty() {
        let (w, h) =
            d.at.iter()
                .fold((0, 0), |(w, h), p| (w.max(p[0]), h.max(p[1])));
        let (w, h) = (f32::from(w) * PITCH, f32::from(h) * PITCH);
        return d
            .at
            .iter()
            .map(|p| {
                [
                    f32::from(p[0]) * PITCH - w / 2.0,
                    f32::from(p[1]) * PITCH - h / 2.0,
                ]
            })
            .collect();
    }
    let Some((rows, cols)) = d.grid else {
        return Vec::new();
    };
    let (w, h) = (f32::from(cols - 1) * PITCH, f32::from(rows - 1) * PITCH);
    (0..rows)
        .flat_map(|r| {
            (0..cols).map(move |c| {
                [
                    f32::from(c) * PITCH - w / 2.0,
                    f32::from(r) * PITCH - h / 2.0,
                ]
            })
        })
        .collect()
}

impl Link {
    pub fn new(on_event: &impl Fn(Event), writes: Vec<String>) -> Self {
        on_event(Event::Usb {
            devices: Vec::new(),
            untested: Vec::new(),
            risky: Vec::new(),
            sources: Vec::new(),
            saves: Vec::new(),
            models: Vec::new(),
            mono: Vec::new(),
        });
        Self {
            writes,
            models: Vec::new(),
            kept: Vec::new(),
            found: Vec::new(),
            omni: None,
            plugged: Vec::new(),
            boards: Vec::new(),
            workers: Vec::new(),
            ram: None,
            relist: Instant::now(),
            listing: None,
        }
    }

    /// The boards in `list` (Aura controllers, MSI boards), one per product, except those
    /// Windows Dynamic Lighting lights; one not known yet is opened and read.
    fn boards_in(&self, list: &[HidInfo], on_event: &impl Fn(Event)) -> Vec<Arc<Board>> {
        let mut out: Vec<Arc<Board>> = Vec::new();
        for h in list {
            let Some(name) = board_name(h) else {
                continue;
            };
            let windows = lamps(list, h) && !lamparray::driven_directly(h.vid, h.pid);
            if windows || out.iter().any(|b| (b.vid, b.pid) == (h.vid, h.pid)) {
                continue;
            }
            let b = match self
                .boards
                .iter()
                .find(|b| (b.vid, b.pid) == (h.vid, h.pid))
            {
                Some(b) => b.clone(),
                None => Arc::new(Board::read(h, name, on_event)),
            };
            out.push(b);
        }
        // a TUF keyboard takes its colour through ASUS's ACPI interface, not USB
        if model().tuf() && acpi_present() {
            let key = (laptop::VID, laptop::ACPI_PID);
            let b = self.boards.iter().find(|b| (b.vid, b.pid) == key).cloned();
            out.push(b.unwrap_or_else(|| {
                let l = read_laptop(laptop::ACPI_PID);
                Arc::new(Board {
                    vid: key.0,
                    pid: key.1,
                    name: "ASUS TUF keyboard",
                    fixed: l.outputs.iter().map(|o| o.leds).collect(),
                    family: Family::Laptop(l),
                })
            }));
        }
        out.extend(self.omni_keyboard());
        out
    }

    /// The keyboard paired to the ROG Omni receiver. It goes by its own product ID, since the
    /// receiver's ID is the paired mouse's (driven from its protocol file).
    fn omni_keyboard(&self) -> Option<Arc<Board>> {
        let (pid, name) = mouse::omni_keyboard(self.omni.as_deref()?)?;
        let known = self
            .boards
            .iter()
            .find(|b| (b.vid, b.pid) == (mouse::VID, pid));
        Some(known.cloned().unwrap_or_else(|| {
            Arc::new(Board {
                vid: mouse::VID,
                pid,
                name,
                fixed: vec![1],
                family: Family::OmniKeyboard,
            })
        }))
    }

    /// A protocol device's name: through the ROG Omni receiver, its paired mouse's.
    fn name(&self, d: &Driven) -> String {
        match self.omni.as_deref().and_then(mouse::omni_mouse) {
            Some(m) if (d.vid, d.pid) == (mouse::VID, mouse::OMNI_PID) => {
                format!("{m} (Omni receiver)")
            }
            _ => d.name.to_string(),
        }
    }

    /// The RAM lighting modules as one board while RAM lighting is on. The bus is opened and
    /// searched once per start, the first time it is on; a reason it drives nothing is told once.
    fn ram(&mut self, on_event: &impl Fn(Event)) -> Option<Arc<Board>> {
        if !super::smbus::ON.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        if self.ram.is_none() {
            use super::starting::May;
            let may = super::starting::begin(super::starting::RAM);
            if may == May::Later {
                return None; // looked for once the device before it is lit
            }
            if may == May::No {
                on_event(Event::Problem("Shimmer RGB stopped last time while it looked for RAM lighting, so it leaves the memory alone. Turn RAM lighting off and on again in Settings to try it.".into()));
                self.ram = Some(None);
                return None;
            }
            let opened = super::smbus::Ram::open();
            super::starting::end(super::starting::RAM);
            if let Ok(r) = &opened {
                on_event(Event::SpdProtection(r.spd_protected));
            }
            self.ram = Some(match opened {
                Err(why) => {
                    on_event(Event::Problem(format!("RAM lighting: {why}")));
                    None
                }
                Ok(r) if r.modules.is_empty() => None,
                Ok(r) => Some(Arc::new(Board {
                    vid: 0,
                    pid: 1,
                    name: "RAM",
                    fixed: r.modules.iter().map(|m| m.leds).collect(),
                    family: Family::Ram(Arc::new(r)),
                })),
            });
        }
        self.ram.clone().flatten()
    }

    /// Keeps a setting for the Slash bar of output `key`; its thread sends it with the next frame.
    pub fn slash(&mut self, key: String, setting: laptop::Kept) {
        self.kept.push((key, setting));
    }

    /// Sets the model each device with several is driven as; the list is read again at once.
    pub fn set_models(&mut self, chosen: Vec<(String, String)>) {
        if chosen != self.models {
            (self.models, self.relist) = (chosen, Instant::now());
        }
    }

    /// Lists the devices again when it is time, and tells the UI when the list changed; returns
    /// when to look again.
    pub fn upkeep(&mut self, now: Instant, on_event: &impl Fn(Event)) -> Instant {
        if now >= self.relist && self.listing.is_none() {
            self.relist = now + RELIST;
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(shimmer_transport::hid_list().unwrap_or_default()));
            self.listing = Some(rx);
        }
        let list = match self.listing.as_ref().map(|rx| rx.try_recv()) {
            None => return self.relist,
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {
                return now + Duration::from_millis(50);
            }
            Some(Err(_)) => None,
            Some(Ok(list)) => Some(list),
        };
        self.listing = None;
        if let Some(list) = list {
            let (vid, pid) = (mouse::VID, mouse::OMNI_PID);
            let mut plugged: Vec<_> = list.iter().map(|h| (h.vid, h.pid)).collect();
            plugged.sort_unstable();
            plugged.dedup();
            let mouse_woke = self.workers.iter().any(|w| {
                w.key == format!("{vid:04X}:{pid:04X}")
                    && std::mem::take(&mut w.mail.0.lock().unwrap().woke)
            });
            let ask = plugged != self.plugged
                || WOKE.swap(false, std::sync::atomic::Ordering::Relaxed)
                || mouse_woke;
            self.plugged = plugged;
            let before = self.omni.clone();
            if !list.iter().any(|h| (h.vid, h.pid) == (vid, pid)) {
                self.omni = None;
            } else if self.omni.is_none() || ask {
                let paired = shimmer_transport::open_hid(vid, &[pid], mouse::OMNI_RECEIVER_PAGE, 1)
                    .and_then(|(mut r, _)| mouse::paired(&mut r));
                // no answer keeps what the receiver said before
                match paired {
                    Ok(p) => self.omni = Some(p),
                    Err(_) => _ = self.omni.get_or_insert_default(),
                }
            }
            let renamed = self.omni != before;
            let mut found = matching(&list, &self.models);
            // a receiver paired only with a keyboard has no mouse to light
            if let Some(p) = &self.omni
                && !p.is_empty()
                && p.iter().all(|&k| mouse::omni_keyboard(&[k]).is_some())
            {
                found.retain(|d| (d.vid, d.pid) != (vid, pid));
            }
            let mut boards = self.boards_in(&list, on_event);
            boards.extend(self.ram(on_event));
            let same_files = found.len() == self.found.len()
                && found
                    .iter()
                    .zip(&self.found)
                    .all(|(a, b)| std::ptr::eq(*a, *b));
            let same_boards = boards.len() == self.boards.len()
                && boards
                    .iter()
                    .zip(&self.boards)
                    .all(|(a, b)| Arc::ptr_eq(a, b));
            if !same_files || !same_boards || renamed {
                (self.found, self.boards) = (found, boards);
                let files = self
                    .found
                    .iter()
                    .map(|d| (key(d), self.name(d), d.leds, spots(d)));
                let boards = self.boards.iter().flat_map(|b| {
                    b.outputs()
                        .enumerate()
                        .map(|(ch, (k, n, l))| (k, n, l, b.spots(ch)))
                });
                let untested = self.found.iter().filter(|d| !d.tested).map(|d| key(d));
                let untested_boards = self.boards.iter().flat_map(|b| {
                    b.outputs()
                        .enumerate()
                        .filter(|(ch, _)| !b.tested(*ch))
                        .map(|(_, o)| o.0)
                });
                // board and hub families follow an established lighting app, laptops another
                // working SDK; a hub file gives its own rank
                let sources = self.found.iter().map(|d| (key(d), d.source));
                let board_sources = self.boards.iter().flat_map(|b| {
                    let rank = match b.family {
                        Family::Laptop(_) | Family::OmniKeyboard => 3,
                        _ => b.hub().map_or(2, |d| d.source),
                    };
                    b.outputs().map(move |o| (o.0, rank))
                });
                let hub_saves = self.boards.iter().flat_map(|b| {
                    let save = b.hub().filter(|d| !d.protocol.save.is_empty());
                    b.outputs()
                        .filter_map(move |o| save.map(|d| (o.0, d.protocol.save_known)))
                });
                let mono = self.boards.iter().flat_map(|b| {
                    let l = match &b.family {
                        Family::Laptop(l) => Some(l),
                        _ => None,
                    };
                    b.outputs().enumerate().filter_map(move |(ch, o)| {
                        let l = l?;
                        l.mono(ch)
                            .then(|| (o.0, l.outputs[ch].part == laptop::Part::Slash))
                    })
                });
                on_event(Event::Usb {
                    devices: files.chain(boards).collect(),
                    untested: untested.chain(untested_boards).collect(),
                    risky: self
                        .found
                        .iter()
                        .filter(|d| !d.protocol.risk.is_empty())
                        .map(|d| (key(d), d.protocol.risk.to_string()))
                        .chain(self.boards.iter().flat_map(|b| b.risks()))
                        .collect(),
                    sources: sources.chain(board_sources).collect(),
                    saves: self
                        .found
                        .iter()
                        .filter(|d| !d.protocol.save.is_empty())
                        .map(|d| (key(d), d.protocol.save_known))
                        .chain(hub_saves)
                        .collect(),
                    models: self
                        .found
                        .iter()
                        .map(|d| (key(d), models(d)))
                        .filter(|m| !m.1.is_empty())
                        .collect(),
                    mono: mono.collect(),
                });
            }
        }
        self.relist
    }

    /// The user turned the device at `address` off: a held one may be started again.
    pub fn release(&mut self, address: &str) {
        let key = address.strip_prefix(shimmer_config::USB).unwrap_or(address);
        for w in &mut self.workers {
            if key == w.key || key.strip_prefix(&w.key).is_some_and(|r| r.starts_with(':')) {
                super::starting::release(&w.key);
                w.told = false;
            }
        }
    }

    /// Hands `colours` to the thread of the device at `address` ("usb:" and its key), opening it
    /// first; empty `colours` turn it dark. Whether it shows the last frame: `None` while it is
    /// not plugged in or the device has not taken the frame before yet.
    pub fn send(
        &mut self,
        address: &str,
        colours: &[[u8; 3]],
        on_event: &impl Fn(Event),
    ) -> Option<bool> {
        let key = address.strip_prefix(shimmer_config::USB)?;
        let output = key;
        // a board's channel: "VVVV:PPPP:board" or "VVVV:PPPP:n"
        let (key, part) = match key.rsplit_once(':') {
            Some((k, p)) if k.contains(':') => (k, Some(p)),
            _ => (key, None),
        };
        let file = self.found.iter().find(|d| self::key(d) == key).copied();
        let board = self.boards.iter().find(|b| b.key() == key).cloned();
        let (name, channels, ch) = match (file, &board, part) {
            (Some(d), _, None) => (d.name, 1, 0),
            (None, Some(b), Some(p)) => (b.name, b.fixed.len(), b.channel(p)?),
            _ => return None,
        };
        let i = match self.workers.iter().position(|w| w.key == key) {
            Some(i) => i,
            None => {
                self.workers.push(Worker {
                    key: key.to_string(),
                    mail: Arc::default(),
                    thread: None,
                    retry: Instant::now(),
                    fails: 0,
                    told: false,
                    driven: file,
                });
                self.workers.len() - 1
            }
        };
        let w = &mut self.workers[i];
        let (lock, wake) = &*w.mail;
        let mut m = lock.lock().unwrap();
        // another model picked: the thread ends and starts again with it
        let switched = file.zip(w.driven).is_some_and(|(a, b)| !std::ptr::eq(a, b));
        if switched && let Some(t) = w.thread.take() {
            m.quit = true;
            drop(m);
            wake.notify_one();
            let _ = t.join();
            m = lock.lock().unwrap();
            *m = Mail::default();
            (w.retry, w.told, w.fails) = (Instant::now(), false, 0);
        }
        if file.is_some() {
            w.driven = file;
        }
        if let Some(e) = m.error.take().filter(|_| !w.told) {
            w.told = true;
            on_event(Event::Problem(format!("Could not light {name}.\n{e}")));
        }
        if m.done || w.thread.is_none() {
            if Instant::now() < w.retry || colours.is_empty() {
                return Some(false).filter(|_| w.thread.is_some());
            }
            if let Some(t) = w.thread.take() {
                drop(m);
                let _ = t.join();
                m = lock.lock().unwrap();
                super::starting::end(key); // it failed, and the program lives
            }
            let may = super::starting::begin(key);
            if may == super::starting::May::Later {
                return None;
            }
            if may == super::starting::May::No {
                if !std::mem::replace(&mut w.told, true) {
                    on_event(Event::Problem(format!(
                        "Shimmer RGB stopped last time while it started {name}, so it leaves it alone. Turn it off and on again on the Devices page to try it."
                    )));
                }
                return Some(false);
            }
            *m = Mail::default();
            w.retry = Instant::now() + retry_after(w.fails);
            w.fails += 1;
            let mail = w.mail.clone();
            w.thread = Some(match board {
                Some(b) if file.is_none() => std::thread::spawn(move || drive_board(&b, &mail)),
                _ => {
                    let d = file?;
                    std::thread::spawn(move || drive(d, &mail))
                }
            });
        }
        if m.colours.len() < channels {
            m.colours.resize_with(channels, Vec::new);
            m.fresh.resize(channels, false);
        }
        let held = m.fresh[ch];
        m.colours[ch].clear();
        m.colours[ch].extend_from_slice(colours);
        m.fresh[ch] = true;
        // a hub's switch is on each of its channels
        m.write = self.writes.iter().any(|k| {
            k.strip_prefix(key)
                .is_some_and(|r| r.is_empty() || r.starts_with(':'))
        });
        m.once.extend(
            self.kept
                .extract_if(.., |(k, _)| k == output)
                .map(|(_, s)| s),
        );
        wake.notify_one();
        if m.sent == Some(true) && std::mem::take(&mut w.fails) > 0 {
            super::starting::end(key);
        }
        if held { None } else { m.sent }
    }
}

impl Drop for Link {
    /// Lets each thread finish its last frame (dark when lighting stopped), then ends it.
    fn drop(&mut self) {
        for w in &mut self.workers {
            w.mail.0.lock().unwrap().quit = true;
            w.mail.1.notify_one();
            if let Some(t) = w.thread.take() {
                let _ = t.join();
                super::starting::end(&w.key);
            }
        }
    }
}

/// A device's thread: opens it, sends its start packets, then each frame handed over.
fn drive(d: &'static Driven, mail: &Shared) {
    finish(
        mail,
        open_driven(d).and_then(|mut devs| stream(d, &mut devs, mail)),
    );
}

/// The device's collection, then its second one where the protocol names one.
fn open_driven(d: &Driven) -> io::Result<Vec<impl Hid + use<>>> {
    let open = |i, page, usage| shimmer_transport::open_hid_match(d.vid, d.pid, i, page, usage);
    let mut devs = vec![open(d.interface, d.usage_page, d.usage)?];
    if let Some((i, page, usage)) = d.protocol.second {
        devs.push(open((i >= 0).then_some(i.into()), Some(page), usage)?);
    }
    Ok(devs)
}

/// A board's thread, as `drive`.
fn drive_board(b: &Board, mail: &Shared) {
    let open = |page, usage| shimmer_transport::open_hid_match(b.vid, b.pid, None, page, usage);
    let result = match &b.family {
        Family::Aura(l) => {
            let (page, usage) = aura::collection(b.pid);
            open(page, usage).and_then(|mut dev| stream_aura(l, &mut dev, mail))
        }
        Family::Msi(m, mode) => open(Some(msi::PAGE), Some(msi::USAGE))
            .and_then(|mut dev| stream_msi(m, *mode, &mut dev, mail)),
        Family::Nzxt(_) => {
            open(None, None).and_then(|mut dev| stream_nzxt(b.pid, &b.fixed, &mut dev, mail))
        }
        Family::Corsair(_) => shimmer_platform::NamedMutex::open(corsair::MUTEX).and_then(|turn| {
            open(None, None)
                .and_then(|mut dev| stream_corsair(b.pid, &b.fixed, &mut dev, &turn, mail))
        }),
        Family::Asrock(l) => open(None, None).and_then(|mut dev| stream_asrock(l, &mut dev, mail)),
        Family::LianLi(k) => {
            shimmer_transport::open_hid_match(b.vid, b.pid, Some(lianli::INTERFACE), None, None)
                .and_then(|mut dev| stream_lianli(*k, &mut dev, mail))
        }
        Family::Ram(r) => stream_ram(r, mail),
        Family::Hub(d) => open_driven(d).and_then(|mut devs| stream(d, &mut devs, mail)),
        Family::Laptop(l) => stream_laptop(b.pid, l, mail),
        Family::OmniKeyboard => shimmer_transport::open_hid_match(
            b.vid,
            mouse::OMNI_PID,
            None,
            Some(mouse::OMNI_KEYBOARD_PAGE),
            None,
        )
        .and_then(|mut dev| {
            pump(
                mail,
                1,
                |_, _| 1,
                |c| dev.write(&mouse::omni_keyboard_colour(c[0][0])),
            )
        }),
        Family::Fusion2 {
            zones,
            orders,
            limits,
        } => open(
            Some(gigabyte_fusion2::USAGE_PAGE),
            Some(gigabyte_fusion2::USAGE),
        )
        .and_then(|dev| {
            let mut f = gigabyte_fusion2::Fusion2::new(dev, b.pid);
            stream_fusion2(zones, orders, limits, &mut f, mail)
        }),
        Family::Unread => Ok(()),
    };
    finish(mail, result);
}

/// Whether ASUS's ACPI interface is there, looked at once.
fn acpi_present() -> bool {
    static THERE: OnceLock<bool> = OnceLock::new();
    *THERE.get_or_init(|| laptop::Acpi::open().is_ok())
}

/// Opens collection `spec` (feature report ID, shortest, longest) of laptop device `pid`.
fn open_laptop(
    pid: u16,
    spec: Option<(u8, usize, usize)>,
) -> io::Result<Option<(shimmer_transport::HidPort, usize)>> {
    spec.map(|(id, lo, hi)| shimmer_transport::open_hid_feature(laptop::VID, pid, None, id, lo, hi))
        .transpose()
}

/// What laptop device `pid` lights: the keyboard's answer to the backlight query, its lamp
/// array and the wide collection decide it. A collection that cannot be opened is left out.
fn read_laptop(pid: u16) -> laptop::Layout {
    let (aura, wide, lamps) = laptop::collections(pid, model());
    let probe = open_laptop(pid, aura)
        .ok()
        .flatten()
        .filter(|_| laptop::KEYBOARD_PIDS.contains(&pid))
        .and_then(|(mut dev, len)| laptop::probe(&mut dev, len));
    let array = lamps
        .then(|| {
            shimmer_transport::open_hid_match(
                laptop::VID,
                pid,
                None,
                Some(laptop::LIGHTING_PAGE),
                None,
            )
            .ok()
        })
        .flatten()
        .and_then(|mut dev| {
            let len = dev.feature_reports().ok()?.iter().map(|r| r.1).max()?;
            laptop::read_lamps(&mut dev, len).map(|(base, places)| (base, len, places))
        });
    let wide = open_laptop(pid, wide).ok().flatten().map(|w| w.1);
    laptop::Layout::new(
        pid,
        model(),
        probe,
        array.as_ref().map(|(b, l, p)| (*b, *l, p.as_slice())),
        wide,
    )
}

/// Opens what laptop device `pid` needs, takes its lighting from the firmware and sends each
/// frame until the link quits.
fn stream_laptop(pid: u16, l: &laptop::Layout, mail: &Shared) -> io::Result<()> {
    let (aura, wide, _) = laptop::collections(pid, model());
    let lamps = matches!(l.keyboard, Some(laptop::Keyboard::Lamps { .. }));
    let needs_aura = (l.keyboard.is_some() && !lamps)
        || l.outputs.iter().any(|o| o.part == laptop::Part::RearLight);
    let aura = match open_laptop(pid, aura) {
        Err(e) if needs_aura => return Err(e),
        r => r.ok().flatten(),
    };
    let array = lamps
        .then(|| {
            shimmer_transport::open_hid_match(
                laptop::VID,
                pid,
                None,
                Some(laptop::LIGHTING_PAGE),
                None,
            )
        })
        .transpose()?;
    let wide = match l.slash.is_some()
        || l.matrix.is_some()
        || l.outputs.iter().any(|o| o.part == laptop::Part::Dock)
    {
        true => open_laptop(pid, wide)?,
        false => None,
    };
    let acpi = (pid == laptop::ACPI_PID)
        .then(laptop::Acpi::open)
        .transpose()?;
    let mut d = laptop::Driver::new(l.clone(), aura, array, wide, acpi);
    d.start()?;
    pump(
        mail,
        l.outputs.len(),
        |ch, _| usize::from(l.outputs[ch].leds),
        |colours| {
            let once = std::mem::take(&mut mail.0.lock().unwrap().once);
            for k in once {
                d.keep(k)?;
            }
            d.frame(colours).map(drop)
        },
    )
}

/// Why a Gigabyte board is left alone while Windows drives it, and what to do; it is taken over
/// by itself once Windows lets go.
const WINDOWS_HAS_IT: &str = "Windows Dynamic Lighting controls the motherboard lighting. In Windows Settings, Personalization, Dynamic Lighting, turn it off for this board (or turn off \"Use Dynamic Lighting on my devices\"); Shimmer RGB takes the board over within a few seconds";
/// Why a Gigabyte board was let go while it was lit.
const WINDOWS_TOOK_IT: &str = "Windows Dynamic Lighting took over the motherboard lighting. Turn Dynamic Lighting off for this board in Windows Settings, Personalization, Dynamic Lighting; Shimmer RGB takes the board back within a few seconds";
/// After the start and after turning lit from dark, a Gigabyte board's headers are claimed again
/// every `SETTLE` for `SETTLE_FOR`: the controller can restart its stored effect late.
const SETTLE: Duration = Duration::from_secs(2);
const SETTLE_FOR: Duration = Duration::from_secs(30);
/// How often a lit Gigabyte board looks whether Windows took it (a settings read).
const LOOK_AGAIN: Duration = Duration::from_secs(5);

/// Sends a Gigabyte board its start sequence, then each frame: the headers whose colours changed
/// and a commit, then the single-colour zones that changed. A board Windows Dynamic Lighting uses
/// is left alone; after the link quits every zone goes dark.
fn stream_fusion2<H: Hid>(
    zones: &[gigabyte_fusion2::Zone],
    orders: &[Option<[usize; 3]>; 6],
    limits: &[u16; 6],
    f: &mut gigabyte_fusion2::Fusion2<H>,
    mail: &Shared,
) -> io::Result<()> {
    let pid = f.pid();
    let windows = || {
        shimmer_platform::dynamic_lighting_uses(&format!(
            "VID_{:04X}&PID_{pid:04X}",
            gigabyte_fusion2::VID
        ))
    };
    f.info()?; // whether it has a Dynamic Lighting mode
    if f.has_lamp_array() && windows() {
        return Err(io::Error::new(io::ErrorKind::ResourceBusy, WINDOWS_HAS_IT));
    }
    f.start()?;
    let (mut settle, mut claimed, mut looked) = (Instant::now(), Instant::now(), Instant::now());
    let (mut shown, mut singles) = (vec![Vec::new(); zones.len()], Vec::new());
    let mut was_dark = false;
    pump(
        mail,
        zones.len(),
        |ch, n| match zones[ch].argb {
            true => n.min(limits[zones[ch].header() as usize].into()),
            false => 1,
        },
        |colours| {
            let now = Instant::now();
            if f.has_lamp_array() && now - looked >= LOOK_AGAIN {
                looked = now;
                if windows() {
                    return Err(io::Error::new(io::ErrorKind::ResourceBusy, WINDOWS_TOOK_IT));
                }
            }
            let dark = colours.iter().flatten().all(|&p| p == [0; 3]);
            if std::mem::replace(&mut was_dark, dark) && !dark {
                f.start()?; // lit again after dark (a wake): the controller may run its own effect
                settle = now;
            }
            let claim = now - settle < SETTLE_FOR && now - claimed >= SETTLE;
            if claim {
                claimed = now;
                f.reassert()?;
            }
            let mut streamed = false;
            for ((z, c), was) in zones.iter().zip(colours).zip(&mut shown) {
                if !z.argb || c.is_empty() || (c == was && !claim) {
                    continue;
                }
                // a header without a valid stored colour order is not streamed
                if let Some(order) = orders[z.header() as usize] {
                    f.stream(z.header(), order, c)?;
                    streamed = true;
                }
            }
            if streamed {
                f.commit()?;
            }
            singles.clear();
            singles.extend(
                zones
                    .iter()
                    .zip(colours)
                    .zip(&shown)
                    .filter(|((z, c), was)| !z.argb && !c.is_empty() && (*c != *was || claim))
                    .map(|((z, c), _)| (z.led, c[0])),
            );
            f.zone_colours(&singles)?;
            for (was, c) in shown.iter_mut().zip(colours) {
                was.clone_from(c);
            }
            Ok(())
        },
    )?;
    f.stop()
}

fn finish(mail: &Shared, result: io::Result<()>) {
    let mut m = mail.0.lock().unwrap();
    if let Err(e) = result {
        (m.error, m.sent) = (Some(e.to_string()), Some(false));
    }
    m.done = true;
}

/// `pump_every` with an unchanged frame sent again after `REFRESH`.
fn pump(
    mail: &Shared,
    channels: usize,
    size: impl Fn(usize, usize) -> usize,
    send: impl FnMut(&[Vec<[u8; 3]>]) -> io::Result<()>,
) -> io::Result<()> {
    pump_every(REFRESH, mail, channels, size, send)
}

/// Hands each new frame, one colour list per channel, to `send`, and the last one again after
/// `repeat`, until the link quits. A channel holds `size(channel, n)` of the `n` colours handed
/// over; dark (no colours) keeps its length, and a channel never handed colours stays empty. A
/// device that does not answer (`NotConnected`: a wireless one asleep or off) is not failing: its
/// frame counts as neither shown nor failed and goes again after `REFRESH` until it answers.
fn pump_every(
    repeat: Duration,
    mail: &Shared,
    channels: usize,
    size: impl Fn(usize, usize) -> usize,
    mut send: impl FnMut(&[Vec<[u8; 3]>]) -> io::Result<()>,
) -> io::Result<()> {
    let (lock, wake) = &**mail;
    let mut asleep = false;
    let mut colours = vec![Vec::new(); channels];
    let (mut shown, mut sent_at) = (None::<Vec<Vec<[u8; 3]>>>, Instant::now());
    loop {
        // settings to send go out with the frame, even an unchanged one
        let once;
        {
            let mut m = lock.lock().unwrap();
            let after = if asleep { REFRESH } else { repeat };
            while !m.fresh.contains(&true) && !m.quit && sent_at.elapsed() < after {
                m = wake
                    .wait_timeout(m, after.saturating_sub(sent_at.elapsed()))
                    .unwrap()
                    .0;
            }
            if m.fresh.contains(&true) {
                let Mail {
                    colours: given,
                    fresh,
                    ..
                } = &mut *m;
                for (ch, ((c, g), f)) in colours.iter_mut().zip(given).zip(fresh).enumerate() {
                    if std::mem::take(f) {
                        let n = if g.is_empty() {
                            c.len()
                        } else {
                            size(ch, g.len())
                        };
                        c.clear();
                        c.extend(g.iter().take(n));
                        c.resize(n, [0; 3]);
                    }
                }
            } else if m.quit {
                return Ok(());
            } else if shown.is_none() {
                sent_at = Instant::now();
                continue;
            }
            once = !m.once.is_empty();
        }
        if !asleep && !once && shown.as_ref() == Some(&colours) && sent_at.elapsed() < repeat {
            continue;
        }
        let r = send(&colours);
        let was = asleep;
        asleep = matches!(&r, Err(e) if e.kind() == io::ErrorKind::NotConnected);
        {
            let mut m = lock.lock().unwrap();
            m.sent = (!asleep).then_some(r.is_ok());
            m.woke |= was && !asleep;
        }
        if !asleep {
            r?;
        }
        match &mut shown {
            Some(s) => s.clone_from(&colours),
            None => shown = Some(colours.clone()),
        }
        sent_at = Instant::now();
    }
}

/// `devs`: the device's collection, then its second one where the protocol names one.
fn stream<H: Hid>(d: &Driven, devs: &mut [H], mail: &Shared) -> io::Result<()> {
    let second = devs.len() - 1;
    if let Some((id, len)) = d.protocol.check {
        let mut r = [0u8; 1024];
        r[0] = id;
        let n = devs[0].get_feature(&mut r)?;
        if !(usize::from(len)..=usize::from(len) + 1).contains(&n) {
            return Err(io::Error::other(format!(
                "report {id:02X} is {n} bytes, not {len}"
            )));
        }
    }
    // start packets never wait for an answer
    for p in d.start() {
        let dev = &mut devs[if d.protocol.second_for.0 { second } else { 0 }];
        match d.start_feature() {
            true => dev.send_feature(&p)?,
            false => dev.write(&p)?,
        }
        std::thread::sleep(Duration::from_millis(d.protocol.start_gap_ms.into()));
    }
    let (mut out, mut saved, end) = (Vec::new(), false, d.end());
    let hub = usize::from(d.protocol.channels);
    pump_every(
        Duration::from_secs(d.protocol.repeat_s.into()),
        mail,
        hub.max(1),
        |_, n| match hub {
            0 => d.leds.into(),
            _ => n.min(d.leds.into()),
        },
        |c| {
            // the save goes once, after the start packets or when writing is turned on
            let write = mail.0.lock().unwrap().write;
            if write && !saved {
                for p in d.save() {
                    let dev = &mut devs[if d.protocol.second_for.0 { second } else { 0 }];
                    send(d, dev, &p, d.start_feature())?;
                }
            }
            saved = write;
            let wait = |ms: u64| {
                if ms > 0 {
                    std::thread::sleep(Duration::from_millis(ms));
                }
            };
            // a hub's channels go out one after another; one never lit sends nothing
            for (ch, c) in c.iter().enumerate() {
                let d = match hub {
                    0 => *d,
                    _ if c.is_empty() => continue,
                    _ => d.on_channel(ch, c.len()),
                };
                d.frame(c, &mut out);
                if let Some(busy) = d.protocol.ready {
                    ready(&mut devs[0], &out[0], busy)?;
                }
                for (i, p) in out.iter().enumerate() {
                    let dev = &mut devs[if d.on_second(i) { second } else { 0 }];
                    send(&d, dev, p, d.feature(i))?;
                    wait(match d.protocol.before_feature {
                        Some(ms) if i < d.protocol.before.len() => ms.into(),
                        _ => d.protocol.gap_ms.into(),
                    });
                }
                wait(d.protocol.rest_ms.into());
            }
            for p in &end {
                send(d, &mut devs[0], p, d.protocol.feature)?;
            }
            Ok(())
        },
    )
}

/// Sends the start packet where the layout has one and switches every effect channel to direct
/// mode, then each frame: the lit channels' colours in the layout's order.
fn stream_aura(l: &aura::Layout, dev: &mut impl Hid, mail: &Shared) -> io::Result<()> {
    if l.start {
        send_aura(dev, &aura::start())?;
    }
    for effect in 0..l.modes {
        send_aura(dev, &aura::direct_mode(l.kind, effect))?;
    }
    let mut out = Vec::new();
    pump(
        mail,
        l.channels.len(),
        |ch, n| match l.channels[ch].fixed {
            0 => n.min(l.max),
            f => f.into(),
        },
        |colours| {
            out.clear();
            for (c, ch) in colours.iter().zip(&l.channels) {
                if !c.is_empty() {
                    aura::direct(l.kind, l.max, ch.direct, c, &mut out);
                }
            }
            out.iter().try_for_each(|p| send_aura(dev, p))
        },
    )
}

fn send_aura(dev: &mut impl Hid, packet: &[u8]) -> io::Result<()> {
    if !aura::allowed(packet) {
        return Err(io::Error::other(
            "an ASUS Aura packet outside the allowed commands",
        ));
    }
    dev.write(packet)
}

/// Sends each frame of an MSI board as `msi::frame` builds it. Once the board is switched over,
/// channels never lit no longer show its own effect.
fn stream_msi(
    m: &msi::Board,
    mode: msi::Mode,
    dev: &mut impl Hid,
    mail: &Shared,
) -> io::Result<()> {
    let fixed = msi::channels(m, mode);
    let mut sent = msi::Sent::default();
    pump(
        mail,
        fixed.len(),
        |ch, n| match fixed[ch] {
            0 => n.min(msi::MAX_HEADER_LEDS),
            f => f.into(),
        },
        |colours| {
            msi::frame(m, mode, colours, &mut sent, |report, wait| {
                send_msi(dev, report)?;
                std::thread::sleep(Duration::from_millis(wait));
                Ok(())
            })
        },
    )
}

fn send_msi(dev: &mut impl Hid, report: &[u8]) -> io::Result<()> {
    if !msi::allowed(report) {
        return Err(io::Error::other(
            "an MSI report outside the allowed commands",
        ));
    }
    dev.send_feature(report)
}

/// Sends each frame of an NZXT controller as `nzxt::frame` builds it.
fn stream_nzxt(pid: u16, fixed: &[u16], dev: &mut impl Hid, mail: &Shared) -> io::Result<()> {
    let mut out = Vec::new();
    pump(
        mail,
        fixed.len(),
        |ch, n| match fixed[ch] {
            0 => n.min(nzxt::MAX_CHANNEL_LEDS),
            f => f.into(),
        },
        |colours| {
            out.clear();
            nzxt::frame(pid, colours, &mut out);
            out.iter().try_for_each(|p| {
                if !nzxt::allowed(p) {
                    return Err(io::Error::other(
                        "an NZXT report outside the allowed commands",
                    ));
                }
                dev.write(p)
            })
        },
    )
}

/// Sends a Corsair hub its opening request, then each frame as `corsair::frame` builds it, 1 ms
/// apart between channels and before the show. Each report takes the hubs' shared mutex `turn`
/// for the report and its reply.
fn stream_corsair(
    pid: u16,
    fixed: &[u16],
    dev: &mut impl Hid,
    turn: &shimmer_platform::NamedMutex,
    mail: &Shared,
) -> io::Result<()> {
    let send = |dev: &mut _, p: &[u8; corsair::LEN]| {
        let _held = turn.lock(500)?;
        corsair::send(dev, p)
    };
    if let Some(p) = corsair::hello(pid) {
        send(dev, &p)?;
    }
    let mut out = Vec::new();
    pump(
        mail,
        fixed.len(),
        |ch, n| match fixed[ch] {
            0 => n.min(corsair::max_leds(pid)),
            f => f.into(),
        },
        |colours| {
            out.clear();
            corsair::frame(pid, colours, &mut out);
            out.iter().enumerate().try_for_each(|(i, p)| {
                if i > 0 && matches!(p[1], 0x38 | 0x33) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                send(dev, p)
            })
        },
    )
}

/// Sends each frame of an ASRock board: every zone in one stream, so a frame goes out whole
/// once any output is lit; outputs never lit stay dark.
fn stream_asrock(l: &asrock::Layout, dev: &mut impl Hid, mail: &Shared) -> io::Result<()> {
    let board = l.board_leds() > 0;
    // each output's ARGB header slot (none for the board's own LEDs)
    let slots: Vec<Option<usize>> = std::iter::once(None)
        .filter(|_| board)
        .chain((0..3).filter(|&i| l.argb[i]).map(Some))
        .collect();
    let mut out = Vec::new();
    pump(
        mail,
        slots.len(),
        |ch, n| match slots[ch] {
            None => l.board_leds(),
            Some(_) => n.min(asrock::MAX_HEADER_LEDS),
        },
        |colours| {
            let mut headers: [&[[u8; 3]]; 3] = [&[], &[], &[]];
            let mut own: &[[u8; 3]] = &[];
            for (slot, c) in slots.iter().zip(colours) {
                match slot {
                    Some(i) => headers[*i] = c,
                    None => own = c,
                }
            }
            asrock::frame(l, own, headers, &mut out);
            out.iter().try_for_each(|p| {
                if !asrock::allowed(p) {
                    return Err(io::Error::other(
                        "an ASRock report outside the allowed commands",
                    ));
                }
                dev.write(p)
            })
        },
    )
}

/// Sends each frame of the RAM modules over the SMBus, the lit ones only, at most one
/// frame every `RAM_FRAME_MS`: the bus is shared and slow.
fn stream_ram(ram: &super::smbus::Ram, mail: &Shared) -> io::Result<()> {
    let modules = &ram.modules;
    let mut last = None::<Instant>;
    pump(
        mail,
        modules.len(),
        |ch, _| modules[ch].leds.into(),
        |colours| {
            let gap = Duration::from_millis(RAM_FRAME_MS);
            if let Some(wait) = last.and_then(|l: Instant| gap.checked_sub(l.elapsed())) {
                std::thread::sleep(wait);
            }
            last = Some(Instant::now());
            modules
                .iter()
                .zip(colours)
                .filter(|(_, c)| !c.is_empty())
                .try_for_each(|(m, c)| ram.set(m, c))
        },
    )
}

/// Sends each frame of a Lian Li controller. A fan hub: each lit channel's reports, a short gap
/// after each. A Strimer: its start reports once, then each lit cable's strips and show, at most
/// one frame every `STRIMER_FRAME_MS` (faster frames stutter).
fn stream_lianli(kind: lianli::Kind, dev: &mut impl Hid, mail: &Shared) -> io::Result<()> {
    let checked = |p: &[u8]| {
        if lianli::allowed(p) {
            Ok(())
        } else {
            Err(io::Error::other(
                "a Lian Li report outside the allowed commands",
            ))
        }
    };
    let strimer = kind == lianli::Kind::Strimer;
    if strimer {
        for p in lianli::strimer_start() {
            checked(&p)?;
            dev.send_feature(&p)?;
        }
    }
    let (mut out, mut last) = (Vec::new(), None::<Instant>);
    pump(
        mail,
        if strimer { 2 } else { 4 },
        |ch, n| match (kind, ch) {
            (lianli::Kind::Strimer, 0) => lianli::STRIMER_24_PIN,
            (lianli::Kind::Strimer, _) => n.min(lianli::STRIMER_GPU),
            (lianli::Kind::SlInfinity | lianli::Kind::Al, _) => n.min(lianli::SL_INFINITY_LEDS),
            (lianli::Kind::SlV2, _) => n.min(lianli::SL_V2_LEDS),
        },
        |colours| {
            if kind == lianli::Kind::SlInfinity {
                for (ch, c) in colours.iter().enumerate() {
                    out.clear();
                    lianli::channel(kind, ch as u8, c, &mut out);
                    if out.is_empty() {
                        continue;
                    }
                    for p in &out {
                        checked(p)?;
                        dev.write(p)?;
                    }
                    std::thread::sleep(Duration::from_millis(lianli::INFINITY_CHANNEL_MS));
                }
                std::thread::sleep(Duration::from_millis(lianli::INFINITY_FRAME_MS));
                return Ok(());
            }
            if !strimer {
                out.clear();
                for (ch, c) in colours.iter().enumerate() {
                    lianli::channel(kind, ch as u8, c, &mut out);
                }
                return out.iter().try_for_each(|p| {
                    checked(p)?;
                    dev.write(p)?;
                    std::thread::sleep(Duration::from_millis(lianli::HUB_GAP_MS));
                    Ok(())
                });
            }
            let gap = Duration::from_millis(lianli::STRIMER_FRAME_MS);
            if let Some(wait) = last.and_then(|l| gap.checked_sub(l.elapsed())) {
                std::thread::sleep(wait);
            }
            last = Some(Instant::now());
            for (cable, c) in colours.iter().enumerate() {
                out.clear();
                let Some(show) = lianli::strimer(cable as u8, c, &mut out) else {
                    continue;
                };
                for p in &out {
                    checked(p)?;
                    dev.write(p)?;
                }
                checked(&show)?;
                dev.send_feature(&show)?;
            }
            Ok(())
        },
    )
}

/// Reads skipped while waiting for a device's answer (unrelated input reports).
const MAX_READS: usize = 10;

/// Status reads, 20 ms apart, before a busy device's frame is given up.
const READY_TRIES: usize = 50;

/// Asks for the status input report shaped as `first` (the frame's first packet) until the byte
/// at `at` is no longer `busy`.
fn ready(dev: &mut impl Hid, first: &[u8], (at, busy): (u8, u8)) -> io::Result<()> {
    let mut r = [0u8; 1024];
    for _ in 0..READY_TRIES {
        r[0] = first[0];
        let n = dev.get_input(&mut r[..first.len()])?;
        if n <= usize::from(at) || r[usize::from(at)] != busy {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "the device stayed busy",
    ))
}

fn send(d: &Driven, dev: &mut impl Hid, packet: &[u8], feature: bool) -> io::Result<()> {
    if feature {
        dev.send_feature(packet)?;
        if d.protocol.answers {
            // the device's answer is read back and not checked
            let mut reply = [0u8; 1024];
            let reply = &mut reply[..packet.len()];
            reply[0] = packet[0];
            dev.get_feature(reply)?;
        }
        return Ok(());
    }
    dev.write(packet)?;
    if !d.protocol.answers {
        return Ok(());
    }
    let mut reply = [0u8; 64];
    for _ in 0..MAX_READS {
        if dev.read(&mut reply, 2000)? == 0 {
            break;
        }
        if reply[..3] == packet[..3] {
            return Ok(());
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotConnected,
        "no answer from the device (asleep or off)",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use shimmer_transport::Record;

    #[test]
    fn a_device_that_keeps_failing_waits_longer_each_time() {
        let waits: Vec<u64> = (0..8).map(|n| retry_after(n).as_secs()).collect();
        assert_eq!(waits, [5, 10, 20, 40, 80, 160, 160, 160]);
    }

    #[test]
    fn a_device_that_answers_again_is_marked_woke() {
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            m.colours = vec![vec![[1, 2, 3]]];
            m.fresh = vec![true];
        }
        let mut calls = 0;
        pump(
            &mail,
            1,
            |_, n| n,
            |_| {
                calls += 1;
                if calls == 1 {
                    return Err(io::ErrorKind::NotConnected.into());
                }
                mail.0.lock().unwrap().quit = true;
                Ok(())
            },
        )
        .unwrap();
        let m = mail.0.lock().unwrap();
        assert!(m.woke && m.sent == Some(true));
    }

    #[test]
    fn a_shared_product_id_is_driven_as_the_model_picked() {
        let list = [hid(0x0416, 0xC345, 2, 0xFF1B, 0x91)];
        let first = matching(&list, &[])[0];
        assert_eq!(first.name, "Fantech MAXFIT61");
        assert_eq!(
            models(first),
            ["Fantech MAXFIT61", "Fantech K24", "Fantech MK870TKL"].map(String::from)
        );
        let picked = [("0416:C345".to_string(), "Fantech K24".to_string())];
        assert_eq!(matching(&list, &picked)[0].name, "Fantech K24");
        let gone = [("0416:C345".to_string(), "Fantech K99".to_string())];
        assert_eq!(matching(&list, &gone)[0].name, "Fantech MAXFIT61");
    }

    fn hid(vid: u16, pid: u16, interface: i32, usage_page: u16, usage: u16) -> HidInfo {
        HidInfo {
            vid,
            pid,
            usage_page,
            usage,
            interface,
            maker: String::new(),
            product: String::new(),
        }
    }

    #[test]
    fn devices_match_on_their_collection_once_and_never_twice_over() {
        let list = [
            hid(0x1532, 0x0241, 0, 1, 6), // another interface of the keyboard
            hid(0x1532, 0x0241, 2, 1, 2), // the lighting collection
            hid(0x1532, 0x0241, 2, 1, 2), // listed twice: one device
            hid(0x1532, 0x0053, 0, 1, 2), // a mouse that is also a lamp array
            hid(0x1532, 0x0053, 3, 0x59, 1),
            hid(0x0B05, 0x1A70, 2, 0xFF01, 1), // its other interface
        ];
        let m = matching(&list, &[]);
        assert_eq!(m.len(), 1);
        assert!(drives(&hid(0x0B05, 0x1A70, 0, 0xFF01, 1)));
        assert!(drives(&hid(0x048D, 0x5711, 0, 0xFF89, 0xCC)) && !drives(&list[0]));
        assert_eq!((key(m[0]), m[0].leds), ("1532:0241".to_string(), 198));
        let s = spots(m[0]);
        assert_eq!(
            (s.len(), s[0], s[197]),
            (198, [-199.5, -76.0], [199.5, 76.0])
        );
        assert!(
            matching(&list[..1], &[]).is_empty(),
            "no lighting collection, no device"
        );
    }

    #[test]
    fn a_device_writes_its_memory_once_and_only_when_turned_on() {
        let d = &protocols::driven(0x1038, 0x1824)[0]; // Rival 3
        for write in [false, true] {
            let mail: Shared = Arc::default();
            {
                let mut m = mail.0.lock().unwrap();
                (m.colours, m.fresh, m.quit, m.write) =
                    (vec![vec![[9, 8, 7]; 4]], vec![true], true, write);
            }
            let mut dev = Record::default();
            stream(d, std::slice::from_mut(&mut dev), &mail).unwrap();
            let saves = dev.sent.iter().filter(|p| p[..2] == [0, 0x09]).count();
            assert_eq!(saves, usize::from(write));
            assert_eq!(dev.sent.last().unwrap()[1], 0x0A, "the frame follows");
        }
    }

    #[test]
    fn packets_named_for_the_second_collection_go_there() {
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            (m.colours, m.fresh, m.quit) = (vec![vec![[9, 8, 7]; 200]], vec![true], true);
        }
        // G910: start and commit on the short-report collection, keys on the long one
        let d = &protocols::driven(0x046D, 0xC335)[0];
        let mut devs = [Record::default(), Record::default()];
        stream(d, &mut devs, &mail).unwrap();
        assert!(devs[0].sent.iter().all(|p| p[0] == 0x12));
        assert!(devs[1].sent.iter().all(|p| p[0] == 0x11));
        assert_eq!(devs[1].sent.len(), d.start().len() + d.protocol.then.len());
    }

    #[test]
    fn a_device_that_answers_is_read_after_each_frame_report() {
        let d = &protocols::driven(0x3282, 0x0005)[0]; // Everest 60
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            (m.colours, m.fresh, m.quit) = (vec![vec![[9, 8, 7]; 147]], vec![true], true);
        }
        let mut dev = Record::default();
        dev.replies = vec![vec![0; 65]; 12].into();
        stream(d, std::slice::from_mut(&mut dev), &mail).unwrap();
        assert!(
            dev.replies.is_empty(),
            "one read per frame report, none at the start"
        );
        assert_eq!(dev.sent.len(), 3 + 12);
    }

    #[test]
    fn a_busy_device_is_asked_until_ready_before_each_frame() {
        let d = &protocols::driven(0x187C, 0x0550)[0];
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            let n = d.leds.into();
            (m.colours, m.fresh, m.quit) = (vec![vec![[1, 2, 3]; n]], vec![true], true);
        }
        let busy = |s| vec![0, 0, s];
        let mut dev = Record::default();
        dev.replies = vec![busy(34), busy(34), busy(33)].into();
        stream(d, std::slice::from_mut(&mut dev), &mail).unwrap();
        assert!(dev.replies.is_empty(), "asked until no longer busy");
        assert_eq!(dev.sent.len(), d.packets());

        mail.0.lock().unwrap().fresh = vec![true];
        let mut dev = Record::default();
        dev.replies = vec![busy(34); READY_TRIES].into();
        assert!(stream(d, std::slice::from_mut(&mut dev), &mail).is_err());
        assert!(dev.sent.is_empty(), "nothing sent while busy");
    }

    #[test]
    fn a_hub_sends_each_lit_channel_with_its_own_template() {
        let d = &protocols::driven(0x1532, 0x0F1F)[0]; // Razer addressable controller
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            let mut colours = vec![Vec::new(); 6];
            (colours[0], colours[5]) = (vec![[1, 2, 3]; 3], vec![[4, 5, 6]; 200]);
            (m.colours, m.fresh, m.quit) = (colours, vec![true; 6], true);
        }
        let mut devs = [Record::default(), Record::default()];
        stream(d, &mut devs, &mail).unwrap();
        assert_eq!(devs[1].sent.len(), 2, "start on interface 0");
        assert!(devs[1].sent.iter().all(|p| p.len() == 91));
        let sent = &devs[0].sent;
        assert_eq!(sent.len(), 2, "channels never lit send nothing");
        assert_eq!(&sent[0][..9], &[0, 0x04, 0, 0, 0, 3, 1, 2, 3]);
        assert_eq!(&sent[1][..9], &[0, 0x84, 5, 5, 0, 80, 4, 5, 6]);
        assert_eq!(sent[1].len(), 321);

        let d = &protocols::driven(0x2516, 0x1011)[0]; // Cooler Master ARGB controller
        {
            let mut m = mail.0.lock().unwrap();
            let mut colours = vec![Vec::new(); 4];
            colours[2] = vec![[1, 2, 3]; 30];
            (m.colours, m.fresh, m.quit) = (colours, vec![true; 4], true);
        }
        let mut dev = Record::default();
        stream(d, std::slice::from_mut(&mut dev), &mail).unwrap();
        let firsts: Vec<_> = dev.sent.iter().map(|p| p[1]).collect();
        assert_eq!(
            firsts,
            [0x80, 0x00, 0x01, 0x82, 0x80],
            "start, one channel, end"
        );
        assert_eq!(&dev.sent[1][..9], &[0, 0, 0x10, 2, 2, 0x30, 1, 2, 3]);
        assert_eq!(&dev.sent[4][..4], &[0, 0x80, 1, 3]);
    }

    #[test]
    fn a_report_of_another_length_stops_the_device_before_any_write() {
        let d = &protocols::driven(0x1462, 0x7B17)[0];
        let mail: Shared = Arc::default();
        mail.0.lock().unwrap().quit = true;
        let mut dev = Record::default();
        dev.replies = vec![vec![0x52; 185]].into();
        assert!(stream(d, std::slice::from_mut(&mut dev), &mail).is_err());
        assert!(dev.sent.is_empty());
        dev.replies = vec![vec![0x52; 162]].into();
        stream(d, std::slice::from_mut(&mut dev), &mail).unwrap();
    }

    #[test]
    fn a_device_gets_its_start_packets_then_changed_frames_then_dark() {
        let d = &protocols::driven(0x1532, 0x0053)[0];
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            (m.colours, m.fresh) = (vec![vec![[9, 8, 7]; 3]], vec![true]);
        }
        let m2 = mail.clone();
        let t = std::thread::spawn(move || {
            let mut dev = Record::default();
            stream(d, std::slice::from_mut(&mut dev), &m2).unwrap();
            dev.sent
        });
        let (lock, wake) = &*mail;
        let wait_taken = || {
            while lock.lock().unwrap().fresh[0] {
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        wait_taken();
        {
            let mut m = lock.lock().unwrap();
            (m.colours, m.fresh) = (vec![vec![[9, 8, 7]; 3]], vec![true]); // unchanged: not sent again
        }
        wake.notify_one();
        wait_taken();
        {
            let mut m = lock.lock().unwrap();
            (m.colours, m.fresh, m.quit) = (vec![Vec::new()], vec![true], true); // dark, then quit
        }
        wake.notify_one();
        let sent = t.join().unwrap();
        assert_eq!(sent.len(), 4, "two frames of a packet and the switch each");
        assert_eq!(&sent[0][11..14], &[9, 8, 7]);
        assert_eq!(&sent[2][11..20], &[0; 9], "the last frame is dark");
        assert_eq!(mail.0.lock().unwrap().sent, Some(true));
    }

    #[test]
    fn a_board_lights_only_the_channels_handed_colours() {
        let layout = aura::Layout {
            kind: aura::Kind::Board,
            start: true,
            modes: 2,
            max: 120,
            channels: vec![
                aura::Channel {
                    direct: 4,
                    fixed: 3,
                },
                aura::Channel {
                    direct: 0,
                    fixed: 0,
                },
            ],
        };
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            (m.colours, m.fresh) = (vec![Vec::new(), vec![[5, 6, 7]; 2]], vec![false, true]);
        }
        let m2 = mail.clone();
        let t = std::thread::spawn(move || {
            let mut dev = Record::default();
            stream_aura(&layout, &mut dev, &m2).unwrap();
            dev.sent
        });
        let (lock, wake) = &*mail;
        while lock.lock().unwrap().fresh[1] {
            std::thread::sleep(Duration::from_millis(1));
        }
        {
            let mut m = lock.lock().unwrap();
            (m.colours[1], m.fresh[1], m.quit) = (Vec::new(), true, true); // dark, then quit
        }
        wake.notify_one();
        let sent = t.join().unwrap();
        let heads: Vec<_> = sent.iter().map(|p| p[..6].to_vec()).collect();
        assert_eq!(
            heads,
            [
                [0xEC, 0x52, 0x53, 0x00, 0x01, 0x00],
                [0xEC, 0x35, 0x00, 0x00, 0x00, 0xFF],
                [0xEC, 0x35, 0x01, 0x00, 0x00, 0xFF],
                [0xEC, 0x40, 0x80, 0x00, 0x02, 0x05],
                [0xEC, 0x40, 0x80, 0x00, 0x02, 0x00],
            ],
            "the board's own LEDs (channel 4) are never sent"
        );
        assert_eq!(&sent[3][5..11], &[5, 6, 7, 5, 6, 7]);
    }

    #[test]
    fn a_gigabyte_board_starts_then_gets_its_headers_and_zones_then_goes_dark() {
        use gigabyte_fusion2::Zone;
        static ZONES: [Zone; 2] = [
            Zone {
                led: 5,
                argb: true,
                name: "ARGB",
            },
            Zone {
                led: 2,
                argb: false,
                name: "Accent",
            },
        ];
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            (m.colours, m.fresh) = (vec![vec![[5, 6, 7]; 40], vec![[9, 8, 7]]], vec![true; 2]);
        }
        let m2 = mail.clone();
        let t = std::thread::spawn(move || {
            let mut info = vec![0u8; 64];
            info[0] = 0xCC;
            let mut dev = Record::default();
            dev.replies.push_back(info);
            let mut f = gigabyte_fusion2::Fusion2::new(dev, 0x5702);
            stream_fusion2(&ZONES, &[Some([1, 0, 2]); 6], &[32; 6], &mut f, &m2).unwrap();
            f.into_inner().sent
        });
        let (lock, wake) = &*mail;
        while lock.lock().unwrap().fresh.contains(&true) {
            std::thread::sleep(Duration::from_millis(1));
        }
        lock.lock().unwrap().quit = true;
        wake.notify_one();
        let sent = t.join().unwrap();
        let heads: Vec<_> = sent.iter().map(|p| p[..4].to_vec()).collect();
        assert_eq!(
            heads,
            [
                [0xCC, 0x60, 0, 0],    // info read
                [0xCC, 0x32, 0x03, 0], // headers to streamed colours
                [0xCC, 0x58, 0, 0],    // the header, held to its 32 LEDs
                [0xCC, 0x58, 57, 0],
                [0xCC, 0x22, 0x04, 0], // the accent zone, static
                [0xCC, 0x28, 0xFF, 0],
                [0xCC, 0x32, 0, 0], // quit: dark
                [0xCC, 0x20, 0xFF, 0],
                [0xCC, 0x28, 0xFF, 0],
            ]
        );
        assert_eq!(
            (sent[3][4], &sent[2][5..8]),
            (13 * 3, &[6, 5, 7][..]),
            "GRB order"
        );
        assert_eq!(&sent[4][14..17], &[7, 8, 9]);
    }

    #[test]
    fn an_msi_board_is_configured_then_sent_its_lit_channels() {
        static BOARD: msi::Board = msi::Board {
            pid: 0x7C90,
            zones: 6,
            leds: 6,
            rgb: 1,
            argb: 2,
            jpipe: 0,
            corsair: 0,
            zone_only: false,
            gen2: false,
        };
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            m.colours = vec![Vec::new(), vec![[5, 6, 7]; 3], Vec::new()];
            m.fresh = vec![false, true, false];
        }
        let m2 = mail.clone();
        let t = std::thread::spawn(move || {
            let mut dev = Record::default();
            stream_msi(&BOARD, msi::Mode::Leds, &mut dev, &m2).unwrap();
            dev.sent
        });
        let (lock, wake) = &*mail;
        while lock.lock().unwrap().fresh[1] {
            std::thread::sleep(Duration::from_millis(1));
        }
        {
            let mut m = lock.lock().unwrap();
            (m.colours[1], m.fresh[1], m.quit) = (vec![[1, 1, 1]; 4], true, true);
        }
        wake.notify_one();
        let sent = t.join().unwrap();
        assert_eq!(sent[0], msi::config([3, 1, 1], true));
        // the board's 7 LEDs dark (never lit), then the header, then one dark LED for header 2
        assert_eq!(&sent[1][..5], &[0x53, 0x25, 0x06, 0x00, 0x00]);
        assert_eq!(&sent[1][26..38], &[5, 6, 7, 5, 6, 7, 5, 6, 7, 0, 0, 0]);
        assert_eq!(
            sent[2],
            msi::config([4, 1, 1], true),
            "a new LED count, a new configuration"
        );
        assert_eq!(&sent[3][26..29], &[1, 1, 1]);
        assert_eq!(sent.len(), 4);
    }

    #[test]
    fn an_asrock_board_sends_each_output_in_its_header_slot() {
        let l = asrock::Layout {
            rgb: 0,
            argb: [true, false, true],
            board: [2, 0, 0],
        };
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            m.colours = vec![Vec::new(), Vec::new(), vec![[5, 6, 7]; 3]];
            (m.fresh, m.quit) = (vec![false, false, true], true);
        }
        let mut dev = Record::default();
        stream_asrock(&l, &mut dev, &mail).unwrap();
        let data: Vec<u8> = std::iter::once(&dev.sent[0][9..63])
            .chain(dev.sent[1..].iter().map(|p| &p[5..62]))
            .flatten()
            .copied()
            .collect();
        assert_eq!(dev.sent.len(), 16);
        let third = 2 * 240 + 2 * 3;
        assert_eq!(
            &data[third - 6..third + 3],
            &[0, 0, 0, 0, 0, 0, 5, 6, 7],
            "header 3 after the board"
        );
    }

    #[test]
    fn a_kraken_shows_its_header_then_its_ring_and_logo() {
        let b = Board {
            vid: nzxt::VID,
            pid: 0x2007,
            name: "NZXT Kraken X3",
            family: Family::Nzxt(3),
            fixed: vec![0, 8, 1],
        };
        let keys: Vec<(String, String, u16)> = b.outputs().collect();
        assert_eq!(keys[0].0, "1E71:2007:1");
        assert_eq!(
            keys[1],
            ("1E71:2007:ring".into(), "NZXT Kraken X3, ring".into(), 8)
        );
        assert_eq!(keys[2].1, "NZXT Kraken X3, logo");
        assert_eq!(b.channel("logo"), Some(2));
    }

    #[test]
    fn a_strimer_gets_its_start_then_the_lit_cable_and_its_show() {
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            m.colours = vec![Vec::new(), vec![[5, 6, 7]; 200]];
            (m.fresh, m.quit) = (vec![false, true], true);
        }
        let mut dev = Record::default();
        stream_lianli(lianli::Kind::Strimer, &mut dev, &mail).unwrap();
        let sent = dev.sent;
        assert_eq!(sent.len(), 12 + 6 + 1, "start, six GPU strips, show");
        assert_eq!(&sent[12][..5], &[0xE0, 0x36, 5, 7, 6]);
        assert_eq!(
            &sent[18][..4],
            &[0xE0, 0x2C, 0x0F, 0xC0],
            "capped to a triple cable"
        );
    }
}
