//! What a light behind a screen has to be sent to look like the screen beside it, worked out from
//! colours matched by eye. A match is a colour of the screen and the LED values that looked the
//! same on the wall. Only hue and paleness are compared, never brightness, which eyes judge badly;
//! mixed colours still show how the light answers to dim values, as a wrong curve shifts their hue.

use serde::{Deserialize, Serialize};
use shimmer_canvas::{from_light, to_light};

/// A colour of the screen and the LED values (red, green, blue) that looked like it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Match {
    pub shown: [u8; 3],
    pub sent: [u8; 3],
}

/// The test picture: four colours above, four below.
pub const PICTURE: [[u8; 3]; 8] = [
    [224, 52, 31],
    [31, 88, 224],
    [255, 194, 26],
    [26, 166, 74],
    [122, 47, 208],
    [232, 228, 218],
    [17, 179, 196],
    [226, 87, 28],
];

/// The most matches kept; the oldest go first.
pub const MOST: usize = 24;

/// The screen colours that tell the most about a light, the most telling first.
pub const ROUND: [[u8; 3]; 4] = [
    [255, 255, 255],
    [80, 150, 255],
    [230, 170, 130],
    [0, 190, 170],
];

/// How a light is driven to look like the screen.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Light {
    /// Its red, green and blue light (rows) from the screen's red, green and blue light.
    pub mix: [[f32; 3]; 3],
    /// The light it gives for a value is the value to this power.
    pub curve: f32,
    /// How many times brighter than `mix` it is driven (1 to 2). A true white holds some of the
    /// LEDs back, and with them the colours they show alone; this makes up for it.
    pub lift: f32,
}

/// The light up to which a lifted light follows the screen in step; above, it eases to full, so
/// bright tones stay apart.
const STEADY: f32 = 0.6;

/// The matching of one component's LEDs, `first..first + count` of the header.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tuned {
    pub first: u16,
    pub count: u16,
    /// How much each zone takes from the colour of each (rows of `count`), so the light of all
    /// together comes closest to the picture; empty: each zone its own.
    pub neighbours: Vec<f32>,
    pub light: Option<Light>,
}

// ─── Colour ───────────────────────────────────────────────────────
type Three = [f64; 3];
type Matrix = [Three; 3];

/// XYZ from the light of a screen's red, green and blue.
const SCREEN: Matrix = [
    [0.4124, 0.3576, 0.1805],
    [0.2126, 0.7152, 0.0722],
    [0.0193, 0.1192, 0.9505],
];

fn times(m: &Matrix, v: Three) -> Three {
    m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
}

fn inverse(m: &Matrix) -> Matrix {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    let whole = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    [
        [e * i - f * h, c * h - b * i, b * f - c * e],
        [f * g - d * i, a * i - c * g, c * d - a * f],
        [d * h - e * g, b * g - a * h, a * e - b * d],
    ]
    .map(|r| r.map(|v| v / whole))
}

/// Hue and paleness of a colour (CIE 1976 u' and v'), apart from its brightness.
fn hue([x, y, z]: Three) -> [f64; 2] {
    let d = (x + 15.0 * y + 3.0 * z).max(1e-12);
    [4.0 * x / d, 9.0 * y / d]
}

fn light_of(c: [u8; 3]) -> Three {
    c.map(|v| f64::from(to_light(v)))
}

/// The light of a screen colour moved by `by` in hue and paleness (`hue`), as bright as before;
/// negative where no screen shows it.
pub fn moved(c: [u8; 3], by: [f32; 2]) -> [f32; 3] {
    let xyz = times(&SCREEN, light_of(c));
    let [u, v] = hue(xyz);
    let (u, v) = (u + f64::from(by[0]), (v + f64::from(by[1])).max(0.02));
    let y = xyz[1];
    let (x, z) = (
        y * 9.0 * u / (4.0 * v),
        y * (12.0 - 3.0 * u - 20.0 * v) / (4.0 * v),
    );
    times(&inverse(&SCREEN), [x, y, z]).map(|v| v as f32)
}

// ─── What the matches say about the light ─────────────────────────
/// What is unknown about a light: where its red, green and blue lie (CIE x and y of each), how
/// strong red and blue are against green and its curve (logarithms); for each, what is usual for
/// LED strips and how far lights and walls stray from it.
const UNKNOWN: usize = 9;
const USUAL: [f64; UNKNOWN] = [
    0.690, 0.308, 0.170, 0.700, 0.135, 0.075, -0.726, -1.729, 0.300,
];
const STRAY: [f64; UNKNOWN] = [0.012, 0.012, 0.03, 0.03, 0.010, 0.018, 0.28, 0.35, 0.33];
/// How closely an eye matches two hues.
const EYE: f64 = 0.005;

