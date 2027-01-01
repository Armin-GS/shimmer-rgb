//! NZXT lighting controllers (docs/hardware/nzxt.md): the Hue 2 family, N7 and N5 motherboards,
//! Kraken X3 and Elite coolers. Sends lighting commands only, never fan or pump commands.

use shimmer_transport::Hid;
use std::io;

pub const VID: u16 = 0x1E71;
/// Bytes in every output report, report ID (the command) included.
pub const LEN: usize = 64;
/// Most LEDs of a channel: two reports of 20.
pub const MAX_CHANNEL_LEDS: usize = 40;
const PER_REPORT: usize = 20;

/// Controllers that report their channel count (`channels`).
const ASKED: [u16; 11] = [
    0x2001, 0x2002, 0x2006, 0x2009, 0x200D, 0x200E, 0x200F, 0x2010, 0x2011, 0x2012, 0x2019,
];

/// Product ID, name and number of ARGB channels (for those in `ASKED`, the fallback).
pub const PRODUCTS: [(u16, &str, u8); 26] = [
    (0x2001, "NZXT Hue 2", 4),
    (0x2002, "NZXT Hue 2 Ambient", 2),
    (0x2005, "NZXT N7 Z390", 3),
    (0x2006, "NZXT Smart Device V2", 2),
    (0x2007, "NZXT Kraken X3", 3),
    (0x2009, "NZXT RGB & Fan Controller", 2),
    (0x200A, "NZXT N7 Z490", 3),
    (0x200B, "NZXT N7 B550", 3),
    (0x200C, "NZXT N7 Z590", 3),
    (0x200D, "NZXT Smart Device V2", 2),
    (0x200E, "NZXT RGB & Fan Controller", 2),
    (0x200F, "NZXT Smart Device V2", 2),
    (0x2010, "NZXT RGB & Fan Controller", 2),
    (0x2011, "NZXT RGB & Fan Controller", 6),
    (0x2012, "NZXT RGB Controller", 3),
    (0x2014, "NZXT Kraken X3", 3),
    (0x2016, "NZXT N7 Z690", 3),
    (0x2017, "NZXT N5 Z690", 3),
    (0x2019, "NZXT RGB & Fan Controller", 6),
    (0x201B, "NZXT N7 B650E", 6),
    (0x201D, "NZXT N7 Z790", 6),
    (0x201F, "NZXT RGB & Fan Controller", 6),
    (0x2020, "NZXT RGB & Fan Controller", 6),
    (0x2021, "NZXT RGB Controller", 3),
    (0x2022, "NZXT RGB & Fan Controller", 6),
    (0x3012, "NZXT Kraken Elite (2024)", 2),
];

pub fn product(vid: u16, pid: u16) -> Option<(&'static str, u8)> {
    PRODUCTS
        .iter()
        .find(|p| vid == VID && p.0 == pid)
        .map(|p| (p.1, p.2))
}

/// Parts with a fixed size, by channel (LEDs, name; 0 for the ARGB header).
pub fn parts(pid: u16) -> &'static [(u16, &'static str)] {
    match pid {
        0x2007 | 0x2014 => &[(0, ""), (8, "ring"), (1, "logo")],
        _ => &[],
    }
}

fn request(head: [u8; 2]) -> [u8; LEN] {
    let mut p = [0u8; LEN];
    p[..2].copy_from_slice(&head);
    p
}

/// The channel count of product `pid`. Those in `ASKED` get the firmware (`10 01`) and LED
/// information (`20 03`) requests and report it in byte 14 of the `21 03` reply (at most six); the
/// others, or no such reply, give `fallback`.
pub fn channels<H: Hid>(dev: &mut H, pid: u16, fallback: u8) -> io::Result<u8> {
    if !ASKED.contains(&pid) {
        return Ok(fallback);
    }
    dev.write(&request([0x10, 0x01]))?;
    dev.write(&request([0x20, 0x03]))?;
    let mut r = [0u8; LEN];
    for _ in 0..8 {
        if dev.read(&mut r, 500)? == 0 {
            break;
        }
        if r[..2] == [0x21, 0x03] {
            return Ok(r[14].min(6));
        }
    }
    Ok(fallback)
}

/// Appends one frame of product `pid` to `out`: each lit channel's reports, and a Kraken X3's logo
/// as its own report (`2A 04 04 04`).
pub fn frame(pid: u16, colours: &[Vec<[u8; 3]>], out: &mut Vec<[u8; LEN]>) {
    let kraken = !parts(pid).is_empty();
    for (ch, c) in colours.iter().enumerate() {
        match (kraken, ch, c.first()) {
            (true, 2, Some(&[r, g, b])) => out.push(logo([g, r, b])),
            (true, 2, None) => {}
            _ => channel(ch as u8, c, kraken, out),
        }
    }
}

/// Appends one channel's reports to `out`: colours `22 10` (LEDs 1 to 20) and `22 11` (21 to 40),
/// each the channel bit, `00`, then G R B per LED; then apply `22 A0`. `both` always sends both
/// colour reports. Drops colours past `MAX_CHANNEL_LEDS`; nothing for no colours.
pub fn channel(channel: u8, colours: &[[u8; 3]], both: bool, out: &mut Vec<[u8; LEN]>) {
    let colours = &colours[..colours.len().min(MAX_CHANNEL_LEDS)];
    if colours.is_empty() {
        return;
    }
    let bit = 1 << channel;
    let reports = if both {
        2
    } else {
        colours.len().div_ceil(PER_REPORT)
    };
    for group in 0..reports {
        let mut p = [0u8; LEN];
        p[..4].copy_from_slice(&[0x22, 0x10 | group as u8, bit, 0x00]);
        let chunk = colours.iter().skip(group * PER_REPORT).take(PER_REPORT);
        for (i, c) in chunk.enumerate() {
            p[4 + i * 3..7 + i * 3].copy_from_slice(&[c[1], c[0], c[2]]);
        }
        out.push(p);
    }
    out.push(apply(bit));
}

