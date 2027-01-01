//! Gigabyte RGB Fusion 2 USB motherboard lighting controller (ITE IT5711 family). Commands and why
//! each is allowed or blocked: docs/hardware/gigabyte-fusion2-usb.md.

use shimmer_transport::Hid;
use std::io;
use std::thread;
use std::time::Duration;

pub const VID: u16 = 0x048D;
pub const PIDS: [u16; 4] = [0x5711, 0x5702, 0x8950, 0x8297];
pub const USAGE_PAGE: u16 = 0xFF89;
pub const USAGE: u16 = 0xCC;
const REPORT_ID: u8 = 0xCC;
const LEN: usize = 64;
const LEDS_PER_PACKET: usize = 19;

/// The addressable headers, in the order of their calibration slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Header {
    Argb1,
    Argb2,
    Argb3,
    Argb4,
    Onboard1,
    Onboard2,
}

impl Header {
    pub const ALL: [Header; 6] = [
        Header::Argb1,
        Header::Argb2,
        Header::Argb3,
        Header::Argb4,
        Header::Onboard1,
        Header::Onboard2,
    ];

    fn packet_byte(self) -> u8 {
        [0x58, 0x59, 0x62, 0x63, 0x64, 0x65][self as usize]
    }

    fn builtin_bit(self) -> u8 {
        [0x01, 0x02, 0x08, 0x10, 0x20, 0x40][self as usize]
    }
}

/// A lighting zone of a board: its zone index, whether it is an addressable header, its name.
#[derive(Debug, PartialEq)]
pub struct Zone {
    pub led: u8,
    pub argb: bool,
    pub name: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/fusion2_boards.rs"));

impl Zone {
    pub fn header(&self) -> Header {
        match self.led {
            3 | 6 => Header::Argb2,
            7 => Header::Argb3,
            8 => Header::Argb4,
            9 => Header::Onboard1,
            10 => Header::Onboard2,
            _ => Header::Argb1,
        }
    }
}

/// The zones of the board with this firmware name on the controller with this product ID and device
/// number; an unlisted board gets the chip's generic zones.
pub fn zones(pid: u16, device_num: u8, board: &str) -> &'static [Zone] {
    let generic = match (device_num, pid) {
        (1, 0x5711) => 4,
        (1, _) => 1,
        (_, 0x8950) => 2,
        (_, 0x5711) => 3,
        _ => 0,
    };
    let board = board.trim();
    let b = BOARDS
        .iter()
        .find(|b| b.0 == board && b.1 == device_num)
        .unwrap_or(&BOARDS[generic]);
    LAYOUTS[usize::from(b.2)]
}

/// What the controller reports about itself (`60`, and `61` on the IT5711).
#[derive(Debug, PartialEq)]
pub struct Info {
    pub product: String,
    pub firmware: String,
    pub chip_id: u32,
    pub device_num: u8,
    pub strip_detect: u8,
    pub support_flags: u8,
    /// LED-count code per header (0 to 4: 32, 64, 256, 512, 1024 LEDs).
    pub led_count_codes: [u8; 6],
    /// Byte position of red, green and blue in each LED, per header; `None` when the stored
    /// calibration is no valid order. Such a header is not streamed without a user-set order.
    pub channel_order: [Option<[usize; 3]>; 6],
}

impl Info {
    /// Whether Gen2 strip detection is available.
    pub fn supports_gen2(&self, pid: u16) -> bool {
        self.device_num == 0
            && [0x5702, 0x5711, 0x8950].contains(&pid)
            && self.support_flags & 0x01 != 0
            && self.strip_detect == 1
    }

    pub fn supports_lamp_array(&self) -> bool {
        self.support_flags & 0x02 != 0
    }
}

fn u32_at(r: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([r[i], r[i + 1], r[i + 2], r[i + 3]])
}

/// Calibration word to channel positions: bits 16 to 23 hold red's byte position, 8 to 15 green's,
/// 0 to 7 blue's. `None` unless they are a permutation of 0, 1, 2.
fn order(cal: u32) -> Option<[usize; 3]> {
    let o = [
        (cal >> 16 & 0xFF) as usize,
        (cal >> 8 & 0xFF) as usize,
        (cal & 0xFF) as usize,
    ];
    let mut seen = [false; 3];
    for &p in &o {
        if p > 2 || std::mem::replace(&mut seen[p], true) {
            return None;
        }
    }
    Some(o)
}

