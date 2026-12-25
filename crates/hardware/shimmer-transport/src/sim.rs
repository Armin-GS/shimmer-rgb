//! HID devices that exist only in the world file (`shimmer_platform::sim`). Each collection in its
//! `devices` list can be opened; every report it is sent goes to `sent/<collection>.log`, and
//! it answers as its entry says:
//!
//! - `answers`: pairs of hex texts, the start of a report sent and the reply to it. Without a
//!   pair that fits, an input reply repeats the report sent and a feature reply is zeros.
//! - `reports`: its feature reports as [report ID, bytes with the ID].
//! - `fault`: "crash" (a write ends the program), "refuse" (writes fail), "silent" (never answers), "short" and "garbage" (wrong
//!   answers), "slow" (each write takes `slow_ms`), "locked" (cannot be opened). A collection
//!   taken off the list is unplugged: its open handles fail.

use crate::{Hid, HidInfo};
use serde_json::Value;
use shimmer_platform::sim;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, ErrorKind, Write};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Input reports Windows keeps for a program that does not read them.
const KEPT: usize = 32;
/// A log past this size is started again, the last one kept beside it.
const MAX_LOG: u64 = 8 << 20;

fn info(d: &Value) -> HidInfo {
    let n = |key: &str| d[key].as_i64().unwrap_or(0);
    let text = |key: &str| d[key].as_str().unwrap_or_default().to_string();
    HidInfo {
        vid: n("vid") as u16,
        pid: n("pid") as u16,
        usage_page: n("usage_page") as u16,
        usage: n("usage") as u16,
        interface: n("interface") as i32,
        maker: text("maker"),
        product: text("product"),
    }
}

/// The entries of the world's device list.
fn each<T>(mut f: impl FnMut(&Value, HidInfo) -> Option<T>) -> Option<T> {
    let w = sim::world();
    let all = w["devices"].as_array().map_or(&[][..], |d| d);
    all.iter().find_map(|d| f(d, info(d)))
}

pub fn hid_list() -> io::Result<Vec<HidInfo>> {
    let mut all = Vec::new();
    each(|_, i| {
        all.push(i);
        None::<()>
    });
    Ok(all)
}

/// Opens the first collection `fits` takes.
fn open(fits: impl Fn(&Value, &HidInfo) -> bool) -> io::Result<HidPort> {
    let (at, locked) = each(|d, i| fits(d, &i).then(|| (i, d["fault"] == "locked")))
        .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "no matching HID interface"))?;
    if locked {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "hid_open: access denied",
        ));
    }
    HidPort::new(at)
}

pub fn open_hid(vid: u16, pids: &[u16], usage_page: u16, usage: u16) -> io::Result<(HidPort, u16)> {
    open(|_, i| {
        i.vid == vid && pids.contains(&i.pid) && (i.usage_page, i.usage) == (usage_page, usage)
    })
    .map(|p| (p.at.pid, p))
    .map(|(pid, p)| (p, pid))
}

pub fn open_hid_interface(
    vid: u16,
    pids: &[u16],
    interface: i32,
    usage_page: u16,
) -> io::Result<(HidPort, u16)> {
    open(|_, i| {
        i.vid == vid
            && pids.contains(&i.pid)
            && (i.interface, i.usage_page) == (interface, usage_page)
    })
    .map(|p| (p.at.pid, p))
    .map(|(pid, p)| (p, pid))
}

pub fn open_hid_match(
    vid: u16,
    pid: u16,
    interface: Option<i32>,
    usage_page: Option<u16>,
    usage: Option<u16>,
) -> io::Result<HidPort> {
    open(|_, d| {
        (d.vid, d.pid) == (vid, pid)
            && interface.is_none_or(|i| d.interface == i)
            && usage_page.is_none_or(|u| d.usage_page == u)
            && usage.is_none_or(|u| d.usage == u)
    })
}

pub fn open_hid_feature(
    vid: u16,
    pid: u16,
    usage_page: Option<u16>,
    id: u8,
    min: usize,
    max: usize,
) -> io::Result<(HidPort, usize)> {
    let port = open(|d, i| {
        (i.vid, i.pid) == (vid, pid)
            && usage_page.is_none_or(|u| i.usage_page == u)
            && reports(d)
                .iter()
                .any(|r| r.0 == id && (min..=max).contains(&r.1))
    })?;
    let longest = port.feature_reports()?.iter().map(|r| r.1).max();
    Ok((port, longest.unwrap_or(min)))
}

fn reports(d: &Value) -> Vec<(u8, usize)> {
    let all = d["reports"].as_array().into_iter().flatten();
    all.map(|r| {
        (
            r[0].as_u64().unwrap_or(0) as u8,
            r[1].as_u64().unwrap_or(0) as usize,
        )
    })
    .collect()
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len() / 2)
        .filter_map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok())
        .collect()
}

/// An open simulated collection.
pub struct HidPort {
    at: HidInfo,
    path: std::path::PathBuf,
    log: Option<File>,
    /// The last report sent, for feature replies.
    last: Vec<u8>,
    inbox: VecDeque<Vec<u8>>,
}

