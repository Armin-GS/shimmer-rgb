//! The zones of a light behind a screen: the part of the picture each copies. Zones run along the
//! four sides of the canvas, each a box from the side into the picture.

use serde::{Deserialize, Serialize};

/// The component kind that has zones.
pub const KIND: &str = "Backlight";
pub const LEFT: usize = 0;
pub const TOP: usize = 1;
pub const RIGHT: usize = 2;
pub const BOTTOM: usize = 3;

/// The smallest width of a zone, as a share of its side.
const LEAST: f32 = 0.005;
/// Edges closer than this join, as a share of their side.
const SNAP: f32 = 0.012;
/// The gap an opened border gets, and its most as a share of the narrower zone.
const GAP: (f32, f32) = (0.03, 0.25);
/// How far zones may reach into the picture, as a share of its height.
pub const DEPTH: std::ops::RangeInclusive<f32> = 0.05..=0.5;

/// The zones along one side, left to right or top to bottom.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Side {
    /// Whether moving its start or its end stretches only the zone there; otherwise the side is
    /// split evenly.
    #[serde(default)]
    pub loose: [bool; 2],
    /// Each zone's start and end, as shares of the side. Borders that meet move together.
    pub zones: Vec<[f32; 2]>,
}

impl Side {
    fn even(count: usize, [from, to]: [f32; 2]) -> Vec<[f32; 2]> {
        let at = |i: usize| from + (to - from) * i as f32 / count as f32;
        (0..count).map(|i| [at(i), at(i + 1)]).collect()
    }

    /// The start of the first zone and the end of the last.
    pub fn range(&self) -> [f32; 2] {
        match (self.zones.first(), self.zones.last()) {
            (Some(a), Some(b)) => [a[0], b[1]],
            _ => [0.0, 1.0],
        }
    }
}

/// An edge of a zone: its side, its index on it, and 0 for its start or 1 for its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub side: usize,
    pub zone: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Backlight {
    /// The light's first zone, counted clockwise from the lowest on the left side.
    pub first: u16,
    /// Whether the zones run anticlockwise.
    pub back: bool,
    /// How far each zone reaches into the picture, as a share of its height.
    pub depth: f32,
    /// Whether a change to a side also applies to its other end and to the opposite side.
    pub mirror: bool,
    /// How far each zone's light spreads on the wall, as a share of the picture's height; 0 turns
    /// `neighbours` off.
    #[serde(default = "usual_glow")]
    pub glow: f32,
    /// Left, top, right, bottom.
    pub sides: [Side; 4],
}

/// The widest glow.
pub const GLOW: f32 = 0.6;
fn usual_glow() -> f32 {
    0.15
}

impl Backlight {
    /// Spreads `zones` over the sides of a screen with aspect ratio `shape` (width over height),
    /// all about equally long.
    pub fn new(zones: u16, shape: f32) -> Self {
        let n = f32::from(zones);
        let upright = (n / (2.0 * (1.0 + shape.max(0.1)))).round() as usize;
        let across = usize::from(zones) - (2 * upright).min(usize::from(zones));
        let upright = [upright, usize::from(zones) - across - upright];
        let counts = [upright[0], across.div_ceil(2), upright[1], across / 2];
        Self {
            first: 0,
            back: false,
            depth: 0.17,
            mirror: true,
            glow: usual_glow(),
            sides: counts.map(|n| Side {
                loose: [false; 2],
                zones: Side::even(n, [0.0, 1.0]),
            }),
        }
    }

    pub fn total(&self) -> usize {
        self.sides.iter().map(|s| s.zones.len()).sum()
    }

    /// Changes the number of zones, spread anew; each side keeps its start and end.
    pub fn refit(&mut self, zones: u16, shape: f32) {
        if self.total() == usize::from(zones) {
            return;
        }
        let new = Self::new(zones, shape);
        for (side, s) in new.sides.iter().enumerate() {
            self.set_count(side, s.zones.len());
        }
    }

