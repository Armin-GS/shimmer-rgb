//! TP-Link Kasa colour bulbs and light strips over their local interface: JSON on TCP port 9999,
//! each byte mixed with the one before. Newer Kasa and Tapo lights, which ask for the owner's
//! account, are not driven.

use super::{At, Lamp, Rgb, WAIT, hsv, json, one};
use serde_json::{Value, json as j};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

pub const PORT: u16 = 9999;
pub const ASK: &str = r#"{"system":{"get_sysinfo":{}}}"#;
/// Largest answer read.
const MOST: usize = 16 << 10;

pub fn mixed(text: &[u8]) -> Vec<u8> {
    let mut key = 0xAB;
    let mix = |b: &u8| {
        key ^= b;
        key
    };
    text.iter().map(mix).collect()
}

pub fn unmixed(bytes: &[u8]) -> Vec<u8> {
    let mut key = 0xAB;
    let unmix = |b: &u8| b ^ std::mem::replace(&mut key, *b);
    bytes.iter().map(unmix).collect()
}

/// What a light says of itself, when it takes colours: its name, and whether it is a strip.
pub fn about(info: &Value) -> Option<(String, bool)> {
    let i = &info["system"]["get_sysinfo"];
    let strip = i["model"].as_str()?.starts_with("KL4");
    (i["is_color"] == 1).then(|| (i["alias"].as_str().unwrap_or("Kasa light").into(), strip))
}

fn change(strip: bool, light: Value) -> Value {
    match strip {
        true => j!({"smartlife.iot.lightStrip": {"set_light_state": light}}),
        false => j!({"smartlife.iot.smartbulb.lightingservice": {"transition_light_state": light}}),
    }
}

fn state(c: Rgb, strip: bool) -> Value {
    let (h, s, v) = hsv(c);
    let time = if strip {
        "transition"
    } else {
        "transition_period"
    };
    let mut l = j!({"on_off": u8::from(v > 0.0), "mode": "normal"});
    l[time] = 150.into();
    if v > 0.0 {
        l["hue"] = (h.round() as u16 % 360).into();
        l["saturation"] = ((s * 100.0).round() as u8).into();
        l["brightness"] = ((v * 100.0).ceil() as u8).into();
        l["color_temp"] = 0.into();
    }
    change(strip, l)
}

fn ask(at: SocketAddr, text: &str) -> io::Result<Value> {
    let mut s = TcpStream::connect_timeout(&at, WAIT)?;
    s.set_read_timeout(Some(WAIT))?;
    s.set_write_timeout(Some(WAIT))?;
    let mut out = (text.len() as u32).to_be_bytes().to_vec();
    out.extend(mixed(text.as_bytes()));
    s.write_all(&out)?;
    let mut n = [0; 4];
    s.read_exact(&mut n)?;
    let mut answer = vec![0; (u32::from_be_bytes(n) as usize).min(MOST)];
    s.read_exact(&mut answer)?;
    json(&unmixed(&answer))
}

pub struct Bulb {
    at: SocketAddr,
    strip: bool,
    before: Value,
    sent: Value,
}

impl Bulb {
    pub fn open(at: &At) -> io::Result<Self> {
        let host = (at.host.as_str(), at.port.unwrap_or(PORT));
        let at = host
            .to_socket_addrs()?
            .next()
            .ok_or(io::ErrorKind::NotFound)?;
        let info = ask(at, ASK)?;
        let (_, strip) = about(&info).ok_or(io::ErrorKind::Unsupported)?;
        Ok(Self {
            at,
            strip,
            before: info["system"]["get_sysinfo"]["light_state"].clone(),
            sent: Value::Null,
        })
    }
}

/// The change that brings back `before`.
fn back(before: &Value, strip: bool) -> Value {
    let names = ["mode", "hue", "saturation", "color_temp", "brightness"];
    let mut l = j!({"on_off": before["on_off"]});
    if before["on_off"] == 1 {
        for n in names {
            l[n] = before[n].clone();
        }
    }
    change(strip, l)
}

impl Lamp for Bulb {
    fn show(&mut self, colours: &[Rgb]) -> io::Result<bool> {
        let s = state(one(colours), self.strip);
        if s != self.sent {
            ask(self.at, &s.to_string())?;
            self.sent = s;
        }
        Ok(true)
    }

    fn gap(&self) -> Duration {
        Duration::from_millis(250)
    }

    fn check(&mut self) -> io::Result<bool> {
        let now = ask(self.at, ASK)?;
        self.sent = Value::Null;
        Ok(now["system"]["get_sysinfo"]["light_state"]["on_off"] != 0)
    }

    fn restore(&mut self) {
        let _ = ask(self.at, &back(&self.before, self.strip).to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_mixed_and_a_colour_is_hue_and_shares() {
        assert_eq!(mixed(b"{\"")[..], [0xD0, 0xF2]);
        assert_eq!(unmixed(&mixed(ASK.as_bytes())), ASK.as_bytes());
        let s = state([0, 0, 255], false);
        assert_eq!(
            s["smartlife.iot.smartbulb.lightingservice"]["transition_light_state"],
            j!({"on_off": 1, "mode": "normal", "transition_period": 150, "hue": 240, "saturation": 100, "brightness": 100, "color_temp": 0})
        );
        let off = state([0; 3], true);
        assert_eq!(
            off["smartlife.iot.lightStrip"]["set_light_state"]["on_off"],
            0
        );
        let info = j!({"system": {"get_sysinfo": {"model": "KL430(US)", "alias": "Shelf", "is_color": 1}}});
        assert_eq!(about(&info), Some(("Shelf".into(), true)));
        assert_eq!(
            about(&j!({"system": {"get_sysinfo": {"model": "HS110"}}})),
            None
        );
    }
}
