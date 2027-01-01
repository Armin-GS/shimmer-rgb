//! Lian Li Uni Hubs (AL, AL V2, SL V2, SL Infinity) and the Strimer L Connect
//! (docs/hardware/lian-li.md). Sends lighting reports only, never fan speeds or the motherboard
//! sync setting.

pub const VID: u16 = 0x0CF2;
pub const INTERFACE: i32 = 1;
const ID: u8 = 0xE0;
/// Bytes of a hub report and of a Strimer report, report ID included.
pub const HUB_LEN: usize = 353;
pub const STRIMER_LEN: usize = 255;
/// Bytes of an AL hub's fan count and show reports, and of its colour reports.
pub const AL_LEN: usize = 65;
pub const AL_COLOURS_LEN: usize = 146;
/// Wait after each hub report, and least time between Strimer frames. The SL Infinity waits after
/// each channel and each frame instead.
pub const HUB_GAP_MS: u64 = 5;
pub const STRIMER_FRAME_MS: u64 = 100;
pub const INFINITY_CHANNEL_MS: u64 = 12;
pub const INFINITY_FRAME_MS: u64 = 7;
/// Most red, green and blue together for one LED of a hub.
const LIMIT: u32 = 460;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Uni Hub AL: four channels of up to four fans, each 8 fan and 12 edge LEDs.
    Al,
    /// Uni Hub SL V2 or AL V2: four channels of up to six fans of 16 LEDs.
    SlV2,
    /// Uni Hub SL Infinity: four channels of up to four fans, each 8 inner and 12 outer LEDs.
    SlInfinity,
    /// Strimer L Connect: six 24-pin strips of 20 LEDs and six GPU strips of 27.
    Strimer,
}

pub const PRODUCTS: [(u16, &str, Kind); 6] = [
    (0xA101, "Lian Li Uni Hub AL", Kind::Al),
    (0xA102, "Lian Li Uni Hub SL Infinity", Kind::SlInfinity),
    (0xA103, "Lian Li Uni Hub SL V2", Kind::SlV2),
    (0xA104, "Lian Li Uni Hub AL V2", Kind::SlV2),
    (0xA105, "Lian Li Uni Hub SL V2", Kind::SlV2),
    (0xA200, "Lian Li Strimer L Connect", Kind::Strimer),
];

pub fn product(vid: u16, pid: u16) -> Option<(&'static str, Kind)> {
    PRODUCTS
        .iter()
        .find(|p| vid == VID && p.0 == pid)
        .map(|p| (p.1, p.2))
}

/// Most LEDs of a fan channel (the AL as the SL Infinity), and the LEDs of the Strimer's cables.
pub const SL_V2_LEDS: usize = 96;
pub const SL_INFINITY_LEDS: usize = 80;
pub const STRIMER_24_PIN: usize = 6 * 20;
pub const STRIMER_GPU: usize = 6 * 27;
pub const STRIMER_DUAL_GPU: usize = 4 * 27;

/// A hub colour: R, B, G, scaled down to `LIMIT`.
fn rbg(c: [u8; 3]) -> [u8; 3] {
    let sum = u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2]);
    let s = |v: u8| {
        if sum > LIMIT {
            (u32::from(v) * LIMIT / sum) as u8
        } else {
            v
        }
    };
    [s(c[0]), s(c[2]), s(c[1])]
}

fn hub(bytes: &[u8]) -> Vec<u8> {
    let mut p = vec![0u8; HUB_LEN];
    p[..bytes.len()].copy_from_slice(bytes);
    p
}

fn put(p: &mut [u8], at: usize, colours: &[[u8; 3]]) {
    for (i, c) in colours.iter().enumerate() {
        p[at + i * 3..at + i * 3 + 3].copy_from_slice(&rbg(*c));
    }
}