    // ── Which zone is which ──────────────────────────────────────
    /// Every zone as (side, index), clockwise from the lowest on the left.
    fn round(&self) -> Vec<(usize, usize)> {
        let n = |side: usize| self.sides[side].zones.len();
        (0..n(LEFT))
            .rev()
            .map(|z| (LEFT, z))
            .chain((0..n(TOP)).map(|z| (TOP, z)))
            .chain((0..n(RIGHT)).map(|z| (RIGHT, z)))
            .chain((0..n(BOTTOM)).rev().map(|z| (BOTTOM, z)))
            .collect()
    }

    /// Every zone as (side, index), in the light's own order.
    pub fn order(&self) -> Vec<(usize, usize)> {
        let mut all = self.round();
        if !all.is_empty() {
            let first = usize::from(self.first) % all.len();
            all.rotate_left(first);
            if self.back {
                all[1..].reverse();
            }
        }
        all
    }

    /// A matrix (rows in the light's order) of how much each zone takes from every zone's colour,
    /// so that their overlapping light on the wall comes closest to the picture. Rows sum to 1.
    /// Empty without a glow, with fewer than two zones or with more than `MOST`.
    pub fn neighbours(&self, zones: u16, shape: f32) -> Vec<f32> {
        const MOST: usize = 64;
        /// How far inside the screen's edge the lights sit, how much wall around it is considered,
        /// and the distance between the points on it, all as shares of the picture's height.
        const INSET: f32 = 0.07;
        const AROUND: f32 = 0.42;
        const STEP: f32 = 0.06;
        /// The least weight of a zone's own colour, and the largest sum of a row's absolute values,
        /// which limits flicker.
        const OWN: f32 = 0.05;
        const LIVELY: f32 = 2.5;
        let order = self.order();
        let n = usize::from(zones);
        if self.glow <= 0.0 || n > MOST || order.len() != n || n < 2 {
            return Vec::new();
        }
        let deep = self.glow.min(GLOW).powi(2);
        // ten points along each zone
        let lamps: Vec<[(f32, f32); 10]> = order
            .iter()
            .map(|&(side, zone)| {
                let [from, to] = self.sides[side].zones[zone];
                std::array::from_fn(|k| {
                    let at = from + (to - from) * (k as f32 + 0.5) / 10.0;
                    let across = INSET + at * (shape - 2.0 * INSET);
                    let down = INSET + at * (1.0 - 2.0 * INSET);
                    match side {
                        LEFT => (INSET, down),
                        RIGHT => (shape - INSET, down),
                        TOP => (across, INSET),
                        _ => (across, 1.0 - INSET),
                    }
                })
            })
            .collect();
        let long = |i: usize| {
            let (side, zone) = order[i];
            let [from, to] = self.sides[side].zones[zone];
            let whole = if matches!(side, TOP | BOTTOM) {
                shape
            } else {
                1.0
            };
            (to - from) * whole
        };
        // the zone at or nearest to a place on a side
        let zone_at = |side: usize, at: f32| {
            let off = |i: usize| {
                let [from, to] = self.sides[side].zones[order[i].1];
                (from - at).max(at - to).max(0.0)
            };
            (0..n)
                .filter(|&i| order[i].0 == side)
                .min_by(|&a, &b| off(a).total_cmp(&off(b)))
        };
        // least squares over the wall: `both` is how much two zones light the same points, `want`
        // how much each lights the points that continue each zone's part of the picture
        let (mut both, mut want) = (vec![0.0f32; n * n], vec![0.0f32; n * n]);
        let mut lit = vec![0.0f32; n];
        let steps = |long: f32| 0..=((long + 2.0 * AROUND) / STEP) as usize;
        for (i, j) in steps(shape).flat_map(|i| steps(1.0).map(move |j| (i, j))) {
            let (x, y) = (i as f32 * STEP - AROUND, j as f32 * STEP - AROUND);
            let (ox, oy) = ((-x).max(x - shape).max(0.0), (-y).max(y - 1.0).max(0.0));
            if ox + oy < 0.02 {
                continue; // behind the screen
            }
            let side = |side: usize, at: f32, part: f32| {
                (part > 0.0)
                    .then(|| zone_at(side, at.clamp(0.0, 1.0)))
                    .flatten()
                    .map(|z| (z, part))
            };
            let mut carries = [
                side(if x < 0.0 { LEFT } else { RIGHT }, y, ox / (ox + oy)),
                side(
                    if y < 0.0 { TOP } else { BOTTOM },
                    x / shape,
                    oy / (ox + oy),
                ),
            ];
            let whole: f32 = carries.iter().flatten().map(|c| c.1).sum();
            if whole == 0.0 {
                continue; // no zone on this side
            }
            carries.iter_mut().flatten().for_each(|c| c.1 /= whole);
            for (k, l) in lit.iter_mut().enumerate() {
                let far = |&(a, b): &(f32, f32)| (a - x).powi(2) + (b - y).powi(2);
                let each = lamps[k].iter().map(|p| (deep / (deep + far(p))).powi(2));
                *l = each.sum::<f32>() * long(k);
            }
            // each point is weighted by its own brightness
            let sum = lit.iter().sum::<f32>().max(1e-9);
            for a in 0..n {
                for b in 0..n {
                    both[a * n + b] += lit[a] * lit[b] / sum;
                }
                for &(z, part) in carries.iter().flatten() {
                    want[a * n + z] += lit[a] * part;
                }
            }
        }
        let usual = (0..n).map(|i| both[i * n + i]).sum::<f32>() / n as f32;
        let mut own = OWN;
        loop {
            let (mut both, mut table) = (both.clone(), want.clone());
            for i in 0..n {
                both[i * n + i] += own * usual;
                table[i * n + i] += own * usual;
            }
            // solved in place, all columns at once
            for i in 0..n {
                for k in (0..n).filter(|&k| k != i) {
                    let part = both[k * n + i] / both[i * n + i];
                    for j in 0..n {
                        both[k * n + j] -= part * both[i * n + j];
                        table[k * n + j] -= part * table[i * n + j];
                    }
                }
            }
            for i in 0..n {
                let own = both[i * n + i];
                table[i * n..][..n].iter_mut().for_each(|v| *v /= own);
            }
            let lively = |row: &[f32]| row.iter().map(|v| v.abs()).sum::<f32>();
            if table.chunks_exact(n).all(|r| lively(r) <= LIVELY) || own > 100.0 {
                return table;
            }
            own *= 2.0;
        }
    }

