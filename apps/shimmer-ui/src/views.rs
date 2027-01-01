//! Fills the Slint pages from settings and engine values and reads them back. Shared by the UI
//! and the page renderer (`examples/screens.rs`); both include the Slint modules at their root.

use crate::{
    AutomaticState, BackChain, BackZone, BacklightView, ColourText, ComponentRow, DiagRow,
    DiagSecond, DiagState, EffectList, EffectState, FoundGroup, FoundState, FoundView, HeaderView,
    HomeState, InputsState, LayerView, LayoutDot, LayoutItem, LayoutState, LayoutZone, MainWindow,
    ModelDot, ModelView, NetworkLight, ParamView, PartView, Performance, PeriodView, RuleView,
    SceneBox, SceneCell, SceneState, SceneView, ScheduleState, ShuffleChoice, ShuffleState,
    SpaceView,
};
use shimmer_api::{
    Blend, Effect, Follows, Found, FoundStatus, Kind, Layer, Lighting, Param, Scene, Schedule,
    Shuffle, Target, When,
};
use shimmer_canvas::{Canvas, HEIGHT, Shape, WIDTH};
use shimmer_config::{Backlight, Component, Place, Scenes, Setup, backlight};
use shimmer_scenes::Item;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::fmt::Write as _;

/// Colour orders in the Colour calibration card's list; the first is the header's own.
pub const ORDERS: [&str; 6] = ["RGB", "RBG", "GRB", "GBR", "BRG", "BGR"];

pub fn header_view(setup: &mut Setup, number: u8, blinking: &[[u16; 3]]) -> HeaderView {
    let h = setup.header_mut(number);
    let rows: Vec<ComponentRow> = h
        .component
        .iter()
        .zip(h.starts())
        .map(|(c, first)| ComponentRow {
            name: c.name.clone().into(),
            kind: c.kind.clone().into(),
            leds: c.leds.into(),
            copies: c.copies.into(),
            first: first.into(),
            identifying: false,
            red: c.balance.map_or(100, |b| b[0]).into(),
            green: c.balance.map_or(100, |b| b[1]).into(),
            blue: c.balance.map_or(100, |b| b[2]).into(),
            gamma: c.gamma.unwrap_or(c.usual_gamma()),
            backlight: c.kind == backlight::KIND,
            matched: c.matched(),
            order: ORDERS
                .iter()
                .position(|o| Some(*o) == c.order.as_deref())
                .unwrap_or(0) as i32,
        })
        .collect();
    let components = ModelRc::new(VecModel::from(rows));
    let names = ModelRc::new(VecModel::from(
        h.component
            .iter()
            .map(|c| c.name.clone().into())
            .collect::<Vec<slint::SharedString>>(),
    ));
    let network = number >= shimmer_config::FIRST_NETWORK;
    let full_white_ma = if network {
        0
    } else {
        h.copies().iter().map(|&n| u32::from(n)).sum::<u32>() * shimmer_safety::LED_MA
    };
    let (title, device) = titled(&h.name, &h.address);
    let maker = shimmer_devices::smart::Maker::of(&h.address);
    let mut view = HeaderView {
        number: number.into(),
        total: h.total().into(),
        full_white_ma: full_white_ma as i32,
        components,
        names,
        identifying: false,
        network,
        name: h.name.clone().into(),
        title: title.into(),
        through: through(&h.address),
        problem: TROUBLE
            .with_borrow(|t| t.iter().find(|t| t.0 == h.address).map(|t| t.1.clone()))
            .unwrap_or_default()
            .into(),
        device: device.into(),
        // a USB device shows its VID:PID
        address: h
            .address
            .strip_prefix(shimmer_config::USB)
            .unwrap_or(&h.address)
            .into(),
        host: maker
            .map_or(h.address.as_str(), |_| host(&h.address))
            .into(),
        brightness: h.brightness.unwrap_or(100).into(),
        on: !h.off,
        openrgb: h.address.starts_with(shimmer_config::OPENRGB),
        lamps: h.address.starts_with(shimmer_config::LAMPS),
        maker: maker.map_or("", |m| m.name()).into(),
        usb: h.address.starts_with(shimmer_config::USB),
        memory: h.address.starts_with("usb:0000:0001:"),
        untested: h.untested,
        ask: h.untested
            && !ANSWERED.with_borrow(|a| {
                a.contains(
                    h.address
                        .strip_prefix(shimmer_config::USB)
                        .unwrap_or(&h.address),
                )
            }),
        risk: h.risk.clone().into(),
        accepted: h.accepted,
        // an ARGB header on a USB controller: "usb:VVVV:PPPP:n" ("...:board" and named parts are fixed)
        argb: h.address.matches(':').count() == 3
            && h.address
                .rsplit(':')
                .next()
                .is_some_and(|p| p.parse::<u8>().is_ok()),
        source: i32::from(source(h)),
        // a known failure case raises the level by one
        level: i32::from((source(h) + u8::from(!h.risk.is_empty())).min(5)),
        save: i32::from(h.save),
        write: h.write,
        models: ModelRc::new(VecModel::from(
            h.models
                .iter()
                .map(|m| m.into())
                .collect::<Vec<slint::SharedString>>(),
        )),
        model: h.models.iter().position(|m| *m == h.model).unwrap_or(0) as i32,
        mono: i32::from(h.mono),
        kept: ModelRc::new(VecModel::from(
            [h.kept.battery, h.kept.lid, h.kept.dim]
                .map(|k| k == Some(true))
                .to_vec(),
        )),
        dim_level: SLASH_LEVELS
            .iter()
            .position(|&l| l == if h.kept.level == 0 { 20 } else { h.kept.level })
            .unwrap_or(1) as i32,
        kept_open: h.kept.open,
    };
    mark_blinking(&mut view, blinking);
    view
}

/// The host in a smart light's address.
fn host(address: &str) -> &str {
    let a = shimmer_devices::smart::key_name(address);
    a.split_once(':').map_or(a, |a| a.1)
}

/// A light found on the network, as the Devices page lists it.
pub fn network_light(f: &shimmer_devices::smart::find::Found) -> NetworkLight {
    let maker = f.maker.map_or("WLED", |m| m.name());
    let leds: u16 = f.parts.iter().map(|p| p.leds).sum();
    NetworkLight {
        name: f.name.as_str().into(),
        detail: match leds {
            0 => maker.into(),
            1 => format!("{maker} · one colour").into(),
            _ if f.guessed => format!("{maker} · several zones").into(),
            n => format!("{maker} · {n} LEDs").into(),
        },
    }
}

/// A part of a light found on the network as the setup keeps it.
pub fn component_of(p: &shimmer_devices::smart::find::Part) -> Component {
    let kind = if p.leds == 1 || !p.spots.is_empty() {
        "Other"
    } else {
        "Strip"
    };
    Component {
        name: p.name.clone(),
        kind: kind.into(),
        leds: p.leds.min(shimmer_config::MAX_NETWORK_LEDS),
        copies: 1,
        spots: p.spots.clone(),
        ..Default::default()
    }
}

/// Keeps `key` for the light at `address` in the file at `path`; an empty one forgets it.
pub fn keep_key(path: &std::path::Path, address: &str, key: &str) -> std::io::Result<()> {
    let mut keys: shimmer_config::NetworkKeys = shimmer_config::load(path).unwrap_or_default();
    keys.set(shimmer_devices::smart::key_name(address), key);
    shimmer_config::save(path, &keys)
}

/// `light` with its panels or lamps, once the button on it was pressed; its key is kept at `keys`.
pub fn pair(
    light: &shimmer_devices::smart::find::Found,
    keys: &std::path::Path,
) -> Option<shimmer_devices::smart::find::Found> {
    use shimmer_devices::smart::{Maker, at, find, pair_hue, pair_nanoleaf};
    let to = at(&light.address)?;
    let key = match to.maker {
        Maker::Hue => pair_hue(&to),
        _ => pair_nanoleaf(&to),
    }
    .ok()?;
    let (address, parts) = find::parts(&light.address, &key).ok()?;
    keep_key(keys, &address, &key).ok()?;
    Some(find::Found {
        address,
        parts,
        ..light.clone()
    })
}

/// The battery levels a Slash bar dims below, in percent (100: always), as KeptRow lists them.
pub const SLASH_LEVELS: [u8; 6] = [10, 20, 30, 40, 50, 100];

/// Sets the `identifying` flags of a header and its components from the running blinks.
pub fn mark_blinking(view: &mut HeaderView, blinking: &[[u16; 3]]) {
    let n = view.number as u16;
    let span = if view.total > 0 { view.total } else { 32 }; // the header's Identify covers this (devices.slint)
    view.identifying = blinking.contains(&[n, 0, span as u16]);
    for j in 0..view.components.row_count() {
        let Some(mut c) = view.components.row_data(j) else {
            continue;
        };
        let on = blinking.contains(&[n, c.first as u16, c.leds as u16]);
        if c.identifying != on {
            c.identifying = on;
            view.components.set_row_data(j, c);
        }
    }
}

/// Colour scaled by a 0 to 100 brightness.
pub fn scaled(c: slint::Color, brightness: f32) -> [u8; 3] {
    let f = (brightness / 100.0).clamp(0.0, 1.0);
    [c.red(), c.green(), c.blue()].map(|v| (f32::from(v) * f).round() as u8)
}

pub fn kind_index(kind: Kind) -> i32 {
    Kind::ALL.iter().position(|&k| k == kind).unwrap_or(0) as i32
}

/// The tiles (indexes into `Kind::ALL`) whose name holds `search` (any case) under the chosen
/// chip (`EffectState.category`: 0 All, 1 Favourites, then `Kind::group` plus 2).
pub fn shown_tiles(search: &str, chip: i32, favourites: &[Kind]) -> Vec<i32> {
    let search = search.trim().to_lowercase();
    (0..Kind::ALL.len())
        .filter(|&i| {
            let k = Kind::ALL[i];
            let under = match chip {
                0 => true,
                1 => favourites.contains(&k),
                c => i32::from(k.group()) + 2 == c,
            };
            // what the user's own effects are looked for under
            let also = if k == Kind::User {
                " pictures gifs images"
            } else {
                ""
            };
            under && (k.name().to_lowercase() + also).contains(&search)
        })
        .map(|i| i as i32)
        .collect()
}

/// Shows the tiles for the search text and chip on the Effects page, and which are favourites.
pub fn filter_effects(s: &EffectState, favourites: &[Kind]) {
    let shown = shown_tiles(&s.get_search(), s.get_category(), favourites);
    s.set_shown(ModelRc::new(VecModel::from(shown)));
    s.set_favourites(ModelRc::new(VecModel::from(
        Kind::ALL
            .iter()
            .map(|k| favourites.contains(k))
            .collect::<Vec<_>>(),
    )));
}

thread_local! {
    /// Devices whose question on the Devices page (does it work?) was answered or hidden since
    /// the start, by the address the page shows.
    pub static ANSWERED: std::cell::RefCell<std::collections::HashSet<String>> = std::cell::RefCell::default();
    /// The outputs failing now, by address as the setup has it, and what fails
    /// (`Event::Trouble`).
    pub static TROUBLE: std::cell::RefCell<Vec<(String, String)>> = std::cell::RefCell::default();
    /// The effect whose settings the Effects page shows.
    static SHOWN: std::cell::Cell<Effect> = std::cell::Cell::new(Kind::ALL[0].defaults());
}

/// Shows an effect and its settings on the Effects page.
pub fn show_effect(s: &EffectState, e: &Effect) {
    SHOWN.set(*e);
    s.set_selected(kind_index(e.kind));
    s.set_params(param_views(e));
}

/// The Effects page's effect as it shows now.
pub fn shown_effect() -> Effect {
    SHOWN.get()
}

/// The Effects page's effect with setting `index` changed (`set_param`), shown at once.
pub fn change_shown(s: &EffectState, index: i32, value: f32, colour: slint::Color) -> Effect {
    let mut e = SHOWN.get();
    if !change_param(&s.get_params(), &mut e, index, value, colour) {
        s.set_params(param_views(&e));
    }
    SHOWN.set(e);
    e
}

/// The settings of `e` as the window lists them (`ParamView`).
pub fn param_views(e: &Effect) -> ModelRc<ParamView> {
    ModelRc::new(VecModel::from(param_rows(e)))
}

/// The settings of `e` in `Kind::params` order; those of a part turned off are left out.
fn param_rows(e: &Effect) -> Vec<ParamView> {
    let (mut rows, mut on, mut in_part) = (Vec::new(), true, false);
    for (i, &p) in e.params().iter().enumerate() {
        let row = ParamView {
            index: i as i32,
            in_part,
            ..Default::default()
        };
        let slider = |label: &str, v: u16, min: u16, max: u16, unit: &str| ParamView {
            label: label.into(),
            value: v.into(),
            minimum: min.into(),
            maximum: max.into(),
            unit: unit.into(),
            ..row.clone()
        };
        let swatch = |label: &str, c| ParamView {
            kind: 1,
            label: label.into(),
            colour: color(c),
            ..row.clone()
        };
        rows.push(match p {
            Param::Part { label, bit, .. } => {
                (on, in_part) = (e.part_on(bit), true);
                ParamView {
                    kind: 3,
                    label: label.into(),
                    value: if on { 1.0 } else { 0.0 },
                    in_part: false,
                    ..row.clone()
                }
            }
            _ if !on => continue,
            Param::Speed(l) => slider(l, e.speed.into(), 0, 100, ""),
            Param::Size(l) => slider(l, e.size.into(), 1, 100, ""),
            Param::Colour(l) => swatch(l, e.colour),
            Param::Colour2(l) => swatch(l, e.colour2),
            Param::Number {
                label,
                slot,
                min,
                max,
                unit,
                ..
            } => slider(label, e.number(slot), min, max, unit),
            Param::Choice {
                label,
                slot,
                options,
                ..
            } => ParamView {
                kind: 2,
                label: label.into(),
                value: e.number(slot).into(),
                options: ModelRc::new(VecModel::from(
                    options
                        .iter()
                        .map(|&o| o.into())
                        .collect::<Vec<slint::SharedString>>(),
                )),
                ..row.clone()
            },
            Param::Tint { label, slot, .. } => swatch(label, e.tint(slot)),
        });
    }
    rows.extend(event_row(e));
    rows
}

/// The row that plays `e`'s game events, if it has any.
pub fn event_row(e: &Effect) -> Option<ParamView> {
    let events = e.kind.events();
    (!events.is_empty()).then(|| ParamView {
        kind: 4,
        label: "Try a game event".into(),
        options: ModelRc::new(VecModel::from(
            events
                .iter()
                .map(|&(n, _)| n.into())
                .collect::<Vec<slint::SharedString>>(),
        )),
        lengths: ModelRc::new(VecModel::from(
            events.iter().map(|&(_, s)| s).collect::<Vec<f32>>(),
        )),
        ..Default::default()
    })
}

