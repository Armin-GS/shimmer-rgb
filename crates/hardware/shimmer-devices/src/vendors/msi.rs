//! MSI Mystic Light motherboards with the 185-byte controller. Commands and their storage:
//! docs/hardware/msi-mystic-light.md.

use shimmer_transport::Hid;
use std::io;

pub const VID: u16 = 0x1462;
/// The vendor ID of `TOMAHAWK_2`.
pub const VID_2: u16 = 0x0DB0;
const TOMAHAWK_2: u16 = 0x0076;
/// Usage page and usage of the command collection.
pub const PAGE: u16 = 0x0001;
pub const USAGE: u16 = 0x0000;
/// Bytes of the configuration report (0x52) and of a colour report (0x53), report ID included.
pub const CONFIG_LEN: usize = 185;
pub const COLOURS_LEN: usize = 725;
/// Most LEDs of an ARGB or Corsair header.
pub const MAX_HEADER_LEDS: usize = 120;
/// Below this many LEDs in all (headers, board LEDs and RGB headers) one colour report carries
/// everything; from it on, each header has its own.
pub const ONE_REPORT: usize = 235;
/// Wait after each colour report with one report per header, on boards without Gen 2 headers.
pub const GAP_MS: u64 = 10;
/// The Risky-tier warning (docs/safety.md rule 13) of every output of these boards.
pub const RISK: &str = "lighting controllers of some MSI boards stopped working for good after other software set their effects. Shimmer RGB sends the board its direct-colour configuration and colours (on boards without that mode, one static colour per zone), never anything it stores.";

/// A board's lighting: zones of its own LEDs (`Mode::Zones`), its LEDs (`Mode::Leds`), 12 V RGB
/// headers (one colour each), ARGB headers, JPIPE LEDs, Corsair headers, whether it takes colours
/// only zone by zone, whether its ARGB headers are Gen 2.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Board {
    pub pid: u16,
    pub zones: u8,
    pub leds: u8,
    pub rgb: u8,
    pub argb: u8,
    pub jpipe: u8,
    pub corsair: u8,
    pub zone_only: bool,
    pub gen2: bool,
}

#[allow(clippy::too_many_arguments)]
const fn b(
    pid: u16,
    zones: u8,
    leds: u8,
    rgb: u8,
    argb: u8,
    jpipe: u8,
    corsair: u8,
    zone_only: bool,
    gen2: bool,
) -> Board {
    Board {
        pid,
        zones,
        leds,
        rgb,
        argb,
        jpipe,
        corsair,
        zone_only,
        gen2,
    }
}

