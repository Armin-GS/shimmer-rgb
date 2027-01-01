//! Settings storage, one TOML file per kind of setting: what is plugged into each ARGB header (an
//! ordered chain of components) and the colours each device
//! showed last, restored when the daemon starts.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use shimmer_canvas::Shape;
use std::{fs, io, path::Path};

pub mod backlight;
pub use backlight::Backlight;
pub mod tune;

/// One thing on a header: a fan, pump, strip or backlight. Chained components take consecutive LED ranges;
/// `copies` are identical items on a splitter that share one range.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Component {
    pub name: String,
    pub kind: String,
    pub leds: u16,
    pub copies: u8,
    /// Where it sits on the canvas; none until it is placed in the layout editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// Each LED in mm from the component's centre, before scale and rotation, when set in the LED
    /// editor; empty (or a count that no longer matches `leds`) follows the shape.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spots: Vec<[f32; 2]>,
    /// Further places an LED lights (one LED seen in two spots, as on some pump heads).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<Extra>,
    /// White balance: red, green and blue in percent, applied to everything this component shows
    /// (none: 100 each).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance: Option<[u8; 3]>,
    /// The order the component reads red, green and blue in, as "GRB", where the header's own
    /// order differs (none: as the header).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<String>,
    /// Gamma applied to each channel before the white balance, 1 to 3 (1: colours as sent; none:
    /// `usual_gamma`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamma: Option<f32>,
    /// Width in mm of the round patch of the canvas each LED averages (none: the one point under
    /// it); with `slices`, how far each LED's zone grows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub led_size: Option<f32>,
    /// Each LED averages a zone in its slice of the circle (`shimmer_canvas::Wedge`) instead of
    /// a round patch; for fans and pumps.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub slices: bool,
    /// Taken off the canvas on the Layout page: an output that is on does not place it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off_canvas: bool,
    /// The canvas of the layout it sits on: 0 the main one, else a space's id.
    #[serde(default, skip_serializing_if = "is_main")]
    pub space: u16,
    /// Which part of the picture each zone copies, for a backlight (`Component::zones`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backlight: Option<Backlight>,
    /// Colours matched by eye to the screen it sits behind (`tune`); any of them take the place of
    /// its gamma and white balance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matches: Vec<tune::Match>,
}

fn is_main(n: &u16) -> bool {
    *n == 0
}

/// The channel each LED of a component reading colours in `order` ("GRB") takes from red (0),
/// green (1) and blue (2); in order for anything that is not the three letters once each.
pub fn channels(order: &str) -> [u8; 3] {
    let mut out = [3; 3];
    for (o, c) in out.iter_mut().zip(order.bytes()) {
        *o = b"RGB".iter().position(|&k| k == c).map_or(3, |i| i as u8);
    }
    let mut seen = out;
    seen.sort_unstable();
    if order.len() == 3 && seen == [0, 1, 2] {
        out
    } else {
        [0, 1, 2]
    }
}

// ─── Known parts ──────────────────────────────────────────────────
/// A known part's LED layout (`data/components.toml`): its LEDs in chain order, in mm from its
/// centre.
#[derive(Clone, Debug, Deserialize)]
pub struct Model {
    pub name: String,
    pub brand: String,
    /// One of the component kinds: Fan, Pump, Strip or Other.
    pub kind: String,
    pub spots: Vec<[f32; 2]>,
}

/// Every known part, by brand and then name.
pub fn models() -> &'static [Model] {
    static MODELS: std::sync::OnceLock<Vec<Model>> = std::sync::OnceLock::new();
    MODELS.get_or_init(|| {
        #[derive(Deserialize)]
        struct File {
            component: Vec<Model>,
        }
        let text = include_str!("../../../../data/components.toml");
        let mut all = toml::from_str::<File>(text).map_or_else(|_| Vec::new(), |f| f.component);
        all.retain(|m| !m.spots.is_empty());
        all.sort_by(|a, b| (&a.brand, &a.name).cmp(&(&b.brand, &b.name)));
        all
    })
}

/// A second spot of LED `led` (0-based in the component), in the same frame as `spots`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Extra {
    pub led: u16,
    pub at: [f32; 2],
}

/// A component's place on the canvas: centre in mm from the canvas's top left, rotation in
/// degrees clockwise, scale along its own width and height (1 is its real size; a negative width
/// mirrors it, so its LEDs run the other way), and its shape when the user chose one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
    #[serde(alias = "scale")]
    pub scale_x: f32,
    #[serde(default = "one")]
    pub scale_y: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<Shape>,
}

fn one() -> f32 {
    1.0
}

impl Place {
    /// Where a component lands when it is placed: the canvas centre, real size.
    pub const CENTRE: Place = Place {
        x: 320.0,
        y: 200.0,
        rotation: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
        shape: None,
    };
}

impl Component {
    /// The shape chosen in the layout, else a ring for fans and pumps and a line for the rest.
    pub fn shape(&self) -> Shape {
        match self.place.and_then(|p| p.shape) {
            Some(s) => s,
            None if matches!(self.kind.as_str(), "Fan" | "Pump") => Shape::Ring,
            None => Shape::Line,
        }
    }

    /// Canvas position of each of its LEDs at `place`.
    pub fn points(&self, p: &Place) -> impl Iterator<Item = (f32, f32)> {
        self.locals().into_iter().map(move |l| {
            shimmer_canvas::to_canvas(l, (p.x, p.y), p.rotation, (p.scale_x, p.scale_y))
        })
    }

    /// Takes `model`'s name, kind, LED count and LED layout; where it sits, its copies, colour
    /// calibration and sampling stay.
    pub fn use_model(&mut self, model: &Model) {
        self.name.clone_from(&model.name);
        self.kind.clone_from(&model.kind);
        self.leds = model.spots.len() as u16;
        self.spots.clone_from(&model.spots);
        self.extra.clear();
    }

    /// A backlight's zones: as set, else shared out over a canvas of the usual shape; none for
    /// every other kind.
    pub fn zones(&self) -> Option<Backlight> {
        (self.kind == backlight::KIND).then(|| {
            (self.backlight.clone()).unwrap_or_else(|| Backlight::new(self.leds, USUAL_SHAPE))
        })
    }

    /// Whether its colours follow matches made by eye: a backlight's do.
    pub fn matched(&self) -> bool {
        self.kind == backlight::KIND && !self.matches.is_empty()
    }

    /// The gamma it has until one is set: a backlight gives the light the screen gives for a
    /// colour (2.2), everything else shows colours as sent (1).
    pub fn usual_gamma(&self) -> f32 {
        if self.kind == backlight::KIND {
            2.2
        } else {
            1.0
        }
    }

    /// Whether it can sample by slice: a fan or a pump.
    pub fn can_slice(&self) -> bool {
        matches!(self.kind.as_str(), "Fan" | "Pump")
    }

    /// Each LED's slice zone in its own frame, when it samples by slice.
    pub fn wedges(&self) -> Option<Vec<shimmer_canvas::Wedge>> {
        (self.slices && self.can_slice())
            .then(|| shimmer_canvas::Wedge::around(&self.locals(), self.led_size.unwrap_or(0.0)))
    }

    /// Whether its LEDs were placed one by one in the LED editor.
    pub fn custom(&self) -> bool {
        self.spots.len() == usize::from(self.leds)
    }

    /// Each LED in mm from its centre, before scale and rotation.
    pub fn locals(&self) -> Vec<(f32, f32)> {
        let n = usize::from(self.leds);
        if let Some(b) = self.zones() {
            // the middle of each zone, on a canvas of the usual size
            let [_, _, w, h] = canvas_rect();
            let mid =
                |[x, y, bw, bh]: [f32; 4]| ((x + bw / 2.0 - 0.5) * w, (y + bh / 2.0 - 0.5) * h);
            let mut all: Vec<_> = b.boxes(self.leds, w / h).into_iter().map(mid).collect();
            all.resize(n, (0.0, 0.0));
            return all;
        }
        if self.custom() {
            return self.spots.iter().map(|&[x, y]| (x, y)).collect();
        }
        let shape = self.shape();
        (0..n).map(|i| shape.local(i, n)).collect()
    }

    // ── LED editor ───────────────────────────────────────────────
    /// Back to a preset shape: its own spots and extra spots are dropped.
    pub fn set_shape(&mut self, shape: Shape) {
        self.spots.clear();
        self.extra.clear();
        if let Some(p) = &mut self.place {
            p.shape = Some(shape);
        }
    }

    /// LEDs in rows and columns 20 mm apart, as square as the count allows, left to right then
    /// top to bottom.
    pub fn set_grid(&mut self) {
        let n = usize::from(self.leds);
        let cols = (n as f32).sqrt().ceil().max(1.0) as usize;
        let rows = n.div_ceil(cols);
        let at = |i: usize, count: usize| (i as f32 - (count as f32 - 1.0) / 2.0) * 20.0;
        self.spots = (0..n)
            .map(|i| [at(i % cols, cols), at(i / cols, rows)])
            .collect();
        self.extra.clear();
    }

    /// LED `led` to `at` (mm from the centre); the other LEDs keep where they are now.
    pub fn move_led(&mut self, led: usize, at: [f32; 2]) {
        self.make_custom();
        if let Some(s) = self.spots.get_mut(led) {
            *s = at;
        }
    }

    /// Moves LEDs `leds` by `by` mm; the others keep where they are.
    pub fn move_leds(&mut self, leds: &[usize], by: [f32; 2]) {
        self.make_custom();
        for &i in leds {
            if let Some(s) = self.spots.get_mut(i) {
                *s = [s[0] + by[0], s[1] + by[1]];
            }
        }
    }

    /// Turns LEDs `leds` by `degrees` clockwise around the middle of their bounds.
    pub fn turn_leds(&mut self, leds: &[usize], degrees: f32) {
        self.make_custom();
        let picked: Vec<(f32, f32)> = leds
            .iter()
            .filter_map(|&i| self.spots.get(i))
            .map(|&[x, y]| (x, y))
            .collect();
        let Some((cx, cy)) = middle(&picked) else {
            return;
        };
        let (sin, cos) = degrees.to_radians().sin_cos();
        for &i in leds {
            if let Some(s) = self.spots.get_mut(i) {
                let (x, y) = (s[0] - cx, s[1] - cy);
                *s = [cx + x * cos - y * sin, cy + x * sin + y * cos];
            }
        }
    }

    /// Centres the LEDs (second spots included) on the component's centre and moves its place the
    /// other way, so no LED moves on the canvas and its box fits the LEDs.
    pub fn fit_box(&mut self) {
        let all: Vec<(f32, f32)> = self
            .locals()
            .into_iter()
            .chain(
                self.extra
                    .iter()
                    .filter(|e| e.led < self.leds)
                    .map(|e| (e.at[0], e.at[1])),
            )
            .collect();
        let Some((cx, cy)) = middle(&all).filter(|&(x, y)| x.abs() >= 0.05 || y.abs() >= 0.05)
        else {
            return;
        };
        self.make_custom();
        self.spots
            .iter_mut()
            .for_each(|s| *s = [s[0] - cx, s[1] - cy]);
        self.extra
            .iter_mut()
            .for_each(|e| e.at = [e.at[0] - cx, e.at[1] - cy]);
        if let Some(p) = &mut self.place {
            let (sin, cos) = p.rotation.to_radians().sin_cos();
            let (x, y) = (cx * p.scale_x, cy * p.scale_y);
            (p.x, p.y) = (p.x + x * cos - y * sin, p.y + x * sin + y * cos);
        }
    }

    /// Runs the LEDs the other way: LED 1 takes the last LED's spot.
    pub fn reverse_leds(&mut self) {
        self.make_custom();
        self.spots.reverse();
        let last = self.leds.saturating_sub(1);
        self.extra
            .iter_mut()
            .for_each(|e| e.led = last - e.led.min(last));
    }

    /// Moves every LED one spot along: LED 1 takes LED 2's spot, the last LED takes LED 1's.
    pub fn step_leds(&mut self) {
        self.make_custom();
        self.spots.rotate_left(1);
        let n = self.leds.max(1);
        self.extra
            .iter_mut()
            .for_each(|e| e.led = (e.led + n - 1) % n);
    }

    /// A second spot for LED `led`, 15 mm right of its first (one per LED).
    pub fn add_spot(&mut self, led: u16) {
        let Some(&(x, y)) = self.locals().get(usize::from(led)) else {
            return;
        };
        self.extra.retain(|e| e.led != led);
        self.extra.push(Extra {
            led,
            at: [x + 15.0, y],
        });
    }

    pub fn move_spot(&mut self, led: u16, at: [f32; 2]) {
        if let Some(e) = self.extra.iter_mut().find(|e| e.led == led) {
            e.at = at;
        }
    }

    pub fn remove_spot(&mut self, led: u16) {
        self.extra.retain(|e| e.led != led);
    }

    fn make_custom(&mut self) {
        if !self.custom() {
            self.spots = self.locals().into_iter().map(|(x, y)| [x, y]).collect();
        }
    }
}

/// The middle of the bounds of `points`; none without points.
fn middle(points: &[(f32, f32)]) -> Option<(f32, f32)> {
    let first = *points.first()?;
    let (lo, hi) = points.iter().fold((first, first), |(lo, hi), &(x, y)| {
        ((lo.0.min(x), lo.1.min(y)), (hi.0.max(x), hi.1.max(y)))
    });
    Some(((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0))
}

/// What is plugged into one output, in chain order, with the output's name and address.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HeaderSetup {
    pub number: u8,
    #[serde(default)]
    pub component: Vec<Component>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Host name or IP address of a network device.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub address: String,
    /// Brightness of everything this output shows, in percent (none: 100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness: Option<u8>,
    /// Turned off on the Devices page: a header stays dark, a network device is not streamed to.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// A USB device whose protocol no test on the device has confirmed yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub untested: bool,
    /// A USB output in the Risky tier (docs/safety.md rule 13): the warning that names its known
    /// case; empty for every other output.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub risk: String,
    /// The user ticked "I understand" under the warning (or "I take responsibility" on an
    /// experimental output); until then a Risky or experimental output is not lit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub accepted: bool,
    /// Where a USB output's packets come from, by rank (1 the maker's software to 5 a distant
    /// match); 0 when not told (other outputs).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub source: u8,
    /// Whether a USB output can write the device's memory apart from its colours: 0 no, 1 an
    /// established lighting app sends that write, 2 none is known to send it safely.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub save: u8,
    /// The user turned writing to the device's memory on (only where `save` is not 0).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub write: bool,
    /// The models a USB device's product ID is shared by (from the daemon; empty for most).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    /// The model the user picked among `models` (empty: the first).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// A USB output with no colour, one brightness per LED: 0 no, 1 yes, 2 a Slash bar (from
    /// the daemon).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub mono: u8,
    /// The settings a Slash bar keeps, as last sent from here.
    #[serde(default, skip_serializing_if = "SlashKept::unset")]
    pub kept: SlashKept,
}

