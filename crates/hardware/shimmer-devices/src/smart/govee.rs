//! Govee lights over the interface behind "LAN Control" in Govee's app: JSON packets to UDP port
//! 4003. A light that takes a colour per segment gets them in the frames it takes while its
//! streaming mode is on; one that does not ("/one" in its address) gets one colour.

use super::{At, Lamp, Rgb, one, udp};
use std::io;
use std::net::UdpSocket;
use std::time::Duration;

pub const PORT: u16 = 4003;
const START: [u8; 4] = [0, 1, 0xB1, 1];
const STOP: [u8; 4] = [0, 1, 0xB1, 0];
/// Most segments in one frame.
const MOST: usize = 255;

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let v = (0..3).fold(0, |v, i| v << 8 | u32::from(*c.get(i).unwrap_or(&0)));
        for i in 0..4 {
            match i <= c.len() {
                true => out.push(LETTERS[(v >> (18 - 6 * i)) as usize & 63] as char),
                false => out.push('='),
            }
        }
    }
    out
}

/// A streaming command: BB, `body` and the exclusive or of all bytes before it.
fn stream(body: &[u8]) -> String {
    let mut p = vec![0xBB];
    p.extend(body);
    p.push(p.iter().fold(0, |x, b| x ^ b));
    format!(
        r#"{{"msg":{{"cmd":"razer","data":{{"pt":"{}"}}}}}}"#,
        base64(&p)
    )
}

fn frame(colours: &[Rgb]) -> String {
    let colours = &colours[..colours.len().min(MOST)];
    let [hi, lo] = (2 + 3 * colours.len() as u16).to_be_bytes();
    // 1: the light spreads the colours over the segments it has
    let mut body = vec![hi, lo, 0xB0, 1, colours.len() as u8];
    body.extend(colours.as_flattened());
    stream(&body)
}

fn turn(on: bool) -> String {
    let v = u8::from(on);
    format!(r#"{{"msg":{{"cmd":"turn","data":{{"value":{v}}}}}}}"#)
}

fn colour([r, g, b]: Rgb) -> String {
    format!(
        r#"{{"msg":{{"cmd":"colorwc","data":{{"color":{{"r":{r},"g":{g},"b":{b}}},"colorTemInKelvin":0}}}}}}"#
    )
}

pub struct Light {
    socket: UdpSocket,
    segments: bool,
    on: bool,
    /// Frames still to be repeated after the streaming mode was asked for.
    again: u8,
}

/// How often a frame is sent after a check, as the light loses those that come while it goes into
/// its streaming mode.
const REPEAT: u8 = 3;

impl Light {
    pub fn open(at: &At) -> io::Result<Self> {
        let mut l = Self {
            socket: udp(&at.host, at.port.unwrap_or(PORT))?,
            segments: at.rest != "one",
            on: false,
            again: 0,
        };
        l.start()?;
        Ok(l)
    }

    fn start(&mut self) -> io::Result<()> {
        self.on = true;
        self.send(turn(true))?;
        if self.segments {
            self.send(stream(&START))?;
            // frames sent sooner are lost
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }

    fn send(&self, text: String) -> io::Result<()> {
        self.socket.send(text.as_bytes()).map(drop)
    }
}

impl Lamp for Light {
    fn show(&mut self, colours: &[Rgb]) -> io::Result<bool> {
        if self.segments {
            self.send(frame(colours))?;
            self.again = self.again.saturating_sub(1);
            return Ok(self.again == 0);
        }
        let c = one(colours);
        if (c != [0; 3]) != self.on {
            self.on = !self.on;
            self.send(turn(self.on))?;
        }
        if self.on {
            self.send(colour(c))?;
        }
        Ok(true)
    }

    fn gap(&self) -> Duration {
        Duration::from_millis(if self.segments { 50 } else { 100 })
    }

    fn check(&mut self) -> io::Result<bool> {
        // it leaves the streaming mode by itself, when its app or schedule switches it, and when
        // its power is cut; it tells its state only to a port the PC does not keep open
        if self.segments {
            self.send(stream(&START))?;
            self.again = REPEAT;
        }
        Ok(true)
    }

    fn restore(&mut self) {
        // out of the streaming mode it shows its own scene again
        let _ = self.send(if self.segments {
            stream(&STOP)
        } else {
            turn(false)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_match_the_ones_worked_out_by_hand() {
        let pt = |s: &str| format!(r#"{{"msg":{{"cmd":"razer","data":{{"pt":"{s}"}}}}}}"#);
        assert_eq!(stream(&START), pt("uwABsQEK"));
        assert_eq!(stream(&STOP), pt("uwABsQAL"));
        assert_eq!(
            frame(&[[255, 0, 0], [0, 0, 255]]),
            pt("uwAIsAEC/wAAAAD/AA==")
        );
        assert_eq!(
            colour([18, 52, 86]),
            r#"{"msg":{"cmd":"colorwc","data":{"color":{"r":18,"g":52,"b":86},"colorTemInKelvin":0}}}"#
        );
        assert_eq!(turn(false), r#"{"msg":{"cmd":"turn","data":{"value":0}}}"#);
    }
}
