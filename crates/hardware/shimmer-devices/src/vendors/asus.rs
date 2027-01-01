//! ASUS devices: ROG mice (Aura mouse protocol) and Aura USB lighting controllers.

pub mod mouse {
    //! ROG mice, directly or through the ROG Omni receiver. Commands:
    //! docs/hardware/asus-rog-mouse.md.

    use shimmer_transport::Hid;
    use std::io;

    pub const VID: u16 = 0x0B05;
    pub const OMNI_PID: u16 = 0x1ACE;
    /// Omni receiver channels (usage 1): the receiver itself and the paired mouse.
    pub const OMNI_RECEIVER_PAGE: u16 = 0xFF02;
    pub const OMNI_MOUSE_PAGE: u16 = 0xFF01;
    /// Report ID of mouse commands, through the Omni receiver and on the mouse's own interface.
    pub const OMNI_REPORT_ID: u8 = 0x03;
    pub const DIRECT_REPORT_ID: u8 = 0x00;
    /// The mouse on its cable (`1A70`) or its own 2.4 GHz dongle (`1A72`).
    pub const DIRECT_PIDS: [u16; 2] = [0x1A70, 0x1A72];
    pub const DIRECT_INTERFACE: i32 = 0;
    pub const DIRECT_PAGE: u16 = 0xFF01;

    /// Whether this ASUS product ID is driven.
    pub fn driven(pid: u16) -> bool {
        pid == OMNI_PID || DIRECT_PIDS.contains(&pid)
    }
    const LEN: usize = 64;
    const MAX_READS: usize = 10;