/// Settings a Slash bar keeps itself, as last sent from Shimmer RGB (none: not sent from here).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SlashKept {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lid: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dim: Option<bool>,
    /// The battery level dimming starts below, in percent (100: always; 0: 20).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub level: u8,
    /// The user turned on changing these.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
}

impl SlashKept {
    fn unset(&self) -> bool {
        *self == Self::default()
    }
}

fn is_zero(v: &u8) -> bool {
    *v == 0
}

impl HeaderSetup {
    /// No source drives this exact device: it is driven like a similar one (rank 4 or 5).
    pub fn experimental(&self) -> bool {
        self.source >= 4
    }

    /// Whether the output is lit: turned on, and its risk accepted when it has one.
    pub fn lit(&self) -> bool {
        !self.off && ((self.risk.is_empty() && !self.experimental()) || self.accepted)
    }

    pub fn total(&self) -> u16 {
        self.component.iter().map(|c| c.leds).sum()
    }

    /// First LED of each component, in chain order.
    pub fn starts(&self) -> Vec<u16> {
        self.component
            .iter()
            .scan(0, |at, c| Some(std::mem::replace(at, *at + c.leds)))
            .collect()
    }

    /// How many LEDs each address of the header lights, in chain order: a component's copies.
    pub fn copies(&self) -> Vec<u8> {
        self.component
            .iter()
            .flat_map(|c| std::iter::repeat_n(c.copies.max(1), usize::from(c.leds)))
            .collect()
    }

    /// White balance of each LED on the header, in chain order (percent red, green, blue), scaled
    /// by the output's brightness, and 0 while it is off.
    pub fn balance(&self) -> Vec<[u8; 3]> {
        let level = if !self.lit() {
            0
        } else {
            u16::from(self.brightness.unwrap_or(100).min(100))
        };
        let scaled = |b: [u8; 3]| b.map(|v| (u16::from(v) * level / 100) as u8);
        self.component
            .iter()
            .flat_map(|c| {
                let own = c.balance.filter(|_| !c.matched());
                std::iter::repeat_n(scaled(own.unwrap_or([100; 3])), usize::from(c.leds))
            })
            .collect()
    }

    /// Channel order of each LED on the header, in chain order (`channels`).
    pub fn channels(&self) -> Vec<[u8; 3]> {
        self.component
            .iter()
            .flat_map(|c| {
                std::iter::repeat_n(
                    channels(c.order.as_deref().unwrap_or("RGB")),
                    usize::from(c.leds),
                )
            })
            .collect()
    }

    /// What matching the screen changes about the components of the header.
    pub fn tuned(&self, tiles: &[Placing]) -> Vec<tune::Tuned> {
        let parts = self.component.iter().zip(self.starts());
        parts
            .map(|(c, first)| tune::Tuned {
                first,
                count: c.leds,
                neighbours: (c.zones().filter(|_| c.place.is_some())).map_or(Vec::new(), |b| {
                    b.neighbours(c.leds, screen(tiles, c.space).1)
                }),
                light: c.matched().then(|| tune::solve(&c.matches)),
            })
            .filter(|t| t.light.is_some() || !t.neighbours.is_empty())
            .collect()
    }

    /// Gamma of each LED on the header in tenths (10 to 30), in chain order.
    pub fn gamma(&self) -> Vec<u8> {
        self.component
            .iter()
            .flat_map(|c| {
                std::iter::repeat_n(
                    (c.gamma.unwrap_or(c.usual_gamma()).clamp(1.0, 3.0) * 10.0).round() as u8,
                    usize::from(c.leds),
                )
            })
            .collect()
    }

    /// Radius in canvas pixels of the patch each LED on the header averages, in chain order
    /// (`Component::led_size`; 0 for one pixel).
    pub fn sizes(&self, tiles: &[Placing]) -> Vec<f32> {
        self.component
            .iter()
            .flat_map(|c| {
                let r = match c.wedges() {
                    Some(_) => 0.0,
                    None => c.led_size.unwrap_or(0.0).max(0.0) / 2.0 / shimmer_canvas::MM_PER_PX,
                };
                let [_, _, w, h] = on_canvas(tiles, c.space, [0.0, 0.0, r, r]);
                std::iter::repeat_n(w.min(h), usize::from(c.leds))
            })
            .collect()
    }

    /// The part of the canvas each LED averages, in chain order: its slice where the component
    /// samples by slice (`Component::slices`), its box where it is a backlight; none for the
    /// others and for what is not placed.
    pub fn slices(&self, tiles: &[Placing]) -> Vec<Option<shimmer_canvas::Zone>> {
        use shimmer_canvas::Zone;
        let mut out = Vec::new();
        for c in &self.component {
            let n = usize::from(c.leds);
            if let Some(b) = c.zones().filter(|_| c.place.is_some()) {
                let ([tx, ty, tw, th], shape) = screen(tiles, c.space);
                let mut boxes: Vec<_> = (b.boxes(c.leds, shape).into_iter())
                    .map(|[x, y, w, h]| Some(Zone::Box([tx + x * tw, ty + y * th, w * tw, h * th])))
                    .collect();
                boxes.resize(n, None);
                out.extend(boxes);
                continue;
            }
            let (Some(p), Some(wedges)) = (&c.place, c.wedges()) else {
                out.extend(std::iter::repeat_n(None, n));
                continue;
            };
            // local mm to canvas pixels: stretch, turn, to pixels, onto the canvas's tile
            let mm = shimmer_canvas::MM_PER_PX;
            let [_, _, kx, ky] = on_canvas(tiles, c.space, [0.0, 0.0, 1.0, 1.0]);
            let [x, y, ..] = on_canvas(tiles, c.space, [p.x / mm, p.y / mm, 0.0, 0.0]);
            let (sin, cos) = p.rotation.to_radians().sin_cos();
            let f = [
                kx / mm * cos * p.scale_x,
                -kx / mm * sin * p.scale_y,
                ky / mm * sin * p.scale_x,
                ky / mm * cos * p.scale_y,
            ];
            let det = f[0] * f[3] - f[1] * f[2];
            if det.abs() < 1e-9 {
                out.extend(std::iter::repeat_n(None, n));
                continue;
            }
            let to_local = [f[3] / det, -f[1] / det, -f[2] / det, f[0] / det];
            out.extend(wedges.into_iter().map(|wedge| {
                Some(Zone::Slice(shimmer_canvas::Slice {
                    centre: [x, y],
                    to_local,
                    wedge,
                }))
            }));
        }
        out
    }

    /// Canvas position of each LED on the header, in chain order: placed components where they
    /// sit (on their canvas's tile, `Setup::tiles`), the others in the header's default row.
    pub fn points(&self, tiles: &[Placing]) -> Vec<[f32; 2]> {
        let h = usize::from(self.number.clamp(1, 3)) - 1;
        let mut out = Vec::new();
        for c in &self.component {
            match &c.place {
                Some(_) if c.kind == backlight::KIND => {
                    // over the whole canvas, wherever it was put
                    let ([tx, ty, tw, th], _) = screen(tiles, c.space);
                    let [_, _, w, h] = canvas_rect();
                    out.extend(
                        (c.locals().into_iter())
                            .map(|(x, y)| [tx + (x / w + 0.5) * tw, ty + (y / h + 0.5) * th]),
                    );
                }
                Some(p) => out.extend(c.points(p).map(|(x, y)| {
                    let [x, y, ..] = on_canvas(tiles, c.space, [x, y, 0.0, 0.0]);
                    [x, y]
                })),
                None => out.extend((out.len()..out.len() + usize::from(c.leds)).map(|i| {
                    let (x, y) = shimmer_canvas::default_point(h, i);
                    [x, y]
                })),
            }
        }
        out
    }
}

/// Where devices on one canvas land on the engine's canvas (`Setup::placing`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placing {
    pub id: u16,
    /// its tile in engine pixels
    pub tile: [f32; 4],
    /// its width and height in mm
    pub size: [f32; 2],
}

/// The tile of canvas `space` in engine pixels, and how many times as wide as high the canvas is.
fn screen(placing: &[Placing], space: u16) -> ([f32; 4], f32) {
    let whole = [
        0.0,
        0.0,
        shimmer_canvas::WIDTH as f32,
        shimmer_canvas::HEIGHT as f32,
    ];
    (placing.iter().find(|p| p.id == space))
        .map_or((whole, USUAL_SHAPE), |p| (p.tile, p.size[0] / p.size[1]))
}

/// How many times as wide as high a canvas is until it is resized.
const USUAL_SHAPE: f32 = 1.6;

/// A point (`w`, `h` 0) or a box of canvas `space` in engine pixels as if the canvas were
/// 640 x 400 mm, on its tile, scaled to the canvas's real size and kept on it; unchanged when
/// there is no placing for the canvas.
fn on_canvas(placing: &[Placing], space: u16, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
    let Some(p) = placing.iter().find(|p| p.id == space) else {
        return [x, y, w, h];
    };
    let mm = shimmer_canvas::MM_PER_PX;
    let (fx, fy) = (mm / p.size[0], mm / p.size[1]);
    let [tx, ty, tw, th] = p.tile;
    [
        tx + (x * fx).clamp(0.0, 1.0) * tw,
        ty + (y * fy).clamp(0.0, 1.0) * th,
        w * fx * tw,
        h * fy * th,
    ]
}

/// The first number an output gets. Numbers below hold a Gigabyte board's ARGB headers 1 to 3
/// until the board's USB outputs take them over (`add_zones`).
pub const FIRST_NETWORK: u8 = 4;
/// Most network devices in the setup.
pub const MAX_NETWORK: u8 = 8;
/// Most LEDs Shimmer RGB streams to one network device.
pub const MAX_NETWORK_LEDS: u16 = 1500;
/// Address of an OpenRGB zone's output: this prefix, then the zone's key.
pub const OPENRGB: &str = "openrgb:";
/// The first number an OpenRGB zone gets, after the network devices.
pub const FIRST_OPENRGB: u8 = FIRST_NETWORK + MAX_NETWORK;
/// Most OpenRGB zones in the setup.
pub const MAX_OPENRGB: u8 = 32;
/// Address of a Windows Dynamic Lighting array's output: this prefix, then the array's key.
pub const LAMPS: &str = "lamparray:";
/// The first number a Dynamic Lighting array gets, after the OpenRGB zones.
pub const FIRST_LAMPS: u8 = FIRST_OPENRGB + MAX_OPENRGB;
/// Most Dynamic Lighting arrays in the setup.
pub const MAX_LAMPS: u8 = 16;
/// Address of a USB device driven from a protocol file: this prefix, then its key.
pub const USB: &str = "usb:";
/// The first number a USB device gets, after the Dynamic Lighting arrays.
pub const FIRST_USB: u8 = FIRST_LAMPS + MAX_LAMPS;
/// Most USB devices in the setup.
pub const MAX_USB: u8 = 32;

/// The file with the keys smart lights gave at pairing, beside the setup and apart from it, so no
/// backup or report carries them.
pub const KEYS: &str = "network-keys.toml";

/// `KEYS`: each light's address (without what follows its slash) and its key.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NetworkKeys {
    #[serde(default)]
    key: Vec<(String, String)>,
}

impl NetworkKeys {
    /// The key of `light`; empty when it was not paired.
    pub fn of(&self, light: &str) -> String {
        let found = self.key.iter().find(|k| k.0 == light);
        found.map(|k| k.1.clone()).unwrap_or_default()
    }

    /// Keeps `key` for `light`; an empty one forgets it.
    pub fn set(&mut self, light: &str, key: &str) {
        self.key.retain(|k| k.0 != light);
        if !key.is_empty() {
            self.key.push((light.into(), key.into()));
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    #[serde(default)]
    pub header: Vec<HeaderSetup>,
    /// Name of the layout in use, whose places are the ones above; empty: "Desk".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub layout: String,
    /// Every saved layout, the one in use as it was last stored (`store_layout`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layouts: Vec<SavedLayout>,
    /// The last `BACKUPS` layouts as they were before Auto-arrange, an import or a restore
    /// replaced them, newest first, each named for the menu.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backup: Vec<SavedLayout>,
}

/// How many layout backups are kept.
pub const BACKUPS: usize = 10;

/// One arrangement of the canvas: where each component sits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedLayout {
    pub name: String,
    #[serde(default)]
    pub item: Vec<Placed>,
    /// Canvases beside the main one, such as the case and the desk.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub space: Vec<Space>,
    /// The main canvas's name; empty: "Main".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub main: String,
    /// The main canvas's place and size in mm, as `Space::rect`.
    #[serde(default = "canvas_rect", skip_serializing_if = "is_canvas_rect")]
    pub main_rect: [f32; 4],
}

impl Default for SavedLayout {
    fn default() -> Self {
        Self {
            name: String::new(),
            item: Vec::new(),
            space: Vec::new(),
            main: String::new(),
            main_rect: canvas_rect(),
        }
    }
}

/// A canvas's place and size when nothing set them: 640 x 400 mm at the origin.
fn canvas_rect() -> [f32; 4] {
    [0.0, 0.0, 640.0, 400.0]
}

fn is_canvas_rect(r: &[f32; 4]) -> bool {
    *r == canvas_rect()
}

/// The smallest a canvas gets, each way in mm.
pub const MIN_CANVAS: f32 = 100.0;

/// A canvas of a layout beside the main one, with components of its own and its own effect
/// (none: the main canvas's). Components and scene layers keep its `id`, so they follow a
/// rename.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Space {
    pub id: u16,
    pub name: String,
    /// Its place beside the other canvases and its size: x, y, width, height in mm. Devices sit
    /// on it in mm from its top left.
    #[serde(default = "canvas_rect")]
    pub rect: [f32; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<shimmer_effects::Effect>,
}

/// A component's place in a saved layout, found again by its header and name (the n-th of that
/// name on the header for identical names), so it survives changes to the chain.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Placed {
    pub header: u8,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spots: Vec<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<Extra>,
    #[serde(default, skip_serializing_if = "is_main")]
    pub space: u16,
}

