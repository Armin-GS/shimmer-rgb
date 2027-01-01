//! A picture sent to this PC over the local network (Hyperion's flatbuffer protocol), averaged into
//! the grid the Screen effect reads (`set_remote`). The ports are open only while an effect asks for
//! it, and only local addresses are answered.
//!
//! A message is its length (u32, big endian) and a flatbuffer. A sender registers with a priority,
//! sends pictures once an answer repeats it, and hangs up after a second without an answer. Whether
//! the picture is HDR comes as a JSON post to `MODE_PORT`.

use crate::screen::{CELLS, Cells, Film, average_at};
use shimmer_effects::{SCREEN, set_remote, to_light};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::E_FAIL;

/// The port for pictures, and the one for whether they are HDR.
pub const PORT: u16 = if cfg!(feature = "sim") { 39400 } else { 19400 };
pub const MODE_PORT: u16 = if cfg!(feature = "sim") { 38090 } else { 8090 };

/// The largest message read: a picture of 1920 x 1080.
const MOST: usize = 1920 * 1080 * 3 + 1024;
/// The longest wait for a picture.
const GAP: Duration = Duration::from_millis(33);
/// How long the last picture stands without another.
const HOLD: Duration = Duration::from_secs(3);
/// An answer goes out at least this often.
const ANSWER: Duration = Duration::from_millis(400);

static LEASE: crate::Lease = crate::Lease::new(crate::REMOTE);

/// Keeps the ports open for about the next second.
pub fn want() {
    LEASE.want("remote-picture", || {
        crate::serve("The picture sent to this PC", &LEASE, capture, || {
            set_remote(&[[0; 3]; CELLS])
        })
    });
}

/// What the sender last said of its picture, and the user's choice (`read_as_hdr`).
static SAYS_HDR: AtomicBool = AtomicBool::new(false);
static CHOICE: AtomicU8 = AtomicU8::new(0);

/// Whether the picture is read as HDR: 0 as its sender says, 1 always, 2 never.
pub fn read_as_hdr(choice: u8) {
    CHOICE.store(choice, Relaxed);
}

fn hdr() -> bool {
    match CHOICE.load(Relaxed) {
        0 => SAYS_HDR.load(Relaxed),
        c => c == 1,
    }
}

/// This PC's address on the local network, as a sender reaches it, and the port; empty without one.
pub fn address() -> (String, u16) {
    #[cfg(feature = "sim")]
    return ("192.168.1.20".into(), PORT);
    // the address of the default route; connecting a UDP socket sends nothing
    let ip = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|s| s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).map(|()| s))
        .and_then(|s| s.local_addr());
    let ip = ip.ok().filter(|a| !a.ip().is_unspecified());
    (ip.map_or(String::new(), |a| a.ip().to_string()), PORT)
}

/// Receives pictures until no frame asked for a second.
fn capture() -> windows::core::Result<()> {
    let open = |port| {
        let l = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))?;
        l.set_nonblocking(true).map(|()| l)
    };
    let pictures =
        open(PORT).map_err(|e| windows::core::Error::new(E_FAIL, format!("port {PORT}: {e}")))?;
    // optional: without it `read_as_hdr` decides
    let modes = open(MODE_PORT).ok();
    let (mut cells, mut shown) = ([[0u32; 4]; CELLS], [[0u8; 3]; CELLS]);
    let (mut asked, mut seen) = (Instant::now(), None::<Instant>);
    let mut film = Film::new(asked);
    let mut sender = None::<Sender>;
    while asked.elapsed() < Duration::from_secs(1) {
        if LEASE.asked() {
            asked = Instant::now();
        }
        // the newest sender wins
        if let Some(s) = caller(&pictures) {
            sender = Sender::new(s).ok();
        }
        if let Some(said) = modes.as_ref().and_then(caller).and_then(mode) {
            SAYS_HDR.store(said, Relaxed);
        }
        match sender.as_mut().map(|t| t.listen(&mut cells)) {
            None => std::thread::sleep(GAP),
            Some(Ok(false)) => {}
            Some(Ok(true)) => seen = Some(Instant::now()),
            Some(Err(_)) => sender = None,
        }
        if seen.is_some_and(|t| t.elapsed() > HOLD) {
            (seen, cells) = (None, [[0; 4]; CELLS]);
        }
        if sender.is_some() {
            crate::ask(crate::REMOTE_CONNECTED | if hdr() { crate::REMOTE_HDR } else { 0 });
        }
        film.ease(&cells, &mut shown, Instant::now());
        set_remote(&shown);
    }
    set_remote(&[[0; 3]; CELLS]);
    Ok(())
}

