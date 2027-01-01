//! Renders the built pages to PNG files with demo data, without the daemon or any device, to
//! check layouts by eye: `cargo run -p shimmer-ui --example screens`. With `--features sim` it also
//! looks each page over (`common/audit.rs`) and prints what stands too close, overlaps or is out of
//! line. Each page is drawn at the
//! design size (1280 x 800) and at about the smallest window (1230 x 640), into `target/screens/`
//! (`-- soft light 3`: that theme and variant in colour 3, into `target/screens-soft-light-3/`).

slint::include_modules!();

#[cfg(feature = "sim")]
#[path = "common/audit.rs"]
mod audit;
#[path = "../src/font.rs"]
mod font;
#[path = "../src/matching.rs"]
#[allow(dead_code)]
mod matching;
#[path = "../src/themes.rs"]
#[allow(dead_code)]
mod themes;
#[path = "../src/views.rs"]
#[allow(dead_code)]
mod views;

use shimmer_config::{Component, Place, Setup};
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::rc::Rc;

struct Offscreen(Rc<MinimalSoftwareWindow>);

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

/// The known case of the demo's Risky memory stick.
const RISK: &str = "memory of this kind has failed to boot after lighting software moved its controller to another address. Shimmer RGB sends the documented sequence once per start, never after sleep.";

/// Outputs of the demo's Gigabyte board, by part and name, as `Setup::add_zones` takes them.
fn board(parts: &[(&str, &str)]) -> Vec<(String, String, u16, Vec<[f32; 2]>)> {
    parts
        .iter()
        .map(|(part, name)| {
            (
                format!("048D:5711:{part}"),
                format!("B850 AORUS ELITE WIFI7, {name}"),
                u16::from(part.starts_with('z')),
                Vec::new(),
            )
        })
        .collect()
}

fn fan(name: &str, place: Option<Place>) -> Component {
    Component {
        name: name.into(),
        kind: "Fan".into(),
        leds: 8,
        copies: 1,
        place,
        balance: Some([100, 85, 70]),
        gamma: Some(2.2),
        ..Default::default()
    }
}

/// The small desk the README pictures show: two fans and a pump on the board's headers, a desk
/// strip, a memory stick and a keyboard, all placed.
fn small_setup() -> Setup {
    let mut s = Setup::default();
    s.header_mut(1).component = vec![
        fan(
            "Front fan",
            Some(Place {
                x: 120.0,
                y: 200.0,
                rotation: 45.0,
                ..Place::CENTRE
            }),
        ),
        fan(
            "Rear fan",
            Some(Place {
                x: 480.0,
                y: 160.0,
                rotation: 20.0,
                scale_x: -1.4,
                scale_y: 0.8,
                shape: None,
            }),
        ),
    ];
    // the rear fan reads its LEDs' slices
    let rear = &mut s.header_mut(1).component[1];
    (rear.slices, rear.led_size) = (true, Some(4.0));
    // a pump placed LED by LED: a ring of 8 and one in the middle, which also lights a second spot
    let ring: Vec<[f32; 2]> = (0..8)
        .map(|i| shimmer_canvas::Shape::Ring.local(i, 8))
        .map(|(x, y)| [x * 0.6, y * 0.6])
        .collect();
    s.header_mut(3).component = vec![Component {
        name: "Pump".into(),
        kind: "Pump".into(),
        leds: 9,
        copies: 1,
        place: Some(Place {
            x: 560.0,
            y: 290.0,
            ..Place::CENTRE
        }),
        spots: ring.into_iter().chain([[0.0, 0.0]]).collect(),
        extra: vec![shimmer_config::Extra {
            led: 8,
            at: [0.0, 15.0],
        }],
        balance: None,
        order: Some("GRB".into()),
        gamma: Some(2.2),
        led_size: Some(24.0),
        ..Default::default()
    }];
    // a network device placed along the bottom of the desk
    let n = s.add_network().unwrap();
    (s.header_mut(n).name, s.header_mut(n).address) = ("Desk strip".into(), "192.168.1.20".into());
    s.header_mut(n).component[0].name = "Desk strip".into();
    s.header_mut(n).component[0].place = Some(Place {
        x: 320.0,
        y: 368.0,
        scale_x: 0.75,
        ..Place::CENTRE
    });
    // a desk lamp lit through OpenRGB (a light Shimmer RGB does not drive itself), top left
    s.add_zones(
        shimmer_config::OPENRGB,
        &[(
            "Hue Play/Light".into(),
            "Light (Philips Hue Play)".into(),
            1,
            Vec::new(),
        )],
    );
    let light = &mut s.header_mut(shimmer_config::FIRST_OPENRGB).component[0];
    (light.name, light.kind) = ("Light".into(), "Other".into());
    s.header_mut(shimmer_config::FIRST_OPENRGB).component[0].place = Some(Place {
        x: 80.0,
        y: 70.0,
        ..Place::CENTRE
    });
    // a keyboard lit through Windows Dynamic Lighting, its lamps on a 3 by 12 grid, top middle
    let keys: Vec<[f32; 2]> = (0..36)
        .map(|i| {
            [
                ((i % 12) as f32 - 5.5) * 19.0,
                ((i / 12) as f32 - 1.0) * 19.0,
            ]
        })
        .collect();
    s.add_zones(
        shimmer_config::LAMPS,
        &[("1532:0099".into(), "Desk keyboard".into(), 36, keys)],
    );
    s.header_mut(shimmer_config::FIRST_LAMPS).component[0].place = Some(Place {
        x: 280.0,
        y: 60.0,
        ..Place::CENTRE
    });
    // the Gigabyte board: its three ARGB headers take over outputs 1 to 3 above
    s.add_zones(
        shimmer_config::USB,
        &board(&[("1", "header 1"), ("2", "header 2"), ("3", "header 3")]),
    );
    s
}

