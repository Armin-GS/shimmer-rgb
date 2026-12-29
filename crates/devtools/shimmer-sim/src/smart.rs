//! Smart lights of every maker the app drives, on this PC only: each answers a search and its own
//! commands as the real one does, and keeps what it was told.

use crate::app::Outcome;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

type Rgb = [u8; 3];

/// What one light was told.
#[derive(Default)]
pub struct Told {
    /// The colours it shows, where its commands name them.
    pub colours: Vec<Rgb>,
    /// The frames it took (Govee).
    pub frames: u32,
    /// The last command that was no frame, as sent.
    pub last: String,
    /// Its own app shows something on it: a Govee light takes no frames until it is asked to
    /// stream again, a Nanoleaf controller names the effect.
    pub own: bool,
    /// Its own app switched it off (as it says when asked).
    pub off: bool,
}

type Light = Arc<Mutex<Told>>;

pub struct Lights {
    /// What the world file says about where searches go.
    pub network: Value,
    /// The buttons on the Nanoleaf controller and the Hue bridge were pressed.
    pub pressed: Arc<AtomicBool>,
    pub govee: Light,
    pub nanoleaf: Light,
    pub hue: Light,
    pub lifx: Light,
    pub wiz: Light,
    pub elgato: Light,
    pub kasa: Light,
}

fn text(e: std::io::Error) -> String {
    e.to_string()
}

fn bound() -> Outcome<(UdpSocket, SocketAddr)> {
    let s = UdpSocket::bind(("127.0.0.1", 0)).map_err(text)?;
    let at = s.local_addr().map_err(text)?;
    Ok((s, at))
}

/// Answers each packet with what `f` makes of it.
fn udp(f: impl Fn(&[u8], u16) -> Option<Vec<u8>> + Send + 'static) -> Outcome<SocketAddr> {
    let (s, at) = bound()?;
    std::thread::spawn(move || {
        let mut p = [0; 4096];
        while let Ok((n, from)) = s.recv_from(&mut p) {
            if let Some(a) = f(&p[..n], at.port()) {
                let _ = s.send_to(&a, from);
            }
        }
    });
    Ok(at)
}

