//! Smart lights on the local network, each driven the way its maker's own app or published
//! interface drives it (`docs/hardware/network-lights.md`). `find` looks for them; `open` gives a
//! `Lamp`, which shows colours at its own pace and goes back to what it showed before.
//!
//! An address is the maker's prefix, the host (with a port where it differs from the maker's) and,
//! after a slash, what else the driver has to know: "govee:192.168.1.20/one".

mod elgato;
pub mod find;
mod govee;
mod hue;
mod kasa;
mod lifx;
mod nanoleaf;
mod wiz;

pub use hue::pair as pair_hue;
pub use nanoleaf::pair as pair_nanoleaf;

use std::io;
use std::time::Duration;

pub type Rgb = [u8; 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maker {
    Govee,
    Nanoleaf,
    Hue,
    Lifx,
    Wiz,
    Elgato,
    Kasa,
}

impl Maker {
    pub const ALL: [Maker; 7] = [
        Maker::Govee,
        Maker::Nanoleaf,
        Maker::Hue,
        Maker::Lifx,
        Maker::Wiz,
        Maker::Elgato,
        Maker::Kasa,
    ];

    /// What its addresses start with.
    pub fn prefix(self) -> &'static str {
        match self {
            Maker::Govee => "govee:",
            Maker::Nanoleaf => "nanoleaf:",
            Maker::Hue => "hue:",
            Maker::Lifx => "lifx:",
            Maker::Wiz => "wiz:",
            Maker::Elgato => "elgato:",
            Maker::Kasa => "kasa:",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Maker::Govee => "Govee",
            Maker::Nanoleaf => "Nanoleaf",
            Maker::Hue => "Philips Hue",
            Maker::Lifx => "LIFX",
            Maker::Wiz => "WiZ",
            Maker::Elgato => "Elgato",
            Maker::Kasa => "TP-Link Kasa",
        }
    }

    /// The maker of the light at `address`; none for a WLED light or another output.
    pub fn of(address: &str) -> Option<Maker> {
        (Maker::ALL.into_iter()).find(|m| address.starts_with(m.prefix()))
    }

    /// Whether the light gives a key only after a button on it is pressed.
    pub fn pairs(self) -> bool {
        matches!(self, Maker::Nanoleaf | Maker::Hue)
    }
}

/// The parts of an address.
#[derive(Clone, Debug, PartialEq)]
pub struct At {
    pub maker: Maker,
    pub host: String,
    pub port: Option<u16>,
    pub rest: String,
}

pub fn at(address: &str) -> Option<At> {
    let maker = Maker::of(address)?;
    let a = &address[maker.prefix().len()..];
    let (a, rest) = a.split_once('/').unwrap_or((a, ""));
    let (host, port) = match a.split_once(':') {
        Some((h, p)) => (h, Some(p.parse().ok()?)),
        None => (a, None),
    };
    (!host.is_empty()).then(|| At {
        maker,
        host: host.into(),
        port,
        rest: rest.into(),
    })
}

/// What a light's key is kept under: its address without what follows the slash.
pub fn key_name(address: &str) -> &str {
    address.split('/').next().unwrap_or_default()
}

/// A light that is connected and ready.
pub trait Lamp: Send {
    /// Shows `colours`, one per LED; false while part of it is still to be sent, for the next call.
    fn show(&mut self, colours: &[Rgb]) -> io::Result<bool>;

    /// The least time between two calls of `show`.
    fn gap(&self) -> Duration;

    /// Makes sure the light takes colours from here, called every `UPKEEP` whatever is shown: its
    /// own app or schedule may have taken it over, or its power was cut. Whether it is on, so the
    /// colours are sent again; one switched off elsewhere is left off until it is on again.
    fn check(&mut self) -> io::Result<bool>;

    /// Back to what it showed before; one that cannot tell is turned off.
    fn restore(&mut self);
}

/// How often `Lamp::check` is called.
pub const UPKEEP: Duration = Duration::from_secs(5);

