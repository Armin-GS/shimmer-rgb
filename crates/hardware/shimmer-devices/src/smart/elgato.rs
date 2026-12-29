//! Elgato key lights and light strips over the local interface Elgato's Control Center uses: JSON
//! over HTTP on port 9123. A strip takes a colour; a key light only a brightness and how warm its
//! white is, which follow the colour.

use super::{At, Lamp, Rgb, hsv, json, one};
use serde_json::{Value, json as j};
use shimmer_platform::http::Http;
use std::io;
use std::time::Duration;

pub const PORT: u16 = 9123;
const PATH: &str = "/elgato/lights";
/// The coldest and the warmest white, in millionths of a reciprocal kelvin (7000 K, 2900 K).
const COLD: f32 = 143.0;
const WARM: f32 = 344.0;

fn state(c: Rgb, strip: bool) -> Value {
    let (h, s, v) = hsv(c);
    let brightness = (v * 100.0).ceil() as u8;
    let light = if v == 0.0 {
        j!({"on": 0})
    } else if strip {
        j!({"on": 1, "hue": h.round(), "saturation": (s * 100.0).round(), "brightness": brightness})
    } else {
        // from blue (cold) to red (warm)
        let warm = 0.5 + (f32::from(c[0]) - f32::from(c[2])) / (2.0 * 255.0 * v);
        let white = (COLD + (WARM - COLD) * warm).round() as u16;
        j!({"on": 1, "brightness": brightness, "temperature": white})
    };
    j!({"numberOfLights": 1, "lights": [light]})
}

pub struct Light {
    http: Http,
    before: Value,
    strip: bool,
    sent: Value,
}

impl Light {
    pub fn open(at: &At) -> io::Result<Self> {
        let http = Http::new(&at.host, at.port.unwrap_or(PORT), false)?;
        let before = json(&http.ask("GET", PATH, "")?.1)?;
        Ok(Self {
            strip: before["lights"][0]["hue"].is_number(),
            http,
            before,
            sent: Value::Null,
        })
    }

    fn put(&self, state: &Value) -> io::Result<()> {
        self.http.ask("PUT", PATH, &state.to_string()).map(drop)
    }
}

impl Lamp for Light {
    fn show(&mut self, colours: &[Rgb]) -> io::Result<bool> {
        let s = state(one(colours), self.strip);
        if s != self.sent {
            self.put(&s)?;
            self.sent = s;
        }
        Ok(true)
    }

    fn gap(&self) -> Duration {
        Duration::from_millis(200)
    }

    fn check(&mut self) -> io::Result<bool> {
        let now = json(&self.http.ask("GET", PATH, "")?.1)?;
        self.sent = Value::Null;
        Ok(now["lights"][0]["on"] != 0)
    }

    fn restore(&mut self) {
        let _ = self.put(&self.before);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_light_follows_brightness_and_warmth_and_a_strip_the_colour() {
        let key = |c| state(c, false)["lights"][0].clone();
        assert_eq!(
            key([255; 3]),
            j!({"on": 1, "brightness": 100, "temperature": 244})
        );
        assert_eq!(key([255, 0, 0])["temperature"], 344);
        assert_eq!(
            key([0, 0, 51]),
            j!({"on": 1, "brightness": 20, "temperature": 143})
        );
        assert_eq!(key([0; 3]), j!({"on": 0}));
        let strip = state([0, 255, 0], true);
        assert_eq!(
            strip["lights"][0],
            j!({"on": 1, "hue": 120.0, "saturation": 100.0, "brightness": 100})
        );
    }
}
