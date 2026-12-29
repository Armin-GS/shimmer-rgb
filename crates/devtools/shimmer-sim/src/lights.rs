//! Lights that stand in for a WLED device and for OpenRGB's server, on this PC only, and keep the
//! colours they were sent.

use crate::app::Outcome;
use shimmer_devices::providers::openrgb as sdk;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The frames a light was sent: when, and its colours.
type Frames = Arc<Mutex<Vec<(Instant, Vec<[u8; 3]>)>>>;

/// A WLED device of `leds` LEDs.
pub struct Wled {
    /// What to type as its address.
    pub address: String,
    pub frames: Frames,
    ends: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// Its port is free again for the next light.
impl Drop for Wled {
    fn drop(&mut self) {
        self.ends.store(true, Ordering::Relaxed);
        // a packet wakes it
        let woken = UdpSocket::bind(("127.0.0.1", 0)).and_then(|s| s.send_to(&[], &self.address));
        if let (Ok(_), Some(t)) = (woken, self.thread.take()) {
            let _ = t.join();
        }
    }
}

impl Wled {
    pub fn start(leds: usize) -> Outcome<Self> {
        // WLED's own port when free, so a saved address still reaches it in the next run
        let socket = UdpSocket::bind(("127.0.0.1", 21324))
            .or_else(|_| UdpSocket::bind(("127.0.0.1", 0)))
            .map_err(|e| e.to_string())?;
        let address = socket.local_addr().map_err(|e| e.to_string())?.to_string();
        let frames = Frames::default();
        let kept = frames.clone();
        let ends = Arc::new(AtomicBool::new(false));
        let end = ends.clone();
        let thread = std::thread::spawn(move || {
            let (mut buf, mut now) = ([0u8; 2048], vec![[0u8; 3]; leds]);
            while let Ok(n) = socket.recv(&mut buf) {
                if end.load(Ordering::Relaxed) {
                    return;
                }
                // DNRGB: 4, seconds, first LED (high byte first), then the colours
                if n < 4 || buf[0] != 4 {
                    continue;
                }
                let first = usize::from(u16::from_be_bytes([buf[2], buf[3]]));
                for (i, c) in buf[4..n].chunks_exact(3).enumerate() {
                    if let Some(led) = now.get_mut(first + i) {
                        *led = [c[0], c[1], c[2]];
                    }
                }
                kept.lock().unwrap().push((Instant::now(), now.clone()));
            }
        });
        Ok(Self {
            address,
            frames,
            ends,
            thread: Some(thread),
        })
    }

    /// Answers whoever looks for WLED lights at the address returned, and says on its own page
    /// that it is `name` with `leds` LEDs.
    pub fn findable(name: &str, leds: u32) -> Outcome<String> {
        let text = |e: std::io::Error| e.to_string();
        let ask = UdpSocket::bind(("127.0.0.1", 0)).map_err(text)?;
        let page = TcpListener::bind(("127.0.0.1", 0)).map_err(text)?;
        let port = page.local_addr().map_err(text)?.port();
        let address = ask.local_addr().map_err(text)?.to_string();
        std::thread::spawn(move || {
            let mut q = [0; 512];
            while let Ok((n, from)) = ask.recv_from(&mut q) {
                let a = offer(&q[..n], "Lamp", port);
                let _ = ask.send_to(&a, from);
            }
        });
        let info = serde_json::json!({"name": name, "leds": {"count": leds}}).to_string();
        std::thread::spawn(move || {
            for mut s in page.incoming().flatten() {
                let mut request = [0; 512];
                let n = s.read(&mut request).unwrap_or(0);
                let known = request[..n].starts_with(b"GET /json/info ");
                let body = if known { info.as_str() } else { "" };
                let _ = write!(
                    s,
                    "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{body}"
                );
            }
        });
        Ok(address)
    }

