//! ASRock Polychrome USB motherboards (docs/hardware/asrock-polychrome-usb.md). Reads two
//! configuration tables (zones and their LED counts) and streams colours as 65-byte output reports.
//! Never writes the board's configuration.

use shimmer_transport::Hid;
use std::io;

pub const VID: u16 = 0x26CE;
pub const PID: u16 = 0x01A2;
/// The Risky-tier warning (docs/safety.md rule 13) of every output of these boards.
pub const RISK: &str = "a lighting controller of this kind was reported stuck on a few colours after other software drove it. Shimmer RGB reads the board's zone table and sends colours only, never an effect or a save.";
const LEN: usize = 65;
/// LEDs of an ARGB header's slot in the stream.
pub const MAX_HEADER_LEDS: usize = 80;
/// The LED count of an absent zone.
const ABSENT: u8 = 0x1E;
/// Colour bytes in a frame: 54 in the first report, 57 in each of the other 15.
const FRAME_BYTES: usize = 54 + 15 * 57;

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// 12 V RGB headers, one LED each (0 to 2).
    pub rgb: usize,
    /// ARGB headers 1, 2 and 3.
    pub argb: [bool; 3],
    /// LEDs of the chipset, I/O cover and board edge zones.
    pub board: [u8; 3],
}

impl Layout {
    /// LEDs of the 12 V headers, then the chipset, I/O cover and edge zones.
    pub fn board_leds(&self) -> usize {
        self.rgb + self.board.iter().map(|&n| usize::from(n)).sum::<usize>()
    }
}

/// The zones of two table replies. `counts` is table 2: from byte 4, the LED counts of 12 V
/// headers 1 and 2, ARGB headers 1 and 2, chipset, I/O cover, edge and ARGB header 3. `on` is
/// table 1: bit n of byte 4 is set when zone n is present. An absent zone has a clear bit or count
/// `1E`.
pub fn layout(counts: &[u8], on: &[u8]) -> Layout {
    let zone = |z: usize| {
        let n = counts[4 + z];
        if on[4] >> z & 1 == 1 && n != ABSENT {
            n
        } else {
            0
        }
    };
    Layout {
        rgb: if zone(1) == 1 {
            2
        } else {
            usize::from(zone(0) == 1)
        },
        argb: [zone(2) > 1, zone(3) > 1, zone(7) > ABSENT],
        board: [zone(4), zone(5), zone(6)],
    }
}

fn request(table: u8) -> [u8; LEN] {
    let mut p = [0; LEN];
    p[1..4].copy_from_slice(&[0x14, 0x00, table]);
    p
}

/// A board with a fixed layout in place of its tables, by motherboard name.
pub const BY_NAME: (&str, Layout) = (
    "X570 Taichi Razer Edition",
    Layout {
        rgb: 2,
        argb: [true, true, false],
        board: [30, 7, 12],
    },
);

/// Drops waiting replies, reads tables 2 and 1 and returns their zones, or `BY_NAME`'s for that
/// motherboard.
pub fn read_layout<H: Hid>(dev: &mut H, name: &str) -> io::Result<Layout> {
    let mut r = [0; LEN];
    while dev.read(&mut r, 0)? > 0 {}
    let mut ask = |table| -> io::Result<[u8; LEN]> {
        dev.write(&request(table))?;
        let mut r = [0; LEN];
        match dev.read(&mut r, 1000)? {
            n if n > 12 => Ok(r),
            _ => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "no reply from the ASRock controller",
            )),
        }
    };
    let counts = ask(0x02)?;
    let on = ask(0x01)?;
    if name == BY_NAME.0 {
        return Ok(BY_NAME.1);
    }
    Ok(layout(&counts, &on))
}

/// Fills `out` with one frame of 16 reports, R G B per LED: the 12 V headers, ARGB headers 1 and 2
/// (80 LEDs each, always present), the chipset, I/O cover and edge LEDs, then ARGB header 3 if the
/// board has it. `board` is in the order of `board_leds`.
pub fn frame(l: &Layout, board: &[[u8; 3]], headers: [&[[u8; 3]]; 3], out: &mut Vec<[u8; LEN]>) {
    let mut data = Vec::with_capacity(FRAME_BYTES);
    let mut add = |c: &[[u8; 3]], n: usize| {
        let at = data.len();
        data.extend(c.iter().take(n).flatten());
        data.resize(at + n * 3, 0);
    };
    let (rgb, rest) = board.split_at(l.rgb.min(board.len()));
    add(rgb, l.rgb);
    add(headers[0], MAX_HEADER_LEDS);
    add(headers[1], MAX_HEADER_LEDS);
    add(rest, l.board_leds() - l.rgb);
    if l.argb[2] {
        add(headers[2], MAX_HEADER_LEDS);
    }
    data.resize(FRAME_BYTES, 0);
    out.clear();
    let mut p = [0; LEN];
    p[1..9].copy_from_slice(&[0x10, 0x00, 0xFF, 0xE3, 0x00, 0x00, 0x2F, 0x01]);
    p[9..63].copy_from_slice(&data[..54]);
    out.push(p);
    for chunk in data[54..].chunks(57) {
        let mut p = [0; LEN];
        p[1..5].copy_from_slice(&[0x10, 0x00, 0xFF, 0xE4]);
        p[5..62].copy_from_slice(chunk);
        out.push(p);
    }
}

