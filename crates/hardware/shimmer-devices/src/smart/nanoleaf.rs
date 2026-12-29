//! Nanoleaf panels over Nanoleaf's published interface: HTTP on port 16021 for the layout and for
//! switching to outside control, then colours over UDP. A key comes from holding the controller's
//! power button.

use super::{At, Lamp, Rgb, json, udp};
use serde_json::{Value, json as j};
use shimmer_platform::http::Http;
use std::io;
use std::net::UdpSocket;
use std::time::Duration;

pub const PORT: u16 = 16021;
const STREAM: u16 = 60222;
/// The first panels, which take the first version of the stream.
const FIRST: &str = "NL22";
/// Tenths of a second a panel takes to a new colour.
const FADE: u8 = 1;

/// A key, once the power button was held; `PermissionDenied` until then.
pub fn pair(at: &At) -> io::Result<String> {
    let http = Http::new(&at.host, at.port.unwrap_or(PORT), false)?;
    let (status, body) = http.ask("POST", "/api/v1/new", "")?;
    match json(&body).ok().filter(|_| status == 200) {
        Some(v) if v["auth_token"].is_string() => Ok(v["auth_token"].as_str().unwrap().into()),
        _ => Err(io::ErrorKind::PermissionDenied.into()),
    }
}

/// The panels that light (id, centre), in the order the controller lists them.
pub fn panels(info: &Value) -> Vec<(u16, [f32; 2])> {
    let all = info["panelLayout"]["layout"]["positionData"].as_array();
    let turn = info["panelLayout"]["globalOrientation"]["value"].as_f64();
    let (sin, cos) = turn.unwrap_or(0.0).to_radians().sin_cos();
    all.into_iter()
        .flatten()
        // the sound module, controllers, joints and power feeds have no light
        .filter(|p| !matches!(p["shapeType"].as_u64(), Some(1 | 12 | 16 | 19 | 20)))
        .filter_map(|p| {
            let id = u16::try_from(p["panelId"].as_u64()?).ok()?;
            let (x, y) = (p["x"].as_f64()?, p["y"].as_f64()?);
            // the controller counts upwards; the canvas downwards
            let spot = [x * cos - y * sin, -(x * sin + y * cos)];
            Some((id, spot.map(|v| v as f32)))
        })
        .take(500)
        .collect()
}

fn packet(first: bool, panels: &[u16], colours: &[Rgb]) -> Vec<u8> {
    let lit = panels.iter().zip(colours);
    let mut p = Vec::with_capacity(2 + panels.len() * 8);
    if first {
        p.push(lit.len() as u8);
        for (id, [r, g, b]) in lit {
            p.extend([*id as u8, 1, *r, *g, *b, 0, FADE]);
        }
    } else {
        p.extend((lit.len() as u16).to_be_bytes());
        for (id, [r, g, b]) in lit {
            p.extend(id.to_be_bytes());
            p.extend([*r, *g, *b, 0, 0, FADE]);
        }
    }
    p
}

pub struct Panels {
    http: Http,
    root: String,
    host: String,
    ids: Vec<u16>,
    first: bool,
    stream: Option<UdpSocket>,
    before: Value,
    /// It did not answer the last check: its power may have been cut, and the control with it.
    away: bool,
}

impl Panels {
    pub fn open(at: &At, key: &str) -> io::Result<Self> {
        if key.is_empty() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let http = Http::new(&at.host, at.port.unwrap_or(PORT), false)?;
        let root = format!("/api/v1/{key}");
        let (status, body) = http.ask("GET", &root, "")?;
        if status == 401 || status == 403 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let before = json(&body)?;
        let mut l = Self {
            http,
            root,
            host: at.host.clone(),
            ids: panels(&before).into_iter().map(|p| p.0).collect(),
            first: before["model"] == FIRST,
            stream: None,
            before,
            away: false,
        };
        l.start()?;
        Ok(l)
    }

    fn put(&self, path: &str, body: &Value) -> io::Result<Vec<u8>> {
        let (status, answer) =
            self.http
                .ask("PUT", &format!("{}/{path}", self.root), &body.to_string())?;
        match status / 100 {
            2 => Ok(answer),
            _ => Err(io::Error::other(format!("answered {status}"))),
        }
    }

