//! Finds lights on the local network, so nobody types an address. Asked only when the user looks for
//! lights: one multicast question per service (DNS service discovery) for WLED, Nanoleaf, Hue and
//! Elgato, one for Govee, and one broadcast each for LIFX, WiZ and Kasa, from each of the PC's
//! addresses; then each light itself for its name and LEDs.

use super::{Maker, asked, at, elgato, hue, json, kasa, lifx, nanoleaf, udp, wiz};
use shimmer_platform::http::Http;
use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

/// How long lights may take to answer.
const LISTEN: Duration = Duration::from_millis(2000);
/// Most lights listed.
const MOST: usize = 64;
const SERVICES: [&str; 4] = ["_wled", "_nanoleafapi", "_hue", "_elg"];
const GOVEE_ASK: &[u8] = br#"{"msg":{"cmd":"scan","data":{"account_topic":"reserve"}}}"#;
/// Asks whether a Govee light takes a colour per segment.
const GOVEE_SEGMENTS: &[u8] = br#"{"msg":{"cmd":"status","data":{}}}"#;
/// Segments of the Govee models whose number is known. A light spreads fewer colours over all it has
/// and ignores a frame with more, so the others start with `GOVEE_USUAL`.
const GOVEE_MODELS: [(&str, u16); 9] = [
    ("H6022", 132),
    ("H6046", 20),
    ("H6069", 20),
    ("H607C", 174),
    ("H612F", 12),
    ("H6159", 1),
    ("H6167", 12),
    ("H619A", 20),
    ("H70B1", 20),
];
const GOVEE_USUAL: u16 = 10;

/// Something of a light that is placed on its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
    pub leds: u16,
    /// Each LED in mm from the part's centre; empty for a row.
    pub spots: Vec<[f32; 2]>,
}

fn strip(leds: u16) -> Vec<Part> {
    vec![Part {
        name: if leds == 1 { "Light" } else { "Strip" }.into(),
        leds,
        spots: Vec::new(),
    }]
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    /// None for a WLED light.
    pub maker: Option<Maker>,
    /// What the setup keeps: its name on the network where that works, as its number can change.
    pub address: String,
    /// Empty until a light that `pairs` was paired (`parts`).
    pub parts: Vec<Part>,
    /// The LED count is a guess: the light does not tell it and its model is not known.
    pub guessed: bool,
}

/// Asks who offers `service`: one question, answered to the port it came from.
fn question(service: &str) -> Vec<u8> {
    let mut q = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in [service, "_tcp", "local"] {
        q.push(label.len() as u8);
        q.extend(label.as_bytes());
    }
    q.extend([0, 0, 12, 0, 1]); // end of the name, PTR, internet
    q
}

/// The name at `at` as sent, and where what follows it starts.
fn name(p: &[u8], mut at: usize) -> Option<(String, usize)> {
    let (mut out, mut after) = (String::new(), None);
    // a name may point back into the packet; a loop of pointers ends here
    for _ in 0..64 {
        let n = usize::from(*p.get(at)?);
        match n {
            0 => return Some((out, after.unwrap_or(at + 1))),
            1..=63 => {
                let label = p.get(at + 1..at + 1 + n)?;
                if !out.is_empty() {
                    out.push('.');
                }
                out.push_str(&String::from_utf8_lossy(label));
                at += 1 + n;
            }
            192.. => {
                after.get_or_insert(at + 2);
                at = (n & 63) << 8 | usize::from(*p.get(at + 1)?);
            }
            _ => return None,
        }
    }
    None
}

/// Who answers with `p`: the place in `SERVICES`, the light's own name, its host and port; none
/// for any other packet.
fn answer(p: &[u8]) -> Option<(usize, String, String, Option<u16>)> {
    let word = |at: usize| Some(u16::from_be_bytes([*p.get(at)?, *p.get(at + 1)?]));
    let mut at = 12;
    for _ in 0..word(4)? {
        at = name(p, at)?.1 + 4;
    }
    let service = |owner: &str| {
        let owner = owner.to_lowercase();
        SERVICES
            .iter()
            .position(|s| owner.ends_with(&format!("{s}._tcp.local")))
    };
    let (mut offers, mut own, mut place) = (None, String::new(), None);
    for _ in 0..u32::from(word(6)?) + u32::from(word(8)?) + u32::from(word(10)?) {
        // the records after a damaged one are lost, those before it count
        let Some((owner, a)) = name(p, at) else { break };
        let (Some(kind), Some(len)) = (word(a), word(a + 8)) else {
            break;
        };
        let data = a + 10;
        if let Some(s) = service(&owner) {
            offers = Some(s);
            if kind == 12
                && let Some((n, _)) = name(p, data)
                && let Some(cut) = n.to_lowercase().find(&format!(".{}.", SERVICES[s]))
            {
                own = n[..cut].to_string();
            }
            if kind == 33 {
                place = Some((name(p, data + 6)?.0.to_lowercase(), word(data + 4)?));
            }
        }
        at = data + usize::from(len);
    }
    let (host, port) = place.map_or((String::new(), None), |(h, p)| (h, Some(p)));
    Some((offers?, own, host, port))
}

