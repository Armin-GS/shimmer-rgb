//! LIFX lights over LIFX's published LAN protocol (UDP port 56700). A bulb takes one colour; a strip
//! or beam takes one for each of its zones in a single message.

use super::{At, Lamp, Rgb, asked, hsv, one, udp};
use std::io;
use std::net::UdpSocket;
use std::time::Duration;

pub const PORT: u16 = 56700;
/// This program in the messages, so answers can be told from those to others.
const SOURCE: u32 = 0x5247_4253;
pub const GET_SERVICE: u16 = 2;
const GET_LIGHT: u16 = 101;
const SET_COLOUR: u16 = 102;
const LIGHT: u16 = 107;
const SET_POWER: u16 = 117;
const SET_ZONES: u16 = 510;
const GET_ZONES: u16 = 511;
const ZONES: u16 = 512;
/// Zones in one message.
const PER_MESSAGE: usize = 82;
/// The white of a colour without saturation, in kelvin, and how long a change takes, in ms.
const WHITE: u16 = 6500;
const FADE: u32 = 60;
const HEADER: usize = 36;

/// A message of `kind` to the light with serial number `serial` (zeros: every light, `tagged`).
pub fn message(kind: u16, serial: [u8; 6], sequence: u8, payload: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(HEADER + payload.len());
    m.extend(((HEADER + payload.len()) as u16).to_le_bytes());
    let tagged = if serial == [0; 6] { 0x2000 } else { 0 };
    m.extend((1024u16 | 0x1000 | tagged).to_le_bytes());
    m.extend(SOURCE.to_le_bytes());
    m.extend(serial);
    m.extend([0; 9]); // the serial number's last two bytes, six reserved, no answers wanted
    m.push(sequence);
    m.extend([0; 8]);
    m.extend(kind.to_le_bytes());
    m.extend([0; 2]);
    m.extend(payload);
    m
}

/// The kind, serial number and payload of an answer to this program.
pub fn read(m: &[u8]) -> Option<(u16, [u8; 6], &[u8])> {
    let ours = m.get(4..8)? == SOURCE.to_le_bytes();
    let kind = u16::from_le_bytes(m.get(32..34)?.try_into().ok()?);
    let serial = m.get(8..14)?.try_into().ok()?;
    ours.then_some((kind, serial, m.get(HEADER..)?))
}

fn hsbk(c: Rgb) -> [u8; 8] {
    let (h, s, v) = hsv(c);
    let share = |v: f32| (v * 65535.0).round() as u16;
    let mut out = [0; 8];
    let words = [share(h / 360.0), share(s), share(v), WHITE];
    for (o, w) in out.chunks_exact_mut(2).zip(words) {
        o.copy_from_slice(&w.to_le_bytes());
    }
    out
}

fn colour(hsbk: &[u8], fade: u32) -> Vec<u8> {
    let mut p = vec![0];
    p.extend(hsbk);
    p.extend(fade.to_le_bytes());
    p
}

/// `zones` from the zone `first` on, shown at once.
fn zones(first: usize, zones: &[[u8; 8]]) -> Vec<u8> {
    let mut p = FADE.to_le_bytes().to_vec();
    p.push(1);
    p.extend((first as u16).to_le_bytes());
    p.push(zones.len() as u8);
    p.extend(zones.as_flattened());
    p.resize(8 + PER_MESSAGE * 8, 0);
    p
}

pub fn serial(hex: &str) -> [u8; 6] {
    let byte = |i: usize| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok();
    std::array::from_fn(|i| byte(i).unwrap_or(0))
}

/// How many zones the light at `s` has; none for a bulb.
pub fn zone_count(s: &UdpSocket, serial: [u8; 6]) -> Option<u16> {
    let got = |m: &[u8]| {
        let (kind, _, p) = read(m)?;
        (kind == ZONES).then(|| Some(u16::from_le_bytes(p.get(..2)?.try_into().ok()?)))?
    };
    asked(s, &message(GET_ZONES, serial, 1, &[]), got).ok()
}

pub struct Light {
    socket: UdpSocket,
    serial: [u8; 6],
    sequence: u8,
    /// Its colour and power before.
    before: ([u8; 8], [u8; 2]),
    /// The colours of its zones before (the first message's), for a strip.
    zones_before: Vec<[u8; 8]>,
}