/// Sets setting `index` of `e` (in `Kind::params`) from the window: a number, a choice or a part
/// (on above 0.5) from `value`, a colour from `colour`.
pub fn set_param(e: &mut Effect, index: i32, value: f32, colour: slint::Color) {
    let Some(&p) = usize::try_from(index).ok().and_then(|i| e.params().get(i)) else {
        return;
    };
    let rgb = [colour.red(), colour.green(), colour.blue()];
    let n = |min: u16, max: u16| (value.round().max(0.0) as u16).clamp(min, max);
    match p {
        Param::Speed(_) => e.speed = n(0, 100) as u8,
        Param::Size(_) => e.size = n(1, 100) as u8,
        Param::Colour(_) => e.colour = rgb,
        Param::Colour2(_) => e.colour2 = rgb,
        Param::Number { slot, min, max, .. } => e.extra.numbers[slot] = n(min, max),
        // another of the user's effects comes with its own settings
        Param::Choice {
            slot: 0, options, ..
        } if e.kind == Kind::User => {
            *e = shimmer_api::user_effect(n(0, options.len().saturating_sub(1) as u16))
        }
        Param::Choice { slot, options, .. } => {
            e.extra.numbers[slot] = n(0, options.len().saturating_sub(1) as u16)
        }
        Param::Tint { slot, .. } => e.extra.colours[slot] = rgb,
        Param::Part { bit, .. } if value > 0.5 => e.extra.parts_off &= !(1 << bit),
        Param::Part { bit, .. } => e.extra.parts_off |= 1 << bit,
    }
}

/// Sets setting `index` of `e` and shows it in `rows` (as `param_views` made them) in place, so a
/// slider being dragged keeps its hold; false when the list changes (a part with settings of its
/// own turned on or off), for the caller to list anew.
pub fn change_param(
    rows: &ModelRc<ParamView>,
    e: &mut Effect,
    index: i32,
    value: f32,
    colour: slint::Color,
) -> bool {
    set_param(e, index, value, colour);
    let fresh = param_rows(e);
    if fresh.len() != rows.row_count() {
        return false;
    }
    if let Some((r, v)) = fresh
        .into_iter()
        .enumerate()
        .find(|(_, v)| v.index == index && v.kind < 4)
    {
        rows.set_row_data(r, v);
    }
    true
}

/// The known parts whose brand, name or type hold every word of `search` (any case, punctuation
/// ignored), each with its LEDs fitted into a square.
pub fn model_rows(search: &str) -> Vec<ModelView> {
    let bare = |s: &str| {
        s.to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    let words: Vec<String> = search.split_whitespace().map(bare).collect();
    shimmer_config::models()
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            let all = bare(&format!("{} {} {}", m.brand, m.name, m.kind));
            words.iter().all(|w| all.contains(w.as_str()))
        })
        .map(|(i, m)| {
            let (lo, hi) = m
                .spots
                .iter()
                .fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), s| {
                    (
                        [lo[0].min(s[0]), lo[1].min(s[1])],
                        [hi[0].max(s[0]), hi[1].max(s[1])],
                    )
                });
            let size = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1e-3);
            let mid = |k: usize| (lo[k] + hi[k]) / 2.0;
            ModelView {
                index: i as i32,
                name: m.name.as_str().into(),
                detail: format!("{} · {} · {}", m.brand, m.kind, leds(m.spots.len())).into(),
                dots: ModelRc::new(VecModel::from(
                    m.spots
                        .iter()
                        .map(|s| ModelDot {
                            x: 0.5 + (s[0] - mid(0)) / size,
                            y: 0.5 + (s[1] - mid(1)) / size,
                        })
                        .collect::<Vec<_>>(),
                )),
            }
        })
        .collect()
}

/// Where an output's lighting goes through, by its address: 0 Shimmer RGB itself (a header, a
/// USB device, Windows Dynamic Lighting), 1 the network, 2 OpenRGB.
pub fn through(address: &str) -> i32 {
    use shimmer_config::{LAMPS, OPENRGB, USB};
    match address {
        a if a.starts_with(OPENRGB) => 2,
        a if a.is_empty() || a.starts_with(USB) || a.starts_with(LAMPS) => 0,
        _ => 1,
    }
}

/// "1 LED" or "n LEDs".
pub fn leds(n: usize) -> String {
    if n == 1 {
        "1 LED".into()
    } else {
        format!("{n} LEDs")
    }
}

/// An output's short title for tight places and the device it belongs to (empty when it is a
/// device of its own): "Gigabyte RGB Fusion motherboard, header 1" at "usb:048D:5711:1" is
/// "Header 1" of "Gigabyte RGB Fusion motherboard".
pub fn titled(name: &str, address: &str) -> (String, String) {
    // an OpenRGB zone is named "zone (device)"
    if address.starts_with(shimmer_config::OPENRGB) {
        let split = name.strip_suffix(')').and_then(|n| n.split_once(" ("));
        if let Some((zone, device)) = split {
            return (zone.to_string(), device.to_string());
        }
    }
    let part_of_device = address
        .strip_prefix(shimmer_config::USB)
        .is_some_and(|a| a.split(':').count() > 2 && !a.ends_with(":board"));
    match name.rsplit_once(", ").filter(|_| part_of_device) {
        Some((device, part)) => {
            let mut c = part.chars();
            let title = c.next().map(|f| f.to_uppercase().chain(c).collect());
            (title.unwrap_or_default(), device.to_string())
        }
        None => (name.to_string(), String::new()),
    }
}

/// A backlight's zones, chains and sides as the Layout page draws them.
fn back_rows(b: &Backlight) -> (Vec<BackZone>, Vec<BackChain>, Vec<f32>) {
    let order = b.order();
    let (mut zones, mut chains, mut ranges) = (Vec::new(), Vec::new(), Vec::new());
    for (side, s) in b.sides.iter().enumerate() {
        ranges.extend(s.range());
        for (zone, &[from, to]) in s.zones.iter().enumerate() {
            let led = order.iter().position(|&z| z == (side, zone));
            zones.push(BackZone {
                side: side as i32,
                zone: zone as i32,
                from,
                to,
                led: led.map_or(-1, |i| i as i32),
            });
        }
        let n = s.zones.len();
        for i in (0..=n).filter(|_| n > 0) {
            let (before, after) = (i.checked_sub(1).map(|i| s.zones[i][1]), s.zones.get(i));
            let after = after.map(|z| z[0]);
            let (a, z) = (before.or(after), after.or(before));
            let (a, z) = (a.unwrap_or_default(), z.unwrap_or_default());
            chains.push(BackChain {
                side: side as i32,
                border: i as i32,
                at: (a + z) / 2.0,
                open: b.open(side, i),
                over: (a - z).max(0.0),
            });
        }
    }
    (zones, chains, ranges)
}

/// A component's zones for the Layout page; not `on` for everything but a backlight.
fn back_view(c: &Component) -> BacklightView {
    let Some(b) = c.zones() else {
        return BacklightView::default();
    };
    let (zones, chains, ranges) = back_rows(&b);
    let counts: Vec<i32> = b.sides.iter().map(|s| s.zones.len() as i32).collect();
    BacklightView {
        on: true,
        counts: ModelRc::new(VecModel::from(counts)),
        total: b.total() as i32,
        zones: ModelRc::new(VecModel::from(zones)),
        chains: ModelRc::new(VecModel::from(chains)),
        ranges: ModelRc::new(VecModel::from(ranges)),
        depth: b.depth,
        mirror: b.mirror,
        glow: b.glow / backlight::GLOW * 100.0,
    }
}

/// Moves the drawn zones of a backlight to `b`'s, in place, so the handle held keeps its hold.
pub fn move_zones(ui: &MainWindow, header: i32, index: i32, b: &Backlight) {
    fn set<T: Clone + PartialEq + 'static>(rows: &ModelRc<T>, now: Vec<T>) {
        for (i, v) in now.into_iter().enumerate() {
            if rows.row_data(i).is_some_and(|old| old != v) {
                rows.set_row_data(i, v);
            }
        }
    }
    let items = ui.global::<LayoutState>().get_items();
    let item = items
        .iter()
        .find(|i| (i.header, i.index) == (header, index));
    if let Some(item) = item {
        let (zones, chains, ranges) = back_rows(b);
        set(&item.back.zones, zones);
        set(&item.back.chains, chains);
        set(&item.back.ranges, ranges);
    }
}

/// Every component of the headers and network devices as the Layout page draws it.
pub fn layout_items(setup: &mut Setup) -> Vec<LayoutItem> {
    let mut items = Vec::new();
    let canvases: Vec<u16> = setup.canvases_of("").iter().map(|c| c.0).collect();
    for n in setup.numbers() {
        let h = setup.header_mut(n);
        let on = if h.name.is_empty() {
            format!("ARGB header {n}")
        } else {
            h.name.clone()
        };
        for (j, (c, first)) in h.component.iter().zip(h.starts()).enumerate() {
            let p = c.place.unwrap_or(Place::CENTRE);
            let has_spot = |i: usize| c.extra.iter().any(|e| usize::from(e.led) == i);
            let dot = |(i, (x, y)): (usize, (f32, f32))| LayoutDot {
                x,
                y,
                led: i as i32,
                spot2: has_spot(i),
                ..Default::default()
            };
            let dots: Vec<LayoutDot> = c.locals().into_iter().enumerate().map(dot).collect();
            // each LED's slice zone as path commands, in its own frame and stretched and turned
            // as placed, and how far the zones reach either way
            let (sin, cos) = p.rotation.to_radians().sin_cos();
            let turn = |&(x, y): &(f32, f32)| {
                let (x, y) = (x * p.scale_x, y * p.scale_y);
                (x * cos - y * sin, x * sin + y * cos)
            };
            let mut reach = 0.0f32;
            let mut path = |edge: &[(f32, f32)]| {
                let mut out = String::new();
                for (k, &(x, y)) in edge.iter().enumerate() {
                    reach = reach.max(x.abs()).max(y.abs());
                    let _ = write!(out, "{}{x:.2} {y:.2} ", if k == 0 { "M " } else { "L " });
                }
                out.push('Z');
                out
            };
            let zones: Vec<LayoutZone> = (c.wedges().unwrap_or_default().iter())
                .map(|w| {
                    let edge = w.outline(48);
                    let (zx, zy) = w.centre();
                    LayoutZone {
                        own_zone: path(&edge).into(),
                        zone: path(&edge.iter().map(turn).collect::<Vec<_>>()).into(),
                        zx,
                        zy,
                    }
                })
                .collect();
            let extra: Vec<LayoutDot> = c
                .extra
                .iter()
                .filter(|e| e.led < c.leds)
                .map(|e| dot((usize::from(e.led), (e.at[0], e.at[1]))))
                .collect();
            let half = |f: fn(&LayoutDot) -> f32| {
                dots.iter()
                    .chain(&extra)
                    .map(|d| f(d).abs())
                    .fold(0.0, f32::max)
            };
            // a device's own single zone is shown by the device's name
            let name = if c.name == "Zone" && h.component.len() == 1 {
                &on
            } else {
                &c.name
            };
            items.push(LayoutItem {
                name: name.as_str().into(),
                detail: match c.leds {
                    n if c.kind == backlight::KIND => format!("Backlight · {n} zones on {on}"),
                    1 => format!("{} · 1 LED on {on}, LED {}", c.kind, first + 1),
                    n => format!(
                        "{} · {n} LEDs on {on}, LEDs {} to {}",
                        c.kind,
                        first + 1,
                        first + n
                    ),
                }
                .into(),
                header: n.into(),
                index: j as i32,
                first: first.into(),
                leds: c.leds.into(),
                placed: c.place.is_some(),
                through: through(&h.address),
                space: canvases.iter().position(|&id| id == c.space).unwrap_or(0) as i32,
                x: p.x,
                y: p.y,
                rotation: p.rotation,
                scale_x: p.scale_x,
                scale_y: p.scale_y,
                shape: if c.custom() {
                    2
                } else if c.shape() == Shape::Ring {
                    0
                } else {
                    1
                },
                half_w: half(|d| d.x),
                half_h: half(|d| d.y),
                dots: ModelRc::new(VecModel::from(dots)),
                extra: ModelRc::new(VecModel::from(extra)),
                led_size: c.led_size.unwrap_or(0.0),
                can_slice: c.can_slice(),
                slices: !zones.is_empty(),
                zones: ModelRc::new(VecModel::from(zones)),
                reach: reach + 1.0,
                back: back_view(c),
            });
        }
    }
    items
}

