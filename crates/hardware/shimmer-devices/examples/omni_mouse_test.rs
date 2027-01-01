//! Reads the pair list of the ROG Omni receiver and the mouse's lighting, shows dim cyan for 8
//! seconds and restores the lighting. Saves nothing to the mouse; the driver's allowlist refuses
//! the save command.

use shimmer_devices::vendors::asus::mouse::{
    AuraMouse, OMNI_MOUSE_PAGE, OMNI_PID, OMNI_RECEIVER_PAGE, OMNI_REPORT_ID, VID, paired,
};
use std::{io, thread, time::Duration};

fn main() -> io::Result<()> {
    if let Some(app) = shimmer_platform::running(&shimmer_platform::CONFLICTING_APPS)? {
        return Err(io::Error::other(format!(
            "{app} is running and would interfere; close it first"
        )));
    }
    // shortcut: takes the first Omni receiver
    let (mut receiver, _) = shimmer_transport::open_hid(VID, &[OMNI_PID], OMNI_RECEIVER_PAGE, 1)?;
    let ids = paired(&mut receiver)?;
    println!(
        "paired: {}",
        ids.iter()
            .map(|p| format!("{p:04X}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if !ids.contains(&0x1A72) {
        return Err(io::Error::other(
            "no Gladius III AimPoint (1A72) paired to this receiver",
        ));
    }
    let (dev, _) = shimmer_transport::open_hid(VID, &[OMNI_PID], OMNI_MOUSE_PAGE, 1)?;
    let mut mouse = AuraMouse::new(dev, OMNI_REPORT_ID);
    let saved: Vec<_> = (0..3)
        .map(|zone| mouse.lighting(zone))
        .collect::<io::Result<_>>()?;
    println!("current lighting (mode, brightness, R, G, B, direction, random, speed): {saved:?}");
    mouse.set_lighting(3, [0x00, 25, 0, 255, 255, 0, 0, 0])?; // static, 25%, cyan, all zones
    println!("dim cyan for 8 seconds");
    thread::sleep(Duration::from_secs(8));
    for (zone, l) in saved.into_iter().enumerate() {
        mouse.set_lighting(zone as u8, l)?;
    }
    println!("mouse lighting restored");
    Ok(())
}
