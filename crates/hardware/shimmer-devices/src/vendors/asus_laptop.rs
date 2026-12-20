//! ASUS laptops: the lighting built into the machine. The keyboard (with its lightbar, logo and
//! rear strip) through its Aura collection or its own lamp array, the Slash bar, the AniMe
//! Matrix, the rear light, the XG Mobile dock light and TUF keyboards through ASUS's ACPI
//! interface. Which of them a laptop has follows from its model name and the keyboard's answer to
//! the backlight query. Every command and its storage: docs/hardware/asus-laptops.md.

use shimmer_transport::Hid;
use std::io;
use std::time::{Duration, Instant};

pub const VID: u16 = 0x0B05;
/// The keyboard's Aura device of each laptop family and of the ROG Ally.
pub const KEYBOARD_PIDS: [u16; 24] = [
    0x1A30, 0x1854, 0x1869, 0x1866, 0x19B6, 0x1822, 0x1837, 0x184A, 0x183D, 0x8502, 0x1807, 0x17E0,
    0x1ABE, 0x1B4C, 0x1B6E, 0x1B2C, 0x8854, 0x1CE7, 0x1CE6, 0x1BF2, 0x1BF3, 0x1CD7, 0x1CD8, 0x4B42,
];
/// The AniMe Matrix, or the Slash bar of the first Slash models.
pub const MATRIX_PID: u16 = 0x193B;
/// The rear window light.
pub const REAR_PID: u16 = 0x18C6;
/// XG Mobile docks.
pub const XGM_PIDS: [u16; 5] = [0x1970, 0x1A9A, 0x1C28, 0x1C29, 0x1BC1];
/// The product ID the TUF keyboard is listed under: it has no USB device of its own.
pub const ACPI_PID: u16 = 0x0000;
/// HID usage page of lamp arrays.
pub const LIGHTING_PAGE: u16 = 0x59;

const AURA: u8 = 0x5D;
const WIDE: u8 = 0x5E;
/// Report ID bases of the keyboard's lamp array reports.
const LAMP_BASES: [u8; 2] = [0x00, 0x40];
/// Lamps in one multi-lamp update.
const LAMPS_PER_UPDATE: usize = 8;
/// Keys of a per-key keyboard in its colour buffer (sent 16 a report), then its zone LEDs.
const KEY_SET: usize = 167;
const KEY_BUFFER: usize = 178;
const REAR_LEDS: usize = 39;
/// Least time between two colours of a keyboard set by its mode command, and of the rear light.
const MODE_GAP: Duration = Duration::from_millis(300);
/// Spacing of keys laid out on a grid, in mm.
const PITCH: f32 = 19.0;

/// The laptop's model as its firmware names it (product and board), matched without case.
#[derive(Clone, Debug, Default)]
pub struct Model(String);

impl Model {
    pub fn new(product: &str, board: &str) -> Self {
        Self(format!("{product} {board}").to_uppercase())
    }

    fn any(&self, names: &[&str]) -> bool {
        names.iter().any(|n| self.0.contains(n))
    }

    /// A TUF laptop: its keyboard takes colours through the ACPI interface.
    pub fn tuf(&self) -> bool {
        self.any(&["TUF", "TX GAMING", "TX AIR"])
    }

    /// The keyboard is lit through ACPI (or is white only), never through USB.
    fn acpi(&self) -> bool {
        self.tuf()
            || self.any(&[
                "VIVOBOOK",
                "ZENBOOK",
                "PROART",
                "EXPERTBOOK",
                " V16",
                "ASUSLAPTOP",
            ])
    }

    fn slash_long(&self) -> bool {
        self.any(&["GA405", "GU405", "GU606", "GX651"])
    }

    fn slash(&self) -> bool {
        self.any(&["GA403", "GU605", "GA605"]) || self.slash_long()
    }

    fn matrix(&self) -> Option<Matrix> {
        if !self.any(&["GA401", "GA402", "GU604V", "G835", "G815", "G635", "G615"]) {
            return None;
        }
        Some(if self.any(&["G635", "G615", "G835", "G815"]) {
            Matrix::Strix
        } else if self.any(&["GU604"]) {
            Matrix::Gu604
        } else if self.any(&["401"]) {
            Matrix::Ga401
        } else {
            Matrix::Ga402
        })
    }

    fn lamps(&self) -> bool {
        self.any(&[
            "G614", "G615", "G634", "G635", "G814", "G815", "G834", "G835",
        ]) || self.slash()
    }

    fn no_direct(&self) -> bool {
        self.any(&["GA503", "GU502"]) || self.slash()
    }

    fn strix(&self) -> bool {
        self.any(&["STRIX", "SCAR", "G703G"])
    }

    fn white(&self) -> bool {
        self.any(&[
            "GA401", "FX517Z", "FX516P", "X13", "GZ301VIC", "FA617N", "FA617X", "GA502IU",
            "HN7306", "H760", "H740", "M6500X",
        ])
    }

    fn z13(&self) -> bool {
        self.any(&["Z13"])
    }
}

/// How the keyboard takes colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Keyboard {
    /// Its lamp array, driven directly: report IDs from `base`, feature reports `len` bytes.
    Lamps { base: u8, len: usize },
    /// Every key and zone LED from one colour buffer.
    PerKey,
    /// Four keyboard zones and the lightbar; `old` keyboards start direct mode differently,
    /// `flipped` ones have the lightbar wired the other way round.
    Zones { old: bool, flipped: bool },
    /// One colour.
    Single,
    /// One colour through its static mode command (no direct mode); `white` keyboards take red
    /// only.
    Static { white: bool },
}

/// The AniMe Matrix sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Matrix {
    Ga401,
    Ga402,
    Gu604,
    Strix,
}

impl Matrix {
    /// Rows, LEDs, LEDs per report, full rows and the first address.
    fn shape(self) -> (usize, usize, usize, usize, usize) {
        match self {
            Matrix::Ga401 => (55, 1245, 410, 5, 1),
            Matrix::Ga402 => (61, 1450, 490, 11, 0),
            Matrix::Gu604 => (92, 1711, 630, 9, 0),
            Matrix::Strix => (68, 810, 490, 29, 0),
        }
    }

