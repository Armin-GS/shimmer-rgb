//! Lights that stand in for a WLED device and for OpenRGB's server, on this PC only, and keep the
//! colours they were sent.

use crate::app::Outcome;
use shimmer_devices::providers::openrgb as sdk;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The frames a light was sent: when, and its colours.
type Frames = Arc<Mutex<Vec<(Instant, Vec<[u8; 3]>)>>>;

/// A WLED device of `leds` LEDs.
pub struct Wled {
    /// What to type as its address.
    pub address: String,
    pub frames: Frames,
}

impl Wled {
    pub fn start(leds: usize) -> Outcome<Self> {
        let socket = UdpSocket::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        let address = socket.local_addr().map_err(|e| e.to_string())?.to_string();
        let frames = Frames::default();
        let kept = frames.clone();
        std::thread::spawn(move || {
            let (mut buf, mut now) = ([0u8; 2048], vec![[0u8; 3]; leds]);
            while let Ok(n) = socket.recv(&mut buf) {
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
        Ok(Self { address, frames })
    }

    /// What it shows now.
    pub fn shown(&self) -> Vec<[u8; 3]> {
        let f = self.frames.lock().unwrap();
        f.last().map(|f| f.1.clone()).unwrap_or_default()
    }
}

/// OpenRGB's SDK server with devices of one zone each: (name, LEDs).
pub struct OpenRgb {
    zones: Arc<Mutex<Vec<(String, u32)>>>,
    clients: Arc<Mutex<Vec<TcpStream>>>,
    /// Every colour packet: its device and colours.
    pub sent: Arc<Mutex<Vec<(u32, Vec<[u8; 3]>)>>>,
}

fn packet(id: u32, payload: &[u8]) -> Vec<u8> {
    let mut b = b"ORGB".to_vec();
    for v in [0, id, payload.len() as u32] {
        b.extend(v.to_le_bytes());
    }
    b.extend(payload);
    b
}

/// A device's description, at protocol version 4.
fn controller(name: &str, leds: u32) -> Vec<u8> {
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
    b.extend([0; 4]); // no grid, no segments
    b
}

impl OpenRgb {
    /// Starts the server; what it lists can change (`list`).
    pub fn start(zones: &[(&str, u32)]) -> Outcome<Self> {
        let server = TcpListener::bind(("127.0.0.1", sdk::PORT)).map_err(|e| e.to_string())?;
        let me = Self {
            zones: Arc::new(Mutex::new(owned(zones))),
            clients: Arc::default(),
            sent: Arc::default(),
        };
        let (zones, clients, sent) = (me.zones.clone(), me.clients.clone(), me.sent.clone());
        std::thread::spawn(move || {
            for client in server.incoming().flatten() {
                if let Ok(c) = client.try_clone() {
                    clients.lock().unwrap().push(c);
                }
                let (zones, sent) = (zones.clone(), sent.clone());
                std::thread::spawn(move || answer(client, &zones, &sent));
            }
        });
        Ok(me)
    }

    /// Changes the list and tells the clients, as OpenRGB does.
    #[allow(dead_code)]
    pub fn list(&self, zones: &[(&str, u32)]) {
        *self.zones.lock().unwrap() = owned(zones);
        for c in self.clients.lock().unwrap().iter_mut() {
            let _ = c.write_all(&packet(sdk::DEVICE_LIST_UPDATED, &[]));
        }
    }

    /// Drops every client.
    #[allow(dead_code)]
    pub fn hang_up(&self) {
        for c in self.clients.lock().unwrap().drain(..) {
            let _ = c.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn owned(zones: &[(&str, u32)]) -> Vec<(String, u32)> {
    zones.iter().map(|z| (z.0.to_string(), z.1)).collect()
}

fn answer(
    mut c: TcpStream,
    zones: &Mutex<Vec<(String, u32)>>,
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
                let (name, leds) = zone.unwrap_or_default();
                c.write_all(&packet(id, &controller(&name, leds)))?;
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