/// The next connection waiting, if it comes from the local network.
fn caller(l: &TcpListener) -> Option<TcpStream> {
    let (s, from) = l.accept().ok()?;
    let IpAddr::V4(ip) = from.ip() else {
        return None;
    };
    (ip.is_private() || ip.is_link_local() || ip.is_loopback()).then_some(s)
}

/// A sender connected, and its message as far as it came.
struct Sender {
    stream: TcpStream,
    message: Vec<u8>,
    got: usize,
    answered: Instant,
}

impl Sender {
    fn new(stream: TcpStream) -> io::Result<Self> {
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(GAP))?;
        stream.set_write_timeout(Some(Duration::from_secs(1)))?;
        stream.set_nodelay(true)?;
        Ok(Self {
            stream,
            message: vec![0; 4],
            got: 0,
            answered: Instant::now(),
        })
    }

    /// Reads on for about `GAP` or until a message is whole; whether it was a picture (now in
    /// `cells`). Fails when the sender hung up or sent something else.
    fn listen(&mut self, cells: &mut Cells) -> io::Result<bool> {
        let start = Instant::now();
        while start.elapsed() < GAP {
            let whole = match self.got {
                0..4 => 4,
                _ => 4 + u32::from_be_bytes(*self.message.first_chunk().unwrap()) as usize,
            };
            if whole > MOST {
                return Err(ErrorKind::InvalidData.into());
            }
            if self.message.len() < whole {
                self.message.resize(whole, 0);
            }
            if self.got == whole && whole > 4 {
                self.got = 0;
                let said = Said::read(&self.message[4..whole]).ok_or(ErrorKind::InvalidData)?;
                let (picture, priority) = match said {
                    Said::Hello(priority) => (false, priority),
                    Said::Picture(p) => {
                        p.average(hdr(), cells).ok_or(ErrorKind::InvalidData)?;
                        (true, -1)
                    }
                    Said::Other => (false, -1),
                };
                self.answer(priority)?;
                return Ok(picture);
            }
            match self.stream.read(&mut self.message[self.got..whole]) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.got += n,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
                Err(e) => return Err(e),
            }
        }
        if self.answered.elapsed() > ANSWER {
            self.answer(-1)?;
        }
        Ok(false)
    }

    /// Answers that all is well, with the priority it registered (-1: none).
    fn answer(&mut self, priority: i32) -> io::Result<()> {
        self.answered = Instant::now();
        self.stream.write_all(&answer(priority))
    }
}

/// An answer's bytes: a table whose third field is `priority`, the first two (an error, the video
/// mode) left out.
fn answer(priority: i32) -> [u8; 28] {
    let mut a = [0; 28];
    a[3] = 24; // the length
    a[4] = 16; // where the table is, from here on
    a[8..18].copy_from_slice(&[10, 0, 8, 0, 0, 0, 0, 0, 4, 0]); // its fields
    a[20] = 12; // how far before the table they are
    a[24..].copy_from_slice(&priority.to_le_bytes());
    a
}

/// A message from a sender.
enum Said<'a> {
    Hello(i32),
    Picture(Picture<'a>),
    Other,
}

