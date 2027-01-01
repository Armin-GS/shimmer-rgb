//! The grid of colours an input takes from a picture, for the Screen effect: averaging, black bars
//! and easing.

use shimmer_effects::{SCREEN, from_light};
use std::time::{Duration, Instant};

pub(crate) const CELLS: usize = SCREEN.0 * SCREEN.1;

/// Averages an image (`pitch` bytes a row, `size` in pixels, `N` bytes a pixel) into the grid by
/// the light of its pixels. Each cell is red, green, blue and a count of 1.
pub(crate) fn average<const N: usize>(
    image: &[u8],
    pitch: usize,
    size: (usize, usize),
    cells: &mut Cells,
    light: impl Fn(&[u8; N]) -> [f32; 3],
) {
    average_at(size, cells, |x, y| {
        light(image[y * pitch + x * N..].first_chunk().unwrap())
    });
}

/// Averages an image of size (w, h) into the grid by the light `light` gives for pixel (x, y).
pub(crate) fn average_at(
    (w, h): (usize, usize),
    cells: &mut Cells,
    light: impl Fn(usize, usize) -> [f32; 3],
) {
    let mut sums = [[0.0f32; 4]; CELLS];
    for y in 0..h {
        let cy = y * SCREEN.1 / h;
        for x in 0..w {
            let sum = &mut sums[cy * SCREEN.0 + x * SCREEN.0 / w];
            let [r, g, b] = light(x, y);
            for (s, v) in sum.iter_mut().zip([r, g, b, 1.0]) {
                *s += v;
            }
        }
    }
    for (cell, [r, g, b, n]) in cells.iter_mut().zip(sums) {
        // over white: scaled to full, keeping the hue
        let full = r.max(g).max(b).max(n).max(1.0);
        let [r, g, b] = [r, g, b].map(|v| from_light(v / full).into());
        *cell = [r, g, b, 1];
    }
}

// ─── Black bars ────────────────────────────────────────────────────
/// The highest value of any colour in a black cell.
const BLACK: u32 = 12;
/// How long bars stand before they are cut off, how long a picture fills them before they are
/// taken back in, and how long the area glides.
const ENTER: Duration = Duration::from_millis(1000);
const LEAVE: Duration = Duration::from_millis(200);
const GLIDE: Duration = Duration::from_millis(500);
/// The share of the bars' cells that must stay black; subtitles and controls may cover the rest.
const STAY: f32 = 0.6;

/// The picture's part of the grid: left, right, top and bottom, in cells; ends exclusive.
type Area = [usize; 4];
const WHOLE: Area = [0, SCREEN.0, 0, SCREEN.1];

pub(crate) type Cells = [[u32; 4]; CELLS];

fn black(c: &[u32; 4]) -> bool {
    c[..3].iter().all(|v| v / c[3].max(1) <= BLACK)
}

/// The area inside even black bars on both sides of an axis, at least half the axis; the whole
/// grid without bars, None when all is black.
fn inside_bars(cells: &Cells) -> Option<Area> {
    let at = |x: usize, y: usize| black(&cells[y * SCREEN.0 + x]);
    // a bar is black in its outer quarters; subtitles may cover its middle half
    let bar = |n: usize, at: &dyn Fn(usize) -> bool| (0..n / 4).chain(n - n / 4..n).all(at);
    let span = |n: usize, bar: &dyn Fn(usize) -> bool| {
        let (a, b) = ((0..n).find(|&i| !bar(i))?, (0..n).rfind(|&i| !bar(i))? + 1);
        let even = a > 0 && b < n && a.abs_diff(n - b) <= 1 && (b - a) * 2 >= n;
        Some(if even { (a, b) } else { (0, n) })
    };
    let (top, bottom) = span(SCREEN.1, &|y| bar(SCREEN.0, &|x| at(x, y)))?;
    let (left, right) = span(SCREEN.0, &|x| bar(SCREEN.1, &|y| at(x, y)))?;
    Some([left, right, top, bottom])
}

/// Tracks black bars and the area inside them, gliding between areas.
pub(crate) struct Film {
    /// The area a glide started from, the one it goes to, and its start.
    from: [f32; 4],
    to: Area,
    began: Instant,
    /// A different area seen, and since when.
    seen: Option<(Area, Instant)>,
}