/// Appends one fan channel's reports to `out`; nothing for no colours.
/// SL V2: fan count `10 60`, channel in the high nibble; colours `30+channel`; show `10+channel 01
/// 02 00 00` (static, full brightness).
/// SL Infinity: per fan 8 inner then 12 outer LEDs; inner colours `30+2c`, outer `31+2c`; show
/// `10+2c 01 02` and `11+2c 01 02`.
/// AL: rings as on the SL Infinity; for each, the fan count `10 40 channel+1 fans`, its colours
/// and its show.
pub fn channel(kind: Kind, channel: u8, colours: &[[u8; 3]], out: &mut Vec<Vec<u8>>) {
    match kind {
        Kind::SlV2 => {
            let colours = &colours[..colours.len().min(SL_V2_LEDS)];
            if colours.is_empty() {
                return;
            }
            let fans = colours.len().div_ceil(16) as u8;
            out.push(hub(&[ID, 0x10, 0x60, (channel << 4) + fans]));
            let mut p = hub(&[ID, 0x30 + channel]);
            put(&mut p, 2, colours);
            out.push(p);
            out.push(hub(&[ID, 0x10 + channel, 0x01, 0x02, 0x00, 0x00]));
        }
        Kind::SlInfinity => {
            let colours = &colours[..colours.len().min(SL_INFINITY_LEDS)];
            if colours.is_empty() {
                return;
            }
            let (mut inner, mut outer) = (
                hub(&[ID, 0x30 + 2 * channel]),
                hub(&[ID, 0x31 + 2 * channel]),
            );
            for (fan, c) in colours.chunks(20).enumerate() {
                let (i, o) = c.split_at(c.len().min(8));
                put(&mut inner, 2 + fan * 8 * 3, i);
                put(&mut outer, 2 + fan * 12 * 3, o);
            }
            out.push(inner);
            out.push(outer);
            out.push(hub(&[ID, 0x10 + 2 * channel, 0x01, 0x02]));
            out.push(hub(&[ID, 0x11 + 2 * channel, 0x01, 0x02]));
        }
        Kind::Al => {
            let colours = &colours[..colours.len().min(SL_INFINITY_LEDS)];
            if colours.is_empty() {
                return;
            }
            let fans = colours.len().div_ceil(20) as u8;
            for ring in 0..2u8 {
                let mut p = vec![0u8; AL_COLOURS_LEN];
                p[..2].copy_from_slice(&[ID, 0x30 + ring + 2 * channel]);
                let (at, per) = if ring == 0 { (0, 8) } else { (8, 12) };
                for (fan, c) in colours.chunks(20).enumerate() {
                    let c = c.get(at..).unwrap_or_default();
                    put(&mut p, 2 + fan * per * 3, &c[..c.len().min(per)]);
                }
                let mut start = vec![0u8; AL_LEN];
                start[..5].copy_from_slice(&[ID, 0x10, 0x40, channel + 1, fans]);
                let mut show = vec![0u8; AL_LEN];
                show[..6].copy_from_slice(&[ID, 0x10 + ring + 2 * channel, 0x01, 0x02, 0x00, 0x00]);
                out.extend([start, p, show]);
            }
        }
        Kind::Strimer => {}
    }
}

/// Feature reports sent once before a Strimer's first colours: `1z 01 02` sets strip z (0 to B) to
/// take colours.
pub fn strimer_start() -> Vec<Vec<u8>> {
    (0x10..0x1C)
        .map(|z| {
            let mut p = vec![0u8; STRIMER_LEN];
            p[..4].copy_from_slice(&[ID, z, 0x01, 0x02]);
            p
        })
        .collect()
}

