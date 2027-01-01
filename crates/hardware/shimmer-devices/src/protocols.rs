//! Devices driven from protocol files (`data/protocols/*.toml`): packet templates and the devices
//! they drive. Only colours, the packet's place in the frame and checksums vary; a template fixes
//! every other byte. `build.rs` checks the templates and builds the tables below.

/// One piece of a packet template.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Byte(u8),
    /// A device value, by its index in `Driven::values`.
    Value(u8),
    /// The device value at this index plus the packet's index in the frame.
    Each(u8),
    /// The packet's index in the frame, plus this.
    Row(u8),
    /// Index of the packet's first LED in the frame.
    First,
    /// Number of LEDs in the packet, minus one.
    Last,
    /// Number of LEDs in the packet.
    Count,
    /// The hub channel, plus this.
    Channel(u8),
    /// 1 shifted left by the hub channel.
    Bit,
    /// Number of LED packets in the frame.
    Packets,
    /// Places from the packet's first to the frame's end, less this.
    Left(u8),
    /// The packet's LED colours, three bytes each, picked from R, G, B by index.
    Colours([u8; 3]),
    /// As `Colours`, each LED's ID (`Driven::ids`) before its three bytes.
    IdColours([u8; 3]),
    /// The ID of the packet's place at this index; 0 past the last place.
    Id(u8),
    /// As `Colours`, this byte before each LED's three bytes.
    TagColours(u8, [u8; 3]),
    /// The places `from` to `to` (excluded) after the packet's first, `width` bytes each, picked
    /// from R, G, B by `order`.
    Places {
        from: u8,
        to: u8,
        order: [u8; 3],
        width: u8,
    },
    /// Bytes `from` to `to` (excluded) of the frame's colour buffer: R, G, B per place.
    Bytes(u16, u16),
    /// As `Bytes`, two bytes per place: 5 bits red, 6 green, 5 blue, low byte first.
    Bytes565(u16, u16),
    /// Zero bytes up to this offset.
    At(u16),
    /// XOR of the bytes between two offsets (both included), filled in last.
    Xor(u16, u16),
    /// XOR of this many first bytes of the frame, without each report's byte 0, filled in last.
    FrameXor(u16),
}

/// LEDs in one frame packet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PerPacket {
    Fixed(u16),
    /// A device value, by index.
    Value(u8),
}

#[derive(Debug)]
pub struct Protocol {
    pub id: &'static str,
    /// Feature reports, else output reports.
    pub feature: bool,
    /// Each frame report waits for the device's answer: an input report repeating an output
    /// report's first three bytes, or a feature read after a feature report.
    pub answers: bool,
    /// Packets that write the device's memory, sent after `start` in the same way, and only while
    /// the user has turned writing on for the device.
    pub save: &'static [&'static [Part]],
    /// Sending `save` at every start has no reported failures.
    pub save_known: bool,
    /// Bytes in every report, report ID included.
    pub length: u16,
    pub per_packet: PerPacket,
    /// Sent once before the first frame.
    pub start: &'static [&'static [Part]],
    /// Sent before every frame's LED packets.
    pub before: &'static [&'static [Part]],
    /// Sent per LED packet: packet n (on a hub, every packet of channel n) uses template n, or the
    /// last one.
    pub frame: &'static [&'static [Part]],
    /// Sent after every frame's LED packets; places in them count from the frame's first.
    pub then: &'static [&'static [Part]],
    /// Sent once per frame after every channel of a hub, as frame reports.
    pub end: &'static [&'static [Part]],
    /// Wait after each `before`, LED and `then` packet, in ms.
    pub gap_ms: u8,
    /// Wait after each start packet, in ms.
    pub start_gap_ms: u8,
    /// Wait after each frame's last packet (on a hub, each channel's), in ms.
    pub rest_ms: u16,
    /// Seconds before an unchanged frame is sent again.
    pub repeat_s: u16,
    /// The `then` packets' kind (true: feature) and length, where they differ from the frame's.
    pub then_as: Option<(bool, u16)>,
    /// The `before` packets are feature reports, followed by this wait in ms.
    pub before_feature: Option<u8>,
    /// The `start` packets' kind (true: feature) and length, where they differ from the frame's.
    pub start_as: Option<(bool, u16)>,
    /// A second HID collection: interface (-1 for any), usage page, usage (`None` for any).
    pub second: Option<(i8, u16, Option<u16>)>,
    /// Whether the start and the closing packets go to `second`.
    pub second_for: (bool, bool),
    /// A feature report (ID, length with the ID) read before the start packets. The device is
    /// driven only when it comes back that long.
    pub check: Option<(u8, u16)>,
    /// The status input report is read before each frame until the byte at this offset differs from
    /// this value (busy). Its ID and length are the frame's.
    pub ready: Option<(u8, u8)>,
    /// The Risky-tier warning (docs/safety.md rule 13); empty for none.
    pub risk: &'static str,
    /// Per cent of each colour channel sent, rounded down.
    pub scale: u8,
    /// The least value sent for a colour channel.
    pub floor: u8,
    /// A hub's channels, each with up to `Driven::leds` LEDs; a frame goes out once per lit
    /// channel. 0 for a device with fixed LEDs.
    pub channels: u8,
}

/// A device a protocol drives, matched on its IDs and HID collection.
#[derive(Clone, Copy, Debug)]
pub struct Driven {
    pub vid: u16,
    pub pid: u16,
    pub interface: Option<i32>,
    pub usage_page: Option<u16>,
    pub usage: Option<u16>,
    pub name: &'static str,
    pub kind: &'static str,
    pub leds: u16,
    /// Rows and columns when the LEDs form a full grid, row by row.
    pub grid: Option<(u8, u8)>,
    /// Each LED's ID, for protocols that address LEDs by ID; else empty.
    pub ids: &'static [u8],
    /// Each LED's column and row, when they form no full grid; else empty.
    pub at: &'static [[u8; 2]],
    /// The LED at each place of the frame (255: none, black; 254: none, sent as FF FF FF); empty
    /// when the places are the LEDs in order.
    pub slots: &'static [u8],
    pub protocol: &'static Protocol,
    pub values: &'static [u8],
    /// Whether the protocol is confirmed on the device.
    pub tested: bool,
    /// Origin of the packets: 1 the maker's software, 2 an established lighting app, 3 another
    /// working tool, 4 a close match, 5 a distant match (4 and 5 are experimental).
    pub source: u8,
    /// The hub channel filled (`on_channel`); else 0.
    pub channel: u8,
}

include!(concat!(env!("OUT_DIR"), "/protocols.rs"));