/// Fills the Layout page: every component of the headers and network devices, and those not
/// placed yet.
pub fn show_layout(ui: &MainWindow, setup: &mut Setup) {
    let items = layout_items(setup);
    let unplaced: Vec<_> = items.iter().filter(|i| !i.placed).cloned().collect();
    let reach = |space: usize| {
        let on = |i: &&LayoutItem| i.placed && i.back.on && i.space == space as i32;
        items.iter().find(on).map_or(0.0, |i| i.back.depth)
    };
    let reach: Vec<f32> = (0..setup.canvases_of("").len()).map(reach).collect();
    let s = ui.global::<LayoutState>();
    s.set_framed(items.iter().any(|i| i.placed && i.back.on));
    s.set_items(ModelRc::new(VecModel::from(items)));
    s.set_unplaced(ModelRc::new(VecModel::from(unplaced)));
    let names = setup.layout_names();
    let at = names
        .iter()
        .position(|n| n == setup.layout_name())
        .unwrap_or(0) as i32;
    s.set_layouts(ModelRc::new(VecModel::from(
        names
            .into_iter()
            .map(Into::into)
            .collect::<Vec<slint::SharedString>>(),
    )));
    s.set_layout_index(at);
    let canvases = setup.canvases_of("");
    let rects = setup.canvas_rects("");
    let placing = setup.placing("");
    s.set_canvases(ModelRc::new(VecModel::from(
        canvases
            .iter()
            .zip(&rects)
            .zip(&placing)
            .zip(&reach)
            .map(|((((id, name), (_, [x, y, w, h])), p), reach)| SpaceView {
                inset: *reach,
                id: i32::from(*id),
                name: name.as_str().into(),
                x: *x,
                y: *y,
                w: *w,
                h: *h,
                tx: p.tile[0].round() as i32,
                ty: p.tile[1].round() as i32,
                tw: p.tile[2].round() as i32,
                th: p.tile[3].round() as i32,
                params: setup
                    .spaces()
                    .iter()
                    .find(|sp| sp.id == *id)
                    .and_then(|sp| sp.effect)
                    .map_or_else(ModelRc::default, |e| param_views(&e)),
                effect: setup
                    .spaces()
                    .iter()
                    .find(|sp| sp.id == *id)
                    .and_then(|sp| sp.effect)
                    .map_or(0, |e| {
                        Kind::ALL
                            .iter()
                            .position(|k| *k == e.kind)
                            .map_or(0, |i| i as i32 + 1)
                    }),
            })
            .collect::<Vec<_>>(),
    )));
    // the box around every canvas, for the Arrange view
    let (x0, y0) = rects.iter().fold((f32::MAX, f32::MAX), |(a, b), (_, r)| {
        (a.min(r[0]), b.min(r[1]))
    });
    let (x1, y1) = rects.iter().fold((f32::MIN, f32::MIN), |(a, b), (_, r)| {
        (a.max(r[0] + r[2]), b.max(r[1] + r[3]))
    });
    s.set_world_x(x0);
    s.set_world_y(y0);
    s.set_world_w(x1 - x0);
    s.set_world_h(y1 - y0);
    s.set_canvas_names(ModelRc::new(VecModel::from(
        canvases
            .iter()
            .map(|c| c.1.as_str().into())
            .collect::<Vec<slint::SharedString>>(),
    )));
    if s.get_canvas() >= canvases.len() as i32 {
        s.set_canvas(0);
    }
    s.set_space_effects(ModelRc::new(VecModel::from(
        std::iter::once(format!("Same as {}", canvases[0].1))
            .chain(Kind::ALL.iter().map(|k| k.name().to_string()))
            .map(Into::into)
            .collect::<Vec<slint::SharedString>>(),
    )));
    s.set_backups(ModelRc::new(VecModel::from(
        setup
            .backup
            .iter()
            .map(|b| b.name.as_str().into())
            .collect::<Vec<slint::SharedString>>(),
    )));
}

/// The layers drawn on canvas `id` of a layout, as that canvas's own: those on every canvas and
/// those on it alone.
pub fn on_canvas(layers: &[Layer], id: u16) -> Vec<Layer> {
    layers
        .iter()
        .filter(|l| l.space.is_none_or(|s| s == id))
        .map(|l| Layer { space: None, ..*l })
        .collect()
}

/// The running effect `e` as drawn: on every canvas of the layout in use, under the spaces'
/// own effects.
pub fn effect_layers(setup: &Setup, e: Effect) -> Vec<Layer> {
    setup
        .space_effects()
        .into_iter()
        .map(|(id, e)| Layer {
            space: Some(id),
            ..Layer::whole(e)
        })
        .chain([Layer::whole(e)])
        .collect()
}

/// The layout in use's canvases for the daemon.
pub fn spaces_command(setup: &Setup) -> shimmer_api::Command {
    shimmer_api::Command::Spaces {
        layout: String::new(),
        tiles: setup.tiles_of(""),
        effects: setup.space_effects(),
    }
}

/// The Scenes page's canvases for a scene's layout: the chips that show one, and a layer's
/// choices ("Every canvas", then each by name) with their ids and, by id, its choice.
pub fn show_scene_canvases(ui: &MainWindow, canvases: &[(u16, String)], rects: &[(u16, [f32; 4])]) {
    let g = ui.global::<SceneState>();
    g.set_canvas_ws(ModelRc::new(VecModel::from(
        rects.iter().map(|r| r.1[2]).collect::<Vec<_>>(),
    )));
    g.set_canvas_hs(ModelRc::new(VecModel::from(
        rects.iter().map(|r| r.1[3]).collect::<Vec<_>>(),
    )));
    let names: Vec<slint::SharedString> = canvases.iter().map(|c| c.1.as_str().into()).collect();
    let mut at = vec![
        0;
        canvases
            .iter()
            .map(|c| usize::from(c.0) + 1)
            .max()
            .unwrap_or(1)
    ];
    for (i, c) in canvases.iter().enumerate() {
        at[usize::from(c.0)] = i as i32 + 1;
    }
    g.set_layer_canvases(ModelRc::new(VecModel::from(
        std::iter::once("Every canvas".into())
            .chain(names.iter().cloned())
            .collect::<Vec<_>>(),
    )));
    g.set_canvas_names(ModelRc::new(VecModel::from(names)));
    g.set_canvas_ids(ModelRc::new(VecModel::from(
        canvases.iter().map(|c| i32::from(c.0)).collect::<Vec<_>>(),
    )));
    g.set_canvas_at(ModelRc::new(VecModel::from(at)));
    if g.get_canvas() >= canvases.len() as i32 {
        g.set_canvas(0);
    }
}

/// A layout backup's name: the layout and what replaced it when, as "Desk, before Auto-arrange
/// at 14:05".
pub fn backup_label(setup: &Setup, why: &str) -> String {
    let (_, minute, _) = shimmer_platform::local_time();
    format!("{}, before {why} at {}", setup.layout_name(), hhmm(minute))
}

/// The canvas as an image for the Layout page.
pub fn canvas_image(canvas: &Canvas) -> slint::Image {
    let mut buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(WIDTH as u32, HEIGHT as u32);
    for (out, &[r, g, b]) in buf.make_mut_slice().iter_mut().zip(canvas.px.iter()) {
        *out = slint::Rgb8Pixel { r, g, b };
    }
    slint::Image::from_rgb8(buf)
}

/// What the Setup check page reads: the state the window already has.
#[derive(Default)]
pub struct CheckInput {
    /// another lighting app running, by name; empty for none
    pub conflict: String,
    pub start_at_login: bool,
    pub ram_lighting: bool,
    pub pawnio: bool,
    /// the background program's memory rose over the last hour
    pub rising: bool,
    /// each device: name, on, held back (a risk or an experimental source not accepted), needs
    /// testing
    pub devices: Vec<(String, bool, bool, bool)>,
}

/// One line of the Setup check page.
#[derive(Debug, PartialEq)]
pub struct Check {
    /// 0 to fix, 1 worth a look, 2 fine
    pub level: u8,
    pub title: String,
    pub detail: String,
    /// the button: its label (empty for none), what it does (`Fix`) and the device it opens
    pub action: &'static str,
    pub fix: Fix,
}

/// What a Setup check button does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fix {
    None,
    CheckAgain,
    InstallPawnio,
    StartAtLogin,
    OpenDevice(usize),
    OpenPerformance,
}

/// The Setup check lines, the most important first.
pub fn setup_checks(i: &CheckInput) -> Vec<Check> {
    let line = |level, title: String, detail: &str, action, fix| Check {
        level,
        title,
        detail: detail.into(),
        action,
        fix,
    };
    let mut out = Vec::new();
    if i.conflict.is_empty() {
        out.push(line(
            2,
            "No other lighting app is running".into(),
            "Shimmer RGB is the only app sending colours to your devices.",
            "",
            Fix::None,
        ));
    } else {
        out.push(line(0, format!("{} is running", i.conflict), "Two apps sending to the same devices make colours flicker. Quit it, or turn off its lighting.", "Check again", Fix::CheckAgain));
    }
    if i.ram_lighting && !i.pawnio {
        out.push(line(0, "RAM lighting needs PawnIO".into(), "A signed driver that lets Shimmer RGB reach the memory bus; Windows asks for permission once.", "Install PawnIO", Fix::InstallPawnio));
    } else if i.ram_lighting {
        out.push(line(
            2,
            "PawnIO is installed".into(),
            "RAM lighting is available.",
            "",
            Fix::None,
        ));
    }
    match (i.start_at_login, i.ram_lighting) {
        (true, _) => out.push(line(
            2,
            "Starts at login with administrator rights".into(),
            "The lights come on with the colours you set last, without opening the window.",
            "",
            Fix::None,
        )),
        (false, true) => out.push(line(
            0,
            "RAM lighting needs Start at login".into(),
            "The memory bus is reached only by the background program started at login.",
            "Turn it on",
            Fix::StartAtLogin,
        )),
        (false, false) => out.push(line(
            1,
            "Does not start at login".into(),
            "The lights come on only when you open Shimmer RGB.",
            "Turn it on",
            Fix::StartAtLogin,
        )),
    }
    for (n, (name, on, held, untested)) in i.devices.iter().enumerate() {
        if *held {
            out.push(line(
                1,
                format!("{name} is held back"),
                "It starts off until you accept its risk on the Devices page.",
                "Open the device",
                Fix::OpenDevice(n),
            ));
        } else if *on && *untested {
            out.push(line(
                1,
                format!("{name} needs testing"),
                "Tell us if every LED lit the right colour.",
                "Open the device",
                Fix::OpenDevice(n),
            ));
        }
    }
    let lit = i.devices.iter().filter(|d| d.1 && !d.2).count();
    if lit > 0 {
        let off = i.devices.len() - lit;
        out.push(line(
            2,
            format!("{lit} device{} lit", if lit == 1 { "" } else { "s" }),
            &if off == 0 {
                "Every device found is on.".to_string()
            } else {
                format!("{off} turned off or held back.")
            },
            "",
            Fix::None,
        ));
    }
    if i.rising {
        out.push(line(
            1,
            "Memory is growing".into(),
            "The background program's memory rose over the last hour.",
            "Open Performance",
            Fix::OpenPerformance,
        ));
    }
    out.sort_by_key(|c| c.level);
    out
}

/// The window's background light: the average colour of the canvas's left, middle and right
/// thirds.
pub fn glow_colours(canvas: &Canvas) -> [slint::Color; 3] {
    let third = WIDTH / 3;
    std::array::from_fn(|i| {
        let mut sum = [0u32; 3];
        for row in canvas.px.chunks_exact(WIDTH) {
            for p in &row[i * third..(i + 1) * third] {
                for (s, &c) in sum.iter_mut().zip(p) {
                    *s += u32::from(c);
                }
            }
        }
        let n = (third * HEIGHT) as u32;
        let [r, g, b] = sum.map(|s| (s / n) as u8);
        slint::Color::from_rgb_u8(r, g, b)
    })
}

/// What the schedule shows now, with the line Home shows under it: the rule that holds, else the
/// period on; nothing while a change by hand holds them.
pub fn scheduled(
    s: &Schedule,
    active: Option<usize>,
    rule: Option<usize>,
    held_at: Option<u16>,
) -> Option<(&Lighting, String)> {
    if held_at.is_some() {
        return None;
    }
    if let Some(r) = rule.and_then(|i| s.rule.get(i)) {
        return Some((
            &r.lighting,
            format!("From a rule ({}) at {}%", when_text(&r.when), r.brightness),
        ));
    }
    let p = active.filter(|_| s.on).and_then(|i| s.period.get(i))?;
    Some((
        &p.lighting,
        format!("From the schedule: {} at {}%", p.name, p.brightness),
    ))
}

fn when_text(when: &When) -> String {
    match when {
        When::App(app) if app.is_empty() => "an app in front".to_string(),
        When::App(app) => format!("{app} in front"),
        When::Idle(minutes) => format!("no input for {minutes} min"),
        When::Locked => "PC locked".to_string(),
        When::Running(app) if app.is_empty() => "an app running".to_string(),
        When::Running(app) => format!("{app} running"),
        When::FullScreen => "a full-screen app".to_string(),
        When::Battery => "on battery".to_string(),
        When::Call => "microphone or camera in use".to_string(),
        When::Display(name) if name.is_empty() => "a display in use".to_string(),
        When::Display(name) => format!("{name} in use"),
    }
}

/// The place of a rule's condition in the page's list.
pub fn rule_kind(when: &When) -> i32 {
    match when {
        When::App(_) => 0,
        When::Running(_) => 1,
        When::FullScreen => 2,
        When::Idle(_) => 3,
        When::Locked => 4,
        When::Battery => 5,
        When::Call => 6,
        When::Display(_) => 7,
    }
}

/// Fills the Automation page: the rules, which one holds (`rule`), and the apps and displays to
/// pick from: those with a window open and those in use now (`present`, kept from the last time),
/// plus each rule's own.
pub fn show_rules(
    ui: &MainWindow,
    s: &Schedule,
    rule: Option<usize>,
    scenes: &Scenes,
    present: Option<[Vec<String>; 2]>,
) {
    let lightings = lighting_names(scenes);
    let g = ui.global::<AutomaticState>();
    g.set_paused(s.rules_paused);
    let [mut apps, mut displays] = present.unwrap_or_else(|| {
        [g.get_apps(), g.get_displays()].map(|l| l.iter().map(|a| a.to_string()).collect())
    });
    for r in &s.rule {
        let (list, own) = match &r.when {
            When::App(a) | When::Running(a) => (&mut apps, a),
            When::Display(d) => (&mut displays, d),
            _ => continue,
        };
        if !own.is_empty() && !list.iter().any(|b| b.eq_ignore_ascii_case(own)) {
            list.push(own.clone());
        }
    }
    let rules: Vec<RuleView> = s
        .rule
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let kind = rule_kind(&r.when);
            let (app, idle) = match &r.when {
                When::App(a) | When::Running(a) | When::Display(a) => (a.clone(), 10),
                When::Idle(m) => (String::new(), *m),
                _ => (String::new(), 10),
            };
            let mut title = when_text(&r.when);
            title[..1].make_ascii_uppercase();
            let lighting = lighting_index(&r.lighting, scenes);
            let shows = lightings
                .get(lighting as usize)
                .cloned()
                .unwrap_or_default();
            RuleView {
                title: title.into(),
                detail: if r.lighting == Lighting::Off {
                    shows.into()
                } else {
                    format!("{shows}, {}%", r.brightness).into()
                },
                kind,
                app_index: if kind == 7 { &displays } else { &apps }
                    .iter()
                    .position(|b| b.eq_ignore_ascii_case(&app))
                    .map_or(-1, |p| p as i32),
                app: app.into(),
                idle: idle.into(),
                lighting,
                brightness: r.brightness.into(),
                fade: fade_text(r.fade).into(),
                fade_minutes: fade_in_minutes(r.fade),
                on: r.on,
                holds: rule == Some(i),
            }
        })
        .collect();
    let names = |l: Vec<String>| -> ModelRc<slint::SharedString> {
        ModelRc::new(VecModel::from(
            l.into_iter().map(Into::into).collect::<Vec<_>>(),
        ))
    };
    g.set_apps(names(apps));
    g.set_displays(names(displays));
    g.set_rules(ModelRc::new(VecModel::from(rules)));
}

