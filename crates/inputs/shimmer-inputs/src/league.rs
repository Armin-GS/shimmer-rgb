//! League of Legends' live client data: JSON the game serves on https://127.0.0.1:2999 during a
//! match. Health, resource and level are read four times a second while an effect asks.

use serde_json::Value;
use shimmer_effects::{Game, Kind, clock, posted, set_game};
use std::ffi::c_void;
use std::net::{Ipv4Addr, TcpStream};
use std::time::{Duration, Instant};
use windows::Win32::Networking::WinHttp::*;
use windows::core::{Error, PCWSTR, w};

static LEASE: crate::Lease = crate::Lease::new(crate::GAMES);

/// The game's port; a simulated game answers without TLS.
const PORT: u16 = if cfg!(feature = "sim") { 32999 } else { 2999 };
const FLAGS: WINHTTP_OPEN_REQUEST_FLAGS = if cfg!(feature = "sim") {
    WINHTTP_OPEN_REQUEST_FLAGS(0)
} else {
    WINHTTP_FLAG_SECURE
};

/// Largest answer read, in bytes.
const MAX_ANSWER: usize = 256 * 1024;

/// Keeps the data read for about a second.
pub fn want() {
    LEASE.want("league", || {
        crate::serve("League of Legends' live data", &LEASE, capture, || {
            set_game(Kind::League, Game::default())
        })
    });
}

/// A WinHTTP handle, closed when dropped.
struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> windows::core::Result<Self> {
        if h.is_null() {
            Err(Error::from_thread())
        } else {
            Ok(Handle(h))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a handle WinHTTP gave, closed once
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Reads the data until nothing asked for a second. No answer means no match, not a failure.
fn capture() -> windows::core::Result<()> {
    // SAFETY: plain WinHTTP calls on handles this function owns
    let connection = unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Shimmer RGB"),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 300, 300, 300, 300)?;
        (
            Handle::new(WinHttpConnect(session.0, w!("127.0.0.1"), PORT, 0))?,
            session,
        )
    };
    let mut asked = Instant::now();
    loop {
        if LEASE.asked() {
            asked = Instant::now();
        } else if asked.elapsed() > Duration::from_secs(1) {
            set_game(Kind::League, Game::default());
            return Ok(());
        }
        // WinHTTP takes about 2 s to give up on a closed port, whatever its timeouts
        let open = TcpStream::connect_timeout(
            &(Ipv4Addr::LOCALHOST, PORT).into(),
            Duration::from_millis(300),
        )
        .is_ok();
        let g = if open {
            fetch(connection.0.0)
                .map(|body| state(&body))
                .unwrap_or_default()
        } else {
            Game::default()
        };
        let g = crate::game_state::moments(&posted(Kind::League), g, clock());
        set_game(Kind::League, g);
        std::thread::sleep(if g.live {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(1)
        });
    }
}

/// The answer of `/liveclientdata/activeplayer`; None when the game does not answer.
fn fetch(connection: *mut c_void) -> Option<Vec<u8>> {
    // SAFETY: the request handle is this function's; reads go into `chunk` within its length
    unsafe {
        let request = Handle::new(WinHttpOpenRequest(
            connection,
            w!("GET"),
            w!("/liveclientdata/activeplayer"),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            FLAGS,
        ))
        .ok()?;
        // shortcut: the game's certificate is not checked; only 127.0.0.1 is asked
        let flags = SECURITY_FLAG_IGNORE_UNKNOWN_CA
            | SECURITY_FLAG_IGNORE_CERT_CN_INVALID
            | SECURITY_FLAG_IGNORE_CERT_DATE_INVALID;
        let set = WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_SECURITY_FLAGS,
            Some(&flags.to_ne_bytes()),
        );
        if FLAGS == WINHTTP_FLAG_SECURE {
            set.ok()?;
        }
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;
        let (mut body, mut chunk) = (Vec::new(), [0u8; 8192]);
        loop {
            let mut n = 0;
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut n,
            )
            .ok()?;
            if n == 0 || body.len() + n as usize > MAX_ANSWER {
                break;
            }
            body.extend_from_slice(&chunk[..n as usize]);
        }
        Some(body)
    }
}

/// Parses an answer: health and resource as shares of their maximum. Live only with
/// `championStats`, which is missing while loading. Health 0 is dead.
fn state(body: &[u8]) -> Game {
    let Ok(v) = serde_json::from_slice::<Value>(body) else {
        return Game::default();
    };
    let s = &v["championStats"];
    let share = |now: &str, full: &str| match (s[now].as_f64(), s[full].as_f64()) {
        (Some(n), Some(f)) if f > 0.0 => (n / f).clamp(0.0, 1.0) as f32,
        _ => 0.0,
    };
    Game {
        live: s.is_object(),
        health: share("currentHealth", "maxHealth"),
        mana: share("resourceValue", "resourceMax"),
        level: v["level"].as_f64().unwrap_or(0.0) as f32,
        ..Game::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_and_resource_are_shares_of_their_maximum() {
        let body = br#"{"championStats":{"currentHealth":450.0,"maxHealth":600.0,"resourceType":"MANA","resourceValue":100.0,"resourceMax":400.0},"level":3}"#;
        assert_eq!(
            state(body),
            Game {
                live: true,
                health: 0.75,
                mana: 0.25,
                level: 3.0,
                ..Game::default()
            }
        );
        let no_resource = br#"{"championStats":{"currentHealth":0.0,"maxHealth":600.0,"resourceType":"NONE","resourceValue":0.0,"resourceMax":0.0}}"#;
        assert_eq!(
            state(no_resource),
            Game {
                live: true,
                ..Game::default()
            },
            "dead, and no resource"
        );
        assert!(
            !state(br#"{"errorCode":"RESOURCE_NOT_FOUND","httpStatus":404}"#).live,
            "loading"
        );
        assert!(!state(b"").live);
    }
}