/// The small desk with one device of each kind and state the Devices page shows, an unplaced fan
/// and a second saved layout.
fn demo_setup() -> Setup {
    let mut s = small_setup();
    s.header_mut(2).component = vec![fan("Top fan", None)];
    // a USB keyboard driven from a protocol file, turned on, not confirmed on the device yet
    let grid: Vec<[f32; 2]> = (0..132)
        .map(|i| {
            [
                ((i % 22) as f32 - 10.5) * 19.0,
                ((i / 22) as f32 - 2.5) * 19.0,
            ]
        })
        .collect();
    let usb = [(
        "1532:0241".to_string(),
        "Razer BlackWidow 2019".to_string(),
        132,
        grid,
    )];
    s.add_zones(shimmer_config::USB, &usb);
    s.set_untested(&["usb:1532:0241".into()]);
    let razer = s
        .header
        .iter_mut()
        .find(|h| h.address == "usb:1532:0241")
        .unwrap();
    razer.off = false;
    // a RAM stick in the Risky tier, its risk not accepted yet
    let stick = [(
        "0000:0001:stick1".to_string(),
        "G.Skill Trident Z5 RGB, stick 1".to_string(),
        8,
        Vec::new(),
    )];
    s.add_zones(shimmer_config::USB, &stick);
    s.set_risks(&[("usb:0000:0001:stick1".into(), RISK.into())]);
    // two single-colour zones of the board
    s.add_zones(
        shimmer_config::USB,
        &board(&[("zone3", "Chipset Accent"), ("zone5", "LED_C")]),
    );
    s.set_untested(&[
        "usb:1532:0241".into(),
        "usb:048D:5711:zone3".into(),
        "usb:048D:5711:zone5".into(),
    ]);
    // one zone driven like a similar device (experimental), not accepted yet
    s.set_sources(&[("usb:048D:5711:zone5".into(), 4)]);
    // writes to device memory: one known safe, one not
    s.set_saves(&[
        ("usb:1532:0241".into(), true),
        ("usb:048D:5711:zone5".into(), false),
    ]);
    // a Slash bar: no colour, one of its own settings sent from here
    let slash = [(
        "0B05:193B:slash".to_string(),
        "ASUS Slash lighting".to_string(),
        7,
        Vec::new(),
    )];
    s.add_zones(shimmer_config::USB, &slash);
    s.set_mono(&[("usb:0B05:193B:slash".into(), true)]);
    if let Some(h) = s
        .header
        .iter_mut()
        .find(|h| h.address == "usb:0B05:193B:slash")
    {
        h.kept.battery = Some(true);
    }
    // a second saved layout, so the picker has a choice
    s.new_layout();
    s.rename_layout("Travel");
    s.switch_layout("Desk");
    s
}

/// The small desk's strip and light with a TV backlight around them: its ends where the lights
/// stop, one gap and one overlap; on a canvas beside the desk's when `apart`.
fn tv_setup(apart: bool) -> Setup {
    use shimmer_config::backlight::{self, Backlight, Edge};
    let mut s = small_setup();
    s.header.retain(|h| {
        !h.address.starts_with(shimmer_config::LAMPS) && !h.address.starts_with(shimmer_config::USB)
    });
    for h in &mut s.header {
        for p in h
            .component
            .iter_mut()
            .filter(|c| c.name == "Light")
            .filter_map(|c| c.place.as_mut())
        {
            (p.x, p.y) = (450.0, 200.0);
        }
    }
    let n = s.add_network().unwrap();
    let tv = s.header_mut(n);
    (tv.name, tv.address) = ("Govee H6167".into(), "govee:192.168.1.30".into());
    let mut zones = Backlight::new(12, 1.6);
    let mut pull = |side, zone, end, to| zones.pull(Edge { side, zone, end }, to);
    pull(backlight::TOP, 0, 0, 0.09);
    pull(backlight::LEFT, 0, 0, 0.09);
    zones.mirror = false;
    zones.toggle(backlight::TOP, 1);
    zones.toggle(backlight::TOP, 3);
    zones.pull(
        Edge {
            side: backlight::TOP,
            zone: 3,
            end: 0,
        },
        0.64,
    );
    tv.component = vec![Component {
        name: "TV backlight".into(),
        kind: backlight::KIND.into(),
        leds: 12,
        copies: 1,
        place: Some(Place::CENTRE),
        backlight: Some(zones),
        ..Default::default()
    }];
    if apart {
        let tv_canvas = s.add_space();
        s.rename_space(tv_canvas, "TV");
        s.header_mut(n).component[0].space = tv_canvas;
        s.store_layout();
    }
    s
}

