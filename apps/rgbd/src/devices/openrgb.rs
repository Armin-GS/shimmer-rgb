//! The link to OpenRGB's SDK server on this PC, used while OpenRGB runs (Shimmer RGB then opens no
//! device itself). It reads the device list, puts a device in its direct mode before its first
//! colours, and sends each zone's colours; it reconnects every few seconds while the server does
//! not answer (`docs/hardware/openrgb.md`).

use shimmer_api::Event;
use shimmer_devices::providers::openrgb::{self as sdk, ZoneAt};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

/// Longest wait for a connection or a reply.
const WAIT: Duration = Duration::from_secs(2);
/// Time between attempts to reach the server.
const RETRY: Duration = Duration::from_secs(5);
/// Time between looks for a changed device list while nothing is drawn.
const LOOK: Duration = Duration::from_secs(1);
/// Largest reply read; anything larger means the stream is not OpenRGB's.
const MAX_REPLY: u32 = 1 << 20;
/// Most devices read from OpenRGB's list.
const MAX_DEVICES: u32 = 256;

fn bad() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "not an OpenRGB SDK server")
}

struct Session {
    stream: TcpStream,
    version: u32,
    zones: Vec<ZoneAt>,
    /// Devices put in their direct mode.
    custom: Vec<bool>,
    /// The last packet sent to each zone; the same colours again are not sent.
    last: Vec<Vec<u8>>,
    out: Vec<u8>,
    /// Bytes the server sent on its own, kept until they make a whole packet.
    inbox: Vec<u8>,
}

impl Session {
    fn open(at: SocketAddr) -> io::Result<Self> {
        let stream = TcpStream::connect_timeout(&at, WAIT)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(WAIT))?;
        stream.set_write_timeout(Some(WAIT))?;
        let mut s = Self {
            stream,
            version: 0,
            zones: Vec::new(),
            custom: Vec::new(),
            last: Vec::new(),
            out: Vec::new(),
            inbox: Vec::new(),
        };
        sdk::protocol_version(&mut s.out);
        s.flush()?;
        // a server on version 0 does not answer
        s.version = match s.reply(sdk::REQUEST_PROTOCOL_VERSION) {
            Ok(p) => u32::from_le_bytes(p.get(..4).ok_or_else(bad)?.try_into().unwrap())
                .min(sdk::VERSION),
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => 0,
            Err(e) => return Err(e),
        };
        sdk::client_name(&mut s.out, "Shimmer RGB");
        s.flush()?;
        s.list()?;
        s.stream.set_nonblocking(true)?;
        Ok(s)
    }

    fn flush(&mut self) -> io::Result<()> {
        let sent = self.stream.write_all(&self.out);
        self.out.clear();
        sent
    }

    /// The payload of the next packet `id`, skipping any other.
    fn reply(&mut self, id: u32) -> io::Result<Vec<u8>> {
        loop {
            let mut h = [0; sdk::HEADER];
            self.stream.read_exact(&mut h)?;
            let (_, got, size) = sdk::parse_header(&h)
                .filter(|h| h.2 <= MAX_REPLY)
                .ok_or_else(bad)?;
            let mut payload = vec![0; size as usize];
            self.stream.read_exact(&mut payload)?;
            if got == id {
                return Ok(payload);
            }
        }
    }

    /// Reads the device list again.
    fn list(&mut self) -> io::Result<()> {
        sdk::controller_count(&mut self.out);
        self.flush()?;
        let count = self.reply(sdk::REQUEST_CONTROLLER_COUNT)?;
        let count = u32::from_le_bytes(count.get(..4).ok_or_else(bad)?.try_into().unwrap());
        let mut controllers = Vec::new();
        for d in 0..count.min(MAX_DEVICES) {
            sdk::controller_data(&mut self.out, d, self.version);
            self.flush()?;
            let data = self.reply(sdk::REQUEST_CONTROLLER_DATA)?;
            controllers.push(sdk::parse_controller(&data, self.version).ok_or_else(bad)?);
        }
        self.zones = sdk::zones(&controllers);
        self.custom = vec![false; controllers.len()];
        self.last = vec![Vec::new(); self.zones.len()];
        Ok(())
    }

    /// Whether OpenRGB's device list changed since the last look; the zones are then read again.
    fn poll(&mut self) -> io::Result<bool> {
        let mut buf = [0; 64];
        loop {
            match self.stream.read(&mut buf) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.inbox.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        let mut changed = false;
        while let Some(h) = self.inbox.first_chunk::<{ sdk::HEADER }>() {
            let (_, id, size) = sdk::parse_header(h)
                .filter(|h| h.2 <= MAX_REPLY)
                .ok_or_else(bad)?;
            let end = sdk::HEADER + size as usize;
            if self.inbox.len() < end {
                break;
            }
            changed |= id == sdk::DEVICE_LIST_UPDATED;
            self.inbox.drain(..end);
        }
        if changed {
            self.stream.set_nonblocking(false)?;
            self.list()?;
            self.stream.set_nonblocking(true)?;
        }
        Ok(changed)
    }

    /// Sends zone `i` its colours, unless they are the ones it shows: as many as it has LEDs, those
    /// past `colours` dark.
    fn send(&mut self, i: usize, colours: &[[u8; 3]]) -> io::Result<()> {
        let z = &self.zones[i];
        sdk::zone_leds(
            &mut self.out,
            z.device,
            z.zone,
            (0..z.leds as usize).map(|i| colours.get(i).copied().unwrap_or([0; 3])),
        );
        if self.out == self.last[i] {
            self.out.clear();
            return Ok(());
        }
        self.last[i].clone_from(&self.out);
        if !self.custom[z.device as usize] {
            self.custom[z.device as usize] = true;
            let mut mode = Vec::new();
            sdk::custom_mode(&mut mode, z.device);
            self.out.splice(..0, mode);
        }
        self.flush()
    }
}