/// The layers the board draws now: the schedule's effect or scene while it shows one
/// (`scheduled`), otherwise `own`, what was set by hand.
pub fn layers_now(lighting: Option<&Lighting>, own: Vec<Layer>, scenes: &Scenes) -> Vec<Layer> {
    match lighting {
        Some(Lighting::Off) => Vec::new(),
        Some(Lighting::Effect(e)) => vec![Layer::whole(*e)],
        Some(Lighting::Scene(name)) => scenes
            .scene
            .iter()
            .find(|c| &c.name == name)
            .map_or(own, |c| c.layer.clone()),
        Some(Lighting::Own) | None => own,
    }
}

fn color([r, g, b]: [u8; 3]) -> slint::Color {
    slint::Color::from_rgb_u8(r, g, b)
}

thread_local! {
    /// The output each entry after the first of the Scenes page's target list stands for.
    static TARGETS: std::cell::RefCell<Vec<u8>> = std::cell::RefCell::new(vec![1, 2, 3]);
}

/// Names every output in the Scenes page's target list: the headers, then the network devices.
pub fn set_targets(ui: &MainWindow, setup: &mut Setup) {
    let numbers = setup.numbers();
    let mut names = vec![slint::SharedString::from("All devices")];
    names.extend(numbers.iter().map(|&n| {
        let name = &setup.header_mut(n).name;
        slint::SharedString::from(if name.is_empty() {
            format!("Output {n}")
        } else {
            name.clone()
        })
    }));
    ui.global::<SceneState>()
        .set_targets(ModelRc::new(VecModel::from(names)));
    TARGETS.set(numbers);
}

pub fn layer_view(l: &Layer) -> LayerView {
    let e = &l.effect;
    LayerView {
        kind: kind_index(e.kind),
        target: match l.target {
            Target::All => 0,
            Target::Header(n) => {
                TARGETS.with_borrow(|t| t.iter().position(|&x| x == n).map_or(0, |i| i as i32 + 1))
            }
        },
        blend: match l.blend {
            Blend::Normal => 0,
            Blend::Add => 1,
            Blend::Replace => 2,
            Blend::Lit => 3,
        },
        opacity: l.opacity.into(),
        visible: l.visible,
        follows: Follows::ALL
            .iter()
            .position(|&f| f == l.follows)
            .unwrap_or(0) as i32,
        area: l.area.is_some(),
        ax: l.area.map_or(0.0, |a| a[0]),
        ay: l.area.map_or(0.0, |a| a[1]),
        aw: l.area.map_or(0.0, |a| a[2]),
        ah: l.area.map_or(0.0, |a| a[3]),
        space: l.space.map_or(-1, i32::from),
        parts: ModelRc::new(VecModel::from(part_views(e))),
    }
}

/// The whole canvas as a box (x, y, width, height in canvas pixels).
pub const WHOLE: [f32; 4] = [0.0, 0.0, WIDTH as f32, HEIGHT as f32];

/// Where part `bit`'s switch sits among `e`'s settings.
fn part_index(e: &Effect, bit: u8) -> Option<usize> {
    e.params()
        .iter()
        .position(|p| matches!(*p, Param::Part { bit: b, .. } if b == bit))
}

/// The parts of `e`, the top one first, each with its first colour.
pub fn part_views(e: &Effect) -> Vec<PartView> {
    let params = e.params();
    let (order, count) = e.parts();
    order[..count]
        .iter()
        .rev()
        .filter_map(|&bit| {
            let index = part_index(e, bit)?;
            let Param::Part { label, .. } = params[index] else {
                return None;
            };
            let colour = params[index + 1..]
                .iter()
                .take_while(|p| !matches!(p, Param::Part { .. }))
                .find_map(|p| match *p {
                    Param::Colour(_) => Some(e.colour),
                    Param::Colour2(_) => Some(e.colour2),
                    Param::Tint { slot, .. } => Some(e.tint(slot)),
                    _ => None,
                })
                .unwrap_or(e.colour);
            let [x, y, w, h] = e.place(bit);
            Some(PartView {
                bit: bit.into(),
                index: index as i32,
                label: label.into(),
                colour: color(colour),
                on: e.part_on(bit),
                whole: [x, y, w, h] == WHOLE,
                x,
                y,
                w,
                h,
            })
        })
        .collect()
}

/// The settings of the thing chosen on the Scenes page: part `bit`'s own, or with none the
/// layer's (those outside its parts). Part switches and events are listed elsewhere.
pub fn detail_rows(e: &Effect, bit: Option<u8>) -> Vec<ParamView> {
    let rows = param_rows(e);
    let own = |r: &ParamView| ParamView {
        in_part: false,
        ..r.clone()
    };
    match bit.and_then(|b| part_index(e, b)) {
        Some(index) => rows
            .iter()
            .skip_while(|r| !(r.kind == 3 && r.index == index as i32))
            .skip(1)
            .take_while(|r| r.in_part)
            .map(own)
            .collect(),
        None => rows
            .iter()
            .filter(|r| r.kind < 3 && !r.in_part)
            .map(own)
            .collect(),
    }
}

/// Fills the Scenes page's panel for the chosen layer or part of `scene`: its settings and the
/// layer's game events.
pub fn show_details(ui: &MainWindow, scene: &Scene) {
    let g = ui.global::<SceneState>();
    let Some(l) = usize::try_from(g.get_layer())
        .ok()
        .and_then(|j| scene.layer.get(j))
    else {
        g.set_details(ModelRc::default());
        g.set_events(ParamView::default());
        return;
    };
    let bit = usize::try_from(g.get_part())
        .ok()
        .and_then(|k| part_views(&l.effect).get(k).map(|p| p.bit as u8));
    g.set_details(ModelRc::new(VecModel::from(detail_rows(&l.effect, bit))));
    g.set_events(event_row(&l.effect).unwrap_or_default());
}

/// Shows `fresh` in `rows` in place when it has as many rows (a slider being dragged keeps its
/// hold); false when the caller must list it anew.
pub fn refresh_rows(rows: &ModelRc<ParamView>, fresh: Vec<ParamView>) -> bool {
    if fresh.len() != rows.row_count() {
        return false;
    }
    for (i, r) in fresh.into_iter().enumerate() {
        if rows.row_data(i).as_ref() != Some(&r) {
            rows.set_row_data(i, r);
        }
    }
    true
}

/// The boxes of a scene's canvas from the lowest up: each layer from the bottom, every part of
/// its effect that is on (its slots marked), or its area. Things over the whole canvas go in the
/// second list, each with its place in rows along the top (`x` and `w` in pixels, `y` the row).
/// `picked` things are marked. Only layers drawn on canvas `shown` are there.
pub fn scene_boxes(scene: &Scene, picked: &[Item], shown: u16) -> (Vec<SceneBox>, Vec<SceneBox>) {
    let (mut boxes, mut pills) = (Vec::new(), Vec::new());
    for (j, l) in scene.layer.iter().enumerate().rev() {
        if l.space.is_some_and(|s| s != shown) {
            continue;
        }
        let e = &l.effect;
        let mut put = |item: Item, label: &str, colour, b: Option<[f32; 4]>, cells| {
            let (kind, bit) = match item {
                Item::Part(_, bit) => (1, bit.into()),
                _ => (0, 0),
            };
            let [x, y, w, h] = b.unwrap_or(WHOLE);
            let v = SceneBox {
                kind,
                a: j as i32,
                b: bit,
                label: label.into(),
                colour,
                x,
                y,
                w,
                h,
                picked: picked.contains(&item),
                cells: ModelRc::new(VecModel::from(cells)),
            };
            if b.is_some() {
                boxes.push(v)
            } else {
                pills.push(v)
            }
        };
        if e.kind.part_order().is_empty() {
            put(
                Item::Layer(j),
                e.kind.name(),
                color(e.colour),
                l.area,
                Vec::new(),
            );
            continue;
        }
        for p in part_views(e).iter().rev().filter(|p| p.on) {
            let bit = p.bit as u8;
            let (slots, ult) = e.slots(bit);
            let cells = slots
                .into_iter()
                .map(|(i, [x, y, w, h])| SceneCell {
                    x,
                    y,
                    w,
                    h,
                    label: if i + 1 == ult {
                        "Ult".into()
                    } else {
                        (i + 1).to_string().into()
                    },
                })
                .collect();
            let b = (!p.whole).then_some([p.x, p.y, p.w, p.h]);
            put(Item::Part(j, bit), &p.label, p.colour, b, cells);
        }
    }
    // widths from an estimate of the text (11 px, about 6.2 px a character), wrapping before
    // the narrowest canvas
    let (mut x, mut row) = (0.0, 0.0);
    for p in &mut pills {
        let w = (p.label.chars().count() + 8) as f32 * 6.2 + 18.0;
        if x > 0.0 && x + w > 560.0 {
            (x, row) = (0.0, row + 1.0);
        }
        (p.x, p.y, p.w) = (x, row, w);
        x += w + 4.0;
    }
    (boxes, pills)
}

/// Each placed component's extent on the canvas (x, y, width, height in canvas pixels), around
/// its LEDs, for boxes to snap to.
pub fn device_rects(setup: &mut Setup) -> Vec<[f32; 4]> {
    let mut out = Vec::new();
    for n in setup.numbers() {
        for c in &setup.header_mut(n).component {
            let Some(p) = c.place else { continue };
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for (x, y) in c.points(&p) {
                (lo, hi) = ([lo[0].min(x), lo[1].min(y)], [hi[0].max(x), hi[1].max(y)]);
            }
            if lo[0] <= hi[0] {
                out.push([lo[0], lo[1], hi[0] - lo[0], hi[1] - lo[1]]);
            }
        }
    }
    out
}

/// The setup with layout `name` in use (the one in use already for an empty or unknown name).
pub fn in_layout(setup: &Setup, name: &str) -> Setup {
    let mut s = setup.clone();
    if !name.is_empty() {
        s.switch_layout(name);
    }
    s
}

/// The thing a `SceneBox` (or a component, kind 2) stands for.
pub fn item_of(kind: i32, a: i32, b: i32) -> Item {
    let (a, b) = (a.max(0) as usize, b.max(0) as usize);
    match kind {
        0 => Item::Layer(a),
        1 => Item::Part(a, b as u8),
        _ => Item::Component(a as u8, b),
    }
}

/// Marks the picked things on the scene canvas in place (a box being pressed keeps its hold),
/// with their count and whether one of them is in a group of `scene`.
pub fn mark_picked(ui: &MainWindow, scene: &Scene, picked: &[Item]) {
    let g = ui.global::<SceneState>();
    for rows in [g.get_boxes(), g.get_pills()] {
        for i in 0..rows.row_count() {
            let Some(mut b) = rows.row_data(i) else {
                continue;
            };
            let on = picked.contains(&item_of(b.kind, b.a, b.b));
            if b.picked != on {
                b.picked = on;
                rows.set_row_data(i, b);
            }
        }
    }
    let marks: Vec<bool> = g
        .get_items()
        .iter()
        .map(|it| picked.contains(&item_of(2, it.header, it.index)))
        .collect();
    let rows = g.get_items_picked();
    if !refresh_bools(&rows, &marks) {
        g.set_items_picked(ModelRc::new(VecModel::from(marks)));
    }
    g.set_picked_count(picked.len() as i32);
    g.set_picked_grouped(
        picked
            .iter()
            .any(|i| scene.group.iter().any(|g| g.contains(i))),
    );
}

fn refresh_bools(rows: &ModelRc<bool>, fresh: &[bool]) -> bool {
    if rows.row_count() != fresh.len() {
        return false;
    }
    for (i, &v) in fresh.iter().enumerate() {
        if rows.row_data(i) != Some(v) {
            rows.set_row_data(i, v);
        }
    }
    true
}

/// Moves or resizes a thing of `scene`, a layer's area or a part's box: `to` gives its new box
/// from the old one (x, y, width, height in canvas pixels), kept on the canvas. A layer over the
/// whole canvas and components stay.
pub fn move_item(scene: &mut Scene, item: Item, to: impl Fn([f32; 4]) -> [f32; 4]) {
    match item {
        Item::Layer(j) => {
            if let Some(l) = scene.layer.get_mut(j).filter(|l| l.area.is_some()) {
                let [x, y, w, h] = to(l.area.unwrap_or(WHOLE));
                (l.area, l.space) = (area_from(true, x, y, w, h), None);
            }
        }
        Item::Part(j, bit) => {
            if let Some(l) = scene.layer.get_mut(j) {
                let [x, y, w, h] = to(l.effect.place(bit));
                let b = area_from(true, x, y, w, h).unwrap_or(WHOLE);
                if let Some(p) = l.effect.extra.places.get_mut(usize::from(bit)) {
                    *p = b.map(|v| v as u16);
                }
            }
        }
        Item::Component(..) => {}
    }
}

/// The move (`dx`, `dy`) cut short so that every box (x, y, width, height) stays on the canvas:
/// things moved together keep their places to each other.
pub fn kept_together(boxes: &[[f32; 4]], dx: f32, dy: f32) -> (f32, f32) {
    let cut = |d: f32, axis: usize, size: usize| {
        boxes.iter().fold(d, |d, b| {
            let room = (size as f32 - b[axis] - b[axis + 2]).max(0.0);
            d.clamp(-b[axis].max(0.0), room)
        })
    };
    (cut(dx, 0, WIDTH), cut(dy, 1, HEIGHT))
}

/// How far to shift a box (x, y, width, height) so its nearest edge lands on a device edge
/// within 4 pixels, across and down; a resize moves only the right and bottom edges.
pub fn snap(b: [f32; 4], devices: &[[f32; 4]], resize: bool) -> (f32, f32) {
    let nearest = |edges: &[f32], lines: &mut dyn Iterator<Item = f32>| {
        lines
            .flat_map(|l| edges.iter().map(move |&e| l - e))
            .filter(|d| d.abs() <= 4.0)
            .min_by(|a, b| a.abs().total_cmp(&b.abs()))
            .unwrap_or(0.0)
    };
    let [x, y, w, h] = b;
    let (xs, ys) = if resize {
        (vec![x + w], vec![y + h])
    } else {
        (vec![x, x + w], vec![y, y + h])
    };
    (
        nearest(&xs, &mut devices.iter().flat_map(|d| [d[0], d[0] + d[2]])),
        nearest(&ys, &mut devices.iter().flat_map(|d| [d[1], d[1] + d[3]])),
    )
}