impl Film {
    pub fn new(now: Instant) -> Self {
        Self {
            from: WHOLE.map(|v| v as f32),
            to: WHOLE,
            began: now - GLIDE,
            seen: None,
        }
    }

    /// The area at `now`, eased in and out.
    fn area(&self, now: Instant) -> [f32; 4] {
        let p = now.saturating_duration_since(self.began).as_secs_f32() / GLIDE.as_secs_f32();
        let p = p.clamp(0.0, 1.0);
        let p = p * p * (3.0 - 2.0 * p);
        std::array::from_fn(|i| self.from[i] + (self.to[i] as f32 - self.from[i]) * p)
    }

    /// Whether at least `STAY` of the cells outside the followed area are black.
    fn still_bars(&self, cells: &Cells) -> bool {
        let [left, right, top, bottom] = self.to;
        let out = (0..CELLS).filter(|i| {
            let (x, y) = (i % SCREEN.0, i / SCREEN.0);
            !(left..right).contains(&x) || !(top..bottom).contains(&y)
        });
        let (all, dark) = out.fold((0, 0), |(n, d), i| (n + 1, d + u32::from(black(&cells[i]))));
        all > 0 && dark as f32 >= all as f32 * STAY
    }

    /// Updates the followed area from `cells`; whether a glide or a change is under way.
    fn look(&mut self, cells: &Cells, now: Instant) -> bool {
        let gliding = now.saturating_duration_since(self.began) < GLIDE;
        // an all black grid tells nothing
        let Some(area) = inside_bars(cells).filter(|a| *a != self.to) else {
            self.seen = None;
            return gliding;
        };
        let bars = self.still_bars(cells);
        // covered bars count as unchanged; an area inside the followed one is a real change
        let inner = area[0] >= self.to[0] && area[1] <= self.to[1];
        let inner = inner && area[2] >= self.to[2] && area[3] <= self.to[3];
        if bars && !inner {
            self.seen = None;
            return gliding;
        }
        let since = match self.seen {
            Some((a, since)) if a == area => since,
            // a picture over the bars may give a different area each frame; any counts
            Some((_, since)) if !inner => since,
            _ => now,
        };
        self.seen = Some((area, since));
        if now.saturating_duration_since(since) >= if inner { ENTER } else { LEAVE } {
            (self.from, self.to, self.began) = (self.area(now), area, now);
            self.seen = None;
        }
        true
    }

