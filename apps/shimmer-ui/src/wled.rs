//! Finds WLED lights on the local network, so nobody types an address: one multicast question
//! (DNS service discovery) from each of the PC's addresses, asked only when the user looks for lights,
//! then each light's own page for its name and LED count.

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

const SERVICE: [&str; 3] = ["_wled", "_tcp", "local"];
/// How long lights may take to answer.
const WAIT: Duration = Duration::from_millis(1500);
/// Most lights listed.
const MOST: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    /// What the setup keeps: its name on the network where that works, as its number can change.
    pub address: String,
    pub leds: u16,
}

/// Asks who offers `SERVICE`: one question, answered to the port it came from.
fn question() -> Vec<u8> {
    let mut q = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in SERVICE {
        q.push(label.len() as u8);
        q.extend(label.as_bytes());
    }
    q.extend([0, 0, 12, 0, 1]); // end of the name, PTR, internet
    q
}

/// The name at `at` in lower case, and where what follows it starts.
fn name(p: &[u8], mut at: usize) -> Option<(String, usize)> {
    let (mut out, mut after) = (String::new(), None);
    // a name may point back into the packet; a loop of pointers ends here
    for _ in 0..64 {
        let n = usize::from(*p.get(at)?);
        match n {
            0 => return Some((out.to_lowercase(), after.unwrap_or(at + 1))),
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

/// The host and port of the WLED light answering with `p`; none for any other packet.
fn answer(p: &[u8]) -> Option<(String, u16)> {
    let word = |at: usize| Some(u16::from_be_bytes([*p.get(at)?, *p.get(at + 1)?]));
    let service = SERVICE.join(".");
    let mut at = 12;
    for _ in 0..word(4)? {
        at = name(p, at)?.1 + 4;
    }
    let (mut offers, mut place) = (false, None);
    for _ in 0..u32::from(word(6)?) + u32::from(word(8)?) + u32::from(word(10)?) {
        // the records after a damaged one are lost, those before it count
        let Some((owner, a)) = name(p, at) else { break };
        let (Some(kind), Some(len)) = (word(a), word(a + 8)) else {
            break;
        };
        let data = a + 10;
        offers |= owner.ends_with(&service);
        if kind == 33 && owner.ends_with(&service) {
            place = Some((name(p, data + 6)?.0, word(data + 4)?));
        }
        at = data + usize::from(len);
    }
    offers.then(|| place.unwrap_or((String::new(), 80)))
}

/// What the light at `at` says of itself: its name and LED count.
fn info(at: SocketAddr) -> Option<(String, u16)> {
    let mut s = TcpStream::connect_timeout(&at, WAIT).ok()?;
    s.set_read_timeout(Some(WAIT)).ok()?;
    s.set_write_timeout(Some(WAIT)).ok()?;
    s.write_all(format!("GET /json/info HTTP/1.0\r\nHost: {}\r\n\r\n", at.ip()).as_bytes())
        .ok()?;
    let mut text = Vec::new();
    // an answer cut short by the end of the wait or the size limit is no JSON and is left out
    let _ = s.take(64 << 10).read_to_end(&mut text);
    let text = String::from_utf8_lossy(&text);
    let json = text.get(text.find('{')?..=text.rfind('}')?)?;
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let leds = v["leds"]["count"].as_u64()?;
    let leds = leds.clamp(1, u64::from(shimmer_config::MAX_NETWORK_LEDS)) as u16;
    let name = v["name"].as_str().unwrap_or_default().trim();
    let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
    Some((if name.is_empty() { "WLED".into() } else { name }, leds))
}

/// Where the question goes and the addresses it is asked from.
fn places() -> (Vec<IpAddr>, String) {
    #[cfg(feature = "sim")]
    return (
        vec![IpAddr::from([127, 0, 0, 1])],
        shimmer_platform::sim::text("wled"),
    );
    #[cfg(not(feature = "sim"))]
    {
        let host = std::env::var("COMPUTERNAME").unwrap_or_default();
        let own = (host.as_str(), 0).to_socket_addrs().into_iter().flatten();
        let own = own.map(|a| a.ip()).filter(IpAddr::is_ipv4).collect();
        (own, "224.0.0.251:5353".into())
    }
}

/// The WLED lights that answer, by name; takes a few seconds, so call it on its own thread.
pub fn find() -> Vec<Found> {
    let (own, to) = places();
    let sockets: Vec<UdpSocket> = own
        .into_iter()
        .filter_map(|ip| UdpSocket::bind((ip, 0)).ok())
        .filter(|s| s.set_nonblocking(true).is_ok())
        .collect();
    let mut heard: Vec<(SocketAddr, String)> = Vec::new();
    let (start, mut asked) = (Instant::now(), 0);
    let mut p = [0; 9000];
    while start.elapsed() < WAIT {
        // asked twice, as a packet can get lost
        if start.elapsed() >= WAIT / 3 * asked && asked < 2 {
            asked += 1;
            for s in &sockets {
                let _ = s.send_to(&question(), &to);
            }
        }
        for s in &sockets {
            while let Ok((n, from)) = s.recv_from(&mut p) {
                let Some((host, port)) = answer(&p[..n]) else {
                    continue;
                };
                let at = SocketAddr::new(from.ip(), port);
                if heard.len() < MOST && heard.iter().all(|h| h.0 != at) {
                    heard.push((at, host));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let asking: Vec<_> = heard
        .into_iter()
        .map(|(at, host)| {
            std::thread::spawn(move || {
                let (name, leds) = info(at)?;
                let known = (host.as_str(), 0).to_socket_addrs().ok();
                let known = known.is_some_and(|mut a| a.any(|a| a.ip() == at.ip()));
                let address = if known { host } else { at.ip().to_string() };
                Some(Found {
                    name,
                    address,
                    leds,
                })
            })
        })
        .collect();
    let mut found: Vec<Found> = asking
        .into_iter()
        .filter_map(|t| t.join().ok().flatten())
        .collect();
    found.sort_by(|a, b| (&a.name, &a.address).cmp(&(&b.name, &b.address)));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An answer as a light sends it: the question again, then PTR, SRV and A records whose names
    /// point back into the packet.
    fn reply() -> Vec<u8> {
        let mut p = question();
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
        assert_eq!(answer(&reply()), Some(("wled-desk.local".into(), 80)));
        assert_eq!(answer(&question()), None, "a question is no answer");
        let whole = reply();
        for n in 0..whole.len() {
            let _ = answer(&whole[..n]);
        }
        // a name pointing at itself
        let mut looped = whole.clone();
        let at = question().len();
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
}
