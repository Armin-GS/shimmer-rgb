//! Scenes: a stack of effect layers, each on every header or one, blended
//! at each LED from the bottom layer up, so the top layer wins. A single running effect is a
//! one-layer stack.

use serde::{Deserialize, Serialize};
use shimmer_canvas::{Canvas, HEIGHT, Rgb, Samples, WIDTH, squeeze};
use shimmer_effects::Effect;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub name: String,
    /// Top layer first, as the Scenes page lists them.
    #[serde(default)]
    pub layer: Vec<Layer>,
    /// The saved layout the devices follow while the scene runs; empty: the one in use.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub layout: String,
    /// Things on the scene's canvas that move and resize together.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group: Vec<Vec<Item>>,
}

/// One thing on a scene's canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Item {
    /// A layer's area (by its place in `Scene::layer`).
    Layer(usize),
    /// A part of a layer's effect (`shimmer_effects::Param::Part`).
    Part(usize, u8),
    /// A component of the scene's layout: its header and its place in the header's chain.
    Component(u8, usize),
}

impl Scene {
    /// Keeps the groups right after layers move: `to(j)` is layer `j`'s new place, none where it
    /// is gone; a group left with fewer than two things is dropped.
    pub fn renumber(&mut self, to: impl Fn(usize) -> Option<usize>) {
        for g in &mut self.group {
            g.retain_mut(|i| match i {
                Item::Layer(j) | Item::Part(j, _) => to(*j).map(|n| *j = n).is_some(),
                Item::Component(..) => true,
            });
        }
        self.group.retain(|g| g.len() > 1);
    }

    /// The group holding `item`, or `item` alone.
    pub fn group_of(&self, item: Item) -> Vec<Item> {
        self.group
            .iter()
            .find(|g| g.contains(&item))
            .cloned()
            .unwrap_or_else(|| vec![item])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub effect: Effect,
    pub target: Target,
    pub blend: Blend,
    /// 0 to 100.
    pub opacity: u8,
    pub visible: bool,
    /// An input the opacity follows (none by default).
    #[serde(default, skip_serializing_if = "Follows::is_nothing")]
    pub follows: Follows,
    /// A part of the canvas (x, y, width, height in pixels) the effect is drawn squeezed into;
    /// LEDs outside it see the layers under it. None covers the whole canvas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<[f32; 4]>,
    /// The canvas of the scene's layout it is drawn on (0 the main one, else a space's id); none:
    /// every canvas, each its own copy. `area` is a part of that canvas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<u16>,
}

/// An input a layer's opacity follows: the layer shows as much as the input is high, so any
/// effect can pulse with the music or rise with the load.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Follows {
    #[default]
    Nothing,
    Level,
    Bass,
    Treble,
    Processor,
    Graphics,
}

impl Follows {
    /// In the order the Scenes page lists them.
    pub const ALL: [Follows; 6] = [
        Follows::Nothing,
        Follows::Level,
        Follows::Bass,
        Follows::Treble,
        Follows::Processor,
        Follows::Graphics,
    ];

    fn is_nothing(&self) -> bool {
        *self == Follows::Nothing
    }

    /// Whether it listens to what Windows plays.
    pub fn hears(self) -> bool {
        matches!(self, Follows::Level | Follows::Bass | Follows::Treble)
    }

    /// Its value now, 0 to 1; none when it follows nothing.
    fn value(self) -> Option<f32> {
        let a = shimmer_effects::audio();
        match self {
            Follows::Nothing => None,
            Follows::Level => Some(a.level),
            Follows::Bass => Some(a.bass),
            Follows::Treble => Some(a.treble),
            Follows::Processor => Some(shimmer_effects::load()),
            Follows::Graphics => Some(shimmer_effects::graphics_load()),
        }
    }
}

/// The LEDs a layer covers.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Target {
    All,
    /// One output: a motherboard ARGB header (1 to 3) or a network device (4 on).
    Header(u8),
}

/// How a layer mixes with the layers under it, at its opacity.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Blend {
    /// Covers what is under it.
    Normal,
    /// Adds its light to what is under it.
    Add,
    /// Drops what is under it, then shows itself (dimmed by its opacity).
    Replace,
    /// Shows only its lit parts: black is see-through and a colour covers what is under it as
    /// much as it is bright (the brightest channel), so a reactive effect's marks sit on top
    /// of the layers under it.
    Lit,
}

impl Layer {
    /// An effect on every LED, fully on top.
    pub fn whole(effect: Effect) -> Self {
        Self {
            effect,
            target: Target::All,
            blend: Blend::Normal,
            opacity: 100,
            visible: true,
            follows: Follows::Nothing,
            area: None,
            space: None,
        }
    }

