//! Output-stage limits (docs/safety.md, rules 9 and 10). Every streamed frame passes here before
//! a device gets it; effects cannot skip it.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub type Rgb = [u8; 3];

/// At most this many full on-off flashes per second (WCAG 2.2, SC 2.3.1).
pub const FLASHES_PER_SECOND: f32 = 3.0;
/// The same with "Reduce flashing" turned on.
pub const FLASHES_REDUCED: f32 = 1.0;

static REDUCED: AtomicBool = AtomicBool::new(false);

/// Holds every device to `FLASHES_REDUCED` (or back to `FLASHES_PER_SECOND`).
pub fn reduce_flashing(on: bool) {
    REDUCED.store(on, Relaxed);
}

pub fn flashing_reduced() -> bool {
    REDUCED.load(Relaxed)
}

/// Photosensitivity limit: no channel of any LED changes faster than a full swing in
/// 1 / (2 x 3) s, so nothing can flash more than three times a second whatever an effect draws
/// (once a second with `reduce_flashing`).
/// `shown` is what the device shows now; `next` is changed in place; `dt` is seconds since `shown`.
pub fn limit_flashes(next: &mut [Rgb], shown: &[Rgb], dt: f32) {
    let most = match flashing_reduced() {
        true => FLASHES_REDUCED,
        false => FLASHES_PER_SECOND,
    };
    step_towards(next, shown, 255.0 * 2.0 * most * dt);
}

/// Holds each channel of `next` within `step` of `shown`.
fn step_towards(next: &mut [Rgb], shown: &[Rgb], step: f32) {
    let step = step.ceil().clamp(1.0, 255.0) as i16;
    for (n, s) in next.iter_mut().zip(shown) {
        for (c, &was) in n.iter_mut().zip(s) {
            *c = (*c as i16).clamp(was as i16 - step, was as i16 + step) as u8;
        }
    }
}

/// What one LED draws at full white, in mA (docs/safety.md rule 9).
pub const LED_MA: u32 = 55;
/// What one ARGB header may draw: 3 A less about 20% headroom, in mA.
pub const HEADER_BUDGET_MA: u32 = 2400;

/// Current limit for one ARGB header: the estimate counts each LED `copies` times (fans on a
/// splitter share an address; a missing count is 1). Over `budget_ma` every LED is dimmed by the
/// same factor, so colours keep their look. Returns the estimate before dimming, in mA.
pub fn limit_current(leds: &mut [Rgb], copies: &[u8], budget_ma: u32) -> u32 {
    let sum: u64 = leds
        .iter()
        .zip(copies.iter().chain(std::iter::repeat(&1)))
        .map(|(p, &n)| p.iter().map(|&c| u64::from(c)).sum::<u64>() * u64::from(n.max(1)))
        .sum();
    let ma = (sum * u64::from(LED_MA) / 765) as u32; // full white is 3 x 255
    if ma > budget_ma {
        for c in leds.iter_mut().flatten() {
            *c = (u32::from(*c) * budget_ma / ma) as u8;
        }
    }
    ma
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_header_over_its_budget_is_dimmed_evenly_and_copies_count() {
        // 40 LEDs of full white draw 2.2 A: under 2.4 A, untouched
        let mut leds = [[255u8; 3]; 40];
        assert_eq!(super::limit_current(&mut leds, &[], 2400), 2200);
        assert_eq!(leds[0], [255; 3]);
        // the same through a splitter to two fans: 4.4 A, dimmed to about 2.4 A
        let ma = super::limit_current(&mut leds, &[2; 40], 2400);
        assert_eq!(ma, 4400);
        assert_eq!(leds[0], [139; 3]);
        assert!(super::limit_current(&mut leds, &[2; 40], 2400) <= 2400);
        // a colour keeps its mix
        let mut red = [[255, 51, 0]; 100];
        super::limit_current(&mut red, &[], 1000);
        assert_eq!(red[0][0] / 5, red[0][1]);
    }

    #[test]
    fn a_full_swing_takes_a_sixth_of_a_second() {
        let dt = 1.0 / 30.0;
        let (mut shown, mut frames) = ([[0u8; 3]], 0);
        while shown[0] != [255; 3] {
            let mut next = [[255; 3]];
            super::limit_flashes(&mut next, &shown, dt);
            shown = next;
            frames += 1;
        }
        assert!(frames >= 5, "{frames} frames at 30 FPS"); // 5 frames = 1/6 s
        // small changes pass untouched
        let mut next = [[10, 20, 30]];
        super::limit_flashes(&mut next, &[[0, 0, 0]], dt);
        assert_eq!(next, [[10, 20, 30]]);
        // with flashing reduced a full swing takes half a second
        super::reduce_flashing(true);
        let mut next = [[255; 3]];
        super::limit_flashes(&mut next, &[[0; 3]], 0.25);
        super::reduce_flashing(false);
        assert_eq!(next, [[128; 3]]);
    }
}