pub const BOARDS: [Board; 94] = [
    b(0x7B93, 7, 8, 1, 2, 1, 1, true, false), // X570 Gaming Pro Carbon Wifi
    b(0x7C34, 10, 20, 1, 2, 2, 1, true, false), // X570 Godlike
    b(0x7C35, 10, 17, 1, 2, 1, 1, true, false), // X570 Ace
    b(0x7C36, 10, 12, 1, 2, 1, 1, true, false), // X570 Creation
    b(0x7C37, 7, 6, 2, 2, 0, 0, true, false), // X570 Gaming Edge
    b(0x7C56, 6, 6, 1, 2, 0, 0, false, false), // B550 Gaming Plus
    b(0x7C59, 8, 8, 1, 2, 0, 1, false, false), // Creator TRX40
    b(0x7C70, 10, 26, 2, 2, 2, 2, false, false), // Z490 Godlike
    b(0x7C71, 10, 12, 1, 2, 2, 1, false, false), // Z490 Ace
    b(0x7C73, 10, 10, 1, 2, 0, 1, false, false), // Z490 Gaming Carbon
    b(0x7C75, 6, 6, 1, 2, 0, 0, false, false), // Z490 Gaming Plus
    b(0x7C76, 6, 6, 2, 2, 0, 0, false, false), // Z490M Gaming Edge
    b(0x7C77, 6, 6, 0, 2, 0, 0, false, false), // Z490 Ace
    b(0x7C79, 6, 6, 2, 2, 0, 0, false, false), // Z490 Gaming Edge
    b(0x7C80, 6, 6, 2, 2, 0, 0, false, false), // Z490 Tomahawk
    b(0x7C81, 6, 6, 2, 2, 0, 0, false, false), // B460 Tomahawk
    b(0x7C82, 6, 6, 1, 1, 0, 0, false, false), // B460 M Mortar
    b(0x7C83, 6, 6, 1, 1, 0, 0, false, false), // Mag B460 M Bazooka
    b(0x7C84, 7, 6, 2, 2, 0, 0, false, false), // Mag X570 Tomahawk Wifi
    b(0x7C85, 6, 6, 2, 2, 0, 0, false, false), // B460-A Pro
    b(0x7C86, 6, 6, 1, 1, 0, 0, false, false), // B460I Gaming Edge
    b(0x7C88, 6, 6, 1, 1, 0, 0, false, false), // B460M Pro
    b(0x7C89, 6, 6, 1, 1, 0, 0, false, false), // H410M Pro
    b(0x7C90, 10, 10, 1, 2, 0, 1, false, false), // B550 Gaming Carbon Wifi
    b(0x7C91, 6, 6, 1, 2, 0, 0, false, false), // B550 Gaming Edge Max Wifi
    b(0x7C92, 6, 6, 0, 1, 0, 0, false, false), // B550I Gaming Edge Wifi
    b(0x7C94, 6, 6, 1, 2, 0, 0, false, false), // B550M Mortar
    b(0x7C95, 0, 0, 2, 2, 0, 0, false, false), // B550-M Bazooka
    b(0x7C98, 6, 6, 1, 1, 0, 0, false, false), // Z490-S01
    b(0x7C99, 6, 6, 1, 2, 0, 0, false, false), // Z490M
    b(0x7D03, 6, 32, 1, 2, 0, 1, false, false), // Z590 GODLIKE
    b(0x7D04, 6, 21, 1, 2, 0, 1, false, false), // Z590 Ace
    b(0x7D05, 6, 6, 0, 1, 0, 0, false, false), // Z590I Unify
    b(0x7D06, 8, 8, 1, 2, 0, 1, false, false), // Z590 Carbon Wifi/Z590 Gaming Force
    b(0x7D07, 8, 8, 2, 2, 0, 0, false, false), // Z590 Gaming Edge
    b(0x7D08, 6, 6, 2, 2, 0, 0, false, false), // Z590 Tomahawk
    b(0x7D09, 6, 6, 1, 2, 0, 0, false, false), // Z590 Pro
    b(0x7D10, 6, 6, 1, 1, 0, 0, false, false), // Z590-A Pro
    b(0x7D11, 6, 6, 1, 1, 0, 0, false, false), // Z590 Plus
    b(0x7D12, 10, 10, 1, 2, 0, 0, false, false), // Z690M Gaming Edge Wifi
    b(0x7D13, 6, 6, 1, 2, 0, 1, false, false), // B550 Unify-X
    b(0x7D14, 6, 6, 1, 1, 0, 0, false, false), // B550 Gaming Carbon Wifi
    b(0x7D15, 6, 6, 2, 2, 0, 0, false, false), // B560 Tomahawk Wifi
    b(0x7D16, 6, 6, 2, 2, 0, 0, false, false), // B560 Tomahawk
    b(0x7D17, 6, 6, 1, 2, 0, 0, false, false), // B560M Mortar
    b(0x7D18, 6, 6, 1, 1, 0, 0, false, false), // B560M Bazooka
    b(0x7D19, 6, 6, 1, 1, 0, 0, false, false), // B560I Gaming Edge
    b(0x7D20, 6, 6, 1, 1, 0, 0, false, false), // B560M Pro
    b(0x7D21, 6, 6, 1, 1, 0, 0, false, false), // B560M Pro Wifi
    b(0x7D22, 6, 6, 1, 1, 0, 0, false, false), // H510M-Pro
    b(0x7D25, 6, 6, 1, 2, 0, 0, false, false), // Pro Z690-A
    b(0x7D27, 6, 6, 1, 2, 0, 1, false, false), // MEG Z690 Ace
    b(0x7D28, 6, 6, 1, 2, 0, 1, false, false), // MEG Z690 Unify
    b(0x7D29, 6, 6, 0, 1, 0, 0, false, false), // MEG Z690I Unify
    b(0x7D30, 10, 11, 1, 2, 1, 1, false, false), // MPG Z690 Carbon
    b(0x7D31, 8, 8, 1, 3, 0, 0, false, false), // MPG Z690 Edge
    b(0x7D32, 0, 0, 1, 3, 0, 0, false, false), // MAG Z690 Tomahawk
    b(0x7D36, 6, 6, 1, 1, 0, 0, false, false), // Pro Z690-P
    b(0x7D37, 6, 6, 1, 2, 0, 0, false, false), // B660M-A CEC
    b(0x7D38, 6, 6, 1, 2, 0, 1, false, false), // Z590 Unify
    b(0x7D40, 6, 6, 1, 1, 0, 0, false, true), // B660I Gaming Edge Wifi
    b(0x7D41, 0, 0, 2, 2, 0, 0, false, false), // B660 Tomahawk
    b(0x7D42, 0, 0, 1, 2, 0, 0, false, false), // Z690M Mortar
    b(0x7D43, 0, 0, 1, 2, 0, 0, false, false), // B660M Bazooka
    b(0x7D45, 6, 6, 1, 2, 0, 0, false, false), // B660M-G
    b(0x7D46, 6, 6, 1, 2, 0, 0, false, false), // H610M-G
    b(0x7D50, 6, 18, 1, 2, 2, 1, false, false), // X570S Ace Max
    b(0x7D51, 0, 0, 1, 2, 0, 1, false, false), // X570S Unify-X Max
    b(0x7D52, 6, 20, 1, 2, 2, 1, false, false), // X570 Carbon Max Wifi
    b(0x7D53, 6, 6, 2, 2, 0, 0, false, false), // X570 Edge Max Wifi
    b(0x7D54, 6, 6, 2, 2, 0, 0, false, false), // X570S Tomahawk
    b(0x7D59, 0, 0, 1, 2, 0, 0, false, false), // Pro B660-A
    b(0x7D67, 0, 0, 2, 2, 0, 0, false, true), // Pro X670
    b(0x7D69, 6, 12, 1, 3, 0, 0, false, true), // X670E Ace
    b(0x7D70, 6, 6, 1, 3, 0, 0, false, true), // X670E Carbon Wifi
    b(0x7D73, 0, 0, 0, 1, 0, 0, false, true), // B650I Edge Wifi
    b(0x7D74, 6, 6, 1, 3, 0, 0, false, true), // B650 Carbon Wifi
    b(0x7D75, 0, 0, 2, 2, 0, 0, false, true), // B650 Tomahawk WIFI
    b(0x7D76, 0, 0, 2, 2, 0, 0, false, true), // B650M Mortar Wifi
    b(0x7D77, 0, 0, 2, 2, 0, 0, false, true), // B650M-A WIFI
    b(0x7D78, 0, 0, 2, 2, 0, 0, false, true), // B650-P
    b(0x7D86, 7, 12, 1, 3, 0, 0, false, true), // Z790 Ace
    b(0x7D89, 6, 6, 1, 2, 0, 0, false, true), // Z790 Carbon Wifi
    b(0x7D91, 6, 6, 1, 3, 0, 0, false, true), // Z790 Edge
    b(0x7D96, 0, 0, 2, 2, 0, 0, false, true), // B760 Tomahawk Wifi
    b(0x7D97, 0, 0, 1, 2, 0, 0, false, true), // B660M Mortar Max
    b(0x7D98, 0, 0, 1, 2, 0, 0, false, true), // B760-P
    b(0x7D99, 0, 0, 1, 2, 0, 0, false, true), // B760M-A Wifi
    b(0x7E01, 0, 0, 1, 2, 0, 0, false, true), // B760M-MORTAR-MAX-WIFI-DDR4
    b(0x7E03, 0, 0, 0, 1, 0, 0, false, true), // Z790-I Edge
    b(0x7E06, 0, 0, 1, 2, 0, 0, false, true), // Z790-P Wifi
    b(0x7E07, 0, 0, 1, 3, 0, 0, false, true), // Z790-A Pro DDR4
    b(0x7E10, 6, 6, 2, 2, 0, 0, false, true), // B650 Edge
    b(0x0076, 0, 0, 2, 2, 0, 0, false, true), // X670E Tomahawk
];