/// Answers each web request (method, path, body) with a status and a body.
fn web(f: impl Fn(&str, &str, &str) -> (u16, Value) + Send + 'static) -> Outcome<u16> {
    let l = TcpListener::bind(("127.0.0.1", 0)).map_err(text)?;
    let port = l.local_addr().map_err(text)?.port();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let (mut got, mut p) = (Vec::new(), [0; 4096]);
            // the head, then as much body as it says
            let (head, body) = loop {
                let n = s.read(&mut p).unwrap_or(0);
                got.extend_from_slice(&p[..n]);
                let all = String::from_utf8_lossy(&got).into_owned();
                if let Some((h, b)) = all.split_once("\r\n\r\n") {
                    let length = h.to_lowercase();
                    let length = length.split("content-length:").nth(1);
                    let length = length.and_then(|l| l.lines().next()?.trim().parse().ok());
                    if b.len() >= length.unwrap_or(0) {
                        break (h.to_string(), b.to_string());
                    }
                }
                if n == 0 {
                    break (String::new(), String::new());
                }
            };
            let mut words = head.split(' ');
            let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
            let (status, answer) = f(method, path, &body);
            let answer = answer.to_string();
            let _ = write!(
                s,
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    Ok(port)
}

fn unbase64(s: &str) -> Vec<u8> {
    const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut out, mut bits, mut n) = (Vec::new(), 0u32, 0);
    for v in s.chars().filter_map(|c| LETTERS.find(c)) {
        (bits, n) = (bits << 6 | v as u32, n + 6);
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    out
}

fn from_hsv(h: f64, s: f64, v: f64) -> Rgb {
    [5.0, 3.0, 1.0].map(|n: f64| {
        let k = (n + h / 60.0) % 6.0;
        ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u8
    })
}

fn govee() -> Outcome<(Light, SocketAddr)> {
    let light = Light::default();
    let l = light.clone();
    let at = udp(move |p, port| {
        let v: Value = serde_json::from_slice(p).ok()?;
        let msg = &v["msg"];
        match msg["cmd"].as_str()? {
            "scan" => Some(json!({"msg": {"cmd": "scan", "data": {"ip": "127.0.0.1", "device": "1F:80:C5:32:32:36:72:4E", "sku": "H619A", "port": port}}}).to_string().into_bytes()),
            // it takes a colour per segment: BB 00 01 B2 00, then their exclusive or
            "status" => Some(json!({"msg": {"cmd": "status", "data": {"pt": "uwABsgAI"}}}).to_string().into_bytes()),
            "razer" => {
                let b = unbase64(msg["data"]["pt"].as_str()?);
                let whole = b.iter().fold(0, |x, b| x ^ b) == 0;
                let mut l = l.lock().unwrap();
                // it has 20 segments and takes no notice of a frame with more
                if whole && b.get(3) == Some(&0xB0) && b[5] > 20 {
                } else if whole && b.get(3) == Some(&0xB0) {
                    if l.own {
                        return None;
                    }
                    l.frames += 1;
                    l.colours = b[6..b.len() - 1].as_chunks().0.to_vec();
                } else {
                    l.own &= !(whole && b[3..5] == [0xB1, 1]);
                    l.last = msg.to_string();
                }
                None
            }
            _ => {
                l.lock().unwrap().last = msg.to_string();
                None
            }
        }
    })?;
    Ok((light, at))
}

fn nanoleaf(pressed: Arc<AtomicBool>) -> Outcome<(Light, u16)> {
    let light = Light::default();
    let l = light.clone();
    let stream = udp(move |p, _| {
        let n = usize::from(u16::from_be_bytes([p[0], p[1]]));
        let all = p[2..].as_chunks::<8>().0.iter().take(n);
        l.lock().unwrap().colours = all.map(|c| [c[2], c[3], c[4]]).collect();
        None
    })?;
    let l = light.clone();
    let port = web(move |method, path, body| {
        if path == "/api/v1/new" {
            return match pressed.load(Relaxed) {
                true => (200, json!({"auth_token": "leafkey"})),
                false => (403, json!({})),
            };
        }
        if !path.starts_with("/api/v1/leafkey") {
            return (401, json!({}));
        }
        let mut l = l.lock().unwrap();
        if method == "PUT" {
            l.last = body.into();
            l.own &= !body.contains("extControl");
            return (200, json!({"streamControlPort": stream.port()}));
        }
        if path.ends_with("/state/on") {
            return (200, json!({"value": !l.off}));
        }
        if path.ends_with("/effects/select") {
            return (
                200,
                json!(if l.own {
                    "Northern Lights"
                } else {
                    "*ExtControl*"
                }),
            );
        }
        let panel = |id: u32, x: i32, y: i32, kind: u32| json!({"panelId": id, "x": x, "y": y, "o": 0, "shapeType": kind});
        (
            200,
            json!({"name": "Shapes 53AA", "model": "NL42",
            "state": {"on": {"value": true}, "brightness": {"value": 60}},
            "effects": {"select": "Northern Lights"},
            "panelLayout": {"globalOrientation": {"value": 0}, "layout": {"positionData": [
                panel(101, 0, 0, 7), panel(102, 100, 58, 7), panel(103, 200, 0, 7), panel(0, 50, 0, 12)]}}}),
        )
    })?;
    Ok((light, port))
}

fn hue(pressed: Arc<AtomicBool>) -> Outcome<(Light, u16)> {
    let light = Light::default();
    let l = light.clone();
    let port = web(move |method, path, body| {
        if path == "/api" {
            return (
                200,
                match pressed.load(Relaxed) {
                    true => json!([{"success": {"username": "huekey"}}]),
                    false => {
                        json!([{"error": {"type": 101, "description": "link button not pressed"}}])
                    }
                },
            );
        }
        if !path.starts_with("/api/huekey/") {
            return (
                200,
                json!([{"error": {"type": 1, "description": "unauthorized user"}}]),
            );
        }
        if method == "PUT" {
            let v: Value = serde_json::from_str(body).unwrap_or_default();
            let mut l = l.lock().unwrap();
            l.colours.resize(2, [0; 3]);
            // red and blue are told apart by where they sit in the diagram
            let shown = match (v["on"] == true, v["xy"][0].as_f64()) {
                (false, _) => [0; 3],
                (_, Some(x)) if x > 0.6 => [255, 0, 0],
                (_, Some(x)) if x < 0.2 => [0, 0, 255],
                _ => [1; 3],
            };
            l.colours[usize::from(path.contains("/lights/7/"))] = shown;
            l.last = body.into();
            return (200, json!([]));
        }
        let on = !l.lock().unwrap().off;
        let lamp = |name: &str| json!({"name": name, "state": {"on": on, "bri": 144, "ct": 366, "colormode": "ct"}});
        (
            200,
            json!({"3": lamp("Desk"), "7": lamp("Shelf"), "9": {"name": "Plug", "state": {"on": true}}}),
        )
    })?;
    Ok((light, port))
}

fn elgato() -> Outcome<(Light, u16)> {
    let light = Light::default();
    let l = light.clone();
    let port = web(move |method, path, body| {
        if path == "/elgato/accessory-info" {
            return (
                200,
                json!({"productName": "Elgato Light Strip", "displayName": ""}),
            );
        }
        if method == "PUT" {
            let v: Value = serde_json::from_str(body).unwrap_or_default();
            let n = |k: &str| v["lights"][0][k].as_f64().unwrap_or(0.0);
            let mut l = l.lock().unwrap();
            l.colours = vec![from_hsv(
                n("hue"),
                n("saturation") / 100.0,
                n("brightness") / 100.0,
            )];
            l.last = body.into();
        }
        (
            200,
            json!({"numberOfLights": 1, "lights": [{"on": u8::from(!l.lock().unwrap().off), "hue": 30.0, "saturation": 20.0, "brightness": 40}]}),
        )
    })?;
    Ok((light, port))
}

fn lifx() -> Outcome<(Light, SocketAddr)> {
    let light = Light::default();
    let l = light.clone();
    let at = udp(move |p, port| {
        let kind = u16::from_le_bytes([p[32], p[33]]);
        let answer = |kind: u16, payload: &[u8]| {
            let mut a = p[..36].to_vec();
            a[..2].copy_from_slice(&(36 + payload.len() as u16).to_le_bytes());
            a[8..14].copy_from_slice(&[0xD0, 0x73, 0xD5, 1, 2, 3]);
            a[32..34].copy_from_slice(&kind.to_le_bytes());
            a.extend(payload);
            Some(a)
        };
        let shown = |c: &[u8]| {
            let word = |i: usize| f64::from(u16::from_le_bytes([c[i], c[i + 1]])) / 65535.0;
            from_hsv(word(0) * 360.0, word(2), word(4))
        };
        match kind {
            2 => {
                let mut service = vec![1];
                service.extend(u32::from(port).to_le_bytes());
                answer(3, &service)
            }
            23 => {
                let mut label = b"Reading lamp".to_vec();
                label.resize(32, 0);
                answer(25, &label)
            }
            101 => {
                let mut state = vec![0x34, 0x12, 0x78, 0x56, 0xBC, 0x9A, 0xA0, 0x0F, 0, 0, 0, 0];
                state.resize(52, 0);
                answer(107, &state)
            }
            102 => {
                let mut l = l.lock().unwrap();
                l.colours = vec![shown(&p[37..45])];
                l.last = format!("colour {:02X?}", &p[37..45]);
                None
            }
            117 => {
                l.lock().unwrap().last += &format!(" power {:02X?}", &p[36..38]);
                None
            }
            _ => None, // a bulb has no zones
        }
    })?;
    Ok((light, at))
}

fn wiz() -> Outcome<(Light, SocketAddr)> {
    let light = Light::default();
    let l = light.clone();
    let at = udp(move |p, _| {
        let v: Value = serde_json::from_slice(p).ok()?;
        let answer = match v["method"].as_str()? {
            "getPilot" => {
                json!({"method": "getPilot", "result": {"mac": "a8bb50a4f94d", "state": !l.lock().unwrap().off, "sceneId": 0, "temp": 2700, "dimming": 47}})
            }
            "getSystemConfig" => {
                json!({"method": "getSystemConfig", "result": {"moduleName": "ESP03_SHRGB1C_31"}})
            }
            _ => {
                let c = &v["params"];
                let n = |k: &str| c[k].as_u64().unwrap_or(0) as u8;
                let mut l = l.lock().unwrap();
                l.colours = vec![[n("r"), n("g"), n("b")]];
                l.last = c.to_string();
                return None;
            }
        };
        Some(answer.to_string().into_bytes())
    })?;
    Ok((light, at))
}

fn kasa() -> Outcome<(Light, SocketAddr)> {
    fn mixed(t: &[u8]) -> Vec<u8> {
        let mut key = 0xAB;
        t.iter()
            .map(|b| {
                key ^= b;
                key
            })
            .collect()
    }
    fn plain(t: &[u8]) -> Vec<u8> {
        let mut key = 0xAB;
        t.iter()
            .map(|b| b ^ std::mem::replace(&mut key, *b))
            .collect()
    }
    let light = Light::default();
    light.lock().unwrap().off = true;
    let l = light.clone();
    let about = |on: bool| {
        json!({"system": {"get_sysinfo": {"model": "KL130(US)", "alias": "Window bulb", "is_color": 1,
        "light_state": {"on_off": u8::from(on), "dft_on_state": {}}}}}).to_string()
    };
    // the search on UDP and the commands on TCP share a port number
    let tcp = TcpListener::bind(("127.0.0.1", 0)).map_err(text)?;
    let at = tcp.local_addr().map_err(text)?;
    let ask = UdpSocket::bind(at).map_err(text)?;
    std::thread::spawn(move || {
        let mut p = [0; 1024];
        while let Ok((_, from)) = ask.recv_from(&mut p) {
            let _ = ask.send_to(&mixed(about(false).as_bytes()), from);
        }
    });
    std::thread::spawn(move || {
        for mut s in tcp.incoming().flatten() {
            let mut n = [0; 4];
            if s.read_exact(&mut n).is_err() {
                continue;
            }
            let mut body = vec![0; u32::from_be_bytes(n) as usize];
            let _ = s.read_exact(&mut body);
            let v: Value = serde_json::from_slice(&plain(&body)).unwrap_or_default();
            let set = &v["smartlife.iot.smartbulb.lightingservice"]["transition_light_state"];
            let answer = if set.is_object() {
                let n = |k: &str| set[k].as_f64().unwrap_or(0.0);
                let mut l = l.lock().unwrap();
                l.colours = vec![from_hsv(
                    n("hue"),
                    n("saturation") / 100.0,
                    n("brightness") / 100.0,
                )];
                l.last = set.to_string();
                l.off = set["on_off"] == 0;
                "{}".to_string()
            } else {
                about(!l.lock().unwrap().off)
            };
            let _ = s.write_all(&(answer.len() as u32).to_be_bytes());
            let _ = s.write_all(&mixed(answer.as_bytes()));
        }
    });
    Ok((light, at))
}

impl Lights {
    pub fn start() -> Outcome<Self> {
        let pressed = Arc::new(AtomicBool::new(false));
        let (govee, govee_at) = govee()?;
        let (nanoleaf, leaf) = nanoleaf(pressed.clone())?;
        let (hue, bridge) = hue(pressed.clone())?;
        let (elgato, strip) = elgato()?;
        let (lifx, lifx_at) = lifx()?;
        let (wiz, wiz_at) = wiz()?;
        let (kasa, kasa_at) = kasa()?;
        let mdns = udp(move |q, _| {
            let asked = |s: &str| q.windows(s.len()).any(|w| w == s.as_bytes());
            let (name, port) = [
                ("_nanoleafapi", "Shapes 53AA", leaf),
                ("_hue", "Hue Bridge - 1A2B3C", bridge),
                ("_elg", "Elgato Light Strip 9F", strip),
            ]
            .into_iter()
            .find(|s| asked(s.0))
            .map(|s| (s.1, s.2))?;
            Some(crate::lights::offer(q, name, port))
        })?;
        Ok(Self {
            network: json!({"mdns": mdns.to_string(), "govee": govee_at.to_string(), "lifx": lifx_at.to_string(),
                "wiz": wiz_at.to_string(), "kasa": kasa_at.to_string()}),
            pressed,
            govee,
            nanoleaf,
            hue,
            lifx,
            wiz,
            elgato,
            kasa,
        })
    }

    pub fn all(&self) -> [(&'static str, &Light); 7] {
        [
            ("Govee", &self.govee),
            ("Nanoleaf", &self.nanoleaf),
            ("Hue", &self.hue),
            ("LIFX", &self.lifx),
            ("WiZ", &self.wiz),
            ("Elgato", &self.elgato),
            ("Kasa", &self.kasa),
        ]
    }
}
