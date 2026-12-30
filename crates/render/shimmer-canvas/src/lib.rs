//! The lighting canvas: one preallocated 320x200 RGB image that effects draw on, and the sample
//! tables that read it at each LED (docs/architecture.md, "Frame loop"). A table is built when a
//! layout changes; per frame, sampling is a lookup.

pub const WIDTH: usize = 320;
pub const HEIGHT: usize = 200;

pub type Rgb = [u8; 3];

pub struct Canvas {
    pub px: Box<[Rgb]>,
    /// When not `every`, the pixels painting draws (the ones a sample table reads); the rest keep
    /// what they had.
    wanted: Vec<u32>,
    every: bool,
}

impl Default for Canvas {
    fn default() -> Self {
        Self {
            px: vec![[0; 3]; WIDTH * HEIGHT].into_boxed_slice(),
            wanted: Vec::new(),
            every: true,
        }
    }
}

impl Canvas {
    /// From now on painting draws only the pixels `samples` reads (`None`, or patches that add up
    /// to half the canvas or more: every pixel). Reuses its buffer, so after the first call with the
    /// most LEDs it no longer allocates.
    pub fn paint_only(&mut self, samples: Option<&Samples>) {
        let few = samples.filter(|s| s.px.len() < WIDTH * HEIGHT / 2);
        self.wanted.clear();
        self.wanted
            .extend_from_slice(few.map_or(&[][..], |s| &s.px));
        self.every = few.is_none();
    }

    /// Calls `f(i)` for every pixel painted (by index, rows top to bottom) and stores the colour.
    pub fn paint_pixels(&mut self, mut f: impl FnMut(usize) -> Rgb) {
        if self.every {
            for (i, p) in self.px.iter_mut().enumerate() {
                *p = f(i);
            }
        } else {
            for &i in &self.wanted {
                self.px[i as usize] = f(i as usize);
            }
        }
    }

    /// Calls `f(x, y)` for every pixel painted and stores the colour it returns.
    pub fn paint(&mut self, mut f: impl FnMut(usize, usize) -> Rgb) {
        // one call of `f`, so it is inlined into the loop; locals, so the choice is made once
        let (every, wanted, px) = (self.every, &self.wanted[..], &mut self.px[..]);
        let n = if every { px.len() } else { wanted.len() };
        for k in 0..n {
            let i = if every { k } else { wanted[k] as usize };
            px[i] = f(i % WIDTH, i / WIDTH);
        }
    }

    /// Paints a picture that changes only from left to right: one row, copied down.
    pub fn paint_columns(&mut self, mut f: impl FnMut(usize) -> Rgb) {
        if !self.every {
            return self.paint_pixels(|i| f(i % WIDTH));
        }
        let (first, rest) = self.px.split_at_mut(WIDTH);
        for (x, p) in first.iter_mut().enumerate() {
            *p = f(x);
        }
        for row in rest.chunks_exact_mut(WIDTH) {
            row.copy_from_slice(first);
        }
    }
}

/// The canvas covers 640 x 400 mm: two millimetres per pixel.
pub const MM_PER_PX: f32 = 2.0;

/// How a component's LEDs sit around its centre before rotation and scale.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Shape {
    /// A circle 100 mm across (the LED ring of a 120 mm fan or a pump cap), LED 0 at the top,
    /// going clockwise.
    Ring,
    /// A straight line, 60 LEDs per metre, LED 0 on the left.
    Line,
}

impl Shape {
    /// Position in mm of LED `i` of `n` around the centre, before scale and rotation.
    pub fn local(self, i: usize, n: usize) -> (f32, f32) {
        match self {
            Shape::Ring => {
                let a = std::f32::consts::TAU * i as f32 / n as f32;
                (50.0 * a.sin(), -50.0 * a.cos())
            }
            Shape::Line => ((i as f32 - (n as f32 - 1.0) / 2.0) * 1000.0 / 60.0, 0.0),
        }
    }
}

