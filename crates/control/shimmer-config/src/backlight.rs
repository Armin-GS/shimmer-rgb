//! A light behind a screen: which part of the picture each of its zones copies. The zones run
//! along the four sides of the canvas, each a box from the side into the picture.

use serde::{Deserialize, Serialize};

/// The component kind that has zones.
pub const KIND: &str = "Backlight";
pub const LEFT: usize = 0;
pub const TOP: usize = 1;
pub const RIGHT: usize = 2;
pub const BOTTOM: usize = 3;

/// The narrowest a zone gets, in parts of its side.
const LEAST: f32 = 0.005;
/// Edges this close meet, in parts of their side.
const SNAP: f32 = 0.012;
/// The gap a border opens with, and its share of the narrower zone at most.
const GAP: (f32, f32) = (0.03, 0.25);
/// How far the zones reach into the picture, in parts of its height.
pub const DEPTH: std::ops::RangeInclusive<f32> = 0.05..=0.5;

/// The zones along one side, left to right or top to bottom.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Side {
    /// Whether pulling its start or its end stretches only the zone there, instead of splitting
    /// the side evenly.
    #[serde(default)]
    pub loose: [bool; 2],
    /// Where each zone starts and ends, in parts of the side. Borders that meet move together.
    pub zones: Vec<[f32; 2]>,
}

impl Side {
    fn even(count: usize, [from, to]: [f32; 2]) -> Vec<[f32; 2]> {
        let at = |i: usize| from + (to - from) * i as f32 / count as f32;
        (0..count).map(|i| [at(i), at(i + 1)]).collect()
    }

    /// Where the first zone starts and the last one ends.
    pub fn range(&self) -> [f32; 2] {
        match (self.zones.first(), self.zones.last()) {
            (Some(a), Some(b)) => [a[0], b[1]],
            _ => [0.0, 1.0],
        }
    }
}

/// An edge of a zone: its side, its place on it, and 0 for its start or 1 for its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub side: usize,
    pub zone: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Backlight {
    /// How many zones clockwise from the lowest on the left side the light's first zone is.
    pub first: u16,
    /// The zones run anticlockwise.
    pub back: bool,
    /// How far each zone reaches into the picture, in parts of its height.
    pub depth: f32,
    /// A change at one end of a side is made at its other end and on the opposite side too.
    pub mirror: bool,
    /// Left, top, right and bottom.
    pub sides: [Side; 4],
}

impl Backlight {
    /// `zones` shared out over the sides of a screen `shape` times as wide as high, so that all
    /// are about as long.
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
            sides: counts.map(|n| Side {
                loose: [false; 2],
                zones: Side::even(n, [0.0, 1.0]),
            }),
        }
    }

    pub fn total(&self) -> usize {
        self.sides.iter().map(|s| s.zones.len()).sum()
    }

    /// For another number of zones: shared out anew, each side keeping its start and end.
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
    /// Every zone as its side and its place on it, clockwise from the lowest on the left.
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

    /// Every zone as its side and its place on it, in the light's own order.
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

    /// The light's first zone is this one.
    pub fn start_at(&mut self, side: usize, zone: usize) {
        if let Some(i) = self.round().iter().position(|&z| z == (side, zone)) {
            self.first = i as u16;
        }
    }

    /// The box of the picture each of the light's first `zones` zones copies (x, y, width,
    /// height in parts of the picture, `shape` times as wide as high). One the sides have no room
    /// for copies what the last one does; none when no side has a zone.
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
    /// Splits `side` evenly into `count` zones between its start and end; one without zones takes
    /// the opposite side's. The light's first zone stays at the end of the side it is at.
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

    /// Splits `side` evenly again between its start and end (the opposite one too when mirrored).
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

    /// Whether border `i` of a side, between its zones `i` and `i + 1`, is one edge for both.
    fn joined(&self, side: usize, i: usize) -> bool {
        let z = &self.sides[side].zones;
        z[i][1] == z[i + 1][0]
    }

    /// The edge pulled to `to` (parts of its side). At the start or end of a side every zone of
    /// it is split evenly again, or only the last one stretches when that end is loose; elsewhere
    /// both zones follow a joined border, and edges brought together join.
    pub fn pull(&mut self, e: Edge, to: f32) {
        let Some(n) = self.sides.get(e.side).map(|s| s.zones.len()) else {
            return;
        };
        if e.zone >= n || e.end > 1 || !to.is_finite() {
            return;
        }
        let outer = self.outer(e);
        let loose = outer && self.sides[e.side].loose[e.end];
        // both ends move alike: neither passes the middle
        let mut to = to.clamp(0.0, 1.0);
        if self.mirror && outer && !loose {
            let half = LEAST * n as f32 / 2.0;
            to = [to.min(0.5 - half), to.max(0.5 + half)][e.end];
        }
        // the border in the middle is its own mirror image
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
        // it keeps its least width, and goes no farther than the zone it overlaps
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

    /// The chain at border `i` of `side`: 0 its start, its zone count its end (loose or not),
    /// between them the border after zone `i - 1`, opened to a small gap or joined halfway.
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
        // both ends pulled past each other keep some room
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
        // the middle border has no other half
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
        // sides with other counts only share their ends
        b.set_count(BOTTOM, 5);
        b.pull(edge(TOP, 0, 1), 0.2);
        assert!(near(&b.sides[BOTTOM].zones[..1], &[[0.0, 0.2]]));
        b.pull(edge(TOP, 0, 0), 0.1);
        assert!((b.sides[BOTTOM].range()[0] - 0.1).abs() < 1e-4);
    }
}
