//! Matching a backlight to the screen it sits behind (`ui/screens/match.slint`): what the screen
//! and the light show at each step, and what the matches made by eye say about the light
//! (`shimmer_config::tune`). Nothing is kept until the last step is done.

use crate::{MainWindow, MatchState};
use shimmer_api::Command;
use shimmer_canvas::from_light;
use shimmer_config::tune::{self, Light, MOST, Match, ROUND};
use shimmer_config::{Backlight, Component, backlight, channels};
use slint::{ComponentHandle, ModelRc, VecModel};

/// The test picture: four colours above, four below.
const PICTURE: [[u8; 3]; 8] = [
    [224, 52, 31],
    [31, 88, 224],
    [255, 194, 26],
    [26, 166, 74],
    [122, 47, 208],
    [232, 228, 218],
    [17, 179, 196],
    [226, 87, 28],
];
const LOOK: usize = 5;
const PICKED: usize = 6;

/// The pad: its size, how far its edges are from the middle in hue, and its two directions, to
/// cooler and to greener looks.
const PAD: (u32, u32) = (270, 190);
const REACH: f32 = 0.09;
const COOLER: [f32; 2] = [-0.74, -0.67];
const GREENER: [f32; 2] = [-0.67, 0.74];

fn shift(x: f32, y: f32) -> [f32; 2] {
    [0, 1].map(|k| REACH * (x * COOLER[k] + y * GREENER[k]))
}

pub struct Matching {
    /// The output's number, the component's place on it and its first LED.
    pub header: u8,
    pub index: usize,
    first_led: u16,
    before: Component,
    /// The shape of its canvas, and where each zone's middle is on it (0 to 1).
    shape: f32,
    middles: Vec<[f32; 2]>,
    step: usize,
    first_step: usize,
    order: [u8; 3],
    found: Vec<Match>,
    light: Light,
    zones: Backlight,
    /// The colour picked in the test picture.
    picked: [u8; 3],
}

impl Matching {
    /// Starts with component `c`; `look`: at the test picture, with the matches it has.
    pub fn new(
        (header, index, first_led): (u8, usize, u16),
        c: &Component,
        shape: f32,
        look: bool,
    ) -> Option<Self> {
        let zones = c.zones()?;
        let boxes = zones.boxes(c.leds, shape);
        let found = if look { c.matches.clone() } else { Vec::new() };
        let step = if look { LOOK } else { 0 };
        Some(Self {
            header,
            index,
            first_led,
            before: c.clone(),
            shape,
            middles: (boxes.iter())
                .map(|[x, y, w, h]| [x + w / 2.0, y + h / 2.0])
                .collect(),
            step,
            first_step: step,
            order: channels(c.order.as_deref().unwrap_or("RGB")),
            light: tune::solve(&found),
            found,
            zones,
            picked: [255; 3],
        })
    }

    /// The colour matched at this step.
    fn colour(&self) -> [u8; 3] {
        match self.step {
            PICKED => self.picked,
            n => ROUND[n.saturating_sub(1).min(ROUND.len() - 1)],
        }
    }

    /// The values that make the wall look like the colour of this step with the dot at `x`, `y`.
    fn sent(&self, x: f32, y: f32) -> [u8; 3] {
        let light = tune::moved(self.colour(), shift(x, y));
        (self.light.values(light)).map(|v| (v * 255.0).round() as u8)
    }

    pub fn swap(&mut self, a: u8, b: u8) {
        self.order = self.order.map(|c| match c {
            c if c == a => b,
            c if c == b => a,
            c => c,
        });
    }

    pub fn pick(&mut self, i: usize) {
        if let Some(&c) = PICTURE.get(i).filter(|_| self.step == LOOK) {
            (self.picked, self.step) = (c, PICKED);
        }
    }

    pub fn set_glow(&mut self, part: f32) {
        self.zones.glow = (part / 100.0).clamp(0.0, 1.0) * backlight::GLOW;
    }

    /// The next step, the dot at `x`, `y` kept as a match; false after the last.
    pub fn next(&mut self, x: f32, y: f32) -> bool {
        match self.step {
            0 => self.step = 1,
            LOOK => return false,
            n => {
                self.found.push(Match {
                    shown: self.colour(),
                    sent: self.sent(x, y),
                });
                if self.found.len() > MOST {
                    self.found.remove(0);
                }
                self.light = tune::solve(&self.found);
                self.step = if n == PICKED { LOOK } else { n + 1 };
            }
        }
        true
    }

    /// The step before, without what was matched since; false before the first.
    pub fn back(&mut self) -> bool {
        match self.step {
            n if n == self.first_step => return false,
            PICKED => self.step = LOOK,
            n => {
                self.step = n - 1;
                self.found.truncate(self.step.saturating_sub(1));
                self.light = tune::solve(&self.found);
            }
        }
        true
    }

