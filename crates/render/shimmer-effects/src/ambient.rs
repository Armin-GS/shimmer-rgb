//! Ambient effects drawn from a few moving shapes: palettes flowing by, bubbles, a scanner, candle
//! light, fireworks, a thunderstorm and a clock.

use crate::{Effect, Rgb, clock, hue, mix, noise, scale, value_noise};
use shimmer_canvas::{Canvas, HEIGHT, WIDTH};
use std::f32::consts::{PI, TAU};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

const W: f32 = WIDTH as f32;
const H: f32 = HEIGHT as f32;

/// Cycles a second at the effect's speed.
fn rate(e: &Effect) -> f64 {
    f64::from(e.speed.min(100)) / 100.0
}

/// The size setting, 1 at its default.
fn size(e: &Effect) -> f32 {
    f32::from(e.size.clamp(1, 100)) / 50.0
}

/// The step across and down for a direction in degrees (`Extra::numbers[slot]`).
fn towards(e: &Effect, slot: usize) -> (f32, f32) {
    let r = f32::from(e.number(slot) % 360).to_radians();
    (r.cos(), r.sin())
}

fn distance(x: usize, y: usize, (cx, cy): (f32, f32)) -> f32 {
    ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt()
}

// ─── Palettes ───────────────────────────────────────────────────────

/// The palettes' names, in `PALETTES` order.
pub(crate) const PALETTE_NAMES: &[&str] = &[
    "Ocean", "Forest", "Sunset", "Ember", "Ice", "Candy", "Orchid", "Autumn", "Neon", "Pastel",
];

/// Colours that follow each other and meet again at the end.
const PALETTES: [[Rgb; 5]; 10] = [
    [
        [0, 20, 90],
        [0, 80, 200],
        [0, 190, 220],
        [120, 255, 230],
        [0, 110, 210],
    ],
    [
        [0, 60, 10],
        [20, 140, 20],
        [130, 220, 40],
        [10, 110, 60],
        [0, 90, 70],
    ],
    [
        [60, 0, 110],
        [200, 0, 110],
        [255, 60, 20],
        [255, 170, 0],
        [170, 0, 90],
    ],
    [
        [70, 0, 0],
        [220, 20, 0],
        [255, 110, 0],
        [255, 190, 40],
        [150, 10, 0],
    ],
    [
        [0, 60, 190],
        [40, 150, 255],
        [190, 240, 255],
        [255, 255, 255],
        [70, 180, 255],
    ],
    [
        [255, 20, 120],
        [255, 110, 200],
        [120, 200, 255],
        [60, 110, 255],
        [190, 40, 255],
    ],
    [
        [50, 0, 120],
        [130, 20, 230],
        [230, 60, 255],
        [255, 150, 220],
        [90, 0, 190],
    ],
    [
        [120, 20, 0],
        [230, 80, 0],
        [255, 180, 0],
        [150, 130, 10],
        [180, 30, 10],
    ],
    [
        [255, 0, 160],
        [0, 255, 210],
        [90, 0, 255],
        [190, 255, 0],
        [255, 60, 0],
    ],
    [
        [255, 170, 180],
        [255, 220, 160],
        [180, 240, 190],
        [160, 210, 255],
        [215, 180, 255],
    ],
];

/// The palette's colour at `p`, going round once for each whole number.
fn palette(colours: &[Rgb; 5], p: f32) -> Rgb {
    let p = p.rem_euclid(1.0) * 5.0;
    let i = (p as usize).min(4);
    mix(colours[i], colours[(i + 1) % 5], p - i as f32)
}

/// A palette flowing across, or drifting in clouds.
pub(crate) fn palettes(e: &Effect, t: f64, c: &mut Canvas) {
    let colours = &PALETTES[usize::from(e.number(0)).min(PALETTES.len() - 1)];
    let s = size(e);
    if e.number(1) == 1 {
        let tt = (t * (0.1 + rate(e))) as f32;
        return c.paint(|x, y| {
            let (x, y) = (x as f32 / (70.0 * s), y as f32 / (70.0 * s));
            let far = value_noise(x + tt * 0.35, y - tt * 0.2);
            let near = value_noise(x * 2.1 - tt * 0.3, y * 2.1 + 40.0);
            palette(colours, 1.3 * far + 0.5 * near + tt * 0.05)
        });
    }
    let (dx, dy) = towards(e, 2);
    let phase = (t * rate(e) * 0.5).fract() as f32;
    c.paint(|x, y| {
        let along = (x as f32 * dx + y as f32 * dy) / W;
        palette(colours, along * 0.8 / s - phase)
    });
}

// ─── Shapes that come and go ────────────────────────────────────────

