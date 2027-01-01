//! Lights the ARGB headers one at a time. Volatile commands only.
//!   fusion2_probe <header 1-3> blink        blinks the header for 8 s, then turns all off
//!   fusion2_probe <header 1-3> from <led>   leaves LEDs <led> to 31 (counted from 0) dim white,
//!                                           the rest off
//!   fusion2_probe off                       every zone off
//!   fusion2_probe takeover                  the start sequence, one numbered stage at a time

use shimmer_devices::vendors::gigabyte_fusion2::{Fusion2, Header, PIDS, USAGE, USAGE_PAGE, VID};
use std::{env, io, thread, time::Duration};

const LEDS: usize = 32; // the most for LED-count code 0
const DIM_WHITE: [u8; 3] = [48, 48, 48];

fn main() -> io::Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let bad = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: fusion2_probe <1-3> blink | <1-3> from <led> | off | takeover",
        )
    };
    if let Some(app) = shimmer_platform::running(&shimmer_platform::CONFLICTING_APPS)? {
        return Err(io::Error::other(format!(
            "{app} is running and would override these tests; close it first"
        )));
    }
    let (dev, pid) = shimmer_transport::open_hid(VID, &PIDS, USAGE_PAGE, USAGE)?;
    let mut f = Fusion2::new(dev, pid);
    if args.first().map(String::as_str) == Some("off") {
        return f.stop();
    }
    if args.first().map(String::as_str) == Some("takeover") {
        return takeover(&mut f);
    }
    let header = match args.first().map(String::as_str) {
        Some("1") => Header::Argb1,
        Some("2") => Header::Argb2,
        Some("3") => Header::Argb3,
        _ => return Err(bad()),
    };
    let order = f.info()?.channel_order[header as usize]
        .ok_or_else(|| io::Error::other("no channel order for this header"))?;
    f.stop()?;
    match args.get(1).map(String::as_str) {
        Some("blink") => {
            for _ in 0..8 {
                f.stream(header, order, &[DIM_WHITE; LEDS])?;
                f.commit()?;
                thread::sleep(Duration::from_millis(500));
                f.stream(header, order, &[[0; 3]; LEDS])?;
                f.commit()?;
                thread::sleep(Duration::from_millis(500));
            }
            f.stop()
        }
        Some("from") => {
            let first: usize = args
                .get(2)
                .and_then(|s| s.parse().ok())
                .filter(|&n| n < LEDS)
                .ok_or_else(bad)?;
            let mut frame = [[0u8; 3]; LEDS];
            frame[first..].fill(DIM_WHITE);
            f.stream(header, order, &frame)?;
            f.commit() // stays lit until the next run
        }
        _ => Err(bad()),
    }
}

/// Runs the start sequence in stages 8 s apart, printing each.
fn takeover<H: shimmer_transport::Hid>(f: &mut Fusion2<H>) -> io::Result<()> {
    let orders = f.info()?.channel_order;
    let wait = |s| thread::sleep(Duration::from_secs(s));
    println!("0. nothing sent yet: is the board's own effect running?");
    wait(8);
    if f.has_lamp_array() {
        f.lamp_array_off()?;
        println!("1. LampArray mode off (48 00)");
    } else {
        println!("1. (this controller has no LampArray mode)");
    }
    wait(8);
    f.clear_effects()?;
    println!("2. every effect register emptied and applied");
    wait(8);
    f.start()?;
    for (h, header) in [Header::Argb1, Header::Argb2, Header::Argb3]
        .into_iter()
        .enumerate()
    {
        let order = orders[header as usize]
            .ok_or_else(|| io::Error::other(format!("no channel order for header {}", h + 1)))?;
        f.stream(header, order, &[DIM_WHITE; LEDS])?;
    }
    f.commit()?;
    println!("3. built-in effects off, headers 1 to 3 dim white: does it stay white for 20 s?");
    wait(20);
    f.stop()?;
    println!("4. every zone off");
    Ok(())
}