    /// Product IDs paired to an Omni receiver: output report `01 A0 00 00`; the reply holds one
    /// little-endian ID per 4 bytes from byte 5, up to a zero.
    pub fn paired<H: Hid>(receiver: &mut H) -> io::Result<Vec<u16>> {
        let mut req = [0u8; LEN];
        req[..2].copy_from_slice(&[0x01, 0xA0]);
        receiver.write(&req)?;
        let mut r = [0u8; LEN];
        if receiver.read(&mut r, 2000)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "no reply from the Omni receiver",
            ));
        }
        Ok(r[5..]
            .chunks_exact(4)
            .map(|s| u16::from_le_bytes([s[0], s[1]]))
            .take_while(|&p| p != 0)
            .collect())
    }

    /// The paired keyboard's channel on an Omni receiver (usage 1, report ID 0x02).
    pub const OMNI_KEYBOARD_PAGE: u16 = 0xFF00;

    /// The first known keyboard among paired product IDs: its ID and name.
    pub fn omni_keyboard(paired: &[u16]) -> Option<(u16, &'static str)> {
        paired.iter().find_map(|&p| {
            let name = match p {
                0x1A85 => "ASUS ROG Azoth",
                0x1B42 => "ASUS ROG Azoth Extreme",
                0x1CF1 => "ASUS ROG Azoth Extreme SE",
                0x1AB0 => "ASUS ROG Strix Scope II 96 Wireless",
                0x1B7A => "ASUS ROG Strix Scope II 96 RX Wireless",
                0x1B06 => "ASUS ROG Falchion RX Low Profile",
                _ => return None,
            };
            Some((p, name))
        })
    }

    /// The name of the first known mouse among paired product IDs.
    pub fn omni_mouse(paired: &[u16]) -> Option<&'static str> {
        paired.iter().find_map(|p| match p {
            0x1A72 => Some("ASUS ROG Gladius III Wireless AimPoint"),
            0x1A68 | 0x1A6A => Some("ASUS ROG Keris Wireless AimPoint"),
            0x1A94 => Some("ASUS ROG Harpe Ace Aim Lab Edition"),
            0x1B68 | 0x1B69 => Some("ASUS ROG Harpe Ace Extreme"),
            0x1B65 => Some("ASUS ROG Harpe Ace Mini"),
            0x1B1A | 0x1B18 => Some("ASUS ROG Keris II Ace"),
            0x1C0E => Some("ASUS ROG Keris II Origin"),
            0x1D4E => Some("ASUS ROG Keris II Origin KJP"),
            0x1AD7 => Some("ASUS ROG Strix Impact III Wireless"),
            _ => None,
        })
    }

    /// A paired keyboard's colour: static mode (`51 2C 00 00`), normal speed (1E), full
    /// brightness (64), colour mode 0, 00, 02, the colour. Channels are at least 1, since black
    /// selects random colours. Volatile: the save command (`50 55`) is never sent.
    pub fn omni_keyboard_colour(c: [u8; 3]) -> [u8; LEN] {
        let mut r = [0u8; LEN];
        r[..10].copy_from_slice(&[0x02, 0x51, 0x2C, 0x00, 0x00, 0x1E, 0x64, 0x00, 0x00, 0x02]);
        r[10..13].copy_from_slice(&c.map(|v| v.max(1)));
        r
    }

    /// Direct colours on, sent once before the first colour without the receiver: every zone
    /// (`03`) to mode `02` at full brightness.
    pub const DIRECT_START: [u8; 7] = [0x51, 0x28, 0x03, 0x00, 0x02, 0x64, 0x02];

    /// Whether a mouse command may be sent: lighting reads and sets, one direct colour (`51 29 FF
    /// 00 00`), battery and profile reads. Everything else (DPI, polling, power, profile switch,
    /// save `50 03`) is refused.
    pub fn allowed(r: &[u8], report_id: u8) -> bool {
        r.len() == LEN
            && r[0] == report_id
            && match (r[1], r[2]) {
                (0x12, 0x00 | 0x03 | 0x07) | (0x51, 0x28) => true,
                (0x51, 0x29) => r[3..6] == [0xFF, 0, 0] && r[9..].iter().all(|&b| b == 0),
                _ => false,
            }
    }

    /// A zone's lighting: mode, brightness, R, G, B, direction, random, speed.
    pub type Lighting = [u8; 8];

    pub struct AuraMouse<H: Hid> {
        dev: H,
        report_id: u8,
    }

    impl<H: Hid> AuraMouse<H> {
        pub fn new(dev: H, report_id: u8) -> Self {
            Self { dev, report_id }
        }

        pub fn into_inner(self) -> H {
            self.dev
        }

        /// The report for a command; an error when it may not be sent.
        fn report(&self, head: &[u8]) -> io::Result<[u8; LEN]> {
            let mut r = [0u8; LEN];
            r[0] = self.report_id;
            r[1..=head.len()].copy_from_slice(head);
            if !allowed(&r, self.report_id) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("blocked command {:02X} {:02X}", r[1], r[2]),
                ));
            }
            Ok(r)
        }

        /// Sends a command without waiting for its reply and drops replies already received.
        fn send(&mut self, head: &[u8]) -> io::Result<()> {
            let r = self.report(head)?;
            self.dev.write(&r)?;
            let mut reply = [0u8; LEN];
            while matches!(self.dev.read(&mut reply, 0), Ok(n) if n > 0) {}
            Ok(())
        }

        /// Sends a command and returns its reply (same first three bytes), skipping other reports.
        fn request(&mut self, head: &[u8]) -> io::Result<[u8; LEN]> {
            let r = self.report(head)?;
            self.dev.write(&r)?;
            let mut reply = [0u8; LEN];
            for _ in 0..MAX_READS {
                if self.dev.read(&mut reply, 2000)? == 0 {
                    break;
                }
                if reply[..3] == r[..3] {
                    return Ok(reply);
                }
            }
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("no reply to {:02X} {:02X}", r[1], r[2]),
            ))
        }

        /// Current lighting of the zone at `index` in the model's zone list.
        pub fn lighting(&mut self, index: u8) -> io::Result<Lighting> {
            let r = self.request(&[0x12, 0x03, index])?;
            // the reply has one extra byte before direction
            Ok([r[5], r[6], r[7], r[8], r[9], r[11], r[12], r[13]])
        }

        /// Switches every zone to direct colours. Volatile.
        pub fn start_direct(&mut self) -> io::Result<()> {
            self.send(&DIRECT_START)
        }

        /// Shows `rgb` on every LED, after `start_direct`. Volatile.
        pub fn direct(&mut self, rgb: [u8; 3]) -> io::Result<()> {
            self.send(&[0x51, 0x29, 0xFF, 0, 0, rgb[0], rgb[1], rgb[2]])
        }

        /// The battery level; a sleeping mouse does not answer.
        pub fn battery(&mut self) -> io::Result<u8> {
            self.request(&[0x12, 0x07]).map(|r| r[5])
        }

        /// Sets a zone's lighting (zone 3: all). Volatile.
        pub fn set_lighting(&mut self, zone: u8, l: Lighting) -> io::Result<()> {
            let mut head = [0x51, 0x28, zone, 0x00, 0, 0, 0, 0, 0, 0, 0, 0];
            head[4..].copy_from_slice(&l);
            self.request(&head).map(drop)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use shimmer_transport::Record;

        fn reply(bytes: &[u8]) -> Vec<u8> {
            let mut r = vec![0u8; LEN];
            r[..bytes.len()].copy_from_slice(bytes);
            r
        }

        #[test]
        fn reads_the_pair_list() {
            let mut dev = Record::default();
            dev.replies.push_back(reply(&[
                0x01, 0xA0, 0x00, 0x01, 0x00, 0x72, 0x1A, 0x02, 0x04, 0x00, 0x00,
            ]));
            assert_eq!(paired(&mut dev).unwrap(), vec![0x1A72]);
            assert_eq!(&dev.sent[0][..4], &[0x01, 0xA0, 0, 0]);
        }

        #[test]
        fn a_paired_keyboard_takes_its_colour_on_report_2() {
            assert_eq!(
                omni_keyboard(&[0x1A72, 0x1B42]),
                Some((0x1B42, "ASUS ROG Azoth Extreme"))
            );
            assert_eq!(omni_keyboard(&[0x1A72]), None);
            assert_eq!(
                omni_mouse(&[0x1B42, 0x1C0E]),
                Some("ASUS ROG Keris II Origin")
            );
            let r = omni_keyboard_colour([0, 128, 255]);
            assert_eq!(
                r[..13],
                [2, 0x51, 0x2C, 0, 0, 0x1E, 0x64, 0, 0, 2, 1, 128, 255]
            );
            assert!(r[13..].iter().all(|&b| b == 0));
        }

        #[test]
        fn reads_and_restores_lighting() {
            let mut dev = Record::default();
            dev.replies.push_back(reply(&[0x03, 0x99, 0x01])); // unrelated report
            dev.replies.push_back(reply(&[
                0x03, 0x12, 0x03, 0, 0, 0x02, 80, 1, 2, 3, 0xEE, 1, 0, 2,
            ]));
            dev.replies.push_back(reply(&[0x03, 0x51, 0x28]));
            let mut m = AuraMouse::new(dev, OMNI_REPORT_ID);
            let l = m.lighting(0).unwrap();
            assert_eq!(l, [0x02, 80, 1, 2, 3, 1, 0, 2]);
            m.set_lighting(0, l).unwrap();
            let sent = m.into_inner().sent;
            assert_eq!(&sent[0][..4], &[0x03, 0x12, 0x03, 0]);
            assert_eq!(
                &sent[1][..13],
                &[0x03, 0x51, 0x28, 0, 0, 0x02, 80, 1, 2, 3, 1, 0, 2]
            );
        }

        #[test]
        fn blocks_everything_but_lighting() {
            let mut m = AuraMouse::new(Record::default(), OMNI_REPORT_ID);
            for head in [[0x50, 0x03], [0x51, 0x31], [0x51, 0x37], [0x50, 0x02]] {
                assert_eq!(
                    m.request(&head).unwrap_err().kind(),
                    io::ErrorKind::PermissionDenied
                );
            }
            assert!(m.into_inner().sent.is_empty());
        }

        #[test]
        fn on_its_cable_the_same_commands_carry_report_id_zero() {
            let mut dev = Record::default();
            dev.replies.push_back(reply(&[0x00, 0x51, 0x28]));
            let mut m = AuraMouse::new(dev, DIRECT_REPORT_ID);
            m.set_lighting(3, [0x00, 50, 9, 8, 7, 0, 0, 0]).unwrap();
            assert_eq!(
                &m.into_inner().sent[0][..13],
                &[0x00, 0x51, 0x28, 3, 0, 0x00, 50, 9, 8, 7, 0, 0, 0]
            );
            assert!(
                driven(0x1A70) && driven(0x1A72) && driven(OMNI_PID) && !driven(0x1A74),
                "Bluetooth is not used"
            );
        }

        #[test]
        fn direct_colours_go_out_without_waiting() {
            let mut m = AuraMouse::new(Record::default(), DIRECT_REPORT_ID);
            m.start_direct().unwrap();
            m.direct([9, 8, 7]).unwrap();
            let sent = m.into_inner().sent;
            assert_eq!(&sent[0][..9], &[0, 0x51, 0x28, 3, 0, 2, 0x64, 2, 0]);
            assert_eq!(&sent[1][..10], &[0, 0x51, 0x29, 0xFF, 0, 0, 9, 8, 7, 0]);
            let mut r = [0u8; LEN];
            r[1..6].copy_from_slice(&[0x51, 0x29, 0xFF, 0, 0]);
            r[9] = 1;
            assert!(!allowed(&r, 0), "one colour only");
        }
    }
}