/// XYZ from the light of the LEDs' red, green and blue.
fn leds(p: &[f64; UNKNOWN]) -> Matrix {
    let strong = [p[6].exp(), 1.0, p[7].exp()];
    let one = |i: usize| {
        let (x, y) = (p[2 * i], p[2 * i + 1]);
        [x / y, 1.0, (1.0 - x - y) / y].map(|v| v * strong[i])
    };
    let (r, g, b) = (one(0), one(1), one(2));
    [0, 1, 2].map(|k| [r[k], g[k], b[k]])
}

/// The hue of the light with values `sent` (0 to 1).
fn looks(p: &[f64; UNKNOWN], sent: Three) -> [f64; 2] {
    hue(times(&leds(p), sent.map(|v| v.powf(p[8].exp()))))
}

/// How the light with these matches is driven; without any, as LED strips usually are. Finds the
/// likeliest light: the one closest to the usual that explains what was seen (damped Gauss-Newton).
pub fn solve(matches: &[Match]) -> Light {
    let seen: Vec<(Three, [f64; 2])> = matches
        .iter()
        .filter(|m| m.sent != [0; 3] && m.shown != [0; 3])
        .map(|m| {
            let sent = m.sent.map(|v| f64::from(v) / 255.0);
            (sent, hue(times(&SCREEN, light_of(m.shown))))
        })
        .collect();
    let off = |p: &[f64; UNKNOWN]| {
        let far: f64 = (0..UNKNOWN)
            .map(|i| ((p[i] - USUAL[i]) / STRAY[i]).powi(2))
            .sum();
        let wrong = seen.iter().map(|(sent, want)| {
            let is = looks(p, *sent);
            ((is[0] - want[0]).powi(2) + (is[1] - want[1]).powi(2)) / EYE.powi(2)
        });
        far + wrong.sum::<f64>()
    };
    let (mut p, mut damp) = (USUAL, 1e-3);
    let mut left = off(&p);
    for _ in 0..40 {
        let mut slope = [[0.0; UNKNOWN + 1]; UNKNOWN];
        for i in 0..UNKNOWN {
            slope[i][i] = STRAY[i].powi(-2);
            slope[i][UNKNOWN] = (USUAL[i] - p[i]) * STRAY[i].powi(-2);
        }
        for (sent, want) in &seen {
            let is = looks(&p, *sent);
            let by: [[f64; 2]; UNKNOWN] = std::array::from_fn(|i| {
                let (mut q, step) = (p, STRAY[i] * 0.01);
                q[i] += step;
                let now = looks(&q, *sent);
                [0, 1].map(|k| (now[k] - is[k]) / step)
            });
            for i in 0..UNKNOWN {
                for k in 0..2 {
                    slope[i][UNKNOWN] += by[i][k] * (want[k] - is[k]) / EYE.powi(2);
                    for j in 0..UNKNOWN {
                        slope[i][j] += by[i][k] * by[j][k] / EYE.powi(2);
                    }
                }
            }
        }
        for (i, row) in slope.iter_mut().enumerate() {
            row[i] *= 1.0 + damp;
        }
        let step = eliminate(&mut slope);
        let next = std::array::from_fn(|i| p[i] + step[i]);
        let then = off(&next);
        if then < left {
            let done = left - then < 1e-6;
            (p, left, damp) = (next, then, damp / 5.0);
            if done {
                break;
            }
        } else {
            damp *= 8.0;
            if damp > 1e6 {
                break;
            }
        }
    }
    let from = inverse(&leds(&p));
    let mix: Matrix =
        from.map(|r| [0, 1, 2].map(|c| (0..3).map(|k| r[k] * SCREEN[k][c]).sum::<f64>()));
    // white as bright as the weakest of the three allows
    let most = mix.iter().map(|r| r.iter().sum()).fold(1e-6, f64::max);
    let mix = mix.map(|r| r.map(|v| v / most));
    // no colour of the test picture dimmer than the LEDs would show it unmatched
    let strong = [p[6].exp(), 1.0, p[7].exp()];
    let bright = |v: Three| (0..3).map(|i| strong[i] * v[i].max(0.0)).sum::<f64>();
    let share = PICTURE
        .map(light_of)
        .map(|c| bright(times(&mix, c)) / bright(c));
    let least = share.into_iter().fold(1.0, f64::min);
    Light {
        mix: mix.map(|r| r.map(|v| v as f32)),
        curve: p[8].exp() as f32,
        lift: (1.0 / least).min(2.0) as f32,
    }
}

