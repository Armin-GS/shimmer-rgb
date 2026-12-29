//! WiZ bulbs over the local interface WiZ's app uses: JSON packets to UDP port 38899, one colour a
//! bulb.

use super::{At, Lamp, Rgb, asked, one, udp};
use serde_json::{Map, Value, json as j};
use std::io;
use std::net::UdpSocket;
use std::time::Duration;

pub const PORT: u16 = 38899;
pub const ASK: &str = r#"{"method":"getPilot","params":{}}"#;

/// What a bulb says it shows, from its answer to `ASK`.
pub fn pilot(p: &[u8]) -> Option<Map<String, Value>> {
    let v: Value = serde_json::from_slice(p).ok()?;
    (v["method"] == "getPilot").then(|| v["result"].as_object().cloned())?
}

fn set(params: Value) -> String {
    j!({"method": "setPilot", "params": params}).to_string()
}

fn colour([r, g, b]: Rgb) -> String {
    match [r, g, b] {
        [0, 0, 0] => set(j!({"state": false})),
        _ => set(j!({"state": true, "r": r, "g": g, "b": b, "c": 0, "w": 0, "dimming": 100})),
    }
}

pub struct Bulb {
    socket: UdpSocket,
    before: Map<String, Value>,
}

impl Bulb {
    pub fn open(at: &At) -> io::Result<Self> {
        let socket = udp(&at.host, at.port.unwrap_or(PORT))?;
        let before = asked(&socket, ASK.as_bytes(), pilot)?;
        Ok(Self { socket, before })
    }
}

/// The settings that bring back what `before` says was shown.
fn back(before: &Map<String, Value>) -> Value {
    if before.get("state") == Some(&Value::Bool(false)) {
        return j!({"state": false});
    }
    let scene = before.get("sceneId").and_then(Value::as_u64).unwrap_or(0);
    let names: &[&str] = match scene {
        0 => &["state", "temp", "r", "g", "b", "c", "w", "dimming"],
        _ => &["state", "sceneId", "speed", "dimming"],
    };
    let kept = names.iter().filter_map(|n| before.get_key_value(*n));
    Value::Object(kept.map(|(k, v)| (k.clone(), v.clone())).collect())
}

impl Lamp for Bulb {
    fn show(&mut self, colours: &[Rgb]) -> io::Result<bool> {
        self.socket.send(colour(one(colours)).as_bytes())?;
        Ok(true)
    }

    fn gap(&self) -> Duration {
        Duration::from_millis(100)
    }

    fn check(&mut self) -> io::Result<bool> {
        // without an answer the colours go out again: a lost packet is made up for
        let now = asked(&self.socket, ASK.as_bytes(), pilot);
        Ok(now.map_or(true, |p| p.get("state") != Some(&Value::Bool(false))))
    }

    fn restore(&mut self) {
        let _ = self.socket.send(set(back(&self.before)).as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_goes_out_and_what_was_shown_comes_back() {
        let v = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        assert_eq!(
            v(&colour([255, 0, 9])),
            j!({"method": "setPilot", "params": {"state": true, "r": 255, "g": 0, "b": 9, "c": 0, "w": 0, "dimming": 100}})
        );
        assert_eq!(v(&colour([0; 3]))["params"], j!({"state": false}));
        let white = br#"{"method":"getPilot","env":"pro","result":{"mac":"a8bb","rssi":-60,"src":"","state":true,"sceneId":0,"temp":2700,"dimming":47}}"#;
        assert_eq!(
            back(&pilot(white).unwrap()),
            j!({"state": true, "temp": 2700, "dimming": 47})
        );
        let scene = br#"{"method":"getPilot","result":{"state":true,"sceneId":14,"speed":100,"dimming":80}}"#;
        assert_eq!(
            back(&pilot(scene).unwrap()),
            j!({"state": true, "sceneId": 14, "speed": 100, "dimming": 80})
        );
        assert_eq!(pilot(b"{}"), None);
    }
}