/// Canvas position, in pixels, of each of `n` LEDs of a `shape` centred at `(x, y)` mm, scaled
/// by `(sx, sy)` along its own width and height (a negative scale mirrors it), then turned
/// `rotation` degrees clockwise.
pub fn place(
    shape: Shape,
    n: usize,
    centre: (f32, f32),
    rotation: f32,
    scale: (f32, f32),
) -> impl Iterator<Item = (f32, f32)> {
    (0..n).map(move |i| to_canvas(shape.local(i, n), centre, rotation, scale))
}

/// Canvas position, in pixels, of a point `(lx, ly)` mm from the centre of a component placed as
/// in `place`.
pub fn to_canvas(
    (lx, ly): (f32, f32),
    (x, y): (f32, f32),
    rotation: f32,
    (sx, sy): (f32, f32),
) -> (f32, f32) {
    let (sin, cos) = rotation.to_radians().sin_cos();
    let (lx, ly) = (lx * sx, ly * sy);
    (
        (x + lx * cos - ly * sin) / MM_PER_PX,
        (y + lx * sin + ly * cos) / MM_PER_PX,
    )
}

/// Where LED `led` of motherboard header `header` (0 to 2) sits until it is placed: each header one
/// row of 32 slots across the full width, the rows evenly spaced.
pub fn default_point(header: usize, led: usize) -> (f32, f32) {
    (
        (led as f32 + 0.5) * WIDTH as f32 / 32.0,
        (2 * header + 1) as f32 * HEIGHT as f32 / 6.0,
    )
}

/// Where pixel (`x`, `y`) of the canvas reads an effect drawn over the whole canvas and shown
/// squeezed into `area` (x, y, width, height in pixels): the index of that effect pixel; none
/// outside the area.
pub fn squeeze(area: [f32; 4], x: usize, y: usize) -> Option<usize> {
    let [ax, ay, aw, ah] = area;
    let (u, v) = ((x as f32 + 0.5 - ax) / aw, (y as f32 + 0.5 - ay) / ah);
    ((0.0..1.0).contains(&u) && (0.0..1.0).contains(&v))
        .then(|| (v * HEIGHT as f32) as usize * WIDTH + (u * WIDTH as f32) as usize)
}

// ─── Slices ───────────────────────────────────────────────────────
/// A slice zone starts at this share of its slice's width and height, around the slice's centre
/// of mass.
const SLICE_START: f32 = 0.5;

/// The part of a round component one LED reads when it samples by slice: its slice of the
/// circle (from its centre to the LED's distance, halfway to the LEDs on each side), shrunk to
/// `SLICE_START` around the slice's centre of mass, then grown by `grow` mm on every side. In
/// the component's own frame: mm from its centre before scale and rotation, angles in radians
/// clockwise from the top.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Wedge {
    /// The slice's middle and half its width.
    pub mid: f32,
    pub half: f32,
    pub radius: f32,
    pub grow: f32,
}

impl Wedge {
    /// One wedge for each LED at `leds` (mm from the centre), each growing by `grow` mm. An LED
    /// at the centre has no direction: it takes no part in the split and reads the centre.
    pub fn around(leds: &[(f32, f32)], grow: f32) -> Vec<Wedge> {
        let tau = std::f32::consts::TAU;
        let angle: Vec<f32> = leds.iter().map(|&(x, y)| x.atan2(-y)).collect();
        let on_ring = |j: usize| leds[j].0.hypot(leds[j].1) >= 1.0;
        // the gap from each LED to the nearest LED going either way round
        let gap = |i: usize, way: f32| {
            (0..leds.len())
                .filter(|&j| j != i && on_ring(j))
                .map(|j| (way * (angle[j] - angle[i])).rem_euclid(tau))
                .fold(tau, f32::min)
        };
        leds.iter()
            .enumerate()
            .map(|(i, &(x, y))| {
                let (back, ahead) = (gap(i, -1.0), gap(i, 1.0));
                Wedge {
                    mid: angle[i] + (ahead - back) / 4.0,
                    half: (back + ahead) / 4.0,
                    radius: x.hypot(y),
                    grow: grow.max(0.0),
                }
            })
            .collect()
    }

