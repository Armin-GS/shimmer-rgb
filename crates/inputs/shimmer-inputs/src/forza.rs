//! Forza Motorsport and Forza Horizon telemetry (Data Out): UDP packets to 127.0.0.1:`PORT`, the
//! address set in the game's options. The port is open only while an effect asks.

use shimmer_effects::{Game, Kind, clock, posted, set_game};
use std::net::{Ipv4Addr, UdpSocket};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::E_FAIL;

/// The UDP port on 127.0.0.1.
pub const PORT: u16 = if cfg!(feature = "sim") { 39471 } else { 29471 };
/// Time without a packet after which the state is cleared.
const QUIET: Duration = Duration::from_secs(2);

static LEASE: crate::Lease = crate::Lease::new(crate::GAMES);

/// Keeps the port open for about a second.
pub fn want() {
    LEASE.want("forza", || {
        crate::serve("Forza's Data Out", &LEASE, capture, || {
            set_game(Kind::Forza, Game::default())
        })
    });
}

/// Receives packets until nothing asked for a second.
fn capture() -> windows::core::Result<()> {
    let failed = |e: std::io::Error| windows::core::Error::new(E_FAIL, format!("port {PORT}: {e}"));
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, PORT)).map_err(failed)?;
    socket
        .set_read_timeout(Some(Duration::from_millis(250)))
        .map_err(failed)?;
    let (mut asked, mut heard) = (Instant::now(), None::<Instant>);
    let mut packet = [0u8; 512];
    loop {
        if LEASE.asked() {
            asked = Instant::now();
        } else if asked.elapsed() > Duration::from_secs(1) {
            set_game(Kind::Forza, Game::default());
            return Ok(());
        }
        if let Ok(n) = socket.recv(&mut packet) {
            let (prev, mut g) = (posted(Kind::Forza), state(&packet[..n]));
            g.shifted_at = match prev.live && g.gear != prev.gear {
                true => clock(),
                false => prev.shifted_at,
            };
            set_game(Kind::Forza, g);
            heard = Some(Instant::now());
        } else if heard.is_some_and(|t| t.elapsed() > QUIET) {
            heard = None;
            set_game(Kind::Forza, Game::default());
        }
    }
}

/// Parses a packet (little endian): `IsRaceOn` (s32 at 0); maximum, idle and current engine speed
/// (f32 at 8, 12, 16); combined tyre slip (four f32 from 180; over 1: grip lost). Formats over 232
/// bytes have a second block at 232 (at 244 in the 324-byte format) with speed (f32 at 12, m/s),
/// throttle, brake and gear (u8 at 71, 72, 75). Revs run from idle (0) to the maximum (1).
fn state(p: &[u8]) -> Game {
    let at = |i: usize| p.get(i..i + 4).map(|b| [b[0], b[1], b[2], b[3]]);
    let (Some(on), Some(max), Some(idle), Some(now)) = (at(0), at(8), at(12), at(16)) else {
        return Game::default();
    };
    let [max, idle, now] = [max, idle, now].map(f32::from_le_bytes);
    let revs = if max > idle {
        ((now - idle) / (max - idle)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let f = |i: usize| at(i).map_or(0.0, f32::from_le_bytes);
    let slip = (180..196).step_by(4).map(f).fold(0.0, f32::max);
    let second = if p.len() == 324 { 244 } else { 232 };
    let byte = |i: usize| p.get(second + i).map_or(0.0, |&b| f32::from(b));
    Game {
        live: i32::from_le_bytes(on) == 1,
        revs,
        slip: (slip - 1.0).clamp(0.0, 1.0),
        speed: f(second + 12),
        throttle: byte(71) / 255.0,
        brake: byte(72) / 255.0,
        gear: byte(75),
        ..Game::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(on: i32, max: f32, idle: f32, now: f32) -> Vec<u8> {
        let mut p = on.to_le_bytes().to_vec();
        p.extend(7u32.to_le_bytes());
        for v in [max, idle, now] {
            p.extend(v.to_le_bytes());
        }
        p.resize(324, 0);
        p
    }

    #[test]
    fn revs_run_from_idle_to_the_maximum() {
        assert_eq!(
            state(&packet(1, 8000.0, 1000.0, 4500.0)),
            Game {
                live: true,
                revs: 0.5,
                ..Game::default()
            }
        );
        assert_eq!(
            state(&packet(1, 8000.0, 1000.0, 9000.0)).revs,
            1.0,
            "past the maximum"
        );
        assert!(!state(&packet(0, 8000.0, 1000.0, 4500.0)).live, "in a menu");
        assert_eq!(state(&packet(1, 0.0, 0.0, 0.0)).revs, 0.0, "no engine data");
        assert_eq!(state(&[1, 0, 0]), Game::default(), "too short");
        let mut p = packet(1, 8000.0, 1000.0, 4500.0);
        p[184..188].copy_from_slice(&1.5f32.to_le_bytes());
        p[256..260].copy_from_slice(&30.0f32.to_le_bytes());
        (p[244 + 71], p[244 + 72], p[244 + 75]) = (255, 51, 4);
        let g = state(&p);
        assert_eq!(
            (g.slip, g.speed, g.throttle, g.brake, g.gear),
            (0.5, 30.0, 1.0, 0.2, 4.0)
        );
        assert_eq!(
            state(&p[..311]).speed,
            0.0,
            "the 311-byte format reads from 232"
        );
    }
}