    /// Moves the shown grid halfway to the picture, the followed area stretched over the whole
    /// grid. Returns whether anything is still moving.
    pub fn ease(&mut self, cells: &Cells, shown: &mut [[u8; 3]; CELLS], now: Instant) -> bool {
        let mut moved = self.look(cells, now);
        let [left, right, top, bottom] = self.area(now);
        // the two cells around a point of the shown grid, and its share of the way between them
        let spot = |i: usize, n: usize, from: f32, to: f32| {
            let at = from + (i as f32 + 0.5) * (to - from) / n as f32 - 0.5;
            let at = at.clamp(from.ceil(), (to.floor() - 1.0).max(from.ceil()));
            (at as usize, (at as usize + 1).min(n - 1), at.fract())
        };
        for (i, s) in shown.iter_mut().enumerate() {
            let (x0, x1, fx) = spot(i % SCREEN.0, SCREEN.0, left, right);
            let (y0, y1, fy) = spot(i / SCREEN.0, SCREEN.1, top, bottom);
            for k in 0..3 {
                let cell = |x: usize, y: usize| {
                    let c = &cells[y * SCREEN.0 + x];
                    c[k] as f32 / c[3].max(1) as f32
                };
                let row = |y: usize| cell(x0, y) + (cell(x1, y) - cell(x0, y)) * fx;
                let to = (row(y0) + (row(y1) - row(y0)) * fy) as u16;
                let from = u16::from(s[k]);
                // rounded towards the target, so it always arrives
                let next = if from < to {
                    (from + to).div_ceil(2)
                } else {
                    (from + to) / 2
                };
                moved |= next != from;
                s[k] = next as u8;
            }
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red above blue, between black bars of `top` and `bottom` rows.
    fn film(top: usize, bottom: usize) -> Cells {
        std::array::from_fn(|i| match i / SCREEN.0 {
            y if y < top || y >= SCREEN.1 - bottom => [0, 0, 0, 1],
            y if y < SCREEN.1 / 2 => [255, 0, 0, 1],
            _ => [0, 0, 255, 1],
        })
    }

    /// Shows `cells` for `ms` at 30 frames a second from `now`; the area's largest step.
    fn run(f: &mut Film, cells: &Cells, now: &mut Instant, ms: u64) -> f32 {
        let (mut shown, mut most) = ([[0; 3]; CELLS], 0.0f32);
        for _ in 0..ms / 33 {
            let before = f.area(*now);
            *now += Duration::from_millis(33);
            f.ease(cells, &mut shown, *now);
            let after = f.area(*now);
            most = (0..4).fold(most, |m, i| m.max((after[i] - before[i]).abs()));
        }
        most
    }

    const FILM: [f32; 4] = [0.0, 48.0, 4.0, 23.0];
    const FULL: [f32; 4] = [0.0, 48.0, 0.0, 27.0];

    #[test]
    fn a_films_bars_glide_out_after_a_while_and_back_in_soon() {
        let mut now = Instant::now();
        let mut f = Film::new(now);
        run(&mut f, &film(4, 4), &mut now, 900);
        assert_eq!(f.area(now), FULL, "a dark scene may still end");
        let step = run(&mut f, &film(4, 4), &mut now, 700);
        assert!(step > 0.0 && step < 0.5, "smooth: {step} cells a frame");
        assert_eq!(f.area(now), FILM);
        let mut shown = [[0; 3]; CELLS];
        for _ in 0..10 {
            f.ease(&film(4, 4), &mut shown, now);
        }
        assert!(!f.ease(&film(4, 4), &mut shown, now), "settled");
        let ends = (shown[0], shown[CELLS - 1]);
        assert_eq!(ends, ([255, 0, 0], [0, 0, 255]), "no black at the edges");
        run(&mut f, &film(0, 0), &mut now, 300);
        assert!(f.area(now)[2] < 4.0, "on its way within 0.3 s");
        run(&mut f, &film(0, 0), &mut now, 500);
        assert_eq!(f.area(now), FULL);
    }

    #[test]
    fn subtitles_buttons_and_black_scenes_leave_the_bars_as_they_are() {
        let mut now = Instant::now();
        let mut f = Film::new(now);
        // subtitles in the lower bar
        let mut words = film(4, 4);
        (14..34).for_each(|x| words[24 * SCREEN.0 + x] = [90, 90, 90, 1]);
        run(&mut f, &words, &mut now, 1700);
        assert_eq!(f.area(now), FILM);
        // controls over the whole lower bar
        run(&mut f, &film(4, 0), &mut now, 200);
        let mut buttons = film(4, 4);
        (0..SCREEN.0).for_each(|x| buttons[24 * SCREEN.0 + x] = [60, 60, 60, 1]);
        (0..SCREEN.0).for_each(|x| buttons[25 * SCREEN.0 + x] = [30, 30, 30, 1]);
        run(&mut f, &buttons, &mut now, 3000);
        assert_eq!(f.area(now), FILM);
        run(&mut f, &[[0, 0, 0, 1]; CELLS], &mut now, 3000);
        assert_eq!(f.area(now), FILM, "black between two scenes");
        // narrower bars
        run(&mut f, &film(2, 2), &mut now, 800);
        assert_eq!(f.area(now), [0.0, 48.0, 2.0, 25.0]);
        // black at the top only is no bar
        let mut f = Film::new(now);
        run(&mut f, &film(6, 0), &mut now, 3000);
        assert_eq!(f.area(now), FULL);
        // bars at the sides
        let sides: Cells = std::array::from_fn(|i| match i % SCREEN.0 {
            6..42 => [200, 200, 0, 1],
            _ => [0, 0, 0, 1],
        });
        run(&mut f, &sides, &mut now, 1700);
        assert_eq!(f.area(now), [6.0, 42.0, 0.0, 27.0]);
    }
}