/// The layer a row of the Scenes page shows; choosing another effect starts from its defaults.
pub fn layer_from(v: &LayerView, old: &Layer) -> Layer {
    let kind = Kind::ALL[v.kind.clamp(0, Kind::ALL.len() as i32 - 1) as usize];
    let effect = if kind != old.effect.kind {
        let d = kind.defaults();
        // on a layer, the background (or idle colour) of a reactive effect is black, so it is see-through
        let behind = matches!(
            kind,
            Kind::Typing
                | Kind::AudioPulse
                | Kind::ProcessorLoad
                | Kind::GraphicsLoad
                | Kind::GraphicsTemperature
        );
        if behind {
            Effect {
                colour2: [0; 3],
                ..d
            }
        } else {
            d
        }
    } else {
        old.effect
    };
    Layer {
        effect,
        target: TARGETS.with_borrow(|t| {
            usize::try_from(v.target - 1)
                .ok()
                .and_then(|i| t.get(i))
                .map_or(Target::All, |&n| Target::Header(n))
        }),
        blend: match [Blend::Normal, Blend::Add, Blend::Replace, Blend::Lit]
            [v.blend.clamp(0, 3) as usize]
        {
            // an effect that follows an input draws marks on black: only they show, over the layers under it
            _ if kind != old.effect.kind && kind.follows_input() => Blend::Lit,
            Blend::Lit if kind != old.effect.kind => Blend::Normal,
            b => b,
        },
        opacity: v.opacity.round().clamp(0.0, 100.0) as u8,
        visible: v.visible,
        follows: Follows::ALL[v.follows.clamp(0, Follows::ALL.len() as i32 - 1) as usize],
        // set on its own (`area_from`); an effect made of parts, newly chosen, places its parts instead
        area: old
            .area
            .filter(|_| kind == old.effect.kind || kind.part_order().is_empty()),
        space: old
            .space
            .filter(|_| kind == old.effect.kind || kind.part_order().is_empty()),
    }
}

/// Fills the Scenes page.
pub fn show_scenes(ui: &MainWindow, scenes: &Scenes) {
    let views: Vec<SceneView> = scenes
        .scene
        .iter()
        .map(|s| SceneView {
            name: s.name.clone().into(),
            layers: ModelRc::new(VecModel::from(
                s.layer.iter().map(layer_view).collect::<Vec<_>>(),
            )),
        })
        .collect();
    let g = ui.global::<SceneState>();
    g.set_scenes(ModelRc::new(VecModel::from(views)));
    let names: Vec<slint::SharedString> = scenes
        .scene
        .iter()
        .map(|s| s.name.as_str().into())
        .collect();
    g.set_names(ModelRc::new(VecModel::from(names)));
}

/// Shows the scenes' names as they are now without a new list, so what is chosen stays chosen.
pub fn name_scenes(ui: &MainWindow, scenes: &Scenes) {
    let g = ui.global::<SceneState>();
    let (rows, names) = (g.get_scenes(), g.get_names());
    for (i, s) in scenes.scene.iter().enumerate() {
        if let Some(mut row) = rows.row_data(i).filter(|r| r.name != s.name.as_str()) {
            row.name = s.name.as_str().into();
            rows.set_row_data(i, row);
        }
        if names.row_data(i).is_some_and(|n| n != s.name.as_str()) {
            names.set_row_data(i, s.name.as_str().into());
        }
    }
}

/// The old and the new name when one scene was renamed between two lists.
pub fn renamed(before: &[Scene], after: &[Scene]) -> Option<(String, String)> {
    let has = |all: &[Scene], name: &str| all.iter().any(|s| s.name == name);
    let mut pairs = before.iter().zip(after);
    let (b, a) = pairs.find(|(b, a)| b.name != a.name)?;
    (before.len() == after.len() && !has(after, &b.name) && !has(before, &a.name))
        .then(|| (b.name.clone(), a.name.clone()))
}

/// `name`, or with a number after it when a scene has it: rules and periods find a scene by name.
pub fn free_name(all: &[Scene], name: &str) -> String {
    let numbered = (2..).map(|n| format!("{name} ({n})"));
    std::iter::once(name.to_string())
        .chain(numbered)
        .find(|n| all.iter().all(|s| s.name != *n))
        .unwrap_or_default()
}

fn lightings(s: &mut Schedule) -> impl Iterator<Item = &mut Lighting> {
    let periods = s.period.iter_mut().map(|p| &mut p.lighting);
    periods.chain(s.rule.iter_mut().map(|r| &mut r.lighting))
}

/// Whether a period or rule runs the scene `name`.
pub fn runs_scene(s: &Schedule, name: &str) -> bool {
    let periods = s.period.iter().map(|p| &p.lighting);
    periods
        .chain(s.rule.iter().map(|r| &r.lighting))
        .any(|l| matches!(l, Lighting::Scene(n) if n == name))
}

/// The periods and rules that run the scene `old` run it by its new name.
pub fn rename_in_schedule(s: &mut Schedule, old: &str, new: &str) {
    for l in lightings(s) {
        if matches!(l, Lighting::Scene(n) if n == old) {
            *l = Lighting::Scene(new.into());
        }
    }
}

/// Colours each LED of `items` (the Layout page's or a scene's) with what `colour` gives it (by
/// header or network device number and LED, from the first of that output).
pub fn colour_dots(items: &ModelRc<LayoutItem>, colour: impl Fn(i32, usize) -> Option<[u8; 3]>) {
    for item in items.iter().filter(|i| i.placed) {
        for dots in [&item.dots, &item.extra] {
            for k in 0..dots.row_count() {
                let Some(mut d) = dots.row_data(k) else {
                    continue;
                };
                let led = item.first as usize + d.led.max(0) as usize;
                let Some(c) = colour(item.header, led) else {
                    continue;
                };
                if d.colour != color(c) {
                    d.colour = color(c);
                    dots.set_row_data(k, d);
                }
            }
        }
    }
}

/// A header or network device number from the UI, within the range there can be.
pub fn header_number(n: i32) -> u8 {
    n.clamp(
        1,
        i32::from(shimmer_config::FIRST_USB + shimmer_config::MAX_USB) - 1,
    ) as u8
}

/// The row of header or network device `n` in the Devices list's model.
pub fn row_of(headers: &impl Model<Data = HeaderView>, n: u8) -> Option<usize> {
    (0..headers.row_count()).find(|&i| {
        headers
            .row_data(i)
            .is_some_and(|v| v.number == i32::from(n))
    })
}

/// Tells the Devices list how many network devices, Dynamic Lighting arrays and USB devices the
/// setup has (the OpenRGB zones are listed between the first two).
pub fn set_counts(ui: &MainWindow, setup: &Setup) {
    let count = |first: u8, max: u8| {
        setup
            .header
            .iter()
            .filter(|h| (first..first + max).contains(&h.number))
            .count() as i32
    };
    ui.set_network_count(count(
        shimmer_config::FIRST_NETWORK,
        shimmer_config::MAX_NETWORK,
    ));
    ui.set_lamps_count(count(
        shimmer_config::FIRST_LAMPS,
        shimmer_config::MAX_LAMPS,
    ));
    ui.set_usb_count(count(shimmer_config::FIRST_USB, shimmer_config::MAX_USB));
    ui.set_devices_found(
        setup
            .header
            .iter()
            .any(|h| h.number >= shimmer_config::FIRST_NETWORK && h.lit()),
    );
}

/// Where an output's packets come from, by rank (`HeaderSetup::source`): a USB output as its
/// data says; WLED and Dynamic Lighting arrays follow their makers' own protocol, OpenRGB zones
/// an established lighting app.
pub fn source(h: &shimmer_config::HeaderSetup) -> u8 {
    match h.source {
        0 if h.address.starts_with(shimmer_config::OPENRGB) => 2,
        0 if h.address.starts_with(shimmer_config::USB) => 2,
        0 => 1,
        s => s,
    }
}

/// Every header and network device, in the Devices list's order.
/// How many devices each Devices list filter shows: all, on, off, needs testing, held back.
pub fn device_counts(views: &[HeaderView]) -> [i32; 5] {
    let n = |f: &dyn Fn(&HeaderView) -> bool| views.iter().filter(|h| f(h)).count() as i32;
    [
        views.len() as i32,
        n(&|h| h.on),
        n(&|h| !h.on),
        n(&|h| h.untested),
        n(&|h| ((h.risk != "" || h.source >= 4) && !h.accepted) || h.problem != ""),
    ]
}

pub fn header_views(setup: &mut Setup, blinking: &[[u16; 3]]) -> Vec<HeaderView> {
    setup
        .numbers()
        .into_iter()
        .map(|n| header_view(setup, n, blinking))
        .collect()
}

/// `minute` (since midnight) as HH:MM.
pub fn hhmm(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

/// Where a time stands in the page's list: the clock, sunrise, sunset.
fn sun_kind(s: Option<shimmer_api::Sun>) -> i32 {
    s.map_or(0, |s| 1 + i32::from(s.set))
}

/// How far from the sun's time a period can start or end, in the words of the page's list; dragging
/// its edge on the week gives any other.
const SUN_OFFSETS: [i16; 7] = [-60, -30, -15, 0, 15, 30, 60];

/// "30 min before", "At the time", "1 h 10 min after".
fn offset_text(minutes: i16) -> String {
    let (h, m) = (minutes.unsigned_abs() / 60, minutes.unsigned_abs() % 60);
    let long = match (h, m) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    };
    match minutes {
        0 => "On time".into(),
        ..0 => format!("{long} before"),
        _ => format!("{long} after"),
    }
}

/// The offsets to choose from, with `s`'s own among them, and which it is.
fn sun_offsets(s: Option<shimmer_api::Sun>) -> (Vec<i16>, usize) {
    let own = s.map_or(0, |s| s.minutes);
    let mut all = SUN_OFFSETS.to_vec();
    let at = all.binary_search(&own).unwrap_or_else(|at| {
        all.insert(at, own);
        at
    });
    (all, at)
}

/// The minutes of choice `i` in the list shown for `s`.
pub fn sun_offset(s: Option<shimmer_api::Sun>, i: i32) -> i16 {
    (sun_offsets(s).0.get(i.max(0) as usize)).map_or(0, |m| *m)
}

/// The line under "Lighting now" for the next period of a schedule that is followed: its name
/// and when it starts, from `day` (0 Monday) and `minute` now; empty when there is none.
pub fn next_period(s: &Schedule, day: u8, minute: u16) -> String {
    const DAYS: [&str; 7] = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    let Some((i, d)) = s.next(day, minute).filter(|_| s.on) else {
        return String::new();
    };
    let p = &s.period[i];
    let when = match d {
        0 => String::new(),
        1 => "tomorrow ".to_string(),
        d => format!("{} ", DAYS[usize::from(day + d) % 7]),
    };
    format!("{} {when}at {}", p.name, hhmm(p.start))
}

/// HH:MM (or H:MM) to minutes since midnight, 24:00 allowed.
pub fn parse_hhmm(text: &str) -> Option<u16> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m): (u16, u16) = (h.parse().ok()?, m.parse().ok()?);
    (m < 60 && h * 60 + m <= 1440).then_some(h * 60 + m)
}

/// The Schedule page's lighting choice: 0 lights off, 1 own lighting, then the effects, then the
/// scenes in list order (a scene that no longer exists shows as own lighting, as it runs).
pub fn lighting_index(l: &Lighting, scenes: &Scenes) -> i32 {
    match l {
        Lighting::Off => 0,
        Lighting::Own => 1,
        Lighting::Effect(e) => 2 + kind_index(e.kind),
        Lighting::Scene(name) => scenes
            .scene
            .iter()
            .position(|s| &s.name == name)
            .map_or(1, |i| 2 + Kind::ALL.len() as i32 + i as i32),
    }
}

/// The names of the lighting choices, in `lighting_index` order.
pub fn lighting_names(scenes: &Scenes) -> Vec<String> {
    let fixed = ["Lights off".to_string(), "My own lighting".to_string()].into_iter();
    fixed
        .chain(Kind::ALL.iter().map(|k| format!("Effect: {}", k.name())))
        .chain(scenes.scene.iter().map(|s| format!("Scene: {}", s.name)))
        .collect()
}

pub fn lighting_from(i: i32, scenes: &Scenes) -> Lighting {
    let scene = (i - 2 - Kind::ALL.len() as i32).max(0) as usize;
    match i {
        0 => Lighting::Off,
        1 => Lighting::Own,
        i if i < 2 + Kind::ALL.len() as i32 => {
            Lighting::Effect(Kind::ALL[(i - 2) as usize].defaults())
        }
        _ => scenes
            .scene
            .get(scene)
            .map_or(Lighting::Own, |s| Lighting::Scene(s.name.clone())),
    }
}

/// Fills the Schedule page: the periods, which one is on, and the hold banner.
pub fn show_schedule(
    ui: &MainWindow,
    s: &Schedule,
    active: Option<usize>,
    rule: Option<usize>,
    held_at: Option<u16>,
    scenes: &Scenes,
) {
    // one swatch colour per lighting choice, so the same lighting looks the same across the week
    const SWATCH: [u32; 10] = [
        0x4A525A, 0x3E78B2, 0xFF3B3B, 0xFF7A2F, 0x3B6BFF, 0x22D3EE, 0xFFB020, 0xA855F7, 0xC8CCFF,
        0x2BD96B,
    ];
    let offsets = |s| {
        let words = sun_offsets(s).0.into_iter().map(|m| offset_text(m).into());
        ModelRc::new(VecModel::from(words.collect::<Vec<slint::SharedString>>()))
    };
    let periods: Vec<PeriodView> = s
        .period
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let lighting = lighting_index(&p.lighting, scenes);
            let label = if p.lighting == Lighting::Off {
                "Off".to_string()
            } else {
                format!("{} · {}%", p.name, p.brightness)
            };
            PeriodView {
                name: p.name.clone().into(),
                days: ModelRc::new(VecModel::from(p.days.to_vec())),
                start: p.start.into(),
                end: p.end.into(),
                from: hhmm(p.start).into(),
                to: hhmm(p.end).into(),
                start_sun: sun_kind(p.start_sun),
                start_offset: sun_offsets(p.start_sun).1 as i32,
                start_offsets: offsets(p.start_sun),
                end_sun: sun_kind(p.end_sun),
                end_offset: sun_offsets(p.end_sun).1 as i32,
                end_offsets: offsets(p.end_sun),
                lighting,
                brightness: p.brightness.into(),
                fade: fade_text(p.fade_seconds()).into(),
                fade_minutes: fade_in_minutes(p.fade_seconds()),
                overlaps: overlapping(s, i)
                    .map_or_else(String::new, |j| s.period[j].name.clone())
                    .into(),
                label: label.into(),
                colour: slint::Color::from_argb_encoded(
                    0xFF00_0000 | SWATCH[lighting as usize % SWATCH.len()],
                ),
            }
        })
        .collect();
    let g = ui.global::<ScheduleState>();
    g.set_periods(ModelRc::new(VecModel::from(periods)));
    let names = lighting_names(scenes);
    g.set_lightings(ModelRc::new(VecModel::from(
        names
            .into_iter()
            .map(slint::SharedString::from)
            .collect::<Vec<_>>(),
    )));
    show_rules(ui, s, rule, scenes, None);
    g.set_on(s.on);
    g.set_hold_until_back(s.hold_until_back);
    g.set_active(active.map_or(-1, |i| i as i32));
    g.set_held(held_at.is_some());
    if let Some(at) = held_at {
        g.set_held_title(format!("Paused by your change at {}", hhmm(at)).into());
        let detail = match active.and_then(|i| s.period.get(i)) {
            Some(p) if !s.hold_until_back => format!(
                "{} is on hold until {}; the next period starts on time.",
                p.name,
                hhmm(p.end)
            ),
            _ => "The schedule is on hold until you go back to it.".to_string(),
        };
        g.set_held_detail(detail.into());
    }
    let (day, minute, _) = shimmer_platform::local_time();
    g.set_today(day.into());
    g.set_now(minute.into());
}