/// The name a light gives itself, fit to show.
fn shown(name: &str, or: &str) -> String {
    let name = name.trim().chars().filter(|c| !c.is_control());
    let name: String = name.take(40).collect();
    if name.is_empty() { or.into() } else { name }
}

/// `host` as an address keeps it: the light's name where that leads to `ip`, else the number.
fn lasting(host: &str, ip: IpAddr) -> String {
    let known = (host, 0).to_socket_addrs().ok();
    match !host.is_empty() && known.is_some_and(|mut a| a.any(|a| a.ip() == ip)) {
        true => host.into(),
        false => ip.to_string(),
    }
}

/// An address of `maker`'s, with the port only where it is not the usual one.
fn address(maker: Maker, host: &str, port: u16, usual: u16, rest: &str) -> String {
    let port = if port == usual {
        String::new()
    } else {
        format!(":{port}")
    };
    let rest = if rest.is_empty() {
        String::new()
    } else {
        format!("/{rest}")
    };
    format!("{}{host}{port}{rest}", maker.prefix())
}

/// A light that answered, before it is asked for its details.
#[derive(Clone, Debug, PartialEq)]
enum Heard {
    Service {
        service: usize,
        name: String,
        host: String,
        at: SocketAddr,
    },
    Govee {
        model: String,
        id: String,
        at: SocketAddr,
        segments: bool,
    },
    Lifx {
        serial: [u8; 6],
        at: SocketAddr,
    },
    Wiz {
        mac: String,
        at: SocketAddr,
    },
    Kasa {
        name: String,
        at: SocketAddr,
    },
}

fn wled(name: String, host: &str, at: SocketAddr) -> Option<Found> {
    let http = Http::new(&at.ip().to_string(), at.port(), false).ok()?;
    let v = json(&http.ask("GET", "/json/info", "").ok()?.1).ok()?;
    let leds = v["leds"]["count"].as_u64()?.clamp(1, 1500) as u16;
    Some(Found {
        name: shown(v["name"].as_str().unwrap_or(&name), "WLED"),
        maker: None,
        address: lasting(host, at.ip()),
        parts: strip(leds),
        guessed: false,
    })
}