    /// Makes this zone the light's first.
    pub fn start_at(&mut self, side: usize, zone: usize) {
        if let Some(i) = self.round().iter().position(|&z| z == (side, zone)) {
            self.first = i as u16;
        }
    }

    /// The box of the picture each of the light's first `zones` zones copies (x, y, width, height
    /// as shares of the picture, aspect ratio `shape`). Zones past the last copy the last one's;
    /// empty when no side has a zone.
    pub fn boxes(&self, zones: u16, shape: f32) -> Vec<[f32; 4]> {
        let order = self.order();
        let (high, wide) = (self.depth, self.depth / shape.max(0.1));
        let one = |&(side, zone): &(usize, usize)| {
            let [a, b] = self.sides[side].zones[zone].map(|v| v.clamp(0.0, 1.0));
            let long = (b - a).max(0.0);
            match side {
                LEFT => [0.0, a, wide, long],
                RIGHT => [1.0 - wide, a, wide, long],
                TOP => [a, 0.0, long, high],
                _ => [a, 1.0 - high, long, high],
            }
        };
        (0..usize::from(zones))
            .filter_map(|i| order.get(i).or(order.last()))
            .map(one)
            .collect()
    }

    // ── Changes ──────────────────────────────────────────────────
    /// Splits `side` evenly into `count` zones between its start and end; an empty side takes the
    /// opposite side's. The light's first zone stays at its end of the side.
    pub fn set_count(&mut self, side: usize, count: usize) {
        let first = self.order().first().copied();
        let old = self.sides[side].zones.len();
        let range = self.sides[if old == 0 { (side + 2) % 4 } else { side }].range();
        self.sides[side].zones = Side::even(count, range);
        if let Some((s, zone)) = first {
            let zone = match s == side {
                true if zone + 1 == old => count.saturating_sub(1),
                true => zone.min(count.saturating_sub(1)),
                false => zone,
            };
            self.start_at(s, zone);
        }
    }