/// Boards that share a product ID with a different layout, by firmware product name: (name,
/// [zones, LEDs, RGB headers, ARGB headers, JPIPE, Corsair]).
pub const BY_NAME: [(&str, [u8; 6]); 3] = [
    ("MAG Z790 TOMAHAWK DDR4 WIFI (MS-7D91)", [0, 0, 1, 3, 0, 0]),
    ("MAG Z790 TOMAHAWK WIFI (MS-7D91)", [0, 0, 1, 3, 0, 0]),
    ("MPG B550 GAMING EDGE WIFI (MS-7C91)", [6, 6, 2, 2, 0, 0]),
];

/// The board of a product, with the layout for the motherboard `name`.
pub fn board(vid: u16, pid: u16, name: &str) -> Option<Board> {
    if !(vid == VID || (vid, pid) == (VID_2, TOMAHAWK_2)) {
        return None;
    }
    let mut b = *BOARDS.iter().find(|b| b.pid == pid)?;
    if let Some((_, [zones, leds, rgb, argb, jpipe, corsair])) =
        BY_NAME.iter().find(|n| n.0 == name)
    {
        (b.zones, b.leds, b.rgb, b.argb, b.jpipe, b.corsair) =
            (*zones, *leds, *rgb, *argb, *jpipe, *corsair);
    }
    Some(b)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// LED by LED: a configuration report, then colour reports.
    Leds,
    /// One static colour per zone, in the configuration report.
    Zones,
}