/// Rings that grow from spots of their own and fade, one after another.
pub(crate) fn bubbles(e: &Effect, t: f64, c: &mut Canvas) {
    const MOST: usize = 12;
    let n = usize::from(e.number(0).clamp(1, MOST as u16));
    let tt = (t * (0.15 + 0.6 * rate(e))) as f32;
    let reach = 60.0 * size(e);
    // each bubble's centre, how far it has grown (0 to 1) and its colour
    let all: [_; MOST] = std::array::from_fn(|i| {
        let id = i as u32;
        let life = tt * (0.7 + 0.6 * noise(id)) + i as f32 / n as f32;
        let round = noise(id ^ (life as u32).wrapping_mul(2_654_435_761));
        let spot = (round * W, noise(round.to_bits()) * H);
        let colour = match e.number(1) {
            1 => hue(noise(round.to_bits() ^ 77)),
            _ => e.colour,
        };
        (spot, life.fract(), colour)
    });
    c.paint(|x, y| {
        all[..n]
            .iter()
            .fold(e.colour2, |under, &(spot, age, colour)| {
                let off = (distance(x, y, spot) - age * reach).abs() / (8.0 + 10.0 * age);
                let ring = (1.0 - off).max(0.0);
                mix(under, colour, ring * (1.0 - age).sqrt())
            })
    });
}

/// A light running to and fro, its tail behind it.
pub(crate) fn scanner(e: &Effect, t: f64, c: &mut Canvas) {
    let (dx, dy) = towards(e, 0);
    let span = W * dx.abs() + H * dy.abs();
    let start = (W * dx).min(0.0) + (H * dy).min(0.0);
    let phase = (t * rate(e)).fract() as f32;
    let (at, out) = match phase < 0.5 {
        true => (2.0 * phase, true),
        false => (2.0 - 2.0 * phase, false),
    };
    let (head, wide) = (at * span, 20.0 * size(e));
    let tail = span * 0.35;
    c.paint(|x, y| {
        let along = x as f32 * dx + y as f32 * dy - start;
        let ahead = if out { along - head } else { head - along };
        let v = match ahead {
            a if a.abs() < wide => 1.0,
            a if a > 0.0 => (1.0 - (a - wide) / 6.0).max(0.0),
            a => (1.0 + (a + wide) / tail).max(0.0).powi(3) * 0.8,
        };
        mix(e.colour2, e.colour, v)
    });
}

/// Candles side by side: warm light that breathes, now and then dipping in a draught.
pub(crate) fn candle(e: &Effect, t: f64, c: &mut Canvas) {
    let tt = (t * (0.6 + 2.4 * rate(e))) as f32;
    let unrest = f32::from(e.number(0).min(100)) / 100.0;
    let wide = 60.0 * size(e);
    let cols: [Rgb; WIDTH] = std::array::from_fn(|x| {
        let x = x as f32 / wide;
        let slow = value_noise(x + 3.0, tt * 0.7);
        let quick = value_noise(x * 1.7 + 50.0, tt * 2.6);
        let draught = (value_noise(x * 0.5 + 90.0, tt * 0.35) - 0.72).max(0.0) * 2.5;
        let v = 1.0 - unrest * (0.35 * slow + 0.3 * quick + draught);
        mix(e.colour2, e.colour, v)
    });
    // a little brighter near the wick
    c.paint(|x, y| scale(cols[x], 0.75 + 0.25 * y as f32 / H));
}

/// Rockets climb and burst into rings of sparks that fall and fade.
pub(crate) fn fireworks(e: &Effect, t: f64, c: &mut Canvas) {
    const MOST: usize = 6;
    const CLIMB: f32 = 0.3;
    let n = usize::from(e.number(0).clamp(1, MOST as u16));
    let tt = (t * (0.15 + 0.5 * rate(e))) as f32;
    let reach = 75.0 * size(e);
    let all: [_; MOST] = std::array::from_fn(|i| {
        let life = tt * (0.8 + 0.4 * noise(i as u32)) + i as f32 / n as f32;
        let r = noise(i as u32 ^ (life as u32).wrapping_mul(2_654_435_761)).to_bits();
        let spot = (W * (0.1 + 0.8 * noise(r)), H * (0.15 + 0.45 * noise(r ^ 5)));
        let colour = match e.number(1) {
            1 => e.colour,
            _ => hue(noise(r ^ 9)),
        };
        (spot, life.fract(), colour, r)
    });
    c.paint(|x, y| {
        all[..n]
            .iter()
            .fold(e.colour2, |under, &((cx, cy), age, colour, r)| {
                if age < CLIMB {
                    // the rocket's spark on its way up
                    let up = H + (cy - H) * (age / CLIMB);
                    let near = distance(x, y, (cx, up));
                    return mix(under, [255, 220, 160], 1.0 - near / 9.0);
                }
                let p = (age - CLIMB) / (1.0 - CLIMB);
                let grown = reach * (1.0 - (1.0 - p).powi(3));
                let (dx, dy) = (x as f32 - cx, y as f32 - cy - 25.0 * p * p);
                let off = ((dx * dx + dy * dy).sqrt() - grown).abs() / (9.0 + 11.0 * p);
                let far = (dx * dx + dy * dy).sqrt();
                let glow = (1.0 - p / 0.15).max(0.0) * (1.0 - far / 30.0);
                if off >= 1.0 && glow <= 0.0 {
                    return under;
                }
                // the ring in sparks: brighter along some of its spokes
                let spokes = 0.55 + 0.45 * (dy.atan2(dx) * 9.0 + noise(r ^ 3) * TAU).cos();
                let v = (1.0 - off).max(0.0) * spokes * (1.0 - p).powf(0.8);
                mix(mix(under, colour, v), [255; 3], glow)
            })
    });
}

