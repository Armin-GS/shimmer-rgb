//! Prints the Gigabyte Fusion 2 controller's own description. Sends only the read requests `60`
//! and `61`.

use shimmer_devices::vendors::gigabyte_fusion2::{Fusion2, PIDS, USAGE, USAGE_PAGE, VID};

fn main() -> std::io::Result<()> {
    let (dev, pid) = shimmer_transport::open_hid(VID, &PIDS, USAGE_PAGE, USAGE)?;
    let info = Fusion2::new(dev, pid).info()?;
    println!("product ID {pid:04X}\n{info:#?}");
    println!("Gen2 strip detection: {}", info.supports_gen2(pid));
    Ok(())
}