    /// Splits `side` evenly between its start and end; the opposite one too when mirrored.
    pub fn even_out(&mut self, side: usize) {
        for s in self.with_opposite(side) {
            let side = &mut self.sides[s];
            side.zones = Side::even(side.zones.len(), side.range());
            side.loose = [false; 2];
        }
    }

    fn with_opposite(&self, side: usize) -> impl Iterator<Item = usize> + use<> {
        let opposite = self.mirror.then_some((side + 2) % 4);
        std::iter::once(side).chain(opposite)
    }

    /// Whether the edge is the start or the end of its side.
    fn outer(&self, e: Edge) -> bool {
        e.zone == [0, self.sides[e.side].zones.len().saturating_sub(1)][e.end]
    }

    /// Whether zones `i` and `i + 1` of a side meet.
    fn joined(&self, side: usize, i: usize) -> bool {
        let z = &self.sides[side].zones;
        z[i][1] == z[i + 1][0]
    }

    /// Moves an edge to `to` (a share of its side). At an end of the side all its zones are split
    /// evenly again, or only the last stretches when that end is loose. Elsewhere a joined border
    /// moves both zones, and edges brought together join.
    pub fn pull(&mut self, e: Edge, to: f32) {
        let Some(n) = self.sides.get(e.side).map(|s| s.zones.len()) else {
            return;
        };
        if e.zone >= n || e.end > 1 || !to.is_finite() {
            return;
        }
        let outer = self.outer(e);
        let loose = outer && self.sides[e.side].loose[e.end];
        // mirrored ends move alike, so neither passes the middle
        let mut to = to.clamp(0.0, 1.0);
        if self.mirror && outer && !loose {
            let half = LEAST * n as f32 / 2.0;
            to = [to.min(0.5 - half), to.max(0.5 + half)][e.end];
        }
        // the middle border is its own mirror image
        let across = [e.zone.wrapping_sub(1), e.zone + 1][e.end];
        let centre = !outer && across == n - 1 - e.zone && self.joined(e.side, across.min(e.zone));
        for side in self.with_opposite(e.side).collect::<Vec<_>>() {
            let m = self.sides[side].zones.len();
            if m == 0 || (m != n && !outer) {
                continue;
            }
            let zone = if outer { [0, m - 1][e.end] } else { e.zone };
            let same = Edge { side, zone, ..e };
            self.pull_one(same, to, loose);
            if self.mirror && !centre {
                let other = Edge {
                    side,
                    zone: m - 1 - zone,
                    end: 1 - e.end,
                };
                self.pull_one(other, 1.0 - to, loose);
            }
        }
    }

    fn pull_one(&mut self, e: Edge, to: f32, loose: bool) {
        let outer = self.outer(e);
        let near = |a: f32, b: f32| if (a - b).abs() < SNAP { b } else { a };
        if outer && !loose {
            let side = &mut self.sides[e.side];
            let n = side.zones.len();
            let mut range = side.range();
            let room = LEAST * n as f32;
            let to = near(to, e.end as f32);
            range[e.end] = [to.min(range[1] - room), to.max(range[0] + room)][e.end];
            side.zones = Side::even(n, range);
            return;
        }
        // the zone across the border
        let across = (!outer).then(|| [e.zone.wrapping_sub(1), e.zone + 1][e.end]);
        let joined = across.is_some_and(|a| self.joined(e.side, a.min(e.zone)));
        let zones = &mut self.sides[e.side].zones;
        let own = zones[e.zone];
        // the edge keeps the zone's least width and stops at the far edge of the zone it overlaps
        let stop = match across {
            Some(a) if joined => zones[a][e.end] + [LEAST, -LEAST][e.end],
            Some(a) => zones[a][e.end],
            None => e.end as f32,
        };
        let to = match across {
            Some(a) if !joined => near(to, zones[a][1 - e.end]),
            Some(_) => to,
            None => near(to, e.end as f32),
        };
        let to = [
            to.min(own[1] - LEAST).max(stop),
            to.max(own[0] + LEAST).min(stop),
        ][e.end];
        zones[e.zone][e.end] = to;
        if let Some(a) = across.filter(|_| joined) {
            zones[a][1 - e.end] = to;
        }
    }

