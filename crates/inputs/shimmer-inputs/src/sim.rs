//! The inputs of a simulation (`docs/simulation.md`): sound, screen and key presses come from the
//! world file, so nothing on the real PC is listened to or looked at.

use crate::Lease;
use shimmer_effects::{Audio, BANDS, SCREEN, key_pressed, set_audio, set_screen};
use shimmer_platform::sim;
use std::time::{Duration, Instant};

/// Calls `each` every 20 ms until no frame asked for a second.
fn while_asked(lease: &Lease, mut each: impl FnMut()) {
    let mut asked = Instant::now();
    while asked.elapsed() <= Duration::from_secs(1) {
        if lease.asked() {
            asked = Instant::now();
        }
        each();
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `sound`: loudness, bass, middle and treble, 0 to 1; the narrow bands follow the three.
pub fn audio(lease: &Lease) -> windows::core::Result<()> {
    while_asked(lease, || {
        let w = sim::world();
        let v = |i: usize| w["sound"][i].as_f64().unwrap_or(0.0) as f32;
        set_audio(Audio {
            level: v(0),
            bass: v(1),
            mid: v(2),
            treble: v(3),
            bands: std::array::from_fn(|i| v(1 + i * 3 / BANDS)),
        });
    });
    set_audio(Audio::default());
    Ok(())
}

/// `screen`: columns of colours [r, g, b], left to right, each the full height.
pub fn screen(lease: &Lease) -> windows::core::Result<()> {
    let mut cells = [[0u8; 3]; SCREEN.0 * SCREEN.1];
    while_asked(lease, || {
        let w = sim::world();
        let columns = w["screen"].as_array().map_or(&[][..], |c| c);
        for (i, c) in cells.iter_mut().enumerate() {
            let at = columns.get(i % SCREEN.0 * columns.len() / SCREEN.0);
            *c = std::array::from_fn(|k| at.and_then(|a| a[k].as_u64()).unwrap_or(0) as u8);
        }
        set_screen(&cells);
    });
    set_screen(&[[0; 3]; SCREEN.0 * SCREEN.1]);
    Ok(())
}

/// The events "key <across> <down>", each 0 to 1 over the keyboard.
pub fn keys(lease: &Lease) -> windows::core::Result<()> {
    let mut events = sim::Events::default();
    while_asked(lease, || {
        for e in events.take() {
            let mut words = e.split(' ');
            if words.next() == Some("key") {
                let mut n = || words.next().and_then(|w| w.parse().ok()).unwrap_or(0.5);
                key_pressed(n(), n());
            }
        }
    });
    Ok(())
}
