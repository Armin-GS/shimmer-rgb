//! Prints the mean time of 200 frames of each effect, on the whole canvas and on the 48 pixels
//! under three headers of 16 LEDs.
//!
//! `cargo run --release -p shimmer-effects --example frame_cost`

use shimmer_canvas::{Canvas, Samples};
use shimmer_effects::Kind;
use std::time::Instant;

fn main() {
    let (mut whole, mut leds) = (Canvas::default(), Canvas::default());
    leds.paint_only(Some(&Samples::headers(&[], &[], 16)));
    println!("{:<22} {:>10} {:>10}", "", "canvas", "48 LEDs");
    for kind in Kind::ALL {
        let e = kind.defaults();
        let ms = |c: &mut Canvas| {
            let start = Instant::now();
            for i in 0..200 {
                e.render(f64::from(i) / 30.0, c);
            }
            start.elapsed().as_secs_f64() * 1000.0 / 200.0
        };
        println!(
            "{:<22} {:>7.3} ms {:>7.3} ms",
            kind.name(),
            ms(&mut whole),
            ms(&mut leds)
        );
    }
}