/// Each effect's first frame with its default settings at half size, as its Effects tile shows
/// it; none for effects that follow an input or start (nearly) dark, whose tiles keep their
/// drawn look.
pub fn effect_thumbs() -> Vec<slint::Image> {
    let (mut canvas, mut picture) = (Canvas::default(), Canvas::default());
    Kind::ALL
        .iter()
        .map(|k| {
            if k.follows_input() {
                return slint::Image::default();
            }
            shimmer_scenes::draw(
                &[Layer::whole(k.defaults())],
                0.0,
                &shimmer_canvas::Samples::new([]),
                1,
                &mut canvas,
                &mut [],
                &mut [],
                Some(&mut picture),
            );
            // under one pixel in fifty lit: too dark to tell the effect by
            let lit = picture
                .px
                .iter()
                .filter(|p| p.iter().map(|&c| u16::from(c)).sum::<u16>() > 60);
            if lit.count() < picture.px.len() / 50 {
                return slint::Image::default();
            }
            let (w, h) = (WIDTH / 2, HEIGHT / 2);
            let mut buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(w as u32, h as u32);
            for (i, out) in buf.make_mut_slice().iter_mut().enumerate() {
                let [r, g, b] = picture.px[(i / w * 2) * WIDTH + i % w * 2];
                *out = slint::Rgb8Pixel { r, g, b };
            }
            slint::Image::from_rgb8(buf)
        })
        .collect()
}

/// `c` as `#RRGGBB`.
pub fn hex(c: slint::Color) -> String {
    format!("#{:02X}{:02X}{:02X}", c.red(), c.green(), c.blue())
}

/// The colour a typed `#RRGGBB` or `#RGB` code names (the `#` optional), or `old`.
pub fn parse_hex(text: &str, old: slint::Color) -> slint::Color {
    let t = text.trim().trim_start_matches('#');
    let t = match t.len() {
        3 => t.chars().flat_map(|c| [c, c]).collect(),
        _ => t.to_string(),
    };
    match u32::from_str_radix(&t, 16) {
        Ok(v) if t.len() == 6 => {
            slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
        }
        _ => old,
    }
}

/// Lets the colour wheel turn colours into hex codes and back.
pub fn colour_text(ui: &MainWindow) {
    let g = ui.global::<ColourText>();
    g.on_hex(|c| hex(c).into());
    g.on_parse(|t, old| parse_hex(&t, old));
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_renamed_scene_is_found_and_a_taken_name_gets_a_number() {
        let list = |names: &[&str]| -> Vec<shimmer_api::Scene> {
            let scene = |n: &&str| shimmer_api::Scene {
                name: n.to_string(),
                ..Default::default()
            };
            names.iter().map(scene).collect()
        };
        let renamed = |a: &[&str], b: &[&str]| super::renamed(&list(a), &list(b));
        assert_eq!(
            renamed(&["A", "B"], &["A", "TV"]),
            Some(("B".into(), "TV".into()))
        );
        assert_eq!(renamed(&["A", "B"], &["A", "B"]), None);
        assert_eq!(renamed(&["A", "B"], &["B"]), None, "a scene deleted");
        assert_eq!(renamed(&["A", "B"], &["B", "A"]), None, "only moved");
        let all = list(&["TV", "TV (2)"]);
        assert_eq!(super::free_name(&all, "TV"), "TV (3)");
        assert_eq!(super::free_name(&all, "Desk"), "Desk");
    }

    #[test]
    fn an_output_of_a_device_is_titled_by_its_part() {
        use super::titled;
        let name = "Gigabyte RGB Fusion motherboard, header 1";
        let part = |a: &str| titled(name, a);
        assert_eq!(
            part("usb:048D:5711:1"),
            ("Header 1".into(), "Gigabyte RGB Fusion motherboard".into())
        );
        assert_eq!(part("usb:048D:5711:board"), (name.into(), String::new()));
        assert_eq!(part("192.168.1.20"), (name.into(), String::new()));
        assert_eq!(
            titled("Razer BlackWidow", "usb:1532:0203"),
            ("Razer BlackWidow".into(), String::new())
        );
        assert_eq!(
            titled("Zone 1 (Board (B850))", "openrgb:Board (B850)/Zone 1"),
            ("Zone 1".into(), "Board (B850)".into())
        );
    }

    #[test]
    fn a_canvas_draws_the_layers_on_every_canvas_and_its_own() {
        use super::{Layer, on_canvas};
        let every = Layer::whole(shimmer_api::Kind::Fire.defaults());
        let desk = Layer {
            space: Some(2),
            ..every
        };
        assert_eq!(on_canvas(&[desk, every], 0), [every]);
        assert_eq!(
            on_canvas(&[desk, every], 2),
            [every, every],
            "as its own, no canvas"
        );
    }

    #[test]
    fn setup_check_puts_what_to_fix_first_and_counts_lit_devices() {
        use super::{CheckInput, Fix, setup_checks};
        let c = setup_checks(&CheckInput {
            conflict: "OpenRGB".into(),
            ram_lighting: true,
            devices: vec![
                ("Strip".into(), true, false, false),
                ("Keyboard".into(), true, false, true),
                ("Stick".into(), false, true, false),
            ],
            ..CheckInput::default()
        });
        let levels: Vec<u8> = c.iter().map(|c| c.level).collect();
        assert_eq!(levels, [0, 0, 0, 1, 1, 2], "{c:#?}");
        assert_eq!(c[0].title, "OpenRGB is running");
        assert_eq!(
            c[2].fix,
            Fix::StartAtLogin,
            "RAM lighting without Start at login is to fix"
        );
        assert_eq!(
            c[3].fix,
            Fix::OpenDevice(1),
            "the untested keyboard that is on"
        );
        assert_eq!(c[4].fix, Fix::OpenDevice(2), "the held back stick");
        assert_eq!(c[5].title, "2 devices lit");
    }
    #[test]
    fn hex_codes_round_trip_and_bad_ones_keep_the_colour() {
        let old = slint::Color::from_rgb_u8(1, 2, 3);
        let amber = super::parse_hex(" #ffb020 ", old);
        assert_eq!(super::hex(amber), "#FFB020");
        assert_eq!(super::hex(super::parse_hex("0F8", old)), "#00FF88");
        for bad in ["", "#12345", "GGGGGG", "#1234567"] {
            assert_eq!(super::parse_hex(bad, old), old, "{bad:?}");
        }
    }

    #[test]
    fn home_names_the_rule_over_the_period_unless_held() {
        use shimmer_api::{Lighting, Period, Rule, Schedule, When};
        let period = Period {
            name: "Evening".into(),
            days: [true; 7],
            start: 0,
            end: 1440,
            brightness: 60,
            fade: 0,
            fade_minutes: 0,
            start_sun: None,
            end_sun: None,
            lighting: Lighting::Own,
        };
        let rule = Rule {
            on: true,
            when: When::App("Game.exe".into()),
            lighting: Lighting::Off,
            brightness: 80,
            fade: 0,
        };
        let s = Schedule {
            on: true,
            hold_until_back: false,
            rules_paused: false,
            period: vec![period],
            rule: vec![rule],
        };
        assert_eq!(
            super::scheduled(&s, Some(0), Some(0), None),
            Some((
                &Lighting::Off,
                "From a rule (Game.exe in front) at 80%".to_string()
            ))
        );
        assert_eq!(
            super::scheduled(&s, Some(0), None, None),
            Some((
                &Lighting::Own,
                "From the schedule: Evening at 60%".to_string()
            ))
        );
        assert_eq!(
            super::scheduled(&s, Some(0), Some(0), Some(600)),
            None,
            "held by hand"
        );
        assert_eq!(
            super::scheduled(
                &Schedule {
                    on: false,
                    ..s.clone()
                },
                Some(0),
                Some(0),
                None
            )
            .map(|(l, _)| l),
            Some(&Lighting::Off),
            "rules work with the periods off"
        );
    }

    // the pages list the effects by index into Kind::ALL, so their lists must match it in order
    #[test]
    fn the_pages_list_every_effect_in_order() {
        let names: Vec<_> = shimmer_api::Kind::ALL.iter().map(|k| k.name()).collect();
        let scenes = format!("[\"{}\"]", names.join("\", \""));
        assert!(
            include_str!("../../../ui/screens/scenes.slint").contains(&scenes),
            "scenes.slint"
        );
        let tiles: Vec<_> = include_str!("../../../ui/screens/effects.slint")
            .split("{ name: \"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap())
            .collect();
        assert_eq!(tiles, names, "effects.slint");
    }

    #[test]
    fn effects_are_found_by_name_chip_and_favourite() {
        use shimmer_api::Kind;
        let at = |k| super::kind_index(k);
        assert_eq!(super::shown_tiles("", 0, &[]).len(), Kind::ALL.len());
        assert_eq!(
            super::shown_tiles(" AUDIO ", 0, &[]),
            [at(Kind::AudioPulse), at(Kind::AudioSpectrum)]
        );
        assert_eq!(
            super::shown_tiles("", 5, &[]),
            [
                at(Kind::CounterStrike),
                at(Kind::Dota2),
                at(Kind::League),
                at(Kind::Forza),
                at(Kind::RocketLeague),
                at(Kind::FlightSim)
            ]
        );
        assert_eq!(super::shown_tiles("", 4, &[]), [at(Kind::Screen)]);
        assert_eq!(
            super::shown_tiles("", 1, &[Kind::Fire, Kind::Comet]),
            [at(Kind::Fire), at(Kind::Comet)]
        );
        assert_eq!(
            super::shown_tiles("wave", 3, &[]),
            Vec::<i32>::new(),
            "Rainbow wave is ambient"
        );
    }

    #[test]
    fn reads_and_writes_times() {
        assert_eq!(super::parse_hhmm("7:05"), Some(425));
        assert_eq!(super::parse_hhmm(" 24:00 "), Some(1440));
        assert_eq!(
            (
                super::parse_hhmm("24:01"),
                super::parse_hhmm("12:60"),
                super::parse_hhmm("noon")
            ),
            (None, None, None)
        );
        assert_eq!(super::hhmm(425), "07:05");
    }

    #[test]
    fn a_part_turned_off_hides_its_settings_and_values_stay_in_range() {
        use shimmer_api::Kind;
        let mut e = Kind::Dota2.defaults();
        let all = super::param_rows(&e).len();
        let mana = |e: &shimmer_api::Effect| {
            super::param_rows(e)
                .iter()
                .position(|r| r.label == "Mana" && r.kind == 3)
                .unwrap() as i32
        };
        let at = super::param_rows(&e)[mana(&e) as usize].index;
        super::set_param(&mut e, at, 0.0, Default::default());
        assert!(!e.part_on(1));
        assert_eq!(
            super::param_rows(&e).len(),
            all - 3,
            "its colours and fill hidden"
        );
        super::set_param(&mut e, at, 1.0, Default::default());
        assert_eq!(e.extra.parts_off, 0);
        let mut spiral = Kind::Spiral.defaults();
        super::set_param(&mut spiral, 2, 40.0, Default::default());
        super::set_param(&mut spiral, 3, 7.0, Default::default());
        assert_eq!(
            (spiral.number(0), spiral.number(1)),
            (8, 1),
            "arms 1 to 8, two ways to turn"
        );
    }

    #[test]
    fn an_input_effect_on_a_layer_shows_only_its_lit_parts() {
        use shimmer_api::{Blend, Kind, Layer};
        let old = Layer::whole(Kind::Fire.defaults());
        let to = |kind, from: &Layer| {
            super::layer_from(
                &super::LayerView {
                    kind: super::kind_index(kind),
                    ..super::layer_view(from)
                },
                from,
            )
        };
        let typing = to(Kind::Typing, &old);
        assert_eq!(
            (typing.blend, typing.effect.colour2),
            (Blend::Lit, [0; 3]),
            "its background black: all see-through"
        );
        assert_eq!(
            to(Kind::Plasma, &typing).blend,
            Blend::Normal,
            "back to covering for an ambient effect"
        );
        assert_eq!(
            to(
                Kind::Plasma,
                &Layer {
                    blend: Blend::Add,
                    ..old
                }
            )
            .blend,
            Blend::Add,
            "a chosen blend stays"
        );
        let bass = Layer {
            follows: shimmer_api::Follows::Bass,
            ..old
        };
        assert_eq!(
            super::layer_from(&super::layer_view(&bass), &bass),
            bass,
            "what the opacity follows goes both ways"
        );
    }

    #[test]
    fn parts_move_in_their_boxes_and_snap_to_devices() {
        use super::{Item, Kind, Layer, Scene, move_item, part_views, snap};
        let mut s = Scene {
            layer: vec![Layer::whole(Kind::Dota2.defaults())],
            ..Default::default()
        };
        // Health starts in its own band; moved and pushed past the edge, it stays on the canvas
        let health = Item::Part(0, 0);
        move_item(&mut s, health, |[x, y, w, h]| [x + 500.0, y + 20.0, w, h]);
        assert_eq!(s.layer[0].effect.place(0), [0.0, 20.0, 320.0, 75.0]);
        // the panel: Dota 2 keeps every setting in a part; Items has two colours and its fill
        // direction; Fire's settings are all the layer's
        let dota = &s.layer[0].effect;
        assert!(super::detail_rows(dota, None).is_empty());
        let items = super::detail_rows(dota, Some(3));
        assert_eq!(items.iter().map(|r| r.kind).collect::<Vec<_>>(), [1, 1, 2]);
        assert_eq!(items[2].label, "Fill direction");
        let fire = Kind::Fire.defaults();
        assert_eq!(super::detail_rows(&fire, None).len(), fire.params().len());
        let parts = part_views(&s.layer[0].effect);
        assert_eq!(parts.len(), 12);
        assert_eq!(parts[0].label, "Match result", "the top part first");
        assert!(parts.iter().any(|p| p.label == "Health" && !p.whole));
        // a whole-canvas layer has no box to move
        let mut plain = Scene {
            layer: vec![Layer::whole(Kind::Fire.defaults())],
            ..Default::default()
        };
        move_item(&mut plain, Item::Layer(0), |_| [1.0, 1.0, 50.0, 50.0]);
        assert_eq!(plain.layer[0].area, None);
        // an edge 3 pixels from a device edge lands on it; 6 away it stays
        let device = [[100.0, 40.0, 60.0, 30.0]];
        assert_eq!(snap([97.0, 0.0, 20.0, 20.0], &device, false), (3.0, 0.0));
        assert_eq!(snap([94.0, 0.0, 20.0, 20.0], &device, false), (0.0, 0.0));
        assert_eq!(snap([0.0, 0.0, 158.0, 69.0], &device, true), (2.0, 1.0));
        // a time dragged off the sun stays in its list
        let sun = |minutes| Some(shimmer_api::Sun { set: true, minutes });
        assert_eq!(super::sun_offsets(sun(-30)).1, 1);
        assert_eq!(super::sun_offsets(sun(-42)).1, 1);
        assert_eq!(super::sun_offset(sun(-42), 1), -42);
        assert_eq!(
            [-42, 0, 60, 70].map(super::offset_text),
            ["42 min before", "On time", "1 h after", "1 h 10 min after"]
        );
        // two boxes moved together stop where the first meets an edge
        let two = [[20.0, 30.0, 127.0, 80.0], [150.0, 50.0, 160.0, 100.0]];
        assert_eq!(super::kept_together(&two, 20.0, 60.0), (10.0, 50.0));
        assert_eq!(super::kept_together(&two, -50.0, -10.0), (-20.0, -10.0));
        assert_eq!(super::kept_together(&[], 5.0, 5.0), (5.0, 5.0));
    }

    #[test]
    fn an_area_stays_on_the_canvas() {
        assert_eq!(
            super::area_from(false, 1.0, 2.0, 3.0, 4.0),
            None,
            "the whole canvas"
        );
        assert_eq!(
            super::area_from(true, 300.0, -5.0, 100.4, 2.0),
            Some([220.0, 0.0, 100.0, 8.0])
        );
        assert_eq!(
            super::area_from(true, f32::NAN, 10.0, 999.0, 999.0),
            Some([0.0, 0.0, 320.0, 200.0])
        );
    }
    #[test]
    fn reads_and_writes_fades() {
        assert_eq!(
            [0, 45, 120, 150].map(|s| (super::fade_text(s), super::fade_in_minutes(s))),
            [
                ("0".into(), false),
                ("45".into(), false),
                ("2".into(), true),
                ("150".into(), false)
            ]
        );
        assert_eq!(
            (
                super::fade_from("2.5", true),
                super::fade_from(" 30 ", false),
                super::fade_from("-1", false),
                super::fade_from("x", true)
            ),
            (Some(150), Some(30), None, None)
        );
    }
}

/// A fade as the number shown beside its unit (`fade_in_minutes`).
pub fn fade_text(seconds: u32) -> String {
    (if fade_in_minutes(seconds) {
        seconds / 60
    } else {
        seconds
    })
    .to_string()
}

/// Whether a fade shows in minutes: whole minutes only.
pub fn fade_in_minutes(seconds: u32) -> bool {
    seconds >= 60 && seconds % 60 == 0
}

/// A fade typed as a number of seconds or minutes, at most a day; none when it is not a number.
pub fn fade_from(text: &str, minutes: bool) -> Option<u32> {
    let n: f32 = text
        .trim()
        .replace(',', ".")
        .parse()
        .ok()
        .filter(|n: &f32| n.is_finite() && *n >= 0.0)?;
    Some(((if minutes { n * 60.0 } else { n }).round() as u32).min(86_400))
}

/// Another period on at some minute of the week together with period `i`.
pub fn overlapping(s: &Schedule, i: usize) -> Option<usize> {
    let week = (0..7u8).flat_map(|d| (0..1440u16).map(move |m| (d, m)));
    week.filter(|&(d, m)| s.period[i].since(d, m).is_some())
        .find_map(|(d, m)| {
            (0..s.period.len()).find(|&j| j != i && s.period[j].since(d, m).is_some())
        })
}

/// Fills the Home page's resources and the navigation's memory line.
pub fn show_resources(
    ui: &MainWindow,
    mb: f32,
    growth: Option<f32>,
    cpu: f32,
    fps: f32,
    handles: u32,
) {
    ui.global::<Performance>()
        .set_handles(handles.to_string().into());
    let rising = growth.is_some_and(|g| g > 1.0); // the leak rule (docs/testing.md)
    ui.set_memory(format!("{mb:.1} MB").into());
    ui.set_memory_rising(rising);
    let s = ui.global::<HomeState>();
    s.set_memory(format!("{mb:.1} MB").into());
    s.set_cpu(format!("{cpu:.1}%").into());
    s.set_fps(format!("{fps:.0}/s").into());
    s.set_growth(
        growth
            .map_or_else(|| "measuring".into(), |g| format!("{g:+.1} MB/h"))
            .into(),
    );
    s.set_rising(rising);
}

/// The times each turn of the shuffle can last, in minutes, as the Home page lists them.
pub const SHUFFLE_TIMES: [u16; 5] = [5, 15, 30, 60, 24 * 60];

/// Fills the Shuffle card: its settings, and every scene and effect that can take a turn. An effect
/// that follows a game is left out: without its game it shows nothing.
pub fn show_shuffle(ui: &MainWindow, set: &Shuffle, scenes: &Scenes) {
    let scene = |s: &shimmer_api::Scene| ShuffleChoice {
        name: s.name.as_str().into(),
        scene: true,
        tile: 0,
        marked: set.scenes.contains(&s.name),
    };
    let own = shimmer_api::user_effect_loaded(&shimmer_api::user_effect(0));
    let tiles = ui.global::<EffectList>().get_tiles();
    let effects = Kind::ALL.iter().enumerate().filter_map(|(i, &k)| {
        let tile = tiles.row_data(i)?;
        (!tile.game && (k != Kind::User || own)).then(|| ShuffleChoice {
            name: tile.name,
            scene: false,
            tile: i as i32,
            marked: set.effects.contains(&k),
        })
    });
    let choices: Vec<_> = scenes.scene.iter().map(scene).chain(effects).collect();
    let g = ui.global::<ShuffleState>();
    g.set_count(choices.iter().filter(|c| c.marked).count() as i32);
    // the same rows are kept, so an open list stays where it was scrolled to
    let shown = g.get_choices();
    if shown.row_count() == choices.len() {
        for (i, c) in choices.into_iter().enumerate() {
            if shown.row_data(i).as_ref() != Some(&c) {
                shown.set_row_data(i, c);
            }
        }
    } else {
        g.set_choices(ModelRc::new(VecModel::from(choices)));
    }
    g.set_on(set.on);
    let every = SHUFFLE_TIMES.iter().position(|&t| t == set.every);
    g.set_every(every.unwrap_or(2) as i32);
    g.set_order((!set.random).into());
}

/// Marks a scene or effect to take a turn, or takes the mark away.
pub fn mark_turn(set: &mut Shuffle, choice: &ShuffleChoice) {
    fn flip<T: PartialEq>(list: &mut Vec<T>, item: T) {
        match list.iter().position(|i| *i == item) {
            Some(i) => drop(list.remove(i)),
            None => list.push(item),
        }
    }
    match choice.scene {
        true => flip(&mut set.scenes, choice.name.to_string()),
        false => flip(&mut set.effects, Kind::ALL[choice.tile as usize]),
    }
}

/// Fills the Home page's "Now" line: what the schedule shows (`scheduled`), else what was set by
/// hand (`effect`, or the scene named `running`), and whether a change by hand holds the schedule.
pub fn show_now(
    ui: &MainWindow,
    scheduled: Option<(&Lighting, String)>,
    held: bool,
    effect: Option<Effect>,
    running: Option<&str>,
    scenes: &Scenes,
) {
    let own = match (running, effect) {
        (Some(name), _) => name.to_string(),
        (None, Some(e)) => e.kind.name().to_string(),
        (None, None) => "Your colours".to_string(),
    };
    let (now, detail) = match scheduled {
        Some((lighting, detail)) => {
            let what = match lighting {
                Lighting::Off => "Lights off".to_string(),
                Lighting::Own => own,
                Lighting::Effect(e) => e.kind.name().to_string(),
                Lighting::Scene(name) if scenes.scene.iter().any(|c| &c.name == name) => {
                    name.clone()
                }
                Lighting::Scene(_) => own,
            };
            (what, detail)
        }
        None if held => (own, "Set by hand; the schedule is paused".to_string()),
        None => (own, String::new()),
    };
    let h = ui.global::<HomeState>();
    h.set_now(now.into());
    h.set_now_detail(detail.into());
}

fn status_index(s: &FoundStatus) -> i32 {
    match s {
        FoundStatus::Controlled => 0,
        FoundStatus::Known(_) => 1,
        FoundStatus::DynamicLighting => 2,
        FoundStatus::Unknown => 3,
    }
}

/// Fills Devices, Other devices: the groups that have a device, in the daemon's order.
pub fn show_found(ui: &MainWindow, found: &[Found]) {
    let groups: Vec<FoundGroup> = (0..4)
        .filter_map(|g| {
            let devices: Vec<FoundView> = found
                .iter()
                .filter(|f| status_index(&f.status) == g)
                .map(|f| {
                    let family = match &f.status {
                        FoundStatus::Known(family) => family.as_str(),
                        _ => "",
                    };
                    let detail = [
                        f.kind.as_str(),
                        family,
                        &format!("{:04X}:{:04X}", f.vid, f.pid),
                    ]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                    FoundView {
                        name: f.name.clone().into(),
                        detail: detail.into(),
                    }
                })
                .collect();
            (!devices.is_empty()).then(|| FoundGroup {
                status: g,
                devices: ModelRc::new(VecModel::from(devices)),
            })
        })
        .collect();
    let s = ui.global::<FoundState>();
    s.set_groups(ModelRc::new(VecModel::from(groups)));
    s.set_total(found.len() as i32);
    s.set_scanned(true);
}

/// The problem report the About section copies: the version, Windows, how the window runs, the
/// devices found, and the last lines of the log and of the crash record. The user's profile folder
/// and account name are replaced, so the report names no one.
pub fn problem_report(head: &[(&str, String)], devices: &str, log: &str, crash: &str) -> String {
    let tail = |text: &str, n: usize| {
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(n)..].join("\n")
    };
    let mut out = String::from("Shimmer RGB problem report\n");
    for (name, value) in head {
        out += &format!("{name}: {value}\n");
    }
    out += &format!(
        "\n{}\n\nLog, last lines:\n{}\n",
        devices.trim(),
        tail(log, 80)
    );
    if !crash.trim().is_empty() {
        out += &format!("\nCrash record, last lines:\n{}\n", tail(crash, 20));
    }
    anonymous(
        &out,
        std::env::var("USERPROFILE").ok().as_deref(),
        std::env::var("USERNAME").ok().as_deref(),
    )
}