fn details(heard: Heard) -> Option<Found> {
    let found = |name: String, maker, address, parts| Found {
        name,
        maker: Some(maker),
        address,
        parts,
        guessed: false,
    };
    match heard {
        Heard::Service {
            service: 0,
            name,
            host,
            at,
        } => wled(name, &host, at),
        Heard::Service {
            service,
            name,
            host,
            at,
        } => {
            let (maker, usual) = match service {
                1 => (Maker::Nanoleaf, nanoleaf::PORT),
                2 => (Maker::Hue, 443),
                _ => (Maker::Elgato, elgato::PORT),
            };
            let host = lasting(&host, at.ip());
            let address = address(maker, &host, at.port(), usual, "");
            let mut name = shown(&name, maker.name());
            let mut parts = Vec::new();
            if maker == Maker::Elgato {
                let http = Http::new(&at.ip().to_string(), at.port(), false).ok()?;
                let about = http.ask("GET", "/elgato/accessory-info", "").ok()?;
                let about = json(&about.1).ok()?;
                let own = ["displayName", "productName"].map(|k| about[k].as_str());
                let own = own.into_iter().flatten().find(|n| !n.is_empty());
                name = shown(own.unwrap_or(&name), "Elgato light");
                parts = strip(1);
            }
            Some(found(name, maker, address, parts))
        }
        Heard::Govee {
            model,
            id,
            at,
            segments,
        } => {
            let known = GOVEE_MODELS.iter().find(|m| m.0 == model).map(|m| m.1);
            let leds = if segments {
                known.unwrap_or(GOVEE_USUAL)
            } else {
                1
            };
            let rest = if segments { "" } else { "one" };
            let host = at.ip().to_string();
            Some(Found {
                guessed: segments && known.is_none(),
                ..found(
                    format!("Govee {model} {id}"),
                    Maker::Govee,
                    address(Maker::Govee, &host, at.port(), super::govee::PORT, rest),
                    strip(leds),
                )
            })
        }
        Heard::Lifx { serial, at } => {
            let s = udp(&at.ip().to_string(), at.port()).ok()?;
            let label = |m: &[u8]| {
                let (kind, _, p) = lifx::read(m)?;
                let text = p.get(..32)?.split(|b| *b == 0).next()?;
                (kind == 25).then(|| String::from_utf8_lossy(text).into_owned())
            };
            let name = asked(&s, &lifx::message(23, serial, 2, &[]), label).unwrap_or_default();
            let zones = lifx::zone_count(&s, serial).filter(|n| *n > 1);
            let mut rest: String = serial.iter().map(|b| format!("{b:02x}")).collect();
            rest += if zones.is_some() { "z" } else { "" };
            let host = at.ip().to_string();
            Some(found(
                shown(&name, "LIFX light"),
                Maker::Lifx,
                address(Maker::Lifx, &host, at.port(), lifx::PORT, &rest),
                strip(zones.unwrap_or(1).min(1500)),
            ))
        }
        Heard::Wiz { mac, at } => {
            let s = udp(&at.ip().to_string(), at.port()).ok()?;
            let ask = br#"{"method":"getSystemConfig","params":{}}"#;
            let model = |p: &[u8]| {
                let v = json(p).ok()?;
                v["result"]["moduleName"].as_str().map(str::to_string)
            };
            // plugs and white bulbs answer too; a colour bulb's model says RGB
            let colours = asked(&s, ask, model).map_or(true, |m| m.contains("RGB"));
            let end = mac.get(mac.len().saturating_sub(4)..).unwrap_or_default();
            let host = at.ip().to_string();
            colours.then(|| {
                found(
                    format!("WiZ {}", end.to_uppercase()),
                    Maker::Wiz,
                    address(Maker::Wiz, &host, at.port(), wiz::PORT, ""),
                    strip(1),
                )
            })
        }
        Heard::Kasa { name, at } => Some(found(
            shown(&name, "Kasa light"),
            Maker::Kasa,
            address(Maker::Kasa, &at.ip().to_string(), at.port(), kasa::PORT, ""),
            strip(1),
        )),
    }
}

/// The address and parts of the light at `address` once it was paired: its panels or lamps.
pub fn parts(address: &str, key: &str) -> io::Result<(String, Vec<Part>)> {
    let to = at(address).ok_or(io::ErrorKind::InvalidInput)?;
    if to.maker == Maker::Hue {
        let lamps = hue::lamps(&to, key)?;
        let ids: Vec<String> = lamps.iter().map(|l| l.0.to_string()).collect();
        let lamp = |(_, name): (u32, String)| Part {
            name: shown(&name, "Lamp"),
            leds: 1,
            spots: Vec::new(),
        };
        let parts = lamps.into_iter().map(lamp).collect();
        return Ok((
            format!("{}/{}", super::key_name(address), ids.join(",")),
            parts,
        ));
    }
    let http = Http::new(&to.host, to.port.unwrap_or(nanoleaf::PORT), false)?;
    let info = json(&http.ask("GET", &format!("/api/v1/{key}"), "")?.1)?;
    let mut spots: Vec<[f32; 2]> = nanoleaf::panels(&info).into_iter().map(|p| p.1).collect();
    // from the middle of what they cover
    let edge = |i: usize, f: fn(f32, f32) -> f32| spots.iter().map(|s| s[i]).reduce(f);
    let middle =
        [0, 1].map(|i| (edge(i, f32::min).unwrap_or(0.0) + edge(i, f32::max).unwrap_or(0.0)) / 2.0);
    for s in &mut spots {
        *s = [s[0] - middle[0], s[1] - middle[1]];
    }
    let part = Part {
        name: "Panels".into(),
        leds: spots.len() as u16,
        spots,
    };
    Ok((address.into(), vec![part]))
}