/// The protocol entries for a vendor and product ID, one per collection.
pub fn driven(vid: u16, pid: u16) -> &'static [Driven] {
    let from = DRIVEN.partition_point(|d| (d.vid, d.pid) < (vid, pid));
    let to = DRIVEN.partition_point(|d| (d.vid, d.pid) <= (vid, pid));
    &DRIVEN[from..to]
}

/// Every driven device, sorted by vendor and product ID.
pub fn all() -> &'static [Driven] {
    DRIVEN
}

impl Driven {
    /// This hub, filling channel `ch` with `leds` LEDs.
    pub fn on_channel(&self, ch: usize, leds: usize) -> Driven {
        Driven {
            channel: ch as u8,
            leds: leds as u16,
            ..*self
        }
    }

    fn per_packet(&self) -> usize {
        match self.protocol.per_packet {
            PerPacket::Fixed(n) => n.into(),
            PerPacket::Value(i) => self.values[usize::from(i)].into(),
        }
    }

    fn places(&self) -> usize {
        match self.slots.len() {
            0 => self.leds.into(),
            n => n,
        }
    }

    /// The colour sent for a place of the frame.
    fn colour(&self, colours: &[[u8; 3]], place: usize) -> [u8; 3] {
        let led = match self.slots.get(place) {
            Some(254) => return [255; 3],
            Some(&s) => usize::from(s),
            None if self.slots.is_empty() => place,
            None => return [0; 3],
        };
        let s = u16::from(self.protocol.scale);
        let c = colours.get(led).copied().unwrap_or_default();
        c.map(|v| ((u16::from(v) * s / 100) as u8).max(self.protocol.floor))
    }

    /// Whether packet `i` of a frame is a feature report (else an output report).
    pub fn feature(&self, i: usize) -> bool {
        match self.protocol.then_as {
            Some((f, _)) if i >= self.packets() - self.protocol.then.len() => f,
            _ if i < self.protocol.before.len() && self.protocol.before_feature.is_some() => true,
            _ => self.protocol.feature,
        }
    }

    /// Whether packet `i` of a frame goes to the second collection.
    pub fn on_second(&self, i: usize) -> bool {
        self.protocol.second_for.1 && i >= self.packets() - self.protocol.then.len()
    }

    pub fn packets(&self) -> usize {
        let p = self.protocol;
        p.before.len() + self.places().div_ceil(self.per_packet()) + p.then.len()
    }

    pub fn start(&self) -> Vec<Vec<u8>> {
        let length = self.protocol.start_as.map(|s| s.1);
        self.filled(self.protocol.start, length)
    }

    /// Whether the start packets are feature reports, else output reports.
    pub fn start_feature(&self) -> bool {
        self.protocol
            .start_as
            .map_or(self.protocol.feature, |s| s.0)
    }

    pub fn end(&self) -> Vec<Vec<u8>> {
        self.filled(self.protocol.end, None)
    }

    pub fn save(&self) -> Vec<Vec<u8>> {
        self.filled(self.protocol.save, self.protocol.start_as.map(|s| s.1))
    }

    fn filled(&self, list: &[&[Part]], length: Option<u16>) -> Vec<Vec<u8>> {
        let length = length.unwrap_or(self.protocol.length);
        list.iter()
            .map(|t| {
                let mut b = vec![0; length.into()];
                self.fill(t, &mut b);
                b
            })
            .collect()
    }

    /// Fills `out` with one frame of `colours`, one per LED; missing colours are black. Allocates
    /// nothing once `out` is sized.
    pub fn frame(&self, colours: &[[u8; 3]], out: &mut Vec<Vec<u8>>) {
        let len = usize::from(self.protocol.length);
        out.resize_with(self.packets(), Vec::new);
        let (places, per) = (self.places(), self.per_packet());
        let before = self.protocol.before;
        let mut frame_xor = None;
        for (i, b) in out.iter_mut().enumerate() {
            let closing = i >= before.len() + places.div_ceil(per);
            let len = match self.protocol.then_as {
                Some((_, l)) if closing => usize::from(l),
                _ => len,
            };
            b.resize(len, 0);
            b.fill(0);
            let Some(row) = i.checked_sub(before.len()) else {
                frame_xor = frame_xor.or(self
                    .fill_leds(before[i], 0, 0, 0, colours, b)
                    .map(|c| (i, c)));
                continue;
            };
            let first = row * per;
            if first < places {
                let end = (first + per).min(places);
                let n = match self.protocol.channels {
                    0 => row,
                    _ => self.channel.into(),
                };
                let frames = self.protocol.frame;
                let t = frames[n.min(frames.len() - 1)];
                frame_xor = frame_xor.or(self
                    .fill_leds(t, row, first, end - first, colours, b)
                    .map(|c| (i, c)));
            } else {
                let t = self.protocol.then[row - places.div_ceil(per)];
                frame_xor = frame_xor.or(self.fill_leds(t, row, 0, 0, colours, b).map(|c| (i, c)));
            }
        }
        if let Some((i, (at, len))) = frame_xor {
            let bytes = out.iter().flat_map(|p| &p[1..]).take(len.into());
            out[i][at] = bytes.fold(0, |x, b| x ^ b);
        }
    }