/// Lights every device of `setup` on the Layout page as the rainbow wave does.
fn light_all(ui: &MainWindow, setup: &mut Setup) {
    let layers = shimmer_scenes::on_tiles(
        &views::effect_layers(setup, shimmer_api::Kind::RainbowWave.defaults()),
        &setup.tiles_of(""),
    );
    let mut canvas = shimmer_canvas::Canvas::default();
    let placing = setup.placing("");
    let mut lit = std::collections::HashMap::new();
    for n in setup.numbers() {
        let h = setup.header_mut(n);
        let samples = shimmer_canvas::Samples::zoned(
            h.points(&placing).iter().map(|p| (p[0], p[1], 0.0)),
            &h.slices(&placing),
        );
        let mut out = vec![[0; 3]; samples.len()];
        let mut under = out.clone();
        let leds = out.len().max(1);
        shimmer_scenes::draw(
            &layers,
            2.0,
            &samples,
            leds,
            &mut canvas,
            &mut under,
            &mut out,
            None,
        );
        lit.insert(i32::from(n), out);
    }
    for items in [
        ui.global::<LayoutState>().get_items(),
        ui.global::<SceneState>().get_items(),
    ] {
        views::colour_dots(&items, |h, led| lit.get(&h)?.get(led).copied());
    }
}

/// `layers` drawn two seconds in, sampled at up to 32 LEDs on each header of `points`: the
/// canvas picture and the colours of those LEDs, header after header.
fn paint(layers: &[shimmer_api::Layer], points: &[Vec<[f32; 2]>]) -> (slint::Image, [[u8; 3]; 96]) {
    let (mut canvas, mut picture) = (
        shimmer_canvas::Canvas::default(),
        shimmer_canvas::Canvas::default(),
    );
    let (mut scratch, mut out) = ([[0; 3]; 96], [[0; 3]; 96]);
    shimmer_scenes::draw(
        layers,
        2.0,
        &shimmer_canvas::Samples::headers(points, &[], 32),
        32,
        &mut canvas,
        &mut scratch,
        &mut out,
        Some(&mut picture),
    );
    (views::canvas_image(&picture), out)
}