pub mod board {
    //! Aura USB lighting controllers: motherboards, ARGB header controllers, the ROG Aura Terminal
    //! and the ROG Strix LC III cooler. Commands and their storage:
    //! docs/hardware/asus-aura-usb.md.

    use shimmer_transport::Hid;
    use std::io;

    pub const VID: u16 = 0x0B05;
    /// Bytes in every report, report ID 0xEC included.
    pub const LEN: usize = 65;
    const ID: u8 = 0xEC;
    const PER_PACKET: usize = 20;
    /// Usage page and usage of the command collection of product 0x19AF.
    const PAGE_19AF: (u16, u16) = (0xFF72, 0x00A1);

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Kind {
        /// The board's own LEDs, 12 V RGB headers and ARGB headers (effect command 0x35), described
        /// by its configuration table.
        Board,
        /// Two ARGB headers (effect command 0x3B).
        Argb,
        /// Four ARGB headers of up to 90 LEDs and a logo LED (effect command 0x3B).
        Terminal,
    }

    /// Product ID, name and kind.
    pub const PRODUCTS: [(u16, &str, Kind); 11] = [
        (0x1867, "ASUS Aura ARGB controller", Kind::Argb),
        (0x1872, "ASUS Aura ARGB controller", Kind::Argb),
        (0x1889, "ASUS ROG Aura Terminal", Kind::Terminal),
        (0x18A3, "ASUS Aura ARGB controller", Kind::Argb),
        (0x18A5, "ASUS Aura ARGB controller", Kind::Argb),
        (0x18F3, "ASUS Aura motherboard", Kind::Board),
        (0x1939, "ASUS Aura motherboard", Kind::Board),
        (0x19AF, "ASUS Aura motherboard", Kind::Board),
        (0x1AA6, "ASUS Aura motherboard", Kind::Board),
        (0x1B29, "ASUS ROG Strix LC III", Kind::Board),
        (0x1BED, "ASUS Aura motherboard", Kind::Board),
    ];