/// Clouds drifting over a dark sky, lit from inside by lightning somewhere along them.
pub(crate) fn storm(e: &Effect, t: f64, c: &mut Canvas) {
    let tt = (t * (0.1 + 0.6 * rate(e))) as f32;
    let s = 60.0 * size(e);
    let often = f32::from(e.number(0).min(100)) / 100.0;
    // one chance of a strike each second and a half; it lights up at once and dies away in two steps
    let slot = t / 1.5;
    let id = (slot as u32).wrapping_mul(7919);
    let age = slot.fract() as f32;
    let strike = match noise(id) < often {
        true => (1.0 - age * 2.5).max(0.0) + 0.7 * (1.0 - ((age - 0.45) * 5.0).abs()).max(0.0),
        false => 0.0,
    };
    let at = noise(id ^ 1) * W;
    c.paint(|x, y| {
        let (u, v) = (x as f32 / s, y as f32 / s);
        let cloud =
            0.65 * value_noise(u + tt * 0.5, v) + 0.35 * value_noise(u * 2.3 - tt * 0.3, v * 2.3);
        let sky = scale(e.colour2, 0.25 + 0.75 * cloud);
        let near = (1.0 - (x as f32 - at).abs() / (W * 0.6)).max(0.0);
        mix(sky, e.colour, strike * near * (0.35 + 0.65 * cloud))
    });
}

// ─── Clock ──────────────────────────────────────────────────────────

/// The time of day told last (seconds since midnight) and the `clock` second it was told at, as
/// f32 bits.
static TIME: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];

/// Tells the clock the local time, in seconds since midnight (told again every little while, for
/// the PC's clock being set and summer time).
pub fn set_time_of_day(seconds: u32) {
    TIME[0].store((seconds as f32).to_bits(), Relaxed);
    TIME[1].store(clock().to_bits(), Relaxed);
}

/// The hands of a clock as beams from its centre, so they show on a ring of LEDs as well as on a
/// grid: the hour, the minute and, if on, the second.
pub(crate) fn clock_face(e: &Effect, c: &mut Canvas) {
    let [told, at] = [&TIME[0], &TIME[1]].map(|v| f32::from_bits(v.load(Relaxed)));
    let now = told + (clock() - at);
    let centre = e.centre();
    let wide = 0.5 * size(e);
    // each hand's angle in turns, half width in radians, reach from the centre and colour
    let hands = [
        ((now / 43_200.0).fract(), wide, 0.6, e.colour),
        ((now / 3600.0).fract(), 0.6 * wide, 1.0, e.colour2),
        ((now.floor() / 60.0).fract(), 0.3 * wide, 1.0, e.tint(0)),
    ];
    let shown = if e.number(0) == 0 { 3 } else { 2 };
    let marks = e.number(1) == 0;
    let far = centre.1.max(H - centre.1);
    c.paint(|x, y| {
        let (dx, dy) = (x as f32 - centre.0, y as f32 - centre.1);
        let angle = dx.atan2(-dy);
        let out = (dx * dx + dy * dy).sqrt() / far;
        // the twelve hours, faint
        let hour = (angle / TAU * 12.0).rem_euclid(1.0);
        let mark = if marks {
            (1.0 - hour.min(1.0 - hour) * 9.0).max(0.0) * 0.18
        } else {
            0.0
        };
        let back = scale(e.colour, mark);
        hands[..shown]
            .iter()
            .fold(back, |under, &(turn, wide, reach, colour)| {
                let off = (angle - turn * TAU + PI).rem_euclid(TAU) - PI;
                let v = (1.0 - (off.abs() / wide).powi(2)).max(0.0);
                let end = ((reach - out) * 12.0 + 1.0).clamp(0.0, 1.0);
                mix(under, colour, v * end)
            })
    });
}