impl Setup {
    /// Name of the layout in use.
    pub fn layout_name(&self) -> &str {
        if self.layout.is_empty() {
            "Desk"
        } else {
            &self.layout
        }
    }

    /// Every layout name, in the order they were made.
    pub fn layout_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.layouts.iter().map(|l| l.name.clone()).collect();
        if !names.iter().any(|n| n == self.layout_name()) {
            names.insert(0, self.layout_name().into());
        }
        names
    }

    /// Stores the places in use under the current layout's name.
    pub fn store_layout(&mut self) {
        let mut item = Vec::new();
        for h in &self.header {
            for c in &h.component {
                item.push(Placed {
                    header: h.number,
                    name: c.name.clone(),
                    place: c.place,
                    spots: c.spots.clone(),
                    extra: c.extra.clone(),
                    space: c.space,
                });
            }
        }
        let mut saved = SavedLayout {
            name: self.layout_name().into(),
            item,
            ..SavedLayout::default()
        };
        match self.layouts.iter().position(|l| l.name == saved.name) {
            Some(i) => {
                let old = &mut self.layouts[i];
                (saved.space, saved.main) = (
                    std::mem::take(&mut old.space),
                    std::mem::take(&mut old.main),
                );
                saved.main_rect = old.main_rect;
                self.layouts[i] = saved;
            }
            None => self.layouts.push(saved),
        }
    }

    /// Saved layout `name` (empty: the one in use).
    fn saved(&self, name: &str) -> Option<&SavedLayout> {
        let name = if name.is_empty() {
            self.layout_name()
        } else {
            name
        };
        self.layouts.iter().find(|l| l.name == name)
    }

    /// The layout in use as saved, to change its canvases.
    fn saved_mut(&mut self) -> &mut SavedLayout {
        self.store_layout();
        let name = self.layout_name().to_string();
        self.layouts.iter_mut().find(|l| l.name == name).unwrap()
    }

    /// The spaces of the layout in use.
    pub fn spaces(&self) -> &[Space] {
        self.spaces_of("")
    }

    /// The spaces of the layout in use, to change.
    pub fn spaces_mut(&mut self) -> &mut Vec<Space> {
        &mut self.saved_mut().space
    }

    /// The spaces of saved layout `name` (empty: the one in use).
    pub fn spaces_of(&self, name: &str) -> &[Space] {
        self.saved(name).map_or(&[], |l| &l.space)
    }

    /// Every canvas of saved layout `name` (empty: the one in use) by id and name, the main one
    /// (id 0) first.
    pub fn canvases_of(&self, name: &str) -> Vec<(u16, String)> {
        let main = self.saved(name).map_or("", |l| &l.main);
        let main = if main.is_empty() { "Main" } else { main };
        std::iter::once((0, main.to_string()))
            .chain(self.spaces_of(name).iter().map(|s| (s.id, s.name.clone())))
            .collect()
    }

    /// Every canvas of saved layout `name` (empty: the one in use) by id with its place and size
    /// in mm, the main one first.
    pub fn canvas_rects(&self, name: &str) -> Vec<(u16, [f32; 4])> {
        let main = self.saved(name).map_or_else(canvas_rect, |l| l.main_rect);
        std::iter::once((0, main))
            .chain(self.spaces_of(name).iter().map(|s| (s.id, s.rect)))
            .collect()
    }

    /// Canvas `id` of the layout in use: its width and height in mm.
    pub fn canvas_size(&self, id: u16) -> [f32; 2] {
        let r = self
            .canvas_rects("")
            .into_iter()
            .find(|c| c.0 == id)
            .map_or_else(canvas_rect, |c| c.1);
        [r[2], r[3]]
    }

    /// Where devices on each canvas of saved layout `name` land on the engine's canvas: each
    /// canvas's tile (the whole canvas for one) and its size in mm (`HeaderSetup::points`).
    pub fn placing(&self, name: &str) -> Vec<Placing> {
        let tiles = self.tiles_of(name);
        self.canvas_rects(name)
            .iter()
            .map(|&(id, r)| Placing {
                id,
                tile: tiles.iter().find(|t| t.0 == id).map_or(
                    [
                        0.0,
                        0.0,
                        shimmer_canvas::WIDTH as f32,
                        shimmer_canvas::HEIGHT as f32,
                    ],
                    |t| t.1,
                ),
                size: [r[2], r[3]],
            })
            .collect()
    }

    /// Moves or resizes canvas `id` of the layout in use to `rect` (mm), at least `MIN_CANVAS`
    /// each way. With `keep_devices` its devices stay where they are beside the other canvases
    /// (a side or corner dragged); without, they move with it. Devices past a new edge are kept
    /// on it.
    pub fn set_canvas_rect(&mut self, id: u16, rect: [f32; 4], keep_devices: bool) {
        let rect = [
            rect[0],
            rect[1],
            rect[2].max(MIN_CANVAS),
            rect[3].max(MIN_CANVAS),
        ];
        let old = self
            .canvas_rects("")
            .into_iter()
            .find(|c| c.0 == id)
            .map_or_else(canvas_rect, |c| c.1);
        // every device stays on the canvas
        let (dx, dy) = if keep_devices {
            (old[0] - rect[0], old[1] - rect[1])
        } else {
            (0.0, 0.0)
        };
        for c in self.header.iter_mut().flat_map(|h| &mut h.component) {
            if c.space != id {
                continue;
            }
            if let Some(p) = c.place.as_mut() {
                p.x = (p.x + dx).clamp(0.0, rect[2]);
                p.y = (p.y + dy).clamp(0.0, rect[3]);
            }
        }
        let saved = self.saved_mut();
        if id == 0 {
            saved.main_rect = rect;
        } else if let Some(s) = saved.space.iter_mut().find(|s| s.id == id) {
            s.rect = rect;
        }
    }

    /// The canvas of the layout in use under a point given in mm from the top left of canvas
    /// `space`, and the point in mm from that canvas's top left; off every canvas, `space` with
    /// the point kept on it.
    pub fn canvas_at(&self, space: u16, x: f32, y: f32) -> (u16, f32, f32) {
        let rects = self.canvas_rects("");
        let Some(&(_, own)) = rects.iter().find(|c| c.0 == space) else {
            return (space, x, y);
        };
        let (wx, wy) = (own[0] + x, own[1] + y);
        match rects
            .iter()
            .find(|(_, r)| wx >= r[0] && wx <= r[0] + r[2] && wy >= r[1] && wy <= r[1] + r[3])
        {
            Some(&(id, r)) => (id, wx - r[0], wy - r[1]),
            None => (space, x.clamp(0.0, own[2]), y.clamp(0.0, own[3])),
        }
    }

    /// Where each canvas of saved layout `name` sits on the engine's canvas
    /// (`shimmer_scenes::tiles`).
    pub fn tiles_of(&self, name: &str) -> Vec<(u16, [f32; 4])> {
        let ids: Vec<u16> = self.canvases_of(name).iter().map(|c| c.0).collect();
        shimmer_scenes::tiles(&ids)
    }

    /// Adds a canvas named "Space <n>" and returns its id.
    pub fn add_space(&mut self) -> u16 {
        let names: Vec<String> = self.canvases_of("").into_iter().map(|c| c.1).collect();
        // to the right of the others
        let right = self
            .canvas_rects("")
            .iter()
            .map(|(_, r)| r[0] + r[2])
            .fold(0.0, f32::max);
        let spaces = self.spaces_mut();
        let id = spaces.iter().map(|s| s.id + 1).max().unwrap_or(1);
        let name = (1..)
            .map(|n| format!("Space {n}"))
            .find(|n| !names.contains(n))
            .unwrap();
        spaces.push(Space {
            id,
            name,
            rect: [right + 40.0, 0.0, 640.0, 400.0],
            effect: None,
        });
        id
    }

    /// Renames canvas `id` (0 the main one); false for an empty name or one another canvas has.
    pub fn rename_space(&mut self, id: u16, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty()
            || self
                .canvases_of("")
                .iter()
                .any(|c| c.1 == name && c.0 != id)
        {
            return false;
        }
        let saved = self.saved_mut();
        if id == 0 {
            saved.main = name.into();
            return true;
        }
        saved
            .space
            .iter_mut()
            .find(|s| s.id == id)
            .map(|s| s.name = name.into())
            .is_some()
    }

    /// Removes space `id`; its components move to the main canvas where they were.
    pub fn remove_space(&mut self, id: u16) {
        self.spaces_mut().retain(|s| s.id != id);
        for c in self.header.iter_mut().flat_map(|h| &mut h.component) {
            if c.space == id {
                c.space = 0;
            }
        }
        self.store_layout();
    }

    /// The spaces of the layout in use that run an effect of their own, by id.
    pub fn space_effects(&self) -> Vec<(u16, shimmer_effects::Effect)> {
        self.spaces()
            .iter()
            .filter_map(|s| Some((s.id, s.effect?)))
            .collect()
    }

    /// Puts every component where `name` has it (unplaced when it was not there); false when no
    /// layout has that name.
    pub fn switch_layout(&mut self, name: &str) -> bool {
        self.store_layout();
        self.load_layout(name)
    }

    fn load_layout(&mut self, name: &str) -> bool {
        let Some(saved) = self.layouts.iter().find(|l| l.name == name).cloned() else {
            return false;
        };
        self.apply_layout(&saved);
        self.layout = saved.name;
        true
    }

    /// Puts every component where `saved` has it (unplaced when it is not there).
    fn apply_layout(&mut self, saved: &SavedLayout) {
        for h in &mut self.header {
            for i in 0..h.component.len() {
                let name = &h.component[i].name;
                let nth = h.component[..i].iter().filter(|c| &c.name == name).count();
                let p = saved
                    .item
                    .iter()
                    .filter(|p| p.header == h.number && &p.name == name)
                    .nth(nth)
                    .cloned()
                    .unwrap_or_default();
                let c = &mut h.component[i];
                (c.place, c.spots, c.extra, c.space) = (p.place, p.spots, p.extra, p.space);
            }
        }
    }

    /// Keeps the layout in use as the newest backup, named `label`; the oldest past `BACKUPS`
    /// goes.
    pub fn back_up_layout(&mut self, label: String) {
        self.store_layout();
        let mut saved = self
            .layouts
            .iter()
            .find(|l| l.name == self.layout_name())
            .cloned()
            .unwrap_or_default();
        saved.name = label;
        self.backup.insert(0, saved);
        self.backup.truncate(BACKUPS);
    }

    /// Puts the layout in use back as backup `i` has it, first keeping it as a backup named
    /// `label`; false when there is no such backup.
    pub fn restore_backup(&mut self, i: usize, label: String) -> bool {
        let Some(saved) = self.backup.get(i).cloned() else {
            return false;
        };
        self.back_up_layout(label);
        self.apply_layout(&saved);
        self.store_layout();
        true
    }

    /// Arranges the components of each lit output on each canvas: one output a row from top to
    /// bottom, its components left to right, each centred in an equal share of the canvas; their
    /// turn, size and LEDs stay. Returns whether there was one.
    pub fn auto_arrange(&mut self) -> bool {
        let canvases = self.canvas_rects("");
        let mut any = false;
        for (id, [_, _, cw, ch]) in canvases {
            let rows: Vec<Vec<&mut Place>> = self
                .header
                .iter_mut()
                .filter(|h| h.number >= FIRST_NETWORK && h.lit())
                .map(|h| {
                    h.component
                        .iter_mut()
                        // a backlight covers the canvas wherever it is
                        .filter(|c| !c.off_canvas && c.space == id && c.kind != backlight::KIND)
                        .filter_map(|c| c.place.as_mut())
                        .collect::<Vec<_>>()
                })
                .filter(|r| !r.is_empty())
                .collect();
            let n = rows.len() as f32;
            for (r, row) in rows.into_iter().enumerate() {
                let m = row.len() as f32;
                for (i, p) in row.into_iter().enumerate() {
                    p.x = cw * (i as f32 + 0.5) / m;
                    p.y = ch * (r as f32 + 0.5) / n;
                }
            }
            any |= n > 0.0;
        }
        any
    }

    /// A new layout, a copy of the one in use, named "Layout 2" (or the next free number); it is
    /// then the one in use. Returns its name.
    pub fn new_layout(&mut self) -> String {
        self.store_layout();
        let names = self.layout_names();
        let name = (2..)
            .map(|n| format!("Layout {n}"))
            .find(|n| !names.contains(n))
            .unwrap();
        let old = self.saved("").cloned().unwrap_or_default();
        self.layout = name.clone();
        let saved = self.saved_mut();
        (saved.space, saved.main, saved.main_rect) = (old.space, old.main, old.main_rect);
        name
    }

    /// Renames the layout in use; false for an empty or taken name.
    pub fn rename_layout(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name == self.layout_name() {
            return true;
        }
        if name.is_empty() || self.layout_names().iter().any(|n| n == name) {
            return false;
        }
        self.store_layout();
        let i = self
            .layouts
            .iter()
            .position(|l| l.name == self.layout_name())
            .unwrap();
        self.layouts[i].name = name.into();
        self.layout = name.into();
        true
    }

    /// Deletes the layout in use and switches to the first one left; false when it is the last.
    pub fn delete_layout(&mut self) -> bool {
        self.store_layout();
        if self.layouts.len() < 2 {
            return false;
        }
        let current = self.layout_name().to_string();
        self.layouts.retain(|l| l.name != current);
        let next = self.layouts[0].name.clone();
        self.load_layout(&next)
    }

    /// Puts every component of a lit output that has no place on the canvas (and was not taken
    /// off it), each new one a
    /// step down and right of the last from the main canvas's centre so none hides another; returns whether
    /// one was placed.
    pub fn place_lit(&mut self) -> bool {
        // each at the first height where it, its frame and its name below are clear of every other
        // lit component, so devices that come one by one do not land on each other: across the
        // middle first, then ever further to either side; none clear: rows 40 mm apart below the
        // canvas name, in turn
        const ROW: f32 = 40.0;
        const NAME: f32 = 32.0;
        // half the width of a name below a component
        const TAG: f32 = 50.0;
        let mut step = 0;
        let [w, h] = self.canvas_size(0);
        let rows = ((h / ROW) as usize).saturating_sub(1).max(1);
        let lit = |h: &&mut HeaderSetup| h.number >= FIRST_NETWORK && h.lit();
        // left, right, top and bottom of a component at `p`, with its frame and name
        let area = |c: &Component, p: &Place| {
            let mm = (c.points(p))
                .map(|(x, y)| (x * shimmer_canvas::MM_PER_PX, y * shimmer_canvas::MM_PER_PX));
            let [x0, x1, y0, y1] = mm.fold([p.x, p.x, p.y, p.y], |[x0, x1, y0, y1], (x, y)| {
                [x0.min(x), x1.max(x), y0.min(y), y1.max(y)]
            });
            [
                (x0 - 12.0).min(p.x - TAG),
                (x1 + 12.0).max(p.x + TAG),
                y0 - 12.0,
                y1 + NAME,
            ]
        };
        let mut taken: Vec<[f32; 4]> = (self.header.iter_mut().filter(lit))
            .flat_map(|h| &h.component)
            .filter(|c| c.kind != backlight::KIND)
            .filter_map(|c| c.place.as_ref().map(|p| area(c, p)))
            .collect();
        for c in (self.header.iter_mut().filter(lit))
            .flat_map(|h| &mut h.component)
            .filter(|c| c.place.is_none() && !c.off_canvas)
        {
            step += 1;
            let at = |(x, y): (f32, f32)| Place {
                x,
                y,
                ..Place::CENTRE
            };
            if c.kind == backlight::KIND {
                c.place = Some(at((w / 2.0, h / 2.0))); // it covers the canvas and hides nothing
                continue;
            }
            let clear = |xy: &(f32, f32)| {
                let [x0, x1, y0, y1] = area(c, &at(*xy));
                let inside = x0 >= 0.0 && x1 <= w && y0 >= ROW && y1 <= h;
                inside
                    && taken
                        .iter()
                        .all(|t| x1 <= t[0] || x0 >= t[1] || y1 <= t[2] || y0 >= t[3])
            };
            // the middle, then 10 mm to the left, to the right, 20 mm to the left and so on
            let xs = (0..(w / 10.0) as usize).map(|i| {
                let d = i.div_ceil(2) as f32 * 10.0;
                w / 2.0 + if i % 2 == 1 { -d } else { d }
            });
            let ys = || (0..(h / 5.0) as usize).map(|i| ROW * 1.5 + i as f32 * 5.0);
            let xy = xs
                .flat_map(|x| ys().map(move |y| (x, y)))
                .find(clear)
                .unwrap_or((w / 2.0, ((step - 1) % rows) as f32 * ROW + ROW * 1.5));
            taken.push(area(c, &at(xy)));
            c.place = Some(at(xy));
        }
        step > 0
    }

    /// The outputs in the order the Devices page lists them: network devices, OpenRGB zones,
    /// Dynamic Lighting arrays, then USB devices.
    pub fn numbers(&self) -> Vec<u8> {
        self.header
            .iter()
            .map(|h| h.number)
            .filter(|&n| n >= FIRST_NETWORK)
            .collect()
    }

    /// Each network device's number and address, those turned off left out.
    pub fn network(&self) -> Vec<(u8, String)> {
        self.header
            .iter()
            .filter(|h| h.number >= FIRST_NETWORK && h.lit())
            .map(|h| (h.number, h.address.clone()))
            .collect()
    }

    /// Adds a network device named "New light" and returns its number; none when all
    /// `MAX_NETWORK` are in use.
    pub fn add_network(&mut self) -> Option<u8> {
        let n = (FIRST_NETWORK..FIRST_NETWORK + MAX_NETWORK)
            .find(|&n| self.header.iter().all(|h| h.number != n))?;
        let h = self.header_mut(n);
        h.name = "New light".into();
        h.component = vec![Component {
            name: "Strip".into(),
            kind: "Strip".into(),
            leds: 30,
            copies: 1,
            ..Default::default()
        }];
        Some(n)
    }

    /// Adds an output for each OpenRGB zone, Dynamic Lighting array or USB device (key, name, LEDs,
    /// spots), by its address `prefix` (`OPENRGB`, `LAMPS` or `USB`), not in the setup yet, holding
    /// one component of its LEDs: a strip, or laid out on its spots when their places are known
    /// (a grid in OpenRGB or on a USB device, the lamp positions an array reports); one already
    /// there takes its new name. Returns whether any was added or renamed. A USB device starts
    /// turned off. Outputs past each range's maximum
    /// are left out. A zone that is gone keeps its output, so its place returns with it. A
    /// Gigabyte board's ARGB header n (key "048D:PPPP:n") takes over output n below
    /// `FIRST_NETWORK` with what is plugged into it and its places in every layout.
    pub fn add_zones(
        &mut self,
        prefix: &str,
        zones: &[(String, String, u16, Vec<[f32; 2]>)],
    ) -> bool {
        let mut added = false;
        for (key, name, leds, spots) in zones {
            let address = format!("{prefix}{key}");
            // names come from the daemon: a known device takes its new one
            if let Some(h) = self.header.iter_mut().find(|h| h.address == address) {
                if h.name != *name {
                    h.name.clone_from(name);
                    added = true;
                }
                continue;
            }
            let mut numbers = if prefix == LAMPS {
                FIRST_LAMPS..FIRST_LAMPS + MAX_LAMPS
            } else if prefix == USB {
                FIRST_USB..FIRST_USB + MAX_USB
            } else {
                FIRST_OPENRGB..FIRST_OPENRGB + MAX_OPENRGB
            };
            let Some(n) = numbers.find(|&n| self.header.iter().all(|h| h.number != n)) else {
                break;
            };
            let old = (prefix == USB && key.starts_with("048D:"))
                .then(|| key.rsplit(':').next()?.parse::<u8>().ok())
                .flatten()
                .filter(|o| (1..FIRST_NETWORK).contains(o))
                .and_then(|o| self.header.iter().position(|h| h.number == o));
            if let Some(i) = old {
                let o = std::mem::replace(&mut self.header[i].number, n);
                (self.header[i].name, self.header[i].address) = (name.clone(), address);
                for p in self.layouts.iter_mut().flat_map(|l| &mut l.item) {
                    if p.header == o {
                        p.header = n;
                    }
                }
                self.header.sort_by_key(|h| h.number);
                added = true;
                continue;
            }
            let h = self.header_mut(n);
            (h.name, h.address) = (name.clone(), address);
            // a USB device is lit only once it is turned on
            h.off = prefix == USB;
            let kind = if spots.is_empty() { "Strip" } else { "Other" };
            // an ARGB header (no LEDs given) starts empty: the user adds what is plugged in
            h.component = (*leds > 0)
                .then(|| Component {
                    name: "Zone".into(),
                    kind: kind.into(),
                    leds: (*leds).min(MAX_NETWORK_LEDS),
                    copies: 1,
                    spots: spots.clone(),
                    ..Default::default()
                })
                .into_iter()
                .collect();
            added = true;
        }
        added
    }

    /// Marks the USB devices at `addresses` as untested and every other USB device as tested;
    /// returns whether a mark changed.
    pub fn set_untested(&mut self, addresses: &[String]) -> bool {
        let mut changed = false;
        for h in self
            .header
            .iter_mut()
            .filter(|h| h.address.starts_with(USB))
        {
            let u = addresses.contains(&h.address);
            changed |= h.untested != u;
            h.untested = u;
        }
        changed
    }

    /// Gives each USB output in `sources` its source rank (`HeaderSetup::source`); returns
    /// whether one changed. An output that becomes experimental must be accepted again.
    pub fn set_sources(&mut self, sources: &[(String, u8)]) -> bool {
        let mut changed = false;
        for h in self.header.iter_mut() {
            let Some(&(_, s)) = sources.iter().find(|s| s.0 == h.address) else {
                continue;
            };
            if h.source != s {
                (h.source, changed) = (s, true);
                if h.experimental() {
                    (h.accepted, h.off) = (false, true);
                }
            }
        }
        changed
    }

    /// Tells each output in `saves` (address, whether an established lighting app sends the
    /// write) whether it can write its memory; one that no longer can stops writing. Returns
    /// whether one changed.
    pub fn set_saves(&mut self, saves: &[(String, bool)]) -> bool {
        let mut changed = false;
        for h in self
            .header
            .iter_mut()
            .filter(|h| h.address.starts_with(USB))
        {
            let save = match saves.iter().find(|s| s.0 == h.address) {
                Some((_, true)) => 1,
                Some((_, false)) => 2,
                None => 0,
            };
            if h.save != save {
                (h.save, changed) = (save, true);
                h.write &= save != 0;
            }
        }
        changed
    }

    /// Marks each USB output with no colour from `(address, Slash bar)`. Whether anything changed.
    pub fn set_mono(&mut self, mono: &[(String, bool)]) -> bool {
        let mut changed = false;
        for h in self
            .header
            .iter_mut()
            .filter(|h| h.address.starts_with(USB))
        {
            let m = mono
                .iter()
                .find(|m| m.0 == h.address)
                .map_or(0, |m| 1 + u8::from(m.1));
            changed |= h.mono != m;
            h.mono = m;
        }
        changed
    }

    /// Sets each USB device's models from `(address, names)`; a pick no longer among them is
    /// dropped. Whether anything changed.
    pub fn set_models(&mut self, models: &[(String, Vec<String>)]) -> bool {
        let mut changed = false;
        for h in self
            .header
            .iter_mut()
            .filter(|h| h.address.starts_with(USB))
        {
            let names = models
                .iter()
                .find(|m| m.0 == h.address)
                .map_or(&[][..], |m| &m.1[..]);
            if h.models != names {
                (h.models, changed) = (names.to_vec(), true);
            }
            if !h.model.is_empty() && !h.models.contains(&h.model) {
                (h.model, changed) = (String::new(), true);
            }
        }
        changed
    }

    /// The model each USB device was picked as (`Command::Models`): its key and the name.
    pub fn models(&self) -> Vec<(String, String)> {
        self.header
            .iter()
            .filter(|h| !h.model.is_empty())
            .filter_map(|h| Some((h.address.strip_prefix(USB)?.to_string(), h.model.clone())))
            .collect()
    }

    /// The keys of the USB devices that write their memory (`Command::Writes`).
    pub fn writes(&self) -> Vec<String> {
        self.header
            .iter()
            .filter(|h| h.write && h.save != 0)
            .filter_map(|h| h.address.strip_prefix(USB).map(String::from))
            .collect()
    }

    /// Gives the USB outputs at the addresses of `risks` their warning and clears it on every
    /// other USB output; returns whether one changed. A new or changed warning must be accepted
    /// again.
    pub fn set_risks(&mut self, risks: &[(String, String)]) -> bool {
        let mut changed = false;
        for h in self
            .header
            .iter_mut()
            .filter(|h| h.address.starts_with(USB))
        {
            let risk = risks.iter().find(|r| r.0 == h.address).map_or("", |r| &r.1);
            if h.risk != risk {
                h.risk = risk.to_string();
                h.accepted = false;
                changed = true;
            }
        }
        changed
    }

    /// The header with this number, created empty when missing.
    pub fn header_mut(&mut self, number: u8) -> &mut HeaderSetup {
        if let Some(i) = self.header.iter().position(|h| h.number == number) {
            return &mut self.header[i];
        }
        self.header.push(HeaderSetup {
            number,
            ..Default::default()
        });
        self.header.sort_by_key(|h| h.number);
        self.header_mut(number)
    }
}

