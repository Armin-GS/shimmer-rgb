//! Prints the LEDs of each Gen2 strip detected on ARGB headers 1 to 3, then turns every zone off.
//! Each header's scan ends with persistent lighting off (`47 00`).

use shimmer_devices::vendors::gigabyte_fusion2::{Fusion2, Header, PIDS, USAGE, USAGE_PAGE, VID};

fn main() -> std::io::Result<()> {
    let (dev, pid) = shimmer_transport::open_hid(VID, &PIDS, USAGE_PAGE, USAGE)?;
    let mut f = Fusion2::new(dev, pid);
    if !f.info()?.supports_gen2(pid) {
        println!("this controller reports no Gen2 strip detection");
    } else {
        for (n, header) in [Header::Argb1, Header::Argb2, Header::Argb3]
            .into_iter()
            .enumerate()
        {
            let segments = f.scan_strips(header)?;
            let total: u32 = segments.iter().map(|&s| u32::from(s)).sum();
            println!(
                "ARGB {}: {} segment(s) {:?}, {total} LEDs",
                n + 1,
                segments.len(),
                segments
            );
        }
    }
    f.stop()?;
    println!("all zones off");
    Ok(())
}