/// Whether a report may be sent: the two table reads and the colour stream. Zone effects
/// (`10 00 zone mode`), the colour-order and LED-count tables (`15`) and saving (`12`) are
/// refused.
pub fn allowed(p: &[u8]) -> bool {
    let zeros = |from: usize| p[from..].iter().all(|&b| b == 0);
    p.len() == LEN
        && p[0] == 0
        && match p[1..5] {
            [0x14, 0x00, 0x01 | 0x02, 0x00] => zeros(4),
            [0x10, 0x00, 0xFF, 0xE3] => p[5..9] == [0x00, 0x00, 0x2F, 0x01] && zeros(63),
            [0x10, 0x00, 0xFF, 0xE4] => zeros(62),
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shimmer_transport::Record;

    fn reply(bytes: &[u8]) -> Vec<u8> {
        let mut r = vec![0; 64];
        r[4..4 + bytes.len()].copy_from_slice(bytes);
        r
    }

    #[test]
    fn zones_come_from_the_tables() {
        let mut dev = Record::default();
        dev.replies.push_back(Vec::new());
        dev.replies.push_back(reply(&[1, 1, 80, 80, 6, 7, 12, 100]));
        dev.replies.push_back(reply(&[0b1110_1101]));
        let l = read_layout(&mut dev, "").unwrap();
        assert_eq!(
            l,
            Layout {
                rgb: 1,
                argb: [true, true, true],
                board: [0, 7, 12],
            },
            "12 V header 2 and the chipset are switched off"
        );
        assert_eq!(l.board_leds(), 20);
        assert_eq!(dev.sent, [request(2).to_vec(), request(1).to_vec()]);
        dev.replies = vec![Vec::new(), reply(&[0]), reply(&[0])].into();
        assert_eq!(
            read_layout(&mut dev, BY_NAME.0).unwrap(),
            BY_NAME.1,
            "by name"
        );
        assert_eq!(
            layout(
                &reply(&[1, 1, ABSENT, 80, 0, 0, 0, ABSENT]),
                &reply(&[0xFF])
            )
            .argb,
            [false, true, false]
        );
    }

    #[test]
    fn a_frame_puts_each_zone_in_its_slot() {
        let l = Layout {
            rgb: 1,
            argb: [true, false, true],
            board: [0, 2, 0],
        };
        let mut out = Vec::new();
        let board = [[1, 2, 3], [4, 5, 6], [7, 8, 9]];
        frame(
            &l,
            &board,
            [&[[10, 11, 12]], &[], &[[13, 14, 15]; 90]],
            &mut out,
        );
        assert_eq!(out.len(), 16);
        assert_eq!(
            &out[0][..15],
            &[
                0, 0x10, 0, 0xFF, 0xE3, 0, 0, 0x2F, 0x01, 1, 2, 3, 10, 11, 12
            ]
        );
        let data: Vec<u8> = std::iter::once(&out[0][9..63])
            .chain(out[1..].iter().map(|p| &p[5..62]))
            .flatten()
            .copied()
            .collect();
        let mobo = 3 + 2 * 240;
        assert_eq!(&data[mobo..mobo + 6], &[4, 5, 6, 7, 8, 9]);
        assert_eq!(
            &data[mobo + 6..mobo + 9],
            &[13, 14, 15],
            "header 3 after the board"
        );
        assert_eq!(data[mobo + 6 + 240 - 1], 15, "80 LEDs of header 3");
        assert_eq!(data[mobo + 6 + 240], 0, "no more than 80");
        assert!(out.iter().all(|p| allowed(p)));
    }

    #[test]
    fn effects_and_tables_writes_are_refused() {
        let mut p = request(1);
        assert!(allowed(&p));
        p[1..6].copy_from_slice(&[0x10, 0x00, 0x02, 0x01, 0xFF]);
        assert!(!allowed(&p), "a zone effect");
        p[1..5].copy_from_slice(&[0x15, 0x00, 0x03, 0x00]);
        assert!(!allowed(&p), "the colour-order table");
        p[1..5].copy_from_slice(&[0x12, 0x00, 0x00, 0x00]);
        assert!(!allowed(&p), "save");
    }
}