    /// Toggles border `i` of `side`: 0 its start and the zone count its end (loose or not), between
    /// them the border after zone `i - 1` (opened to a small gap or joined halfway).
    pub fn toggle(&mut self, side: usize, i: usize) {
        let Some(n) = self.sides.get(side).map(|s| s.zones.len()) else {
            return;
        };
        if n == 0 || i > n {
            return;
        }
        let ends = i == 0 || i == n;
        let open = if ends {
            !self.sides[side].loose[usize::from(i > 0)]
        } else {
            self.joined(side, i - 1)
        };
        for s in self.with_opposite(side).collect::<Vec<_>>() {
            let m = self.sides[s].zones.len();
            if m == 0 || (m != n && !ends) {
                continue;
            }
            let at = if i == n { m } else { i };
            self.set_open(s, at, open);
            if self.mirror {
                self.set_open(s, m - at, open);
            }
        }
    }

    fn set_open(&mut self, side: usize, i: usize, open: bool) {
        let n = self.sides[side].zones.len();
        if i == 0 || i == n {
            self.sides[side].loose[usize::from(i > 0)] = open;
            return;
        }
        if self.joined(side, i - 1) != open {
            return;
        }
        let zones = &mut self.sides[side].zones;
        let (a, b) = (zones[i - 1], zones[i]);
        if open {
            let half = (GAP.0 / 2.0).min(GAP.1 * (a[1] - a[0]).min(b[1] - b[0]));
            (zones[i - 1][1], zones[i][0]) = (a[1] - half, b[0] + half);
        } else {
            let mid = (a[1] + b[0]) / 2.0;
            (zones[i - 1][1], zones[i][0]) = (mid, mid);
        }
    }