/// `text` with the profile folder `profile` written as %USERPROFILE% and the account name
/// `user` (as a whole word) as <user>; letters compare in either case.
pub fn anonymous(text: &str, profile: Option<&str>, user: Option<&str>) -> String {
    let swap = |text: &str, what: &str, with: &str, word: bool| {
        if what.len() < 2 {
            return text.to_string();
        }
        let alnum = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while let Some(c) = text[i..].chars().next() {
            let here = text
                .get(i..i + what.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(what))
                && !(word
                    && (alnum(text[..i].chars().next_back())
                        || alnum(text[i + what.len()..].chars().next())));
            if here {
                out += with;
                i += what.len();
            } else {
                out.push(c);
                i += c.len_utf8();
            }
        }
        out
    };
    let text = swap(text, profile.unwrap_or(""), "%USERPROFILE%", false);
    swap(&text, user.unwrap_or(""), "<user>", true)
}

/// The device report: what was found, with IDs and HID usages, as plain text to attach to a
/// request for support. Nothing in it identifies one unit (no serial numbers or paths).
pub fn device_report(version: &str, found: &[Found]) -> String {
    let mut out = format!(
        "Shimmer RGB device report\nShimmer RGB version: {version}\nDevices: {}\n",
        found.len()
    );
    for f in found {
        let status = match &f.status {
            FoundStatus::Controlled => "controlled".to_string(),
            FoundStatus::Known(family) => format!("in the device list ({family})"),
            FoundStatus::DynamicLighting => "Windows Dynamic Lighting".to_string(),
            FoundStatus::Unknown => "not in the device list".to_string(),
        };
        let usages: Vec<String> = f
            .usages
            .iter()
            .map(|[p, u]| format!("{p:04X}:{u:04X}"))
            .collect();
        out += &format!(
            "\n{}\n  USB ID: {:04X}:{:04X}\n  Kind: {}\n  Status: {status}\n  HID usages (page:usage): {}\n",
            f.name,
            f.vid,
            f.pid,
            if f.kind.is_empty() {
                "unknown"
            } else {
                &f.kind
            },
            usages.join(", ")
        );
    }
    out
}

/// The results a report from the Devices page can give, by kind: 0 it works, 1 some LEDs are
/// wrong, 2 the lights do not change, 3 it stopped answering, 4 something else. Each is one of
/// the answers the device report form lists, except 3, which has a form of its own.
const RESULTS: [&str; 5] = [
    "Works fully",
    "Works, but some LEDs are wrong",
    "Lights do not change",
    "Stopped answering",
    "Something else went wrong",
];

/// A device report's fields, in the order the Devices page shows them: device, USB ID, the model
/// it is driven as (when several share its ID), its marks, the result, and the versions.
/// The device and address a report names. A light on the network goes by its maker: its name and
/// address are the user's own.
fn reported(h: &HeaderView) -> (String, String) {
    match (
        h.network && !(h.usb || h.lamps || h.openrgb),
        h.maker.as_str(),
    ) {
        (false, _) => (h.name.to_string(), h.address.to_string()),
        (true, "") => ("WLED light".into(), "network".into()),
        (true, maker) => (format!("{maker} light"), "network".into()),
    }
}