fn apply(bit: u8) -> [u8; LEN] {
    let mut p = [0u8; LEN];
    p[..16].copy_from_slice(&[
        0x22, 0xA0, bit, 0, 0x01, 0, 0, 0x28, 0, 0, 0x80, 0, 0x32, 0, 0, 0x01,
    ]);
    p
}

/// The Kraken X3 logo's report.
fn logo(grb: [u8; 3]) -> [u8; LEN] {
    let mut p = [0u8; LEN];
    p[..7].copy_from_slice(&[0x2A, 0x04, 0x04, 0x04, 0x00, 0x32, 0x00]);
    p[7..10].copy_from_slice(&grb);
    p[56..60].copy_from_slice(&[0x01, 0x00, 0x01, 0x03]);
    p
}

/// Whether a report may be sent: the two requests, channel colours, apply or the logo. Anything
/// else (effects, fan speeds, other commands) is refused.
pub fn allowed(p: &[u8]) -> bool {
    let zeros = |from: usize| p[from..].iter().all(|&b| b == 0);
    p.len() == LEN
        && match p[..2] {
            [0x10, 0x01] | [0x20, 0x03] => zeros(2),
            [0x2A, 0x04] => p == logo([p[7], p[8], p[9]]),
            [0x22, 0x10 | 0x11] => {
                p[2].count_ones() == 1 && p[2] < 0x40 && p[3] == 0 && zeros(4 + PER_REPORT * 3)
            }
            [0x22, 0xA0] => p[2].count_ones() == 1 && p[2] < 0x40 && p == apply(p[2]),
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shimmer_transport::Record;

    #[test]
    fn a_channel_gets_its_colour_reports_then_apply() {
        let mut out = Vec::new();
        let colours: Vec<[u8; 3]> = (0..25u8).map(|i| [i, 100, 200]).collect();
        channel(2, &colours, false, &mut out);
        assert_eq!(out.len(), 3);
        assert_eq!(
            &out[0][..7],
            &[0x22, 0x10, 0x04, 0x00, 100, 0, 200],
            "G R B"
        );
        assert_eq!(&out[1][..7], &[0x22, 0x11, 0x04, 0x00, 100, 20, 200]);
        assert_eq!(out[1][4 + 5 * 3], 0, "nothing past LED 25");
        assert_eq!(
            &out[2][..16],
            &[
                0x22, 0xA0, 0x04, 0, 0x01, 0, 0, 0x28, 0, 0, 0x80, 0, 0x32, 0, 0, 0x01
            ]
        );
        assert!(out.iter().all(|p| allowed(p)));
        out.clear();
        channel(0, &[[1; 3]; 60], false, &mut out);
        assert_eq!(out.len(), 3, "40 LEDs at most");
        channel(0, &[], false, &mut out);
        assert_eq!(out.len(), 3, "no colours, no reports");
    }

    #[test]
    fn a_kraken_sends_both_reports_and_its_logo_on_its_own() {
        let mut out = Vec::new();
        frame(
            0x2007,
            &[Vec::new(), vec![[1, 2, 3]; 8], vec![[4, 5, 6]]],
            &mut out,
        );
        let heads: Vec<_> = out.iter().map(|p| [p[0], p[1], p[2]]).collect();
        assert_eq!(
            heads,
            [
                [0x22, 0x10, 2],
                [0x22, 0x11, 2],
                [0x22, 0xA0, 2],
                [0x2A, 0x04, 4]
            ]
        );
        assert_eq!(&out[3][7..10], &[5, 4, 6], "G R B");
        assert_eq!(&out[3][56..60], &[1, 0, 1, 3]);
        assert!(out.iter().all(|p| allowed(p)));
    }

    #[test]
    fn hubs_report_their_channel_count() {
        let mut dev = Record::default();
        let mut info = vec![0u8; LEN];
        (info[0], info[1], info[14]) = (0x21, 0x03, 3);
        dev.replies = vec![vec![0x11, 0x01, 0, 0], info].into();
        assert_eq!(channels(&mut dev, 0x2006, 2).unwrap(), 3);
        assert!(dev.sent.iter().all(|p| allowed(p)));
        assert_eq!(
            channels(&mut Record::default(), 0x2021, 3).unwrap(),
            3,
            "not asked"
        );
    }

    #[test]
    fn other_commands_are_refused() {
        let mut fan = [0u8; LEN];
        fan[..3].copy_from_slice(&[0x62, 0x01, 0x01]);
        assert!(!allowed(&fan));
        let mut effect = apply(1);
        effect[7] = 0x03;
        assert!(!allowed(&effect));
        let mut two = apply(1);
        two[2] = 0x03;
        assert!(!allowed(&two), "one channel at a time");
        let mut rgb_header = logo([1, 2, 3]);
        rgb_header[2..4].copy_from_slice(&[0x08, 0x08]);
        assert!(!allowed(&rgb_header));
        assert_eq!(product(VID, 0x2011), Some(("NZXT RGB & Fan Controller", 6)));
    }
}