    /// Hands the panels to whoever streams to them.
    fn start(&mut self) -> io::Result<()> {
        if self.before["state"]["on"]["value"] == false {
            self.put("state", &j!({"on": {"value": true}}))?;
        }
        let version = if self.first { "v1" } else { "v2" };
        let ask = j!({"write": {"command": "display", "animType": "extControl", "extControlVersion": version}});
        let answer = json(&self.put("effects", &ask)?).unwrap_or_default();
        // the first panels name a port; the others listen on one that never changes
        let port = answer["streamControlPort"].as_u64();
        let port = port.and_then(|p| u16::try_from(p).ok()).unwrap_or(STREAM);
        self.stream = Some(udp(&self.host, port)?);
        Ok(())
    }
}

impl Lamp for Panels {
    fn show(&mut self, colours: &[Rgb]) -> io::Result<bool> {
        if let Some(s) = &self.stream {
            s.send(&packet(self.first, &self.ids, colours))?;
        }
        Ok(true)
    }

    fn gap(&self) -> Duration {
        Duration::from_millis(100)
    }

    fn check(&mut self) -> io::Result<bool> {
        let get = |what: &str| self.http.ask("GET", &format!("{}/{what}", self.root), "");
        let now =
            get("state/on").and_then(|on| Ok((json(&on.1)?, json(&get("effects/select")?.1)?)));
        let was_away = std::mem::replace(&mut self.away, now.is_err());
        let (on, effect) = now?;
        let on = on["value"] != false;
        // an effect of the user's shows, chosen in its app or by its schedule (names in stars are
        // colours set from outside)
        let taken = effect.as_str().is_some_and(|e| !e.starts_with('*'));
        if on && (was_away || taken) {
            self.start()?;
        }
        Ok(on)
    }

    fn restore(&mut self) {
        self.stream = None;
        let (state, effect) = (&self.before["state"], &self.before["effects"]["select"]);
        // names in stars are not effects of the user's: a colour or a white was set
        let _ = match effect.as_str().filter(|e| !e.starts_with('*')) {
            Some(e) => self.put("effects", &j!({"select": e})),
            None if state["colorMode"] == "ct" => {
                self.put("state", &j!({"ct": {"value": state["ct"]["value"]}}))
            }
            None => self.put(
                "state",
                &j!({"hue": {"value": state["hue"]["value"]}, "sat": {"value": state["sat"]["value"]}}),
            ),
        };
        if state["on"]["value"] == false {
            let _ = self.put("state", &j!({"on": {"value": false}}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_streams_name_each_panel_and_its_colour() {
        let (ids, c) = ([0x0102, 7], [[1, 2, 3], [4, 5, 6]]);
        assert_eq!(
            packet(false, &ids, &c),
            [0, 2, 1, 2, 1, 2, 3, 0, 0, 1, 0, 7, 4, 5, 6, 0, 0, 1]
        );
        assert_eq!(
            packet(true, &[9, 7], &c),
            [2, 9, 1, 1, 2, 3, 0, 1, 7, 1, 4, 5, 6, 0, 1]
        );
    }

    #[test]
    fn the_layout_gives_the_panels_that_light_turned_as_they_hang() {
        let info = j!({"panelLayout": {"globalOrientation": {"value": 90}, "layout": {"positionData": [
            {"panelId": 11, "x": 100, "y": 0, "o": 0, "shapeType": 7},
            {"panelId": 0, "x": 0, "y": 0, "o": 0, "shapeType": 12},
            {"panelId": 12, "x": 0, "y": 50, "o": 0, "shapeType": 7}]}}});
        let p = panels(&info);
        assert_eq!(p.iter().map(|p| p.0).collect::<Vec<_>>(), [11, 12]);
        let near =
            |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01;
        assert!(
            near(p[0].1, [0.0, -100.0]) && near(p[1].1, [-50.0, 0.0]),
            "{p:?}"
        );
    }
}
