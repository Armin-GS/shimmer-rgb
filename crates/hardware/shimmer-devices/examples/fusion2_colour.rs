//! Streams dim red, green and blue to ARGB headers 1 to 3 (32 LEDs each) for 15 seconds, then
//! hands them back to the board's built-in effects. Volatile commands only.

use shimmer_devices::vendors::gigabyte_fusion2::{Fusion2, Header, PIDS, USAGE, USAGE_PAGE, VID};
use std::{thread, time::Duration};

fn main() -> std::io::Result<()> {
    let (dev, pid) = shimmer_transport::open_hid(VID, &PIDS, USAGE_PAGE, USAGE)?;
    let mut f = Fusion2::new(dev, pid);
    let info = f.info()?;
    let plan = [
        (Header::Argb1, [64, 0, 0]),
        (Header::Argb2, [0, 64, 0]),
        (Header::Argb3, [0, 0, 64]),
    ];
    for second in 0..15 {
        for (header, colour) in plan {
            if let Some(order) = info.channel_order[header as usize] {
                f.stream(header, order, &[colour; 32])?;
            }
        }
        f.commit()?;
        if second == 0 {
            println!("streaming: ARGB 1 red, ARGB 2 green, ARGB 3 blue");
        }
        thread::sleep(Duration::from_secs(1));
    }
    f.stop()?;
    println!("handed back to the built-in effects");
    Ok(())
}