/// Parses the `60` reply and, on the IT5711, the `61` reply (calibration of headers 3 to 6).
pub fn parse_info(r60: &[u8], r61: Option<&[u8]>) -> Option<Info> {
    if r60.len() < LEN || r60[0] != REPORT_ID {
        return None;
    }
    let product = String::from_utf8_lossy(&r60[12..40])
        .trim_end_matches('\0')
        .trim()
        .to_string();
    let firmware = format!("{}.{}.{}.{}", r60[4], r60[5], r60[6], r60[7]);
    let codes = |b: u8| [b & 0x0F, b >> 4];
    let [c0, c1] = codes(r60[8]);
    let [c2, c3] = codes(r60[9]);
    let [c4, c5] = codes(r60[10]);
    let mut cal = [u32_at(r60, 44), u32_at(r60, 48), 0, 0, 0, 0];
    if let Some(r) = r61.filter(|r| r.len() >= 20) {
        for (slot, i) in [(2, 4), (3, 8), (4, 12), (5, 16)] {
            cal[slot] = u32_at(r, i);
        }
    }
    Some(Info {
        product,
        firmware,
        chip_id: u32_at(r60, 56),
        device_num: r60[2],
        strip_detect: r60[3],
        support_flags: r60[11],
        led_count_codes: [c0, c1, c2, c3, c4, c5],
        channel_order: cal.map(order),
    })
}

/// Whether a report may be sent. Refuses everything that can write the controller's memory, change
/// its configuration or turn its LampArray mode on.
pub fn allowed(r: &[u8]) -> bool {
    if r.len() != LEN || r[0] != REPORT_ID {
        return false;
    }
    match r[1] {
        0x60 | 0x61 => true,                                               // info reads
        0x38..=0x3F => true, // Gen2 strip scan and its reply request
        0x20..=0x27 | 0x90..=0x92 => true, // effect registers (volatile)
        0x28 | 0x32 => true, // apply, built-in effect on/off per header
        0x31 | 0x47 | 0x48 => r[2] == 0, // audio beat off; persistent lighting off; LampArray off
        0x58 | 0x59 | 0x62..=0x65 => r[4] as usize <= LEDS_PER_PACKET * 3, // colours
        _ => false, // 33 calibration, 47 01 and 5E save (flash), 34 LED count, 48 01 LampArray on
    }
}

fn cmd(a: u8, b: u8, c: u8) -> [u8; LEN] {
    let mut r = [0; LEN];
    r[..4].copy_from_slice(&[REPORT_ID, a, b, c]);
    r
}

pub struct Fusion2<H: Hid> {
    dev: H,
    pid: u16,
    /// Headers whose built-in effect is off (bit set), as last sent with `32`.
    builtin_off: u8,
    /// Whether `info` found a LampArray (Windows Dynamic Lighting) mode.
    lamp_array: bool,
}

impl<H: Hid> Fusion2<H> {
    pub fn new(dev: H, pid: u16) -> Self {
        Self {
            dev,
            pid,
            builtin_off: 0,
            lamp_array: false,
        }
    }

    pub fn pid(&self) -> u16 {
        self.pid
    }

    pub fn has_lamp_array(&self) -> bool {
        self.lamp_array
    }

    /// Turns the LampArray mode off (`48 00`); it runs a firmware effect that `32` does not stop.
    /// Volatile.
    pub fn lamp_array_off(&mut self) -> io::Result<()> {
        self.send(&cmd(0x48, 0, 0))
    }

    pub fn transport(&self) -> &H {
        &self.dev
    }

    pub fn into_inner(self) -> H {
        self.dev
    }