/// Distance between grid cells, a keyboard's key pitch (mm).
const PITCH: f32 = 19.0;

/// Each LED in mm from the centre of its grid, from its row and column.
fn spots(cells: &[[u16; 2]]) -> Vec<[f32; 2]> {
    let span = |i: usize| cells.iter().map(|c| f32::from(c[i])).fold(0.0, f32::max);
    let (rows, cols) = (span(0), span(1));
    cells
        .iter()
        .map(|&[r, c]| {
            [
                (f32::from(c) - cols / 2.0) * PITCH,
                (f32::from(r) - rows / 2.0) * PITCH,
            ]
        })
        .collect()
}

/// The link, connected or waiting to try again.
pub(super) struct Link {
    session: Option<Session>,
    retry: Instant,
    /// Whether the UI was told the server does not answer.
    told: bool,
}

impl Link {
    /// Tells the UI that devices go through OpenRGB; the first attempt to connect is at the
    /// first `upkeep`.
    pub fn new(on_event: &impl Fn(Event)) -> Self {
        on_event(Event::OpenRgb(Vec::new()));
        Self {
            session: None,
            retry: Instant::now(),
            told: false,
        }
    }

    fn zones(s: &Session) -> Event {
        Event::OpenRgb(
            s.zones
                .iter()
                .map(|z| {
                    (
                        z.key.clone(),
                        z.name.clone(),
                        z.leds.min(u32::from(u16::MAX)) as u16,
                        spots(&z.cells),
                    )
                })
                .collect(),
        )
    }

    fn lost(&mut self, e: &io::Error, on_event: &impl Fn(Event)) {
        self.session = None;
        self.retry = Instant::now() + RETRY;
        on_event(Event::OpenRgb(Vec::new()));
        if !self.told {
            self.told = true;
            on_event(Event::Problem(format!(
                "OpenRGB's SDK server does not answer: start it on OpenRGB's SDK Server tab. Shimmer RGB keeps trying.\n{e}"
            )));
        }
    }

    /// Connects when due, and reads the device list again when OpenRGB changed it; returns when
    /// to look again.
    pub fn upkeep(&mut self, now: Instant, on_event: &impl Fn(Event)) -> Instant {
        match &mut self.session {
            Some(s) => match s.poll() {
                Ok(true) => on_event(Self::zones(s)),
                Ok(false) => {}
                Err(e) => self.lost(&e, on_event),
            },
            None if now >= self.retry => {
                match Session::open(SocketAddr::from((Ipv4Addr::LOCALHOST, sdk::PORT))) {
                    Ok(s) => {
                        on_event(Self::zones(&s));
                        if self.told {
                            // the notice that it does not answer no longer holds
                            on_event(Event::Problem(String::new()));
                        }
                        self.told = false;
                        self.session = Some(s);
                    }
                    Err(e) => self.lost(&e, on_event),
                }
            }
            None => {}
        }
        if self.session.is_some() {
            now + LOOK
        } else {
            self.retry
        }
    }