impl HidPort {
    fn new(at: HidInfo) -> io::Result<Self> {
        let dir = sim::dir().join("sent");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!(
            "{:04x}-{:04x}-{}-{:04x}-{:04x}.log",
            at.vid, at.pid, at.interface, at.usage_page, at.usage
        ));
        let mut port = Self {
            at,
            path,
            log: None,
            last: Vec::new(),
            inbox: VecDeque::new(),
        };
        port.note("open", &[]);
        Ok(port)
    }

    pub fn feature_reports(&self) -> io::Result<Vec<(u8, usize)>> {
        self.with(reports)
    }

    /// Reads from this collection's entry; fails once it is off the list.
    fn with<T>(&self, f: impl FnOnce(&Value) -> T) -> io::Result<T> {
        let mut f = Some(f);
        each(|d, i| (i == self.at).then(|| f.take().map(|f| f(d)))?)
            .ok_or_else(|| io::Error::from_raw_os_error(1167)) // ERROR_DEVICE_NOT_CONNECTED
    }

    fn fault(&self) -> io::Result<String> {
        self.with(|d| d["fault"].as_str().unwrap_or_default().to_string())
    }

    /// Adds a line to the log: milliseconds since the program's first line, `what` and the bytes.
    fn note(&mut self, what: &str, report: &[u8]) {
        static START: OnceLock<Instant> = OnceLock::new();
        if sim::world()["record"] == false {
            return;
        }
        let ms = START.get_or_init(Instant::now).elapsed().as_millis();
        if self.log.is_none() {
            let open = File::options().create(true).append(true).open(&self.path);
            self.log = open.ok();
        }
        let Some(log) = &mut self.log else { return };
        let _ = log.write_all(format!("{ms} {what} {}\n", hex(report)).as_bytes());
        if log.metadata().is_ok_and(|m| m.len() > MAX_LOG) {
            self.log = None;
            let _ = std::fs::rename(&self.path, self.path.with_extension("old"));
        }
    }

    /// Takes a report as the device does, and keeps its input reply.
    fn take(&mut self, what: &str, report: &[u8]) -> io::Result<()> {
        match self.fault()?.as_str() {
            "crash" => std::process::abort(), // as a driver that takes the program down
            "refuse" => return Err(io::Error::from_raw_os_error(31)), // ERROR_GEN_FAILURE
            "slow" => {
                let ms = self.with(|d| d["slow_ms"].as_u64().unwrap_or(500))?;
                std::thread::sleep(Duration::from_millis(ms));
            }
            _ => {}
        }
        self.note(what, report);
        self.last = report.to_vec();
        if what == "out" {
            let reply = self.answer(report)?.unwrap_or_else(|| report.to_vec());
            if self.inbox.len() == KEPT {
                self.inbox.pop_front();
            }
            self.inbox.push_back(reply);
        }
        Ok(())
    }

    /// The entry's answer to a report that starts as `sent` does.
    fn answer(&self, sent: &[u8]) -> io::Result<Option<Vec<u8>>> {
        self.with(|d| {
            let all = d["answers"].as_array().into_iter().flatten();
            all.filter_map(|a| Some((bytes(a[0].as_str()?), a[1].as_str()?)))
                .find(|(to, _)| sent.starts_with(to))
                .map(|(_, reply)| bytes(reply))
        })
    }

    /// Puts `reply` in `report` as the entry's fault lets it; returns the length read.
    fn give(&mut self, mut reply: Vec<u8>, report: &mut [u8]) -> io::Result<usize> {
        match self.fault()?.as_str() {
            "silent" => return Ok(0),
            "short" => reply.truncate(3),
            "garbage" => {
                let seed = reply.len() as u8;
                for (i, b) in reply.iter_mut().enumerate().skip(1) {
                    *b = (i as u8).wrapping_mul(167).wrapping_add(seed);
                }
            }
            _ => {}
        }
        let n = reply.len().min(report.len());
        report[..n].copy_from_slice(&reply[..n]);
        Ok(n)
    }
}

impl Hid for HidPort {
    fn send_feature(&mut self, report: &[u8]) -> io::Result<()> {
        self.take("feature", report)
    }

    fn get_feature(&mut self, report: &mut [u8]) -> io::Result<usize> {
        let id = report[0];
        if self.fault()? == "silent" {
            return Err(io::Error::from_raw_os_error(31));
        }
        // the reply to the report sent before, else to the plain request, else zeros
        let last = self.answer(&self.last)?.filter(|r| r.first() == Some(&id));
        let reply = match last {
            Some(r) => r,
            None => {
                let known = self.feature_reports()?.iter().find(|r| r.0 == id).copied();
                let mut r = self.answer(&[id])?.unwrap_or_else(|| vec![id]);
                r.resize(known.map_or(report.len(), |k| k.1), 0);
                r
            }
        };
        self.give(reply, report)
    }

    fn write(&mut self, report: &[u8]) -> io::Result<()> {
        self.take("out", report)
    }

    fn read(&mut self, report: &mut [u8], timeout_ms: i32) -> io::Result<usize> {
        let silent = self.fault()? == "silent";
        match self.inbox.pop_front().filter(|_| !silent) {
            Some(r) => self.give(r, report),
            None => {
                std::thread::sleep(Duration::from_millis(timeout_ms.max(0) as u64));
                Ok(0)
            }
        }
    }

    fn get_input(&mut self, report: &mut [u8]) -> io::Result<usize> {
        let mut reply = self.answer(&[report[0]])?.unwrap_or_default();
        reply.resize(report.len(), 0);
        reply[0] = report[0];
        self.give(reply, report)
    }
}