    fn fill_leds(
        &self,
        t: &[Part],
        row: usize,
        first: usize,
        count: usize,
        c: &[[u8; 3]],
        b: &mut [u8],
    ) -> Option<(usize, u16)> {
        let (mut at, mut frame_xor) = (0, None);
        let mut xors = [(0u16, 0u16, 0usize); 2];
        let mut nx = 0;
        for p in t {
            match *p {
                Part::Row(plus) => b[at] = (row + usize::from(plus)) as u8,
                Part::Each(i) => b[at] = self.values[usize::from(i) + row],
                Part::First => b[at] = first as u8,
                Part::Last => b[at] = count.saturating_sub(1) as u8,
                Part::Count => b[at] = count as u8,
                Part::Id(n) => b[at] = self.ids.get(first + usize::from(n)).copied().unwrap_or(0),
                Part::Packets => b[at] = self.places().div_ceil(self.per_packet()) as u8,
                Part::Left(less) => {
                    let left = self.places().saturating_sub(first);
                    b[at] = left.saturating_sub(less.into()) as u8
                }
                Part::Colours(order) => {
                    for i in 0..count {
                        let rgb = self.colour(c, first + i);
                        for (k, &o) in order.iter().enumerate() {
                            b[at + i * 3 + k] = rgb[usize::from(o)];
                        }
                    }
                    at += count * 3;
                    continue;
                }
                Part::Places {
                    from,
                    to,
                    order,
                    width,
                } => {
                    let w = usize::from(width);
                    for (i, place) in (usize::from(from)..usize::from(to)).enumerate() {
                        let rgb = self.colour(c, first + place);
                        for (k, &o) in order[..w].iter().enumerate() {
                            b[at + i * w + k] = rgb[usize::from(o)];
                        }
                    }
                    at += usize::from(to - from) * w;
                    continue;
                }
                Part::Bytes(from, to) => {
                    for (i, k) in (usize::from(from)..usize::from(to)).enumerate() {
                        b[at + i] = self.colour(c, k / 3)[k % 3];
                    }
                    at += usize::from(to - from);
                    continue;
                }
                Part::Bytes565(from, to) => {
                    for (i, k) in (usize::from(from)..usize::from(to)).enumerate() {
                        let [r, g, bl] = self.colour(c, k / 2).map(u16::from);
                        let v = (r & 0xF8) << 8 | (g & 0xFC) << 3 | bl >> 3;
                        b[at + i] = v.to_le_bytes()[k % 2];
                    }
                    at += usize::from(to - from);
                    continue;
                }
                Part::IdColours(order) | Part::TagColours(_, order) => {
                    for i in 0..count {
                        let rgb = self.colour(c, first + i);
                        b[at + i * 4] = match *p {
                            Part::TagColours(tag, _) => tag,
                            _ => self.ids[first + i],
                        };
                        for (k, &o) in order.iter().enumerate() {
                            b[at + i * 4 + 1 + k] = rgb[usize::from(o)];
                        }
                    }
                    at += count * 4;
                    continue;
                }
                Part::FrameXor(len) => frame_xor = Some((at, len)),
                _ => {
                    at = self.part(p, at, b, &mut xors, &mut nx);
                    continue;
                }
            }
            at += 1;
        }
        xor(b, &xors[..nx]);
        frame_xor
    }

    fn fill(&self, t: &[Part], b: &mut [u8]) {
        let mut at = 0;
        let mut xors = [(0u16, 0u16, 0usize); 2];
        let mut nx = 0;
        for p in t {
            at = self.part(p, at, b, &mut xors, &mut nx);
        }
        xor(b, &xors[..nx]);
    }

    /// Writes a part that does not depend on the packet's LEDs; returns the next offset.
    fn part(
        &self,
        p: &Part,
        at: usize,
        b: &mut [u8],
        xors: &mut [(u16, u16, usize); 2],
        nx: &mut usize,
    ) -> usize {
        match *p {
            Part::Byte(v) => b[at] = v,
            Part::Value(i) => b[at] = self.values[usize::from(i)],
            Part::Channel(plus) => b[at] = self.channel + plus,
            Part::Bit => b[at] = 1 << self.channel,
            Part::At(to) => return to.into(),
            Part::Xor(from, to) => {
                xors[*nx] = (from, to, at);
                *nx += 1;
            }
            Part::Each(_)
            | Part::Row(_)
            | Part::First
            | Part::Last
            | Part::Count
            | Part::Packets
            | Part::Left(_)
            | Part::Colours(_)
            | Part::IdColours(_)
            | Part::Id(_)
            | Part::Places { .. }
            | Part::Bytes(..)
            | Part::Bytes565(..)
            | Part::FrameXor(_)
            | Part::TagColours(..) => {}
        }
        at + 1
    }
}