/// The colours set by hand on the network devices, OpenRGB zones or Dynamic Lighting arrays, one
/// file for each (`network-lighting.toml`, `openrgb-lighting.toml`, `lamps-lighting.toml`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NetworkLighting {
    #[serde(default)]
    pub device: Vec<NetworkColours>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NetworkColours {
    /// The device's address, as in its `HeaderSetup`.
    pub address: String,
    /// One colour per LED.
    #[serde(default)]
    pub colours: Vec<[u8; 3]>,
    /// Shown over the running effect or scene until the next one is chosen.
    #[serde(default)]
    pub fixed: bool,
}

/// The effect or scene set by hand, which every device follows (`lighting.toml`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Running {
    #[serde(default)]
    pub effect: Option<shimmer_effects::Effect>,
    /// The scene running in place of the effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<shimmer_scenes::Scene>,
}

/// The settings each effect last ran with by hand, one per kind (`effect-settings.toml`, kept
/// by the daemon), so picking an effect again brings them back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EffectSettings {
    #[serde(default)]
    pub effect: Vec<shimmer_effects::Effect>,
}

/// The user's scenes (`scenes.toml`, kept by the daemon, which runs them for the schedule).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Scenes {
    #[serde(default)]
    pub scene: Vec<shimmer_scenes::Scene>,
}

/// Settings kept by the daemon for every device (`preferences.toml`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preferences {
    /// 0 to 100, over everything shown on every device.
    #[serde(default = "full")]
    pub brightness: u8,
    /// Every device dark while the display is off.
    #[serde(default)]
    pub off_with_display: bool,
    /// At most one flash a second instead of three.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reduce_flashing: bool,
    /// The newest version a notification told of, so each is told once.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub update_told: String,
    /// No Windows notifications while the window is closed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
    /// RAM lighting over the SMBus (needs the daemon started with administrator rights).
    #[serde(default)]
    pub ram_lighting: bool,
    /// Also look for memory with ENE controllers (Risky: detection moves the modules).
    #[serde(default)]
    pub ene_memory: bool,
    /// Effect frames a second on the motherboard headers (10 to 60).
    #[serde(default = "thirty")]
    pub frame_rate: u8,
    /// Global hotkeys by action (`shimmer_api::HOTKEY_ACTIONS`), as "Ctrl+Alt+L"; empty is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hotkeys: Vec<String>,
    /// The token Counter-Strike 2's posts carry (in the config file Set up wrote); empty until then.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub game_token: String,
    /// Rocket League was set up: its Stats API is turned on again when a game update turns it off.
    #[serde(default)]
    pub rocket_league: bool,
    /// The output the audio effects listen to, by its Windows endpoint id; empty: the default output.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub audio_output: String,
    /// How strongly the audio effects react, in percent (50 to 200).
    #[serde(default = "full")]
    pub sensitivity: u8,
    /// The display the Screen effect follows, by its device name (`\\.\DISPLAY2`); empty: the main one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub display: String,
    /// Whether a picture sent to this PC is read as HDR: 0 as its sender says, 1 always, 2 never.
    #[serde(default)]
    pub remote_hdr: u8,
    #[serde(default)]
    pub shuffle: Shuffle,
}