fn report_fields(
    h: &HeaderView,
    kind: i32,
    version: &str,
    windows: &str,
) -> Vec<(&'static str, String)> {
    let mut marks = Vec::new();
    if h.untested {
        marks.push("Needs testing (flask)");
    }
    if h.source >= 4 {
        marks.push("Experimental (orange or red dot)");
    }
    if !h.risk.is_empty() {
        marks.push("Warning triangle");
    }
    if marks.is_empty() {
        marks.push("No mark");
    }
    let (device, address) = reported(h);
    let mut fields = vec![
        ("Device", device),
        (if h.usb { "USB ID" } else { "Address" }, address),
    ];
    if h.models.row_count() > 1 {
        let model = h.models.row_data(h.model as usize).unwrap_or_default();
        fields.push(("Model", model.to_string()));
    }
    fields.push(("Marked", marks.join(", ")));
    fields.push(("Result", RESULTS[kind.clamp(0, 4) as usize].into()));
    fields.push(("Shimmer RGB", version.into()));
    fields.push(("Windows", windows.into()));
    fields
}

/// A device report as plain text, one field a line: what the Devices page shows before it is
/// sent, and what Copy text copies.
pub fn report_text(h: &HeaderView, kind: i32, version: &str, windows: &str) -> String {
    report_fields(h, kind, version, windows)
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The link that opens the device report form on GitHub with `report_text`'s fields filled in;
/// a device that stopped answering gets the device problem form.
pub fn report_link(h: &HeaderView, kind: i32, version: &str, windows: &str) -> String {
    let fields = report_fields(h, kind, version, windows);
    let get = |k: &str| {
        fields
            .iter()
            .find(|f| f.0 == k)
            .map_or("", |f| f.1.as_str())
    };
    let model = match get("Model") {
        "" => String::new(),
        m => format!("Driven as: {m}\n"),
    };
    let windows = format!("Windows: {}\n", get("Windows"));
    let (device, ids) = reported(h);
    let mut query = if kind == 3 {
        vec![
            ("template", "3-device-stopped-working.yml".to_string()),
            ("title", format!("Device problem: {device}")),
            ("what", format!("{model}{windows}")),
        ]
    } else {
        vec![
            ("template", "1-device-report.yml".to_string()),
            ("title", format!("Device report: {device}")),
            ("mark", get("Marked").into()),
            ("result", get("Result").into()),
            ("details", format!("{model}{windows}")),
        ]
    };
    query.push(("device", device.clone()));
    query.push(("ids", ids));
    query.push(("version", version.into()));
    let query: Vec<String> = query
        .iter()
        .map(|(k, v)| format!("{k}={}", encode(v)))
        .collect();
    format!("{ISSUES}/new?{}", query.join("&"))
}

/// The issue form for a device Shimmer RGB does not know or lists wrongly.
pub fn request_link(version: &str, windows: &str) -> String {
    let more = format!("Shimmer RGB {version}, Windows {windows}");
    format!(
        "{ISSUES}/new?template=4-device-request.yml&more={}",
        encode(&more)
    )
}

const ISSUES: &str = "https://github.com/Armin-GS/shimmer-rgb/issues";

/// `s` percent-encoded for a link's query.
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The name `shimmer_platform::hotkey` knows for a key the window reports as `text`; none for a
/// modifier on its own or a key a hotkey cannot use.
pub fn key_name(text: &str) -> Option<String> {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return None;
    };
    let named = match c {
        'a'..='z' | 'A'..='Z' | '0'..='9' => return Some(c.to_ascii_uppercase().to_string()),
        '\u{F704}'..='\u{F71B}' => return Some(format!("F{}", c as u32 - 0xF703)),
        ' ' => "Space",
        '\u{7f}' => "Delete",
        '\u{F700}' => "Up",
        '\u{F701}' => "Down",
        '\u{F702}' => "Left",
        '\u{F703}' => "Right",
        '\u{F727}' => "Insert",
        '\u{F729}' => "Home",
        '\u{F72B}' => "End",
        '\u{F72C}' => "PageUp",
        '\u{F72D}' => "PageDown",
        '\u{F730}' => "Pause",
        _ => return None,
    };
    Some(named.into())
}

#[cfg(test)]
mod key_tests {
    #[test]
    fn keys_get_the_names_hotkeys_use() {
        assert_eq!(super::key_name("l").as_deref(), Some("L"));
        assert_eq!(super::key_name("\u{F70F}").as_deref(), Some("F12"));
        assert_eq!(super::key_name("\u{F72C}").as_deref(), Some("PageUp"));
        assert_eq!(super::key_name("\u{11}"), None, "Ctrl alone");
        assert_eq!(super::key_name("!"), None);
        assert!(
            shimmer_platform::hotkey(&format!(
                "Ctrl+Alt+{}",
                super::key_name("\u{F701}").unwrap()
            ))
            .is_some()
        );
    }
}

/// The games on the Inputs page, in its row order.
pub const INPUT_GAMES: [Kind; 6] = [
    Kind::CounterStrike,
    Kind::Dota2,
    Kind::League,
    Kind::Forza,
    Kind::RocketLeague,
    Kind::FlightSim,
];

/// Fills the Inputs page with what the inputs give now and which of them run (`source` bits).
pub fn show_inputs(ui: &MainWindow, i: &shimmer_api::Inputs, running: u8) {
    let g = ui.global::<InputsState>();
    g.set_running(running.into());
    g.set_audio(ModelRc::new(VecModel::from(i.audio[..4].to_vec()))); // level, bass, middle, treble
    g.set_load(i.load);
    g.set_graphics_load(i.graphics_load);
    // four pixels a cell each way, as smooth as the effect draws it
    let picture = |at: fn(f32, f32) -> [f32; 3]| {
        let (w, h) = (shimmer_api::SCREEN.0 * 4, shimmer_api::SCREEN.1 * 4);
        let mut px = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(w as u32, h as u32);
        for (k, p) in px.make_mut_slice().iter_mut().enumerate() {
            let (x, y) = ((k % w) as f32 + 0.5, (k / w) as f32 + 0.5);
            let [r, g, b] = at(x / w as f32, y / h as f32).map(|v| v as u8);
            *p = slint::Rgb8Pixel { r, g, b };
        }
        slint::Image::from_rgb8(px) // all black when the grid is empty
    };
    if running & shimmer_api::source::SCREEN != 0 {
        g.set_screen(picture(shimmer_api::screen_at));
    }
    if running & shimmer_api::source::REMOTE != 0 {
        g.set_remote(picture(shimmer_api::remote_at));
    }
}

/// Marks the games on the Inputs page whose data arrives now.
pub fn show_receiving(ui: &MainWindow, games: &[Kind]) {
    let on: Vec<bool> = INPUT_GAMES.iter().map(|k| games.contains(k)).collect();
    ui.global::<InputsState>()
        .set_receiving(ModelRc::new(VecModel::from(on)));
}

/// Fills the Inputs page's output and display lists (the default and the main one first) and
/// the sensitivity; returns the ids behind each list's rows. A choice no longer plugged in keeps
/// a row of its own, so it stays chosen.
pub fn show_input_choices(
    ui: &MainWindow,
    outputs: &[(String, String)],
    displays: &[(String, String)],
    output: &str,
    display: &str,
    sensitivity: u8,
) -> [Vec<String>; 2] {
    let g = ui.global::<InputsState>();
    let list = |all: &[(String, String)], first: &str, chosen: &str, gone: &str| {
        let mut rows: Vec<(String, String)> = std::iter::once((String::new(), first.to_string()))
            .chain(all.iter().cloned())
            .collect();
        if rows.iter().all(|(id, _)| id != chosen) {
            rows.push((chosen.to_string(), gone.to_string()));
        }
        let at = rows.iter().position(|(id, _)| id == chosen).unwrap_or(0) as i32;
        let (ids, names): (Vec<String>, Vec<slint::SharedString>) =
            rows.into_iter().map(|(id, n)| (id, n.into())).unzip();
        (ids, ModelRc::new(VecModel::from(names)), at)
    };
    let (out_ids, names, at) = list(
        outputs,
        "Default output",
        output,
        "The chosen output (not plugged in)",
    );
    g.set_outputs(names);
    g.set_output(at);
    let (display_ids, names, at) = list(
        displays,
        "Main display",
        display,
        "The chosen display (not connected)",
    );
    g.set_displays(names);
    g.set_display(at);
    g.set_sensitivity(sensitivity.into());
    [out_ids, display_ids]
}

/// Marks the games on the Inputs page whose config file is written.
pub fn show_games_set_up(ui: &MainWindow, games: &[Kind]) {
    let on: Vec<bool> = INPUT_GAMES.iter().map(|k| games.contains(k)).collect();
    ui.global::<InputsState>()
        .set_set_up(ModelRc::new(VecModel::from(on)));
}

/// Seconds of frame counts Settings, Diagnostics keeps.
pub const DIAG_SECONDS: usize = 60;

/// Fills Settings, Diagnostics from each device's counts (drawn, shown, failed) a second, oldest
/// first, against `fps` frames a second for each device; a device keeps up when it shows what
/// was drawn for it (fewer frames are drawn while the lights stand still).
pub fn show_diagnostics(
    ui: &MainWindow,
    devices: &[(String, std::collections::VecDeque<[u32; 3]>)],
    fps: u32,
) {
    let g = ui.global::<DiagState>();
    let target = fps * devices.len() as u32;
    let share = |n: u32, of: u32| n as f32 / of.max(1) as f32;
    // seconds line up at the newest; a device with a shorter history adds nothing to older seconds
    let total: Vec<DiagSecond> = (0..DIAG_SECONDS)
        .map(|k| {
            let [mut shown, mut missed] = [0u32; 2];
            for (_, s) in devices {
                if let Some(c) = (s.len() + k)
                    .checked_sub(DIAG_SECONDS)
                    .and_then(|i| s.get(i))
                {
                    shown += c[1];
                    missed += c[0].saturating_sub(c[1]);
                }
            }
            DiagSecond {
                shown: share(shown, target),
                missed: share(missed, target),
            }
        })
        .collect();
    // each device by the name the Devices page gives it; its address when it has none there
    let headers = ui.get_headers();
    let shown_name = |address: &str| {
        let key = address.strip_prefix(shimmer_config::USB).unwrap_or(address);
        headers
            .iter()
            .find(|h| h.address.eq_ignore_ascii_case(key) && !h.name.is_empty())
            .map_or_else(|| address.into(), |h| h.name.clone())
    };
    let rows: Vec<DiagRow> = devices
        .iter()
        .map(|(name, s)| {
            let [drawn, shown, failed] = s.back().copied().unwrap_or_default();
            let state = if failed > 0 && shown == 0 {
                2
            } else if shown * 10 < drawn * 9 {
                1
            } else {
                0
            };
            DiagRow {
                name: shown_name(name),
                state,
                seconds: ModelRc::new(VecModel::from(
                    s.iter().map(|c| share(c[1], fps)).collect::<Vec<_>>(),
                )),
                shown: shown.to_string().into(),
                held: drawn.saturating_sub(shown + failed).to_string().into(),
                failed: failed.to_string().into(),
            }
        })
        .collect();
    g.set_target(if devices.is_empty() {
        "".into()
    } else {
        format!("target {fps} x {} = {target}", devices.len()).into()
    });
    g.set_total(ModelRc::new(VecModel::from(total)));
    g.set_rows(ModelRc::new(VecModel::from(rows)));
}

/// A layer's area from the Scenes page (x, y, width, height in canvas pixels), kept on the
/// canvas and at least 8 pixels each way; none for the whole canvas.
pub fn area_from(on: bool, x: f32, y: f32, w: f32, h: f32) -> Option<[f32; 4]> {
    use shimmer_canvas::{HEIGHT, WIDTH};
    let fit = |v: f32, low: f32, high: f32| {
        if v.is_finite() {
            v.round().clamp(low, high)
        } else {
            low
        }
    };
    let (w, h) = (fit(w, 8.0, WIDTH as f32), fit(h, 8.0, HEIGHT as f32));
    on.then(|| {
        [
            fit(x, 0.0, WIDTH as f32 - w),
            fit(y, 0.0, HEIGHT as f32 - h),
            w,
            h,
        ]
    })
}

#[cfg(test)]
mod report_tests {
    use super::*;

    fn keyboard() -> HeaderView {
        HeaderView {
            name: "Alienware AW510K".into(),
            address: "04F2:1830".into(),
            usb: true,
            untested: true,
            source: 2,
            models: slint::ModelRc::new(slint::VecModel::from(vec![
                "AW410K".into(),
                "AW510K".into(),
            ])),
            model: 1,
            ..Default::default()
        }
    }

    #[test]
    fn reports_fill_the_forms_with_what_the_page_shows() {
        let h = keyboard();
        let text = report_text(&h, 0, "0.1.0-beta.1", "11 (build 28000)");
        assert_eq!(
            text,
            "Device: Alienware AW510K\nUSB ID: 04F2:1830\nModel: AW510K\nMarked: Needs testing (flask)\nResult: Works fully\nShimmer RGB: 0.1.0-beta.1\nWindows: 11 (build 28000)"
        );
        let works = report_link(&h, 0, "0.1.0-beta.1", "11 (build 28000)");
        assert!(works.starts_with("https://github.com/Armin-GS/shimmer-rgb/issues/new?template=1-device-report.yml&title=Device%20report%3A%20Alienware%20AW510K&mark=Needs%20testing%20%28flask%29&result=Works%20fully&details=Driven%20as%3A%20AW510K%0AWindows%3A%2011%20%28build%2028000%29%0A&device="), "{works}");
        assert!(
            works.ends_with("&ids=04F2%3A1830&version=0.1.0-beta.1"),
            "{works}"
        );
        // a light on the network is named by its maker only
        let mut lamp = HeaderView {
            network: true,
            name: "My bedroom".into(),
            address: "hue:192.168.1.9/3".into(),
            maker: "Philips Hue".into(),
            ..Default::default()
        };
        for _ in 0..2 {
            let link = report_link(&lamp, 0, "v", "w");
            assert!(!link.contains("bedroom") && !link.contains("192"), "{link}");
            lamp.maker = "".into();
        }
        let stopped = report_link(&h, 3, "0.1.0-beta.1", "11");
        assert!(
            stopped.contains("template=3-device-stopped-working.yml&title=Device%20problem"),
            "{stopped}"
        );
        assert!(!stopped.contains("result="), "{stopped}");
        let mut risky = keyboard();
        risky.source = 4;
        risky.risk = "x".into();
        assert!(report_link(&risky, 1, "v", "w").contains("mark=Needs%20testing%20%28flask%29%2C%20Experimental%20%28orange%20or%20red%20dot%29%2C%20Warning%20triangle&result=Works%2C%20but%20some%20LEDs%20are%20wrong&"));
    }
}