impl Light {
    pub fn open(at: &At) -> io::Result<Self> {
        let socket = udp(&at.host, at.port.unwrap_or(PORT))?;
        let serial = serial(&at.rest);
        let state = |m: &[u8]| {
            let (kind, _, p) = read(m)?;
            let get = || {
                Some((
                    p.get(..8)?.try_into().ok()?,
                    p.get(10..12)?.try_into().ok()?,
                ))
            };
            (kind == LIGHT).then(get)?
        };
        let before = asked(&socket, &message(GET_LIGHT, serial, 0, &[]), state)?;
        let mut l = Self {
            socket,
            serial,
            sequence: 0,
            before,
            zones_before: Vec::new(),
        };
        if at.rest.ends_with('z') {
            let all = |m: &[u8]| {
                let (kind, _, p) = read(m)?;
                let n = usize::from(*p.get(4)?).min(PER_MESSAGE);
                let zones = p.get(5..5 + n * 8)?.as_chunks().0.to_vec();
                (kind == ZONES).then_some(zones)
            };
            let ask = message(GET_ZONES, serial, 1, &[]);
            l.zones_before = asked(&l.socket, &ask, all).unwrap_or_default();
        }
        if l.before.1 == [0, 0] {
            l.power([0xFF; 2])?;
        }
        Ok(l)
    }

    fn send(&mut self, kind: u16, payload: &[u8]) -> io::Result<()> {
        self.sequence = self.sequence.wrapping_add(1);
        let m = message(kind, self.serial, self.sequence, payload);
        self.socket.send(&m).map(drop)
    }

    fn power(&mut self, level: [u8; 2]) -> io::Result<()> {
        self.send(SET_POWER, &[level[0], level[1], 0, 0, 0, 0])
    }

    fn zones(&mut self, all: &[[u8; 8]]) -> io::Result<()> {
        for (i, part) in all.chunks(PER_MESSAGE).enumerate() {
            self.send(SET_ZONES, &zones(i * PER_MESSAGE, part))?;
        }
        Ok(())
    }
}

impl Lamp for Light {
    fn show(&mut self, colours: &[Rgb]) -> io::Result<bool> {
        if colours.len() > 1 {
            let all: Vec<[u8; 8]> = colours.iter().map(|&c| hsbk(c)).collect();
            self.zones(&all)?;
        } else {
            self.send(SET_COLOUR, &colour(&hsbk(one(colours)), FADE))?;
        }
        Ok(true)
    }

    fn gap(&self) -> Duration {
        Duration::from_millis(60) // a light takes at most 20 messages a second
    }

    fn check(&mut self) -> io::Result<bool> {
        // a colour does not switch it on, and one lost on the way is made up for
        Ok(true)
    }

    fn restore(&mut self) {
        let (colours, power) = self.before;
        let zones = std::mem::take(&mut self.zones_before);
        let _ = match zones.is_empty() {
            true => self.send(SET_COLOUR, &colour(&colours, 400)),
            false => self.zones(&zones),
        };
        std::thread::sleep(self.gap());
        let _ = self.power(power);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_match_the_ones_worked_out_by_hand() {
        let bytes = |s: &str| -> Vec<u8> {
            s.split(' ')
                .map(|b| u8::from_str_radix(b, 16).unwrap())
                .collect()
        };
        let bulb = serial("d073d5010203");
        let all = message(GET_SERVICE, [0; 6], 1, &[]);
        assert_eq!(all[..8], bytes("24 00 00 34 53 42 47 52"));
        assert_eq!(
            all[8..],
            bytes(
                "00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 01 00 00 00 00 00 00 00 00 02 00 00 00"
            )
        );
        let red = message(SET_COLOUR, bulb, 2, &colour(&hsbk([255, 0, 0]), 50));
        assert_eq!(red[..4], bytes("31 00 00 14"));
        assert_eq!(
            red[8..],
            bytes(
                "D0 73 D5 01 02 03 00 00 00 00 00 00 00 00 00 02 00 00 00 00 00 00 00 00 66 00 00 00 00 00 00 FF FF FF FF 64 19 32 00 00 00"
            )
        );
        assert_eq!(hsbk([0, 0, 255])[..6], bytes("AA AA FF FF FF FF"));
        assert_eq!(hsbk([0, 128, 0])[..6], bytes("55 55 FF FF 80 80"));
        assert_eq!(read(&red).unwrap().0, SET_COLOUR);
        assert_eq!(read(&red[..20]), None);
    }

    #[test]
    fn a_strip_takes_82_zones_a_message() {
        let p = zones(82, &[[7; 8], [9; 8]]);
        assert_eq!(p.len(), 664);
        assert_eq!(p[..8], [60, 0, 0, 0, 1, 82, 0, 2]);
        assert_eq!((p[8], p[16], p[24]), (7, 9, 0));
    }
}