    /// The slice's centre of mass (mm).
    pub fn centre(&self) -> (f32, f32) {
        let d = if self.half > 1e-4 {
            2.0 * self.radius * self.half.sin() / (3.0 * self.half)
        } else {
            2.0 * self.radius / 3.0
        };
        (d * self.mid.sin(), -d * self.mid.cos())
    }

    /// How far `(x, y)` (mm) lies outside the zone before it grows; 0 inside.
    fn outside(&self, (x, y): (f32, f32)) -> f32 {
        let (cx, cy) = self.centre();
        let (x, y) = (cx + (x - cx) / SLICE_START, cy + (y - cy) / SLICE_START);
        // along the slice's middle and across it
        let (sin, cos) = self.mid.sin_cos();
        let (u, v) = (x * sin - y * cos, (x * cos + y * sin).abs());
        let d = if v.atan2(u) <= self.half {
            (u.hypot(v) - self.radius).max(0.0)
        } else {
            let (es, ec) = self.half.sin_cos();
            let t = (u * ec + v * es).clamp(0.0, self.radius);
            (u - t * ec).hypot(v - t * es)
        };
        d * SLICE_START
    }

    /// Whether `(x, y)` (mm) is in the zone.
    pub fn holds(&self, p: (f32, f32)) -> bool {
        self.outside(p) <= self.grow
    }

    /// The zone's edge as `n` points around its centre (mm).
    pub fn outline(&self, n: usize) -> Vec<(f32, f32)> {
        let (cx, cy) = self.centre();
        (0..n)
            .map(|k| {
                let (sin, cos) = (std::f32::consts::TAU * k as f32 / n as f32).sin_cos();
                let (mut lo, mut hi) = (0.0, 2.0 * self.radius + self.grow + 1.0);
                for _ in 0..20 {
                    let m = (lo + hi) / 2.0;
                    if self.holds((cx + sin * m, cy - cos * m)) {
                        lo = m;
                    } else {
                        hi = m;
                    }
                }
                (cx + sin * lo, cy - cos * lo)
            })
            .collect()
    }
}

/// A `Wedge` placed on the canvas: the component's centre in canvas pixels and the map from
/// canvas pixels off that centre to mm in the component's frame (rows of a 2 x 2 matrix).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Slice {
    pub centre: [f32; 2],
    pub to_local: [f32; 4],
    pub wedge: Wedge,
}

impl Slice {
    /// The canvas pixels in the zone, by index.
    fn pixels(&self, out: &mut Vec<u32>) {
        let [a, b, c, d] = self.to_local;
        let det = a * d - b * c;
        if det.abs() < 1e-9 {
            return;
        }
        // the zone lies within the circle of its radius and growth; its box on the canvas
        let reach = self.wedge.radius + self.wedge.grow;
        let (ex, ey) = (
            reach * d.hypot(b) / det.abs(),
            reach * c.hypot(a) / det.abs(),
        );
        let [x, y] = self.centre;
        let (x0, x1) = (
            (x - ex).floor().max(0.0) as usize,
            (x + ex).ceil().max(0.0) as usize,
        );
        let (y0, y1) = (
            (y - ey).floor().max(0.0) as usize,
            (y + ey).ceil().max(0.0) as usize,
        );
        for py in y0..=y1.min(HEIGHT - 1) {
            for px in x0..=x1.min(WIDTH - 1) {
                let (dx, dy) = (px as f32 - x, py as f32 - y);
                if self.wedge.holds((a * dx + b * dy, c * dx + d * dy)) {
                    out.push((py * WIDTH + px) as u32);
                }
            }
        }
    }
}

/// The part of the canvas an LED averages when it is not a round patch.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Zone {
    Slice(Slice),
    /// x, y, width and height in canvas pixels.
    Box([f32; 4]),
}

impl Zone {
    /// The canvas pixels in the zone, by index.
    fn pixels(&self, out: &mut Vec<u32>) {
        match self {
            Zone::Slice(s) => s.pixels(out),
            // the pixels whose middle is in the box
            Zone::Box([x, y, w, h]) => {
                let span = |from: f32, long: f32, n: usize| {
                    let at = |v: f32| (v.round().max(0.0) as usize).min(n);
                    at(from)..at(from + long)
                };
                for py in span(*y, *h, HEIGHT) {
                    out.extend(span(*x, *w, WIDTH).map(|px| (py * WIDTH + px) as u32));
                }
            }
        }
    }
}