    fn send(&mut self, r: &[u8; LEN]) -> io::Result<()> {
        if !allowed(r) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("blocked command {:02X}", r[1]),
            ));
        }
        self.dev.send_feature(r)
    }

    fn read(&mut self, command: u8) -> io::Result<[u8; LEN]> {
        self.send(&cmd(command, 0, 0))?;
        let mut r = [0; LEN];
        r[0] = REPORT_ID;
        let n = self.dev.get_feature(&mut r)?;
        if n < LEN - 1 {
            return Err(io::Error::other(format!(
                "short reply to {command:02X}: {n} bytes"
            )));
        }
        Ok(r)
    }

    /// Reads the controller's description. Sends only read requests.
    pub fn info(&mut self) -> io::Result<Info> {
        let r60 = self.read(0x60)?;
        let r61 = if self.pid == 0x5711 {
            Some(self.read(0x61)?)
        } else {
            None
        };
        let info = parse_info(&r60, r61.as_ref().map(|r| &r[..]))
            .ok_or_else(|| io::Error::other("unreadable info reply"))?;
        self.lamp_array = info.supports_lamp_array();
        Ok(info)
    }

    /// Whether the controller takes the short sequence: `32 03` at start and colour packets
    /// alone in frames.
    fn reference(&self) -> bool {
        matches!(self.pid, 0x5702 | 0x8297)
    }

    /// The start sequence, all volatile. IT5702 and IT8297: headers 1 and 2 to streamed colours
    /// (`32 03`). Others: LampArray mode off, every effect register emptied and applied (else the
    /// power-up effect keeps running), audio beat off, every header's built-in effect off.
    pub fn start(&mut self) -> io::Result<()> {
        if self.reference() {
            return self.set_builtin_off(0x03);
        }
        if self.lamp_array {
            self.lamp_array_off()?;
        }
        self.clear_effects()?;
        self.send(&cmd(0x31, 0, 0))?;
        self.set_builtin_off(if self.pid == 0x5711 { 0x7B } else { 0x03 })
    }

    /// Empties every effect register and applies: all built-in zones off.
    pub fn clear_effects(&mut self) -> io::Result<()> {
        let it5711 = self.pid == 0x5711;
        let regs = (0x20..=0x27).chain((0x90..=0x92).filter(|_| it5711));
        for reg in regs {
            self.send(&cmd(reg, 0, 0))?;
        }
        self.apply()
    }

    /// Gen2 strip detection on one ARGB header: LEDs per detected segment, in chain order. Scans,
    /// waits 700 ms, reads the result, then turns persistent lighting off (`47 00`).
    pub fn scan_strips(&mut self, header: Header) -> io::Result<Vec<u16>> {
        let delta = match header {
            Header::Argb1 => 4,
            Header::Argb2 => 5,
            Header::Argb3 => 0,
            Header::Argb4 => 1,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "strip scan covers ARGB headers only",
                ));
            }
        };
        self.send(&cmd(0x38 + delta, 0, 0))?;
        thread::sleep(Duration::from_millis(700));
        let r = self.read(0x3A + delta)?;
        let leds = (0..(r[1] as usize).min(15))
            .map(|k| u16::from_le_bytes([r[2 + 2 * k], r[3 + 2 * k]]))
            .collect();
        thread::sleep(Duration::from_millis(20));
        self.send(&cmd(0x47, 0, 0))?;
        thread::sleep(Duration::from_millis(20));
        Ok(leds)
    }

    fn apply(&mut self) -> io::Result<()> {
        let all = if self.pid == 0x5711 { 0x07 } else { 0x00 };
        self.send(&cmd(0x28, 0xFF, all))
    }

    fn set_builtin_off(&mut self, mask: u8) -> io::Result<()> {
        if mask != self.builtin_off {
            self.send_builtin_off(mask)?;
            self.builtin_off = mask;
        }
        Ok(())
    }

    /// `32` and the 50 ms pause the controller needs after it. Not for every frame.
    fn send_builtin_off(&mut self, mask: u8) -> io::Result<()> {
        self.send(&cmd(0x32, mask, 0))?;
        thread::sleep(Duration::from_millis(50));
        Ok(())
    }

    /// Sends one frame of RGB colours to a header in 19-LED packets, in the header's channel
    /// order. Allocates nothing.
    pub fn stream(
        &mut self,
        header: Header,
        order: [usize; 3],
        colours: &[[u8; 3]],
    ) -> io::Result<()> {
        self.set_builtin_off(self.builtin_off | header.builtin_bit())?;
        for (n, chunk) in colours.chunks(LEDS_PER_PACKET).enumerate() {
            let mut r = [0; LEN];
            let offset = (n * LEDS_PER_PACKET * 3) as u16;
            r[..5].copy_from_slice(&[
                REPORT_ID,
                header.packet_byte(),
                offset as u8,
                (offset >> 8) as u8,
                (chunk.len() * 3) as u8,
            ]);
            for (i, c) in chunk.iter().enumerate() {
                for (ch, &pos) in order.iter().enumerate() {
                    r[5 + i * 3 + pos] = c[ch];
                }
            }
            self.send(&r)?;
        }
        Ok(())
    }

    /// Sends the built-in-effect switch again, since the controller can restart its stored effect
    /// after a wake. Does nothing on the IT5702 and IT8297.
    pub fn reassert(&mut self) -> io::Result<()> {
        if self.reference() {
            return Ok(());
        }
        self.send_builtin_off(self.builtin_off)
    }

    /// Ends a frame with the apply; the IT5702 and IT8297 need none.
    pub fn commit(&mut self) -> io::Result<()> {
        if self.reference() {
            return Ok(());
        }
        self.send(&cmd(0x28, 0, 0))
    }

    /// Shows one static colour on each single-colour zone (zone index, RGB), then applies; on the
    /// IT5702 and IT8297 after each zone, at brightness `5A`. Volatile.
    pub fn zone_colours(&mut self, colours: &[(u8, [u8; 3])]) -> io::Result<()> {
        let mut mask = 0u32;
        for &(led, rgb) in colours {
            let bit = 1u32 << led;
            let mut r = cmd(if led < 8 { 0x20 + led } else { 0x90 + led - 8 }, 0, 0);
            r[2..6].copy_from_slice(&bit.to_le_bytes()); // zone mask
            r[11] = 0x01; // effect: static
            r[12] = if self.reference() { 0x5A } else { 0xFF }; // brightness
            r[14..17].copy_from_slice(&[rgb[2], rgb[1], rgb[0]]);
            self.send(&r)?;
            if self.reference() {
                self.send(&cmd(0x28, 0xFF, 0))?;
            } else {
                mask |= bit;
            }
        }
        if mask == 0 {
            return Ok(());
        }
        let mut r = cmd(0x28, 0, 0);
        r[2..6].copy_from_slice(&mask.to_le_bytes());
        self.send(&r)
    }

    /// Turns every zone off: headers back to the built-in effects, then static black on all zones
    /// (the controller has no "off" mode). Volatile.
    pub fn stop(&mut self) -> io::Result<()> {
        self.set_builtin_off(0)?;
        let mut r = cmd(0x20, 0, 0);
        let all: u32 = if self.pid == 0x5711 { 0x07FF } else { 0xFF };
        r[2..6].copy_from_slice(&all.to_le_bytes()); // zone mask
        r[11] = 0x01; // effect: static; brightness (12, 13) and colour (14..18) stay 0
        self.send(&r)?;
        self.apply()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shimmer_transport::Record;

    fn info_reply() -> Vec<u8> {
        let mut r = vec![0u8; LEN];
        r[0] = REPORT_ID;
        r[3] = 1; // strip detect
        r[4..8].copy_from_slice(&[1, 2, 3, 4]);
        r[8] = 0x21; // header 1: code 1, header 2: code 2
        r[11] = 0x03; // Gen2 and LampArray supported
        r[12..19].copy_from_slice(b"IT5711\0");
        r[44..48].copy_from_slice(&0x0001_0002u32.to_le_bytes()); // header 1: GRB
        r[48..52].copy_from_slice(&0x0000_0102u32.to_le_bytes()); // header 2: RGB
        r[56..60].copy_from_slice(&0x5711_0001u32.to_le_bytes());
        r
    }

    #[test]
    fn reads_info_with_reads_only() {
        let mut dev = Record::default();
        let mut r61 = vec![0u8; LEN];
        r61[0] = REPORT_ID;
        r61[4..8].copy_from_slice(&0x00FF_0000u32.to_le_bytes()); // header 3: invalid order
        dev.replies.extend([info_reply(), r61]);
        let mut f = Fusion2::new(dev, 0x5711);
        let info = f.info().unwrap();
        assert_eq!(info.product, "IT5711");
        assert_eq!(info.firmware, "1.2.3.4");
        assert_eq!(&info.led_count_codes[..2], &[1, 2]);
        assert_eq!(info.channel_order[0], Some([1, 0, 2]));
        assert_eq!(info.channel_order[1], Some([0, 1, 2]));
        assert_eq!(info.channel_order[2], None);
        assert!(info.supports_gen2(0x5711) && info.supports_lamp_array());
        assert!(f.has_lamp_array());
        let sent = f.into_inner().sent;
        assert_eq!(
            sent.iter().map(|r| r[1]).collect::<Vec<_>>(),
            vec![0x60, 0x61]
        );
    }

    #[test]
    fn blocks_memory_and_configuration_writes() {
        assert!(!allowed(&cmd(0x47, 1, 0)), "persistent lighting on");
        assert!(allowed(&cmd(0x47, 0, 0)), "persistent lighting off");
        assert!(allowed(&cmd(0x48, 0, 0)), "LampArray off");
        for c in [0x33, 0x5E, 0x34, 0x48, 0x00, 0xFF] {
            assert!(!allowed(&cmd(c, 1, 0)), "{c:02X} must be blocked");
        }
        assert!(!allowed(&cmd(0x31, 1, 0)), "beat on");
        assert!(!allowed(&cmd(0x60, 0, 0)[..10]), "wrong length");
        let mut f = Fusion2::new(Record::default(), 0x5711);
        assert_eq!(
            f.send(&cmd(0x5E, 0, 0)).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(f.into_inner().sent.is_empty());
    }

    #[test]
    fn streams_colours_in_channel_order() {
        let mut f = Fusion2::new(Record::default(), 0x5711);
        let colours: Vec<[u8; 3]> = (0..20).map(|i| [i, 100 + i, 200]).collect();
        f.stream(Header::Argb2, [1, 0, 2], &colours).unwrap();
        f.stop().unwrap();
        let sent = f.into_inner().sent;
        assert_eq!(&sent[0][..3], &[REPORT_ID, 0x32, 0x02]); // built-in effect off on ARGB 2
        assert_eq!(&sent[1][..8], &[REPORT_ID, 0x59, 0, 0, 57, 100, 0, 200]); // GRB order
        assert_eq!(&sent[2][..8], &[REPORT_ID, 0x59, 57, 0, 3, 119, 19, 200]);
        assert_eq!(&sent[3][..3], &[REPORT_ID, 0x32, 0x00]); // built-in back on
        // static black on all 11 zones: zone mask 0x07FF, effect 1, brightness and colour 0
        assert_eq!(
            &sent[4][..12],
            &[REPORT_ID, 0x20, 0xFF, 0x07, 0, 0, 0, 0, 0, 0, 0, 0x01]
        );
        assert!(sent[4][12..].iter().all(|&b| b == 0));
        assert_eq!(&sent[5][..4], &[REPORT_ID, 0x28, 0xFF, 0x07]);
        assert_eq!(sent.len(), 6);
        assert!(sent.iter().all(|r| allowed(r)));
    }

    #[test]
    fn start_sequence_is_volatile_only() {
        let mut f = Fusion2::new(Record::default(), 0x5711);
        f.lamp_array = true;
        f.start().unwrap();
        // streaming needs no further `32`: every header's built-in effect is off
        f.stream(Header::Argb3, [0, 1, 2], &[[1, 2, 3]; 4]).unwrap();
        let sent = f.into_inner().sent;
        let cmds: Vec<u8> = sent.iter().map(|r| r[1]).collect();
        assert_eq!(
            cmds,
            vec![
                0x48, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x90, 0x91, 0x92, 0x28, 0x31,
                0x32, 0x62
            ]
        );
        assert_eq!(
            (sent[0][2], &sent[12][2..4], sent[14][2]),
            (0, &[0xFF, 0x07][..], 0x7B),
            "LampArray off, fast apply, all built-in off"
        );
        assert!(sent.iter().all(|r| allowed(r)));
    }

    #[test]
    fn it5702_frames_are_the_header_switch_then_colour_packets_alone() {
        let mut f = Fusion2::new(Record::default(), 0x5702);
        f.start().unwrap();
        f.reassert().unwrap();
        f.stream(Header::Argb1, [0, 1, 2], &[[1, 2, 3]; 20])
            .unwrap();
        f.commit().unwrap();
        let sent = f.into_inner().sent;
        let cmds: Vec<[u8; 3]> = sent.iter().map(|r| [r[1], r[2], r[4]]).collect();
        assert_eq!(cmds, [[0x32, 0x03, 0], [0x58, 0, 57], [0x58, 57, 3]]);
    }

    #[test]
    fn single_colour_zones_take_a_static_effect_then_the_apply() {
        let mut f = Fusion2::new(Record::default(), 0x5711);
        f.zone_colours(&[(2, [10, 20, 30]), (9, [1, 2, 3])])
            .unwrap();
        let sent = f.into_inner().sent;
        let mut zone = cmd(0x22, 0x04, 0);
        zone[11..17].copy_from_slice(&[0x01, 0xFF, 0, 30, 20, 10]);
        let mut high = cmd(0x91, 0, 0x02);
        high[11..17].copy_from_slice(&[0x01, 0xFF, 0, 3, 2, 1]);
        assert_eq!(
            sent,
            [zone.to_vec(), high.to_vec(), cmd(0x28, 0x04, 0x02).to_vec()]
        );
        let mut f = Fusion2::new(Record::default(), 0x5702);
        f.zone_colours(&[(1, [10, 20, 30])]).unwrap();
        let sent = f.into_inner().sent;
        assert_eq!((sent[0][1], sent[0][2], sent[0][12]), (0x21, 0x02, 0x5A));
        assert_eq!(
            sent[1],
            cmd(0x28, 0xFF, 0),
            "the reference apply after each zone"
        );
        assert!(sent.iter().all(|r| allowed(r)));
    }

    #[test]
    fn a_board_gets_its_listed_zones_or_its_chips_generic_ones() {
        let z = zones(0x5711, 0, "B850 AORUS ELITE WIFI7 ");
        let brief: Vec<_> = z.iter().map(|z| (z.led, z.argb)).collect();
        assert_eq!(
            brief,
            [(5, true), (6, true), (7, true), (2, false), (4, false)]
        );
        assert_eq!(
            z[..3].iter().map(Zone::header).collect::<Vec<_>>(),
            [Header::Argb1, Header::Argb2, Header::Argb3]
        );
        assert_eq!(
            zones(0x5711, 0, "Unknown board"),
            LAYOUTS[usize::from(BOARDS[3].2)]
        );
        assert_eq!(zones(0x5702, 1, ""), LAYOUTS[usize::from(BOARDS[1].2)]);
    }

    #[test]
    fn strip_scan_sends_the_documented_sequence() {
        let mut reply = vec![0u8; LEN];
        reply[..6].copy_from_slice(&[REPORT_ID, 2, 8, 0, 12, 0]);
        let mut dev = Record::default();
        dev.replies.push_back(reply);
        let mut f = Fusion2::new(dev, 0x5711);
        assert_eq!(f.scan_strips(Header::Argb1).unwrap(), vec![8, 12]);
        assert!(f.scan_strips(Header::Onboard1).is_err());
        let sent = f.into_inner().sent;
        assert_eq!(
            sent.iter().map(|r| (r[1], r[2])).collect::<Vec<_>>(),
            vec![(0x3C, 0), (0x3E, 0), (0x47, 0)]
        );
    }

    #[global_allocator]
    static A: shimmer_diag::CountingAlloc = shimmer_diag::CountingAlloc;

    struct Null;
    impl Hid for Null {
        fn send_feature(&mut self, _: &[u8]) -> io::Result<()> {
            Ok(())
        }
        fn get_feature(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Ok(0)
        }
        fn write(&mut self, _: &[u8]) -> io::Result<()> {
            Ok(())
        }
        fn read(&mut self, _: &mut [u8], _: i32) -> io::Result<usize> {
            Ok(0)
        }
    }

    #[test]
    fn streaming_a_frame_allocates_nothing() {
        let mut f = Fusion2::new(Null, 0x5711);
        let frame = [[10u8, 20, 30]; 120];
        f.stream(Header::Argb1, [0, 1, 2], &frame).unwrap(); // warm-up
        let before = shimmer_diag::allocations();
        for _ in 0..100 {
            f.stream(Header::Argb1, [0, 1, 2], &frame).unwrap();
        }
        assert_eq!(shimmer_diag::allocations(), before);
    }
}