    /// Board products that take the `start` packet.
    const STARTED: [u16; 3] = [0x1AA6, 0x1B29, 0x1BED];

    /// Boards whose layout replaces their configuration table, by firmware or motherboard name:
    /// (name, [board LEDs, ARGB headers, RGB headers]).
    pub const BY_NAME: [(&str, [u8; 3]); 6] = [
        ("AULA3-AR32-0207", [3, 3, 1]),
        ("AULA3-AR32-0213", [2, 3, 1]),
        ("AULA3-AR32-0218", [5, 3, 1]),
        ("ROG MAXIMUS Z690 EXTREME GLACIAL", [7, 4, 1]),
        ("TUF GAMING X570-PRO (WI-FI)", [3, 1, 2]),
        ("PRIME Z790-A Wifi", [3, 3, 1]),
    ];

    /// LEDs of the Polymo panel (an 8 by 12 grid).
    pub const POLYMO_LEDS: u8 = 19;

    /// The name and kind of a driven product's command collection.
    pub fn product(
        vid: u16,
        pid: u16,
        usage_page: u16,
        usage: u16,
    ) -> Option<(&'static str, Kind)> {
        let &(_, name, kind) = PRODUCTS.iter().find(|p| vid == VID && p.0 == pid)?;
        (pid != 0x19AF || (usage_page, usage) == PAGE_19AF).then_some((name, kind))
    }