    fn covers(&self, header: usize) -> bool {
        match self.target {
            Target::All => true,
            Target::Header(n) => usize::from(n) == header + 1,
        }
    }
}

fn mix(blend: Blend, under: Rgb, over: Rgb, opacity: u16) -> Rgb {
    // the share of `over` out of 25,500: its opacity, times its brightness for `Lit`
    let share = match blend {
        Blend::Lit => opacity * u16::from(over.into_iter().max().unwrap_or(0)),
        _ => opacity * 255,
    };
    [0, 1, 2].map(|ch| {
        let (u, o, s) = (u32::from(under[ch]), u32::from(over[ch]), u32::from(share));
        (match blend {
            Blend::Normal | Blend::Lit => (u * (25_500 - s) + o * s) / 25_500,
            Blend::Add => (u + o * s / 25_500).min(255),
            Blend::Replace => o * s / 25_500,
        }) as u8
    })
}

/// Draws `layers` at time `t` into `out`, one colour per LED of `samples` with `per_header` LEDs
/// per header. `canvas` and `scratch` (as long as `out`) are working space. With `picture`, the
/// layers that cover every header are also blended there pixel by pixel, for a preview.
/// Allocates nothing.
/// Where each canvas of a layout sits on the one canvas the engine draws: `ids` (the main
/// canvas first) in a grid of equal tiles, left to right then down. One canvas or none: no
/// tiles, it is the whole canvas.
pub fn tiles(ids: &[u16]) -> Vec<(u16, [f32; 4])> {
    if ids.len() < 2 {
        return Vec::new();
    }
    let cols = (ids.len() as f32).sqrt().ceil() as usize;
    let rows = ids.len().div_ceil(cols);
    let (w, h) = (WIDTH as f32 / cols as f32, HEIGHT as f32 / rows as f32);
    ids.iter()
        .enumerate()
        .map(|(i, &id)| (id, [(i % cols) as f32 * w, (i / cols) as f32 * h, w, h]))
        .collect()
}

/// A point or box of a canvas, given in that canvas's own pixels, on its tile.
pub fn on_tile(tile: [f32; 4], [x, y, w, h]: [f32; 4]) -> [f32; 4] {
    let (sx, sy) = (tile[2] / WIDTH as f32, tile[3] / HEIGHT as f32);
    [tile[0] + x * sx, tile[1] + y * sy, w * sx, h * sy]
}

/// The layers as the engine draws them on the tiles of a layout's canvases: each on its own
/// canvas's tile, or one copy on every tile; a layer on a canvas the layout lacks is dropped.
/// No tiles: unchanged.
pub fn on_tiles(layers: &[Layer], tiles: &[(u16, [f32; 4])]) -> Vec<Layer> {
    if tiles.is_empty() {
        return layers.to_vec();
    }
    const WHOLE: [f32; 4] = [0.0, 0.0, WIDTH as f32, HEIGHT as f32];
    layers
        .iter()
        .flat_map(|l| {
            tiles
                .iter()
                .filter(move |(id, _)| l.space.is_none_or(|s| s == *id))
                .map(move |&(_, t)| Layer {
                    area: Some(on_tile(t, l.area.unwrap_or(WHOLE))),
                    ..*l
                })
        })
        .collect()
}