impl<'a> Said<'a> {
    fn read(message: &'a [u8]) -> Option<Self> {
        let request = Table(message, number(message, 0)? as usize);
        let what = request.table(1)?;
        Some(match request.byte(0)? {
            4 => Said::Hello(what.int(1).unwrap_or(0)),
            2 => {
                let p = what.table(1)?;
                let at = |i| usize::try_from(p.int(i)?).ok().filter(|n| *n > 0);
                Said::Picture(match what.byte(0)? {
                    1 => Picture {
                        size: (at(1)?, at(2)?),
                        first: p.bytes(0)?,
                        second: None,
                    },
                    2 => Picture {
                        size: (at(2)?, at(3)?),
                        first: p.bytes(0)?,
                        second: Some((p.bytes(1)?, at(4).or(at(2))?, at(5).or(at(2))?)),
                    },
                    _ => return None,
                })
            }
            _ => Said::Other,
        })
    }
}

/// A flatbuffer and where in it a table is.
struct Table<'a>(&'a [u8], usize);

fn number(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..)?.first_chunk().map(|n| u32::from_le_bytes(*n))
}

impl<'a> Table<'a> {
    /// Where field `n` is; none when it was left out.
    fn field(&self, n: usize) -> Option<usize> {
        let back = number(self.0, self.1)? as i32;
        let list = usize::try_from(self.1 as i64 - i64::from(back)).ok()?;
        let short = |at: usize| {
            let b = self.0.get(at..)?.first_chunk()?;
            Some(usize::from(u16::from_le_bytes(*b)))
        };
        let at = 4 + 2 * n;
        (at + 2 <= short(list)?)
            .then(|| short(list + at))?
            .filter(|&o| o != 0)
            .map(|o| self.1 + o)
    }

    fn byte(&self, n: usize) -> Option<u8> {
        self.0.get(self.field(n)?).copied()
    }

    fn int(&self, n: usize) -> Option<i32> {
        Some(number(self.0, self.field(n)?)? as i32)
    }

    fn table(&self, n: usize) -> Option<Table<'a>> {
        let at = self.field(n)?;
        Some(Table(self.0, at + number(self.0, at)? as usize))
    }

    fn bytes(&self, n: usize) -> Option<&'a [u8]> {
        let Table(_, at) = self.table(n)?;
        self.0.get(at + 4..)?.get(..number(self.0, at)? as usize)
    }
}

/// A picture: red, green and blue for each pixel, or (`second`, with the bytes a row of both)
/// brightness, and colour for every two by two pixels (NV12).
struct Picture<'a> {
    size: (usize, usize),
    first: &'a [u8],
    second: Option<(&'a [u8], usize, usize)>,
}

impl Picture<'_> {
    /// Averages it into the grid; none when it is shorter than its size says.
    fn average(&self, hdr: bool, cells: &mut Cells) -> Option<()> {
        let (w, h) = self.size;
        let needs = |row: usize, rows: usize| row.checked_mul(rows);
        let fits = match self.second {
            None => needs(w.checked_mul(3)?, h)? <= self.first.len(),
            Some((second, row, row2)) => {
                row.min(row2) >= w.next_multiple_of(2)
                    && needs(row, h)? <= self.first.len()
                    && needs(row2, h.div_ceil(2))? <= second.len()
            }
        };
        if !fits {
            return None;
        }
        // about eight pixels across a cell are enough of a large picture
        let step = (w / (SCREEN.0 * 8)).max(1);
        let light = |c: [u8; 3]| if hdr { light_hdr(c) } else { c.map(to_light) };
        average_at((w.div_ceil(step), h.div_ceil(step)), cells, |x, y| {
            let (x, y) = (x * step, y * step);
            light(match self.second {
                None => *self.first[(y * w + x) * 3..].first_chunk().unwrap(),
                Some((second, row, row2)) => {
                    let uv = y / 2 * row2 + x / 2 * 2;
                    colour([self.first[y * row + x], second[uv], second[uv + 1]])
                }
            })
        });
        Some(())
    }
}

