//! A sender of pictures for `shimmer_inputs::remote_picture`.

use crate::app::Outcome;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PORT: u16 = 39400;
const MODE_PORT: u16 = 38090;
const PRIORITY: i32 = 150;
const SIZE: (usize, usize) = (192, 108);

#[derive(Default)]
struct State {
    /// The colours of the left and right halves.
    halves: Mutex<[[u8; 3]; 2]>,
    /// Connected, but sending no pictures.
    paused: AtomicBool,
    ends: AtomicBool,
    registered: AtomicBool,
    connections: AtomicU32,
    pictures: AtomicU32,
}

/// Reconnects a second after a lost connection, until dropped.
pub struct Sender(Arc<State>, Option<std::thread::JoinHandle<()>>);

impl Drop for Sender {
    fn drop(&mut self) {
        self.0.ends.store(true, Relaxed);
        if let Some(t) = self.1.take() {
            let _ = t.join();
        }
    }
}

impl Sender {
    pub fn start(halves: [[u8; 3]; 2]) -> Self {
        let state = Arc::new(State {
            halves: Mutex::new(halves),
            ..Default::default()
        });
        let s = state.clone();
        let thread = std::thread::spawn(move || {
            while !s.ends.load(Relaxed) {
                let _ = send(&s);
                s.registered.store(false, Relaxed);
                (0..20)
                    .take_while(|_| !s.ends.load(Relaxed))
                    .for_each(|_| std::thread::sleep(Duration::from_millis(50)));
            }
        });
        Self(state, Some(thread))
    }

    pub fn show(&self, halves: [[u8; 3]; 2]) {
        *self.0.halves.lock().unwrap() = halves;
    }

    pub fn pause(&self, on: bool) {
        self.0.paused.store(on, Relaxed);
    }

    /// Connections made and pictures sent.
    pub fn counts(&self) -> (u32, u32) {
        (
            self.0.connections.load(Relaxed),
            self.0.pictures.load(Relaxed),
        )
    }
}

/// Whether the picture port takes connections.
pub fn port_open() -> bool {
    let at = ([127, 0, 0, 1], PORT).into();
    TcpStream::connect_timeout(&at, Duration::from_millis(300)).is_ok()
}

/// Posts a command to `MODE_PORT` and returns the answer.
pub fn post(body: &str) -> Outcome<String> {
    let ask = || -> io::Result<String> {
        let mut c = TcpStream::connect(("127.0.0.1", MODE_PORT))?;
        write!(
            c,
            "POST /json-rpc HTTP/1.1\r\nHost: pc\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )?;
        let mut answer = String::new();
        c.read_to_string(&mut answer)?;
        Ok(answer)
    };
    ask().map_err(|e| e.to_string())
}

/// One connection: registers until an answer repeats the priority, then sends 30 pictures a second.
/// Ends after a second without an answer.
fn send(s: &State) -> io::Result<()> {
    let mut out = TcpStream::connect(("127.0.0.1", PORT))?;
    out.set_read_timeout(Some(Duration::from_secs(1)))?;
    s.connections.fetch_add(1, Relaxed);
    let hung_up = &AtomicBool::new(false);
    std::thread::scope(|scope| {
        let mut answers = out.try_clone()?;
        scope.spawn(move || {
            let mut a = [0; 28];
            while answers.read_exact(&mut a).is_ok() {
                if a[24..] == PRIORITY.to_le_bytes() {
                    s.registered.store(true, Relaxed);
                }
            }
            hung_up.store(true, Relaxed);
        });
        let mut done = Ok(());
        while done.is_ok() && !hung_up.load(Relaxed) && !s.ends.load(Relaxed) {
            let start = Instant::now();
            if !s.registered.load(Relaxed) {
                done = out.write_all(&hello());
            } else if !s.paused.load(Relaxed) {
                done = out.write_all(&picture(*s.halves.lock().unwrap()));
                s.pictures.fetch_add(1, Relaxed);
            }
            std::thread::sleep(Duration::from_millis(33).saturating_sub(start.elapsed()));
        }
        let _ = out.shutdown(std::net::Shutdown::Both);
        done
    })
}

// ─── Messages ─────────────────────────────────────────────────────
/// A flatbuffer table of 4-byte fields behind its vtable; returns the positions of the table and of
/// its first field.
fn table(b: &mut Vec<u8>, fields: &[u32]) -> (usize, usize) {
    let n = fields.len() as u16;
    b.resize(b.len().next_multiple_of(4), 0);
    let list = b.len();
    b.extend((4 + 2 * n).to_le_bytes());
    b.extend((4 + 4 * n).to_le_bytes());
    (0..n).for_each(|i| b.extend((4 + 4 * i).to_le_bytes()));
    b.resize(b.len().next_multiple_of(4), 0);
    let at = b.len();
    b.extend(((at - list) as u32).to_le_bytes());
    fields.iter().for_each(|f| b.extend(f.to_le_bytes()));
    (at, at + 4)
}

/// Writes the offset from field `at` to `to`.
fn point(b: &mut [u8], at: usize, to: usize) {
    b[at..at + 4].copy_from_slice(&((to - at) as u32).to_le_bytes());
}

/// A request of command `kind`, and the position of the field for the command's table.
fn request(kind: u32) -> (Vec<u8>, usize) {
    let mut b = vec![0; 4];
    let (at, first) = table(&mut b, &[kind, 0]);
    point(&mut b, 0, at);
    (b, first + 4)
}

fn bytes(b: &mut Vec<u8>, field: usize, data: &[u8]) {
    let to = b.len();
    point(b, field, to);
    b.extend((data.len() as u32).to_le_bytes());
    b.extend(data);
}

fn framed(b: Vec<u8>) -> Vec<u8> {
    [&(b.len() as u32).to_be_bytes()[..], &b].concat()
}

fn hello() -> Vec<u8> {
    let (mut b, field) = request(4);
    let (at, origin) = table(&mut b, &[0, PRIORITY as u32]);
    point(&mut b, field, at);
    bytes(&mut b, origin, b"webos\0");
    framed(b)
}

fn picture(halves: [[u8; 3]; 2]) -> Vec<u8> {
    let (w, h) = SIZE;
    let px: Vec<u8> = (0..w * h).flat_map(|i| halves[i % w * 2 / w]).collect();
    let (mut b, field) = request(2);
    let (at, kind) = table(&mut b, &[1, 0, u32::MAX]);
    point(&mut b, field, at);
    let (at, data) = table(&mut b, &[0, w as u32, h as u32]);
    point(&mut b, kind + 4, at);
    bytes(&mut b, data, &px);
    framed(b)
}