/// One way of asking: the sockets it asks from, where to and what.
struct Asking {
    sockets: Vec<UdpSocket>,
    to: String,
    ask: Vec<Vec<u8>>,
}

fn askings() -> Vec<Asking> {
    let services: Vec<Vec<u8>> = SERVICES.iter().map(|s| question(s)).collect();
    let ways: [(&str, &str, u16, Vec<Vec<u8>>); 5] = [
        ("mdns", "224.0.0.251:5353", 0, services),
        // every Govee light answers to this port of the PC, open while the search runs
        (
            "govee",
            "239.255.255.250:4001",
            4002,
            vec![GOVEE_ASK.to_vec()],
        ),
        (
            "lifx",
            "255.255.255.255:56700",
            0,
            vec![lifx::message(lifx::GET_SERVICE, [0; 6], 0, &[])],
        ),
        (
            "wiz",
            "255.255.255.255:38899",
            0,
            vec![wiz::ASK.as_bytes().to_vec()],
        ),
        (
            "kasa",
            "255.255.255.255:9999",
            0,
            vec![kasa::mixed(kasa::ASK.as_bytes())],
        ),
    ];
    #[cfg(feature = "sim")]
    let own = [IpAddr::from([127, 0, 0, 1])];
    #[cfg(not(feature = "sim"))]
    let own: Vec<IpAddr> = {
        let host = std::env::var("COMPUTERNAME").unwrap_or_default();
        let own = (host.as_str(), 0).to_socket_addrs().into_iter().flatten();
        own.map(|a| a.ip()).filter(IpAddr::is_ipv4).collect()
    };
    ways.into_iter()
        .filter_map(|(_way, to, port, ask)| {
            // a simulation asks only where its world says, on this PC
            #[cfg(feature = "sim")]
            let (to, port) = {
                let _ = (to, port);
                let w = shimmer_platform::sim::world();
                (w["network"][_way].as_str()?.to_string(), 0)
            };
            let open = |ip: &IpAddr| {
                let s = UdpSocket::bind((*ip, port)).ok()?;
                s.set_nonblocking(true).ok()?;
                s.set_broadcast(true).ok()?;
                Some(s)
            };
            Some(Asking {
                sockets: own.iter().filter_map(open).collect(),
                to: to.into(),
                ask,
            })
        })
        .collect()
}

/// Takes in packet `p` from `from`.
fn hear(p: &[u8], from: SocketAddr, s: &UdpSocket, heard: &mut Vec<Heard>) {
    let new = if let Some((service, name, host, port)) = answer(p) {
        let usual = [80, nanoleaf::PORT, 443, elgato::PORT][service];
        Heard::Service {
            service,
            name,
            host,
            at: SocketAddr::new(from.ip(), port.unwrap_or(usual)),
        }
    } else if let Some((kind, serial, rest)) = lifx::read(p) {
        let port = (rest.get(1..5)).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
        // the service on UDP
        if kind != 3 || rest.first() != Some(&1) {
            return;
        }
        let port = port.and_then(|p| u16::try_from(p).ok());
        Heard::Lifx {
            serial,
            at: SocketAddr::new(from.ip(), port.unwrap_or(lifx::PORT)),
        }
    } else if let Some(mac) = wiz::pilot(p) {
        let mac = mac.get("mac").and_then(|m| m.as_str()).unwrap_or_default();
        Heard::Wiz {
            mac: mac.into(),
            at: from,
        }
    } else if let Some((name, _)) = (json(&kasa::unmixed(p)).ok()).and_then(|v| kasa::about(&v)) {
        Heard::Kasa { name, at: from }
    } else if let Ok(v) = json(p) {
        let (msg, data) = (&v["msg"]["cmd"], &v["msg"]["data"]);
        if msg == "scan" {
            let text = |k: &str| data[k].as_str().unwrap_or_default().to_string();
            let id: String = text("device").replace(':', "");
            let end = id.get(id.len().saturating_sub(4)..).unwrap_or_default();
            // answered as the scan is, where it takes commands
            let port = data["port"].as_u64().and_then(|p| u16::try_from(p).ok());
            let at = SocketAddr::new(from.ip(), port.unwrap_or(super::govee::PORT));
            let _ = s.send_to(GOVEE_SEGMENTS, at);
            Heard::Govee {
                model: text("sku").chars().take(8).collect(),
                id: end.to_uppercase(),
                at,
                segments: false,
            }
        } else if msg == "status" && data["pt"].is_string() {
            for h in heard.iter_mut() {
                if let Heard::Govee { at, segments, .. } = h
                    && at.ip() == from.ip()
                {
                    *segments = true;
                }
            }
            return;
        } else {
            return;
        }
    } else {
        return;
    };
    let place = |h: &Heard| match h {
        Heard::Service { service, at, .. } => (*service, *at),
        Heard::Govee { at, .. } => (10, *at),
        Heard::Lifx { at, .. } => (11, *at),
        Heard::Wiz { at, .. } => (12, *at),
        Heard::Kasa { at, .. } => (13, *at),
    };
    if heard.len() < MOST && heard.iter().all(|h| place(h) != place(&new)) {
        heard.push(new);
    }
}