/// The colour of a brightness (16 to 235) and two colour differences (around 128), BT.601.
fn colour([y, u, v]: [u8; 3]) -> [u8; 3] {
    let [y, u, v] = [(y, 16.0), (u, 128.0), (v, 128.0)].map(|(c, zero)| f32::from(c) - zero);
    let y = 1.164 * y;
    [y + 1.596 * v, y - 0.392 * u - 0.813 * v, y + 2.017 * u].map(|c| c.round() as u8)
}

/// The light of an HDR colour (PQ, BT.2020) in BT.709 red, green and blue, 1 at 203 nits; negative
/// parts are 0.
fn light_hdr(c: [u8; 3]) -> [f32; 3] {
    static PQ: LazyLock<[f32; 256]> = LazyLock::new(|| {
        std::array::from_fn(|v| {
            let e = (v as f32 / 255.0).powf(1.0 / 78.84375);
            let part = (e - 0.8359375).max(0.0) / (18.8515625 - 18.6875 * e);
            part.powf(1.0 / 0.159_301_76) * 10_000.0 / 203.0
        })
    });
    let [r, g, b] = c.map(|v| PQ[usize::from(v)]);
    [
        1.6605 * r - 0.5876 * g - 0.0728 * b,
        -0.1246 * r + 1.1329 * g - 0.0083 * b,
        -0.0182 * r - 0.1006 * g + 1.1187 * b,
    ]
    .map(|v| v.max(0.0))
}