    fn width(self, y: usize) -> usize {
        match self {
            Matrix::Ga401 => 33,
            Matrix::Gu604 => 39,
            Matrix::Strix => 1 + y / 2,
            Matrix::Ga402 => 34,
        }
    }

    fn first(self, y: usize) -> usize {
        let full = self.shape().3;
        let short_even = match self {
            Matrix::Ga401 => y < 5 && y % 2 == 0,
            Matrix::Gu604 => y < 9 && y % 2 == 0,
            _ => false,
        };
        if short_even {
            1
        } else {
            y.saturating_sub(full).div_ceil(2)
        }
    }

    fn pitch(self, y: usize) -> usize {
        match (self, y) {
            (Matrix::Ga401, 0 | 2 | 4) => 33,
            (Matrix::Ga401, 1 | 3) => 35,
            (Matrix::Ga401, _) => 36 - y / 2,
            (Matrix::Gu604, 0 | 2 | 4 | 6 | 8) => 38,
            (Matrix::Gu604, 1 | 3 | 5 | 7 | 9) => 39,
            _ => self.width(y).saturating_sub(self.first(y)),
        }
    }

    /// Each LED's address in the display buffer and its place (column, row) on the lid.
    fn leds(self) -> Vec<(usize, [usize; 2])> {
        let (rows, count, _, _, start) = self.shape();
        let mut out = Vec::new();
        let mut row_start = start;
        for y in 0..rows {
            let first = self.first(y);
            for x in first..self.width(y) {
                let address = row_start + x - first;
                if address < count {
                    out.push((address, [2 * x + y % 2, y]));
                }
            }
            row_start += self.pitch(y);
        }
        out
    }
}

/// What an output of a laptop lights.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Keys,
    Lightbar,
    Logo,
    RearStrip,
    Slash,
    Matrix,
    RearLight,
    Dock,
    Acpi,
}

/// One output: its key's last part, its name, LEDs and their places in mm (empty: a strip).
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub part: Part,
    pub key: &'static str,
    pub name: &'static str,
    pub leds: u16,
    pub spots: Vec<[f32; 2]>,
}

/// What a laptop device lights and how, read once when it is found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub outputs: Vec<Output>,
    pub keyboard: Option<Keyboard>,
    /// The Slash bar: its report ID and segments.
    pub slash: Option<(u8, usize)>,
    pub matrix: Option<Matrix>,
    /// The keyboard's lamps as (x, y) in mm from the array's centre, in lamp order.
    lamp_spots: Vec<[f32; 2]>,
}

/// The name of a device this module drives, for the laptop `model`; none for another device.
pub fn product(vid: u16, pid: u16, model: &Model) -> Option<&'static str> {
    if vid != VID {
        return None;
    }
    match pid {
        0x1ABE | 0x1B4C if model.any(&["RC7"]) => Some("ROG Ally"),
        p if KEYBOARD_PIDS.contains(&p) && !model.acpi() => Some("ASUS laptop keyboard"),
        MATRIX_PID if model.slash() => Some("ASUS Slash lighting"),
        MATRIX_PID if model.matrix().is_some() => Some("ASUS AniMe Matrix"),
        REAR_PID if model.z13() => Some("ASUS rear light"),
        p if XGM_PIDS.contains(&p) => Some("ASUS XG Mobile"),
        _ => None,
    }
}

/// The collections a device of product `pid` needs, as (feature report ID, shortest, longest):
/// the Aura collection, then a wide one (Slash, Matrix, dock); `lamps` says whether the lamp array
/// collection is wanted too.
pub fn collections(
    pid: u16,
    model: &Model,
) -> (Option<(u8, usize, usize)>, Option<(u8, usize, usize)>, bool) {
    match pid {
        MATRIX_PID => (None, Some((WIDE, 128, usize::MAX)), false),
        REAR_PID => (Some((AURA, 2, 127)), None, false),
        p if XGM_PIDS.contains(&p) => (None, Some((WIDE, 300, usize::MAX)), false),
        ACPI_PID => (None, None, false),
        _ => (
            Some((AURA, 2, 127)),
            model.slash().then_some((AURA, 128, usize::MAX)),
            model.lamps(),
        ),
    }
}

/// The keyboard's answer to the backlight query: (type, feature bits 1, feature bits 2), none
/// when it gave none.
pub fn probe<H: Hid>(aura: &mut H, len: usize) -> Option<(u8, u8, u8)> {
    let query = [AURA, 0x05, 0x20, 0x31, 0x00, 0x20];
    for out in [&[AURA, 0xB9][..], &asus_tech(AURA), &query] {
        aura.write(out).ok()?;
    }
    let mut r = vec![0u8; len.max(18)];
    r[0] = AURA;
    aura.get_feature(&mut r).ok()?;
    (r[..4] == query[..4]).then_some((r[9], r[13], r[14]))
}

fn asus_tech(id: u8) -> Vec<u8> {
    std::iter::once(id).chain(*b"ASUS Tech.Inc.").collect()
}

/// The lamp array's report ID base and lamp places in µm, read from it.
pub fn read_lamps<H: Hid>(lamps: &mut H, len: usize) -> Option<(u8, Vec<[i32; 2]>)> {
    for base in LAMP_BASES {
        let mut attr = vec![0u8; len];
        attr[0] = base + 1;
        if lamps.get_feature(&mut attr).is_err() || attr[0] != base + 1 {
            continue;
        }
        let count = usize::from(u16::from_le_bytes([attr[1], attr[2]]));
        if count == 0 || count > 512 {
            continue;
        }
        let mut places = Vec::with_capacity(count);
        for i in 0..count {
            let mut req = vec![0u8; len];
            req[..3].copy_from_slice(&[base + 2, i as u8, (i >> 8) as u8]);
            lamps.send_feature(&req).ok()?;
            let mut resp = vec![0u8; len];
            resp[0] = base + 3;
            lamps.get_feature(&mut resp).ok()?;
            let at =
                |o: usize| i32::from_le_bytes([resp[o], resp[o + 1], resp[o + 2], resp[o + 3]]);
            places.push([at(3), at(7)]);
        }
        return Some((base, places));
    }
    None
}