/// Solves the equations in `rows` (each ends with its right side).
fn eliminate<const W: usize>(rows: &mut [[f64; W]; UNKNOWN]) -> [f64; UNKNOWN] {
    for i in 0..UNKNOWN {
        let row = rows[i];
        for (k, other) in rows.iter_mut().enumerate() {
            if k != i {
                let part = other[i] / row[i];
                for (o, r) in other.iter_mut().zip(row) {
                    *o -= part * r;
                }
            }
        }
    }
    std::array::from_fn(|i| rows[i][W - 1] / rows[i][i])
}

impl Light {
    /// The values (0 to 1) that look like this light of the screen, all three eased alike where it
    /// is bright, so the hue stays.
    pub fn values(&self, light: [f32; 3]) -> [f32; 3] {
        let v = self
            .mix
            .map(|r| (r[0] * light[0] + r[1] * light[1] + r[2] * light[2]).max(0.0) * self.lift);
        let most = v[0].max(v[1]).max(v[2]);
        let part = if most > STEADY {
            let up = ((most - STEADY) / (self.lift.max(1.0) - STEADY)).min(1.0);
            (STEADY + (1.0 - STEADY) * up) / most
        } else {
            1.0
        };
        v.map(|v| (v * part).powf(1.0 / self.curve))
    }
}

// ─── What an LED is sent ──────────────────────────────────────────
/// Calibrates one LED in place: as `light` (its matching) says, else with its gamma (tenths, 10
/// for none) and white balance, its channels in the order `channels` names; then `dim` (brightness
/// times brightness, out of 10,000).
pub fn calibrate(
    px: &mut [u8; 3],
    channels: [u8; 3],
    light: Option<&Light>,
    gamma: u8,
    gains: [u8; 3],
    dim: u32,
) {
    let full = match light {
        Some(l) => l.values(px.map(to_light)).map(|v| v * 255.0),
        None => px.map(f32::from),
    };
    let full = channels.map(|c| full[usize::from(c.min(2))]);
    for ((c, mut v), g) in px.iter_mut().zip(full).zip(gains) {
        if light.is_none() && gamma != 10 {
            v = (v / 255.0).powf(f32::from(gamma) / 10.0) * 255.0;
        }
        // rounded once, to the nearest: a dim colour cut down would lose its weaker channels and
        // shift in hue
        *c = (v * (dim * u32::from(g.min(100))) as f32 / 1e6).round() as u8;
    }
}

