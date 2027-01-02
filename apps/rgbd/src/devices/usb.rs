//! USB devices driven from protocol files (`shimmer_devices::protocols`), boards and hubs with
//! lighting channels, and RAM on the SMBus (one board, a stick per output). The link lists the
//! devices plugged in and gives each one it drives its own thread. Each lighting channel of a board
//! or hub is an output, all sent through the board's thread. A device is opened only once an output
//! of it is turned on.

mod stream;

use shimmer_api::Event;
use shimmer_devices::protocols::{self, Driven};
use shimmer_devices::providers::lamparray;
use shimmer_devices::vendors::{
    asrock, asus::board as aura, asus::mouse, asus_laptop as laptop, corsair, gigabyte, lianli,
    msi, nzxt,
};
use shimmer_transport::HidInfo;
use std::io;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Time between device lists.
const RELIST: Duration = Duration::from_secs(10);
/// Wait before opening a device again after its first failure.
const RETRY: Duration = Duration::from_secs(5);
/// The longest wait between starts of a failing device.
const RETRY_MAX: Duration = Duration::from_secs(160);

/// The wait before the next start after `fails` starts in a row without a frame shown.
fn retry_after(fails: u32) -> Duration {
    (RETRY * 2u32.pow(fails.min(5))).min(RETRY_MAX)
}
/// HID usage page of Windows Dynamic Lighting: its devices are left to Windows.
const LIGHTING_PAGE: u16 = 0x59;
/// Spacing of LEDs laid out on a grid, in mm.
const PITCH: f32 = 19.0;

/// Set when the PC wakes: the ROG Omni receiver is asked for its paired devices again.
static WOKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn woke() {
    WOKE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// What a device thread and the link share.
#[derive(Default)]
struct Mail {
    /// One list per channel; a protocol file's device has one channel.
    colours: Vec<Vec<[u8; 3]>>,
    /// The channels whose colours the thread has not taken yet.
    fresh: Vec<bool>,
    quit: bool,
    /// The last frame's result, and a failure not reported yet.
    sent: Option<bool>,
    error: Option<String>,
    done: bool,
    /// Whether the device writes its memory (`Command::Writes`).
    write: bool,
    /// Settings a Slash bar stores, sent before the next frame (`Command::Slash`).
    once: Vec<laptop::Kept>,
    /// The device answered again after not answering.
    woke: bool,
}

type Shared = Arc<(Mutex<Mail>, Condvar)>;

struct Worker {
    key: String,
    mail: Shared,
    thread: Option<JoinHandle<()>>,
    /// When a failed device may be opened again.
    retry: Instant,
    /// Starts in a row without a frame shown since.
    fails: u32,
    /// Its failure was reported.
    told: bool,
    /// The protocol entry the thread drives; none for a board.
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
        zones: &'static [gigabyte::Zone],
        orders: [Option<[usize; 3]>; 6],
        limits: [u16; 6],
    },
    /// A Lian Li fan hub (four channels) or Strimer (24-pin cable, then GPU cable).
    LianLi(lianli::Kind),
    /// RAM modules on the SMBus.
    Ram(Arc<super::smbus::Ram>),
    /// A hub driven from a protocol file.
    Hub(&'static Driven),
    /// Lighting built into an ASUS laptop.
    Laptop(laptop::Layout),
    /// The keyboard paired to a ROG Omni receiver, lit in one colour.
    OmniKeyboard,
    /// Could not be read; read again only after it is plugged in again.
    Unread,
}

/// A device with lighting channels of its own, read once when found.
pub(super) struct Board {
    vid: u16,
    pid: u16,
    name: &'static str,
    family: Family,
    /// Each channel's LEDs; 0 for a header the user sets up.
    fixed: Vec<u16>,
}

/// The motherboard's product name from the firmware, empty when unread; read once.
fn motherboard() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        shimmer_platform::firmware()
            .map(|f| f.board)
            .unwrap_or_default()
    })
}

/// The laptop's model from the firmware, read once.
fn model() -> &'static laptop::Model {
    static MODEL: OnceLock<laptop::Model> = OnceLock::new();
    MODEL.get_or_init(|| {
        shimmer_platform::firmware()
            .map(|f| laptop::Model::new(&f.product, &f.board))
            .unwrap_or_default()
    })
}