    /// Usage page and usage to open for a product, where it has several collections.
    pub fn collection(pid: u16) -> (Option<u16>, Option<u16>) {
        match pid {
            0x19AF => (Some(PAGE_19AF.0), Some(PAGE_19AF.1)),
            _ => (None, None),
        }
    }

    /// A lighting channel: its number in the direct command and its fixed LEDs (0: an ARGB header
    /// with a user-set count).
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Channel {
        pub direct: u8,
        pub fixed: u8,
    }

    #[derive(Clone, Debug, PartialEq)]
    pub struct Layout {
        pub kind: Kind,
        /// Whether the `start` packet goes first.
        pub start: bool,
        /// Effect channels 0 to `modes - 1` go to direct mode before the first frame.
        pub modes: u8,
        /// Most LEDs of an ARGB header.
        pub max: usize,
        /// In sending order.
        pub channels: Vec<Channel>,
    }

    fn request(cmd: u8) -> [u8; LEN] {
        let mut p = [0; LEN];
        p[..2].copy_from_slice(&[ID, cmd]);
        p
    }

    /// Sends request `cmd` and returns the reply whose byte 1 is `reply`.
    fn ask<H: Hid>(dev: &mut H, cmd: u8, reply: u8) -> io::Result<[u8; LEN]> {
        dev.write(&request(cmd))?;
        let mut r = [0; LEN];
        for _ in 0..4 {
            if dev.read(&mut r, 1000)? > 1 && r[1] == reply {
                return Ok(r);
            }
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "no reply from the ASUS Aura controller",
        ))
    }

    /// Reads a controller's layout. A board: firmware name (request 0x82) and configuration table
    /// (request 0xB0), with `name` the motherboard name; an ARGB controller: the configuration
    /// request, reply unused; the Terminal: nothing.
    pub fn read_layout<H: Hid>(
        dev: &mut H,
        pid: u16,
        kind: Kind,
        name: &str,
    ) -> io::Result<Layout> {
        let headers = |n: u8, from: u8| {
            (0..n).map(move |i| Channel {
                direct: from + i,
                fixed: 0,
            })
        };
        match kind {
            Kind::Terminal => Ok(Layout {
                kind,
                start: false,
                modes: 5,
                max: 90,
                channels: headers(4, 0)
                    .chain([Channel {
                        direct: 4,
                        fixed: 1,
                    }])
                    .collect(),
            }),
            Kind::Argb => {
                dev.write(&request(0xB0))?;
                let _ = dev.read(&mut [0; LEN], 1000);
                Ok(Layout {
                    kind,
                    start: false,
                    modes: 3,
                    max: 120,
                    channels: headers(2, 0).collect(),
                })
            }
            Kind::Board => {
                let firmware = ask(dev, 0x82, 0x02)?;
                let table = ask(dev, 0xB0, 0x30)?;
                let mut l = layout(&firmware[2..18], &table, name);
                l.start = STARTED.contains(&pid);
                Ok(l)
            }
        }
    }

    /// A board's channels. Reply byte 6: ARGB headers (4: three headers and a Polymo panel); byte
    /// 31: board LEDs plus RGB headers; `BY_NAME` replaces both. Order and direct channels: board
    /// LEDs (4), Polymo panel (0), headers (from 0, or 1 after a Polymo panel).
    pub fn layout(firmware: &[u8], reply: &[u8], name: &str) -> Layout {
        let firmware = String::from_utf8_lossy(firmware);
        let firmware = firmware.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        let named = BY_NAME.iter().find(|n| n.0 == firmware || n.0 == name);
        let (own, argb, polymo) = match named {
            Some(&(_, [leds, argb, rgb])) => (leds + rgb, argb, false),
            None if reply[6] == 4 => (reply[31], 3, true),
            None => (reply[31], reply[6], false),
        };
        let polymo_channel = Channel {
            direct: 0,
            fixed: POLYMO_LEDS,
        };
        let channels = (own > 0)
            .then_some(Channel {
                direct: 0x04,
                fixed: own,
            })
            .into_iter()
            .chain(polymo.then_some(polymo_channel))
            .chain((0..argb).map(|i| Channel {
                direct: i + u8::from(polymo),
                fixed: 0,
            }))
            .collect();
        Layout {
            kind: Kind::Board,
            start: false,
            modes: argb + 1 + u8::from(polymo),
            max: 120,
            channels,
        }
    }

    /// Sent once before the first frame by the products in `STARTED`.
    pub fn start() -> [u8; LEN] {
        let mut p = request(0x52);
        p[2..5].copy_from_slice(&[0x53, 0x00, 0x01]);
        p
    }

    /// Switches effect channel `effect` to direct mode (0xFF): command 0x35 on a board, else 0x3B.
    pub fn direct_mode(kind: Kind, effect: u8) -> [u8; LEN] {
        let board = kind == Kind::Board;
        let mut p = request(if board { 0x35 } else { 0x3B });
        p[2] = effect;
        p[if board { 5 } else { 4 }] = 0xFF;
        p
    }

    /// Appends one channel's direct packets (command 0x40, 20 LEDs each) to `out`, then the apply:
    /// on a board 0x80 in the channel byte of the last packet, else a packet with only that channel
    /// byte. Drops colours past `max`.
    pub fn direct(
        kind: Kind,
        max: usize,
        channel: u8,
        colours: &[[u8; 3]],
        out: &mut Vec<[u8; LEN]>,
    ) {
        let count = colours.len().min(max);
        for (i, chunk) in colours[..count].chunks(PER_PACKET).enumerate() {
            let mut p = request(0x40);
            let first = i * PER_PACKET;
            let last = kind == Kind::Board && first + chunk.len() == count;
            p[2..5].copy_from_slice(&[
                channel | if last { 0x80 } else { 0 },
                first as u8,
                chunk.len() as u8,
            ]);
            for (j, c) in chunk.iter().enumerate() {
                p[5 + j * 3..8 + j * 3].copy_from_slice(c);
            }
            out.push(p);
        }
        if kind != Kind::Board {
            let mut p = request(0x40);
            p[2] = 0x80 | channel;
            out.push(p);
        }
    }

    /// Whether a packet may be sent: the two requests, the start packet, direct mode and direct
    /// colours. Other effects, effect colours and the commit to the board's memory (`3F`) are
    /// refused.
    pub fn allowed(p: &[u8]) -> bool {
        p.len() == LEN
            && p[0] == ID
            && match p[1] {
                0x82 | 0xB0 | 0x40 => true,
                0x52 => p[2..5] == [0x53, 0x00, 0x01],
                0x35 => p[3..6] == [0x00, 0x00, 0xFF],
                0x3B => p[3..8] == [0x00, 0xFF, 0x00, 0x00, 0x00],
                _ => false,
            }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use shimmer_transport::Record;

        fn reply(headers: u8, leds: u8) -> [u8; LEN] {
            let mut t = [0; LEN];
            (t[0], t[1], t[6], t[31]) = (ID, 0x30, headers, leds);
            t
        }

        fn c(direct: u8, fixed: u8) -> Channel {
            Channel { direct, fixed }
        }

        #[test]
        fn board_channels_follow_the_table_and_the_names() {
            let l = layout(b"AULA3-6K75-0207", &reply(3, 6), "");
            assert_eq!(l.channels, [c(4, 6), c(0, 0), c(1, 0), c(2, 0)]);
            assert_eq!(l.modes, 4);
            let l = layout(b"AULA3-AR32-0213\0", &reply(2, 9), "");
            assert_eq!(
                l.channels,
                [c(4, 3), c(0, 0), c(1, 0), c(2, 0)],
                "by firmware name"
            );
            let l = layout(
                b"AULA3-6K75-0207",
                &reply(2, 9),
                "TUF GAMING X570-PRO (WI-FI)",
            );
            assert_eq!(l.channels, [c(4, 5), c(0, 0)], "by motherboard name");
            let l = layout(b"AULA3-6K75-0207", &reply(4, 6), "");
            assert_eq!(
                l.channels,
                [c(4, 6), c(0, 19), c(1, 0), c(2, 0), c(3, 0)],
                "Polymo"
            );
            assert_eq!(l.modes, 5);
            let l = layout(b"AULA3-6K75-0207", &reply(2, 0), "");
            assert_eq!(l.channels, [c(0, 0), c(1, 0)], "no LEDs on the board");
        }

        #[test]
        fn reads_depend_on_the_kind() {
            let mut dev = Record::default();
            let mut fw = vec![ID, 0x02];
            fw.extend(b"AULA3-AR32-0213");
            dev.replies = [vec![ID, 0x99], fw, reply(1, 3).to_vec()].into();
            let l = read_layout(&mut dev, 0x1AA6, Kind::Board, "").unwrap();
            assert_eq!((l.channels.len(), l.start), (4, true));
            assert_eq!(dev.sent, [request(0x82).to_vec(), request(0xB0).to_vec()]);
            assert!(read_layout(&mut Record::default(), 0x18F3, Kind::Board, "").is_err());
            let mut dev = Record::default();
            let l = read_layout(&mut dev, 0x1867, Kind::Argb, "").unwrap();
            assert_eq!(
                (l.channels, l.modes, dev.sent.len()),
                (vec![c(0, 0), c(1, 0)], 3, 1)
            );
            let mut dev = Record::default();
            let l = read_layout(&mut dev, 0x1889, Kind::Terminal, "").unwrap();
            assert_eq!((l.channels.len(), l.max, dev.sent.len()), (5, 90, 0));
        }

        #[test]
        fn packets_match_the_documented_commands() {
            assert_eq!(&start()[..6], &[0xEC, 0x52, 0x53, 0x00, 0x01, 0x00]);
            assert_eq!(
                &direct_mode(Kind::Board, 2)[..7],
                &[0xEC, 0x35, 2, 0, 0, 0xFF, 0]
            );
            assert_eq!(
                &direct_mode(Kind::Argb, 1)[..8],
                &[0xEC, 0x3B, 1, 0, 0xFF, 0, 0, 0]
            );
            let colours: Vec<[u8; 3]> = (0..45u8).map(|i| [i, 1, 2]).collect();
            let mut out = Vec::new();
            direct(Kind::Board, 120, 1, &colours, &mut out);
            let heads: Vec<_> = out.iter().map(|p| p[..5].to_vec()).collect();
            assert_eq!(
                heads,
                [
                    [0xEC, 0x40, 0x01, 0, 20],
                    [0xEC, 0x40, 0x01, 20, 20],
                    [0xEC, 0x40, 0x81, 40, 5]
                ]
            );
            assert_eq!(&out[2][5..11], &[40, 1, 2, 41, 1, 2]);
            assert_eq!(out[2][20], 0, "nothing past the last LED");
            out.clear();
            direct(Kind::Terminal, 90, 2, &[[7; 3]; 100], &mut out);
            assert_eq!(out.len(), 5 + 1, "90 LEDs, then the apply");
            assert_eq!(&out[4][2..5], &[2, 80, 10]);
            assert_eq!(&out[5][..6], &[0xEC, 0x40, 0x82, 0, 0, 0]);
            for p in out.iter().chain([&start(), &direct_mode(Kind::Board, 0)]) {
                assert!(allowed(p));
            }
        }

        #[test]
        fn commit_and_other_effects_are_refused() {
            let mut commit = request(0x3F);
            commit[2] = 0x55;
            assert!(!allowed(&commit));
            let mut static_red = direct_mode(Kind::Board, 0);
            static_red[5] = 0x01;
            assert!(!allowed(&static_red));
            assert!(!allowed(&request(0x36)), "effect colours");
            assert!(!allowed(&start()[..64]), "wrong length");
        }
    }
}