fn xor(b: &mut [u8], xors: &[(u16, u16, usize)]) {
    for &(from, to, at) in xors {
        b[at] = b[usize::from(from)..=usize::from(to)]
            .iter()
            .fold(0, |x, v| x ^ v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST: Protocol = Protocol {
        id: "test",
        feature: true,
        answers: false,
        save: &[],
        save_known: false,
        gap_ms: 0,
        start_gap_ms: 0,
        rest_ms: 0,
        repeat_s: 1,
        then_as: None,
        before_feature: None,
        start_as: None,
        second: None,
        second_for: (false, false),
        check: None,
        ready: None,
        risk: "",
        scale: 100,
        floor: 0,
        channels: 0,
        length: 14,
        per_packet: PerPacket::Value(1),
        start: &[&[Part::Byte(0), Part::Byte(0xAA), Part::Value(0)]],
        before: &[],
        frame: &[&[
            Part::Byte(0),
            Part::Value(0),
            Part::Row(0),
            Part::First,
            Part::Last,
            Part::Colours([1, 0, 2]),
            Part::At(12),
            Part::Xor(1, 11),
        ]],
        then: &[&[
            Part::Byte(0),
            Part::Byte(0x0A),
            Part::At(12),
            Part::Xor(1, 11),
        ]],
        end: &[],
    };

    #[test]
    fn a_frame_fills_only_its_fields() {
        let d = Driven {
            vid: 1,
            pid: 2,
            interface: None,
            usage_page: None,
            usage: None,
            name: "t",
            kind: "other",
            leds: 3,
            grid: None,
            ids: &[],
            at: &[],
            slots: &[],
            protocol: &TEST,
            values: &[0x1F, 2],
            tested: false,
            source: 2,
            channel: 0,
        };
        assert_eq!(
            d.start(),
            vec![vec![0, 0xAA, 0x1F, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]]
        );
        let mut out = Vec::new();
        d.frame(&[[1, 2, 3], [4, 5, 6], [7, 8, 9]], &mut out);
        let x = |b: &[u8]| b[1..=11].iter().fold(0, |x, v| x ^ v);
        let mut a = vec![0, 0x1F, 0, 0, 1, 2, 1, 3, 5, 4, 6, 0, 0, 0];
        a[12] = x(&a);
        let mut b = vec![0, 0x1F, 1, 2, 0, 8, 7, 9, 0, 0, 0, 0, 0, 0];
        b[12] = x(&b);
        let mut c = vec![0, 0x0A, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        c[12] = x(&c);
        assert_eq!(
            out,
            vec![a, b, c],
            "two packets of LEDs, the last short, then the closer"
        );
        let ptr = out[0].as_ptr();
        d.frame(&[], &mut out);
        assert_eq!(out[0].as_ptr(), ptr, "buffers are reused");
        assert_eq!(&out[0][5..8], &[0, 0, 0], "missing colours are black");
    }

    /// Header, arguments from byte 9, XOR of bytes 3 to 88 at byte 89.
    fn razer(tid: u8, size: u8, class: u8, id: u8, args: &[u8]) -> Vec<u8> {
        let mut r = vec![0u8; 91];
        r[2..9].copy_from_slice(&[tid, 0, 0, 0, size, class, id]);
        r[9..9 + args.len()].copy_from_slice(args);
        r[89] = r[3..89].iter().fold(0, |x, v| x ^ v);
        r
    }

    #[test]
    fn razer_frames_match_the_documented_reports() {
        let kb = &driven(0x1532, 0x0241)[0];
        assert_eq!(
            (kb.name, kb.leds, kb.grid),
            ("Razer BlackWidow 2019", 198, Some((9, 22)))
        );
        let colours: Vec<[u8; 3]> = (0..198).map(|i| [i as u8, 1, 2]).collect();
        let mut out = Vec::new();
        kb.frame(&colours, &mut out);
        assert_eq!(
            out.len(),
            10,
            "nine rows, then the switch to the custom frame"
        );
        let mut args = vec![0, 0, 5, 0, 21];
        args.extend((110..132).flat_map(|i| [i as u8, 1, 2]));
        assert_eq!(out[5], razer(0x3F, 71, 0x0F, 0x03, &args));
        assert_eq!(out[9], razer(0x3F, 0x0C, 0x0F, 0x02, &[0, 0, 8]));
        assert!(kb.protocol.feature && kb.start().is_empty());

        let pro = &driven(0x1532, 0x025A)[0];
        assert_eq!(pro.start(), [razer(0x1F, 6, 0x0F, 0x02, &[0, 0, 8, 1, 1])]);
        pro.frame(&colours, &mut out);
        assert_eq!(out.len(), 9, "rows alone");
        let mouse = &driven(0x1532, 0x0067)[0];
        assert_eq!(
            mouse.start(),
            [razer(0x3F, 6, 0x0F, 0x02, &[0, 0, 8, 0, 1])]
        );
        mouse.frame(&[[9, 8, 7]; 3], &mut out);
        assert_eq!(out.len(), 2, "one row, then the custom effect again");
        assert_eq!(out[1], mouse.start()[0]);

        let naga = &driven(0x1532, 0x0053)[0];
        naga.frame(&[[9, 8, 7]; 3], &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(
            out[0],
            razer(0x3F, 0x32, 0x03, 0x0C, &[0, 2, 9, 8, 7, 9, 8, 7, 9, 8, 7])
        );
        assert_eq!(out[1], razer(0x3F, 0x02, 0x03, 0x0A, &[5, 0]));
    }

    #[test]
    fn cooler_master_keyboards_cut_one_colour_buffer() {
        let ck = &driven(0x2516, 0x0145)[0];
        let colours: Vec<[u8; 3]> = (0..ck.leds).map(|i| [i as u8, 100, 200]).collect();
        let mut out = Vec::new();
        ck.frame(&colours, &mut out);
        assert_eq!(
            out.len(),
            11,
            "56 81, the first colours, eight more, the commit"
        );
        assert_eq!(&out[0][..4], &[0, 0x56, 0x81, 0]);
        let byte = |k: usize| match ck.slots.get(k / 3) {
            Some(&l) if l != 255 => [l, 100, 200][k % 3],
            _ => 0,
        };
        let first: Vec<u8> = (0..40).map(byte).collect();
        assert_eq!(&out[1][25..65], &first[..]);
        let third: Vec<u8> = (100..160).map(byte).collect();
        assert_eq!(
            (&out[3][..5], &out[3][5..65]),
            (&[0, 0x56, 0x83, 2, 0][..], &third[..])
        );
        assert_eq!(&out[10][..6], &[0, 0x51, 0x28, 0, 0, 0xFF]);
    }

    #[test]
    fn places_without_a_key_keep_their_fill() {
        let max = &driven(0x3282, 0x0001)[0];
        let mut out = Vec::new();
        max.frame(&vec![[1, 2, 3]; max.leds.into()], &mut out);
        assert_eq!(out.len(), 7);
        assert_eq!(&out[0][..8], &[0, 0x14, 0x2C, 0, 1, 0, 0x4B, 0]);
        // place 8 has no key and is FF-filled; place 116 is past the last place
        assert_eq!(&out[0][8 + 8 * 3..][..3], &[0xFF; 3]);
        assert_eq!(&out[6][8 + (116 - 114) * 3..][..3], &[0; 3]);
        assert_eq!(&out[0][8..11], &[1, 2, 3]);
    }

    #[test]
    fn wooting_packs_each_colour_in_two_bytes() {
        let two = &driven(0x31E3, 0x1230)[0];
        let mut out = Vec::new();
        two.frame(&vec![[0xFF, 0x80, 0x08]; two.leds.into()], &mut out);
        assert_eq!(out.len(), 4);
        assert_eq!(&out[0][..4], &[0, 0xD0, 0xDA, 0x0B]);
        // F800 | 0400 | 0001 = FC01, low byte first
        let k = two.slots.iter().position(|&s| s != 255).unwrap();
        assert_eq!(&out[0][4 + k * 2..][..2], &[0x01, 0xFC]);
        assert_eq!(out[3].len(), 65);
    }

    #[test]
    fn a_hub_channel_numbers_its_reports() {
        let pico = &driven(0x16D0, 0x1123)[0];
        let mut out = Vec::new();
        pico.on_channel(1, 25).frame(&vec![[7, 8, 9]; 25], &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(&out[0][..8], &[0, 1, 0, 2, 2, 7, 8, 9]);
        assert_eq!(&out[1][..8], &[0, 2, 0, 2, 2, 7, 8, 9]);
        assert_eq!(out[1][5 + 5 * 3], 0, "five LEDs in the second report");
        let small = &driven(0x2516, 0x1000)[0];
        small
            .on_channel(0, 30)
            .frame(&vec![[1, 2, 3]; 30], &mut out);
        assert_eq!(out.len(), 5, "the whole buffer every frame");
        assert_eq!(&out[1][..5], &[0, 1, 1, 2, 3], "byte 60 is LED 20's red");
        assert_eq!(out[1][2 + 30], 0, "past the 30th LED");
        assert_eq!(out[4][1], 0x84);
    }

    #[test]
    fn lg_ultragear_checks_its_command_across_three_reports() {
        let lg = &driven(0x043E, 0x9A8A)[0];
        let mut out = Vec::new();
        lg.frame(&vec![[0x10, 0x20, 0]; 48], &mut out);
        assert_eq!(out.len(), 3);
        assert_eq!(
            &out[0][..10],
            &[0, 0x53, 0x43, 0xC1, 2, 0x91, 0, 0x10, 0x20, 1]
        );
        // 22 colour bytes, the check, the end mark
        assert_eq!(&out[2][23..26], &[0x42, 0x45, 0x44]);
    }

    #[test]
    fn arc_a770_sends_each_channel_at_60_per_cent() {
        let arc = &driven(0x2516, 0x01B5)[0];
        let mut out = Vec::new();
        arc.frame(&vec![[255, 100, 1]; arc.leds.into()], &mut out);
        assert_eq!(&out[0][5..9], &[0x2E, 153, 60, 0]);
        assert_eq!(&out[8][..9], &[0, 0xC0, 1, 1, 0, 0x96, 0x99, 0x99, 0x99]);
    }

    #[test]
    fn asus_keyboards_count_down_the_places_left() {
        let scope = &driven(0x0B05, 0x18F8)[0];
        let mut out = Vec::new();
        scope.frame(&vec![[1, 2, 3]; scope.leds.into()], &mut out);
        assert_eq!(out.len(), 10, "144 places, 15 a report");
        assert_eq!(&out[0][..5], &[0, 0xC0, 0x81, 0x90, 0]);
        assert_eq!(&out[0][5..9], &[scope.ids[0], 1, 2, 3]);
        assert_eq!((out[1][3], out[9][3]), (0x81, 9));
        assert_eq!(
            &out[9][5 + 8 * 4..5 + 9 * 4],
            &[0xFF, 0, 0, 0],
            "a place past the keys"
        );
    }

    #[test]
    fn vulcan_keyboards_send_seven_reports_of_twelve_key_columns() {
        let kb = &driven(0x1E7D, 0x3098)[0];
        assert_eq!(kb.start(), [vec![0x15, 0, 1]]);
        let mut colours = vec![[0, 0, 0]; kb.leds.into()];
        colours[0] = [1, 2, 3]; // place 0
        colours[1] = [4, 5, 6]; // place 1
        let mut out = Vec::new();
        kb.frame(&colours, &mut out);
        assert_eq!(out.len(), 7);
        assert!(out.iter().all(|p| p.len() == 65 && p[0] == 0));
        assert_eq!(&out[0][..7], &[0, 0xA1, 1, 1, 0xB4, 1, 4]);
        assert_eq!((out[0][17], out[0][29], out[0][30]), (2, 3, 6));
        let magma = &driven(0x1E7D, 0x3124)[0];
        let mut out = Vec::new();
        magma.frame(&[[1, 2, 3]; 5], &mut out);
        assert_eq!(
            &out[0][..19],
            &[
                0, 0xA1, 1, 0x40, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3
            ]
        );
    }

    #[test]
    fn dualsense_sends_its_light_bar_at_the_end_of_report_02() {
        let pad = &driven(0x054C, 0x0CE6)[0];
        let mut out = Vec::new();
        pad.frame(&[[1, 2, 3]], &mut out);
        let mut want = vec![0; 48];
        want[..3].copy_from_slice(&[2, 0x0F, 0x55]);
        want[39] = 0xFF;
        want[44..].copy_from_slice(&[0x20, 1, 2, 3]);
        assert_eq!(out, [want]);
    }

    #[test]
    fn kraken_x2_sends_the_ring_then_the_logo_in_green_red_blue() {
        let aio = &driven(0x1E71, 0x170E)[0];
        let mut colours = vec![[1, 2, 3]; 10];
        colours[9] = [7, 8, 9];
        let mut out = Vec::new();
        aio.frame(&colours, &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(&out[0][..8], &[2, 0x4C, 2, 0, 4, 1, 2, 3]);
        assert_eq!(&out[1][..8], &[2, 0x4C, 1, 0, 4, 8, 7, 9]);
    }

    #[test]
    fn alienware_frames_match_the_documented_reports() {
        // AW-ELC: clear, begin, one report per light by ID, play
        let elc = driven(0x187C, 0x0550);
        let act = elc
            .iter()
            .find(|d| d.name == "Alienware Aurora ACT1250")
            .unwrap();
        assert_eq!(act.protocol.ready, Some((2, 34)));
        let mut out = Vec::new();
        act.frame(&vec![[1, 2, 3]; 65], &mut out);
        assert_eq!(out.len(), 2 + 65 + 1);
        assert!(out.iter().all(|p| p.len() == 34));
        assert_eq!(&out[0][..7], &[0, 3, 0x21, 0, 4, 0xFF, 0xFF]);
        assert_eq!(&out[1][..7], &[0, 3, 0x21, 0, 1, 0xFF, 0xFF]);
        assert_eq!(&out[62][..9], &[0, 3, 0x27, 1, 2, 3, 0, 1, 63]);
        assert!(out[62][9..].iter().all(|&b| b == 0));
        assert_eq!(&out[67][..7], &[0, 3, 0x21, 0, 3, 0xFF, 0xFF]);

        // laptop keyboards: 15 keys a feature report, each ID (light + 1) before its colour
        let kb = &driven(0x0D62, 0x1A1C)[0];
        kb.frame(&vec![[4, 5, 6]; kb.leds.into()], &mut out);
        assert_eq!(out.len(), 1 + usize::from(kb.leds).div_ceil(15) + 2);
        assert_eq!(&out[0][..2], &[0xCC, 0x94]);
        assert_eq!(&out[1][..12], &[0xCC, 0x8C, 2, 0, 1, 4, 5, 6, 2, 4, 5, 6]);
        assert_eq!(out[1][63], 6, "the 15th key fills the report");
        let n = out.len();
        assert_eq!(
            (&out[n - 2][..3], &out[n - 1][..4]),
            (&[0xCC, 0x8C, 0x13][..], &[0xCC, 0x8B, 1, 0xFF][..])
        );

        let mouse = &driven(0x0461, 0x4EC0)[0];
        mouse.frame(&[[7, 8, 9], [1, 1, 1]], &mut out);
        assert_eq!(
            &out[1][..11],
            &[0, 0x40, 0x10, 0x0C, 0, 1, 0x64, 1, 1, 1, 1]
        );

        // AW410K and AW510K: the key count as a feature report, then four keys a report
        let aw = &driven(0x04F2, 0x1830)[0];
        aw.frame(&vec![[5, 6, 7]; 106], &mut out);
        assert_eq!(out.len(), 1 + 27);
        assert!(aw.feature(0) && !aw.feature(1));
        assert_eq!(&out[0][..5], &[0, 0x0E, 106, 0, 1]);
        assert_eq!(
            &out[1][..21],
            &[
                0, 0x0E, 1, 0, 1, 0xB0, 0x81, 0, 0xA5, 0, 0x0A, 5, 6, 7, 0, 0, 0, 0, 1, 0, 0x98
            ]
        );
        assert!(out.iter().all(|p| p.len() == 65));
        assert_eq!(out[27][4], 27, "reports numbered from 1");
        assert_eq!(
            &out[27][50..59],
            &[0, 0x81, 0, 0xA5, 0, 0x0A, 0, 0, 0],
            "past the last key"
        );
    }

    #[test]
    fn g560_sends_four_zones() {
        let g560 = &driven(0x046D, 0x0A78)[0];
        let mut out = Vec::new();
        g560.frame(&[[1, 2, 3]; 4], &mut out);
        assert_eq!(out.len(), 4);
        assert_eq!(&out[3][..10], &[0x11, 0xFF, 4, 0x3E, 3, 1, 1, 2, 3, 2]);
    }

    #[test]
    fn claymore_keyboards_send_eight_reports_for_either_numpad_side() {
        let one = driven(0x0B05, 0x184D);
        assert_eq!(one.len(), 2, "the numpad on the right, then on the left");
        let mut out = Vec::new();
        one[0].frame(&vec![[1, 2, 3]; one[0].leds.into()], &mut out);
        assert_eq!(out.len(), 8, "120 places, 15 a report");
        assert_eq!(&out[0][..9], &[0, 0xC0, 0x81, 0x0F, 0, 61, 1, 2, 3]);
        assert_eq!(&out[7][61..65], &[0xFF; 4], "a place past the keys");
        let two = &driven(0x0B05, 0x196B)[1];
        let mut out = Vec::new();
        two.frame(&vec![[1, 2, 3]; two.leds.into()], &mut out);
        assert_eq!((out.len(), out[0][3], out[7][3]), (8, 0x90, 0x27));
    }

    #[test]
    fn asus_mice_get_led_packets_or_one_packet_per_zone() {
        let mut out = Vec::new();
        let chakram = &driven(0x0B05, 0x1A18)[0];
        chakram.frame(&[[1, 2, 3]; 9], &mut out);
        assert_eq!(out.len(), 2);
        let mut p = vec![0u8; 65];
        p[..6].copy_from_slice(&[0x00, 0x51, 0x29, 4, 0, 5]);
        p[6..18].copy_from_slice(&[1, 2, 3].repeat(4));
        assert_eq!(out[1], p, "LEDs 5 to 8");
        assert!(!chakram.protocol.feature);

        let core = &driven(0x0B05, 0x18DD)[0];
        core.frame(&[[9, 8, 7], [6, 5, 4]], &mut out);
        let mut p = vec![0u8; 65];
        p[..10].copy_from_slice(&[0x00, 0x51, 0x28, 1, 0, 0, 4, 6, 5, 4]);
        assert_eq!(
            (out.len(), &out[1]),
            (2, &p),
            "the scroll wheel, static at full brightness"
        );
    }

    #[test]
    fn steelseries_packets_match_the_documented_commands() {
        let abc = [0xAB, 0xCD, 0xEF];
        let mut out = Vec::new();
        let frame = |vid, pid, leds: usize, out: &mut Vec<Vec<u8>>| {
            let d = &driven(vid, pid)[0];
            d.frame(&vec![abc; leds], out);
            d
        };
        let rival100 = frame(0x1038, 0x1702, 1, &mut out);
        assert_eq!(rival100.start(), vec![vec![0, 0x07, 0x00, 0x01, 0, 0]]);
        assert_eq!(out, vec![vec![0, 0x05, 0x00, 0xAB, 0xCD, 0xEF]]);

        frame(0x1038, 0x1710, 2, &mut out);
        assert_eq!(
            out[1],
            vec![0, 0x08, 0x02, 0xAB, 0xCD, 0xEF],
            "Rival 300 wheel"
        );

        let rival3 = frame(0x1038, 0x1824, 4, &mut out);
        let mut all = vec![0u8; 69];
        all[..4].copy_from_slice(&[0, 0x0A, 0x00, 0x0F]);
        all[4..16].copy_from_slice(&abc.repeat(4));
        assert_eq!(out, vec![all], "Rival 3, every zone in one report");
        assert!(rival3.start().is_empty(), "no save (09) at start");
        assert_eq!(rival3.save()[0][..2], [0, 0x09], "save (09) kept apart");

        frame(0x1038, 0x1836, 3, &mut out);
        let mut z3 = vec![0u8; 12];
        z3[..3].copy_from_slice(&[0, 0x21, 0x04]);
        z3[9..].copy_from_slice(&abc);
        assert_eq!(out[2], z3, "Aerox 3 zone 3");

        let qck = frame(0x1038, 0x1507, 12, &mut out);
        let p = &out[0];
        assert_eq!(&p[..5], &[0, 0x0E, 0, 0x0C, 0]);
        assert_eq!(
            &p[5 + 12..5 + 24],
            &[0xAB, 0xCD, 0xEF, 0, 0, 0, 0, 0, 0, 1, 0, 1]
        );
        assert_eq!(
            (p.len(), out[1].len(), &out[1][..2]),
            (525, 65, &[0, 0x0D][..])
        );
        assert!(
            qck.feature(0) && !qck.feature(1),
            "colours by feature, 0D by output"
        );

        for pid in [0x1838, 0x183A] {
            let aerox = frame(0x1038, pid, 3, &mut out);
            let mut z2 = vec![0u8; 65];
            z2[..7].copy_from_slice(&[0, 0x61, 0x01, 0x01, 0xAB, 0xCD, 0xEF]);
            assert_eq!(out[1], z2, "Aerox 3 Wireless, either link, zone 2");
            assert_eq!((aerox.protocol.gap_ms, aerox.protocol.rest_ms), (1, 10));
        }

        frame(0x1038, 0x183C, 10, &mut out);
        let mut all = vec![0u8; 65];
        all[..4].copy_from_slice(&[0, 0x21, 0xFF, 0x03]);
        all[4..34].copy_from_slice(&abc.repeat(10));
        assert_eq!(out, vec![all], "Rival 5, every zone in one report");

        let sensei = frame(0x1038, 0x1722, 2, &mut out);
        assert!(sensei.protocol.feature);
        let mut wheel = vec![0u8; 263];
        wheel[..6].copy_from_slice(&[0, 0x5B, 0x00, 0x01, 0x10, 0x27]);
        (wheel[20], wheel[28]) = (1, 1);
        wheel[29..35].copy_from_slice(&[0xAB, 0xCD, 0xEF, 0xAB, 0xCD, 0xEF]);
        assert_eq!(out[1], wheel, "Sensei 310 wheel, one colour");

        frame(0x1038, 0x182E, 1, &mut out);
        let mut prime = vec![0u8; 643];
        prime[..6].copy_from_slice(&[0, 0x62, 0x01, 0xAB, 0xCD, 0xEF]);
        prime[18..21].copy_from_slice(&abc);
        assert_eq!(out[0], prime);

        frame(0x1038, 0x1724, 8, &mut out);
        let mut led = vec![0u8; 579];
        led[..11].copy_from_slice(&[0, 0x05, 0, 1, 0x55, 0, 0x91, 0, 1, 0x10, 0x27]);
        (
            led[25], led[30], led[34], led[39], led[41], led[44], led[45], led[49],
        ) = (1, 4, 0xFF, 0xFF, 0x54, 0xFF, 0x54, 0x56);
        led[31..34].copy_from_slice(&abc);
        led[46..49].copy_from_slice(&abc);
        assert_eq!(out[1], led, "Rival 600 LED 1");
    }

    #[test]
    fn apex_keys_go_by_id_with_their_colours() {
        let mut out = Vec::new();
        let apex7 = &driven(0x1038, 0x1612)[0];
        let colours: Vec<[u8; 3]> = (0..106u8).map(|i| [i, 1, 2]).collect();
        apex7.frame(&colours, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].len(), 643);
        assert_eq!(
            &out[0][..11],
            &[0, 0x3A, 106, 100, 0, 1, 2, 50, 1, 1, 2],
            "ISO keys first"
        );
        assert_eq!(
            &out[0][3 + 105 * 4..3 + 106 * 4],
            &[99, 105, 1, 2],
            "Num . last"
        );
        assert_eq!(out[0][3 + 106 * 4], 0);
        assert_eq!(
            (apex7.at.len(), apex7.at[2]),
            (106, [0, 0]),
            "Esc at the top left"
        );
        let pro2023 = &driven(0x1038, 0x1628)[0];
        assert_eq!(&pro2023.start()[0][..3], &[0, 0x4B, 0]);
        pro2023.frame(&[[9, 9, 9]], &mut out);
        assert_eq!(&out[0][..3], &[0, 0x40, 86]);
    }

    #[test]
    fn razer_headsets_start_with_their_own_report() {
        let kraken = &driven(0x1532, 0x0510)[0];
        assert_eq!(kraken.start(), vec![vec![0x40, 1, 0, 0, 8, 0, 0, 0, 0]]);
        assert!(!kraken.start_feature());
        let mut out = Vec::new();
        kraken.frame(&[[1, 2, 3]], &mut out);
        assert_eq!(out[0].len(), 37);
        assert_eq!(&out[0][..9], &[4, 0x40, 3, 0x11, 0x89, 1, 2, 3, 0]);

        let nari = &driven(0x1532, 0x051A)[0];
        nari.frame(&[[1, 2, 3]], &mut out);
        assert_eq!(
            &out[0][..13],
            &[0xFF, 0x0A, 0, 0xFF, 4, 0x12, 0xF1, 5, 0x72, 1, 2, 3, 0]
        );
        assert!(nari.start_feature() && nari.protocol.rest_ms == 60);
    }

    #[test]
    fn hyperx_mice_get_their_direct_colour_report() {
        let mut out = Vec::new();
        driven(0x0951, 0x16E4)[0].frame(&[[1, 2, 3], [4, 5, 6]], &mut out);
        assert_eq!(&out[0][..10], &[7, 0x0A, 1, 2, 3, 4, 5, 6, 0xA0, 0]);
        assert_eq!(out[0].len(), 264);
        driven(0x03F0, 0x0D8F)[0].frame(&[[1, 2, 3]], &mut out);
        assert_eq!(&out[0][..10], &[7, 0x0A, 1, 2, 3, 0, 0, 0, 0xFF, 0], "Core");
        driven(0x0951, 0x16D7)[0].frame(&[[1, 2, 3], [4, 5, 6]], &mut out);
        assert_eq!(
            &out[0][..13],
            &[0, 0xD8, 0, 0, 6, 1, 2, 3, 4, 5, 6, 0x64, 0],
            "FPS Pro"
        );

        let surge = &driven(0x0951, 0x16D3)[0];
        let colours: Vec<[u8; 3]> = (0..surge.leds).map(|i| [i as u8, 100, 200]).collect();
        surge.frame(&colours, &mut out);
        let p = &out[0];
        assert_eq!((out.len(), p.len()), (1, 264));
        assert_eq!(&p[..8], &[7, 0x14, 0, 0x0A, 0, 0, 0, 0]);
        assert_eq!((p[8], p[40], p[72]), (0, 0, 0), "place 0 has no LED");
        assert_eq!((p[9], p[41], p[73]), (3, 100, 200), "place 1: LED 3");
        assert_eq!(p[8 + 4], 0, "place 4: LED 0");
        assert_eq!(
            &p[104..111],
            &[0, 0, 0, 0, 23, 100, 200],
            "the logo, LED 23"
        );

        let dart = &driven(0x0951, 0x16E2)[0];
        dart.frame(&[[1, 2, 3], [4, 5, 6]], &mut out);
        assert_eq!(
            &out[1][..13],
            &[0, 0xD2, 0x10, 0, 8, 4, 5, 6, 4, 5, 6, 0x64, 0]
        );
    }

    #[test]
    fn hyperx_planar_keyboards_send_each_channel_then_the_bar() {
        let elite = &driven(0x0951, 0x16BE)[0];
        let colours: Vec<[u8; 3]> = (0..elite.leds).map(|i| [i as u8, 1, 2]).collect();
        let mut out = Vec::new();
        elite.frame(&colours, &mut out);
        assert_eq!((out.len(), elite.protocol.gap_ms), (4, 10));
        for (k, p) in out[..3].iter().enumerate() {
            assert_eq!(&p[..4], &[7, 0x16, k as u8 + 1, 0xA0]);
            for (place, &led) in elite.slots.iter().enumerate() {
                let want = match (led, k) {
                    (255, _) => 0,
                    (l, 0) => l,
                    (_, k) => k as u8,
                };
                assert_eq!(p[4 + place], want, "channel {k} place {place}");
            }
        }
        let bar = &out[3];
        assert_eq!(&bar[..4], &[7, 0x16, 4, 0x0A]);
        assert_eq!((bar[0x92], bar[0x82], bar[0x72]), (0, 1, 2));
        assert_eq!((bar[0x13], bar[0x23], bar[0x33]), (1, 1, 2), "bar LED 1");
    }

    #[test]
    fn hyperx_alloy_frames_open_then_fill_each_keys_slot() {
        let kb = &driven(0x0951, 0x1734)[0];
        let colours: Vec<[u8; 3]> = (0..kb.leds).map(|i| [i as u8, 1, 2]).collect();
        let mut out = Vec::new();
        kb.frame(&colours, &mut out);
        assert_eq!(out.len(), 6, "the opening report, then 80 slots in five");
        let mut open = vec![0u8; 65];
        (open[1], open[2], open[9]) = (0x04, 0xF2, 5);
        assert_eq!(out[0], open);
        for (place, &led) in kb.slots.iter().enumerate() {
            let (p, at) = (1 + place / 16, 1 + place % 16 * 4);
            let want = match led {
                255 => [0x81, 0, 0, 0],
                l => [0x81, l, 1, 2],
            };
            assert_eq!(out[p][at..at + 4], want, "slot {place}");
        }
        assert_eq!(out[1][0], 0);
    }

    #[test]
    fn qmk_rgb_matrix_keyboards_send_nine_leds_a_report_from_their_own_count() {
        let kb = &driven(0x0015, 0x414B)[0];
        assert_eq!((kb.leds, kb.source, kb.tested), (28, 4, false));
        let colours: Vec<[u8; 3]> = (0..28).map(|i| [i, 1, 2]).collect();
        let mut out = Vec::new();
        kb.frame(&colours, &mut out);
        assert_eq!(out.len(), 4);
        assert_eq!(out[1][..8], [0x00, 0x24, 9, 9, 9, 1, 2, 10]);
        assert_eq!(out[3][..7], [0x00, 0x24, 27, 1, 27, 1, 2]);
        assert!(out[3][7..].iter().all(|&b| b == 0) && out[3].len() == 33);
    }

    #[test]
    fn every_driven_device_is_sorted_and_fits_its_packets() {
        assert!(
            all()
                .windows(2)
                .all(|w| (w[0].vid, w[0].pid) <= (w[1].vid, w[1].pid))
        );
        let mut out = Vec::new();
        for d in all() {
            d.frame(&vec![[255; 3]; d.leds.into()], &mut out);
            for (i, b) in out.iter().enumerate() {
                let length = match d.protocol.then_as {
                    Some((_, l)) if i >= out.len() - d.protocol.then.len() => l,
                    _ => d.protocol.length,
                };
                assert_eq!(b.len(), usize::from(length), "{}", d.name);
            }
            d.start();
        }
    }

    #[test]
    fn coolers_and_fan_hubs_send_lighting_only_and_start_experimental() {
        // pump, fan and status commands: Kraken 72 xx and 74 01, Thermaltake 32 51 and 33 51
        let cooling = |p: &[u8]| {
            p[0] == 0x72
                || p[..2] == [0x74, 1]
                || (p[0] == 0 && matches!(p[1], 0x32 | 0x33) && p[2] == 0x51)
        };
        let colours: Vec<[u8; 3]> = (0..70).map(|i| [i, 0x40, 0x80]).collect();
        let mut out = Vec::new();

        let hanbo = &driven(0x1532, 0x0F35)[0];
        assert_eq!((hanbo.source, hanbo.tested), (4, false));
        assert!(!hanbo.protocol.risk.is_empty());
        assert_eq!(hanbo.start()[1][..5], [0, 0x80, 1, 0, 1]);
        hanbo.frame(&colours, &mut out);
        assert_eq!(out.len(), 4);
        assert_eq!(out[0][..12], [0, 0x32, 1, 7, 0, 0, 0, 0, 0, 0x40, 0, 0x80]);
        assert_eq!(out[3][..12], [0, 0x40, 1, 7, 0, 0, 0, 0, 3, 0x40, 52, 0x80]);
        assert_eq!(out[3][9 + 18 * 3], 0, "18 LEDs a fan");

        let z3 = driven(0x1E71, 0x3008)[0].on_channel(0, 25);
        assert_eq!(z3.source, 4);
        z3.frame(&colours[..25], &mut out);
        assert_eq!(out.len(), 3);
        assert_eq!(
            out[1][..10],
            [0x22, 0x11, 1, 0, 0x40, 20, 0x80, 0x40, 21, 0x80]
        );
        assert_eq!(out[1][4 + 5 * 3], 0, "past the 25th LED");
        assert_eq!(out[2][..8], [0x22, 0xA0, 1, 0, 1, 0, 0, 0x28]);
        assert!(out.iter().all(|p| p.len() == 64 && !cooling(p)));

        let riing = driven(0x264A, 0x1FB0)[0].on_channel(2, 12);
        assert_eq!(riing.start()[0][..3], [0, 0xFE, 0x33]);
        riing.frame(&colours[..12], &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0][..8], [0, 0x32, 0x52, 3, 0x18, 0x40, 0, 0x80]);
        assert_eq!((out[0].len(), out[0][5 + 12 * 3]), (65, 0));

        let quad = driven(0x264A, 0x232B)[0].on_channel(4, 60);
        quad.frame(&colours[..60], &mut out);
        assert_eq!(out[0][..8], [0, 0x32, 0x52, 5, 0x24, 0x40, 0, 0x80]);
        assert_eq!((out[0].len(), out[0][5 + 59 * 3 + 1]), (193, 59));
        for d in [riing, quad] {
            assert_eq!(d.source, 4);
            assert!(!cooling(&out[0]) && d.start().iter().all(|p| !cooling(p)));
        }
    }

    #[test]
    fn haste_and_orbweaver_send_their_direct_frames() {
        let mut out = Vec::new();
        for pid in [(0x0951, 0x1727), (0x03F0, 0x0F8F)] {
            let haste = &driven(pid.0, pid.1)[0];
            haste.frame(&[[1, 2, 3]], &mut out);
            assert_eq!(out.len(), 2);
            assert_eq!(out[0][..9], [0, 4, 0xF2, 0, 0, 0, 0, 0, 2]);
            assert_eq!(out[1][..9], [0, 0x81, 1, 2, 3, 0, 0, 0, 2]);
            assert!(haste.feature(1) && out[1].len() == 65);
        }

        let orb = &driven(0x1532, 0x0207)[0];
        let colours: Vec<[u8; 3]> = (0..20).map(|i| [i, 0, 0]).collect();
        orb.frame(&colours, &mut out);
        assert_eq!(out.len(), 5);
        assert_eq!(out[0][6..16], [0x13, 3, 0x0B, 0xFF, 1, 1, 5, 0, 0, 0]);
        // the thumb key, a place without a key, then keys 16 to 19
        assert_eq!(out[3][6..13], [0x16, 3, 0x0B, 0xFF, 4, 1, 6]);
        assert_eq!(
            out[3][13..31],
            [15, 0, 0, 0, 0, 0, 16, 0, 0, 17, 0, 0, 18, 0, 0, 19, 0, 0]
        );
        assert_eq!(out[4][6..11], [2, 3, 0x0A, 5, 0]);
        let xor = out[3][3..89].iter().fold(0, |x, b| x ^ b);
        assert_eq!(out[3][89], xor);
    }
}