    /// What it shows now.
    pub fn shown(&self) -> Vec<[u8; 3]> {
        let f = self.frames.lock().unwrap();
        f.last().map(|f| f.1.clone()).unwrap_or_default()
    }
}

/// OpenRGB's SDK server with devices of one zone each: (name, LEDs, grid columns or 0).
pub struct OpenRgb {
    zones: Arc<Mutex<Vec<(String, u32, u32)>>>,
    clients: Arc<Mutex<Vec<TcpStream>>>,
    /// The server is stopped: its port refuses connections (`close`, `open`).
    pub closed: Arc<AtomicBool>,
    /// Every colour packet: its device and colours.
    pub sent: Arc<Mutex<Vec<(u32, Vec<[u8; 3]>)>>>,
}

/// The answer to the service question `q`: `name` offers it on this PC at `port`.
pub fn offer(q: &[u8], name: &str, port: u16) -> Vec<u8> {
    let mut a = q.to_vec();
    (a[2], a[7], a[11]) = (0x84, 1, 1);
    let long = name.len() as u8;
    a.extend([0xC0, 12, 0, 12, 0, 1, 0, 0, 0, 10, 0, long + 3, long]);
    let instance = a.len() as u8 - 1;
    a.extend(name.as_bytes());
    a.extend([0xC0, 12]);
    a.extend([0xC0, instance, 0, 33, 0, 1, 0, 0, 0, 10, 0, 17, 0, 0, 0, 0]);
    a.extend(port.to_be_bytes());
    a.extend(b"\x09localhost\0");
    a
}

fn packet(id: u32, payload: &[u8]) -> Vec<u8> {
    let mut b = b"ORGB".to_vec();
    for v in [0, id, payload.len() as u32] {
        b.extend(v.to_le_bytes());
    }
    b.extend(payload);
    b
}

/// A device's description, at protocol version 4; with `columns`, its zone is a grid of them
/// holding the LEDs row by row.
fn controller(name: &str, leds: u32, columns: u32) -> Vec<u8> {
    let text = |b: &mut Vec<u8>, s: &str| {
        b.extend((s.len() as u16 + 1).to_le_bytes());
        b.extend(s.as_bytes());
        b.push(0);
    };
    let mut b = vec![0; 8]; // data size, type
    for s in [name, "Simulated", "", "1", "", ""] {
        text(&mut b, s);
    }
    b.extend([0; 6]); // no modes, active mode
    b.extend(1u16.to_le_bytes());
    text(&mut b, "Zone");
    b.extend([0; 12]); // type, fewest and most LEDs
    b.extend(leds.to_le_bytes());
    if columns > 0 {
        let rows = leds.div_ceil(columns);
        b.extend(((8 + 4 * rows * columns) as u16).to_le_bytes());
        b.extend(rows.to_le_bytes());
        b.extend(columns.to_le_bytes());
        for cell in 0..rows * columns {
            b.extend(if cell < leds { cell } else { u32::MAX }.to_le_bytes());
        }
    } else {
        b.extend([0; 2]); // no grid
    }
    b.extend([0; 2]); // no segments
    b
}

impl OpenRgb {
    /// Starts the server, stopped when `closed`; what it lists can change (`list`).
    pub fn start(zones: &[(&str, u32, u32)], closed: bool) -> Outcome<Self> {
        let me = Self {
            zones: Arc::new(Mutex::new(owned(zones))),
            clients: Arc::default(),
            closed: Arc::new(AtomicBool::new(closed)),
            sent: Arc::default(),
        };
        let bind = || {
            let s = TcpListener::bind(("127.0.0.1", sdk::PORT)).map_err(|e| e.to_string())?;
            s.set_nonblocking(true).map_err(|e| e.to_string())?;
            Ok::<_, String>(s)
        };
        let mut server = if closed { None } else { Some(bind()?) };
        let (zones, clients, sent) = (me.zones.clone(), me.clients.clone(), me.sent.clone());
        let stopped = me.closed.clone();
        std::thread::spawn(move || {
            loop {
                if stopped.load(Ordering::Relaxed) {
                    server = None;
                } else if server.is_none() {
                    server = bind().ok();
                }
                match server.as_ref().map(TcpListener::accept) {
                    Some(Ok((client, _))) => {
                        let _ = client.set_nonblocking(false);
                        if let Ok(c) = client.try_clone() {
                            clients.lock().unwrap().push(c);
                        }
                        let (zones, sent) = (zones.clone(), sent.clone());
                        std::thread::spawn(move || answer(client, &zones, &sent));
                    }
                    _ => std::thread::sleep(std::time::Duration::from_millis(50)),
                }
            }
        });
        Ok(me)
    }

    /// Changes the list and tells the clients, as OpenRGB does.
    pub fn list(&self, zones: &[(&str, u32, u32)]) {
        *self.zones.lock().unwrap() = owned(zones);
        for c in self.clients.lock().unwrap().iter_mut() {
            let _ = c.write_all(&packet(sdk::DEVICE_LIST_UPDATED, &[]));
        }
    }

    /// Drops every client.
    pub fn hang_up(&self) {
        for c in self.clients.lock().unwrap().drain(..) {
            let _ = c.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn owned(zones: &[(&str, u32, u32)]) -> Vec<(String, u32, u32)> {
    zones.iter().map(|z| (z.0.to_string(), z.1, z.2)).collect()
}

fn answer(
    mut c: TcpStream,
    zones: &Mutex<Vec<(String, u32, u32)>>,
    sent: &Mutex<Vec<(u32, Vec<[u8; 3]>)>>,
) -> io::Result<()> {
    loop {
        let mut h = [0; sdk::HEADER];
        c.read_exact(&mut h)?;
        let Some((device, id, size)) = sdk::parse_header(&h) else {
            return Ok(());
        };
        let mut p = vec![0; size as usize];
        c.read_exact(&mut p)?;
        match id {
            sdk::REQUEST_PROTOCOL_VERSION => {
                c.write_all(&packet(id, &sdk::VERSION.to_le_bytes()))?;
            }
            sdk::REQUEST_CONTROLLER_COUNT => {
                let n = zones.lock().unwrap().len() as u32;
                c.write_all(&packet(id, &n.to_le_bytes()))?;
            }
            sdk::REQUEST_CONTROLLER_DATA => {
                let zone = zones.lock().unwrap().get(device as usize).cloned();
                let (name, leds, columns) = zone.unwrap_or_default();
                c.write_all(&packet(id, &controller(&name, leds, columns)))?;
            }
            sdk::UPDATE_ZONE_LEDS => {
                let leds = p.get(10..).unwrap_or_default().chunks_exact(4);
                let leds = leds.map(|c| [c[0], c[1], c[2]]).collect();
                sent.lock().unwrap().push((device, leds));
            }
            _ => {}
        }
    }
}