/// The name of the board collection `h` belongs to, when it is driven here.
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
            (h.vid == gigabyte::VID
                && gigabyte::PIDS.contains(&h.pid)
                && (h.usage_page, h.usage) == (gigabyte::USAGE_PAGE, gigabyte::USAGE))
                .then_some("Gigabyte RGB Fusion motherboard")
        })
        .or_else(|| {
            lianli::product(h.vid, h.pid)
                .filter(|_| h.interface == lianli::INTERFACE)
                .map(|p| p.0)
        })
        .or_else(|| hub(h).map(|d| d.name))
}

/// The protocol entry of the hub with collection `h`.
fn hub(h: &HidInfo) -> Option<&'static Driven> {
    protocols::driven(h.vid, h.pid)
        .iter()
        .find(|d| d.protocol.channels > 0 && fits(d, h))
}

impl Board {
    /// Opens the board of `h` and reads its layout.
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
            None if h.vid == gigabyte::VID => {
                open(Some(gigabyte::USAGE_PAGE), Some(gigabyte::USAGE))
                    .and_then(|dev| gigabyte::Fusion2::new(dev, h.pid).info())
                    .map(|info| Family::Fusion2 {
                        zones: gigabyte::zones(h.pid, info.device_num, motherboard()),
                        orders: info.channel_order,
                        limits: info
                            .led_count_codes
                            .map(|c| 32 << [0, 1, 3, 4, 5][usize::from(c.min(4))]),
                    })
            }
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

    /// Each channel's output: key, name and LEDs (0 for a header the user sets up). Keys:
    /// "VVVV:PPPP:board" for the board's own LEDs, "VVVV:PPPP:n" for header n, "VVVV:PPPP:ring" for
    /// a named part, "0000:0001:stickN" for RAM.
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

    /// The places of output `ch`'s LEDs in mm; empty for a strip.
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

    /// The outputs in the Risky tier: (key, warning).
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

    /// Whether channel `ch` is confirmed on hardware: the IT5711's ARGB headers.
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
    /// Product IDs paired to the ROG Omni receiver, empty when it never answered; `None` without
    /// one.
    omni: Option<Vec<u16>>,
    /// The IDs of the devices at the last list.
    plugged: Vec<(u16, u16)>,
    boards: Vec<Arc<Board>>,
    workers: Vec<Worker>,
    /// The RAM modules, once the bus was searched.
    ram: Option<Option<Arc<Board>>>,
    relist: Instant,
    /// The device list being read on its own thread.
    listing: Option<std::sync::mpsc::Receiver<Vec<HidInfo>>>,
    /// The keys of the devices that write their memory (`Command::Writes`).
    pub writes: Vec<String>,
    /// The model each device with several is driven as (`Command::Models`).
    pub models: Vec<(String, String)>,
    /// Settings for a Slash bar by its output key, sent with its next frame.
    kept: Vec<(String, laptop::Kept)>,
}

/// The key of a device's output: its IDs.
pub fn key(d: &Driven) -> String {
    format!("{:04X}:{:04X}", d.vid, d.pid)
}

/// Whether Windows Dynamic Lighting lights the device of `h`.
fn lamps(list: &[HidInfo], h: &HidInfo) -> bool {
    list.iter()
        .any(|o| (o.vid, o.pid) == (h.vid, h.pid) && o.usage_page == LIGHTING_PAGE)
}

/// Whether Shimmer RGB drives the device of collection `h` itself.
pub fn drives(h: &HidInfo) -> bool {
    board_name(h).is_some() || protocols::driven(h.vid, h.pid).iter().any(|d| fits(d, h))
}

/// Whether the protocol entry `d` is for collection `h`.
fn fits(d: &Driven, h: &HidInfo) -> bool {
    d.interface.is_none_or(|i| i == h.interface)
        && d.usage_page.is_none_or(|u| u == h.usage_page)
        && d.usage.is_none_or(|u| u == h.usage)
}

/// The protocol entries for `list`, one per product, without the devices Windows lights.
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

/// The models a product's protocol files name when there are several; the first is the default.
fn models(d: &Driven) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for e in protocols::driven(d.vid, d.pid) {
        if e.protocol.channels == 0 && !names.iter().any(|n| n == e.name) {
            names.push(e.name.to_string());
        }
    }
    if names.len() < 2 { Vec::new() } else { names }
}