/// Effects and scenes shown in turn (the Home page's Shuffle).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shuffle {
    pub on: bool,
    /// Minutes each one shows.
    pub every: u16,
    /// Mixed, each once before any comes again; else in the list's order.
    pub random: bool,
    pub effects: Vec<shimmer_effects::Kind>,
    /// By name.
    pub scenes: Vec<String>,
    /// When the last turn came, in seconds since 1970, so the wait goes on over a restart.
    pub turned: u64,
}

impl Default for Shuffle {
    fn default() -> Self {
        Self {
            on: false,
            every: 30,
            random: true,
            effects: Vec::new(),
            scenes: Vec::new(),
            turned: 0,
        }
    }
}

/// Everything the user made, in one file (Settings, Backup): the components on each header with
/// their places, the saved layouts, the scenes, the schedule and the brightness over every device.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Backup {
    #[serde(default = "full")]
    pub brightness: u8,
    #[serde(default)]
    pub setup: Setup,
    #[serde(default)]
    pub scenes: Scenes,
    #[serde(default)]
    pub schedule: Schedule,
}

/// What the window remembers between runs (`window.toml`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    /// The first-run steps are done; until then nothing touches a device.
    #[serde(default)]
    pub welcomed: bool,
    /// The note that closing the window keeps the lights running was shown.
    #[serde(default)]
    pub close_note_shown: bool,
    /// Closing the window quits Shimmer RGB (lights off, mouse restored) instead of leaving it running.
    #[serde(default)]
    pub quit_on_close: bool,
    /// The window's colour by name (Settings, General); empty for the default.
    #[serde(default)]
    pub theme: String,
    /// The window's theme by name: the look of its surfaces; empty for the default.
    #[serde(default)]
    pub look: String,
    /// The light variant of that colour.
    #[serde(default)]
    pub light: bool,
    /// Lengths shown in inches instead of millimetres (Settings, General).
    #[serde(default)]
    pub inches: bool,
    /// The window draws with the graphics card instead of the processor (Settings, Performance).
    #[serde(default)]
    pub gpu: bool,
    /// The navigation leaves out the background program's memory (Settings, Performance).
    #[serde(default)]
    pub hide_resources: bool,
    /// Growing memory is not shown in orange (Settings, Performance).
    #[serde(default)]
    pub quiet_growth: bool,
    /// No daily look for a new version (Settings, Updates).
    #[serde(default)]
    pub no_update_check: bool,
    /// Beta versions count as updates (Settings, Updates).
    #[serde(default)]
    pub betas: bool,
    /// When a new version was last looked for, in seconds since 1970.
    #[serde(default)]
    pub update_checked: u64,
    /// Effects marked as favourites (Effects page star).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub favourites: Vec<shimmer_effects::Kind>,
}

fn full() -> u8 {
    100
}

fn thirty() -> u8 {
    30
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            brightness: full(),
            off_with_display: false,
            reduce_flashing: false,
            update_told: String::new(),
            quiet: false,
            ram_lighting: false,
            ene_memory: false,
            frame_rate: thirty(),
            hotkeys: Vec::new(),
            game_token: String::new(),
            rocket_league: false,
            audio_output: String::new(),
            sensitivity: full(),
            display: String::new(),
            remote_hdr: 0,
            shuffle: Shuffle::default(),
        }
    }
}

/// The week schedule (`schedule.toml`, kept by the daemon): which lighting runs when.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    pub on: bool,
    /// A change by hand holds the period until the user goes back to the schedule (otherwise
    /// only until the period ends).
    #[serde(default)]
    pub hold_until_back: bool,
    #[serde(default)]
    pub period: Vec<Period>,
    /// Rules that switch the lighting by themselves (the Automatic page); the first one whose
    /// condition holds wins over the periods. They apply whether the periods are on or not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rule: Vec<Rule>,
    /// The Automatic page's switch: while set no rule holds, and each keeps its own switch.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rules_paused: bool,
}

/// A time that follows the sun.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sun {
    /// Sunset; else sunrise.
    pub set: bool,
    /// Minutes after it (before, when negative).
    pub minutes: i16,
}

/// Sunrise and sunset on `day` of the year (1 on) at `place` (latitude, longitude in degrees), in
/// minutes after local midnight with local time `ahead` minutes of UTC; none where the sun stays up
/// or down all day. Within a few minutes, by the usual approximation of the sun's path.
pub fn sun_times(day: u16, ahead: i16, place: [f32; 2]) -> Option<[f64; 2]> {
    let year = std::f64::consts::TAU / 365.0 * (f64::from(day) - 0.5);
    let (s, c) = (|n: f64| (n * year).sin(), |n: f64| (n * year).cos());
    // minutes the sun runs ahead of the clock, and its height over the equator
    let ahead_of_clock = 229.18
        * (0.000075 + 0.001868 * c(1.0)
            - 0.032077 * s(1.0)
            - 0.014615 * c(2.0)
            - 0.040849 * s(2.0));
    let tilt = 0.006918 - 0.399912 * c(1.0) + 0.070257 * s(1.0) - 0.006758 * c(2.0)
        + 0.000907 * s(2.0)
        - 0.002697 * c(3.0)
        + 0.00148 * s(3.0);
    let [lat, lon] = place.map(f64::from);
    let lat = lat.to_radians();
    // the edge of the sun on the horizon, bent by the air
    let half = (90.833f64.to_radians().cos() / (lat.cos() * tilt.cos()) - lat.tan() * tilt.tan())
        .acos()
        .to_degrees();
    let noon = 720.0 - 4.0 * lon - ahead_of_clock + f64::from(ahead);
    half.is_finite()
        .then(|| [noon - 4.0 * half, noon + 4.0 * half])
}

impl Schedule {
    /// Whether any rule can hold: the rules are not paused and one is on.
    pub fn rules_on(&self) -> bool {
        !self.rules_paused && self.rule.iter().any(|r| r.on)
    }

    /// Moves every time that follows the sun to where the sun is today; whether one moved.
    pub fn follow_sun(&mut self) -> bool {
        if (self.period.iter()).all(|p| p.start_sun.is_none() && p.end_sun.is_none()) {
            return false;
        }
        let (day, ahead) = shimmer_platform::local_date();
        sun_times(day, ahead, shimmer_platform::rough_place()).is_some_and(|sun| self.to_sun(sun))
    }

    fn to_sun(&mut self, sun: [f64; 2]) -> bool {
        let at = |s: Sun| {
            let m = sun[usize::from(s.set)].round() as i32 + i32::from(s.minutes);
            m.rem_euclid(1440) as u16
        };
        let mut moved = false;
        for p in &mut self.period {
            let start = p.start_sun.map_or(p.start, at);
            let mut end = p.end_sun.map_or(p.end, |s| at(s).max(1));
            if start == end {
                end = start % 1440 + 1; // never the whole day
            }
            moved |= (start, end) != (p.start, p.end);
            (p.start, p.end) = (start, end);
        }
        moved
    }
}

/// Lighting shown while a condition holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub on: bool,
    pub when: When,
    pub lighting: Lighting,
    /// 0 to 100, applied to every LED.
    pub brightness: u8,
    /// Seconds over which the brightness rises from dark after the rule begins to hold.
    #[serde(default)]
    pub fade: u32,
}

/// What a rule waits for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum When {
    /// The window in front belongs to this program file ("RocketLeague.exe", any case).
    App(String),
    /// No mouse or keyboard input for this many minutes.
    Idle(u16),
    /// The session is locked.
    Locked,
    /// This program file runs, in front or not.
    Running(String),
    /// A game or another program fills the screen.
    FullScreen,
    /// The PC runs on its battery.
    Battery,
    /// The microphone or the camera is in use.
    Call,
    /// Windows shows a picture on the display of this name ("LG TV"), as while a TV is connected.
    Display(String),
}

impl When {
    /// Whether it holds while the user does `a`. No app is in front while the PC is locked.
    pub fn holds(&self, a: &shimmer_platform::Activity) -> bool {
        match self {
            When::App(app) => !a.locked && !app.is_empty() && app.eq_ignore_ascii_case(&a.app),
            When::Idle(minutes) => a.idle >= u64::from(*minutes) * 60,
            When::Locked => a.locked,
            When::Running(app) => a.running.iter().any(|r| r.eq_ignore_ascii_case(app)),
            When::FullScreen => !a.locked && a.full_screen,
            When::Battery => a.battery,
            When::Call => a.call,
            When::Display(name) => !name.is_empty() && a.displays.contains(name),
        }
    }
}

impl Rule {
    /// The brightness `seconds` after the rule began to hold, rising evenly from dark during
    /// the fade; lights off has no fade.
    pub fn brightness_after(&self, seconds: u32) -> u8 {
        if self.lighting == Lighting::Off {
            self.brightness
        } else {
            faded(self.brightness, self.fade, seconds)
        }
    }
}

fn faded(brightness: u8, fade: u32, seconds: u32) -> u8 {
    if seconds >= fade {
        brightness
    } else {
        (u32::from(brightness) * seconds / fade) as u8
    }
}

/// From `start` to `end` (minutes since midnight, end up to 1440) on each day in `days` (Monday
/// first). An `end` before `start` runs past midnight into the next day.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Period {
    pub name: String,
    pub days: [bool; 7],
    pub start: u16,
    pub end: u16,
    /// 0 to 100, applied to every LED.
    pub brightness: u8,
    /// Seconds over which the brightness rises from dark after `start`; 0 is at once.
    #[serde(default, rename = "fade_seconds")]
    pub fade: u32,
    /// A fade in minutes, as older files give it; read only, added to `fade`.
    #[serde(default, rename = "fade", skip_serializing)]
    pub fade_minutes: u16,
    pub lighting: Lighting,
    /// The start or the end follows the sun: `start` and `end` hold today's times
    /// (`Schedule::follow_sun`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_sun: Option<Sun>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_sun: Option<Sun>,
}

impl Period {
    /// Minutes since the period began on `day` or the day before, if it covers `minute` of `day`.
    pub fn since(&self, day: u8, minute: u16) -> Option<u16> {
        let (today, yesterday) = (usize::from(day) % 7, (usize::from(day) + 6) % 7);
        let past_midnight = self.end < self.start;
        if self.days[today] && self.start <= minute && (minute < self.end || past_midnight) {
            Some(minute - self.start)
        } else if past_midnight && self.days[yesterday] && minute < self.end {
            Some(minute + 1440 - self.start)
        } else {
            None
        }
    }

    /// The whole fade in seconds.
    pub fn fade_seconds(&self) -> u32 {
        self.fade + u32::from(self.fade_minutes) * 60
    }

    /// The brightness `seconds` after the period began: rising evenly from dark during the fade.
    pub fn brightness_after(&self, seconds: u32) -> u8 {
        faded(self.brightness, self.fade_seconds(), seconds)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Lighting {
    Off,
    /// The colours and effect the user set by hand.
    Own,
    Effect(shimmer_effects::Effect),
    /// One of the user's scenes, by name; a scene that no longer exists shows the own lighting.
    Scene(String),
}

impl Schedule {
    /// The period on at `minute` of `day`: of those covering it, the one that started last.
    pub fn active(&self, day: u8, minute: u16) -> Option<usize> {
        let on = self
            .period
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.since(day, minute).map(|s| (i, s)));
        on.max_by_key(|&(_, s)| std::cmp::Reverse(s))
            .map(|(i, _)| i)
    }

    /// The next period to start after `minute` of `day`, within a week: its index and the days
    /// from `day` (0 today) on which it starts.
    pub fn next(&self, day: u8, minute: u16) -> Option<(usize, u8)> {
        let starts = self.period.iter().enumerate().flat_map(|(i, p)| {
            (0..8u8)
                .filter(move |&d| p.days[usize::from(day + d) % 7])
                .map(move |d| (u32::from(d) * 1440 + u32::from(p.start), i, d))
                .filter(|&(at, _, _)| at > u32::from(minute))
        });
        starts.min().map(|(_, i, d)| (i, d))
    }
}

/// Reads a settings file, with the user's own file access; a missing file gives the defaults.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> io::Result<T> {
    match shimmer_platform::as_user(|| fs::read_to_string(path)) {
        Ok(text) => toml::from_str(&text).map_err(io::Error::other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e),
    }
}

/// Reads one of the app's own settings files (`what`, as "the scenes"). One that cannot be read gives
/// the defaults and a problem to show, and is copied to `<file>.damaged` first, since the next
/// `save` writes over it.
pub fn load_or_default<T: DeserializeOwned + Default>(
    path: &Path,
    what: &str,
    problem: impl FnOnce(String),
) -> T {
    load(path).unwrap_or_else(|e| {
        let mut copy = path.as_os_str().to_owned();
        copy.push(".damaged");
        let copy = Path::new(&copy);
        let kept = match shimmer_platform::as_user(|| fs::copy(path, copy)) {
            Ok(_) => format!(
                " Your file is kept as {}.",
                copy.file_name().unwrap_or_default().to_string_lossy()
            ),
            Err(_) => String::new(),
        };
        problem(format!(
            "Could not read {what}: starting afresh.{kept}\n{e}"
        ));
        T::default()
    })
}