/// The empty colour report (`53`, then zeros), accepted by boards that take colours LED by LED.
pub fn probe_report() -> [u8; COLOURS_LEN] {
    let mut p = [0u8; COLOURS_LEN];
    p[0] = 0x53;
    p
}

/// Finds how `b` takes colours. A board that refuses the probe report, or only takes zones, must
/// return a 185-byte configuration report.
pub fn probe<H: Hid>(dev: &mut H, b: &Board) -> io::Result<Mode> {
    let leds = dev.send_feature(&probe_report()).is_ok();
    if leds && !b.zone_only {
        return Ok(Mode::Leds);
    }
    let mut r = [0u8; 200];
    r[0] = 0x52;
    let n = dev.get_feature(&mut r)?;
    if !(CONFIG_LEN..=CONFIG_LEN + 1).contains(&n) {
        return Err(io::Error::other(format!(
            "a {n}-byte configuration, not the 185-byte controller"
        )));
    }
    Ok(Mode::Zones)
}

/// The number of ARGB and Corsair headers driven LED by LED, at most three; without the Corsair
/// header on a Gen 2 board.
fn headers(b: &Board) -> usize {
    usize::from(b.argb + if b.gen2 { 0 } else { b.corsair }).min(3)
}

/// Offset of zone `z` in the configuration report: JRGB1, JPIPE1, JPIPE2, JRAINBOW1 to 3 (one
/// byte longer, an LED count), JCORSAIR, the board's ten zones, JRGB2.
const fn zone_at(z: usize) -> usize {
    1 + z * 10 + if z > 5 { 3 } else { z.saturating_sub(3) }
}

/// Configuration report indexes of the zones in `Mode::Zones`: the board's own, JPIPE, RGB
/// headers, ARGB headers, Corsair headers.
fn zones(b: &Board) -> impl Iterator<Item = usize> {
    let take = |list: &'static [usize], n: u8| list.iter().take(n.into()).copied();
    take(&[7, 8, 9, 10, 11, 12, 13, 14, 15, 16], b.zones)
        .chain(take(&[1, 2], b.jpipe))
        .chain(take(&[0, 17], b.rgb))
        .chain(take(&[3, 4], b.argb))
        .chain(take(&[5, 6], b.corsair))
}