/// Appends a Strimer cable's colour reports (output reports) to `out` and returns its show report
/// (a feature report). Cable 0, 24-pin: strips `30` to `35` of 20 LEDs, show `2C 00 3F`. Cable 1,
/// GPU, strips of 27 LEDs: `36` to `39` and show `2C 03 C0` for a dual 8-pin cable (up to 108
/// LEDs), `36` to `3B` and show `2C 0F C0` for a triple.
pub fn strimer(cable: u8, colours: &[[u8; 3]], out: &mut Vec<Vec<u8>>) -> Option<Vec<u8>> {
    if colours.is_empty() {
        return None;
    }
    let (first, strips, per, mask) = match (cable, colours.len()) {
        (0, _) => (0x30, 6, 20, [0x00, 0x3F]),
        (_, n) if n <= STRIMER_DUAL_GPU => (0x36, 4, 27, [0x03, 0xC0]),
        _ => (0x36, 6, 27, [0x0F, 0xC0]),
    };
    for s in 0..strips {
        let mut p = vec![0u8; STRIMER_LEN];
        p[..2].copy_from_slice(&[ID, first + s as u8]);
        let from = s * per;
        for (i, c) in colours.iter().skip(from).take(per).enumerate() {
            p[2 + i * 3..5 + i * 3].copy_from_slice(&[c[0], c[2], c[1]]);
        }
        out.push(p);
    }
    let mut show = vec![0u8; STRIMER_LEN];
    show[..4].copy_from_slice(&[ID, 0x2C, mask[0], mask[1]]);
    Some(show)
}