// ─── Light ────────────────────────────────────────────────────────
/// The light a screen gives for a colour value (0 to 1): values are stored on a curve, so half the
/// value is about a fifth of the light.
pub fn to_light(v: u8) -> f32 {
    static LIGHT: std::sync::LazyLock<[f32; 256]> = std::sync::LazyLock::new(|| {
        std::array::from_fn(|v| match v as f32 / 255.0 {
            v if v <= 0.04045 => v / 12.92,
            v => ((v + 0.055) / 1.055).powf(2.4),
        })
    });
    LIGHT[usize::from(v)]
}

/// The colour value a screen shows `light` (0 to 1) with.
pub fn from_light(light: f32) -> u8 {
    let v = match light {
        l if l <= 0.003_130_8 => l * 12.92,
        l => 1.055 * l.powf(1.0 / 2.4) - 0.055,
    };
    (v * 255.0).round() as u8
}

// ─── Samples ──────────────────────────────────────────────────────
/// The canvas pixels each LED reads: the nearest pixel, every pixel of the round patch its size
/// covers, or its zone, averaged.
pub struct Samples {
    px: Box<[u32]>,
    /// LED `k` reads `px[ends[k - 1]..ends[k]]` (from 0 for the first).
    ends: Box<[u32]>,
    /// The LEDs that average their pixels as light (`to_light`): those with a box of the picture.
    light: Box<[bool]>,
}

impl Samples {
    /// `points` are LED positions in canvas pixels; positions off the canvas take its edge.
    pub fn new(points: impl IntoIterator<Item = (f32, f32)>) -> Self {
        Self::sized(points.into_iter().map(|(x, y)| (x, y, 0.0)))
    }

    /// Like `new`, each LED with the radius in pixels of the patch it averages (under 1: the
    /// nearest pixel alone). A patch keeps the part on the canvas.
    pub fn sized(points: impl IntoIterator<Item = (f32, f32, f32)>) -> Self {
        Self::zoned(points, &[])
    }

    /// Like `sized`, LED `k` reading its zone instead where `zones[k]` holds one.
    pub fn zoned(
        points: impl IntoIterator<Item = (f32, f32, f32)>,
        zones: &[Option<Zone>],
    ) -> Self {
        let at = |v: f32, n: usize| (v.round().max(0.0) as usize).min(n - 1);
        let (mut px, mut ends, mut light) = (Vec::new(), Vec::new(), Vec::new());
        for (k, (x, y, r)) in points.into_iter().enumerate() {
            let r = r.min(MAX_RADIUS);
            let before = px.len();
            if let Some(s) = zones.get(k).copied().flatten() {
                s.pixels(&mut px);
            } else if r >= 1.0 {
                let (x0, x1) = (
                    (x - r).ceil().max(0.0) as usize,
                    ((x + r).floor() as usize).min(WIDTH - 1),
                );
                let (y0, y1) = (
                    (y - r).ceil().max(0.0) as usize,
                    ((y + r).floor() as usize).min(HEIGHT - 1),
                );
                for py in y0..=y1 {
                    for qx in x0..=x1 {
                        if (qx as f32 - x).powi(2) + (py as f32 - y).powi(2) <= r * r {
                            px.push((py * WIDTH + qx) as u32);
                        }
                    }
                }
            }
            if px.len() == before {
                px.push((at(y, HEIGHT) * WIDTH + at(x, WIDTH)) as u32); // small, or wholly off the canvas
            }
            ends.push(px.len() as u32);
            light.push(matches!(zones.get(k), Some(Some(Zone::Box(_)))));
        }
        Self {
            px: px.into(),
            ends: ends.into(),
            light: light.into(),
        }
    }