/// Fixed LEDs of each output (0 for a header with a user-set count). `Mode::Leds`: the board's LEDs
/// with its RGB headers, if any, then each ARGB or Corsair header. `Mode::Zones`: one output with a
/// colour per zone.
pub fn channels(b: &Board, mode: Mode) -> Vec<u16> {
    match mode {
        Mode::Zones => vec![zones(b).count() as u16],
        Mode::Leds => {
            let own = u16::from(b.leds + b.rgb);
            (own > 0)
                .then_some(own)
                .into_iter()
                .chain(std::iter::repeat_n(0, headers(b)))
                .collect()
        }
    }
}

/// The configuration report for colours by LED, with each header's LED count (at least 1). Zones in
/// `zone_at` order, ten bytes each (effect, colour, options, colour 2, flags, padding), then the
/// save byte, always 0. With `one`, the headers' colours come with the board's LEDs; otherwise each
/// JRAINBOW zone takes its own direct colours (`25`).
pub fn config(counts: [u8; 3], one: bool) -> [u8; CONFIG_LEN] {
    const ZONE: [u8; 10] = [0x01, 0, 0, 0, 0x28, 0, 0, 0, 0x80, 0];
    let mut p = [0u8; CONFIG_LEN];
    p[0] = 0x52;
    let mut at = 1;
    let mut put = |bytes: &[u8]| {
        p[at..at + bytes.len()].copy_from_slice(bytes);
        at += bytes.len();
    };
    let on = u8::from(one);
    put(&[on, 0, 0, 0, 0x08, 0, 0, 0, 0x80, 0]);
    put(&[on, 0, 0, 0, 0x2A, 0, 0, 0, 0x80, 0]);
    put(&[on, 0, 0, 0, 0x2A, 0, 0, 0, 0x80, 0]);
    for (i, n) in counts.into_iter().enumerate() {
        let flags = if i == 2 { 0x82 } else { 0x80 };
        let [effect, options] = match (one, i) {
            (true, 2) => [0x01, 0x28],
            (true, _) => [0x00, 0x28],
            (false, _) => [0x25, 0x29],
        };
        put(&[effect, 0, 0, 0, options, 0, 0, 0, flags, 0, n.max(1)]);
    }
    put(&ZONE);
    put(&[
        0x25,
        0,
        0,
        0,
        0xA9,
        0,
        0,
        0,
        if one { 0x9F } else { 0xB1 },
        0,
    ]);
    for _ in 0..9 {
        put(&ZONE);
    }
    put(&[0x01, 0, 0, 0, 0x2A, 0, 0, 0, 0x80, 0]);
    put(&[0x00]);
    p
}

/// The configuration report with a static colour per zone (bytes 1 to 3 of each, red until set).
/// The save byte is 0.
pub const ZONES: [u8; CONFIG_LEN] = {
    const ZONE: [u8; 10] = [0x01, 0xFF, 0, 0, 0x28, 0xFF, 0, 0, 0, 0];
    let mut p = [0u8; CONFIG_LEN];
    p[0] = 0x52;
    let mut z = 0;
    while z < 18 {
        let mut i = 0;
        while i < 10 {
            p[zone_at(z) + i] = ZONE[i];
            i += 1;
        }
        z += 1;
    }
    (p[0x29], p[0x34]) = (0x64, 0x64);
    (p[0x3D], p[0x3E], p[0x3F]) = (0x82, 0x54, 0x0A);
    p[0x48] = 0x80;
    p
};

/// What a board was last sent.
#[derive(Default)]
pub struct Sent {
    counts: Option<[u8; 3]>,
    last: Vec<Vec<[u8; 3]>>,
    report: Vec<u8>,
    zones: Vec<u8>,
}

