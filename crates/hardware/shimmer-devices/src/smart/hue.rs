//! Philips Hue lamps through their bridge, by its published interface over HTTPS. The bridge takes
//! about ten changes a second for all its lamps together, so each call changes the one lamp that is
//! furthest from its colour. A key comes from pressing the button on the bridge.

use super::{At, Lamp, Rgb, json};
use serde_json::{Value, json as j};
use shimmer_platform::http::Http;
use std::io;
use std::time::Duration;

/// Tenths of a second a lamp takes to a new colour.
const FADE: u8 = 2;

fn http(at: &At) -> io::Result<Http> {
    let secure = cfg!(not(feature = "sim"));
    Http::new(&at.host, at.port.unwrap_or(443), secure)
}

/// A key, once the button was pressed; `PermissionDenied` until then.
pub fn pair(at: &At) -> io::Result<String> {
    let ask = r#"{"devicetype":"shimmer_rgb#pc"}"#;
    let v = json(&http(at)?.ask("POST", "/api", ask)?.1)?;
    match v[0]["success"]["username"].as_str() {
        Some(key) => Ok(key.into()),
        None => Err(io::ErrorKind::PermissionDenied.into()),
    }
}

/// The lamps of the bridge (id, name) that can be dimmed, by id.
pub fn lamps(at: &At, key: &str) -> io::Result<Vec<(u32, String)>> {
    let v = lights(&http(at)?, key)?;
    let mut all: Vec<(u32, String)> = (v.as_object().into_iter().flatten())
        .filter(|(_, l)| l["state"]["bri"].is_number())
        .filter_map(|(id, l)| Some((id.parse().ok()?, l["name"].as_str()?.to_string())))
        .collect();
    all.sort();
    Ok(all)
}

fn lights(http: &Http, key: &str) -> io::Result<Value> {
    if key.is_empty() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let v = json(&http.ask("GET", &format!("/api/{key}/lights"), "")?.1)?;
    match v[0]["error"]["type"].as_u64() {
        Some(1) => Err(io::ErrorKind::PermissionDenied.into()),
        _ => Ok(v),
    }
}

/// A colour as the bridge takes it: where it sits in the CIE 1931 diagram.
fn xy(c: Rgb) -> (f32, f32) {
    let [r, g, b] = c.map(|v| {
        let v = f32::from(v) / 255.0;
        match v > 0.04045 {
            true => ((v + 0.055) / 1.055).powf(2.4),
            false => v / 12.92,
        }
    });
    let x = 0.4124 * r + 0.3576 * g + 0.1805 * b;
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let z = 0.0193 * r + 0.1192 * g + 0.9505 * b;
    match x + y + z {
        0.0 => (0.3127, 0.3290),
        sum => (x / sum, y / sum),
    }
}

fn state(c: Rgb) -> Value {
    let bri = *c.iter().max().unwrap();
    if bri == 0 {
        return j!({"on": false, "transitiontime": FADE});
    }
    let (x, y) = xy(c);
    let short = |v: f32| (f64::from(v) * 10_000.0).round() / 10_000.0;
    j!({"on": true, "bri": bri.min(254), "xy": [short(x), short(y)], "transitiontime": FADE})
}

pub struct Bridge {
    http: Http,
    key: String,
    ids: Vec<String>,
    /// What each lamp was sent last.
    sent: Vec<Option<Rgb>>,
    before: Value,
}

impl Bridge {
    pub fn open(at: &At, key: &str) -> io::Result<Self> {
        let http = http(at)?;
        let before = lights(&http, key)?;
        let ids: Vec<String> = at.rest.split(',').map(str::to_string).collect();
        Ok(Self {
            http,
            key: key.into(),
            sent: vec![None; ids.len()],
            ids,
            before,
        })
    }

    fn put(&self, lamp: usize, state: &Value) -> io::Result<()> {
        let path = format!("/api/{}/lights/{}/state", self.key, self.ids[lamp]);
        // a lamp switched off at the wall answers with an error of its own; the others go on
        self.http.ask("PUT", &path, &state.to_string()).map(drop)
    }
}

/// The lamp furthest from its colour; none when all show theirs.
fn furthest(want: &[Rgb], sent: &[Option<Rgb>]) -> Option<usize> {
    let far = |i: usize| match sent[i] {
        None => 1000,
        Some(s) => (0..3)
            .map(|c| u32::from(want[i][c].abs_diff(s[c])))
            .sum::<u32>(),
    };
    (0..want.len().min(sent.len()))
        .filter(|&i| far(i) > 0)
        .max_by_key(|&i| far(i))
}

impl Lamp for Bridge {
    fn show(&mut self, colours: &[Rgb]) -> io::Result<bool> {
        let Some(i) = furthest(colours, &self.sent) else {
            return Ok(true);
        };
        self.put(i, &state(colours[i]))?;
        self.sent[i] = Some(colours[i]);
        Ok(furthest(colours, &self.sent).is_none())
    }

    fn gap(&self) -> Duration {
        Duration::from_millis(100)
    }

    fn check(&mut self) -> io::Result<bool> {
        let now = lights(&self.http, &self.key)?;
        for (id, sent) in self.ids.iter().zip(&mut self.sent) {
            // a lamp switched off elsewhere stays off until its colour changes
            if now[id]["state"]["on"] != false {
                *sent = None;
            }
        }
        Ok(true)
    }

    fn restore(&mut self) {
        for i in 0..self.ids.len() {
            let s = &self.before[&self.ids[i]]["state"];
            let mut back = j!({"on": s["on"], "transitiontime": 4});
            if s["on"] == true {
                back["bri"] = s["bri"].clone();
                let kind = s["colormode"].as_str().unwrap_or_default();
                if ["xy", "ct"].contains(&kind) {
                    back[kind] = s[kind].clone();
                } else if kind == "hs" {
                    (back["hue"], back["sat"]) = (s["hue"].clone(), s["sat"].clone());
                }
            }
            let _ = self.put(i, &back);
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_sit_where_the_diagram_has_them_and_black_is_off() {
        let near =
            |(x, y): (f32, f32), a: f32, b: f32| (x - a).abs() < 0.001 && (y - b).abs() < 0.001;
        assert!(near(xy([255, 0, 0]), 0.6401, 0.3300));
        assert!(near(xy([0, 0, 255]), 0.1500, 0.0600));
        assert!(near(xy([255, 255, 255]), 0.3127, 0.3290));
        assert_eq!(state([0; 3]), j!({"on": false, "transitiontime": 2}));
        assert_eq!(state([255; 3])["bri"], 254);
    }

    #[test]
    fn the_lamp_furthest_from_its_colour_goes_first() {
        let want = [[10, 0, 0], [200, 0, 0], [5, 5, 5]];
        assert_eq!(furthest(&want, &[None, Some([200, 0, 0]), None]), Some(2));
        let sent = [Some([0; 3]), Some([0; 3]), Some([5; 3])];
        assert_eq!(furthest(&want, &sent), Some(1));
        assert_eq!(furthest(&want, &want.map(Some)), None);
    }
}