    /// Whether border `i` of `side` (as in `toggle`) is open.
    pub fn open(&self, side: usize, i: usize) -> bool {
        let s = &self.sides[side];
        match i {
            0 => s.loose[0],
            _ if i >= s.zones.len() => s.loose[1],
            _ => !self.joined(side, i - 1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zones_allow_for_their_neighbours_and_leave_one_colour_alone() {
        let mut b = Backlight::new(12, 1.78);
        let t = b.neighbours(12, 1.78);
        assert_eq!(t.len(), 144);
        for (i, row) in t.chunks(12).enumerate() {
            assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-3, "{row:?}");
            assert!(
                row[i] > 1.0,
                "zone {i} makes up for what others add: {row:?}"
            );
            assert!(row.iter().all(|v| (-0.4..1.6).contains(v)), "{row:?}");
        }
        // red beside blue: each zone is corrected away from the other's colour
        let mut c = [[180, 100, 100]; 12];
        (6..12).for_each(|i| c[i] = [100, 100, 180]);
        let before = c;
        crate::tune::mix_zones(&t, &mut c, &mut [[0; 3]; 12]);
        assert!(c[5][0] > before[5][0] && c[5][2] < before[5][2], "{c:?}");
        assert!(c.iter().all(|c| c[1].abs_diff(100) <= 1), "{c:?}");
        b.glow = 0.0;
        assert!(b.neighbours(12, 1.78).is_empty());
        // three sides, a gap and the widest glow
        let mut b = Backlight::new(30, 1.6);
        b.set_count(BOTTOM, 0);
        (b.glow, b.sides[TOP].zones[2]) = (GLOW, [0.4, 0.4]);
        let n = b.total() as u16;
        let t = b.neighbours(n, 1.6);
        assert_eq!(t.len(), usize::from(n) * usize::from(n));
        for row in t.chunks(usize::from(n)) {
            assert!(row.iter().map(|v| v.abs()).sum::<f32>() <= 2.5, "{row:?}");
        }
    }

    fn counts(b: &Backlight) -> [usize; 4] {
        std::array::from_fn(|i| b.sides[i].zones.len())
    }

    fn near(a: &[[f32; 2]], b: &[[f32; 2]]) -> bool {
        a.len() == b.len()
            && a.iter()
                .flatten()
                .zip(b.iter().flatten())
                .all(|(a, b)| (a - b).abs() < 1e-4)
    }

    fn edge(side: usize, zone: usize, end: usize) -> Edge {
        Edge { side, zone, end }
    }

    #[test]
    fn zones_are_shared_out_by_the_screens_shape() {
        let wide = 16.0 / 9.0;
        assert_eq!(counts(&Backlight::new(12, wide)), [2, 4, 2, 4]);
        assert_eq!(counts(&Backlight::new(12, 1.6)), [2, 4, 2, 4]);
        for n in 0..=200 {
            assert_eq!(Backlight::new(n, wide).total(), usize::from(n), "{n}");
        }
        let mut b = Backlight::new(10, wide);
        b.pull(edge(TOP, 0, 0), 0.1);
        b.refit(12, wide);
        assert_eq!(counts(&b), [2, 4, 2, 4]);
        let [from, to] = b.sides[BOTTOM].range();
        assert!((from - 0.1).abs() < 1e-4 && (to - 0.9).abs() < 1e-4);
    }

    #[test]
    fn the_light_runs_from_its_first_zone_either_way() {
        let mut b = Backlight::new(12, 1.6);
        let sides = |b: &Backlight| b.order().iter().map(|z| z.0).collect::<Vec<_>>();
        assert_eq!(b.order()[..3], [(LEFT, 1), (LEFT, 0), (TOP, 0)]);
        assert_eq!(b.order()[8], (BOTTOM, 3), "right to left along the bottom");
        assert_eq!(sides(&b), [0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 3]);
        b.back = true;
        assert_eq!(b.order()[..2], [(LEFT, 1), (BOTTOM, 0)]);
        b.start_at(TOP, 3);
        assert_eq!(b.order()[..2], [(TOP, 3), (TOP, 2)]);
        b.back = false;
        // more zones on the left: the first stays the last along the top
        b.set_count(LEFT, 5);
        assert_eq!(b.order()[0], (TOP, 3));
        b.set_count(TOP, 6);
        assert_eq!(b.order()[0], (TOP, 5));
    }

    #[test]
    fn each_zone_copies_a_box_along_its_side() {
        let mut b = Backlight::new(12, 1.6);
        b.depth = 0.2;
        let boxes = b.boxes(14, 1.6);
        assert_eq!(boxes.len(), 14);
        assert_eq!(boxes[0], [0.0, 0.5, 0.125, 0.5]);
        assert_eq!(boxes[2], [0.0, 0.0, 0.25, 0.2]);
        assert_eq!(boxes[6], [0.875, 0.0, 0.125, 0.5]);
        assert_eq!(boxes[8], [0.75, 0.8, 0.25, 0.2]);
        assert_eq!(boxes[13], boxes[11], "a zone too many");
        for side in 0..4 {
            b.set_count(side, 0);
        }
        assert!(b.boxes(12, 1.6).is_empty());
    }

    #[test]
    fn the_ends_split_a_side_evenly_and_a_loose_one_stretches_its_zone() {
        let mut b = Backlight::new(12, 1.6);
        b.pull(edge(TOP, 0, 0), 0.1);
        let even = [[0.1, 0.3], [0.3, 0.5], [0.5, 0.7], [0.7, 0.9]];
        assert!(near(&b.sides[TOP].zones, &even), "{:?}", b.sides[TOP]);
        assert!(near(&b.sides[BOTTOM].zones, &even), "the other side too");
        assert_eq!(b.sides[LEFT].range(), [0.0, 1.0]);
        b.mirror = false;
        b.toggle(TOP, 4);
        assert_eq!(b.sides[TOP].loose, [false, true]);
        b.pull(edge(TOP, 3, 1), 0.995);
        assert_eq!(b.sides[TOP].zones[3][1], 1.0, "snaps to the corner");
        assert!(near(&b.sides[TOP].zones[..3], &even[..3]));
        assert!(near(&b.sides[BOTTOM].zones, &even), "not mirrored");
        // both ends moved past each other keep some room
        b.mirror = true;
        b.pull(edge(LEFT, 0, 0), 0.9);
        let [from, to] = b.sides[RIGHT].range();
        assert!(from < 0.5 && to > 0.5, "{from} {to}");
        b.even_out(TOP);
        assert!(!b.open(TOP, 4) && b.sides[TOP].range()[1] == 1.0);
    }

    #[test]
    fn borders_move_joined_open_to_a_gap_and_join_again() {
        let mut b = Backlight::new(12, 1.6);
        b.mirror = false;
        b.pull(edge(TOP, 1, 1), 0.4);
        assert_eq!(b.sides[TOP].zones[1..3], [[0.25, 0.4], [0.4, 0.75]]);
        b.pull(edge(TOP, 2, 0), 0.9);
        assert!(b.sides[TOP].zones[2][0] < 0.75, "keeps some width");
        b.pull(edge(TOP, 2, 0), 0.5);
        b.toggle(TOP, 2);
        assert!(b.open(TOP, 2));
        b.pull(edge(TOP, 2, 0), 0.6);
        assert!(near(
            &b.sides[TOP].zones[1..3],
            &[[0.25, 0.485], [0.6, 0.75]]
        ));
        b.pull(edge(TOP, 2, 0), 0.3);
        assert!(near(
            &b.sides[TOP].zones[1..3],
            &[[0.25, 0.485], [0.3, 0.75]]
        ));
        b.pull(edge(TOP, 2, 0), 0.49);
        assert!(!b.open(TOP, 2), "brought together, they join");
        b.toggle(TOP, 2);
        b.toggle(TOP, 2);
        assert!(!b.open(TOP, 2) && b.sides[TOP].zones.len() == 4);
    }

    #[test]
    fn mirrored_borders_move_on_both_halves_and_both_sides() {
        let mut b = Backlight::new(12, 1.6);
        b.pull(edge(TOP, 0, 1), 0.3);
        for side in [TOP, BOTTOM] {
            let z = &b.sides[side].zones;
            assert!(near(
                &z[..],
                &[[0.0, 0.3], [0.3, 0.5], [0.5, 0.7], [0.7, 1.0]]
            ));
        }
        // the middle border has no mirror image
        b.pull(edge(TOP, 1, 1), 0.45);
        assert_eq!(b.sides[TOP].zones[1][1], 0.45);
        assert_eq!(b.sides[BOTTOM].zones[2][0], 0.45);
        b.pull(edge(TOP, 2, 0), 0.5);
        assert_eq!(b.sides[TOP].zones[1][1], 0.5);
        // opened, its two edges move apart alike
        b.toggle(TOP, 2);
        b.pull(edge(TOP, 1, 1), 0.44);
        let z = &b.sides[BOTTOM].zones;
        assert!(near(&z[1..3], &[[0.3, 0.44], [0.56, 0.7]]), "{z:?}");
        // sides with different counts share only their ends
        b.set_count(BOTTOM, 5);
        b.pull(edge(TOP, 0, 1), 0.2);
        assert!(near(&b.sides[BOTTOM].zones[..1], &[[0.0, 0.2]]));
        b.pull(edge(TOP, 0, 0), 0.1);
        assert!((b.sides[BOTTOM].range()[0] - 0.1).abs() < 1e-4);
    }
}