/// Copies the settings files of `dir` to `backups/<version>` there the first time another version
/// than the one that wrote them runs, before it writes any; the newest `COPIES` stay.
pub fn copy_for_update(dir: &Path, version: &str) -> io::Result<()> {
    const COPIES: usize = 5;
    shimmer_platform::as_user(|| {
        let mark = dir.join("version.txt");
        let was = fs::read_to_string(&mark).unwrap_or_default();
        let was = was.trim();
        if was == version {
            return Ok(());
        }
        // only what a folder name may hold; none before versions were noted
        let name: String = (was.chars())
            .filter(|c| c.is_ascii_alphanumeric() || ".-".contains(*c))
            .collect();
        let name = match name.trim_matches('.') {
            "" => "earlier version",
            n => n,
        };
        let files: Vec<_> = (fs::read_dir(dir)?.flatten())
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "toml"))
            .collect();
        let backups = dir.join("backups");
        if !files.is_empty() {
            let to = backups.join(name);
            fs::create_dir_all(&to)?;
            for f in &files {
                fs::copy(f, to.join(f.file_name().unwrap_or_default()))?;
            }
        }
        fs::write(&mark, version)?;
        let mut kept: Vec<_> = (fs::read_dir(&backups).into_iter().flatten().flatten())
            .filter(|e| e.path().is_dir())
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        kept.sort();
        for (_, old) in kept.iter().rev().skip(COPIES) {
            fs::remove_dir_all(old)?;
        }
        Ok(())
    })
}