/// LED places in mm around the device's centre; empty for a strip.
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

    /// The boards in `list`, one per product, without those Windows lights; a new one is opened and
    /// read.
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
        // a TUF keyboard takes its colour through ASUS's ACPI interface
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

    /// The keyboard paired to the ROG Omni receiver, under its own product ID.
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

    /// A protocol device's name; the Omni receiver shows its paired mouse's.
    fn name(&self, d: &Driven) -> String {
        match self.omni.as_deref().and_then(mouse::omni_mouse) {
            Some(m) if (d.vid, d.pid) == (mouse::VID, mouse::OMNI_PID) => {
                format!("{m} (Omni receiver)")
            }
            _ => d.name.to_string(),
        }
    }

    /// The RAM modules as one board while RAM lighting is on. The bus is searched once per start; a
    /// failure is reported once.
    fn ram(&mut self, on_event: &impl Fn(Event)) -> Option<Arc<Board>> {
        if !super::smbus::ON.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        if self.ram.is_none() {
            use super::starting::May;
            let may = super::starting::begin(super::starting::RAM);
            if may == May::Later {
                return None; // tried again at the next list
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

    /// Queues a setting for the Slash bar of output `key`.
    pub fn slash(&mut self, key: String, setting: laptop::Kept) {
        self.kept.push((key, setting));
    }

    /// Sets the models picked; the list is read again at once.
    pub fn set_models(&mut self, chosen: Vec<(String, String)>) {
        if chosen != self.models {
            (self.models, self.relist) = (chosen, Instant::now());
        }
    }

    /// Lists the devices when due and tells the UI of a change; returns when to look again.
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
                // no answer: keep the last one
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
                // source ranks: 2 for board and hub families, 3 for laptops and the Omni keyboard;
                // a hub file gives its own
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

    /// The user turned the device at `address` off: a held one may start again.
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
    /// first; empty `colours` turn it dark. Returns whether it shows the last frame, `None` while
    /// unplugged or while the frame before is not taken.
    pub fn send(
        &mut self,
        address: &str,
        colours: &[[u8; 3]],
        on_event: &impl Fn(Event),
    ) -> Option<bool> {
        let key = address.strip_prefix(shimmer_config::USB)?;
        let output = key;
        // a channel's key ends in its part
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
        // another model picked: restart the thread with it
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
                super::starting::end(key); // it failed without stopping the program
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
                Some(b) if file.is_none() => {
                    std::thread::spawn(move || stream::drive_board(&b, &mail))
                }
                _ => {
                    let d = file?;
                    std::thread::spawn(move || stream::drive(d, &mail))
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
    /// Lets each thread finish its last frame, then ends it.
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

/// Whether ASUS's ACPI interface exists, checked once.
fn acpi_present() -> bool {
    static THERE: OnceLock<bool> = OnceLock::new();
    *THERE.get_or_init(|| laptop::Acpi::open().is_ok())
}

/// Opens collection `spec` (feature report ID, shortest, longest length) of laptop device `pid`.
fn open_laptop(
    pid: u16,
    spec: Option<(u8, usize, usize)>,
) -> io::Result<Option<(shimmer_transport::HidPort, usize)>> {
    spec.map(|(id, lo, hi)| shimmer_transport::open_hid_feature(laptop::VID, pid, None, id, lo, hi))
        .transpose()
}

/// The lighting of laptop device `pid`; a collection that cannot be opened is left out.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_that_keeps_failing_waits_longer_each_time() {
        let waits: Vec<u64> = (0..8).map(|n| retry_after(n).as_secs()).collect();
        assert_eq!(waits, [5, 10, 20, 40, 80, 160, 160, 160]);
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
            hid(0x1532, 0x0241, 0, 1, 6), // another interface
            hid(0x1532, 0x0241, 2, 1, 2), // the lighting collection
            hid(0x1532, 0x0241, 2, 1, 2), // listed twice
            hid(0x1532, 0x0053, 0, 1, 2), // also a lamp array
            hid(0x1532, 0x0053, 3, 0x59, 1),
            hid(0x0B05, 0x1A70, 2, 0xFF01, 1), // another interface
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
}