    /// Table for `per_header` LEDs on each of the three motherboard headers, in header order: the
    /// point `layout` gives an LED (from the layout editor), else its place in the default row,
    /// with the radius `sizes` gives it (none: one pixel).
    pub fn headers(layout: &[Vec<[f32; 2]>], sizes: &[Vec<f32>], per_header: usize) -> Self {
        Self::sized((0..3).flat_map(|h| {
            (0..per_header).map(move |i| {
                let (x, y) = layout
                    .get(h)
                    .and_then(|l| l.get(i))
                    .map_or(default_point(h, i), |&[x, y]| (x, y));
                (
                    x,
                    y,
                    sizes.get(h).and_then(|s| s.get(i)).copied().unwrap_or(0.0),
                )
            })
        }))
    }

    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// The average of `patch`, the colours LED `k` reads; none when there are none.
    fn average(&self, k: usize, patch: impl Iterator<Item = Rgb>) -> Option<Rgb> {
        if self.light[k] {
            let (sum, n) = patch.fold(([0.0f32; 3], 0u32), |(s, n), c| {
                (std::array::from_fn(|i| s[i] + to_light(c[i])), n + 1)
            });
            return (n > 0).then(|| sum.map(|s| from_light(s / n as f32)));
        }
        let (sum, n) = patch.fold(([0u32; 3], 0u32), |(s, n), c| {
            (std::array::from_fn(|i| s[i] + u32::from(c[i])), n + 1)
        });
        (n > 0).then(|| sum.map(|s| ((s + n / 2) / n) as u8))
    }

    /// Like `sample`, for an effect drawn over the whole canvas and shown squeezed into `area`
    /// (`squeeze`): calls `each` with an LED's number and its average over the patch pixels inside
    /// the area; LEDs whose patch lies wholly outside it are skipped.
    pub fn sample_in(&self, canvas: &Canvas, area: [f32; 4], mut each: impl FnMut(usize, Rgb)) {
        let mut from = 0;
        for (k, &end) in self.ends.iter().enumerate() {
            let patch = &self.px[from..end as usize];
            from = end as usize;
            let inside = (patch.iter())
                .filter_map(|&i| squeeze(area, i as usize % WIDTH, i as usize / WIDTH))
                .map(|j| canvas.px[j]);
            if let Some(c) = self.average(k, inside) {
                each(k, c);
            }
        }
    }

    /// Fills `out` with the canvas colour under each LED, averaged over its patch (as many as
    /// both hold).
    pub fn sample(&self, canvas: &Canvas, out: &mut [Rgb]) {
        let mut from = 0;
        for (k, (o, &end)) in out.iter_mut().zip(self.ends.iter()).enumerate() {
            let patch = &self.px[from..end as usize];
            from = end as usize;
            if let [one] = patch {
                *o = canvas.px[*one as usize];
                continue;
            }
            if let Some(c) = self.average(k, patch.iter().map(|&i| canvas.px[i as usize])) {
                *o = c;
            }
        }
    }
}