/// Writes a settings file through a temporary file, so a crash mid-write never leaves a broken
/// file, with the user's own file access.
pub fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let text = toml::to_string(value).map_err(io::Error::other)?;
    shimmer_platform::as_user(|| {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, &text)?;
        fs::rename(tmp, path)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether `new` holds every value of `old` (a list may have grown); the path of the first
    /// one it lost.
    fn lost(old: &toml::Value, new: &toml::Value, at: String) -> Option<String> {
        match (old, new) {
            (toml::Value::Table(o), toml::Value::Table(n)) => o.iter().find_map(|(k, v)| {
                let at = format!("{at}.{k}");
                match n.get(k) {
                    Some(w) => lost(v, w, at),
                    None => Some(at),
                }
            }),
            (toml::Value::Array(o), toml::Value::Array(n)) if n.len() >= o.len() => o
                .iter()
                .zip(n)
                .enumerate()
                .find_map(|(i, (v, w))| lost(v, w, format!("{at}[{i}]"))),
            // a file has fewer digits than the f32 it is read into
            (toml::Value::Float(o), toml::Value::Float(n)) => ((o - n).abs() > 1e-4).then_some(at),
            _ => (old != new).then_some(at),
        }
    }

    #[test]
    fn files_of_older_versions_are_read_whole() {
        fn whole<T: DeserializeOwned + Serialize>(name: &str, text: &str) {
            let new: T = toml::from_str(text).unwrap_or_else(|e| panic!("{name}: {e}"));
            let (old, new) = (
                toml::from_str(text).unwrap(),
                toml::Value::try_from(&new).unwrap(),
            );
            assert_eq!(lost(&old, &new, name.into()), None);
        }
        macro_rules! version {
            ($v:literal) => {
                whole::<Backup>($v, include_str!(concat!("../tests/", $v, "/backup.toml")));
                whole::<Preferences>(
                    $v,
                    include_str!(concat!("../tests/", $v, "/preferences.toml")),
                );
                whole::<WindowState>($v, include_str!(concat!("../tests/", $v, "/window.toml")));
                whole::<Running>($v, include_str!(concat!("../tests/", $v, "/lighting.toml")));
                whole::<NetworkLighting>(
                    $v,
                    include_str!(concat!("../tests/", $v, "/network-lighting.toml")),
                );
            };
        }
        version!("0.1.0-beta.1");
        version!("0.1.0-beta.6");
    }

    #[test]
    fn a_new_version_first_copies_the_settings_of_the_last() {
        let dir = std::env::temp_dir().join(format!("shimmer-copies-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        copy_for_update(&dir, "1.0.0").unwrap();
        assert!(!dir.join("backups").exists(), "nothing to copy yet");
        fs::write(dir.join("scenes.toml"), "one").unwrap();
        fs::write(dir.join("log.txt"), "not a setting").unwrap();
        copy_for_update(&dir, "1.0.0").unwrap();
        assert!(!dir.join("backups").exists(), "the same version");
        copy_for_update(&dir, "1.1.0-beta.1").unwrap();
        let copy = dir.join("backups").join("1.0.0");
        assert_eq!(fs::read_to_string(copy.join("scenes.toml")).unwrap(), "one");
        assert!(!copy.join("log.txt").exists());
        for v in 2..9 {
            std::thread::sleep(std::time::Duration::from_millis(15));
            copy_for_update(&dir, &format!("1.{v}.0")).unwrap();
        }
        let left = fs::read_dir(dir.join("backups")).unwrap().count();
        assert_eq!((left, copy.exists()), (5, false), "the newest stay");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_file_is_kept_and_told() {
        let dir = std::env::temp_dir().join(format!("shimmer-damaged-{}", std::process::id()));
        let path = dir.join("scenes.toml");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, "scene = [[[").unwrap();
        let mut told = String::new();
        let scenes: Scenes = load_or_default(&path, "the scenes", |p| told = p);
        save(&path, &scenes).unwrap();
        assert!(told.contains("kept as scenes.toml.damaged."), "{told}");
        assert_eq!(
            fs::read_to_string(dir.join("scenes.toml.damaged")).unwrap(),
            "scene = [[["
        );
        let _: Scenes = load_or_default(&path, "the scenes", |p| panic!("{p}"));
        let _: Scenes = load_or_default(&dir.join("none.toml"), "nothing", |p| panic!("{p}"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn known_parts_load_and_a_component_takes_one() {
        let all = models();
        assert!(all.len() > 150, "{}", all.len());
        assert!(
            all.iter()
                .all(|m| ["Fan", "Pump", "Strip", "Other"].contains(&m.kind.as_str()))
        );
        let infinity = all
            .iter()
            .find(|m| m.name == "UNIFan SL120 Infinity" && m.spots.len() == 20)
            .expect("a dual-ring fan");
        let mut c = Component {
            kind: "Strip".into(),
            leds: 3,
            copies: 2,
            led_size: Some(4.0),
            place: Some(Place::CENTRE),
            ..Default::default()
        };
        c.use_model(infinity);
        assert_eq!((c.kind.as_str(), c.leds, c.copies), ("Fan", 20, 2));
        assert!(c.custom() && c.place.is_some() && c.led_size == Some(4.0));
    }

    #[test]
    fn a_fan_sampling_by_slice_maps_the_canvas_back_onto_its_own_frame() {
        let mut fan = Component {
            kind: "Fan".into(),
            leds: 8,
            led_size: Some(4.0),
            slices: true,
            place: Some(Place {
                rotation: 30.0,
                scale_x: 1.2,
                scale_y: -0.8,
                ..Place::CENTRE
            }),
            ..Default::default()
        };
        let mut h = HeaderSetup::default();
        h.component.push(fan.clone());
        let (points, slices) = (h.points(&[]), h.slices(&[]));
        assert_eq!(h.sizes(&[]), [0.0; 8], "no round patch");
        for ((p, s), l) in points.iter().zip(&slices).zip(fan.locals()) {
            let s = s.unwrap();
            let shimmer_canvas::Zone::Slice(s) = s else {
                panic!("no slice");
            };
            let [a, b, c, d] = s.to_local;
            let (dx, dy) = (p[0] - s.centre[0], p[1] - s.centre[1]);
            let back = (a * dx + b * dy, c * dx + d * dy);
            assert!(
                (back.0 - l.0).abs() < 1e-3 && (back.1 - l.1).abs() < 1e-3,
                "{back:?} {l:?}"
            );
            assert_eq!(s.wedge.grow, 4.0);
        }
        // a strip never samples by slice
        fan.kind = "Strip".into();
        h.component[0] = fan;
        assert!(h.slices(&[]).iter().all(Option::is_none));
    }

    #[test]
    fn colour_orders_name_the_channel_each_led_takes() {
        assert_eq!(channels("RGB"), [0, 1, 2]);
        assert_eq!(channels("GRB"), [1, 0, 2]);
        assert_eq!(channels("BRG"), [2, 0, 1]);
        assert_eq!(channels("RRB"), [0, 1, 2], "a letter twice");
        assert_eq!(channels("RG"), [0, 1, 2]);
        assert_eq!(channels("RGBW"), [0, 1, 2]);
        let mut h = HeaderSetup::default();
        h.component = vec![
            Component {
                leds: 1,
                order: Some("GRB".into()),
                ..Default::default()
            },
            Component {
                leds: 1,
                ..Default::default()
            },
        ];
        assert_eq!(h.channels(), vec![[1, 0, 2], [0, 1, 2]]);
        h.component[1].gamma = Some(2.24);
        assert_eq!(h.gamma(), vec![10, 22]);
        h.component[0].kind = backlight::KIND.into();
        h.component[1].kind = backlight::KIND.into();
        h.component[1].gamma = Some(1.0);
        assert_eq!(
            h.gamma(),
            vec![22, 10],
            "a backlight's own, until one is set"
        );
    }

    #[test]
    fn network_devices_reuse_free_numbers() {
        let mut s = Setup::default();
        assert!(s.numbers().is_empty());
        assert_eq!((s.add_network(), s.add_network()), (Some(4), Some(5)));
        s.header.retain(|h| h.number != 4);
        assert_eq!(s.add_network(), Some(4));
        assert_eq!(s.numbers(), vec![4, 5]);
        assert_eq!(s.header_mut(5).name, "New light");
        s.header_mut(5).component[0].leds = 1;
        s.header_mut(5).component[0].balance = Some([100, 50, 0]);
        s.header_mut(5).brightness = Some(50);
        assert_eq!(
            s.header_mut(5).balance(),
            vec![[50, 25, 0]],
            "the output's brightness scales the white balance"
        );
        s.header_mut(5).off = true;
        assert_eq!(s.header_mut(5).balance(), vec![[0; 3]]);
        assert_eq!(
            s.network().iter().map(|n| n.0).collect::<Vec<_>>(),
            vec![4],
            "a device turned off is not streamed to"
        );
        while s.add_network().is_some() {}
        assert_eq!(s.numbers().len(), usize::from(MAX_NETWORK));
    }

    #[test]
    fn openrgb_zones_and_lamp_arrays_get_outputs_once_after_the_network_devices() {
        let mut s = Setup::default();
        s.add_network();
        let zones = [
            (
                "Board/D_LED1".to_string(),
                "D_LED1 (Board)".to_string(),
                2000,
                Vec::new(),
            ),
            ("RAM/Z".into(), "Z (RAM)".into(), 5, Vec::new()),
            (
                "Keys/K".into(),
                "K (Keys)".into(),
                2,
                vec![[0.0, 0.0], [19.0, 0.0]],
            ),
        ];
        assert!(s.add_zones(OPENRGB, &zones));
        assert!(!s.add_zones(OPENRGB, &zones[..1]), "already there");
        let mut renamed = zones[..1].to_vec();
        renamed[0].1 = "Renamed".into();
        assert!(s.add_zones(OPENRGB, &renamed));
        assert_eq!(
            s.header
                .iter()
                .find(|h| h.name == "Renamed")
                .map(|h| h.address.as_str()),
            Some(format!("{OPENRGB}{}", zones[0].0).as_str())
        );
        assert_eq!(
            s.numbers(),
            vec![4, FIRST_OPENRGB, FIRST_OPENRGB + 1, FIRST_OPENRGB + 2]
        );
        assert!(
            s.header_mut(FIRST_OPENRGB + 2).component[0].custom(),
            "a grid zone keeps its spots"
        );
        let h = s.header_mut(FIRST_OPENRGB);
        assert_eq!(
            (h.address.as_str(), h.total()),
            ("openrgb:Board/D_LED1", MAX_NETWORK_LEDS)
        );
        assert_eq!(
            s.network()[1],
            (FIRST_OPENRGB, "openrgb:Board/D_LED1".into())
        );
        assert!(
            s.add_zones(LAMPS, &zones[2..]),
            "the same key through Dynamic Lighting is another output"
        );
        assert_eq!(
            s.network().last(),
            Some(&(FIRST_LAMPS, "lamparray:Keys/K".into()))
        );
        assert!(s.add_zones(USB, &zones[2..]));
        let h = s.header_mut(FIRST_USB);
        assert_eq!(h.address, "usb:Keys/K");
        assert!(h.off, "a USB device starts turned off");
        assert!(
            !s.network().iter().any(|(n, _)| *n == FIRST_USB),
            "so nothing reaches it"
        );
        assert!(s.set_untested(&["usb:Keys/K".into()]));
        assert!(s.header_mut(FIRST_USB).untested && !s.set_untested(&["usb:Keys/K".into()]));
        assert!(s.set_untested(&[]) && !s.header_mut(FIRST_USB).untested);
        let risk = [("usb:Keys/K".to_string(), "Known case".to_string())];
        s.header_mut(FIRST_USB).off = false;
        assert!(s.set_risks(&risk) && !s.set_risks(&risk));
        let lit = |s: &Setup| s.network().iter().any(|(n, _)| *n == FIRST_USB);
        assert!(
            !lit(&s),
            "a Risky output stays dark until its risk is accepted"
        );
        s.header_mut(FIRST_USB).accepted = true;
        assert!(lit(&s));
        assert!(s.set_risks(&[]) && !s.header_mut(FIRST_USB).accepted && lit(&s));
        s.header_mut(FIRST_USB).off = true;
        let header = [("0B05:19AF:1".into(), "Header".into(), 0, Vec::new())];
        assert!(s.add_zones(USB, &header));
        assert!(
            s.header_mut(FIRST_USB + 1).component.is_empty(),
            "an ARGB header starts empty"
        );
    }

    #[test]
    fn round_trip_and_ranges() {
        let mut s = Setup::default();
        let fan = |name: &str| Component {
            name: name.into(),
            kind: "Fan".into(),
            leds: 8,
            copies: 1,
            ..Default::default()
        };
        s.header_mut(1).component = vec![fan("Top fan"), fan("Bottom fan")];
        s.header_mut(3).component = vec![Component {
            copies: 3,
            ..fan("Side fans")
        }];
        assert_eq!(s.header_mut(1).starts(), vec![0, 8]);
        assert_eq!(s.header_mut(1).total(), 16);
        // the second fan placed: its ring replaces its LEDs in the default row; the first keeps it
        s.header_mut(1).component[1].place = Some(Place {
            x: 100.0,
            y: 100.0,
            ..Place::CENTRE
        });
        let old: Place = toml::from_str("x = 1.0\ny = 2.0\nrotation = 0.0\nscale = 1.5").unwrap();
        assert_eq!(
            (old.scale_x, old.scale_y, old.shape),
            (1.5, 1.0, None),
            "files from before the two scales"
        );
        let p = s.header_mut(1).points(&[]);
        assert_eq!(
            (p.len(), p[0], p[7]),
            (16, [5.0, 100.0 / 3.0], [75.0, 100.0 / 3.0])
        );
        assert_eq!(p[8], [50.0, 25.0]);
        let path =
            std::env::temp_dir().join(format!("shimmer-config-test-{}.toml", std::process::id()));
        save(&path, &s).unwrap();
        assert_eq!(load::<Setup>(&path).unwrap(), s);
        fs::remove_file(&path).unwrap();
        assert_eq!(load::<Setup>(&path).unwrap(), Setup::default());
    }

    #[test]
    fn saved_layouts_switch_places_by_header_and_name() {
        let mut s = Setup::default();
        let fan = |name: &str, x| Component {
            name: name.into(),
            kind: "Fan".into(),
            leds: 8,
            copies: 1,
            place: Some(Place { x, ..Place::CENTRE }),
            ..Default::default()
        };
        s.header_mut(1).component = vec![fan("Fan", 10.0), fan("Fan", 20.0)];
        assert_eq!(s.layout_names(), ["Desk"]);
        assert!(!s.delete_layout(), "the last layout stays");
        assert_eq!(s.new_layout(), "Layout 2");
        // move the second fan in the copy, then add a strip that only the copy has
        s.header_mut(1).component[1].place = Some(Place {
            x: 99.0,
            ..Place::CENTRE
        });
        s.header_mut(1).component.insert(
            0,
            Component {
                name: "Strip".into(),
                leds: 10,
                place: Some(Place::CENTRE),
                ..Default::default()
            },
        );
        assert!(s.switch_layout("Desk"));
        let xs = |s: &mut Setup| {
            s.header_mut(1)
                .component
                .iter()
                .map(|c| c.place.map(|p| p.x))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            xs(&mut s),
            [None, Some(10.0), Some(20.0)],
            "the strip is unplaced in Desk; identical names keep their order"
        );
        assert!(!s.switch_layout("Travel"));
        assert!(s.switch_layout("Layout 2"));
        assert_eq!(xs(&mut s), [Some(Place::CENTRE.x), Some(10.0), Some(99.0)]);
        assert!(!s.rename_layout(" Desk "), "taken");
        assert!(s.rename_layout("Layout 2 "), "its own name");
        assert!(s.rename_layout("Travel"));
        assert_eq!(s.layout_names(), ["Desk", "Travel"]);
        let path =
            std::env::temp_dir().join(format!("shimmer-layouts-test-{}.toml", std::process::id()));
        save(&path, &s).unwrap();
        assert_eq!(load::<Setup>(&path).unwrap(), s);
        fs::remove_file(&path).unwrap();
        assert!(s.delete_layout());
        assert_eq!(
            (s.layout_name(), s.layout_names()),
            ("Desk", vec!["Desk".to_string()])
        );
        assert_eq!(xs(&mut s), [None, Some(10.0), Some(20.0)]);
    }

    #[test]
    fn auto_arrange_gives_each_output_a_row_and_backups_put_it_back() {
        let mut s = Setup::default();
        let part = |name: &str| Component {
            name: name.into(),
            leds: 8,
            place: Some(Place::CENTRE),
            ..Default::default()
        };
        let (a, b) = (FIRST_NETWORK, FIRST_NETWORK + 1);
        s.header_mut(a).component = vec![part("Fan"), part("Strip")];
        s.header_mut(b).component = vec![part("Pump")];
        s.back_up_layout("before".into());
        assert!(s.auto_arrange());
        let at =
            |s: &mut Setup, n: u8, i: usize| s.header_mut(n).component[i].place.map(|p| (p.x, p.y));
        assert_eq!(at(&mut s, a, 0), Some((160.0, 100.0)));
        assert_eq!(at(&mut s, a, 1), Some((480.0, 100.0)));
        assert_eq!(at(&mut s, b, 0), Some((320.0, 300.0)));
        assert!(s.restore_backup(0, "arranged".into()));
        assert_eq!(at(&mut s, a, 1), Some((320.0, 200.0)), "back as it was");
        assert_eq!(
            s.backup[0].name, "arranged",
            "the restore kept what it replaced"
        );
        for i in 0..20 {
            s.back_up_layout(format!("{i}"));
        }
        assert_eq!((s.backup.len(), s.backup[0].name.as_str()), (BACKUPS, "19"));
        assert!(!s.restore_backup(BACKUPS, String::new()));
    }

    #[test]
    fn a_backlight_covers_its_canvas_and_only_that_kind_has_zones() {
        use shimmer_canvas::Zone;
        let mut s = Setup::default();
        let n = s.add_network().unwrap();
        let tv = Component {
            name: "TV".into(),
            kind: backlight::KIND.into(),
            leds: 12,
            copies: 1,
            ..Default::default()
        };
        let fan = Component {
            kind: "Fan".into(),
            backlight: tv.zones(),
            ..tv.clone()
        };
        assert!(
            fan.zones().is_none(),
            "another kind keeps its zones for later, unused"
        );
        s.header_mut(n).component = vec![tv, fan];
        (s.header_mut(n).address, s.header_mut(n).off) = ("10.0.0.2".into(), false);
        assert!(s.place_lit());
        let boxes = |s: &mut Setup| {
            let placing = s.placing("");
            let h = s.header_mut(n);
            assert_eq!(h.points(&placing).len(), 24);
            h.slices(&placing)
        };
        let all = boxes(&mut s);
        assert!(all[12..].iter().all(Option::is_none));
        assert!(all[..12].iter().all(Option::is_some));
        // zone 3, the first along the top: a quarter of the canvas wide
        assert_eq!(all[2], Some(Zone::Box([0.0, 0.0, 80.0, 0.17 * 200.0])));
        // moving it changes nothing; on another canvas it covers that one's tile
        s.header_mut(n).component[0].place.as_mut().unwrap().x = 5.0;
        assert_eq!(boxes(&mut s), all);
        let desk = s.add_space();
        s.header_mut(n).component[0].space = desk;
        let Some(Zone::Box([x, _, w, _])) = boxes(&mut s)[2] else {
            panic!("no box");
        };
        let tile = s.placing("").iter().find(|p| p.id == desk).unwrap().tile;
        assert_eq!((x, w), (tile[0], tile[2] / 4.0));
        // kept in the settings file
        let text = toml::to_string(&s).unwrap();
        s.header_mut(n).component[0].backlight = Some(Backlight::new(12, 1.6));
        let text2 = toml::to_string(&s).unwrap();
        let kept = |t: &str| t.matches("depth").count();
        assert_eq!((kept(&text), kept(&text2)), (1, 2));
        assert_eq!(toml::from_str::<Setup>(&text2).unwrap(), s);
        // taken off the canvas, it has no boxes
        s.header_mut(n).component[0].place = None;
        assert!(boxes(&mut s)[..12].iter().all(Option::is_none));
    }

    #[test]
    fn spaces_are_canvases_named_freely_and_kept_with_their_layout() {
        let mut s = Setup::default();
        let n = FIRST_NETWORK;
        s.header_mut(n).component = vec![Component {
            name: "Fan".into(),
            leds: 1,
            place: Some(Place::CENTRE),
            ..Default::default()
        }];
        assert!(s.tiles_of("").is_empty(), "one canvas: no tiles");
        let case = s.add_space();
        let desk = s.add_space();
        assert_eq!(s.canvases_of("")[2].1, "Space 2");
        assert!(s.rename_space(case, " Case "));
        assert!(!s.rename_space(desk, "Case"), "taken");
        assert!(!s.rename_space(desk, " "), "empty");
        assert!(!s.rename_space(desk, "Main"), "the main canvas's name");
        assert!(s.rename_space(0, "Tower"));
        assert!(s.rename_space(desk, "Desk"));
        let names: Vec<String> = s.canvases_of("").into_iter().map(|c| c.1).collect();
        assert_eq!(names, ["Tower", "Case", "Desk"]);
        s.spaces_mut()[0].effect = Some(shimmer_effects::Kind::Fire.defaults());
        assert_eq!(s.space_effects().len(), 1);
        // the fan on the desk lands in the middle of the desk's tile (bottom left quarter)
        s.header_mut(n).component[0].space = desk;
        s.store_layout();
        let placing = s.placing("");
        let p = s.header_mut(n).points(&placing);
        assert_eq!(p, [[80.0, 150.0]]);
        // a desk twice as wide: the fan at its 320 mm is a quarter across the tile
        s.set_canvas_rect(desk, [700.0, 0.0, 1280.0, 400.0], false);
        let placing = s.placing("");
        assert_eq!(s.header_mut(n).points(&placing), [[40.0, 150.0]]);
        // its left side dragged 100 mm right: the fan stays where it is beside the others
        s.set_canvas_rect(desk, [800.0, 0.0, 1180.0, 400.0], true);
        assert_eq!(s.header_mut(n).component[0].place.unwrap().x, 220.0);
        // with the desk under the main canvas, a point below the main canvas is on the desk; one
        // off every canvas stays on its own
        s.set_canvas_rect(desk, [0.0, 500.0, 600.0, 400.0], false);
        assert_eq!(s.canvas_at(0, 20.0, 520.0), (desk, 20.0, 20.0));
        assert_eq!(s.canvas_at(0, -50.0, 450.0), (0, 0.0, 400.0));
        s.set_canvas_rect(desk, [800.0, 0.0, 10.0, 10.0], false);
        assert_eq!(s.canvas_size(desk), [MIN_CANVAS, MIN_CANVAS]);
        s.new_layout();
        assert_eq!(s.canvases_of("Desk")[0].1, "Tower");
        assert_eq!(s.canvases_of("")[1].1, "Case", "a new layout copies them");
        assert_eq!(s.header_mut(n).component[0].space, desk);
        s.remove_space(desk);
        assert_eq!(
            s.header_mut(n).component[0].space,
            0,
            "back on the main canvas"
        );
        assert_eq!(s.canvases_of("Desk").len(), 3, "each layout's own");
    }

    #[test]
    fn the_period_that_started_last_is_on() {
        let p = |name: &str, start, end, days| Period {
            name: name.into(),
            days,
            start,
            end,
            brightness: 80,
            fade: 0,
            fade_minutes: 0,
            start_sun: None,
            end_sun: None,
            lighting: Lighting::Off,
        };
        let weekdays = [true, true, true, true, true, false, false];
        let s = Schedule {
            on: true,
            hold_until_back: false,
            rules_paused: false,
            rule: Vec::new(),
            period: vec![
                p("Focus", 540, 1080, weekdays),
                p("Evening", 1020, 1380, [true; 7]),
            ],
        };
        assert_eq!(s.active(0, 539), None, "gap before the first period");
        assert_eq!(s.active(0, 540), Some(0));
        assert_eq!(s.active(0, 1030), Some(1), "overlap: the later start wins");
        assert_eq!(s.active(5, 600), None, "not on Saturday");
        assert_eq!(s.active(6, 1379), Some(1));
        assert_eq!(s.active(6, 1380), None, "the end minute is outside");
        assert_eq!(s.next(0, 600), Some((1, 0)), "Evening later on Monday");
        assert_eq!(
            s.next(6, 1400),
            Some((0, 1)),
            "late Sunday: Focus on Monday"
        );
        assert_eq!(
            s.next(5, 1100),
            Some((1, 1)),
            "Saturday evening: Evening on Sunday"
        );
        // Friday 22:00 to 02:00: on late Friday and early Saturday, not early Friday
        let mut night = s.clone();
        night.period.push(p(
            "Night",
            1320,
            120,
            [false, false, false, false, true, false, false],
        ));
        assert_eq!(
            (
                night.active(4, 1330),
                night.active(5, 119),
                night.active(5, 120),
                night.active(4, 60)
            ),
            (Some(2), Some(2), None, None)
        );
        assert_eq!(night.active(4, 1370), Some(2), "started after Evening");
        let path =
            std::env::temp_dir().join(format!("shimmer-schedule-test-{}.toml", std::process::id()));
        let mut with_effect = s.clone();
        with_effect.period[1].lighting = Lighting::Effect(shimmer_effects::Kind::Spiral.defaults());
        with_effect.period[0].lighting = Lighting::Scene("Evening".into());
        with_effect.period[0].fade = 900;
        // a 15 minute fade: dark at the start, half way after 7.5 minutes, full from then on
        assert_eq!(
            [0, 450, 900, 5000].map(|s| with_effect.period[0].brightness_after(s)),
            [0, 40, 80, 80]
        );
        assert_eq!(s.period[0].brightness_after(0), 80, "no fade");
        save(&path, &with_effect).unwrap();
        assert_eq!(load::<Schedule>(&path).unwrap(), with_effect);
        fs::write(&path, "on = true\nhold_until_back = false\n[[period]]\nname = \"Old\"\ndays = [true, true, true, true, true, true, true]\nstart = 0\nend = 60\nbrightness = 80\nfade = 2\nlighting = \"Own\"\n").unwrap();
        assert_eq!(
            load::<Schedule>(&path).unwrap().period[0].fade_seconds(),
            120,
            "an older file's fade is in minutes"
        );
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_period_follows_the_sun() {
        let near = |got: Option<[f64; 2]>, rise: f64, set: f64| {
            let [r, s] = got.unwrap();
            assert!((r - rise).abs() < 6.0 && (s - set).abs() < 6.0, "{r} {s}");
        };
        // Greenwich at the June solstice (summer time) and in December; Sydney in December
        near(sun_times(172, 60, [51.48, 0.0]), 283.0, 1282.0);
        near(sun_times(355, 0, [51.48, 0.0]), 484.0, 954.0);
        near(sun_times(355, 660, [-33.87, 151.21]), 341.0, 1205.0);
        assert_eq!(sun_times(172, 120, [78.2, 15.6]), None, "midnight sun");
        assert_eq!(sun_times(355, 60, [78.2, 15.6]), None, "polar night");
        let mut s = Schedule {
            period: vec![Period {
                name: "Evening".into(),
                days: [true; 7],
                start: 1080,
                end: 1380,
                brightness: 80,
                fade: 0,
                fade_minutes: 0,
                start_sun: Some(Sun {
                    set: true,
                    minutes: -30,
                }),
                end_sun: None,
                lighting: Lighting::Own,
            }],
            ..Schedule::default()
        };
        assert!(s.to_sun([420.0, 1260.4]));
        assert_eq!((s.period[0].start, s.period[0].end), (1230, 1380));
        assert!(!s.to_sun([420.0, 1260.4]), "once a day");
        s.period[0].end_sun = Some(Sun {
            set: true,
            minutes: -30,
        });
        s.to_sun([420.0, 1260.4]);
        assert_eq!((s.period[0].start, s.period[0].end), (1230, 1231));
        s.period[0].end_sun = Some(Sun {
            set: false,
            minutes: -430,
        });
        s.to_sun([420.0, 1260.4]);
        assert_eq!(s.period[0].end, 1430, "past the midnight before");
    }

    #[test]
    fn rules_hold_on_their_condition_and_keep_in_the_schedule_file() {
        use shimmer_platform::Activity;
        let doing = |app: &str, idle, locked| Activity {
            app: app.into(),
            idle,
            locked,
            ..Activity::default()
        };
        let app = When::App("RocketLeague.exe".into());
        assert!(app.holds(&doing("rocketleague.exe", 0, false)), "any case");
        assert!(
            !app.holds(&doing("rocketleague.exe", 0, true)),
            "nothing is in front while locked"
        );
        assert!(
            !When::App(String::new()).holds(&doing("", 0, false)),
            "a rule without an app never holds"
        );
        assert_eq!(
            [599, 600].map(|s| When::Idle(10).holds(&doing("", s, false))),
            [false, true]
        );
        assert!(When::Locked.holds(&doing("", 0, true)));
        assert!(!When::Locked.holds(&doing("", 9999, false)));
        let busy = Activity {
            full_screen: true,
            battery: true,
            call: true,
            running: vec!["obs64.exe".into()],
            displays: vec!["DELL U2720Q".into(), "LG TV".into()],
            ..Activity::default()
        };
        for when in [
            When::Running("OBS64.exe".into()),
            When::FullScreen,
            When::Battery,
            When::Call,
            When::Display("LG TV".into()),
        ] {
            assert!(when.holds(&busy), "{when:?}");
            assert!(!when.holds(&Activity::default()), "{when:?}");
        }
        assert!(!When::Running(String::new()).holds(&busy));
        assert!(!When::Display(String::new()).holds(&busy));
        assert!(!When::Running("obs".into()).holds(&busy), "a whole name");
        let rule = |when, lighting| Rule {
            on: true,
            when,
            lighting,
            brightness: 80,
            fade: 10,
        };
        let s = Schedule {
            rule: vec![
                rule(app, Lighting::Scene("Gaming".into())),
                rule(When::Idle(10), Lighting::Off),
                rule(When::Locked, Lighting::Own),
            ],
            ..Schedule::default()
        };
        assert_eq!(
            (
                [0, 5, 10].map(|t| s.rule[0].brightness_after(t)),
                s.rule[1].brightness_after(0)
            ),
            ([0, 40, 80], 80),
            "lights off has no fade"
        );
        let path =
            std::env::temp_dir().join(format!("shimmer-rules-test-{}.toml", std::process::id()));
        save(&path, &s).unwrap();
        assert_eq!(load::<Schedule>(&path).unwrap(), s);
        fs::remove_file(&path).unwrap();
        // a rule typed by hand at the end of the file
        let typed: Schedule = toml::from_str("on = true\nhold_until_back = false\n\n[[rule]]\non = true\nwhen = { App = \"Notepad.exe\" }\nlighting = \"Off\"\nbrightness = 100\n").unwrap();
        assert_eq!(
            typed.rule,
            [Rule {
                on: true,
                when: When::App("Notepad.exe".into()),
                lighting: Lighting::Off,
                brightness: 100,
                fade: 0
            }]
        );
    }

    #[test]
    fn lighting_round_trip() {
        let path =
            std::env::temp_dir().join(format!("shimmer-lighting-test-{}.toml", std::process::id()));
        let fire = shimmer_effects::Kind::Fire.defaults();
        let scene = shimmer_scenes::Scene {
            name: "Evening".into(),
            layer: vec![shimmer_scenes::Layer {
                target: shimmer_scenes::Target::Header(2),
                ..shimmer_scenes::Layer::whole(fire)
            }],
            ..Default::default()
        };
        let running = Running {
            effect: Some(fire),
            scene: Some(scene),
        };
        save(&path, &running).unwrap();
        assert_eq!(load::<Running>(&path).unwrap(), running);
        fs::write(
            &path,
            "headers = [[[1, 2, 3]]]
",
        )
        .unwrap();
        assert_eq!(
            load::<Running>(&path).unwrap(),
            Running::default(),
            "other keys are ignored"
        );
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_gigabyte_boards_header_outputs_take_over_the_old_header_numbers() {
        let mut s = Setup::default();
        s.header_mut(2).component = vec![Component {
            name: "Fans".into(),
            leds: 24,
            ..Default::default()
        }];
        s.store_layout();
        let zone = |key: &str| (key.to_string(), format!("Board {key}"), 0, Vec::new());
        assert!(s.add_zones(USB, &[zone("048D:5711:2"), zone("048D:5711:zone3")]));
        assert_eq!(s.numbers(), [FIRST_USB, FIRST_USB + 1]);
        let h = &s.header[0];
        assert_eq!(
            (h.number, h.address.as_str(), h.component[0].leds, h.off),
            (FIRST_USB, "usb:048D:5711:2", 24, false),
            "the old header keeps what is plugged in and stays lit"
        );
        assert_eq!(s.layouts[0].item[0].header, FIRST_USB);
        assert!(s.header[1].off, "a new output starts off");
        s.header[1].component = vec![Component {
            leds: 1,
            ..Default::default()
        }];
        assert!(s.place_lit() && s.header[0].component[0].place.is_some());
        assert!(
            s.header[1].component[0].place.is_none(),
            "an output that is off is not placed"
        );
        let address = s.header[1].address.clone();
        (s.header[1].off, s.header[1].accepted) = (false, true);
        assert!(s.place_lit() && s.header[1].component[0].place.is_some());
        let y = |s: &Setup, i: usize| s.header[i].component[0].place.as_ref().map(|p| p.y);
        assert_ne!(
            y(&s, 0),
            y(&s, 1),
            "outputs placed one by one get rows of their own"
        );
        assert!(!s.place_lit(), "a placed component keeps its place");
        // a tall one (a keyboard of 6 rows 20 mm apart) lands clear of both
        let rows: Vec<_> = (0..6).map(|i| [0.0, i as f32 * 20.0]).collect();
        s.header[0].component.push(Component {
            leds: 6,
            spots: rows,
            ..Default::default()
        });
        assert!(s.place_lit());
        let band = |s: &Setup, i: usize, k: usize| {
            let c = &s.header[i].component[k];
            let ys: Vec<f32> = (c.points(c.place.as_ref().unwrap()))
                .map(|p| p.1 * shimmer_canvas::MM_PER_PX)
                .collect();
            (
                ys.iter().cloned().fold(f32::MAX, f32::min),
                ys.iter().cloned().fold(f32::MIN, f32::max),
            )
        };
        let tall = band(&s, 0, 1);
        for (i, k) in [(0, 0), (1, 0)] {
            let (lo, hi) = band(&s, i, k);
            assert!(
                hi + 20.0 <= tall.0 || lo >= tall.1 + 20.0,
                "{tall:?} overlaps {lo}..{hi}"
            );
        }
        // with no room left across the middle, another lands to one side, clear of all three
        let tall = s.header[0].component[1].clone();
        s.header[0].component.push(tall);
        s.header[0].component[2].place = None;
        assert!(s.place_lit());
        let side = &s.header[0].component[2];
        let x = side.place.as_ref().unwrap().x;
        assert_ne!(x, s.canvas_size(0)[0] / 2.0, "beside the middle");
        for (i, k) in [(0, 0), (1, 0), (0, 1)] {
            let other = &s.header[i].component[k];
            let ox = other.place.as_ref().unwrap().x;
            let (lo, hi) = band(&s, i, k);
            let (slo, shi) = band(&s, 0, 2);
            assert!(
                (x - ox).abs() >= 100.0 || shi + 20.0 <= lo || slo >= hi + 20.0,
                "({x}, {slo}..{shi}) overlaps ({ox}, {lo}..{hi})"
            );
        }
        let c = &mut s.header[1].component[0];
        (c.place, c.off_canvas) = (None, true);
        assert!(!s.place_lit(), "a component taken off the canvas stays off");
        assert!(s.set_sources(&[(address.clone(), 2)]) && s.header[1].lit());
        assert!(!s.set_sources(&[(address.clone(), 2)]), "unchanged");
        assert!(s.set_sources(&[(address, 4)]));
        assert!(
            !s.header[1].lit() && !s.header[1].accepted,
            "experimental: accepted again"
        );
        let address = s.header[0].address.clone();
        assert!(s.set_saves(&[(address.clone(), true)]) && s.writes().is_empty());
        s.header[0].write = true;
        assert_eq!(s.writes(), ["048D:5711:2"]);
        assert!(s.set_saves(&[]) && !s.header[0].write, "no save: no write");
        let names = vec!["A".to_string(), "B".to_string()];
        assert!(s.set_models(&[(address.clone(), names.clone())]) && s.models().is_empty());
        s.header[0].model = "B".into();
        assert_eq!(s.models(), [("048D:5711:2".to_string(), "B".to_string())]);
        assert!(!s.set_models(&[(address.clone(), names)]), "unchanged");
        assert!(
            s.set_models(&[]) && s.header[0].model.is_empty(),
            "gone: pick dropped"
        );
    }

    #[test]
    fn several_leds_move_and_turn_together_and_the_box_fits_them_in_place() {
        let close =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
        let place = Place {
            x: 100.0,
            y: 80.0,
            rotation: 90.0,
            scale_x: 2.0,
            scale_y: 1.0,
            shape: None,
        };
        let mut c = Component {
            name: "Strip".into(),
            kind: "Strip".into(),
            leds: 3,
            copies: 1,
            place: Some(place),
            spots: vec![[0.0, 0.0], [10.0, 0.0], [50.0, 0.0]],
            ..Default::default()
        };
        c.move_leds(&[0, 1], [0.0, 5.0]);
        assert_eq!(c.spots, [[0.0, 5.0], [10.0, 5.0], [50.0, 0.0]]);
        c.turn_leds(&[0, 1], 90.0);
        assert!(
            close(c.locals()[0], (5.0, 0.0)) && close(c.locals()[1], (5.0, 10.0)),
            "turned around their middle (5, 5)"
        );
        c.extra.push(Extra {
            led: 2,
            at: [60.0, 0.0],
        });
        let before: Vec<_> = c.points(&c.place.unwrap()).collect();
        c.fit_box();
        let after: Vec<_> = c.points(&c.place.unwrap()).collect();
        assert!(
            before.iter().zip(&after).all(|(&a, &b)| close(a, b)),
            "no LED moves on the canvas"
        );
        assert!(
            close(c.locals()[0], (-27.5, -5.0)) && c.extra[0].at == [27.5, -5.0],
            "bounds 5..60 by 0..10 centred"
        );
    }

    #[test]
    fn the_led_editor_places_leds_one_by_one_and_keeps_them_in_the_file() {
        let mut c = Component {
            name: "Pump".into(),
            kind: "Pump".into(),
            leds: 4,
            copies: 1,
            place: Some(Place::CENTRE),
            ..Default::default()
        };
        let ring = c.locals();
        c.move_led(1, [5.0, 6.0]);
        assert!(c.custom());
        assert_eq!(c.locals()[1], (5.0, 6.0));
        assert_eq!(
            c.locals()[2],
            ring[2],
            "the others stay where the ring put them"
        );
        c.add_spot(1);
        c.add_spot(1);
        assert_eq!(
            c.extra,
            [Extra {
                led: 1,
                at: [20.0, 6.0]
            }],
            "one second spot per LED"
        );
        c.reverse_leds();
        assert_eq!(c.locals()[2], (5.0, 6.0));
        assert_eq!(c.extra[0].led, 2, "the second spot follows its LED");
        c.step_leds();
        assert_eq!((c.locals()[1], c.extra[0].led), ((5.0, 6.0), 1));

        let mut s = Setup::default();
        s.header_mut(1).component = vec![c.clone()];
        let path = std::env::temp_dir().join("shimmer-config-test-spots.toml");
        save(&path, &s).unwrap();
        assert_eq!(load::<Setup>(&path).unwrap().header_mut(1).component[0], c);
        fs::remove_file(&path).unwrap();

        c.leds = 5;
        assert!(
            !c.custom() && c.locals().len() == 5,
            "a new LED count follows the shape again"
        );
        c.set_grid();
        assert_eq!(
            c.spots,
            [
                [-20.0, -10.0],
                [0.0, -10.0],
                [20.0, -10.0],
                [-20.0, 10.0],
                [0.0, 10.0]
            ]
        );
        c.set_shape(Shape::Line);
        assert!(c.spots.is_empty() && c.extra.is_empty() && c.shape() == Shape::Line);
    }

    #[test]
    fn a_backup_keeps_components_places_scenes_and_schedule() {
        let mut setup = Setup::default();
        let mut fan = Component {
            name: "Fan".into(),
            kind: "Fan".into(),
            leds: 4,
            copies: 1,
            ..Default::default()
        };
        fan.place = Some(Place {
            x: 100.0,
            y: 50.0,
            rotation: 15.0,
            scale_x: 1.0,
            scale_y: -1.0,
            shape: Some(Shape::Ring),
        });
        fan.set_grid();
        setup.header_mut(2).component.push(fan);
        let layer = shimmer_scenes::Layer {
            target: shimmer_scenes::Target::Header(2),
            ..shimmer_scenes::Layer::whole(shimmer_effects::Kind::Comet.defaults())
        };
        let scenes = Scenes {
            scene: vec![shimmer_scenes::Scene {
                name: "Evening".into(),
                layer: vec![layer],
                ..Default::default()
            }],
        };
        let backup = Backup {
            brightness: 60,
            setup,
            scenes,
            schedule: Schedule {
                on: true,
                ..Schedule::default()
            },
        };
        let path =
            std::env::temp_dir().join(format!("shimmer-backup-test-{}.toml", std::process::id()));
        save(&path, &backup).unwrap();
        assert_eq!(load::<Backup>(&path).unwrap(), backup);
        fs::remove_file(&path).unwrap();
    }
}