impl Layout {
    /// Whether output `i` takes one brightness per LED and no colour: the Slash bar, the
    /// Matrix, the dock and a white-only keyboard.
    pub fn mono(&self, i: usize) -> bool {
        self.outputs.get(i).is_some_and(|o| match o.part {
            Part::Slash | Part::Matrix | Part::Dock => true,
            Part::Keys => matches!(self.keyboard, Some(Keyboard::Static { white: true })),
            _ => false,
        })
    }

    /// The layout of a device of product `pid`: `probe` is the keyboard's answer to the backlight
    /// query, `lamps` its lamp array (report base, feature length, lamp places in µm), `wide` the
    /// length of its wide collection's reports when it has one.
    pub fn new(
        pid: u16,
        model: &Model,
        probe: Option<(u8, u8, u8)>,
        lamps: Option<(u8, usize, &[[i32; 2]])>,
        wide: Option<usize>,
    ) -> Self {
        let mut l = Layout::default();
        let out = |part, key, name, leds: usize, spots| Output {
            part,
            key,
            name,
            leds: leds as u16,
            spots,
        };
        match pid {
            ACPI_PID => l
                .outputs
                .push(out(Part::Acpi, "keyboard", "keyboard", 1, Vec::new())),
            REAR_PID => l
                .outputs
                .push(out(Part::RearLight, "light", "rear light", 1, Vec::new())),
            p if XGM_PIDS.contains(&p) => {
                l.outputs
                    .push(out(Part::Dock, "light", "light", 1, Vec::new()))
            }
            MATRIX_PID => {
                if let Some(len) = wide {
                    l.wide_part(model, WIDE, len);
                }
            }
            _ => {
                l.keyboard(model, probe, lamps);
                if let Some(len) = wide {
                    l.wide_part(model, AURA, len);
                }
            }
        }
        l
    }

    fn wide_part(&mut self, model: &Model, id: u8, len: usize) {
        if model.slash() && len >= 128 {
            let segments = if model.slash_long() { 35 } else { 7 };
            self.slash = Some((id, segments));
            self.outputs.push(Output {
                part: Part::Slash,
                key: "slash",
                name: "Slash",
                leds: segments as u16,
                spots: Vec::new(),
            });
        } else if let Some(m) = model.matrix().filter(|_| id == WIDE && len >= 640) {
            self.matrix = Some(m);
            let leds = m.leds();
            let spots = centred(leds.iter().map(|l| [l.1[0] as f32, l.1[1] as f32]), 2.2);
            self.outputs.push(Output {
                part: Part::Matrix,
                key: "matrix",
                name: "AniMe Matrix",
                leds: leds.len() as u16,
                spots,
            });
        }
    }

    fn keyboard(
        &mut self,
        model: &Model,
        probe: Option<(u8, u8, u8)>,
        lamps: Option<(u8, usize, &[[i32; 2]])>,
    ) {
        const LOGO: u8 = 0x01;
        const LIGHTBAR: u8 = 0x02;
        const REARGLOW: u8 = 0x80;
        const ONE_ZONE_RED: u8 = 0x10;
        let keys = |leds: usize, spots| Output {
            part: Part::Keys,
            key: "keyboard",
            name: "keyboard",
            leds: leds as u16,
            spots,
        };
        if let Some((base, len, places)) = lamps.filter(|_| model.lamps()) {
            self.keyboard = Some(Keyboard::Lamps { base, len });
            self.lamp_spots = centred(places.iter().map(|p| [p[0] as f32, p[1] as f32]), 0.001);
            self.outputs
                .push(keys(places.len(), self.lamp_spots.clone()));
            return;
        }
        let (kind, mut feat1, feat2) = probe.unwrap_or((0, 0, 0));
        // white only, by model or by the one-zone red effect bit of a known kind (four zones,
        // per key, one zone): one brightness, static mode
        let white = model.white() || (matches!(kind, 2..=4) && feat2 & ONE_ZONE_RED != 0);
        if model.no_direct() || white {
            self.keyboard = Some(Keyboard::Static { white });
            self.outputs.push(keys(1, Vec::new()));
            return;
        }
        let old = feat1 == 0 && model.strix();
        if old {
            feat1 = LOGO | LIGHTBAR;
        }
        let lightbar = feat1 & (LIGHTBAR | LOGO) != 0;
        let bar = |leds| Output {
            part: Part::Lightbar,
            key: "lightbar",
            name: "lightbar",
            leds,
            spots: Vec::new(),
        };
        match kind {
            0x02 => {
                self.keyboard = Some(Keyboard::Zones {
                    old,
                    flipped: model.any(&["G513"]),
                });
                self.outputs
                    .push(keys(4, grid((0..4).map(|x| [x as f32 * 4.0, 0.0]))));
                if lightbar {
                    self.outputs.push(bar(6));
                }
            }
            0x03 => {
                self.keyboard = Some(Keyboard::PerKey);
                let spots = grid(
                    KEY_ROWS
                        .iter()
                        .enumerate()
                        .flat_map(|(y, row)| (0..row.len()).map(move |x| [x as f32, y as f32])),
                );
                self.outputs.push(keys(spots.len(), spots));
                if lightbar {
                    self.outputs.push(bar(LIGHTBAR_IDS.len() as u16));
                }
                if feat1 & LOGO != 0 || model.z13() {
                    self.outputs.push(Output {
                        part: Part::Logo,
                        key: "logo",
                        name: "logo and lid",
                        leds: LOGO_IDS.len() as u16,
                        spots: Vec::new(),
                    });
                }
                if feat1 & REARGLOW != 0 {
                    self.outputs.push(Output {
                        part: Part::RearStrip,
                        key: "rear",
                        name: "rear strip",
                        leds: REAR_LEDS as u16,
                        spots: Vec::new(),
                    });
                }
            }
            _ => {
                self.keyboard = Some(Keyboard::Single);
                self.outputs.push(keys(1, Vec::new()));
            }
        }
    }
}