/// Answers a JSON post: `sysinfo` with a server that takes HDR, `videomodehdr` with success. Gives
/// whether the colour table the latter names is for HDR.
fn mode(mut s: TcpStream) -> Option<bool> {
    let body = crate::game::read_post(&mut s).ok()??;
    let said: serde_json::Value = serde_json::from_slice(&body).ok()?;
    let (info, hdr) = match said["command"].as_str()? {
        "sysinfo" => (serde_json::json!({ "hyperhdr": {} }), None),
        "videomodehdr" => {
            let hdr = match said["flatbuffers_user_lut_filename"].as_str() {
                Some(table) => table.contains("_hdr") || table.contains("_dv"),
                None => said["HDR"].as_i64()? != 0,
            };
            (serde_json::json!({}), Some(hdr))
        }
        _ => return None,
    };
    let answer = serde_json::json!({ "command": said["command"], "info": info, "success": true });
    let answer = answer.to_string();
    let _ = write!(
        s,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
        answer.len()
    );
    hdr
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field of a made-up table: a number, one byte, or the place of bytes or another table.
    enum Field<'a> {
        Byte(u8),
        Int(i32),
        Bytes(&'a [u8]),
        Table(Vec<Field<'a>>),
    }

    /// Appends a table with its list of fields after it; where it starts.
    fn table(out: &mut Vec<u8>, fields: &[Field]) -> usize {
        let at = out.len();
        out.resize(at + 4 + 4 * fields.len(), 0);
        let list = out.len();
        out.extend((4 + 2 * fields.len() as u16).to_le_bytes());
        out.extend((4 + 4 * fields.len() as u16).to_le_bytes());
        (0..fields.len()).for_each(|i| out.extend((4 + 4 * i as u16).to_le_bytes()));
        out[at..at + 4].copy_from_slice(&(at as i32 - list as i32).to_le_bytes());
        for (i, f) in fields.iter().enumerate() {
            let here = at + 4 + 4 * i;
            let v = match f {
                Field::Byte(b) => u32::from(*b),
                Field::Int(n) => *n as u32,
                Field::Bytes(b) => {
                    let to = out.len();
                    out.extend((b.len() as u32).to_le_bytes());
                    out.extend(*b);
                    (to - here) as u32
                }
                Field::Table(t) => (table(out, t) - here) as u32,
            };
            out[here..here + 4].copy_from_slice(&v.to_le_bytes());
        }
        at
    }

    fn message(fields: &[Field]) -> Vec<u8> {
        let mut out = vec![4, 0, 0, 0];
        table(&mut out, fields);
        out
    }

    fn hello(priority: i32) -> Vec<u8> {
        let who = vec![Field::Bytes(b"webos"), Field::Int(priority)];
        message(&[Field::Byte(4), Field::Table(who)])
    }

    fn picture(kind: u8, fields: Vec<Field>) -> Vec<u8> {
        let image = vec![Field::Byte(kind), Field::Table(fields), Field::Int(-1)];
        message(&[Field::Byte(2), Field::Table(image)])
    }

    /// The grid of a message that must be a picture.
    fn grid(message: &[u8], hdr: bool) -> Option<Cells> {
        let mut cells = [[0; 4]; CELLS];
        match Said::read(message)? {
            Said::Picture(p) => p.average(hdr, &mut cells).map(|()| cells),
            _ => None,
        }
    }

    #[test]
    fn a_picture_in_either_form_becomes_the_grid() {
        // left half red, right half blue
        let (w, h) = (192, 108);
        let rgb: Vec<u8> = (0..w * h)
            .flat_map(|i| [[255, 0, 0], [0, 0, 255]][i % w / (w / 2)])
            .collect();
        let size = |n: usize| Field::Int(n as i32);
        let m = picture(1, vec![Field::Bytes(&rgb), size(w), size(h)]);
        let cells = grid(&m, false).unwrap();
        assert_eq!(
            (cells[0], cells[CELLS - 1]),
            ([255, 0, 0, 1], [0, 0, 255, 1])
        );
        // the same as brightness and colour, rows padded
        let row = w + 16;
        let y: Vec<u8> = (0..row * h)
            .map(|i| [81, 41][(i % row / (w / 2)).min(1)])
            .collect();
        let uv: Vec<u8> = (0..row * h / 2)
            .map(|i| [[90, 240], [240, 110]][(i % row / (w / 2)).min(1)][i % 2])
            .collect();
        let rows = |y, uv| {
            let f = vec![Field::Bytes(y), Field::Bytes(uv), size(w), size(h)];
            picture(2, f.into_iter().chain([size(row), size(row)]).collect())
        };
        let cells = grid(&rows(&y, &uv), false).unwrap();
        let near = |c: [u32; 4], to: [u32; 3]| (0..3).all(|k| c[k].abs_diff(to[k]) <= 2);
        assert!(near(cells[0], [255, 0, 0]), "{:?}", cells[0]);
        assert!(
            near(cells[CELLS - 1], [0, 0, 255]),
            "{:?}",
            cells[CELLS - 1]
        );
        // shorter than its size says
        assert!(grid(&rows(&y[1..], &uv), false).is_none());
        assert!(grid(&rows(&y, &uv[1..]), false).is_none());
    }

    #[test]
    fn hdr_white_is_full_and_its_wide_red_is_red() {
        let one = |c: [u8; 3]| {
            let px = c.repeat(48 * 27);
            let m = picture(1, vec![Field::Bytes(&px), Field::Int(48), Field::Int(27)]);
            grid(&m, true).unwrap()[0]
        };
        // 203 nits is step 0.58 of 1
        assert_eq!(one([148; 3]), [255, 255, 255, 1]);
        assert_eq!(one([220; 3]), [255, 255, 255, 1], "brighter is still white");
        assert_eq!(one([0; 3]), [0, 0, 0, 1]);
        let [r, g, b, _] = one([148, 40, 40]);
        assert!(r == 255 && g < 30 && b < 30, "{r} {g} {b}");
    }

    #[test]
    fn a_damaged_message_is_refused_not_read_past_its_end() {
        let px = [200; 48 * 27 * 3];
        let m = picture(1, vec![Field::Bytes(&px), Field::Int(48), Field::Int(27)]);
        assert!(grid(&m, false).is_some());
        for end in 0..120 {
            assert!(grid(&m[..end], false).is_none());
        }
        for at in 0..120 {
            for v in [0, 1, 0x7F, 0x80, 0xFF] {
                let mut bad = m.clone();
                bad[at] = v;
                let _ = grid(&bad, false); // must not panic
                let _ = grid(&bad, true);
            }
        }
        assert!(Said::read(&[]).is_none());
    }

    #[test]
    fn a_sender_is_answered_with_its_priority_and_at_least_twice_a_second() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut c = TcpStream::connect(server.local_addr().unwrap()).unwrap();
        let mut sender = Sender::new(server.accept().unwrap().0).unwrap();
        let mut cells = [[0; 4]; CELLS];
        let send = |c: &mut TcpStream, m: &[u8]| {
            c.write_all(&(m.len() as u32).to_be_bytes()).unwrap();
            c.write_all(m).unwrap();
        };
        // an answer as the sender reads it: the priority it registered is the third field
        let heard = |c: &mut TcpStream| {
            let mut b = [0; 28];
            c.read_exact(&mut b).unwrap();
            assert_eq!(b[..4], 24u32.to_be_bytes());
            let t = Table(&b[4..], number(&b[4..], 0).unwrap() as usize);
            assert_eq!((t.int(0), t.int(1)), (None, None));
            t.int(2).unwrap()
        };
        send(&mut c, &hello(150));
        assert!(!sender.listen(&mut cells).unwrap());
        assert_eq!(heard(&mut c), 150);
        // a picture in two parts
        let px = [200; 48 * 27 * 3];
        let m = picture(1, vec![Field::Bytes(&px), Field::Int(48), Field::Int(27)]);
        c.write_all(&(m.len() as u32).to_be_bytes()).unwrap();
        c.write_all(&m[..1000]).unwrap();
        assert!(!sender.listen(&mut cells).unwrap());
        c.write_all(&m[1000..]).unwrap();
        assert!(sender.listen(&mut cells).unwrap());
        assert_eq!((heard(&mut c), cells[0]), (-1, [200, 200, 200, 1]));
        // nothing more: it still hears from us, and the wait stays short
        let start = Instant::now();
        while sender.answered.elapsed() <= ANSWER - GAP {
            let wait = Instant::now();
            assert!(!sender.listen(&mut cells).unwrap());
            assert!(wait.elapsed() < GAP * 3, "{:?}", wait.elapsed());
        }
        while start.elapsed() < ANSWER * 2 && sender.answered < start {
            sender.listen(&mut cells).unwrap();
        }
        assert_eq!(heard(&mut c), -1);
        assert!(start.elapsed() < Duration::from_millis(900));
        // too long to be a picture
        c.write_all(&[0x7F, 0, 0, 0]).unwrap();
        assert!(sender.listen(&mut cells).is_err());
        drop(c);
    }

    #[test]
    fn the_kind_of_picture_is_asked_for_and_told() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap();
        let post = |body: &str| {
            let mut c = TcpStream::connect(at).unwrap();
            let head = "POST /json-rpc HTTP/1.1\r\nHost: pc\r\nContent-Length:";
            write!(c, "{head} {}\r\n\r\n{body}", body.len()).unwrap();
            let hdr = mode(server.accept().unwrap().0);
            let mut answer = String::new();
            let _ = c.read_to_string(&mut answer);
            (hdr, answer)
        };
        let (hdr, answer) = post(r#"{"command":"sysinfo"}"#);
        assert!(hdr.is_none() && answer.contains(r#""info":{"hyperhdr":{}}"#));
        assert!(answer.contains(r#""success":true"#));
        let table = |name: &str| {
            let body = format!(
                r#"{{"command":"videomodehdr","flatbuffers_user_lut_filename":"{name}","HDR":1}}"#
            );
            post(&body).0
        };
        assert_eq!(table("lut_lin_tables.3d"), Some(false));
        assert_eq!(table("lut_lin_tables_hdr.3d"), Some(true));
        assert_eq!(table("lut_lin_tables_dv.3d"), Some(true));
        assert_eq!(post(r#"{"command":"videomodehdr","HDR":0}"#).0, Some(false));
        assert_eq!(post("not json").0, None);
    }
}
