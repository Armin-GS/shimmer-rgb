//! Reading small HTTP posts.

use std::io::{self, Read};
use std::net::TcpStream;
use std::time::Duration;

/// Largest post read, in bytes.
const MAX_POST: usize = 64 * 1024;

/// The body of an HTTP post; None when it is too large or cut short.
pub(crate) fn read(stream: &mut TcpStream) -> io::Result<Option<Vec<u8>>> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut buf = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 || buf.len() + n > MAX_POST {
            return Ok(None);
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let total = (end + 4).saturating_add(content_length(&buf[..end]).unwrap_or(0));
            if total > MAX_POST {
                return Ok(None);
            }
            while buf.len() < total {
                let n = stream.read(&mut chunk)?;
                if n == 0 {
                    return Ok(None);
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            return Ok(Some(buf[end + 4..total].to_vec()));
        }
    }
}

fn content_length(head: &[u8]) -> Option<usize> {
    let head = std::str::from_utf8(head).ok()?;
    head.lines().find_map(|l| {
        let (name, value) = l.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("content-length")
            .then(|| value.trim().parse().ok())?
    })
}