/// Gives each zone of `colours` its share of the others by `neighbours` (`Tuned`); `before` holds
/// the colours meanwhile and is as long.
pub fn mix_zones(neighbours: &[f32], colours: &mut [[u8; 3]], before: &mut [[u8; 3]]) {
    let n = colours.len();
    if n == 0 || neighbours.len() != n * n || before.len() < n {
        return;
    }
    before[..n].copy_from_slice(colours);
    for (row, colour) in neighbours.chunks_exact(n).zip(colours) {
        let mut sum = [0.0; 3];
        for (part, from) in row.iter().zip(&before[..n]) {
            for (s, &v) in sum.iter_mut().zip(from) {
                *s += part * to_light(v);
            }
        }
        *colour = sum.map(|v| from_light(v.clamp(0.0, 1.0)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The values a user finds for `shown` on the light `p`: the spot of the pad around the
    /// solver's own guess that looks closest.
    fn by_eye(p: &[f64; UNKNOWN], now: &Light, shown: [u8; 3]) -> Match {
        let want = hue(times(&SCREEN, light_of(shown)));
        let sent = |at: [f32; 2]| {
            now.values(moved(shown, at))
                .map(|v| (v * 255.0).round() as u8)
        };
        let off = |at: [f32; 2]| {
            let is = looks(p, sent(at).map(|v| f64::from(v) / 255.0));
            (is[0] - want[0]).hypot(is[1] - want[1])
        };
        let (mut at, mut step) = ([0.0f32; 2], 0.03f32);
        while step > 0.0005 {
            let around = (0..8).map(|k| {
                let (s, c) = (k as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                [at[0] + step * c, at[1] + step * s]
            });
            match around.min_by(|a, b| off(*a).total_cmp(&off(*b))) {
                Some(next) if off(next) < off(at) => at = next,
                _ => step /= 2.0,
            }
        }
        Match {
            shown,
            sent: sent(at),
        }
    }

    /// How far colours on the light `p` are from the screen's in hue, on average.
    fn error(p: &[f64; UNKNOWN], l: &Light) -> f64 {
        let all = [
            [255, 255, 255],
            [200, 40, 40],
            [40, 190, 40],
            [60, 60, 220],
            [230, 150, 40],
            [120, 120, 120],
            [90, 200, 200],
            [200, 90, 180],
        ];
        let off = all.map(|c| {
            let sent = l.values(c.map(to_light)).map(f64::from);
            let (is, want) = (looks(p, sent), hue(times(&SCREEN, light_of(c))));
            (is[0] - want[0]).hypot(is[1] - want[1])
        });
        off.iter().sum::<f64>() / 8.0
    }

    #[test]
    fn four_matches_find_the_colours_the_balance_and_the_curve() {
        // a light as LEDs are, one that has its own gamma and a warm wall, an odd one
        for (change, curve) in [
            ([0.0; 3], 1.0f64),
            ([0.3, -0.5, 0.01], 2.2),
            ([-0.4, 0.5, -0.02], 0.8),
        ] {
            let mut p = USUAL;
            p[6] += change[0];
            p[7] += change[1];
            p[2] += change[2];
            p[8] = curve.ln();
            let (mut found, mut now) = (Vec::new(), solve(&[]));
            let first = error(&p, &now);
            for shown in crate::tune::ROUND {
                found.push(by_eye(&p, &now, shown));
                now = solve(&found);
            }
            let last = error(&p, &now);
            assert!(last < 0.006, "from {first} to {last}");
            assert!(
                (f64::from(now.curve) / curve - 1.0).abs() < 0.12,
                "{now:?} for {curve}"
            );
        }
    }

    #[test]
    fn a_matched_light_is_as_bright_as_before_and_keeps_bright_tones_apart() {
        // a light whose true white holds red and blue back to about half
        let l = solve(
            &[
                ([255, 255, 255], [209, 255, 138]),
                ([80, 150, 255], [36, 86, 149]),
                ([230, 170, 130], [144, 105, 32]),
                ([0, 190, 170], [33, 124, 57]),
            ]
            .map(|(shown, sent)| Match { shown, sent }),
        );
        assert!((1.3..1.7).contains(&l.lift), "{l:?}");
        let bright = |v: [f32; 3]| 0.48 * v[0] + v[1] + 0.18 * v[2];
        let light = |c: [u8; 3]| bright(l.values(c.map(to_light)).map(|v| v.powf(l.curve)));
        for c in PICTURE {
            let share = light(c) / bright(c.map(to_light));
            assert!(share > 0.93, "{c:?}: {share} of the light before");
        }
        let greys: Vec<f32> = (0..=255).step_by(5).map(|v| light([v; 3])).collect();
        assert!(greys.windows(2).all(|w| w[1] > w[0] * 1.005), "{greys:?}");
        let full = l.values([1.0; 3]).into_iter().fold(0.0, f32::max);
        assert!((full - 1.0).abs() < 1e-4, "white is full: {full}");
    }

    #[test]
    fn nothing_matched_and_nonsense_still_give_a_light() {
        let none = solve(&[]);
        assert_eq!(
            solve(&[Match {
                shown: [9; 3],
                sent: [0; 3]
            }]),
            none
        );
        let odd = solve(&[
            Match {
                shown: [255; 3],
                sent: [255, 0, 0],
            },
            Match {
                shown: [255; 3],
                sent: [0, 0, 255],
            },
            Match {
                shown: [0, 255, 0],
                sent: [255, 0, 255],
            },
        ]);
        for l in [none, odd] {
            let v = l.values([1.0; 3]);
            assert!(v.iter().all(|v| (0.0..=1.0).contains(v)), "{l:?} {v:?}");
        }
        assert_eq!(
            moved([80, 150, 255], [0.0; 2]).map(from_light),
            [80, 150, 255]
        );
    }

    #[test]
    fn a_dim_colour_keeps_its_weaker_channels() {
        let sent = |mut px: [u8; 3], gamma, gains, dim| {
            calibrate(&mut px, [0, 1, 2], None, gamma, gains, dim);
            px
        };
        assert_eq!(sent([255, 120, 40], 10, [100; 3], 200), [5, 2, 1]); // 2%
        assert_eq!(sent([255; 3], 10, [100; 3], 10_000), [255; 3]);
        // gamma, white balance and brightness in one step: 40 on the curve is 4.33 of 255
        assert_eq!(sent([40; 3], 22, [100, 90, 80], 10_000), [4, 4, 3]);
        // a matched light: its own values, in the order its channels are in
        let l = Light {
            mix: [[1.0, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.25]],
            curve: 1.0,
            lift: 1.0,
        };
        let mut px = [255; 3];
        calibrate(&mut px, [1, 0, 2], Some(&l), 22, [100; 3], 10_000);
        assert_eq!(px, [128, 255, 64]);
    }
}