pub fn draw(
    layers: &[Layer],
    t: f64,
    samples: &Samples,
    per_header: usize,
    canvas: &mut Canvas,
    scratch: &mut [Rgb],
    out: &mut [Rgb],
    mut picture: Option<&mut Canvas>,
) {
    out.fill([0; 3]);
    if let Some(p) = picture.as_deref_mut() {
        p.px.fill([0; 3]);
    }
    for l in layers.iter().rev().filter(|l| l.visible) {
        let opacity = u16::from(l.opacity.min(100));
        // a game layer playing a demo of its events shows whatever its opacity follows
        let follows = (!shimmer_effects::demo_playing(l.effect.kind)).then(|| l.follows.value());
        let opacity = follows
            .flatten()
            .map_or(opacity, |v| (f32::from(opacity) * v.clamp(0.0, 1.0)) as u16);
        // without a picture to show, the effect draws only the pixels under the LEDs; squeezed
        // into an area it reads anywhere on the canvas
        canvas.paint_only((picture.is_none() && l.area.is_none()).then_some(samples));
        l.effect.render(t, canvas);
        match l.area {
            None => {
                samples.sample(canvas, scratch);
                for (i, (o, c)) in out.iter_mut().zip(scratch.iter()).enumerate() {
                    if l.covers(i / per_header) {
                        *o = mix(l.blend, *o, *c, opacity);
                    }
                }
            }
            Some(area) => samples.sample_in(canvas, area, |i, c| {
                if let Some(o) = out.get_mut(i).filter(|_| l.covers(i / per_header)) {
                    *o = mix(l.blend, *o, c, opacity);
                }
            }),
        }
        if let Some(p) = picture.as_deref_mut().filter(|_| l.target == Target::All) {
            for (k, o) in p.px.iter_mut().enumerate() {
                let from = match l.area {
                    None => Some(k),
                    Some(area) => squeeze(area, k % WIDTH, k / WIDTH),
                };
                if let Some(j) = from {
                    *o = mix(l.blend, *o, canvas.px[j], opacity);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shimmer_effects::Kind;

    #[global_allocator]
    static A: shimmer_diag::CountingAlloc = shimmer_diag::CountingAlloc;

    fn solid(rgb: Rgb) -> Effect {
        Effect {
            colour: rgb,
            ..Kind::Solid.defaults()
        }
    }

    #[test]
    fn groups_follow_their_layers_and_lose_removed_ones() {
        let mut s = Scene {
            group: vec![
                vec![Item::Layer(0), Item::Part(1, 2)],
                vec![Item::Part(2, 0), Item::Component(1, 0)],
            ],
            ..Default::default()
        };
        // layer 1 removed: the first group keeps one thing and goes, the second moves up
        s.renumber(|j| match j {
            1 => None,
            j if j > 1 => Some(j - 1),
            j => Some(j),
        });
        assert_eq!(s.group, vec![vec![Item::Part(1, 0), Item::Component(1, 0)]]);
        assert_eq!(s.group_of(Item::Component(1, 0)).len(), 2);
        assert_eq!(s.group_of(Item::Layer(3)), vec![Item::Layer(3)]);
    }

    #[test]
    fn the_top_layer_wins_on_its_leds_and_blends_by_opacity() {
        let samples = Samples::headers(&[], &[], 2);
        let (mut canvas, mut picture) = (Canvas::default(), Canvas::default());
        let (mut scratch, mut out) = ([[0; 3]; 6], [[0; 3]; 6]);
        let layers = [
            Layer {
                target: Target::Header(2),
                ..Layer::whole(solid([200, 0, 0]))
            },
            Layer {
                blend: Blend::Add,
                opacity: 50,
                ..Layer::whole(solid([0, 100, 0]))
            },
            Layer {
                visible: false,
                ..Layer::whole(solid([9, 9, 9]))
            },
            Layer::whole(solid([0, 0, 100])),
        ];
        let before = shimmer_diag::allocations();
        draw(
            &layers,
            0.0,
            &samples,
            2,
            &mut canvas,
            &mut scratch,
            &mut out,
            Some(&mut picture),
        );
        assert_eq!(shimmer_diag::allocations(), before, "drawing allocated");
        // bottom blue everywhere, green added at half, red on header 2 only; the hidden layer not at all
        assert_eq!(
            out,
            [
                [0, 50, 100],
                [0, 50, 100],
                [200, 0, 0],
                [200, 0, 0],
                [0, 50, 100],
                [0, 50, 100]
            ]
        );
        assert_eq!(
            picture.px[0],
            [0, 50, 100],
            "the header-only layer stays off the picture"
        );
        let replace = [
            Layer {
                blend: Blend::Replace,
                opacity: 50,
                ..Layer::whole(solid([0, 0, 200]))
            },
            Layer::whole(solid([255, 255, 255])),
        ];
        draw(
            &replace,
            0.0,
            &samples,
            2,
            &mut canvas,
            &mut scratch,
            &mut out,
            None,
        );
        assert_eq!(out[0], [0, 0, 100]);
    }

    #[test]
    fn without_a_picture_the_leds_get_the_same_colours() {
        // inputs left out: the other tests change them at the same time
        let samples = Samples::new((0..40).map(|i| (i as f32 * 7.9, i as f32 * 4.9)));
        let (mut whole, mut partial, mut picture) =
            (Canvas::default(), Canvas::default(), Canvas::default());
        let (mut scratch, mut full, mut only) = ([[0; 3]; 40], [[0; 3]; 40], [[0; 3]; 40]);
        for k in Kind::ALL.into_iter().filter(|k| !k.follows_input()) {
            let layers = [Layer::whole(k.defaults())];
            draw(
                &layers,
                1.7,
                &samples,
                40,
                &mut whole,
                &mut scratch,
                &mut full,
                Some(&mut picture),
            );
            draw(
                &layers,
                1.7,
                &samples,
                40,
                &mut partial,
                &mut scratch,
                &mut only,
                None,
            );
            assert_eq!(full, only, "{k:?}");
        }
        let before = shimmer_diag::allocations();
        draw(
            &[Layer::whole(Kind::Plasma.defaults())],
            2.0,
            &samples,
            40,
            &mut partial,
            &mut scratch,
            &mut only,
            None,
        );
        assert_eq!(
            shimmer_diag::allocations(),
            before,
            "after the first frame, no allocation"
        );
    }

    #[test]
    fn a_lit_layer_shows_only_its_lit_parts() {
        let lit = |over| mix(Blend::Lit, [0, 0, 200], over, 100);
        assert_eq!(lit([0, 0, 0]), [0, 0, 200], "black is see-through");
        assert_eq!(lit([255, 0, 0]), [255, 0, 0], "full brightness covers");
        assert_eq!(lit([102, 0, 0]), [40, 0, 120], "dimmer covers less: 40%");
        assert_eq!(
            mix(Blend::Lit, [0, 0, 200], [255, 0, 0], 50),
            [127, 0, 100],
            "and the opacity on top"
        );
    }

    #[test]
    fn each_canvas_gets_a_tile_and_layers_land_on_theirs() {
        assert!(tiles(&[0]).is_empty(), "one canvas is the whole canvas");
        let t = tiles(&[0, 3, 5]);
        assert_eq!(t[0], (0, [0.0, 0.0, 160.0, 100.0]));
        assert_eq!(t[2], (5, [0.0, 100.0, 160.0, 100.0]));
        let every = Layer::whole(solid([1, 2, 3]));
        let desk = Layer {
            space: Some(5),
            area: Some([0.0, 0.0, 160.0, 100.0]),
            ..every
        };
        let gone = Layer {
            space: Some(9),
            ..every
        };
        let out = on_tiles(&[desk, every, gone], &t);
        let areas: Vec<_> = out.iter().map(|l| l.area.unwrap()).collect();
        assert_eq!(
            areas,
            [
                [0.0, 100.0, 80.0, 50.0],
                [0.0, 0.0, 160.0, 100.0],
                [160.0, 0.0, 160.0, 100.0],
                [0.0, 100.0, 160.0, 100.0],
            ],
            "the desk layer on its quarter, the other on every canvas, a lost canvas dropped"
        );
    }

    #[test]
    fn a_layer_following_an_input_shows_as_much_as_the_input_is_high() {
        let samples = Samples::headers(&[], &[], 1);
        let (mut canvas, mut scratch, mut out) = (Canvas::default(), [[0; 3]; 3], [[0; 3]; 3]);
        let layers = [
            Layer {
                follows: Follows::Graphics,
                ..Layer::whole(solid([200, 0, 0]))
            },
            Layer::whole(solid([0, 0, 200])),
        ];
        shimmer_effects::set_graphics_load(0.25);
        draw(
            &layers,
            0.0,
            &samples,
            1,
            &mut canvas,
            &mut scratch,
            &mut out,
            None,
        );
        assert_eq!(out[0], [50, 0, 150], "a quarter of the red over the blue");
        shimmer_effects::set_graphics_load(0.0);
        draw(
            &layers,
            0.0,
            &samples,
            1,
            &mut canvas,
            &mut scratch,
            &mut out,
            None,
        );
        assert_eq!(out[0], [0, 0, 200], "idle: the layer is gone");
    }

    #[test]
    fn a_layer_with_an_area_covers_only_the_leds_inside_it() {
        let samples = Samples::new([(60.0, 100.0), (260.0, 100.0)]);
        let (mut canvas, mut picture) = (Canvas::default(), Canvas::default());
        let (mut scratch, mut out) = ([[0; 3]; 2], [[0; 3]; 2]);
        let layers = [
            Layer {
                area: Some([0.0, 0.0, 160.0, 200.0]),
                ..Layer::whole(solid([200, 0, 0]))
            },
            Layer::whole(solid([0, 0, 100])),
        ];
        draw(
            &layers,
            0.0,
            &samples,
            2,
            &mut canvas,
            &mut scratch,
            &mut out,
            None,
        );
        let before = shimmer_diag::allocations();
        draw(
            &layers,
            0.0,
            &samples,
            2,
            &mut canvas,
            &mut scratch,
            &mut out,
            None,
        );
        assert_eq!(shimmer_diag::allocations(), before, "drawing allocated");
        assert_eq!(
            out,
            [[200, 0, 0], [0, 0, 100]],
            "red inside the area, the layer under it outside"
        );
        draw(
            &layers,
            0.0,
            &samples,
            2,
            &mut canvas,
            &mut scratch,
            &mut out,
            Some(&mut picture),
        );
        assert_eq!(
            (picture.px[10 * WIDTH + 10], picture.px[10 * WIDTH + 300]),
            ([200, 0, 0], [0, 0, 100])
        );
    }
}