/// Fills `report` with a colour report: `53 25`, `which`, `00`, then `colours`, cut or padded to
/// the report's length.
fn colour_report(report: &mut Vec<u8>, which: [u8; 2], colours: impl Iterator<Item = [u8; 3]>) {
    report.clear();
    report.extend_from_slice(&[0x53, 0x25, which[0], which[1], 0x00]);
    report.extend(colours.flatten().take(COLOURS_LEN - 5));
    report.resize(COLOURS_LEN, 0);
}

/// Sends one frame of `b`. `colours` is per output in `channels` order, empty for an unlit one.
/// `send` takes each report and the wait after it in ms.
///
/// `Mode::Zones`: the zone report, when a colour changed. `Mode::Leds`: the configuration, when a
/// header's LED count changed; then, below `ONE_REPORT` LEDs, one colour report with the board's
/// LEDs, its RGB headers and each header (one dark LED for an empty one); otherwise each header's
/// report, then the board's, when they changed.
pub fn frame(
    b: &Board,
    mode: Mode,
    colours: &[Vec<[u8; 3]>],
    sent: &mut Sent,
    mut send: impl FnMut(&[u8], u64) -> io::Result<()>,
) -> io::Result<()> {
    let Sent {
        counts,
        last,
        report,
        zones: zones_sent,
    } = sent;
    if mode == Mode::Zones {
        report.clear();
        report.extend_from_slice(&ZONES);
        let own = colours.first().map_or(&[][..], Vec::as_slice);
        for (i, z) in zones(b).enumerate() {
            let at = zone_at(z) + 1;
            report[at..at + 3].copy_from_slice(&own.get(i).copied().unwrap_or_default());
        }
        if report != zones_sent {
            send(report, 0)?;
            zones_sent.clone_from(report);
        }
        return Ok(());
    }
    let own_leds = usize::from(b.leds + b.rgb);
    let (own, heads) = colours.split_at(usize::from(own_leds > 0).min(colours.len()));
    let own = own.first().map_or(&[][..], Vec::as_slice);
    let mut want = [1u8; 3];
    for (w, h) in want.iter_mut().zip(heads) {
        *w = h.len() as u8;
    }
    let one = want.iter().map(|&n| usize::from(n)).sum::<usize>() + own_leds < ONE_REPORT;
    if *counts != Some(want) {
        send(&config(want, one), 0)?;
        *counts = Some(want);
        last.clear();
    }
    if one {
        let mine = (0..own_leds).map(|i| own.get(i).copied().unwrap_or_default());
        let rest = heads.iter().flat_map(|h| {
            let dark: &[[u8; 3]] = if h.is_empty() { &[[0; 3]] } else { &[] };
            h.iter().chain(dark).copied()
        });
        colour_report(report, [0x06, 0x00], mine.chain(rest));
        return send(report, 0);
    }
    let wait = if b.gen2 { 0 } else { GAP_MS };
    last.resize(heads.len() + 1, Vec::new());
    for (i, h) in heads.iter().enumerate() {
        let which = match i {
            2 if b.gen2 => [0x04, 0x02],
            2 => [0x05, 0x00],
            i => [0x04, i as u8],
        };
        if !h.is_empty() && last[i + 1] != *h {
            colour_report(report, which, h.iter().copied());
            send(report, wait)?;
            last[i + 1].clone_from(h);
        }
    }
    if !own.is_empty() && last[0] != own {
        colour_report(report, [0x06, 0x00], own.iter().copied());
        send(report, wait)?;
        last[0].clear();
        last[0].extend_from_slice(own);
    }
    Ok(())
}