    /// Sends `colours` to the zone at `address` ("openrgb:" and its key), if OpenRGB has it.
    /// Whether the zone at `address` got `colours`: `false` while the server does not answer,
    /// `None` while the zone is not there.
    pub fn send(
        &mut self,
        address: &str,
        colours: &[[u8; 3]],
        on_event: &impl Fn(Event),
    ) -> Option<bool> {
        // while the server does not answer, every zone fails
        let Some(s) = self.session.as_mut() else {
            return self.told.then_some(false);
        };
        let key = address.strip_prefix(shimmer_config::OPENRGB);
        let i = s.zones.iter().position(|z| Some(z.key.as_str()) == key)?;
        let sent = s.send(i, colours);
        if let Err(e) = &sent {
            self.lost(e, on_event);
        }
        Some(sent.is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn read(c: &mut TcpStream) -> (u32, u32, Vec<u8>) {
        let mut h = [0; sdk::HEADER];
        c.read_exact(&mut h).unwrap();
        let (device, id, size) = sdk::parse_header(&h).unwrap();
        let mut p = vec![0; size as usize];
        c.read_exact(&mut p).unwrap();
        (device, id, p)
    }

    fn send(c: &mut TcpStream, id: u32, payload: &[u8]) {
        let mut b = b"ORGB".to_vec();
        for v in [0, id, payload.len() as u32] {
            b.extend(v.to_le_bytes());
        }
        b.extend(payload);
        c.write_all(&b).unwrap();
    }

    /// Answers the count and data requests for one device with one 3-LED zone, at version 3.
    fn list(c: &mut TcpStream) {
        assert_eq!(read(c).1, sdk::REQUEST_CONTROLLER_COUNT);
        send(c, sdk::REQUEST_CONTROLLER_COUNT, &1u32.to_le_bytes());
        assert_eq!(
            read(c),
            (0, sdk::REQUEST_CONTROLLER_DATA, 3u32.to_le_bytes().to_vec())
        );
        let mut d = vec![0; 8]; // data size, type
        for s in ["Board", "v", "d", "1", "", "l"] {
            d.extend((s.len() as u16 + 1).to_le_bytes());
            d.extend(s.as_bytes());
            d.push(0);
        }
        d.extend([0, 0, 0, 0, 0, 0, 1, 0]); // no modes, active mode, one zone
        d.extend(b"\x02\0Z\0");
        d.extend([0; 12]);
        d.extend(3u32.to_le_bytes());
        d.extend([0, 0]); // no matrix
        send(c, sdk::REQUEST_CONTROLLER_DATA, &d);
    }

    #[test]
    fn grid_cells_become_spots_a_key_apart_around_the_centre() {
        assert_eq!(
            spots(&[[0, 0], [0, 2], [1, 1]]),
            vec![[-19.0, -9.5], [19.0, -9.5], [0.0, 9.5]]
        );
    }

    #[test]
    fn a_session_lists_zones_follows_list_changes_and_sends_direct_mode_then_changed_colours() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap();
        let fake = std::thread::spawn(move || {
            let (mut c, _) = server.accept().unwrap();
            assert_eq!(
                read(&mut c),
                (
                    0,
                    sdk::REQUEST_PROTOCOL_VERSION,
                    sdk::VERSION.to_le_bytes().to_vec()
                )
            );
            send(&mut c, sdk::REQUEST_PROTOCOL_VERSION, &3u32.to_le_bytes());
            assert_eq!(
                read(&mut c),
                (0, sdk::SET_CLIENT_NAME, b"Shimmer RGB\0".to_vec())
            );
            list(&mut c);
            send(&mut c, sdk::DEVICE_LIST_UPDATED, &[]);
            list(&mut c);
            [read(&mut c), read(&mut c), read(&mut c)]
        });
        let mut s = Session::open(at).unwrap();
        assert_eq!(
            s.zones
                .iter()
                .map(|z| (z.key.as_str(), z.leds))
                .collect::<Vec<_>>(),
            vec![("Board/Z", 3)]
        );
        let deadline = Instant::now() + WAIT;
        while !s.poll().unwrap() {
            assert!(Instant::now() < deadline, "the list change never arrived");
        }
        s.send(0, &[[1, 2, 3]]).unwrap();
        s.send(0, &[[1, 2, 3]]).unwrap(); // the same colours: nothing sent
        s.send(0, &[[9, 9, 9]]).unwrap();
        let [mode, leds, next] = fake.join().unwrap();
        assert_eq!(mode, (0, sdk::SET_CUSTOM_MODE, Vec::new()));
        assert_eq!(leds.1, sdk::UPDATE_ZONE_LEDS);
        assert_eq!(
            &leds.2[10..],
            [1, 2, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            "three LEDs, those not drawn dark"
        );
        assert_eq!(
            &next.2[10..14],
            [9, 9, 9, 0],
            "unchanged colours were skipped"
        );
    }
}