/// Shows `setup` on every page: the device list, the Layout page with the rainbow wave running
/// and the Scenes canvas with `scene`, their dots lit on the three ARGB headers (the board's
/// when it has taken them over). The Layout page shows `canvas`.
fn show_setup(ui: &MainWindow, setup: &mut Setup, scene: &shimmer_api::Scene, canvas: u16) {
    let headers = views::header_views(setup, &[]);
    ui.set_device_counts(views::device_counts(&headers).into());
    ui.set_headers(ModelRc::new(VecModel::from(headers)));
    views::set_targets(ui, setup);
    views::set_counts(ui, setup);
    views::show_layout(ui, setup);
    let board: Vec<u8> = (1..=3)
        .map(|p| {
            let address = format!("usb:048D:5711:{p}");
            setup
                .header
                .iter()
                .find(|h| h.address == address)
                .map_or(p, |h| h.number)
        })
        .collect();
    let points: Vec<_> = board
        .iter()
        .map(|&n| {
            let placing = setup.placing("");
            setup.header_mut(n).points(&placing)
        })
        .collect();
    let dots = |items: &ModelRc<LayoutItem>, out: &[[u8; 3]; 96]| {
        views::colour_dots(items, |h, led| {
            let i = board.iter().position(|&b| i32::from(b) == h)?;
            out.get(i * 32 + led).copied().filter(|_| led < 32)
        })
    };
    // the Layout page: every canvas on its tile; the Scenes page: `canvas`
    let _ = canvas;
    let rainbow = shimmer_scenes::on_tiles(
        &views::effect_layers(setup, shimmer_api::Kind::RainbowWave.defaults()),
        &setup.tiles_of(""),
    );
    let (picture, out) = paint(&rainbow, &points);
    let layout = ui.global::<LayoutState>();
    layout.set_preview(picture);
    dots(&layout.get_items(), &out);
    let scenes = ui.global::<SceneState>();
    scenes.set_items(ModelRc::new(VecModel::from(views::layout_items(setup))));
    let (picture, out) = paint(&scene.layer, &points);
    scenes.set_preview(picture);
    dots(&scenes.get_items(), &out);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Offscreen(window.clone())))
        .map_err(|e| format!("{e:?}"))?;
    shimmer_api::sample_when_idle(true);
    let ui = MainWindow::new()?;
    ui.set_font(font::centred().expect("the window's font").into());
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    views::colour_text(&ui);
    ui.global::<EffectState>()
        .set_thumbs(ModelRc::new(VecModel::from(views::effect_thumbs())));
    let (mut demo, mut small) = (demo_setup(), small_setup());
    // the README's Scenes picture: the small desk's fans, pump and strip
    let mut calm_desk = small_setup();
    calm_desk.header.retain(|h| {
        !h.address.starts_with(shimmer_config::LAMPS)
            && !h.address.starts_with(shimmer_config::OPENRGB)
    });
    ui.set_status("Ready".into());
    ui.set_memory("18.4 MB".into());
    ui.set_start_at_login(true);
    ui.set_ram_lighting(true);
    ui.set_spd_protection(3); // as an Intel board with the protection on reports it
    ui.global::<LayoutState>().set_previewing(true);
    assert_eq!(
        ui.global::<EffectList>().get_tiles().row_count(),
        shimmer_api::Kind::ALL.len(),
        "one Effects tile per effect"
    );
    let effects = ui.global::<EffectState>();
    views::show_effect(&effects, &shimmer_api::Kind::RainbowWave.defaults());
    effects.set_running(0);
    // Fire playing as under the mouse, on the plain Effects render
    let fire = [shimmer_api::Layer::whole(
        shimmer_api::Kind::Fire.defaults(),
    )];
    effects.set_live(paint(&fire, &[]).0);
    let p = |name: &str, days, start, end, brightness, lighting| shimmer_api::Period {
        name: name.into(),
        days,
        start,
        end,
        brightness,
        fade: 120,
        fade_minutes: 0,
        start_sun: None,
        end_sun: None,
        lighting,
    };
    let (wk, all) = ([true, true, true, true, true, false, false], [true; 7]);
    let schedule = shimmer_api::Schedule {
        on: true,
        hold_until_back: false,
        rules_paused: false,
        rule: vec![
            shimmer_api::Rule {
                on: true,
                when: shimmer_api::When::App("RocketLeague.exe".into()),
                lighting: shimmer_api::Lighting::Scene("Gaming".into()),
                brightness: 100,
                fade: 0,
            },
            shimmer_api::Rule {
                on: true,
                when: shimmer_api::When::Idle(10),
                lighting: shimmer_api::Lighting::Effect(shimmer_api::Kind::Breathing.defaults()),
                brightness: 30,
                fade: 120,
            },
            shimmer_api::Rule {
                on: false,
                when: shimmer_api::When::Locked,
                lighting: shimmer_api::Lighting::Off,
                brightness: 0,
                fade: 0,
            },
            shimmer_api::Rule {
                on: true,
                when: shimmer_api::When::Display("LG TV".into()),
                lighting: shimmer_api::Lighting::Effect(shimmer_api::Kind::Screen.defaults()),
                brightness: 100,
                fade: 2,
            },
        ],
        period: vec![
            p("Night", all, 23 * 60, 7 * 60, 0, shimmer_api::Lighting::Off),
            p(
                "Morning",
                wk,
                7 * 60,
                9 * 60,
                60,
                shimmer_api::Lighting::Own,
            ),
            p(
                "Focus",
                wk,
                9 * 60,
                18 * 60,
                40,
                shimmer_api::Lighting::Effect(shimmer_api::Kind::Breathing.defaults()),
            ),
            p(
                "Evening",
                all,
                18 * 60,
                23 * 60,
                80,
                shimmer_api::Lighting::Scene("Evening".into()),
            ),
        ],
    };
    let (rainbow, twinkle) = (
        shimmer_api::Kind::RainbowWave.defaults(),
        shimmer_api::Kind::Twinkle.defaults(),
    );
    // Dota 2 with only some parts on
    let dota_parts = |on: u16| {
        let mut e = shimmer_api::Kind::Dota2.defaults();
        e.extra.parts_off = 0xFF & !on;
        e
    };
    let gaming = shimmer_api::Scene {
        name: "Gaming".into(),
        layer: vec![
            shimmer_api::Layer::whole(dota_parts(1 | 1 << 2 | 1 << 3)),
            shimmer_api::Layer {
                target: shimmer_api::Target::Header(2),
                ..shimmer_api::Layer::whole(shimmer_api::Kind::Breathing.defaults())
            },
            shimmer_api::Layer {
                blend: shimmer_api::Blend::Add,
                opacity: 60,
                follows: shimmer_api::Follows::Bass,
                area: Some([24.0, 30.0, 150.0, 90.0]),
                ..shimmer_api::Layer::whole(twinkle)
            },
            shimmer_api::Layer::whole(rainbow),
        ],
        ..Default::default()
    };
    // twinkles that follow the bass over a rainbow wave
    let evening = shimmer_api::Scene {
        name: "Evening".into(),
        layer: vec![
            shimmer_api::Layer {
                blend: shimmer_api::Blend::Add,
                opacity: 60,
                follows: shimmer_api::Follows::Bass,
                ..shimmer_api::Layer::whole(twinkle)
            },
            shimmer_api::Layer::whole(rainbow),
        ],
        ..Default::default()
    };
    let scenes = shimmer_config::Scenes {
        scene: vec![gaming, evening],
    };
    views::show_scenes(&ui, &scenes);
    views::show_schedule(&ui, &schedule, Some(3), None, None, &scenes);
    // Wednesday 19:30, the moment every page shows
    ui.global::<ScheduleState>().set_today(2);
    ui.global::<ScheduleState>().set_now(19 * 60 + 30);
    ui.global::<ScheduleState>().set_selected(3);
    views::show_rules(
        &ui,
        &schedule,
        None,
        &scenes,
        Some([
            vec!["Discord.exe".into(), "explorer.exe".into()],
            vec!["DELL U2720Q".into(), "LG TV".into()],
        ]),
    );
    ui.global::<AutomaticState>().set_selected(0);
    // Diagnostics: a minute of frames, the mouse held back by its own pace, a network light failing
    let minute = |f: &dyn Fn(usize) -> [u32; 3]| {
        (0..views::DIAG_SECONDS)
            .map(f)
            .collect::<std::collections::VecDeque<_>>()
    };
    let devices = [
        ("Motherboard".to_string(), minute(&|_| [30, 30, 0])),
        (
            "Mouse".to_string(),
            minute(&|i| [30, 17 + (i % 5) as u32, 0]),
        ),
        (
            "192.168.1.40".to_string(),
            minute(&|i| if i > 40 { [30, 0, 30] } else { [30, 30, 0] }),
        ),
    ];
    views::show_diagnostics(&ui, &devices, 30);
    let scene_state = ui.global::<SceneState>();
    scene_state.set_running("Gaming".into());
    // the Gaming canvas with the Abilities part picked, or Evening with nothing picked; the scene
    // shown is listed first, as the scene box shows the first name until the window runs
    let show_scene = |calm: bool| {
        let mut shown = scenes.clone();
        let picked = if calm {
            shown.scene.swap(0, 1);
            Vec::new()
        } else {
            vec![shimmer_scenes::Item::Part(0, 2)]
        };
        views::show_scenes(&ui, &shown);
        let (boxes, pills) = views::scene_boxes(&shown.scene[0], &picked, 0);
        scene_state.set_selected(0);
        scene_state.set_boxes(ModelRc::new(VecModel::from(boxes)));
        scene_state.set_pills(ModelRc::new(VecModel::from(pills)));
        scene_state.set_picked_count(picked.len() as i32);
    };
    show_setup(&ui, &mut demo, &scenes.scene[0], 0);
    show_scene(false);
    // Home: an hour of steady memory, brightness and the running scene
    views::show_resources(&ui, 18.4, Some(0.0), 0.3, 30.0, 212);
    let keys: Vec<slint::SharedString> = ["Ctrl+Alt+L", "Ctrl+Alt+N", "", "", "F9"]
        .map(Into::into)
        .into();
    ui.global::<Shortcuts>()
        .set_keys(ModelRc::new(VecModel::from(keys)));
    // Devices, Other devices: one of each kind
    let found = |name: &str, kind: &str, vid, pid, status| shimmer_api::Found {
        name: name.into(),
        vid,
        pid,
        kind: kind.into(),
        status,
        usages: vec![[0xFF00, 1]],
    };
    use shimmer_api::FoundStatus::*;
    views::show_found(
        &ui,
        &[
            found(
                "Gigabyte RGB Fusion 2 USB",
                "motherboard",
                0x048D,
                0x5702,
                Controlled,
            ),
            found("ROG Omni receiver", "", 0x0B05, 0x1ACE, Controlled),
            found(
                "Example K70 keyboard",
                "keyboard",
                0x1B1C,
                0x1B13,
                Known("Example keyboard protocol".into()),
            ),
            found("Desk lamp", "", 0x045E, 0x0B00, DynamicLighting),
            found("USB device 1234:0002", "", 0x1234, 0x0002, Unknown),
        ],
    );
    ui.global::<HomeState>().set_brightness(80.0);
    views::show_shuffle(
        &ui,
        &shimmer_api::Shuffle {
            effects: vec![
                shimmer_api::Kind::Fire,
                shimmer_api::Kind::Aurora,
                shimmer_api::Kind::Plasma,
            ],
            scenes: vec!["Gaming".into(), "Evening".into()],
            ..Default::default()
        },
        &scenes,
    );

    // Wednesday 19:30, as on the Schedule page
    ui.global::<HomeState>()
        .set_next(views::next_period(&schedule, 2, 19 * 60 + 30).into());
    views::show_now(
        &ui,
        views::scheduled(&schedule, Some(3), None, None),
        false,
        None,
        Some("Gaming"),
        &scenes,
    );
    ui.set_problem("".into());
    ui.show()?;

    let names = |all: Vec<&str>| {
        let all: Vec<slint::SharedString> = all.into_iter().map(Into::into).collect();
        ModelRc::new(VecModel::from(all))
    };
    ui.set_looks(names(themes::LOOKS.to_vec()));
    ui.set_colours(names(themes::COLOURS.iter().map(|c| c.0).collect()));
    // `-- soft light 3`: every page in that theme and variant, in colour 3, in a folder of its own
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |word: &str| args.iter().any(|a| a == word);
    let (soft, light) = (has("soft"), has("light"));
    let theme: usize = args.iter().find_map(|a| a.parse().ok()).unwrap_or(0);
    let folder = ["screens".to_string()]
        .into_iter()
        .chain(args.clone())
        .collect::<Vec<_>>()
        .join("-");
    ui.set_look(soft.into());
    ui.set_colour_index(theme as i32);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(folder);
    std::fs::create_dir_all(&dir)?;
    // the small size is about the window's minimum (set by the widest page, Devices)
    let mut showing_small = false;
    let mut home_shown = false;
    let mut drawn = 0;
    for (w, h, tag) in [(1280, 800, "1280"), (1230, 640, "small")] {
        window.set_size(slint::PhysicalSize::new(w, h));
        for (page, name) in [
            (0, "home"),
            (1, "effects"),
            (2, "layout"),
            (2, "layout-selected"),
            (3, "scenes"),
            (3, "scenes-dota"),
            (4, "schedule"),
            (8, "automatic"),
            (8, "automatic-display"),
            (5, "devices"),
            (7, "settings"),
            (2, "led-editor"),
            (0, "first-run-1"),
            (0, "first-run-2"),
            (0, "first-run-3"),
            (0, "first-run-4"),
            (0, "close-note"),
            (5, "devices-board"),
            (5, "devices-models"),
            (5, "devices-experimental"),
            (0, "theme-3"),
            (0, "theme-4"),
            (0, "theme-7"),
            (1, "effects-screen"),
            (2, "layout-inches"),
            (6, "inputs"),
            (7, "setup"),
            (2, "layout-spaces"),
            (2, "backlight"),
            (2, "backlight-plain"),
            (2, "backlight-pick"),
            (2, "backlight-run"),
            (2, "backlight-carried"),
            (3, "scenes-backlight"),
            (5, "match-order"),
            (5, "match-white"),
            (5, "match-colour"),
            (5, "match-look"),
            (7, "settings-performance"),
            (7, "settings-updates"),
            (2, "led-editor-picked"),
            (5, "devices-other"),
            (7, "settings-ram"),
            (7, "settings-shortcuts"),
            (7, "settings-about"),
            (5, "devices-network"),
            (5, "devices-openrgb"),
            (5, "devices-lamps"),
            (5, "devices-risky"),
            (5, "devices-usb"),
            (5, "devices-slash"),
            (1, "effects-game"),
            (1, "effects-favourites"),
            (1, "effects-dota"),
            (1, "effects-dota-parts"),
            (1, "effects-league"),
            (1, "effects-forza"),
            (1, "effects-typing"),
            (1, "effects-audio"),
            (0, "home-dark"),
            (0, "home-shuffle"),
            (0, "home-tip"),
            (0, "readme-home"),
            (1, "readme-effects"),
            (2, "readme-layout"),
            (3, "readme-scenes"),
        ] {
            // `ONLY=layout`: the pages with that in their name
            if std::env::var("ONLY").is_ok_and(|o| !name.contains(&o)) {
                continue;
            }
            // the README pictures show the small desk, the other renders the full one
            let (file, name) = (name, name.strip_prefix("readme-").unwrap_or(name));
            if file.starts_with("readme-") != showing_small {
                showing_small = !showing_small;
                let setup = if showing_small { &mut small } else { &mut demo };
                show_setup(&ui, setup, &scenes.scene[usize::from(page == 0)], 0);
                home_shown = page == 0;
            }
            // Home runs the Evening scene the schedule holds (its twinkles follow the bass, so
            // sound is the input in use); the other pages run Gaming
            let home = page == 0;
            if home != home_shown {
                home_shown = home;
                let setup = if showing_small { &mut small } else { &mut demo };
                show_setup(&ui, setup, &scenes.scene[usize::from(home)], 0);
            }
            scene_state.set_running(if home { "Evening" } else { "Gaming" }.into());
            if home {
                ui.global::<InputsState>()
                    .set_running(shimmer_api::source::AUDIO.into());
            }
            let calm = file == "readme-scenes";
            if calm {
                show_setup(&ui, &mut calm_desk, &scenes.scene[1], 0);
            }
            show_scene(calm);
            // a Desk canvas beside the main one, with the desk keyboard and strip on it, shown
            // with its own effect; for this page alone
            let tv_before = ui.global::<LayoutState>().get_framed();
            if name == "layout-spaces" {
                let mut spaced = demo.clone();
                let desk = spaced.add_space();
                spaced.rename_space(desk, "Desk");
                spaced.rename_space(0, "Case");
                spaced.spaces_mut()[0].effect = Some(shimmer_api::Kind::Fire.defaults());
                for h in &mut spaced.header {
                    for c in &mut h.component {
                        if c.name.starts_with("Desk") || h.name.starts_with("Desk") {
                            c.space = desk;
                        }
                    }
                }
                // a long, low desk under the case
                spaced.set_canvas_rect(desk, [-120.0, 440.0, 880.0, 260.0], false);
                spaced.store_layout();
                show_setup(&ui, &mut spaced, &scenes.scene[0], desk);
                ui.global::<LayoutState>().set_canvas(1);
                ui.global::<LayoutState>().set_selected(-1);
            } else if tv_before || ui.global::<LayoutState>().get_canvases().row_count() > 1 {
                show_setup(&ui, &mut demo, &scenes.scene[0], 0);
                ui.global::<LayoutState>().set_canvas(0);
            }
            // a backlight matched to its screen, at one of the steps
            let step = name.strip_prefix("match-");
            if let Some(step) = step {
                let all = tv_setup(false).header;
                let c = (all.into_iter().flat_map(|h| h.component))
                    .find(|c| c.zones().is_some())
                    .unwrap();
                let mut m = matching::Matching::new((9, 0, 0), &c, 1.78, step == "look").unwrap();
                let on = match step {
                    "white" => 1,
                    "colour" => 3,
                    _ => 0,
                };
                (0..on).for_each(|_| assert!(m.next(0.0, 0.0)));
                m.draw(&ui);
                if on > 0 {
                    ui.global::<MatchState>().set_x(-0.24);
                    ui.global::<MatchState>().set_y(0.12);
                }
            }
            ui.global::<MatchState>().set_open(step.is_some());
            // a TV backlight around the desk's canvas, or on one of its own
            let tv = name.contains("backlight");
            if tv {
                let mut setup = tv_setup(name == "backlight-carried");
                show_setup(&ui, &mut setup, &scenes.scene[0], 0);
                light_all(&ui, &mut setup);
            }
            {
                let g = ui.global::<LayoutState>();
                let at = g.get_items().iter().position(|i| i.back.on);
                if tv || g.get_selected() == at.map_or(-2, |i| i as i32) {
                    g.set_selected(
                        at.filter(|_| name != "backlight-plain")
                            .map_or(-1, |i| i as i32),
                    );
                }
                slint::platform::update_timers_and_animations();
                (
                    g.set_back_side(1),
                    g.set_back_border(if name == "backlight" { 3 } else { -1 }),
                );
                g.set_back_picking(name == "backlight-pick");
                g.set_back_walk(if name == "backlight-run" { 4 } else { -1 });
                let carried = name == "backlight-carried";
                g.set_back_carried(if carried { "TV backlight" } else { "" }.into());
                (g.set_back_x(300.0), g.set_back_y(200.0));
            }
            // the LED editor opens over the Layout page, on the pump
            let editing = name.starts_with("led-editor");
            let picks = if name == "led-editor-picked" {
                vec![false, false, true, true, true, false, false, false]
            } else {
                Vec::new()
            };
            ui.global::<LayoutState>()
                .set_picked_count(picks.iter().filter(|&&p| p).count() as i32);
            ui.global::<LayoutState>()
                .set_picked(ModelRc::new(VecModel::from(picks)));
            ui.global::<LayoutState>().set_editing_leds(editing);
            if editing || name == "layout-selected" {
                let items = ui.global::<LayoutState>().get_items();
                let pump = items.iter().position(|i| i.name == "Pump").unwrap();
                ui.global::<LayoutState>().set_selected(pump as i32);
                ui.global::<LayoutState>().set_led(8);
            }
            // the Setup check of the devices listed, worked out on every page so the badge, the
            // Home card and the page agree
            {
                let devices = ui
                    .get_headers()
                    .iter()
                    .map(|h| {
                        let held = (h.risk != "" || h.source >= 4) && !h.accepted;
                        (h.name.to_string(), h.on, held, h.untested)
                    })
                    .collect();
                let checks = views::setup_checks(&views::CheckInput {
                    start_at_login: true,
                    ram_lighting: true,
                    pawnio: true,
                    devices,
                    ..Default::default()
                });
                let g = ui.global::<SetupState>();
                g.set_count(checks.iter().filter(|c| c.level < 2).count() as i32);
                g.set_checks(ModelRc::new(VecModel::from(
                    checks
                        .iter()
                        .map(|c| CheckLine {
                            level: i32::from(c.level),
                            title: c.title.as_str().into(),
                            detail: c.detail.as_str().into(),
                            action: c.action.into(),
                        })
                        .collect::<Vec<_>>(),
                )));
            }
            ui.set_page(page);
            // the first-run steps (the second with an app to close, the third after the scan) and the close note
            let step = name
                .strip_prefix("first-run-")
                .map_or(0, |s| s.parse::<i32>().unwrap());
            ui.set_first_run(step > 0);
            ui.set_first_run_step((step - 1).max(0));
            ui.set_conflict(if step == 2 {
                "SignalRGB".into()
            } else {
                "".into()
            });
            ui.set_scanned(step == 3);
            ui.set_close_note(name == "close-note");
            ui.set_device(match name {
                "devices-other" => 4,
                "devices-experimental" => 19,
                "devices-network" => 10,
                "devices-openrgb" => 11,
                "devices-lamps" => 12,
                "devices-usb" => 16,
                "devices-risky" => 17,
                "devices-slash" => 20,
                _ => 13,
            });
            ui.set_openrgb_state(2); // its light is lit, so OpenRGB answers
            ui.set_lamps_state(if name == "devices-lamps" { 1 } else { 2 });
            ui.global::<LayoutState>().set_can_undo(true);
            // the model list open on the board's first component, before a search
            let picker = ui.global::<ModelPicker>();
            picker.set_component(if name == "devices-models" { 0 } else { -1 });
            picker.set_total(shimmer_config::models().len() as i32);
            picker.set_models(slint::ModelRc::new(slint::VecModel::from(
                views::model_rows(""),
            )));
            let kind = match name {
                "effects-screen" => shimmer_api::Kind::Screen,
                "effects-game" => shimmer_api::Kind::CounterStrike,
                "effects-favourites" => shimmer_api::Kind::Plasma,
                "effects-dota" => shimmer_api::Kind::Dota2,
                "effects-league" => shimmer_api::Kind::League,
                "effects-forza" => shimmer_api::Kind::Forza,
                "effects-typing" => shimmer_api::Kind::Typing,
                "effects-audio" => shimmer_api::Kind::AudioPulse,
                _ => shimmer_api::Kind::RainbowWave,
            };
            ui.global::<EffectState>()
                .set_category(if name == "effects-favourites" { 1 } else { 0 });
            views::filter_effects(
                &ui.global::<EffectState>(),
                &[
                    shimmer_api::Kind::Fire,
                    shimmer_api::Kind::Plasma,
                    shimmer_api::Kind::Comet,
                ],
            );
            let shown = if name == "effects-dota-parts" {
                dota_parts(1 << 2 | 1 << 3)
            } else {
                kind.defaults()
            };
            views::show_effect(&ui.global::<EffectState>(), &shown);
            ui.global::<SceneState>().set_layer(match name {
                "scenes-dota" => 0,
                _ if calm => 0,
                _ => 2,
            });
            // Abilities, fifth of Dota 2's parts from the top
            ui.global::<SceneState>()
                .set_part(if name == "scenes-dota" { 4 } else { -1 });
            views::show_details(&ui, &scenes.scene[usize::from(calm)]);
            ui.global::<EffectState>()
                .set_running(views::kind_index(kind));
            ui.global::<EffectState>()
                .set_receiving(slint::ModelRc::new(slint::VecModel::from(
                    shimmer_api::Kind::ALL
                        .map(|k| name == "effects-game" && k == shimmer_api::Kind::CounterStrike)
                        .to_vec(),
                )));
            ui.global::<EffectState>()
                .set_live_for(if name == "effects" { 1 } else { -1 });
            ui.global::<Units>().set_inches(name == "layout-inches");
            // General settings with RAM lighting just turned on and PawnIO missing
            ui.global::<PawnState>()
                .set_state(i32::from(name == "settings"));
            // an update ready on the Updates section and on Settings in the navigation
            let u = ui.global::<UpdateState>();
            u.set_available(
                if name == "settings-updates" {
                    "0.1.0-beta.5"
                } else {
                    ""
                }
                .into(),
            );
            u.set_status("Version 0.1.0-beta.5 is out.".into());
            ui.set_ram_sheet(name == "settings-ram");
            ui.set_settings_section(match name {
                "setup" => 8,
                "settings-shortcuts" => 6,
                "settings-performance" => 4,
                "settings-updates" => 5,
                "settings-about" => 2,
                _ => 0,
            });
            if name == "inputs" {
                // audio and the sensors run; a sunset on the screen grid; Counter-Strike 2 set up and in a match
                let (w, h) = shimmer_api::SCREEN;
                let screen: Vec<u32> = (0..w * h)
                    .map(|p| {
                        if p / w < h / 2 {
                            0x1D_3F_8F + (p / w) as u32 * 0x02_03_05
                        } else {
                            0xE0_8A_3C - (p / w - h / 2) as u32 * 0x08_05_02
                        }
                    })
                    .collect();
                let inputs = shimmer_api::Inputs {
                    audio: std::array::from_fn(|i| {
                        [0.7, 0.9, 0.5, 0.3]
                            .get(i)
                            .copied()
                            .unwrap_or(0.9 - 0.05 * i as f32)
                    }),
                    load: 0.23,
                    graphics_load: 0.71,
                    remote: screen
                        .iter()
                        .map(|c: &u32| c.rotate_right(8) >> 8)
                        .collect(),
                    screen,
                    ..Default::default()
                };
                shimmer_api::set_inputs(&inputs);
                views::show_inputs(
                    &ui,
                    &inputs,
                    shimmer_api::source::AUDIO
                        | shimmer_api::source::SENSORS
                        | shimmer_api::source::GAMES
                        | shimmer_api::source::SCREEN
                        | shimmer_api::source::REMOTE
                        | shimmer_api::source::REMOTE_CONNECTED,
                );
                let g = ui.global::<InputsState>();
                g.set_remote_address("192.168.1.20".into());
                g.set_remote_port(19400);
                views::show_receiving(&ui, &[shimmer_api::Kind::CounterStrike]);
                views::show_games_set_up(&ui, &[shimmer_api::Kind::CounterStrike]);
                let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
                views::show_input_choices(
                    &ui,
                    &[
                        pair("s", "Speakers (Realtek Audio)"),
                        pair("h", "Headphones (USB Audio)"),
                    ],
                    &[
                        pair("1", "Display 1, 2560 x 1440 (main)"),
                        pair("2", "Display 2, 1920 x 1080"),
                    ],
                    "h",
                    "",
                    125,
                );
            }
            // the G.Skill stick's warning hovered: its tooltip, after the pause it waits
            let lit = if name == "home-dark" { 0.0 } else { 80.0 };
            ui.global::<HomeState>().set_brightness(lit);
            let rule = if name == "automatic-display" { 3 } else { 0 };
            ui.global::<AutomaticState>().set_selected(rule);
            ui.global::<ShuffleState>().set_open(name == "home-shuffle");
            let tips = ui.global::<Tips>();
            if name == "home-tip" {
                tips.set_x(663.0);
                tips.set_top(698.0);
                tips.set_bottom(714.0);
                tips.set_text(format!("Risk: {RISK}").into());
                std::thread::sleep(std::time::Duration::from_millis(700));
                slint::platform::update_timers_and_animations();
            } else {
                tips.set_text("".into());
            }
            themes::apply(
                &ui,
                name.strip_prefix("theme-")
                    .map_or(theme, |i| i.parse().unwrap()),
                soft.into(),
                light,
            );
            let mut buf = vec![PremultipliedRgbaColor::default(); (w * h) as usize];
            // runs the changed handlers (a combo box shows its new pick after them)
            slint::platform::update_timers_and_animations();
            window.request_redraw();
            window.draw_if_needed(|r| {
                r.render(&mut buf, w as usize);
            });
            // `AUDIT_PART=2/6`: draws every sixth page, so runs side by side share the work
            {
                let part = std::env::var("AUDIT_PART").unwrap_or("0/1".into());
                let (i, n) = part.split_once('/').expect("part/of");
                let mine = drawn % n.parse::<usize>()? == i.parse::<usize>()?;
                drawn += 1;
                if !mine {
                    continue;
                }
                #[cfg(feature = "sim")]
                for f in audit::faults(&ui) {
                    println!("{file}-{tag}: {f}");
                }
            }
            let path = dir.join(format!("{file}-{tag}.png"));
            let mut enc =
                png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(&path)?), w, h);
            enc.set_color(png::ColorType::Rgba);
            let bytes: Vec<u8> = buf
                .iter()
                .flat_map(|p| [p.red, p.green, p.blue, 255])
                .collect();
            enc.write_header()?.write_image_data(&bytes)?;
            if cfg!(not(feature = "sim")) {
                println!("{} ({w} x {h})", path.display());
            }
        }
    }
    Ok(())
}