/// Connects to the light at `address`, with its key where its maker asks for one. Turns it on.
pub fn open(address: &str, key: &str) -> io::Result<Box<dyn Lamp>> {
    let at = at(address).ok_or(io::ErrorKind::InvalidInput)?;
    Ok(match at.maker {
        Maker::Govee => Box::new(govee::Light::open(&at)?),
        Maker::Nanoleaf => Box::new(nanoleaf::Panels::open(&at, key)?),
        Maker::Hue => Box::new(hue::Bridge::open(&at, key)?),
        Maker::Lifx => Box::new(lifx::Light::open(&at)?),
        Maker::Wiz => Box::new(wiz::Bulb::open(&at)?),
        Maker::Elgato => Box::new(elgato::Light::open(&at)?),
        Maker::Kasa => Box::new(kasa::Bulb::open(&at)?),
    })
}

/// How long a light may take to answer.
const WAIT: Duration = Duration::from_millis(1500);

/// A socket that talks to one light only.
fn udp(host: &str, port: u16) -> io::Result<std::net::UdpSocket> {
    let from = if cfg!(feature = "sim") {
        "127.0.0.1"
    } else {
        "0.0.0.0"
    };
    let s = std::net::UdpSocket::bind((from, 0))?;
    s.connect((host, port))?;
    s.set_read_timeout(Some(Duration::from_millis(500)))?;
    Ok(s)
}

/// Sends `question` up to three times until `read` makes something of an answer.
fn asked<T>(
    s: &std::net::UdpSocket,
    question: &[u8],
    read: impl Fn(&[u8]) -> Option<T>,
) -> io::Result<T> {
    let mut p = [0; 2048];
    for _ in 0..3 {
        s.send(question)?;
        let until = std::time::Instant::now() + Duration::from_millis(500);
        while std::time::Instant::now() < until {
            match s.recv(&mut p) {
                Ok(n) => {
                    if let Some(t) = read(&p[..n]) {
                        return Ok(t);
                    }
                }
                Err(_) => break, // nothing within the read timeout
            }
        }
    }
    Err(io::ErrorKind::TimedOut.into())
}

fn json(body: &[u8]) -> io::Result<serde_json::Value> {
    serde_json::from_slice(body).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// The one colour of a light that shows a single one: the mean of its LEDs.
fn one(colours: &[Rgb]) -> Rgb {
    let n = colours.len().max(1) as u32;
    let sum = |c: usize| colours.iter().map(|p| u32::from(p[c])).sum::<u32>();
    [0, 1, 2].map(|c| (sum(c) / n) as u8)
}

/// Hue in degrees, saturation and brightness 0 to 1.
fn hsv(c: Rgb) -> (f32, f32, f32) {
    let [r, g, b] = c.map(|v| f32::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, if max > 0.0 { d / max } else { 0.0 }, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_names_the_maker_the_host_and_the_rest() {
        let a = at("lifx:192.168.1.7:56700/d073d5010203").unwrap();
        assert_eq!((a.maker, a.port), (Maker::Lifx, Some(56700)));
        assert_eq!(
            (a.host.as_str(), a.rest.as_str()),
            ("192.168.1.7", "d073d5010203")
        );
        assert_eq!(at("hue:bridge.local").unwrap().port, None);
        assert_eq!(key_name("hue:10.0.0.2/1,2"), "hue:10.0.0.2");
        for no in [
            "wled-desk.local",
            "192.168.1.20",
            "usb:1234:5678",
            "wiz:",
            "wiz:a:b",
        ] {
            assert_eq!(at(no), None, "{no}");
        }
    }

    #[test]
    fn colours_turn_into_hue_saturation_and_brightness() {
        assert_eq!(hsv([255, 0, 0]), (0.0, 1.0, 1.0));
        assert_eq!(hsv([0, 0, 255]), (240.0, 1.0, 1.0));
        assert_eq!(hsv([0, 0, 0]), (0.0, 0.0, 0.0));
        let (h, s, v) = hsv([255, 0, 128]);
        assert!((h - 329.9).abs() < 0.2 && s == 1.0 && v == 1.0, "{h}");
        assert_eq!(one(&[[200, 0, 10], [100, 0, 20]]), [150, 0, 15]);
    }
}