/// The largest patch an LED averages: 20 pixels round (40 mm).
pub const MAX_RADIUS: f32 = 20.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_of_the_picture_averages_as_light_and_other_patches_by_value() {
        assert!((0..=255).all(|v| from_light(to_light(v)) == v));
        // half black, half white
        let mut c = Canvas::default();
        c.paint(|x, _| [if x < 10 { 0 } else { 255 }; 3]);
        let s = Samples::zoned(
            [(9.5, 20.0, 4.0), (0.0, 0.0, 0.0)],
            &[None, Some(Zone::Box([0.0, 0.0, 20.0, 10.0]))],
        );
        let mut out = [[0; 3]; 2];
        s.sample(&c, &mut out);
        assert_eq!(out[1], [188; 3], "half the light of white");
        assert!((120..=135).contains(&out[0][0]), "{:?}", out[0]);
        let mut whole = [[0; 3]; 2];
        s.sample_in(&c, [0.0, 0.0, WIDTH as f32, HEIGHT as f32], |k, v| {
            whole[k] = v
        });
        assert_eq!(whole, out);
    }

    #[test]
    fn a_picture_by_columns_is_the_same_on_every_row() {
        let (mut a, mut b) = (Canvas::default(), Canvas::default());
        a.paint(|x, _| [x as u8, 7, 0]);
        b.paint_columns(|x| [x as u8, 7, 0]);
        assert!(a.px == b.px);
    }

    #[test]
    fn samples_the_pixel_under_each_led() {
        let mut c = Canvas::default();
        c.paint(|x, y| [x as u8, y as u8, 0]);
        let s = Samples::new([(0.0, 0.0), (10.4, 20.6), (-5.0, 999.0)]);
        let mut out = [[9; 3]; 3];
        s.sample(&c, &mut out);
        assert_eq!(out, [[0, 0, 0], [10, 21, 0], [0, (HEIGHT - 1) as u8, 0]]);
    }

    #[test]
    fn slices_split_a_ring_and_their_zones_start_small_and_grow() {
        let ring: Vec<(f32, f32)> = (0..8).map(|i| Shape::Ring.local(i, 8)).collect();
        let w = Wedge::around(&ring, 0.0);
        let eighth = std::f32::consts::TAU / 8.0;
        assert!((w[2].mid - 2.0 * eighth).abs() < 1e-4 && (w[2].half - eighth / 2.0).abs() < 1e-4);
        assert!((w[0].radius - 50.0).abs() < 1e-3);
        // the zone holds its centre of mass and stays inside its slice; growing widens it
        let (cx, cy) = w[0].centre();
        assert!(w[0].holds((cx, cy)) && !w[0].holds((0.0, -50.0)) && !w[0].holds((cx + 12.0, cy)));
        let grown = Wedge { grow: 10.0, ..w[0] };
        assert!(grown.holds((cx + 12.0, cy)) && grown.holds((0.0, -50.0)));
        // an LED at the centre leaves the ring's slices as they are
        let with_centre: Vec<(f32, f32)> = ring.iter().copied().chain([(0.0, 0.0)]).collect();
        assert_eq!(
            Wedge::around(&with_centre, 0.0)[4],
            Wedge::around(&ring, 0.0)[4]
        );
        // one LED moved along the ring takes its slice with it
        let mut moved = ring.clone();
        moved[1] = Shape::Ring.local(3, 16);
        let w = Wedge::around(&moved, 0.0);
        assert!(w[1].mid > eighth && w[0].half > eighth / 2.0);
    }

    #[test]
    fn a_slice_led_averages_its_zone() {
        let mut c = Canvas::default();
        c.paint(|x, _| if x < 100 { [200, 0, 0] } else { [0, 0, 200] });
        // a fan of 4 at canvas (100, 100) at real size: the right slice reads blue, the left red
        let leds: Vec<(f32, f32)> = (0..4).map(|i| Shape::Ring.local(i, 4)).collect();
        let to_local = [MM_PER_PX, 0.0, 0.0, MM_PER_PX];
        let slices: Vec<Option<Zone>> = Wedge::around(&leds, 0.0)
            .into_iter()
            .map(|wedge| {
                Some(Zone::Slice(Slice {
                    centre: [100.0, 100.0],
                    to_local,
                    wedge,
                }))
            })
            .collect();
        let s = Samples::zoned(
            leds.iter()
                .map(|&(x, y)| (100.0 + x / 2.0, 100.0 + y / 2.0, 0.0)),
            &slices,
        );
        let mut out = [[0; 3]; 4];
        s.sample(&c, &mut out);
        assert_eq!((out[1], out[3]), ([0, 0, 200], [200, 0, 0]));
        assert!(s.ends[0] > 20, "a zone, not one pixel: {}", s.ends[0]);
    }

    #[test]
    fn a_boxed_led_averages_its_box() {
        let mut c = Canvas::default();
        c.paint(|x, _| if x < 100 { [200, 0, 0] } else { [0, 0, 200] });
        let zones = [
            Some(Zone::Box([90.0, 0.0, 20.0, 34.0])),
            Some(Zone::Box([300.0, 190.0, 40.0, 40.0])),
            Some(Zone::Box([10.0, 10.0, 0.0, 0.0])),
        ];
        let s = Samples::zoned(
            [(100.0, 17.0, 0.0), (310.0, 195.0, 0.0), (10.0, 10.0, 0.0)],
            &zones,
        );
        assert_eq!(
            *s.ends,
            [680, 880, 881],
            "the part on the canvas, at least one pixel"
        );
        let mut out = [[0; 3]; 3];
        s.sample(&c, &mut out);
        assert_eq!(out, [[146, 0, 146], [0, 0, 200], [200, 0, 0]]);
    }

    #[test]
    fn a_large_led_averages_the_patch_it_covers() {
        let mut c = Canvas::default();
        c.paint(|x, _| if x < 100 { [200, 0, 0] } else { [0, 0, 200] }); // red left of x 100, blue right
        let s = Samples::sized([
            (100.0, 50.0, 0.0),
            (99.5, 50.0, 4.0),
            (300.0, 100.0, 4.0),
            (-50.0, -50.0, 4.0),
        ]);
        let mut out = [[0; 3]; 4];
        s.sample(&c, &mut out);
        assert_eq!(out[0], [0, 0, 200], "one pixel: the nearest");
        assert!(
            out[1][0] > 60 && out[1][2] > 60,
            "astride the edge: some of each, {:?}",
            out[1]
        );
        assert_eq!(out[2], [0, 0, 200], "all blue under it");
        assert_eq!(out[3], [200, 0, 0], "off the canvas: its edge pixel");
        // painting only what is sampled gives the same colours
        let mut only = Canvas::default();
        only.paint_only(Some(&s));
        only.paint(|x, _| if x < 100 { [200, 0, 0] } else { [0, 0, 200] });
        let mut again = [[0; 3]; 4];
        s.sample(&only, &mut again);
        assert_eq!(out, again);
    }

    #[test]
    fn shapes_turn_and_scale_around_their_centre() {
        let near =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
        let ring: Vec<_> = place(Shape::Ring, 4, (100.0, 100.0), 0.0, (1.0, 1.0)).collect();
        // top, right, bottom, left of a 100 mm circle around (50, 50) px
        for (got, want) in ring
            .iter()
            .zip([(50.0, 25.0), (75.0, 50.0), (50.0, 75.0), (25.0, 50.0)])
        {
            assert!(near(*got, want), "{got:?} != {want:?}");
        }
        // stretched to an oval twice as wide and mirrored: LED 1 now on the left
        let oval: Vec<_> = place(Shape::Ring, 4, (100.0, 100.0), 0.0, (-2.0, 1.0)).collect();
        assert!(
            near(oval[1], (0.0, 50.0)) && near(oval[0], (50.0, 25.0)),
            "{oval:?}"
        );
        let line: Vec<_> = place(Shape::Line, 3, (0.0, 0.0), 90.0, (2.0, 2.0)).collect();
        // three LEDs 1000/60 mm apart, doubled, standing upright after a quarter turn
        let step = 2.0 * 1000.0 / 60.0 / MM_PER_PX;
        for (got, want) in line.iter().zip([(0.0, -step), (0.0, 0.0), (0.0, step)]) {
            assert!(near(*got, want), "{got:?} != {want:?}");
        }
    }

    #[test]
    fn an_effect_squeezed_into_an_area_reads_its_whole_width_there() {
        let mut c = Canvas::default();
        c.paint(|x, _| [(x / 2) as u8, 0, 0]);
        let s = Samples::new([(80.0, 100.0), (240.0, 100.0)]);
        let mut got = Vec::new();
        s.sample_in(&c, [0.0, 0.0, 160.0, 200.0], |k, rgb| got.push((k, rgb)));
        assert_eq!(
            got.len(),
            1,
            "the LED right of the area is left out: {got:?}"
        );
        assert_eq!(got[0].0, 0);
        assert!(
            (79..=81).contains(&got[0].1[0]),
            "the middle of the area reads the middle of the effect: {got:?}"
        );
        assert_eq!(squeeze([10.0, 10.0, 20.0, 20.0], 9, 15), None);
        assert_eq!(
            squeeze([10.0, 10.0, 20.0, 20.0], 10, 10),
            Some(5 * WIDTH + 8),
            "its corner pixel reads the effect by pixel centres, near its corner"
        );
        assert_eq!(
            squeeze([0.0, 0.0, 0.0, 0.0], 0, 0),
            None,
            "an empty area covers nothing"
        );
    }
}