/// Whether a report may be sent: the configuration report of `config`, the zone report with any
/// colours, a colour report or the probe. Anything else (other effects, the save byte set, reports
/// of the 162 and 112-byte controllers) is refused.
pub fn allowed(p: &[u8]) -> bool {
    match (p.first(), p.len()) {
        (Some(0x52), CONFIG_LEN) => {
            let counts = [p[41], p[52], p[63]];
            let mut z = [0u8; CONFIG_LEN];
            z.copy_from_slice(p);
            for at in (0..18).map(|z| zone_at(z) + 1) {
                z[at..at + 3].copy_from_slice(&ZONES[at..at + 3]);
            }
            p == config(counts, true) || p == config(counts, false) || z == ZONES
        }
        (Some(0x53), COLOURS_LEN) => {
            p == probe_report()
                || (p[1] == 0x25
                    && p[4] == 0
                    && [[4, 0], [4, 1], [4, 2], [5, 0], [6, 0]].contains(&[p[2], p[3]]))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shimmer_transport::Record;

    fn rows(
        b: &Board,
        mode: Mode,
        colours: &[Vec<[u8; 3]>],
        sent: &mut Sent,
    ) -> Vec<(Vec<u8>, u64)> {
        let mut out = Vec::new();
        frame(b, mode, colours, sent, |p, wait| {
            assert!(allowed(p), "{:02x?}", &p[..5]);
            out.push((p.to_vec(), wait));
            Ok(())
        })
        .unwrap();
        out
    }

    #[test]
    fn configurations_set_direct_colours_and_never_save() {
        let p = config([30, 0, 8], false);
        assert_eq!(&p[31..42], &[0x25, 0, 0, 0, 0x29, 0, 0, 0, 0x80, 0, 30]);
        assert_eq!(p[52], 1, "an empty header counts one LED");
        assert_eq!(&p[74..84], &[0x25, 0, 0, 0, 0xA9, 0, 0, 0, 0xB1, 0]);
        let one = config([30, 0, 8], true);
        assert_eq!(&one[31..42], &[0, 0, 0, 0, 0x28, 0, 0, 0, 0x80, 0, 30]);
        assert_eq!(one[82], 0x9F);
        for p in [p, one] {
            assert_eq!(p[184], 0, "never saved");
            assert!(allowed(&p));
            let mut saved = p;
            saved[184] = 1;
            assert!(!allowed(&saved));
            let mut effect = p;
            effect[74] = 0x01;
            assert!(!allowed(&effect), "another effect on the board's LEDs");
        }
        let mut z = ZONES;
        z[zone_at(7) + 1..zone_at(7) + 4].copy_from_slice(&[1, 2, 3]);
        assert!(allowed(&z));
        z[184] = 1;
        assert!(!allowed(&z), "the zone report saved");
        assert!(allowed(&probe_report()));
        let mut other = probe_report();
        other[1] = 0x01;
        assert!(!allowed(&other));
    }

    #[test]
    fn boards_come_from_the_table_and_the_firmware_name() {
        let carbon = board(VID, 0x7C90, "").unwrap();
        assert_eq!(
            channels(&carbon, Mode::Leds),
            [u16::from(carbon.leds + carbon.rgb), 0, 0, 0]
        );
        let edge = board(VID, 0x7C91, "MPG B550 GAMING EDGE WIFI (MS-7C91)").unwrap();
        assert_eq!((edge.rgb, board(VID, 0x7C91, "").unwrap().rgb), (2, 1));
        let tomahawk = board(VID, 0x7D91, "MAG Z790 TOMAHAWK WIFI (MS-7D91)").unwrap();
        assert_eq!(channels(&tomahawk, Mode::Leds), [1, 0, 0, 0]);
        assert!(board(VID_2, 0x0076, "").unwrap().gen2);
        assert!(board(VID_2, 0x7C90, "").is_none() && board(0x1234, 0x7C90, "").is_none());
        let x570 = board(VID, 0x7B93, "").unwrap();
        assert!(x570.zone_only);
        assert_eq!(channels(&x570, Mode::Zones), [7 + 1 + 1 + 2 + 1]);
    }

    #[test]
    fn small_setups_send_everything_in_one_report() {
        let b = board(VID, 0x7C90, "").unwrap();
        let own = vec![[9, 9, 9]; usize::from(b.leds + b.rgb)];
        let colours = [own, vec![[1, 2, 3]; 2], Vec::new(), vec![[4, 5, 6]]];
        let mut sent = Sent::default();
        let r = rows(&b, Mode::Leds, &colours, &mut sent);
        assert_eq!(r[0].0, config([2, 0, 1], true));
        let at = 5 + 3 * usize::from(b.leds + b.rgb);
        assert_eq!(&r[1].0[..5], &[0x53, 0x25, 0x06, 0x00, 0x00]);
        assert_eq!(
            &r[1].0[at..at + 15],
            &[1, 2, 3, 1, 2, 3, 0, 0, 0, 4, 5, 6, 0, 0, 0]
        );
        assert_eq!(r.len(), 2);
        assert_eq!(
            rows(&b, Mode::Leds, &colours, &mut sent).len(),
            1,
            "sent every frame"
        );
    }

    #[test]
    fn large_setups_send_each_header_when_it_changes() {
        let b = board(VID, 0x7C90, "").unwrap();
        let mut colours = vec![
            Vec::new(),
            vec![[1, 1, 1]; 120],
            vec![[2, 2, 2]; 120],
            Vec::new(),
        ];
        let mut sent = Sent::default();
        let r = rows(&b, Mode::Leds, &colours, &mut sent);
        assert_eq!(r[0].0, config([120, 120, 0], false));
        let heads: Vec<_> = r[1..].iter().map(|(p, w)| (p[2], p[3], *w)).collect();
        assert_eq!(
            heads,
            [(4, 0, GAP_MS), (4, 1, GAP_MS)],
            "the board's own LEDs not lit"
        );
        colours[2][0] = [3, 3, 3];
        let r = rows(&b, Mode::Leds, &colours, &mut sent);
        assert_eq!(
            (r.len(), r[0].0[3], r[0].0[5]),
            (1, 1, 3),
            "only the changed header"
        );
        let gen2 = Board {
            gen2: true,
            argb: 3,
            corsair: 1,
            ..b
        };
        assert_eq!(
            channels(&gen2, Mode::Leds).len(),
            4,
            "no Corsair header on Gen 2"
        );
        let colours = [
            Vec::new(),
            vec![[1, 1, 1]; 120],
            vec![[1, 1, 1]; 120],
            vec![[1, 1, 1]; 120],
        ];
        let r = rows(&gen2, Mode::Leds, &colours, &mut Sent::default());
        assert_eq!(
            (r.len(), r[3].0[2], r[3].0[3], r[3].1),
            (4, 4, 2, 0),
            "Gen 2: 04 02, no wait"
        );
    }

    #[test]
    fn zone_boards_get_a_static_colour_per_zone() {
        let b = board(VID, 0x7C37, "").unwrap(); // 7 zones, 2 RGB, 2 ARGB
        let n = usize::from(channels(&b, Mode::Zones)[0]);
        let colours = [(0..n as u8).map(|i| [i, i, i]).collect::<Vec<_>>()];
        let mut sent = Sent::default();
        let r = rows(&b, Mode::Zones, &colours, &mut sent);
        let p = &r[0].0;
        assert_eq!(&p[0x4B..0x4E], &[0, 0, 0], "the first board zone");
        assert_eq!(
            &p[0xA5..0xA8],
            &[0xFF, 0, 0],
            "an absent zone stays as it was"
        );
        assert_eq!(&p[0x02..0x05], &[7, 7, 7], "JRGB1 after the board's zones");
        assert_eq!(&p[0x2B..0x2E], &[10, 10, 10], "JRAINBOW2 last");
        assert!(
            rows(&b, Mode::Zones, &colours, &mut sent).is_empty(),
            "nothing changed"
        );
    }

    #[test]
    fn the_probe_decides_the_mode() {
        let mut dev = Record::default();
        let b = board(VID, 0x7C90, "").unwrap();
        assert_eq!(probe(&mut dev, &b).unwrap(), Mode::Leds);
        assert_eq!(dev.sent, [probe_report().to_vec()]);
        let x570 = board(VID, 0x7B93, "").unwrap();
        dev.replies = vec![vec![0x52; 185]].into();
        assert_eq!(probe(&mut dev, &x570).unwrap(), Mode::Zones);
        dev.replies = vec![vec![0x52; 162]].into();
        assert!(
            probe(&mut dev, &x570).is_err(),
            "not the 185-byte controller"
        );
    }
}