/// Whether a report may be sent: only the kinds `channel`, `strimer_start` and `strimer` build.
/// Anything else (other effects, fan speeds and modes, the motherboard sync: `10 61` on the hubs,
/// `10 40` on the Strimer) is refused.
pub fn allowed(p: &[u8]) -> bool {
    let zeros = |from: usize| p[from..].iter().all(|&b| b == 0);
    match (p.len(), p.first(), p.get(1)) {
        (HUB_LEN, Some(&ID), Some(&c)) => match c {
            0x10 if p[2] == 0x60 => p[3] & 0x0F <= 6 && p[3] >> 4 < 4 && zeros(4),
            0x10..=0x17 => p[2] == 0x01 && p[3] == 0x02 && zeros(4),
            0x30..=0x37 => true,
            _ => false,
        },
        (AL_LEN, Some(&ID), Some(&c)) => match c {
            0x10 if p[2] == 0x40 => (1..=4).contains(&p[3]) && (1..=4).contains(&p[4]) && zeros(5),
            0x10..=0x17 => p[2..6] == [0x01, 0x02, 0x00, 0x00] && zeros(6),
            _ => false,
        },
        (AL_COLOURS_LEN, Some(&ID), Some(0x30..=0x37)) => true,
        (STRIMER_LEN, Some(&ID), Some(&c)) => match c {
            0x30..=0x3B => true,
            0x10..=0x1B => p[2..4] == [0x01, 0x02] && zeros(4),
            0x2C => matches!(p[2..4], [0x00, 0x3F] | [0x03, 0xC0] | [0x0F, 0xC0]) && zeros(4),
            _ => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sl_v2_sends_fan_count_colours_then_show() {
        let mut out = Vec::new();
        channel(Kind::SlV2, 2, &[[10, 20, 30]; 20], &mut out);
        assert_eq!(out.len(), 3);
        assert_eq!(
            &out[0][..5],
            &[0xE0, 0x10, 0x60, 0x22, 0],
            "channel 2, two fans"
        );
        assert_eq!(&out[1][..5], &[0xE0, 0x32, 10, 30, 20], "R B G");
        assert_eq!(out[1][2 + 20 * 3], 0);
        assert_eq!(&out[2][..7], &[0xE0, 0x12, 0x01, 0x02, 0, 0, 0]);
        assert!(out.iter().all(|p| p.len() == HUB_LEN && allowed(p)));
    }

    #[test]
    fn white_is_held_to_the_makers_limit() {
        assert_eq!(rbg([255, 255, 255]), [153, 153, 153]);
        assert_eq!(rbg([255, 0, 100]), [255, 100, 0], "under the limit");
    }

    #[test]
    fn sl_infinity_splits_each_fan_into_inner_and_outer_rings() {
        let colours: Vec<[u8; 3]> = (0..40u8).map(|i| [i, 0, 0]).collect();
        let mut out = Vec::new();
        channel(Kind::SlInfinity, 1, &colours, &mut out);
        assert_eq!(out.len(), 4);
        assert_eq!(&out[0][..2], &[0xE0, 0x32]);
        assert_eq!(out[0][2 + 8 * 3], 20, "fan 2's inner ring starts at LED 20");
        assert_eq!(&out[1][..3], &[0xE0, 0x33, 8], "outer ring from LED 8");
        assert_eq!(out[1][2 + 12 * 3], 28);
        assert_eq!(&out[2][..4], &[0xE0, 0x12, 0x01, 0x02]);
        assert_eq!(&out[3][..4], &[0xE0, 0x13, 0x01, 0x02]);
        assert!(out.iter().all(|p| allowed(p)));
    }

    #[test]
    fn al_sends_fan_count_colours_and_show_for_each_ring() {
        let colours: Vec<[u8; 3]> = (0..30u8).map(|i| [i, 0, 0]).collect();
        let mut out = Vec::new();
        channel(Kind::Al, 3, &colours, &mut out);
        let lens: Vec<usize> = out.iter().map(Vec::len).collect();
        assert_eq!(
            lens,
            [
                AL_LEN,
                AL_COLOURS_LEN,
                AL_LEN,
                AL_LEN,
                AL_COLOURS_LEN,
                AL_LEN
            ]
        );
        assert_eq!(
            &out[0][..5],
            &[0xE0, 0x10, 0x40, 4, 2],
            "channel 4, two fans"
        );
        assert_eq!(&out[1][..3], &[0xE0, 0x36, 0]);
        assert_eq!(out[1][2 + 8 * 3], 20, "fan 2 starts at LED 20");
        assert_eq!(&out[2][..6], &[0xE0, 0x16, 0x01, 0x02, 0, 0]);
        assert_eq!(&out[4][..3], &[0xE0, 0x37, 8], "edge from LED 8");
        assert_eq!(out[4][2 + 12 * 3 + 3 * 9], 0, "fan 2 has two edge LEDs");
        assert_eq!(&out[5][..2], &[0xE0, 0x17]);
        assert!(out.iter().all(|p| allowed(p)));
    }

    #[test]
    fn strimer_cables_send_each_strip_then_show() {
        let mut out = Vec::new();
        let show = strimer(1, &[[1, 2, 3]; STRIMER_GPU], &mut out).unwrap();
        assert_eq!(out.len(), 6, "a triple 8-pin cable");
        assert_eq!(&out[0][..5], &[0xE0, 0x36, 1, 3, 2], "R B G");
        assert_eq!(&show[..4], &[0xE0, 0x2C, 0x0F, 0xC0]);
        out.clear();
        let show = strimer(1, &[[1, 2, 3]; STRIMER_DUAL_GPU], &mut out).unwrap();
        assert_eq!((out.len(), show[3]), (4, 0xC0));
        assert_eq!(show[2], 0x03, "a dual 8-pin cable");
        out.clear();
        let show = strimer(0, &[[9; 3]; STRIMER_24_PIN], &mut out).unwrap();
        assert_eq!((out[5][1], out[5][2 + 19 * 3], show[3]), (0x35, 9, 0x3F));
        let start = strimer_start();
        assert_eq!(
            (start.len(), &start[11][..4]),
            (12, &[0xE0, 0x1B, 0x01, 0x02][..])
        );
        assert!(
            out.iter()
                .chain(&start)
                .chain([&show])
                .all(|p| p.len() == STRIMER_LEN && allowed(p))
        );
    }

    #[test]
    fn fan_and_sync_reports_are_refused() {
        assert!(!allowed(&hub(&[ID, 0x10, 0x61, 0x01])), "motherboard sync");
        assert!(!allowed(&hub(&[ID, 0x20, 0x00, 0x0A])), "fan mode");
        assert!(!allowed(&hub(&[ID, 0x10, 0x05, 0x02])), "another effect");
        assert_eq!(product(VID, 0xA200).map(|p| p.1), Some(Kind::Strimer));
        assert!(
            product(VID, 0xA100).is_none(),
            "SL takes no colours by LED over HID"
        );
    }
}