/// Places on a key grid, in mm from their centre.
fn grid(at: impl Iterator<Item = [f32; 2]>) -> Vec<[f32; 2]> {
    centred(at, PITCH)
}

/// Places scaled by `scale`, then moved so their box is centred on 0.
fn centred(at: impl Iterator<Item = [f32; 2]>, scale: f32) -> Vec<[f32; 2]> {
    let at: Vec<[f32; 2]> = at.map(|p| [p[0] * scale, p[1] * scale]).collect();
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in &at {
        for i in 0..2 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    at.iter().map(|p| [p[0] - mid[0], p[1] - mid[1]]).collect()
}

/// The keys of a per-key keyboard by row (top row of media keys first), as their places in its
/// colour buffer; the last row holds keys only some models have.
const KEY_ROWS: [&[u8]; 8] = [
    &[2, 3, 4, 5, 6],
    &[
        21, 23, 24, 25, 26, 28, 29, 30, 31, 33, 34, 35, 36, 37, 38, 39, 40, 41,
    ],
    &[
        42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62,
    ],
    &[
        63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 79, 80, 81, 82, 83,
    ],
    &[
        84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97, 98, 99, 100, 101, 102, 103, 104,
    ],
    &[
        105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117, 118, 119, 139, 121, 122,
        123, 124, 125,
    ],
    &[
        126, 127, 128, 129, 131, 135, 136, 137, 138, 159, 160, 161, 142, 144, 145, 146,
    ],
    &[120, 140, 141, 143],
];
/// The lightbar, left to right, and the keystone, logo and lid LEDs.
const LIGHTBAR_IDS: [u8; 6] = [174, 173, 172, 171, 170, 169];
const LOGO_IDS: [u8; 4] = [0, 167, 176, 177];

/// Turns a colour into one brightness (white LEDs).
fn luma(c: [u8; 3]) -> u8 {
    ((u32::from(c[0]) * 299 + u32::from(c[1]) * 587 + u32::from(c[2]) * 114) / 1000) as u8
}

/// Pads `bytes` with zeros to `len`.
fn report(bytes: &[u8], len: usize) -> Vec<u8> {
    let mut r = bytes.to_vec();
    r.resize(len.max(bytes.len()), 0);
    r
}

/// A setting the Slash bar keeps itself, also while no app runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kept {
    /// Lit on battery power.
    Battery(bool),
    /// Lit with the lid closed.
    Lid(bool),
    /// Dimmed below `level` percent of battery (100: always); `switched` when the switch itself
    /// changed, which also sets the bar's own record of it.
    Dim { on: bool, level: u8, switched: bool },
}

/// The opened collections of one laptop device and what was last sent to them.
pub struct Driver<H: Hid> {
    pub layout: Layout,
    aura: Option<(H, usize)>,
    lamps: Option<H>,
    wide: Option<(H, usize)>,
    acpi: Option<Acpi>,
    last: Option<Instant>,
    shown: Vec<Vec<[u8; 3]>>,
}

impl<H: Hid> Driver<H> {
    pub fn new(
        layout: Layout,
        aura: Option<(H, usize)>,
        lamps: Option<H>,
        wide: Option<(H, usize)>,
        acpi: Option<Acpi>,
    ) -> Self {
        Self {
            layout,
            aura,
            lamps,
            wide,
            acpi,
            last: None,
            shown: Vec::new(),
        }
    }

    fn aura(&mut self, bytes: &[u8]) -> io::Result<()> {
        match &mut self.aura {
            Some((h, len)) => h.send_feature(&report(bytes, *len)),
            None => Ok(()),
        }
    }

    fn wide(&mut self, bytes: &[u8]) -> io::Result<()> {
        match &mut self.wide {
            Some((h, len)) => h.send_feature(&report(bytes, *len)),
            None => Ok(()),
        }
    }

    fn lamp(&mut self, bytes: &[u8]) -> io::Result<()> {
        let len = match self.layout.keyboard {
            Some(Keyboard::Lamps { len, .. }) => len,
            _ => return Ok(()),
        };
        match &mut self.lamps {
            Some(h) => h.send_feature(&report(bytes, len)),
            None => Ok(()),
        }
    }