/// The lights that answer, by name; takes a few seconds, so call it on its own thread.
pub fn find() -> Vec<Found> {
    let ways = askings();
    let mut heard = Vec::new();
    let (start, mut asked) = (Instant::now(), 0);
    let mut p = vec![0; 9000];
    while start.elapsed() < LISTEN {
        // asked twice, as a packet can get lost
        let again = start.elapsed() >= LISTEN / 3 * asked && asked < 2;
        asked += u32::from(again);
        for w in &ways {
            for s in &w.sockets {
                for ask in w.ask.iter().filter(|_| again) {
                    let _ = s.send_to(ask, &w.to);
                }
                while let Ok((n, from)) = s.recv_from(&mut p) {
                    hear(&p[..n], from, s, &mut heard);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(ways);
    let asking: Vec<_> = heard
        .into_iter()
        .map(|h| std::thread::spawn(move || details(h)))
        .collect();
    let mut found: Vec<Found> = asking
        .into_iter()
        .filter_map(|t| t.join().ok().flatten())
        .collect();
    found.sort_by(|a, b| (&a.name, &a.address).cmp(&(&b.name, &b.address)));
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An answer as a light sends it: the question again, then PTR, SRV and A records whose names
    /// point back into the packet.
    fn reply() -> Vec<u8> {
        let mut p = question("_wled");
        p[2] = 0x84;
        p[7] = 1; // one answer
        p[11] = 2; // two additional records
        // PTR of the question's name (at 12): "Desk" + that name
        p.extend([0xC0, 12, 0, 12, 0, 1, 0, 0, 0, 10, 0, 7, 4]);
        let instance = p.len() as u8 - 1;
        p.extend(b"Desk");
        p.extend([0xC0, 12]);
        // SRV of the instance: priority, weight, port 80, host "WLED-Desk.local"
        p.extend([0xC0, instance, 0, 33, 0, 1, 0, 0, 0, 10, 0, 18]);
        p.extend([0, 0, 0, 0, 0, 80, 9]);
        let host = p.len() as u8 - 1;
        p.extend(b"WLED-Desk");
        p.extend([0xC0, 23]); // "local" in the question
        p.extend([0xC0, host, 0, 1, 0, 1, 0, 0, 0, 10, 0, 4, 10, 0, 0, 7]);
        p
    }

    #[test]
    fn a_lights_answer_gives_its_host_and_port_and_damaged_ones_nothing_bad() {
        assert_eq!(
            answer(&reply()),
            Some((0, "Desk".into(), "wled-desk.local".into(), Some(80)))
        );
        assert_eq!(answer(&question("_wled")), None, "a question is no answer");
        let whole = reply();
        for n in 0..whole.len() {
            let _ = answer(&whole[..n]);
        }
        // a name pointing at itself
        let mut looped = whole.clone();
        let at = question("_wled").len();
        (looped[at], looped[at + 1]) = (0xC0, at as u8);
        assert_eq!(answer(&looped), None);
        // every byte changed in turn
        for i in 0..whole.len() {
            for v in [0, 1, 63, 64, 192, 255] {
                let mut p = whole.clone();
                p[i] = v;
                let _ = answer(&p);
            }
        }
    }

    #[test]
    fn an_address_keeps_only_what_is_unusual() {
        let a = |port, rest| address(Maker::Lifx, "10.0.0.7", port, lifx::PORT, rest);
        assert_eq!(a(56700, "d073d5010203"), "lifx:10.0.0.7/d073d5010203");
        assert_eq!(a(4000, ""), "lifx:10.0.0.7:4000");
    }
}