    /// What it has the light show now; `before`: the test picture as it was before the matching.
    pub fn show(&self, x: f32, y: f32, before: bool) -> Command {
        let mut values: Vec<[u8; 3]> = (self.middles.iter())
            .map(|&[x, y]| match self.step {
                0 if x < 0.25 => [255, 0, 0],
                0 if x > 0.75 => [0, 0, 255],
                0 => [0, 255, 0],
                _ => PICTURE[(x * 4.0).clamp(0.0, 3.0) as usize + if y < 0.5 { 0 } else { 4 }],
            })
            .collect();
        let one = |px: &mut [u8; 3], order, light: Option<&Light>, gamma, gains| {
            tune::calibrate(px, order, light, gamma, gains, 10_000)
        };
        match self.step {
            0 => values
                .iter_mut()
                .for_each(|v| one(v, self.order, None, 10, [100; 3])),
            LOOK => {
                let after = self.after(self.before.clone());
                let c = if before { &self.before } else { &after };
                let zones = c.zones().unwrap_or_else(|| self.zones.clone());
                let table = zones.neighbours(c.leds, self.shape);
                let mut room = values.clone();
                tune::mix_zones(&table, &mut values, &mut room);
                let light = c.matched().then(|| tune::solve(&c.matches));
                let order = channels(c.order.as_deref().unwrap_or("RGB"));
                let gamma = (c.gamma.unwrap_or(c.usual_gamma()) * 10.0).round() as u8;
                let gains = c.balance.filter(|_| light.is_none()).unwrap_or([100; 3]);
                (values.iter_mut()).for_each(|v| one(v, order, light.as_ref(), gamma, gains));
            }
            _ => {
                let mut v = self.sent(x, y);
                one(&mut v, self.order, None, 10, [100; 3]);
                values.fill(v);
            }
        }
        Command::Show {
            header: self.header,
            first: self.first_led,
            values,
        }
    }

    /// Component `c` with what was matched.
    pub fn after(&self, mut c: Component) -> Component {
        let name: String = (self.order.iter())
            .map(|&i| ["R", "G", "B"][usize::from(i.min(2))])
            .collect();
        c.order = (name != "RGB").then_some(name);
        c.matches.clone_from(&self.found);
        c.backlight = Some(self.zones.clone());
        c
    }

    /// Puts this step on the screen.
    pub fn draw(&self, ui: &MainWindow) {
        let g = ui.global::<MatchState>();
        let colour = |[r, g, b]: [u8; 3]| slint::Color::from_rgb_u8(r, g, b);
        g.set_first(self.first_step as i32);
        g.set_glow(
            if self
                .zones
                .neighbours(self.before.leds, self.shape)
                .is_empty()
                && self.zones.glow > 0.0
            {
                -1.0
            } else {
                self.zones.glow / backlight::GLOW * 100.0
            },
        );
        g.set_colour(colour(self.colour()));
        g.set_picture(ModelRc::new(VecModel::from(PICTURE.map(colour).to_vec())));
        g.set_x(0.0);
        g.set_y(0.0);
        if !matches!(self.step, 0 | LOOK) {
            g.set_pad(pad(self.colour()));
        }
        g.set_step(self.step as i32);
        g.set_open(true);
    }
}

/// The looks around `colour` that the dot can give the wall, with round corners.
fn pad(colour: [u8; 3]) -> slint::Image {
    let (w, h) = PAD;
    const ROUND: f32 = 12.0;
    let mut px = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h);
    for (i, p) in px.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
        let (w, h) = (w as f32, h as f32);
        let light = tune::moved(colour, shift(x / w * 2.0 - 1.0, y / h * 2.0 - 1.0));
        let most = light.into_iter().fold(1e-6, f32::max);
        let [r, g, b] = light.map(|v| from_light((v / most).max(0.0)));
        let (dx, dy) = (
            (ROUND - x.min(w - x)).max(0.0),
            (ROUND - y.min(h - y)).max(0.0),
        );
        let a = ((ROUND + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0) * 255.0) as u8;
        *p = slint::Rgba8Pixel { r, g, b, a };
    }
    slint::Image::from_rgba8(px)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light() -> Component {
        Component {
            kind: backlight::KIND.into(),
            leds: 12,
            ..Default::default()
        }
    }

    fn values(c: Command) -> Vec<[u8; 3]> {
        match c {
            Command::Show { values, .. } => values,
            _ => unreachable!(),
        }
    }

    #[test]
    fn a_round_keeps_four_matches_and_the_order_and_back_drops_them() {
        let mut m = Matching::new((4, 0, 0), &light(), 1.78, false).unwrap();
        let first = values(m.show(0.0, 0.0, false));
        assert_eq!(first.len(), 12);
        assert!(first.contains(&[255, 0, 0]) && first.contains(&[0, 0, 255]));
        m.swap(0, 1);
        assert!(m.next(0.0, 0.0));
        let white = values(m.show(0.0, 0.0, false));
        assert!(white.iter().all(|v| *v == white[0] && v[0] > 0));
        let cool = values(m.show(1.0, 0.0, false));
        // red and green are swapped: the second value is red
        let share = |v: [u8; 3]| f32::from(v[2]) / f32::from(v[1].max(1));
        assert!(share(cool[0]) > share(white[0]), "{cool:?} {white:?}");
        for _ in 0..4 {
            assert!(m.next(0.1, -0.1));
        }
        assert_eq!(m.step, LOOK);
        let done = m.after(light());
        assert_eq!(
            (done.matches.len(), done.order.as_deref()),
            (4, Some("GRB"))
        );
        // a colour picked in the picture adds one more; leaving it adds none
        m.pick(3);
        assert!(m.back() && m.step == LOOK && m.found.len() == 4);
        m.pick(3);
        assert!(m.next(0.0, 0.0) && m.step == LOOK && m.found.len() == 5);
        assert!(!m.next(0.0, 0.0), "done");
        assert!(m.back() && m.step == 4 && m.found.len() == 3);
        (0..4).for_each(|_| assert!(m.back()));
        assert!(!m.back(), "left");
        // the test picture alone: before and after differ once something is matched
        let mut m = Matching::new((4, 0, 0), &light(), 1.78, true).unwrap();
        assert_eq!(
            values(m.show(0.0, 0.0, false)),
            values(m.show(0.0, 0.0, true))
        );
        m.pick(5);
        assert!(m.next(0.3, 0.0));
        assert_ne!(
            values(m.show(0.0, 0.0, false)),
            values(m.show(0.0, 0.0, true))
        );
        assert!(Matching::new((4, 0, 0), &Component::default(), 1.6, true).is_none());
    }
}