    /// Takes the lighting from the firmware's own effects: direct mode, the lamp array's host
    /// control, the Slash bar's custom pattern, the Matrix display, the dock's init.
    pub fn start(&mut self) -> io::Result<()> {
        match self.layout.keyboard {
            Some(Keyboard::Lamps { base, .. }) => {
                self.aura(&[AURA, 0xC0, 0x03, 0x01])?;
                self.lamp(&[base + 6, 0x01])?;
                self.lamp(&[base + 6, 0x00])?;
            }
            Some(Keyboard::PerKey) => self.aura(&[AURA, 0xBC, 0x00])?,
            Some(Keyboard::Zones { old, .. }) => self.aura(&[AURA, 0xBC, u8::from(!old)])?,
            Some(Keyboard::Single) => self.aura(&[AURA, 0xBC, 0x01])?,
            _ => {}
        }
        if matches!(
            self.layout.keyboard,
            Some(Keyboard::PerKey | Keyboard::Zones { .. } | Keyboard::Single)
        ) {
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Some((id, _)) = self.layout.slash {
            for p in [
                &asus_tech(id)[..],
                &[id, 0xC2],
                &[id, 0xD1, 0x01, 0x00, 0x01],
                &[id, 0xD8, 0x02, 0x00, 0x01, 0x00],
            ] {
                self.wide(p)?;
            }
            self.slash_custom(id)?;
        }
        if self.layout.matrix.is_some() {
            for p in [
                &asus_tech(WIDE)[..],
                &[WIDE, 0xC3, 0x01, 0x00],
                &[WIDE, 0xC0, 0x04, 0x03],
                &[WIDE, 0xC4, 0x01, 0x80],
            ] {
                self.wide(p)?;
            }
        }
        if self.layout.outputs.iter().any(|o| o.part == Part::Dock) {
            self.wide(&asus_tech(WIDE))?;
            self.wide(&[WIDE, 0xE4, 0x02])?;
        }
        Ok(())
    }

    /// Selects the Slash bar's custom pattern, which the frames fill.
    fn slash_custom(&mut self, id: u8) -> io::Result<()> {
        for p in [
            &[id, 0xD2, 0x02, 0x01, 0x08, 0xAC][..],
            &[
                id, 0xD3, 0x03, 0x01, 0x08, 0xAC, 0xFF, 0xFF, 0x01, 0x05, 0xFF, 0xFF,
            ],
            &[id, 0xD4, 0x00, 0x00, 0x01, 0xAC],
        ] {
            self.wide(p)?;
        }
        Ok(())
    }

    /// Sends one setting the Slash bar keeps, on the user's change and never with the frames.
    pub fn keep(&mut self, k: Kept) -> io::Result<()> {
        let Some((id, _)) = self.layout.slash else {
            return Ok(());
        };
        let off = |on: bool| if on { 0x00 } else { 0x80 };
        match k {
            Kept::Battery(on) => self.wide(&[id, 0xD8, 0x01, 0x00, 0x01, off(on)]),
            Kept::Lid(on) => self.wide(&[id, 0xD8, 0x00, 0x00, 0x02, 0xA5, off(on)]),
            Kept::Dim {
                on,
                level,
                switched,
            } => {
                let level = if level >= 100 { 0xFF } else { level };
                self.wide(&[id, 0xD5, 0x00, 0x00, 0x03, off(on), level])?;
                if switched {
                    self.slash_flag(id, 0xA8, on)?;
                    // reading a record selects it: the frames' pattern is selected again
                    self.slash_custom(id)?;
                }
                Ok(())
            }
        }
    }

    /// Sets the flag byte of one of the Slash bar's records: the record is read and written back
    /// with only that byte changed; an empty record is left alone.
    fn slash_flag(&mut self, id: u8, record: u8, on: bool) -> io::Result<()> {
        let Some((h, len)) = &mut self.wide else {
            return Ok(());
        };
        let ask = report(&[id, 0xD2, 0x02, 0x01, 0x08, record], *len);
        h.send_feature(&ask)?;
        let mut r = ask;
        h.get_feature(&mut r)?;
        if r[6..12].iter().all(|&b| b == 0) {
            return Ok(());
        }
        r[1..3].copy_from_slice(&[0xD3, 0x03]);
        r[8] = u8::from(on);
        h.send_feature(&r)
    }

    /// Sends the colours of each output (in `layout.outputs` order); false when nothing went out
    /// (a colour set by a mode command too soon after the last).
    pub fn frame(&mut self, colours: &[Vec<[u8; 3]>]) -> io::Result<bool> {
        let paced = matches!(self.layout.keyboard, Some(Keyboard::Static { .. }))
            || self
                .layout
                .outputs
                .iter()
                .any(|o| matches!(o.part, Part::RearLight | Part::Acpi));
        let now = Instant::now();
        if paced && self.last.is_some_and(|t| now - t < MODE_GAP) {
            return Ok(false);
        }
        self.last = Some(now);
        let outputs = self.layout.outputs.clone();
        let of = |part: Part| {
            outputs
                .iter()
                .position(|o| o.part == part)
                .and_then(|i| colours.get(i))
                .map_or(&[][..], |c| c.as_slice())
        };
        let first = |part| of(part).first().copied().unwrap_or_default();
        match self.layout.keyboard {
            Some(Keyboard::Lamps { base, .. }) => {
                let keys = of(Part::Keys);
                let n = self.layout.lamp_spots.len();
                for start in (0..n).step_by(LAMPS_PER_UPDATE) {
                    let count = (n - start).min(LAMPS_PER_UPDATE);
                    let mut r = vec![0u8; 3 + LAMPS_PER_UPDATE * 6];
                    r[..3].copy_from_slice(&[base + 4, count as u8, u8::from(start + count >= n)]);
                    for i in 0..count {
                        let lamp = start + i;
                        r[3 + i * 2..5 + i * 2].copy_from_slice(&(lamp as u16).to_le_bytes());
                        let c = keys.get(lamp).copied().unwrap_or_default();
                        let at = 3 + LAMPS_PER_UPDATE * 2 + i * 4;
                        r[at..at + 4].copy_from_slice(&[c[0], c[1], c[2], 0xFF]);
                    }
                    self.lamp(&r)?;
                }
            }
            Some(Keyboard::PerKey) => {
                let mut buf = [0u8; KEY_BUFFER * 3];
                let mut put = |ids: &mut dyn Iterator<Item = u8>, c: &[[u8; 3]]| {
                    for (id, c) in ids.zip(c) {
                        let at = usize::from(id) * 3;
                        buf[at..at + 3].copy_from_slice(c);
                    }
                };
                put(
                    &mut KEY_ROWS.iter().flat_map(|r| r.iter().copied()),
                    of(Part::Keys),
                );
                put(&mut LIGHTBAR_IDS.iter().copied(), of(Part::Lightbar));
                put(&mut LOGO_IDS.iter().copied(), of(Part::Logo));
                for start in (0..KEY_SET).step_by(16) {
                    let count = (KEY_SET - start).min(16);
                    let mut r = vec![
                        AURA,
                        0xBC,
                        0x00,
                        0x01,
                        0x01,
                        0x01,
                        start as u8,
                        count as u8,
                        0x00,
                    ];
                    r.extend_from_slice(&buf[start * 3..(start + count) * 3]);
                    self.aura(&r)?;
                    std::thread::sleep(Duration::from_millis(1));
                }
                let mut r = vec![AURA, 0xBC, 0x00, 0x01, 0x04, 0x00, 0x00, 0x00, 0x00];
                r.extend_from_slice(&buf[KEY_SET * 3..]);
                self.aura(&r)?;
                let rear = of(Part::RearStrip);
                if !rear.is_empty() {
                    for start in (0..REAR_LEDS).step_by(16) {
                        let count = (REAR_LEDS - start).min(16);
                        let mut r = vec![
                            AURA,
                            0xBC,
                            0x00,
                            0x01,
                            0x05,
                            0x00,
                            start as u8 + 1,
                            count as u8,
                            0x00,
                        ];
                        for i in start..start + count {
                            r.extend_from_slice(&rear.get(i).copied().unwrap_or_default());
                        }
                        self.aura(&r)?;
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
            }
            Some(Keyboard::Zones { flipped, .. }) => {
                let (keys, bar) = (of(Part::Keys), of(Part::Lightbar));
                let key = |i: usize| keys.get(i).copied().unwrap_or_default();
                let mut r = vec![AURA, 0xBC, 0x00, 0x01, 0x04, 0x00, 0x00, 0x00, 0x00];
                for c in [key(0), key(1), key(2), key(3), key(0), key(0)] {
                    r.extend_from_slice(&c);
                }
                // wire order of the lightbar: right to left, or left to right when flipped
                for w in 0..6 {
                    let led = if flipped { w } else { 5 - w };
                    r.extend_from_slice(&bar.get(led).copied().unwrap_or_default());
                }
                self.aura(&r)?;
            }
            Some(Keyboard::Single) => {
                let c = first(Part::Keys);
                self.aura(&[AURA, 0xBC, 0x01, 0x01, 0, 0, 0, 0, 0, c[0], c[1], c[2]])?;
            }
            Some(Keyboard::Static { white }) => {
                let c = first(Part::Keys);
                self.aura(&mode_colour(c, white))?;
                self.aura(&[AURA, 0xB5, 0x00, 0x00, 0x00])?;
            }
            None => {}
        }
        if let Some((id, segments)) = self.layout.slash {
            let mut r = vec![id, 0xD3, 0x00, 0x00, segments as u8];
            r.extend(
                of(Part::Slash)
                    .iter()
                    .map(|&c| luma(c))
                    .chain(std::iter::repeat(0))
                    .take(segments),
            );
            self.wide(&r)?;
        }
        if let Some(m) = self.layout.matrix {
            let (_, count, page, _, _) = m.shape();
            let mut display = vec![0u8; count];
            for ((address, _), &c) in m.leds().iter().zip(of(Part::Matrix)) {
                display[*address] = luma(c);
            }
            for start in (0..count).step_by(page) {
                let end = (start + page).min(count);
                let mut r = vec![WIDE, 0xC0, 0x02];
                r.extend_from_slice(&((start + 1) as u16).to_le_bytes());
                r.extend_from_slice(&((end - start) as u16).to_le_bytes());
                r.extend_from_slice(&display[start..end]);
                self.wide(&r)?;
            }
            self.wide(&[WIDE, 0xC0, 0x03])?;
        }
        if self
            .layout
            .outputs
            .iter()
            .any(|o| o.part == Part::RearLight)
        {
            let c = first(Part::RearLight);
            if let Some((h, _)) = &mut self.aura {
                h.write(&mode_colour(c, false))?;
                h.write(&[AURA, 0xB5, 0x00, 0x00, 0x00])?;
            }
        }
        if self.layout.outputs.iter().any(|o| o.part == Part::Dock) {
            let on = luma(first(Part::Dock)) >= 64;
            let was = self
                .shown
                .first()
                .and_then(|c| c.first())
                .is_some_and(|&c| luma(c) >= 64);
            if self.shown.is_empty() || on != was {
                self.wide(&[WIDE, 0xC5, if on { 0x50 } else { 0x00 }])?;
                self.wide(&[WIDE, 0xBD, 0x00, u8::from(on)])?;
            }
        }
        if let Some(acpi) = &self.acpi {
            acpi.keyboard(first(Part::Acpi))?;
        }
        self.shown = colours.to_vec();
        Ok(true)
    }
}

/// The static mode command with colour `c` at normal speed; black is sent as the dimmest grey,
/// since black asks for random colours. White keyboards take their brightness on red.
fn mode_colour(c: [u8; 3], white: bool) -> [u8; 13] {
    let c = if white { [luma(c), 0, 0] } else { c };
    let c = if c == [0; 3] {
        [1, if white { 0 } else { 1 }, if white { 0 } else { 1 }]
    } else {
        c
    };
    [
        AURA, 0xB3, 0x00, 0x00, c[0], c[1], c[2], 0xEB, 0x00, 0x00, c[0], c[1], c[2],
    ]
}

/// ASUS's ACPI interface (the ATKACPI device of ASUS System Control Interface), used only to
/// set the TUF keyboard's colour.
pub struct Acpi(isize);

/// The ACPI devices of the TUF keyboard colour: the first model, then the later one.
const TUF_KB: [u32; 2] = [0x0010_0056, 0x0010_005A];

impl Acpi {
    /// Opens the interface; fails on a PC without it.
    #[cfg_attr(feature = "sim", allow(unused, unreachable_code))]
    pub fn open() -> io::Result<Self> {
        #[cfg(feature = "sim")]
        return Err(io::Error::other("no ACPI interface in a simulation"));
        use windows::Win32::Foundation::GENERIC_READ;
        use windows::Win32::Foundation::GENERIC_WRITE;
        use windows::Win32::Storage::FileSystem::*;
        // SAFETY: a constant NUL-terminated path; the handle is closed on drop
        let h = unsafe {
            CreateFileW(
                windows::core::w!(r"\\.\ATKACPI"),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }
        .map_err(io::Error::other)?;
        Ok(Self(h.0 as isize))
    }

    /// Sets the keyboard colour without saving it (B3), on the first device that takes it.
    fn keyboard(&self, c: [u8; 3]) -> io::Result<()> {
        for dev in TUF_KB {
            if self.devs(dev, &[0xB3, 0x00, c[0], c[1], c[2], 0x00])? == 1 {
                break;
            }
        }
        Ok(())
    }

    /// The DEVS method: sets device `dev` to `args`; returns the firmware's result.
    fn devs(&self, dev: u32, args: &[u8]) -> io::Result<i32> {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::IO::DeviceIoControl;
        const CONTROL: u32 = 0x0022_240C;
        const DEVS: u32 = 0x5356_4544;
        let mut input = Vec::with_capacity(12 + args.len());
        input.extend_from_slice(&DEVS.to_le_bytes());
        input.extend_from_slice(&((4 + args.len()) as u32).to_le_bytes());
        input.extend_from_slice(&dev.to_le_bytes());
        input.extend_from_slice(args);
        let mut out = [0u8; 16];
        // SAFETY: both buffers outlive the call and their lengths are given
        unsafe {
            DeviceIoControl(
                HANDLE(self.0 as _),
                CONTROL,
                Some(input.as_ptr().cast()),
                input.len() as u32,
                Some(out.as_mut_ptr().cast()),
                out.len() as u32,
                None,
                None,
            )
        }
        .map_err(io::Error::other)?;
        Ok(i32::from_le_bytes([out[0], out[1], out[2], out[3]]))
    }
}

impl Drop for Acpi {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateFileW and is closed once
        let _ = unsafe {
            windows::Win32::Foundation::CloseHandle(windows::Win32::Foundation::HANDLE(self.0 as _))
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shimmer_transport::Record;

    fn g14() -> Model {
        Model::new("ROG Zephyrus G14 GA403UV_GA403UV", "GA403UV")
    }

    #[test]
    fn models_pick_their_parts() {
        let g14 = g14();
        assert_eq!(product(VID, 0x19B6, &g14), Some("ASUS laptop keyboard"));
        assert_eq!(product(VID, MATRIX_PID, &g14), Some("ASUS Slash lighting"));
        let tuf = Model::new("ASUS TUF Gaming A15 FA507NV", "FA507NV");
        assert_eq!(
            product(VID, 0x19B6, &tuf),
            None,
            "TUF keyboards go through ACPI"
        );
        let ga402 = Model::new("ROG Zephyrus G14 GA402RJ", "GA402RJ");
        assert_eq!(product(VID, MATRIX_PID, &ga402), Some("ASUS AniMe Matrix"));
        assert_eq!(
            product(VID, MATRIX_PID, &Model::new("ROG Strix G16 G614JV", "")),
            None
        );
    }

    #[test]
    fn a_g14_keyboard_with_a_lamp_array_is_lit_through_it() {
        let places = [[0, 0], [19_000, 0], [38_000, 19_000]];
        let l = Layout::new(
            0x19B6,
            &g14(),
            Some((4, 0, 0)),
            Some((0x40, 64, &places)),
            None,
        );
        assert_eq!(
            l.keyboard,
            Some(Keyboard::Lamps {
                base: 0x40,
                len: 64
            })
        );
        assert_eq!(l.outputs[0].leds, 3);
        assert_eq!(l.outputs[0].spots[0], [-19.0, -9.5]);
        let mut d = Driver::new(
            l,
            Some((Record::default(), 64)),
            Some(Record::default()),
            None,
            None,
        );
        d.start().unwrap();
        d.frame(&[vec![[1, 2, 3], [4, 5, 6], [7, 8, 9]]]).unwrap();
        let aura = &d.aura.as_ref().unwrap().0.sent;
        assert_eq!(aura[0][..4], [0x5D, 0xC0, 0x03, 0x01]);
        let lamps = &d.lamps.as_ref().unwrap().sent;
        assert_eq!(lamps[0][..2], [0x46, 0x01]);
        assert_eq!(lamps[1][..2], [0x46, 0x00]);
        // one update: 3 lamps, complete; IDs 0..2; colours with full intensity
        assert_eq!(lamps[2][..9], [0x44, 3, 1, 0, 0, 1, 0, 2, 0]);
        assert_eq!(
            lamps[2][19..31],
            [1, 2, 3, 0xFF, 4, 5, 6, 0xFF, 7, 8, 9, 0xFF]
        );
        assert_eq!(lamps[2].len(), 64);
    }

    #[test]
    fn a_g14_without_a_lamp_array_takes_its_static_colour() {
        let l = Layout::new(0x19B6, &g14(), None, None, None);
        assert_eq!(l.keyboard, Some(Keyboard::Static { white: false }));
        let mut d = Driver::new(l, Some((Record::default(), 64)), None, None, None);
        d.frame(&[vec![[0, 0, 0]]]).unwrap();
        let sent = &d.aura.as_ref().unwrap().0.sent;
        assert_eq!(
            sent[0][..13],
            [0x5D, 0xB3, 0, 0, 1, 1, 1, 0xEB, 0, 0, 1, 1, 1]
        );
        assert_eq!(sent[1][..5], [0x5D, 0xB5, 0, 0, 0]);
        assert!(
            !d.frame(&[vec![[9, 0, 0]]]).unwrap(),
            "too soon after the last"
        );
    }

    #[test]
    fn slash_segments_take_brightness() {
        let l = Layout::new(MATRIX_PID, &g14(), None, None, Some(128));
        assert_eq!(l.slash, Some((0x5E, 7)));
        let mut d = Driver::new(l, None, None, Some((Record::default(), 128)), None);
        d.start().unwrap();
        d.frame(&[vec![[255, 255, 255], [255, 0, 0]]]).unwrap();
        let sent = &d.wide.as_ref().unwrap().0.sent;
        assert_eq!(sent.len(), 8);
        assert!(sent.iter().all(|r| r.len() == 128 && r[0] == 0x5E));
        assert_eq!(sent[3][..6], [0x5E, 0xD8, 0x02, 0x00, 0x01, 0x00]);
        assert_eq!(sent[7][..12], [0x5E, 0xD3, 0, 0, 7, 255, 76, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn slash_keeps_its_settings() {
        let l = Layout::new(MATRIX_PID, &g14(), None, None, Some(128));
        assert!(l.mono(0));
        let mut d = Driver::new(l, None, None, Some((Record::default(), 128)), None);
        d.keep(Kept::Battery(true)).unwrap();
        d.keep(Kept::Lid(false)).unwrap();
        d.keep(Kept::Dim {
            on: true,
            level: 100,
            switched: false,
        })
        .unwrap();
        let mut record = vec![0u8; 128];
        record[..12].copy_from_slice(&[0x5E, 0xD2, 0x02, 0x01, 0x08, 0xA8, 1, 2, 0, 4, 5, 6]);
        d.wide.as_mut().unwrap().0.replies.push_back(record);
        d.keep(Kept::Dim {
            on: true,
            level: 20,
            switched: true,
        })
        .unwrap();
        let sent = &d.wide.as_ref().unwrap().0.sent;
        assert_eq!(sent[0][..6], [0x5E, 0xD8, 0x01, 0x00, 0x01, 0x00]);
        assert_eq!(sent[1][..7], [0x5E, 0xD8, 0x00, 0x00, 0x02, 0xA5, 0x80]);
        assert_eq!(sent[2][..7], [0x5E, 0xD5, 0x00, 0x00, 0x03, 0x00, 0xFF]);
        assert_eq!(sent[3][..7], [0x5E, 0xD5, 0x00, 0x00, 0x03, 0x00, 20]);
        assert_eq!(sent[4][..6], [0x5E, 0xD2, 0x02, 0x01, 0x08, 0xA8]);
        assert_eq!(
            sent[5][..12],
            [0x5E, 0xD3, 0x03, 0x01, 0x08, 0xA8, 1, 2, 1, 4, 5, 6]
        );
        assert_eq!(sent[6][..6], [0x5E, 0xD2, 0x02, 0x01, 0x08, 0xAC]);
        assert_eq!(sent.len(), 9);
    }

    #[test]
    fn per_key_keyboards_fill_their_buffer_by_key() {
        let strix = Model::new("ROG Strix SCAR 16 G634JZ", "G634JZ");
        // the G634 is a lamp array model; without the array it is per key by the query
        let l = Layout::new(0x19B6, &strix, Some((3, 0x83, 0)), None, None);
        assert_eq!(l.keyboard, Some(Keyboard::PerKey));
        let parts: Vec<_> = l.outputs.iter().map(|o| (o.key, o.leds)).collect();
        assert_eq!(
            parts,
            [
                ("keyboard", 125),
                ("lightbar", 6),
                ("logo", 4),
                ("rear", 39)
            ]
        );
        let mut d = Driver::new(l, Some((Record::default(), 64)), None, None, None);
        let mut keys = vec![[0; 3]; 125];
        keys[0] = [9, 9, 9]; // first media key: buffer place 2
        d.frame(&[
            keys,
            vec![[1, 1, 1]; 6],
            vec![[2, 2, 2]; 4],
            vec![[3, 3, 3]; 39],
        ])
        .unwrap();
        let sent = &d.aura.as_ref().unwrap().0.sent;
        assert_eq!(sent.len(), 11 + 1 + 3);
        assert_eq!(sent[0][..9], [0x5D, 0xBC, 0, 1, 1, 1, 0, 16, 0]);
        assert_eq!(sent[0][9 + 6..9 + 9], [9, 9, 9]);
        assert_eq!(sent[10][6..8], [160, 7]);
        assert_eq!(sent[11][4], 0x04);
        assert_eq!(sent[11][9..12], [2, 2, 2], "logo at place 167");
        assert_eq!(sent[12][4..8], [0x05, 0, 1, 16]);
    }

    #[test]
    fn matrix_leds_fit_their_buffer() {
        for m in [Matrix::Ga401, Matrix::Ga402, Matrix::Gu604, Matrix::Strix] {
            let leds = m.leds();
            let (_, count, ..) = m.shape();
            assert!(leds.iter().all(|l| l.0 < count));
            let mut a: Vec<_> = leds.iter().map(|l| l.0).collect();
            a.dedup();
            assert_eq!(a.len(), leds.len(), "{m:?}: one LED per address");
        }
    }

    #[test]
    fn white_keyboards_take_one_brightness_in_static_mode() {
        let ga401 = Model::new("ROG Zephyrus G14 GA401IV", "GA401IV");
        let l = Layout::new(0x1866, &ga401, Some((2, 0x02, 0)), None, None);
        assert_eq!(l.keyboard, Some(Keyboard::Static { white: true }));
        assert!(l.mono(0) && l.outputs.len() == 1);
        // the one-zone red effect bit marks any model white
        let ga402 = Model::new("ROG Zephyrus G14 GA402RJ", "GA402RJ");
        let l = Layout::new(0x19B6, &ga402, Some((4, 0, 0x10)), None, None);
        assert_eq!(l.keyboard, Some(Keyboard::Static { white: true }));
        // not on a kind the query does not name
        let l = Layout::new(0x19B6, &ga402, Some((1, 0, 0x10)), None, None);
        assert_eq!(l.keyboard, Some(Keyboard::Single));
        assert!(!l.mono(0));
    }

    #[test]
    fn the_backlight_query_reads_type_and_parts() {
        let mut h = Record::default();
        let mut answer = vec![0u8; 64];
        answer[..4].copy_from_slice(&[0x5D, 0x05, 0x20, 0x31]);
        (answer[9], answer[13], answer[14]) = (0x03, 0x83, 0x10);
        h.replies.push_back(answer);
        assert_eq!(probe(&mut h, 64), Some((0x03, 0x83, 0x10)));
        assert_eq!(h.sent[1][1..], *b"ASUS Tech.Inc.");
    }
}
