//! UI process: thin glue between `shimmer-api` and the Slint screens in `ui/`. The `rgbd` daemon owns
//! the devices; closing the window leaves the lighting running (Quit is in the daemon's tray icon).
#![windows_subsystem = "windows"]

use shimmer_api::{
    Command, Daemon, Effect, Event, Found, Kind, Layer, Lighting, Period, Rule, Scene, Schedule,
    Shuffle, When,
};
use shimmer_config::{Backlight, Backup, Component, Place, Scenes, Setup, WindowState, backlight};
use slint::{Model, VecModel};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering::Relaxed},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

slint::include_modules!();

mod font;
mod matching;
mod picture;
#[cfg(feature = "sim")]
mod sim;
mod themes;
mod update;
mod views;
use views::*;

/// Identify blinks running now, as `[header, first LED, count]`; each one's button shows Stop.
type Paired = Rc<dyn Fn(i32, &shimmer_devices::smart::find::Found)>;
type Blinking = Arc<Mutex<Vec<[u16; 3]>>>;

thread_local! {
    /// The newer release the Updates section offers.
    static RELEASE: RefCell<Option<shimmer_platform::releases::Release>> = const { RefCell::new(None) };
    /// What each Setup check line's button does, in the page's order.
    static SETUP_FIXES: std::cell::RefCell<Vec<Fix>> = const { std::cell::RefCell::new(Vec::new()) };
}

thread_local! {
    /// The ids behind the Inputs page's output and display rows (`show_input_choices`).
    static CHOICES: RefCell<[Vec<String>; 2]> = RefCell::default();
    /// The display the Screen effect follows, by device name (empty: the main one).
    static DISPLAY: RefCell<String> = RefCell::default();
    /// Adds outputs for OpenRGB zones, Dynamic Lighting arrays or USB devices (by address prefix)
    /// new to the setup, and marks the USB devices at the given addresses untested (set once the
    /// setup handlers exist).
    static ADD_ZONES: RefCell<Option<Box<dyn Fn(&str, &[(String, String, u16, Vec<[f32; 2]>)], &[String], &[(String, String)], &[(String, u8)], &[(String, bool)], &[(String, Vec<String>)], &[(String, bool)])>>> = const { RefCell::new(None) };
    /// The schedule as the daemon last sent it (edits apply here first), the period on and the
    /// hold; UI thread only.
    static SCHEDULE: RefCell<(Schedule, Option<usize>, Option<u16>)> = RefCell::default();
    /// The shuffle as the daemon last sent it (edits apply here first).
    static SHUFFLE: RefCell<Shuffle> = RefCell::default();
    /// The rule that holds now, as the daemon last reported it.
    static RULE: Cell<Option<usize>> = const { Cell::new(None) };
    /// Settings, Diagnostics: whether it is open (frames are counted only then) and each device's
    /// counts (drawn, shown, failed) for the last `DIAG_SECONDS` seconds.
    static DIAG: RefCell<(bool, Vec<(String, std::collections::VecDeque<[u32; 3]>)>)> = RefCell::default();
    /// The effect set by hand, as the daemon last reported it.
    static EFFECT: Cell<Option<Effect>> = const { Cell::new(None) };
    /// The name of the scene running now, as the daemon last reported it.
    static RUNNING: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The user's scenes. The daemon keeps them and changes them only when this window asks, so
    /// its first list is taken and later echoes are skipped (a stale echo would undo a slider
    /// still being dragged).
    static SCENES: RefCell<Option<Scenes>> = const { RefCell::new(None) };
    /// Earlier and undone setups, for Undo and Redo on the Layout page.
    static HISTORY: RefCell<History<Setup>> = RefCell::default();
    /// The same for the Scenes page.
    static SCENE_HISTORY: RefCell<History<Vec<Scene>>> = RefCell::default();
    /// The lights found on the network, as the Devices page lists them.
    static NEAR: RefCell<Vec<shimmer_devices::smart::find::Found>> = const { RefCell::new(Vec::new()) };
    /// Makes an output the light that was just paired.
    static PAIRED: RefCell<Option<Paired>> = const { RefCell::new(None) };
    /// Set while Undo or Redo puts a setup back, so that change is not recorded itself.
    static RESTORING: Cell<bool> = const { Cell::new(false) };
    /// The devices of the last Detect, for the device report.
    static FOUND: RefCell<Vec<Found>> = const { RefCell::new(Vec::new()) };
    /// The things picked on the selected scene's canvas.
    static PICKED: RefCell<Vec<shimmer_scenes::Item>> = const { RefCell::new(Vec::new()) };
    /// The setup with the selected scene's layout in use, for its canvas.
    static SCENE_SETUP: RefCell<Setup> = RefCell::default();
}

fn main() {
    shimmer_platform::keep_crashes("shimmer-ui");
    shimmer_platform::show_last_crash();
    if let Err(e) = run() {
        shimmer_platform::record_crash("shimmer-ui", &format!("could not start: {e}"));
        shimmer_platform::alert(&format!("Shimmer RGB could not start: {e}"));
    }
}

/// Tells the Clock effect the local time.
fn tell_time() {
    let (_, minute, second) = shimmer_platform::local_time();
    shimmer_api::set_time_of_day(u32::from(minute) * 60 + u32::from(second));
}

/// Shows a problem at the top of the window and adds it to the log, its detail (the lines after
/// the first) in the log only.
fn show_problem(ui: &MainWindow, text: slint::SharedString) {
    let full = text.replace('\n', " | ");
    shimmer_platform::note(shimmer_platform::LOG, &format!("window: {full}"));
    ui.set_problem(notice(&text).into());
}

/// The first line of a problem, for the notice; the rest is detail for the log.
fn notice(problem: &str) -> &str {
    problem.lines().next().unwrap_or_default()
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    // previews of a game effect show a sample match while the game runs none
    shimmer_api::sample_when_idle(true);
    tell_time();
    let effects_dir = shimmer_platform::config_dir()?.join("effects");
    let _ = shimmer_api::load_user_effects(&effects_dir);
    let window_path = shimmer_platform::config_dir()?.join("window.toml");
    let mut unread = None;
    let window: WindowState =
        shimmer_config::load_or_default(&window_path, "the window's settings", |p| {
            unread = Some(p)
        });
    let window = Rc::new(RefCell::new(window));
    // the processor draws by default (lowest memory); without a usable graphics card it still does
    #[cfg(feature = "sim")]
    let headless = sim::headless()?;
    #[cfg(not(feature = "sim"))]
    let headless = false;
    let gpu = !headless
        && window.borrow().gpu
        && slint::BackendSelector::new()
            .renderer_name("femtovg".into())
            .select()
            .is_ok();
    if !gpu && !headless {
        slint::BackendSelector::new()
            .renderer_name("software".into())
            .select()?;
    }
    let ui = MainWindow::new()?;
    if let Some(name) = font::centred() {
        ui.set_font(name.into());
    }
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    colour_text(&ui);
    ui.global::<EffectState>()
        .set_thumbs(slint::ModelRc::new(VecModel::from(effect_thumbs())));
    let path = shimmer_platform::config_dir()?.join("setup.toml");
    let setup: Setup =
        shimmer_config::load_or_default(&path, "the device setup", |p| unread = Some(p));
    if let Some(p) = unread {
        show_problem(&ui, p.into());
    }
    let setup = Rc::new(RefCell::new(setup));
    setup.borrow_mut().place_lit();
    let blinking = Blinking::default();
    let headers = Rc::new(VecModel::from(header_views(&mut setup.borrow_mut(), &[])));
    ui.set_headers(headers.clone().into());
    ui.set_device_counts(device_counts(&headers.iter().collect::<Vec<_>>()).into());
    set_targets(&ui, &mut setup.borrow_mut());
    set_counts(&ui, &setup.borrow());

    let (weak, b) = (ui.as_weak(), blinking.clone());
    let on_event = move |event: Event| {
        let (weak, blinking) = (weak.clone(), b.clone());
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            match event {
                // one entry a second per device; a device that stopped drawing gets zeros and
                // leaves once its whole minute is empty
                Event::Rates(list) => DIAG.with_borrow_mut(|(_, d)| {
                    for (name, _) in &list {
                        if !d.iter().any(|(n, _)| n == name) {
                            d.push((name.clone(), Default::default()));
                        }
                    }
                    for (name, seconds) in d.iter_mut() {
                        if seconds.len() == DIAG_SECONDS {
                            seconds.pop_front();
                        }
                        seconds.push_back(
                            list.iter()
                                .find(|(n, _)| n == name)
                                .map_or([0; 3], |(_, c)| *c),
                        );
                    }
                    d.retain(|(_, seconds)| seconds.iter().any(|c| c[0] > 0));
                    show_diagnostics(
                        &ui,
                        d,
                        ui.global::<Performance>().get_frame_rate().max(1) as u32,
                    );
                }),
                Event::Hotkeys(keys) => {
                    let keys: Vec<slint::SharedString> = (0..shimmer_api::HOTKEY_ACTIONS)
                        .map(|i| keys.get(i).cloned().unwrap_or_default().into())
                        .collect();
                    ui.global::<Shortcuts>()
                        .set_keys(Rc::new(VecModel::from(keys)).into());
                }
                Event::Detected(list) => {
                    show_found(&ui, &list);
                    FOUND.set(list);
                }
                Event::Trouble { address, problem } => {
                    TROUBLE.with_borrow_mut(|t| {
                        t.retain(|t| t.0 != address);
                        if !problem.is_empty() {
                            t.push((address.clone(), problem.clone()));
                        }
                    });
                    // the rows show a USB device's address without its prefix
                    let shown = address
                        .strip_prefix(shimmer_config::USB)
                        .unwrap_or(&address);
                    let headers = ui.get_headers();
                    for i in 0..headers.row_count() {
                        if let Some(mut view) = headers.row_data(i).filter(|v| v.address == shown) {
                            view.problem = problem.as_str().into();
                            headers.set_row_data(i, view);
                        }
                    }
                    let views: Vec<_> = headers.iter().collect();
                    ui.set_device_counts(device_counts(&views).into());
                }
                Event::Identifying { target, on } => {
                    let mut blinking = blinking.lock().unwrap();
                    blinking.retain(|&t| t != target);
                    if on {
                        blinking.push(target);
                    }
                    let headers = ui.get_headers();
                    let Some(i) = row_of(&headers, header_number(i32::from(target[0]))) else {
                        return;
                    };
                    if let Some(mut view) = headers.row_data(i) {
                        mark_blinking(&mut view, &blinking);
                        headers.set_row_data(i, view);
                    }
                }
                Event::Status(s) => {
                    ui.set_status(s.into());
                    ui.set_problem("".into());
                }
                Event::Problem(s) => ui.set_problem(notice(&s).into()),
                Event::Quit => {
                    let _ = slint::quit_event_loop();
                }
                Event::Hello { .. } => {} // checked by the API
                Event::StartAtLogin(on) => ui.set_start_at_login(on),
                Event::OffWithDisplay(on) => ui.set_off_with_display(on),
                Event::ReduceFlashing(on) => ui.set_reduce_flashing(on),
                Event::UpdateOut { show } => {
                    if show {
                        ui.set_page(7);
                        ui.set_settings_section(5);
                    }
                    ui.global::<UpdateState>().invoke_out();
                }
                Event::Notify(on) => ui.set_notify(on),
                Event::RamLighting(on) => ui.set_ram_lighting(on),
                Event::EneMemory(on) => ui.set_ene_memory(on),
                Event::SpdProtection(on) => ui.set_spd_protection(match on {
                    None => 1,
                    Some(false) => 2,
                    Some(true) => 3,
                }),
                Event::FrameRate(fps) => ui.global::<Performance>().set_frame_rate(fps.into()),
                Event::Effect(e) => {
                    EFFECT.set(e);
                    let s = ui.global::<EffectState>();
                    let running = e.map_or(-1, |e| kind_index(e.kind));
                    // the settings follow the daemon when another effect starts, not on the echo of a drag
                    if let Some(e) = e.filter(|_| running != s.get_running()) {
                        show_effect(&s, &e);
                    }
                    s.set_running(running);
                    refresh_home(&ui);
                }
                // an echo of this window's own edit is equal and changes nothing
                Event::Schedule(s) => {
                    if SCHEDULE.with_borrow_mut(|c| (c.0 != s).then(|| c.0 = s).is_some()) {
                        refresh_schedule(&ui);
                    }
                }
                Event::ScheduleState {
                    period,
                    held_at,
                    rule,
                } => {
                    RULE.set(rule);
                    SCHEDULE.with_borrow_mut(|c| (c.1, c.2) = (period, held_at));
                    refresh_schedule(&ui);
                }
                Event::Scenes(list) => {
                    if SCENES.with_borrow(Option::is_none) {
                        let scenes = Scenes { scene: list };
                        show_scenes(&ui, &scenes);
                        SCENES.set(Some(scenes));
                        refresh_schedule(&ui);
                        ui.global::<SceneState>().invoke_send_layouts();
                        ui.global::<SceneState>().invoke_show_scene();
                    }
                }
                Event::Scene(name) => {
                    ui.global::<SceneState>()
                        .set_running(name.clone().unwrap_or_default().into());
                    RUNNING.set(name);
                    refresh_home(&ui);
                }
                Event::Memory {
                    mb,
                    history: _,
                    growth,
                    cpu,
                    fps,
                    handles,
                } => show_resources(&ui, mb, growth, cpu, fps, handles),
                Event::Brightness(v) => ui.global::<HomeState>().set_brightness(v.into()),
                Event::Shuffle { set, next, at } => {
                    SHUFFLE.set(set);
                    refresh_shuffle(&ui);
                    let shuffle = ui.global::<ShuffleState>();
                    shuffle.set_next(next.into());
                    shuffle.set_at(at.map_or(String::new(), turn_time).into());
                }
                Event::OffIn { left, dark, .. } => {
                    let home = ui.global::<HomeState>();
                    home.set_off_left(left as i32);
                    home.set_off_dark(dark);
                }
                Event::Inputs { inputs, running } => {
                    shimmer_api::set_inputs(&inputs); // the previews draw with what the inputs give
                    show_inputs(&ui, &inputs, running);
                }
                Event::GamesSetUp(games) => show_games_set_up(&ui, &games),
                Event::EffectTime(secs) => shimmer_api::set_effect_time(secs),
                Event::InputChoices {
                    outputs,
                    displays,
                    output,
                    display,
                    sensitivity,
                    remote_address: (address, port),
                    remote_hdr,
                } => {
                    let inputs = ui.global::<InputsState>();
                    inputs.set_remote_address(address.into());
                    inputs.set_remote_port(port.into());
                    inputs.set_remote_hdr(remote_hdr.into());
                    let ids = show_input_choices(
                        &ui,
                        &outputs,
                        &displays,
                        &output,
                        &display,
                        sensitivity,
                    );
                    CHOICES.set(ids);
                    DISPLAY.set(display);
                }
                Event::Receiving(games) => {
                    let on: Vec<bool> = Kind::ALL.iter().map(|k| games.contains(k)).collect();
                    ui.global::<EffectState>()
                        .set_receiving(slint::ModelRc::new(VecModel::from(on)));
                    show_receiving(&ui, &games);
                }
                Event::Owner(owner) => {
                    if owner.as_deref() != Some("openrgb") {
                        ui.set_openrgb_state(0);
                    }
                    if owner.is_some() {
                        ui.set_scanned(true); // the other app drives the devices: nothing to look for
                        ui.set_lamps_state(0);
                    }
                    ui.set_owner(
                        owner
                            .as_deref()
                            .map_or("", shimmer_platform::app_name)
                            .into(),
                    );
                }
                Event::OpenRgb(zones) => {
                    ui.set_openrgb_state(if zones.is_empty() { 1 } else { 2 });
                    ADD_ZONES.with_borrow(|add| {
                        add.as_ref().map(|add| {
                            add(
                                shimmer_config::OPENRGB,
                                &zones,
                                &[],
                                &[],
                                &[],
                                &[],
                                &[],
                                &[],
                            )
                        })
                    });
                }
                // a list kept from before another app took the devices says nothing now
                Event::Lamps { arrays, available } if ui.get_owner().is_empty() => {
                    ui.set_lamps_state(if available { 2 } else { 1 });
                    ADD_ZONES.with_borrow(|add| {
                        add.as_ref().map(|add| {
                            add(shimmer_config::LAMPS, &arrays, &[], &[], &[], &[], &[], &[])
                        })
                    });
                }
                Event::Lamps { .. } => {}
                Event::Usb {
                    devices,
                    untested,
                    risky,
                    sources,
                    saves,
                    models,
                    mono,
                } if ui.get_owner().is_empty() => {
                    ui.set_scanned(true);
                    let usb = |k: &String| format!("{}{k}", shimmer_config::USB);
                    let untested: Vec<String> = untested.iter().map(usb).collect();
                    let risky: Vec<_> = risky.into_iter().map(|(k, w)| (usb(&k), w)).collect();
                    let sources: Vec<_> = sources.into_iter().map(|(k, s)| (usb(&k), s)).collect();
                    let saves: Vec<_> = saves.into_iter().map(|(k, s)| (usb(&k), s)).collect();
                    let models: Vec<_> = models.into_iter().map(|(k, m)| (usb(&k), m)).collect();
                    let mono: Vec<_> = mono.into_iter().map(|(k, m)| (usb(&k), m)).collect();
                    ADD_ZONES.with_borrow(|add| {
                        add.as_ref().map(|add| {
                            add(
                                shimmer_config::USB,
                                &devices,
                                &untested,
                                &risky,
                                &sources,
                                &saves,
                                &models,
                                &mono,
                            )
                        })
                    });
                }
                Event::Usb { .. } => {}
            }
        });
    };
    let api = Rc::new(Daemon::idle());

    let a = api.clone();
    ui.on_identify(move |h, first, count| {
        a.send(Command::Identify {
            header: header_number(h),
            first: first.max(0) as u16,
            count: count.max(0) as u16,
        })
    });
    let a = api.clone();
    ui.on_stop_identify(move |h, first, count| {
        a.send(Command::StopIdentify {
            header: header_number(h),
            first: first.max(0) as u16,
            count: count.max(0) as u16,
        })
    });
    let a = api.clone();
    ui.on_light_from(move |h, first| {
        a.send(Command::LightFrom {
            header: header_number(h),
            first: first.max(0) as u16,
        })
    });
    let a = api.clone();
    ui.on_light_one(move |h, i| {
        a.send(Command::LightOne {
            header: header_number(h),
            index: i.max(0) as u16,
        })
    });
    let a = api.clone();
    ui.on_end_test(move || a.send(Command::EndTest));
    let a = api.clone();
    ui.on_colour(move |h, first, count, c, b| {
        a.send(Command::Colour {
            header: header_number(h),
            first: first.max(0) as u16,
            count: count.max(0) as u16,
            rgb: scaled(c, b),
        })
    });
    let a = api.clone();
    ui.on_all_off(move || a.send(Command::AllOff));
    let a = api.clone();
    // RAM lighting needs PawnIO: without it, turning it on offers PawnIO's installer instead
    let weak = ui.as_weak();
    ui.on_set_ram_lighting(move |on| {
        let missing = on && !shimmer_platform::pawnio_installed();
        if let Some(ui) = weak.upgrade() {
            ui.global::<PawnState>().set_state(i32::from(missing));
        }
        if !missing {
            a.send(Command::RamLighting(on));
        }
    });
    let weak = ui.as_weak();
    ui.global::<PawnState>().on_install(move || {
        let Some(ui) = weak.upgrade() else { return };
        ui.global::<PawnState>().set_state(2);
        let weak = weak.clone();
        std::thread::spawn(move || {
            let setup = std::env::current_exe()
                .map(|e| e.with_file_name("PawnIO_setup.exe"))
                .unwrap_or_default();
            let note = if !setup.exists() {
                Some("PawnIO's installer is not in Shimmer RGB's folder. Install PawnIO from pawnio.eu, then turn RAM lighting on again.".to_string())
            } else {
                // 3010 asks for a restart, which the driver does not need to start
                let done = shimmer_platform::run_elevated(&setup, "-install -silent");
                (!shimmer_platform::pawnio_installed()).then(|| match done {
                    Err(e) => format!("PawnIO was not installed ({e}). Try again, or install it from pawnio.eu."),
                    Ok(()) => "PawnIO's installer finished, but PawnIO is not there. Restart Windows, then turn RAM lighting on again.".to_string(),
                })
            };
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else { return };
                let s = ui.global::<PawnState>();
                match note {
                    Some(note) => {
                        s.set_note(note.into());
                        s.set_state(3);
                    }
                    None => ui.invoke_set_ram_lighting(true),
                }
            });
        });
    });
    let a = api.clone();
    ui.on_set_ene_memory(move |on| a.send(Command::EneMemory(on)));
    // the logon task is made here, where Windows' prompt comes up in front of the window
    let weak = ui.as_weak();
    ui.on_set_start_at_login(move |on| {
        let weak = weak.clone();
        std::thread::spawn(move || {
            let daemon = std::env::current_exe()
                .map(|e| e.with_file_name("rgbd.exe"))
                .unwrap_or_default();
            let done = shimmer_platform::set_start_at_login(shimmer_api::LOGON_TASK, &daemon, on);
            let now = shimmer_platform::starts_at_login(shimmer_api::LOGON_TASK).unwrap_or(false);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.set_start_at_login(now);
                    if let (Err(e), true) = (done, now != on) {
                        show_problem(&ui, format!("Start at login was not changed.\n{e}").into());
                    }
                }
            });
        });
    });
    let (a, weak) = (api.clone(), ui.as_weak());
    // Setup check: worked out at start (for the badge), when its page opens and on Check again
    let wr = ui.as_weak();
    let refresh = Rc::new(move |scan: bool| {
        let Some(ui) = wr.upgrade() else { return };
        if scan {
            ui.invoke_check_conflicts();
        }
        let devices = ui
            .get_headers()
            .iter()
            .map(|h| {
                let held = (h.risk != "" || h.source >= 4) && !h.accepted;
                (h.name.to_string(), h.on, held, h.untested)
            })
            .collect();
        let checks = setup_checks(&CheckInput {
            conflict: ui.get_conflict().to_string(),
            start_at_login: ui.get_start_at_login(),
            ram_lighting: ui.get_ram_lighting(),
            pawnio: shimmer_platform::pawnio_installed(),
            rising: ui.get_memory_rising(),
            devices,
        });
        let g = ui.global::<SetupState>();
        g.set_count(checks.iter().filter(|c| c.level < 2).count() as i32);
        g.set_checks(
            Rc::new(slint::VecModel::from(
                checks
                    .iter()
                    .map(|c| CheckLine {
                        level: i32::from(c.level),
                        title: c.title.as_str().into(),
                        detail: c.detail.as_str().into(),
                        action: c.action.into(),
                    })
                    .collect::<Vec<_>>(),
            ))
            .into(),
        );
        SETUP_FIXES.with_borrow_mut(|f| *f = checks.iter().map(|c| c.fix).collect());
    });
    let r = refresh.clone();
    ui.global::<SetupState>().on_check(move || r(true));
    let (r, w) = (refresh.clone(), ui.as_weak());
    ui.global::<SetupState>().on_act(move |i| {
        let Some(ui) = w.upgrade() else { return };
        match SETUP_FIXES.with_borrow(|f| f.get(i as usize).copied()) {
            Some(Fix::CheckAgain) => {}
            Some(Fix::InstallPawnio) => ui.global::<PawnState>().invoke_install(),
            Some(Fix::StartAtLogin) => ui.invoke_set_start_at_login(true),
            Some(Fix::OpenDevice(n)) => {
                ui.set_device(10 + n as i32);
                ui.set_page(5);
                return;
            }
            Some(Fix::OpenPerformance) => {
                ui.set_settings_section(4);
                ui.set_page(7);
                return;
            }
            Some(Fix::None) | None => return,
        }
        r(true);
    });
    refresh(false);
    let r = refresh.clone();
    ui.on_page_changed(move |page| {
        // the Setup check section of Settings is checked each time it shows
        if page == 7
            && weak
                .upgrade()
                .is_some_and(|ui| ui.get_settings_section() == 8)
        {
            r(true);
        }
        if page != 5 {
            a.send(Command::EndTest);
        }
        let open = page == 7
            && weak
                .upgrade()
                .is_some_and(|ui| ui.get_settings_section() == 4);
        DIAG.with_borrow_mut(|(watching, d)| {
            if *watching != open {
                *watching = open;
                d.clear();
                a.send(Command::Diagnostics(open));
            }
        });
    });
    let a = api.clone();
    ui.on_set_off_with_display(move |on| a.send(Command::OffWithDisplay(on)));
    let a = api.clone();
    ui.on_set_reduce_flashing(move |on| a.send(Command::ReduceFlashing(on)));
    let a = api.clone();
    ui.on_set_notify(move |on| a.send(Command::Notify(on)));

    // Home page: brightness over every device, and every device off
    let home = ui.global::<HomeState>();
    let a = api.clone();
    home.on_set_brightness(move |v| a.send(Command::Brightness(v.round().clamp(0.0, 100.0) as u8)));
    let a = api.clone();
    home.on_toggle_lights(move || a.send(Command::ToggleLights));

    // the shuffle: each change goes to the daemon, which runs it with the window closed too
    let shuffle = ui.global::<ShuffleState>();
    let weak = ui.as_weak();
    shuffle.on_list(move || {
        if let Some(ui) = weak.upgrade() {
            refresh_shuffle(&ui);
        }
    });
    let (a, weak) = (api.clone(), ui.as_weak());
    let edit_shuffle = Rc::new(move |edit: &dyn Fn(&mut Shuffle)| {
        SHUFFLE.with_borrow_mut(edit);
        a.send(Command::SetShuffle(SHUFFLE.with_borrow(Shuffle::clone)));
        if let Some(ui) = weak.upgrade() {
            refresh_shuffle(&ui);
        }
    });
    let c = edit_shuffle.clone();
    shuffle.on_set_on(move |on| c(&|s| s.on = on));
    let c = edit_shuffle.clone();
    shuffle.on_set_every(move |i| c(&|s| s.every = SHUFFLE_TIMES[i.clamp(0, 4) as usize]));
    let c = edit_shuffle.clone();
    shuffle.on_set_order(move |i| c(&|s| s.random = i == 0));
    let (c, weak) = (edit_shuffle.clone(), ui.as_weak());
    shuffle.on_mark(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        let choices = ui.global::<ShuffleState>().get_choices();
        let Some(choice) = choices.row_data(i.max(0) as usize) else {
            return;
        };
        c(&|s| mark_turn(s, &choice));
    });

    // Effects page: a tile runs its effect with the default settings; a changed setting runs the
    // effect again with the settings shown.
    let effects = ui.global::<EffectState>();
    let (a, weak) = (api.clone(), ui.as_weak());
    effects.on_choose(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        let kind = Kind::ALL[i.clamp(0, Kind::ALL.len() as i32 - 1) as usize];
        // with none of the user's own yet there is nothing to run: the lights stay as they are
        if kind == Kind::User && !shimmer_api::user_effect_loaded(&shimmer_api::user_effect(0)) {
            show_effect(&ui.global::<EffectState>(), &shimmer_api::user_effect(0));
            return;
        }
        // the daemon answers with the settings it last ran with, shown then
        ui.global::<EffectState>().set_selected(i);
        a.send(Command::Pick(kind));
    });
    let (a, weak) = (api.clone(), ui.as_weak());
    effects.on_reset(move || {
        let Some(ui) = weak.upgrade() else { return };
        let s = ui.global::<EffectState>();
        let kind = Kind::ALL[s.get_selected().clamp(0, Kind::ALL.len() as i32 - 1) as usize];
        // one of the user's effects keeps its pick and takes the defaults its effect.toml gives
        let e = match kind {
            Kind::User => shimmer_api::user_effect(views::shown_effect().number(0)),
            _ => kind.defaults(),
        };
        show_effect(&s, &e);
        a.send(Command::Effect(Some(e)));
    });
    let (a, weak) = (api.clone(), ui.as_weak());
    effects.on_param(move |i, v, c| {
        if let Some(ui) = weak.upgrade() {
            let e = change_shown(&ui.global::<EffectState>(), i, v, c);
            a.send(Command::Effect(Some(e)));
        }
    });
    let a = api.clone();
    effects.on_again(move || a.send(Command::Effect(Some(views::shown_effect()))));
    let a = api.clone();
    effects.on_stop(move || a.send(Command::Effect(None)));
    // a game event plays on the devices and in this window's previews alike
    let a = api.clone();
    effects.on_demo(move |kind, event| {
        let Some(&game) = usize::try_from(kind).ok().and_then(|i| Kind::ALL.get(i)) else {
            return;
        };
        let event = u8::try_from(event).ok();
        shimmer_api::demo(game, event);
        a.send(Command::Demo { game, event });
    });
    let a = api.clone();
    let weak = ui.as_weak();
    effects.on_set_up(move || {
        if let Some(&game) = weak.upgrade().and_then(|ui| {
            Kind::ALL.get(usize::try_from(ui.global::<EffectState>().get_selected()).ok()?)
        }) {
            a.send(Command::SetUpGame(game));
        }
    });
    let dir = effects_dir.clone();
    effects.on_open_folder(move || {
        shimmer_platform::open_link(&dir.to_string_lossy());
    });
    let (weak, dir) = (ui.as_weak(), effects_dir.clone());
    effects.on_add_picture(move || {
        let Some(path) = shimmer_platform::pick_file(false, "", picture::FILES) else {
            return;
        };
        if let Some(ui) = weak.upgrade() {
            ui.global::<EffectState>().set_adding_picture(true);
        }
        let (weak, dir) = (weak.clone(), dir.clone());
        std::thread::spawn(move || {
            let made = picture::add(&path, &dir);
            let _ = weak.upgrade_in_event_loop(move |ui| {
                let s = ui.global::<EffectState>();
                s.set_adding_picture(false);
                match made {
                    Ok(folder) => {
                        let _ = shimmer_api::load_user_effects(&dir);
                        s.set_thumbs(slint::ModelRc::new(VecModel::from(effect_thumbs())));
                        show_effect(&s, &shimmer_api::user_effect_in(&folder));
                        s.invoke_again();
                    }
                    Err(e) => show_problem(&ui, format!("Could not add the picture.\n{e}").into()),
                }
            });
        });
    });
    let inputs = ui.global::<InputsState>();
    let a = api.clone();
    inputs.on_set_up_game(move |i| {
        INPUT_GAMES
            .get(i as usize)
            .into_iter()
            .for_each(|&g| a.send(Command::SetUpGame(g)))
    });
    let a = api.clone();
    inputs.on_remove_game(move |i| {
        INPUT_GAMES
            .get(i as usize)
            .into_iter()
            .for_each(|&g| a.send(Command::RemoveGame(g)))
    });
    let chosen = |list: usize, row: i32| {
        CHOICES.with_borrow(|c| {
            c[list]
                .get(row.max(0) as usize)
                .cloned()
                .unwrap_or_default()
        })
    };
    let a = api.clone();
    inputs.on_choose_output(move |i| a.send(Command::AudioOutput(chosen(0, i))));
    let a = api.clone();
    inputs.on_choose_display(move |i| a.send(Command::Display(chosen(1, i))));
    let a = api.clone();
    inputs.on_choose_remote_hdr(move |v| a.send(Command::RemoteHdr(v.clamp(0, 2) as u8)));
    let a = api.clone();
    inputs.on_set_sensitivity(move |v| a.send(Command::Sensitivity(v.clamp(50, 200) as u8)));
    filter_effects(&effects, &window.borrow().favourites);
    let (w, weak) = (window.clone(), ui.as_weak());
    effects.on_filter(move || {
        if let Some(ui) = weak.upgrade() {
            filter_effects(&ui.global::<EffectState>(), &w.borrow().favourites);
        }
    });
    let (w, wp, weak) = (window.clone(), window_path.clone(), ui.as_weak());
    effects.on_favourite(move |i| {
        let Some(&kind) = usize::try_from(i).ok().and_then(|i| Kind::ALL.get(i)) else {
            return;
        };
        let mut ws = w.borrow_mut();
        match ws.favourites.iter().position(|&k| k == kind) {
            Some(at) => drop(ws.favourites.remove(at)),
            None => ws.favourites.push(kind),
        }
        let _ = shimmer_config::save(&wp, &*ws);
        if let Some(ui) = weak.upgrade() {
            filter_effects(&ui.global::<EffectState>(), &ws.favourites);
        }
    });

    // Schedule page: the daemon keeps and runs the schedule; each edit sends the whole of it.
    let edit_schedule = {
        let (a, weak) = (api.clone(), ui.as_weak());
        Rc::new(move |change: &dyn Fn(&mut Schedule)| {
            let Some(ui) = weak.upgrade() else { return };
            SCHEDULE.with_borrow_mut(|(s, active, held_at)| {
                change(s);
                s.follow_sun();
                SCENES.with_borrow(|sc| {
                    show_schedule(
                        &ui,
                        s,
                        *active,
                        RULE.get(),
                        *held_at,
                        sc.as_ref().unwrap_or(&Scenes::default()),
                    )
                });
                a.send(Command::SetSchedule(s.clone()));
            });
        })
    };
    let schedule = ui.global::<ScheduleState>();
    let e = edit_schedule.clone();
    schedule.on_set_on(move |on| e(&|s| s.on = on));
    let e = edit_schedule.clone();
    schedule.on_set_hold(move |until_back| e(&|s| s.hold_until_back = until_back));
    let e = edit_schedule.clone();
    schedule.on_add(move || {
        e(&|s| {
            let name = format!("Period {}", s.period.len() + 1);
            s.period.push(Period {
                name,
                days: [true; 7],
                start: 18 * 60,
                end: 23 * 60,
                brightness: 80,
                fade: 0,
                fade_minutes: 0,
                start_sun: None,
                end_sun: None,
                lighting: Lighting::Own,
            });
        })
    });
    let e = edit_schedule.clone();
    schedule.on_delete(move |i| {
        e(&|s| {
            if (i as usize) < s.period.len() {
                s.period.remove(i as usize);
            }
        })
    });
    // `i` from the page is always a period it shows; `get_mut` keeps a stale one harmless
    fn at(s: &mut Schedule, i: i32) -> Option<&mut Period> {
        s.period.get_mut(i.max(0) as usize)
    }
    let e = edit_schedule.clone();
    schedule.on_set_name(move |i, name| {
        e(&|s| at(s, i).into_iter().for_each(|p| p.name = name.to_string()))
    });
    let e = edit_schedule.clone();
    schedule.on_toggle_day(move |i, d| {
        e(&|s| {
            at(s, i)
                .into_iter()
                .for_each(|p| p.days[d.clamp(0, 6) as usize] ^= true)
        })
    });
    let (e, weak) = (edit_schedule.clone(), ui.as_weak());
    schedule.on_set_times(move |i, from, to| match (parse_hhmm(&from), parse_hhmm(&to)) {
        (Some(start), Some(end)) if start % 1440 != end => e(&|s| at(s, i).into_iter().for_each(|p| {
            // a time that follows the sun keeps doing so
            if p.start_sun.is_none() {
                p.start = start % 1440;
            }
            if p.end_sun.is_none() {
                p.end = end;
            }
        })),
        _ => {
            if let Some(ui) = weak.upgrade() {
                show_problem(&ui, "Times are HH:MM (24-hour), and a period cannot start and end at the same time.".into());
            }
        }
    });
    let e = edit_schedule.clone();
    schedule.on_set_sun(move |i, end, kind, offset| {
        e(&|s| {
            at(s, i).into_iter().for_each(|p| {
                let sun = if end {
                    &mut p.end_sun
                } else {
                    &mut p.start_sun
                };
                let minutes = views::sun_offset(*sun, offset);
                *sun = (kind > 0).then_some(shimmer_api::Sun {
                    set: kind == 2,
                    minutes,
                });
            })
        });
    });
    // dragged on the week: minutes may run past either midnight; the length stays under a day
    let e = edit_schedule.clone();
    schedule.on_set_span(move |i, start, end| {
        let (start, end) = (
            start.rem_euclid(1440) as u16,
            ((end - 1).rem_euclid(1440) + 1) as u16,
        );
        if start != end {
            e(&|s| {
                at(s, i).into_iter().for_each(|p| {
                    // dragged off the sun: as many minutes from it
                    let off = |sun: &mut Option<shimmer_api::Sun>, old: u16, new: u16| {
                        if let Some(s) = sun {
                            let by =
                                (i32::from(new) - i32::from(old) + 2160).rem_euclid(1440) - 720;
                            s.minutes = (i32::from(s.minutes) + by).clamp(-720, 720) as i16;
                        }
                    };
                    off(&mut p.start_sun, p.start, start);
                    off(&mut p.end_sun, p.end, end);
                    (p.start, p.end) = (start, end);
                })
            });
        }
    });
    let e = edit_schedule.clone();
    schedule.on_set_lighting(move |i, l| {
        let lighting =
            SCENES.with_borrow(|sc| lighting_from(l, sc.as_ref().unwrap_or(&Scenes::default())));
        e(&|s| {
            at(s, i)
                .into_iter()
                .for_each(|p| p.lighting = lighting.clone())
        })
    });
    let e = edit_schedule.clone();
    schedule.on_set_brightness(move |i, v| {
        e(&|s| {
            at(s, i)
                .into_iter()
                .for_each(|p| p.brightness = v.round().clamp(0.0, 100.0) as u8)
        })
    });
    let e = edit_schedule.clone();
    schedule.on_set_fade(move |i, text, minutes| {
        if let Some(f) = views::fade_from(&text, minutes) {
            e(&|s| {
                at(s, i)
                    .into_iter()
                    .for_each(|p| (p.fade, p.fade_minutes) = (f, 0))
            });
        }
    });
    let a = api.clone();
    schedule.on_preview(move |i| a.send(Command::PreviewPeriod(i.max(0) as usize)));
    let a = api.clone();
    schedule.on_end_preview(move || a.send(Command::EndPreview));
    let a = api.clone();
    schedule.on_back(move || a.send(Command::BackToSchedule));

    // Automation page: the rules live in the schedule and are sent with it
    let auto = ui.global::<AutomaticState>();
    fn rule(s: &mut Schedule, i: i32) -> Option<&mut Rule> {
        s.rule.get_mut(i.max(0) as usize)
    }
    let e = edit_schedule.clone();
    auto.on_add(move || {
        e(&|s| {
            s.rule.push(Rule {
                on: true,
                when: When::App(String::new()),
                lighting: Lighting::Own,
                brightness: 100,
                fade: 0,
            })
        })
    });
    let e = edit_schedule.clone();
    auto.on_delete(move |i| {
        e(&|s| {
            if (i as usize) < s.rule.len() {
                s.rule.remove(i as usize);
            }
        })
    });
    let (e, weak) = (edit_schedule.clone(), ui.as_weak());
    auto.on_move(move |i, by| {
        let j = i + by;
        e(&|s| {
            if i >= 0 && j >= 0 && (i.max(j) as usize) < s.rule.len() {
                s.rule.swap(i as usize, j as usize);
            }
        });
        if let Some(ui) = weak.upgrade() {
            let g = ui.global::<AutomaticState>();
            if g.get_selected() == i && j >= 0 && (j as usize) < g.get_rules().row_count() {
                g.set_selected(j);
            }
        }
    });
    let e = edit_schedule.clone();
    auto.on_set_paused(move |p| e(&|s| s.rules_paused = p));
    let e = edit_schedule.clone();
    auto.on_set_on(move |i, on| e(&|s| rule(s, i).into_iter().for_each(|r| r.on = on)));
    let e = edit_schedule.clone();
    auto.on_set_kind(move |i, kind| {
        e(&|s| {
            rule(s, i).into_iter().for_each(|r| {
                let now = views::rule_kind(&r.when);
                if now != kind {
                    r.when = match kind {
                        // the app picked stays between the two that name one
                        0 | 1 => {
                            let app = match &r.when {
                                When::App(a) | When::Running(a) => a.clone(),
                                _ => String::new(),
                            };
                            if kind == 0 {
                                When::App(app)
                            } else {
                                When::Running(app)
                            }
                        }
                        2 => When::FullScreen,
                        3 => When::Idle(10),
                        4 => When::Locked,
                        5 => When::Battery,
                        6 => When::Call,
                        _ => When::Display(String::new()),
                    };
                }
            })
        })
    });
    fn name_app(r: &mut Rule, app: &str) {
        r.when = match r.when {
            When::Running(_) => When::Running(app.into()),
            When::Display(_) => When::Display(app.into()),
            _ => When::App(app.into()),
        };
    }
    let e = edit_schedule.clone();
    auto.on_set_app(move |i, app| e(&|s| rule(s, i).into_iter().for_each(|r| name_app(r, &app))));
    let (e, weak) = (edit_schedule.clone(), ui.as_weak());
    auto.on_set_idle(move |i, text| match text.trim().parse::<u16>() {
        Ok(m) if (1..=1440).contains(&m) => {
            e(&|s| rule(s, i).into_iter().for_each(|r| r.when = When::Idle(m)))
        }
        _ => {
            if let Some(ui) = weak.upgrade() {
                show_problem(
                    &ui,
                    "Minutes without input are a whole number from 1 to 1440.".into(),
                );
            }
        }
    });
    let e = edit_schedule.clone();
    auto.on_browse(move |i| {
        let Some(path) = shimmer_platform::pick_file(false, "", ("Program", "exe")) else {
            return;
        };
        let Some(app) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return;
        };
        e(&|s| rule(s, i).into_iter().for_each(|r| name_app(r, &app)));
    });
    let weak = ui.as_weak();
    auto.on_refresh_apps(move || {
        let Some(ui) = weak.upgrade() else { return };
        SCHEDULE.with_borrow(|(s, ..)| {
            SCENES.with_borrow(|sc| {
                show_rules(
                    &ui,
                    s,
                    RULE.get(),
                    sc.as_ref().unwrap_or(&Scenes::default()),
                    Some([
                        shimmer_platform::apps_with_windows(),
                        shimmer_platform::displays(),
                    ]),
                )
            })
        });
    });
    // a display connected while a rule asks for one joins the list; nothing new leaves it alone
    let weak = ui.as_weak();
    auto.on_look_for_displays(move || {
        let Some(ui) = weak.upgrade() else { return };
        let g = ui.global::<AutomaticState>();
        let listed: Vec<_> = g.get_displays().iter().collect();
        if shimmer_platform::displays()
            .iter()
            .any(|d| !listed.iter().any(|l| l == d))
        {
            g.invoke_refresh_apps();
        }
    });
    let e = edit_schedule.clone();
    auto.on_set_lighting(move |i, l| {
        let lighting =
            SCENES.with_borrow(|sc| lighting_from(l, sc.as_ref().unwrap_or(&Scenes::default())));
        e(&|s| {
            rule(s, i)
                .into_iter()
                .for_each(|r| r.lighting = lighting.clone())
        })
    });
    let e = edit_schedule.clone();
    auto.on_set_brightness(move |i, v| {
        e(&|s| {
            rule(s, i)
                .into_iter()
                .for_each(|r| r.brightness = v.round().clamp(0.0, 100.0) as u8)
        })
    });
    let e = edit_schedule.clone();
    auto.on_set_fade(move |i, text, minutes| {
        if let Some(f) = views::fade_from(&text, minutes) {
            e(&|s| rule(s, i).into_iter().for_each(|r| r.fade = f));
        }
    });
    // the "now" line and today's row follow the clock
    let clock = slint::Timer::default();
    let weak = ui.as_weak();
    clock.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(30),
        move || {
            if let Some(ui) = weak.upgrade() {
                refresh_schedule(&ui);
            }
        },
    );

    // the user's effects folder is read again when it changes (the daemon reports what failed);
    // the settings of a user effect on show and the tiles' first frames follow the new list
    let effects_timer = slint::Timer::default();
    let weak = ui.as_weak();
    effects_timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(2),
        move || {
            let changed = shimmer_api::load_user_effects(&effects_dir).is_some();
            let Some(ui) = weak.upgrade().filter(|_| changed) else {
                return;
            };
            let s = ui.global::<EffectState>();
            s.set_thumbs(slint::ModelRc::new(VecModel::from(effect_thumbs())));
            if let Some(e) = EFFECT.get().filter(|e| e.kind == Kind::User) {
                show_effect(&s, &e);
            }
        },
    );

    // Scenes page: the daemon keeps the scenes (the schedule runs them by name); each edit sends the
    // whole list, and the scene running by hand is sent again at once.
    let running_index = |all: &Scenes| {
        RUNNING.with_borrow(|r| {
            r.as_ref()
                .and_then(|n| all.scene.iter().position(|s| &s.name == n))
        })
    };
    let scene_at = |i: i32| {
        SCENES.with_borrow(|s| {
            s.as_ref()
                .and_then(|s| s.scene.get(i.max(0) as usize).cloned())
        })
    };
    // The selected scene's canvas: the boxes of its layers, with `devices` also the components of
    // its layout (kept for the preview), the picked ones marked, and its layout among the saved
    // ones.
    let show_canvas: Rc<dyn Fn(bool)> = {
        let (weak, setup) = (ui.as_weak(), setup.clone());
        Rc::new(move |devices| {
            let Some(ui) = weak.upgrade() else { return };
            let g = ui.global::<SceneState>();
            let Some(scene) = scene_at(g.get_selected()) else {
                return;
            };
            if devices {
                let mut s = in_layout(&setup.borrow(), &scene.layout);
                g.set_items(Rc::new(VecModel::from(layout_items(&mut s))).into());
                SCENE_SETUP.set(s);
            }
            let picked = PICKED.with_borrow(Clone::clone);
            show_scene_canvases(
                &ui,
                &setup.borrow().canvases_of(&scene.layout),
                &setup.borrow().canvas_rects(&scene.layout),
            );
            let shown = g
                .get_canvas_ids()
                .row_data(g.get_canvas().max(0) as usize)
                .map_or(0, |id| u16::try_from(id).unwrap_or(0));
            let (boxes, pills) = scene_boxes(&scene, &picked, shown);
            g.set_boxes(Rc::new(VecModel::from(boxes)).into());
            g.set_pills(Rc::new(VecModel::from(pills)).into());
            mark_picked(&ui, &scene, &picked);
            let names = setup.borrow().layout_names();
            g.set_layout_index(
                names
                    .iter()
                    .position(|n| *n == scene.layout)
                    .map_or(0, |i| i as i32 + 1),
            );
            let list: Vec<slint::SharedString> = std::iter::once("The one in use".into())
                .chain(names.into_iter().map(Into::into))
                .collect();
            g.set_layouts(Rc::new(VecModel::from(list)).into());
        })
    };
    // Each saved layout a scene names goes to the daemon under its name (for one output, or all),
    // so a running scene's devices sample it.
    let send_layouts: Rc<dyn Fn(Option<u8>)> = {
        let (api, setup) = (api.clone(), setup.clone());
        Rc::new(move |only| {
            let mut names: Vec<String> = SCENES.with_borrow(|s| {
                s.iter()
                    .flat_map(|s| &s.scene)
                    .map(|s| s.layout.clone())
                    .filter(|n| !n.is_empty())
                    .collect()
            });
            names.sort();
            names.dedup();
            for name in names {
                let mut s = setup.borrow().clone();
                if !s.switch_layout(&name) {
                    continue;
                }
                let tiles = s.tiles_of("");
                let placing = s.placing("");
                api.send(Command::Spaces {
                    layout: name.clone(),
                    tiles: tiles.clone(),
                    effects: Vec::new(),
                });
                for n in s.numbers() {
                    if only.is_none_or(|o| o == n) {
                        let h = s.header_mut(n);
                        api.send(Command::Layout {
                            header: n,
                            layout: name.clone(),
                            points: h.points(&placing),
                            sizes: h.sizes(&placing),
                            slices: h.slices(&placing),
                        });
                    }
                }
            }
        })
    };
    let edit_scenes: Rc<dyn Fn(bool, bool, &dyn Fn(&mut Vec<Scene>))> = {
        let (weak, api, show) = (ui.as_weak(), api.clone(), show_canvas.clone());
        let (edit_schedule, edit_shuffle) = (edit_schedule.clone(), edit_shuffle.clone());
        Rc::new(move |rebuild, follow, change| {
            let Some(ui) = weak.upgrade() else { return };
            // nothing to change before the daemon's list is here; sending one would replace it
            let Some((all, renamed)) = SCENES.with_borrow_mut(|s| {
                let all = s.as_mut()?;
                let running = running_index(all);
                let before = all.scene.clone();
                change(&mut all.scene);
                if before != all.scene && !RESTORING.get() {
                    SCENE_HISTORY.with_borrow_mut(|h| h.record(&before));
                }
                if let Some(s) = running.filter(|_| follow).and_then(|i| all.scene.get(i)) {
                    api.send(Command::SceneEdited(s.clone())); // not a change by hand: a period over it stays
                }
                Some((all.clone(), views::renamed(&before, &all.scene)))
            }) else {
                return;
            };
            api.send(Command::SetScenes(all.scene.clone()));
            // what runs the scene by its name follows, also when a rename is undone
            if let Some((old, new)) = &renamed {
                if SCHEDULE.with_borrow(|(s, ..)| views::runs_scene(s, old)) {
                    edit_schedule(&|s| views::rename_in_schedule(s, old, new));
                }
                if SHUFFLE.with_borrow(|s| s.scenes.contains(old)) {
                    edit_shuffle(&|s| {
                        s.scenes
                            .iter_mut()
                            .filter(|n| *n == old)
                            .for_each(|n| n.clone_from(new))
                    });
                }
            }
            SCENE_HISTORY.with_borrow(|h| {
                let g = ui.global::<SceneState>();
                g.set_can_undo(!h.undo.is_empty());
                g.set_can_redo(!h.redo.is_empty());
            });
            if rebuild {
                show_scenes(&ui, &all);
            } else if renamed.is_some() {
                name_scenes(&ui, &all);
            }
            if rebuild || renamed.is_some() {
                refresh_schedule(&ui); // its lists name the scenes
            }
            show(false);
        })
    };
    let g = ui.global::<SceneState>();
    // Undo and Redo put a whole earlier list back, and show the scene that differs
    let (e, weak) = (edit_scenes.clone(), ui.as_weak());
    g.on_step(move |undo| {
        let Some(now) = SCENES.with_borrow(|s| s.as_ref().map(|s| s.scene.clone())) else {
            return;
        };
        let Some(back) = SCENE_HISTORY.with_borrow_mut(|h| h.step(undo, &now)) else {
            return;
        };
        let differs = (0..back.len()).find(|&i| now.get(i) != Some(&back[i]));
        RESTORING.set(true);
        // the running scene follows while the list keeps its places
        e(true, back.len() == now.len(), &|all| all.clone_from(&back));
        RESTORING.set(false);
        if let Some(ui) = weak.upgrade() {
            let g = ui.global::<SceneState>();
            let shown = differs.map_or(g.get_selected(), |i| i as i32);
            g.set_selected(shown.min(back.len() as i32 - 1));
            g.invoke_show_scene();
        }
    });
    let e = edit_scenes.clone();
    g.on_add(move || {
        e(true, false, &|all| {
            let name = (1..)
                .map(|n| format!("Scene {n}"))
                .find(|n| all.iter().all(|s| &s.name != n))
                .unwrap_or_default();
            all.push(Scene {
                name,
                layer: vec![Layer::whole(Kind::RainbowWave.defaults())],
                ..Default::default()
            });
        })
    });
    // the daemon stops a deleted scene that runs, without holding the schedule
    let e = edit_scenes.clone();
    g.on_delete(move |i| {
        e(true, false, &|all| {
            if (i as usize) < all.len() {
                all.remove(i as usize);
            }
        })
    });
    // a scene file is a scenes file with one scene; an import adds every scene in it, renaming
    // one whose name is taken
    const SCENE_FILE: (&str, &str) = ("Shimmer RGB scenes", "toml");
    let weak = ui.as_weak();
    g.on_export(move |i| {
        let Some(s) = scene_at(i) else { return };
        let Some(path) = shimmer_platform::pick_file(true, &format!("{}.toml", s.name), SCENE_FILE)
        else {
            return;
        };
        if let (Err(e), Some(ui)) = (
            shimmer_config::save(&path, &Scenes { scene: vec![s] }),
            weak.upgrade(),
        ) {
            show_problem(&ui, format!("Could not export the scene.\n{e}").into());
        }
    });
    let (e, weak) = (edit_scenes.clone(), ui.as_weak());
    g.on_import(move || {
        let Some(path) = shimmer_platform::pick_file(false, "", SCENE_FILE) else {
            return;
        };
        match shimmer_config::load::<Scenes>(&path) {
            Ok(file) => e(true, false, &|all| {
                for mut s in file.scene.clone() {
                    s.name = views::free_name(all, &s.name);
                    all.push(s);
                }
            }),
            Err(err) => {
                if let Some(ui) = weak.upgrade() {
                    show_problem(&ui, format!("Could not import scenes.\n{err}").into());
                }
            }
        }
    });
    let e = edit_scenes.clone();
    g.on_rename(move |i, name| {
        let (i, name) = (i.max(0) as usize, name.trim());
        if name.is_empty() {
            return; // the scene keeps its name
        }
        e(false, true, &|all| {
            if i < all.len() && all[i].name != name {
                all[i].name = views::free_name(all, name);
            }
        })
    });
    let a = api.clone();
    g.on_run(move |i| {
        if let Some(scene) = scene_at(i) {
            a.send(Command::Scene(Some(scene)));
        }
    });
    let a = api.clone();
    g.on_stop(move || a.send(Command::Scene(None)));
    let e = edit_scenes.clone();
    g.on_add_layer(move |i| {
        PICKED.with_borrow_mut(Vec::clear); // picks name layers by place
        e(true, true, &|all| {
            all.get_mut(i.max(0) as usize).into_iter().for_each(|s| {
                s.layer.insert(0, Layer::whole(Kind::Twinkle.defaults()));
                s.renumber(|j| Some(j + 1));
            })
        })
    });
    let e = edit_scenes.clone();
    g.on_remove_layer(move |i, j| {
        PICKED.with_borrow_mut(Vec::clear);
        e(true, true, &|all| {
            if let Some(s) = all
                .get_mut(i.max(0) as usize)
                .filter(|s| (j as usize) < s.layer.len())
            {
                let j = j as usize;
                s.layer.remove(j);
                s.renumber(|k| match k.cmp(&j) {
                    std::cmp::Ordering::Less => Some(k),
                    std::cmp::Ordering::Equal => None,
                    std::cmp::Ordering::Greater => Some(k - 1),
                });
            }
        })
    });
    let e = edit_scenes.clone();
    g.on_move_layer(move |i, j, d| {
        PICKED.with_borrow_mut(Vec::clear);
        e(true, true, &|all| {
            let Some(s) = all.get_mut(i.max(0) as usize) else {
                return;
            };
            let to = j + d;
            if j >= 0 && to >= 0 && (j as usize) < s.layer.len() && (to as usize) < s.layer.len() {
                let (j, to) = (j as usize, to as usize);
                s.layer.swap(j, to);
                s.renumber(|k| {
                    Some(if k == j {
                        to
                    } else if k == to {
                        j
                    } else {
                        k
                    })
                });
            }
        })
    });
    let (e, weak) = (edit_scenes.clone(), ui.as_weak());
    g.on_set_layer(move |i, j, view| {
        let (i, j) = (i.max(0) as usize, j.max(0) as usize);
        let Some(old) = scene_at(i as i32).and_then(|s| s.layer.get(j).copied()) else {
            return;
        };
        let new = layer_from(&view, &old);
        e(false, true, &|all| all[i].layer[j] = new);
        // updated in place, so a slider being dragged keeps its hold
        let Some(ui) = weak.upgrade() else { return };
        let g = ui.global::<SceneState>();
        if let Some(row) = g.get_scenes().row_data(i) {
            row.layers.set_row_data(j, layer_view(&new));
        }
        // another effect: other settings, and no part chosen
        if new.effect.kind != old.effect.kind {
            g.set_part(-1);
            if let Some(scene) = scene_at(i as i32) {
                show_details(&ui, &scene);
            }
        }
    });
    let (e, weak) = (edit_scenes.clone(), ui.as_weak());
    g.on_set_layer_param(move |i, j, k, v, c| {
        let (i, j) = (i.max(0) as usize, j.max(0) as usize);
        let (Some(mut l), Some(ui)) = (
            scene_at(i as i32).and_then(|s| s.layer.get(j).copied()),
            weak.upgrade(),
        ) else {
            return;
        };
        set_param(&mut l.effect, k, v, c);
        e(false, true, &|all| all[i].layer[j] = l);
        let g = ui.global::<SceneState>();
        if let Some(row) = g.get_scenes().row_data(i) {
            row.layers.set_row_data(j, layer_view(&l));
        }
        // the panel in place, so a slider being dragged keeps its hold; anew when its rows change
        if g.get_layer() == j as i32 {
            let bit = usize::try_from(g.get_part())
                .ok()
                .and_then(|p| part_views(&l.effect).get(p).map(|p| p.bit as u8));
            if !refresh_rows(&g.get_details(), detail_rows(&l.effect, bit)) {
                if let Some(scene) = scene_at(i as i32) {
                    show_details(&ui, &scene);
                }
            }
        }
    });
    let e = edit_scenes.clone();
    g.on_set_layer_space(move |i, j, id| {
        e(true, true, &|all| {
            if let Some(l) = all
                .get_mut(i.max(0) as usize)
                .and_then(|s| s.layer.get_mut(j.max(0) as usize))
            {
                l.space = u16::try_from(id).ok();
            }
        });
    });
    let (e, weak) = (edit_scenes.clone(), ui.as_weak());
    g.on_set_area(move |i, j, on, x, y, w, h| {
        let (i, j) = (i.max(0) as usize, j.max(0) as usize);
        let area = area_from(on, x, y, w, h);
        e(false, true, &|all| {
            if let Some(l) = all.get_mut(i).and_then(|s| s.layer.get_mut(j)) {
                (l.area, l.space) = (area, None);
            }
        });
        // updated in place, like a layer's settings
        let Some(ui) = weak.upgrade() else { return };
        if let (Some(row), Some(l)) = (
            ui.global::<SceneState>().get_scenes().row_data(i),
            scene_at(i as i32).and_then(|s| s.layer.get(j).copied()),
        ) {
            row.layers.set_row_data(j, layer_view(&l));
        }
    });

    // The daemon samples each header's LEDs where the layout puts them; it keeps the last layout,
    // and gets it again on connecting in case the setup changed while it was not running.
    let pending = RefCell::new(Some(on_event));
    let (a, s) = (api.clone(), setup.clone());
    let connect = move || {
        if let Some(on_event) = pending.borrow_mut().take() {
            a.connect(on_event);
            for c in shimmer_api::setup_commands(&s.borrow()) {
                a.send(c);
            }
        }
    };
    // nothing touches a device before the first-run steps reach the scan
    if window.borrow().welcomed {
        connect();
    } else {
        ui.set_first_run(true);
    }
    ui.on_scan(connect);
    ui.on_quit_app(|| {
        let _ = slint::quit_event_loop();
    });
    let weak = ui.as_weak();
    ui.on_check_conflicts(move || {
        let app = shimmer_platform::running(&shimmer_platform::BLOCKING_APPS)
            .ok()
            .flatten()
            .unwrap_or_default();
        let name = shimmer_platform::app_name(&app);
        if let Some(ui) = weak.upgrade() {
            ui.set_conflict(name.into());
        }
    });
    let (a, weak, w, wp) = (
        api.clone(),
        ui.as_weak(),
        window.clone(),
        window_path.clone(),
    );
    ui.on_finish_first_run(move |choice| {
        let first = match choice {
            0 => Some(Kind::RainbowWave.defaults()),
            1 => Some(Kind::ColourCycle.defaults()),
            2 => Some(Effect {
                colour: [255, 232, 200],
                ..Kind::Solid.defaults()
            }),
            _ => None,
        };
        a.send(first.map_or(Command::AllOff, |e| Command::Effect(Some(e))));
        w.borrow_mut().welcomed = true;
        let _ = shimmer_config::save(&wp, &*w.borrow()); // unsaved, the steps show again next time
        if let Some(ui) = weak.upgrade() {
            ui.set_first_run(false);
            ui.set_page(5); // the Devices page: new devices start turned off
        }
    });
    // Closing quits everything when the user chose so; otherwise the first close explains that the
    // lights keep running, and later closes just close.
    let (weak, w, a) = (ui.as_weak(), window.clone(), api.clone());
    ui.window().on_close_requested(move || {
        let Some(ui) = weak.upgrade() else {
            return slint::CloseRequestResponse::HideWindow;
        };
        if w.borrow().quit_on_close {
            a.send(Command::Quit); // nothing is sent before the first run has started the daemon
            return slint::CloseRequestResponse::HideWindow;
        }
        if w.borrow().close_note_shown || ui.get_first_run() {
            return slint::CloseRequestResponse::HideWindow;
        }
        ui.set_close_note(true);
        slint::CloseRequestResponse::KeepWindowShown
    });
    // Settings, Theme and Colour: the saved ones now, others at once when chosen
    let names = |all: Vec<&str>| {
        let all: Vec<slint::SharedString> = all.into_iter().map(Into::into).collect();
        slint::ModelRc::new(VecModel::from(all))
    };
    ui.set_looks(names(themes::LOOKS.to_vec()));
    ui.set_colours(names(themes::COLOURS.iter().map(|c| c.0).collect()));
    let dress: Rc<dyn Fn()> = {
        let (w, weak) = (window.clone(), ui.as_weak());
        Rc::new(move || {
            let (Some(ui), w) = (weak.upgrade(), w.borrow()) else {
                return;
            };
            let look = themes::LOOKS.iter().position(|l| *l == w.look).unwrap_or(0);
            let colour = themes::index(&w.theme);
            themes::apply(&ui, colour, look, w.light);
            ui.set_look(look as i32);
            ui.set_colour_index(colour as i32);
        })
    };
    dress();
    let change: Rc<dyn Fn(&dyn Fn(&mut WindowState))> = {
        let (w, wp) = (window.clone(), window_path.clone());
        Rc::new(move |f| {
            f(&mut w.borrow_mut());
            dress();
            let _ = shimmer_config::save(&wp, &*w.borrow());
        })
    };
    let c = change.clone();
    ui.on_set_look(move |i| {
        let look = themes::LOOKS[(i.max(0) as usize).min(themes::LOOKS.len() - 1)];
        c(&|w| w.look = look.into());
    });
    let c = change.clone();
    ui.on_pick_colour(move |i| {
        let i = (i.max(0) as usize).min(themes::COLOURS.len() - 1);
        c(&|w| w.theme = themes::COLOURS[i].0.into());
    });
    ui.on_set_light(move |light| change(&|w| w.light = light));
    ui.global::<Units>().set_inches(window.borrow().inches);
    let (w, wp, weak) = (window.clone(), window_path.clone(), ui.as_weak());
    ui.global::<Units>().on_set(move |inches| {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Units>().set_inches(inches);
        }
        w.borrow_mut().inches = inches;
        let _ = shimmer_config::save(&wp, &*w.borrow());
    });
    // Settings, Performance: the window's choices are saved here, the frame rate by the daemon
    let p = ui.global::<Performance>();
    p.set_gpu(window.borrow().gpu);
    p.set_gpu_now(gpu);
    p.set_show_resources(!window.borrow().hide_resources);
    p.set_warn_growth(!window.borrow().quiet_growth);
    let (w, wp, weak) = (window.clone(), window_path.clone(), ui.as_weak());
    p.on_save(move || {
        let Some(ui) = weak.upgrade() else { return };
        let p = ui.global::<Performance>();
        let mut w = w.borrow_mut();
        (w.gpu, w.hide_resources, w.quiet_growth) =
            (p.get_gpu(), !p.get_show_resources(), !p.get_warn_growth());
        let _ = shimmer_config::save(&wp, &*w);
    });
    let a = api.clone();
    p.on_set_frame_rate(move |fps| a.send(Command::FrameRate(fps.clamp(10, 60) as u8)));
    ui.set_on_close(i32::from(window.borrow().quit_on_close));
    let (w, wp) = (window.clone(), window_path.clone());
    ui.on_set_on_close(move |i| {
        w.borrow_mut().quit_on_close = i == 1;
        let _ = shimmer_config::save(&wp, &*w.borrow());
    });
    let (weak, w, wp) = (ui.as_weak(), window.clone(), window_path.clone());
    ui.on_close_window(move || {
        w.borrow_mut().close_note_shown = true;
        let _ = shimmer_config::save(&wp, &*w.borrow());
        if let Some(ui) = weak.upgrade() {
            let _ = ui.hide();
        }
    });
    show_layout(&ui, &mut setup.borrow_mut());
    // The Layout page draws what the devices show: the layers as a picture, and each LED filled
    // with the colour it gets. Drawn here with the same code, not sent by the daemon, on the
    // devices' effect clock (`Event::EffectTime`), so it shows the moment the LEDs show. The same timer
    // plays the effect of the Effects tile under the mouse pointer, and the selected scene on the
    // Scenes page over that scene's layout.
    let preview = slint::Timer::default();
    let (weak, setup_now) = (ui.as_weak(), setup.clone());
    let (mut canvas, mut picture) = (
        shimmer_canvas::Canvas::default(),
        shimmer_canvas::Canvas::default(),
    );
    // the tile under the mouse and when it came there: it plays from its first frame
    let mut hovered = (-1, std::time::Instant::now());
    let mut glowed = std::time::Instant::now() - std::time::Duration::from_secs(2);
    preview.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(33),
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let page = if ui.window().is_visible() && !ui.window().is_minimized() {
                ui.get_page()
            } else {
                -1
            };
            // Effects page: the tile under the mouse plays its effect with the default settings;
            // those that listen, look or measure stay still (their input runs only in the background
            // program)
            let e = ui.global::<EffectState>();
            let tile = (page == 1)
                .then(|| e.get_hovered())
                .and_then(|i| Some((i, *Kind::ALL.get(usize::try_from(i).ok()?)?)))
                .filter(|(_, k)| !k.follows_input());
            e.set_live_for(tile.map_or(-1, |(i, _)| i));
            if hovered.0 != e.get_live_for() {
                hovered = (e.get_live_for(), std::time::Instant::now());
            }
            let scene = (page == 3)
                .then(|| scene_at(ui.global::<SceneState>().get_selected()))
                .flatten();
            let layers = if let Some((_, k)) = tile {
                vec![Layer::whole(k.defaults())]
            } else if let Some(s) = &scene {
                s.layer.clone()
            } else if matches!(page, 0 | 2) {
                let none = Scenes::default();
                SCENES.with_borrow(|sc| {
                    let sc = sc.as_ref().unwrap_or(&none);
                    let own = RUNNING.with_borrow(|r| {
                        match r
                            .as_ref()
                            .and_then(|n| sc.scene.iter().find(|s| &s.name == n))
                        {
                            Some(s) => s.layer.clone(),
                            None => EFFECT
                                .get()
                                .map_or_else(Vec::new, |e| effect_layers(&setup_now.borrow(), e)),
                        }
                    });
                    SCHEDULE.with_borrow(|(s, active, held_at)| {
                        layers_now(
                            scheduled(s, *active, RULE.get(), *held_at).map(|(l, _)| l),
                            own,
                            sc,
                        )
                    })
                })
            } else {
                Vec::new()
            };
            // the canvases a page shows: the Layout page every one on its tile (each canvas shows
            // its part), the Scenes page the one it picks, Home the main one
            let layers = if tile.is_some() {
                layers
            } else if page == 2 {
                shimmer_scenes::on_tiles(&layers, &setup_now.borrow().tiles_of(""))
            } else {
                let shown = if page == 3 {
                    let g = ui.global::<SceneState>();
                    g.get_canvas_ids().row_data(g.get_canvas().max(0) as usize)
                } else {
                    None
                };
                on_canvas(&layers, u16::try_from(shown.unwrap_or(0)).unwrap_or(0))
            };
            let s = ui.global::<LayoutState>();
            if tile.is_none() && scene.is_none() {
                s.set_previewing(!layers.is_empty());
            }
            if layers.is_empty() && scene.is_none() {
                return;
            }
            let t = match tile {
                Some(_) => hovered.1.elapsed().as_secs_f64(),
                None => shimmer_api::effect_time(),
            };
            shimmer_scenes::draw(
                &layers,
                t,
                &shimmer_canvas::Samples::new([]),
                1,
                &mut canvas,
                &mut [],
                &mut [],
                Some(&mut picture),
            );
            if tile.is_some() {
                e.set_live(canvas_image(&picture));
                return;
            }
            if scene.is_some() {
                let g = ui.global::<SceneState>();
                g.set_preview(canvas_image(&picture));
                let lit = SCENE_SETUP.with_borrow_mut(|s| {
                    let layers = shimmer_scenes::on_tiles(&layers, &s.tiles_of(""));
                    lit_leds(s, &layers, t, &mut canvas)
                });
                colour_dots(&g.get_items(), |h, led| lit_at(&lit, h, led));
                return;
            }
            s.set_preview(canvas_image(&picture));
            // the window's background light follows the lights, eased over 1.5 s
            if glowed.elapsed() >= std::time::Duration::from_millis(1500) {
                glowed = std::time::Instant::now();
                let [l, m, r] = views::glow_colours(&picture);
                let g = ui.global::<Glow>();
                (g.set_left(l), g.set_middle(m), g.set_right(r));
            }
            let lit = lit_leds(&mut setup_now.borrow_mut(), &layers, t, &mut canvas);
            colour_dots(&s.get_items(), |h, led| lit_at(&lit, h, led));
        },
    );

    // Header components: every change is saved at once; the Devices list is rebuilt when ranges
    // move; the layout follows every change.
    type Change<'a> = &'a dyn Fn(&mut Vec<Component>);
    let edit: Rc<dyn Fn(i32, bool, Change)> = {
        let (setup, headers, weak, path, blinking, api) = (
            setup.clone(),
            headers.clone(),
            ui.as_weak(),
            path.clone(),
            blinking.clone(),
            api.clone(),
        );
        let (send_layouts, show_canvas) = (send_layouts.clone(), show_canvas.clone());
        Rc::new(move |number, rebuild, change| {
            let n = header_number(number);
            let mut s = setup.borrow_mut();
            if !RESTORING.get() {
                HISTORY.with_borrow_mut(|h| h.record(&s));
            }
            change(&mut s.header_mut(n).component);
            s.place_lit();
            let Some(ui) = weak.upgrade() else { return };
            if let Err(e) = shimmer_config::save(&path, &*s) {
                show_problem(&ui, format!("Could not save the setup.\n{e}").into());
            }
            if rebuild {
                if let Some(i) = row_of(&*headers, n) {
                    headers.set_row_data(i, header_view(&mut s, n, &blinking.lock().unwrap()));
                }
            }
            let placing = s.placing("");
            api.send(Command::Layout {
                header: n,
                layout: String::new(),
                points: s.header_mut(n).points(&placing),
                sizes: s.header_mut(n).sizes(&placing),
                slices: s.header_mut(n).slices(&placing),
            });
            api.send(shimmer_api::balance(s.header_mut(n), &placing));
            show_layout(&ui, &mut s);
            HISTORY.with_borrow(|h| {
                ui.global::<LayoutState>().set_can_undo(!h.undo.is_empty());
                ui.global::<LayoutState>().set_can_redo(!h.redo.is_empty());
            });
            // the scenes' own layouts hold the same components
            drop(s);
            send_layouts(Some(n));
            show_canvas(true);
        })
    };
    // Network devices: a change to the list (add, remove, name, address) is saved, the Devices
    // list rebuilt, and the list with each device's LEDs sent to the daemon.
    let change_network: Rc<dyn Fn(&dyn Fn(&mut Setup))> = {
        let (setup, headers, weak, path, blinking, api) = (
            setup.clone(),
            headers.clone(),
            ui.as_weak(),
            path.clone(),
            blinking.clone(),
            api.clone(),
        );
        Rc::new(move |op| {
            let mut s = setup.borrow_mut();
            op(&mut s);
            s.place_lit();
            let Some(ui) = weak.upgrade() else { return };
            if let Err(e) = shimmer_config::save(&path, &*s) {
                show_problem(&ui, format!("Could not save the setup.\n{e}").into());
            }
            let views = header_views(&mut s, &blinking.lock().unwrap());
            ui.set_device_counts(device_counts(&views).into());
            headers.set_vec(views);
            set_targets(&ui, &mut s);
            set_counts(&ui, &s);
            SCENES.with_borrow(|all| all.iter().for_each(|all| show_scenes(&ui, all)));
            api.send(Command::Network(s.network()));
            api.send(Command::Writes(s.writes()));
            api.send(Command::Models(s.models()));
            let placing = s.placing("");
            for (n, _) in s.network() {
                let h = s.header_mut(n);
                api.send(Command::Layout {
                    header: n,
                    layout: String::new(),
                    points: h.points(&placing),
                    sizes: h.sizes(&placing),
                    slices: h.slices(&placing),
                });
                api.send(shimmer_api::balance(h, &placing));
            }
            show_layout(&ui, &mut s);
        })
    };
    let (c, s) = (change_network.clone(), setup.clone());
    ADD_ZONES.set(Some(Box::new(
        move |prefix, zones, untested, risky, sources, saves, models, mono| {
            let apply = |s: &mut Setup| {
                let added = s.add_zones(prefix, zones);
                let usb = prefix == shimmer_config::USB;
                (usb && s.set_untested(untested))
                    | (usb && s.set_risks(risky))
                    | (usb && s.set_sources(sources))
                    | (usb && s.set_saves(saves))
                    | (usb && s.set_models(models))
                    | (usb && s.set_mono(mono))
                    || added
            };
            if apply(&mut s.borrow().clone()) {
                c(&|s| {
                    apply(s);
                });
            }
        },
    )));
    let (c, weak) = (change_network.clone(), ui.as_weak());
    ui.on_add_network(move || {
        let added = std::cell::Cell::new(None);
        c(&|s| added.set(s.add_network()));
        if let (Some(ui), None) = (weak.upgrade(), added.get()) {
            show_problem(
                &ui,
                format!(
                    "Shimmer RGB streams to at most {} network devices.",
                    shimmer_config::MAX_NETWORK
                )
                .into(),
            );
        }
    });
    let c = change_network.clone();
    ui.on_edit_network(move |n, name, address| {
        let (name, address) = (name.trim().to_string(), address.trim().to_string());
        c(&|s| {
            let h = s.header_mut(header_number(n));
            (h.name, h.address) = (name.clone(), address.clone());
        });
    });
    // lights found on the network, those set up already left out
    use shimmer_devices::smart::{self, Maker, find};
    let g = ui.global::<NetworkState>();
    let weak = ui.as_weak();
    g.on_find(move || {
        let Some(ui) = weak.upgrade() else { return };
        let g = ui.global::<NetworkState>();
        if g.get_searching() {
            return;
        }
        g.set_searching(true);
        g.set_unpaired(false);
        let weak = weak.clone();
        std::thread::spawn(move || {
            let lights = find::find();
            let _ = weak.upgrade_in_event_loop(move |ui| {
                NEAR.set(lights);
                ui.global::<NetworkState>().set_searching(false);
                ui.global::<NetworkState>().set_searched(true);
                ui.global::<NetworkState>().invoke_show();
            });
        });
    });
    let (s, weak) = (setup.clone(), ui.as_weak());
    g.on_show(move || {
        let Some(ui) = weak.upgrade() else { return };
        let s = s.borrow();
        let known = |f: &find::Found| {
            let same = |h: &shimmer_config::HeaderSetup| {
                smart::key_name(&h.address) == smart::key_name(&f.address)
            };
            s.header.iter().any(same)
        };
        NEAR.with_borrow_mut(|f| f.retain(|f| !known(f)));
        let rows = NEAR.with_borrow(|f| f.iter().map(views::network_light).collect::<Vec<_>>());
        ui.global::<NetworkState>()
            .set_found(slint::ModelRc::new(VecModel::from(rows)));
    });
    // the output becomes the light, each of its parts a component
    let (c, weak) = (change_network.clone(), ui.as_weak());
    let become_light: Rc<dyn Fn(i32, &find::Found)> = Rc::new(move |n, light| {
        c(&|s| {
            let h = s.header_mut(header_number(n));
            (h.name, h.address) = (light.name.clone(), light.address.clone());
            // WLED was tried on the real thing
            h.untested = light.maker.is_some();
            h.component = light.parts.iter().map(views::component_of).collect();
        });
        if let Some(ui) = weak.upgrade() {
            ui.global::<NetworkState>().invoke_show();
        }
    });
    let keys_path = shimmer_platform::config_dir()?.join(shimmer_config::KEYS);
    // pairing: asked every second for a minute, until the button on the light was pressed
    let stopped = Arc::new(AtomicBool::new(false));
    let (b, weak, stop, keys) = (
        become_light.clone(),
        ui.as_weak(),
        stopped.clone(),
        keys_path.clone(),
    );
    PAIRED.set(Some(b.clone()));
    g.on_use(move |n, i| {
        let (Some(light), Some(ui)) = (
            NEAR.with_borrow(|f| f.get(i.max(0) as usize).cloned()),
            weak.upgrade(),
        ) else {
            return;
        };
        let Some(maker) = light.maker.filter(|m| m.pairs()) else {
            return b(n, &light);
        };
        let g = ui.global::<NetworkState>();
        g.set_unpaired(false);
        g.set_pairing(match maker {
            Maker::Nanoleaf => "Hold the power button on the controller for 5 to 7 seconds, until its lights flash.",
            _ => "Press the round button on top of the bridge.",
        }.into());
        stop.store(false, Relaxed);
        let (weak, stop, keys) = (weak.clone(), stop.clone(), keys.clone());
        std::thread::spawn(move || {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
            let mut paired = None;
            while paired.is_none() && !stop.load(Relaxed) && std::time::Instant::now() < until {
                paired = views::pair(&light, &keys);
                std::thread::sleep(std::time::Duration::from_millis(1000));
            }
            let _ = weak.upgrade_in_event_loop(move |ui| {
                let g = ui.global::<NetworkState>();
                g.set_pairing("".into());
                g.set_unpaired(paired.is_none() && !stop.load(Relaxed));
                if let Some(light) = paired {
                    PAIRED.with_borrow(|p| p.iter().for_each(|p| p(n, &light)));
                }
            });
        });
    });
    g.on_stop_pairing(move || stopped.store(true, Relaxed));
    let (c, esc) = (change_network.clone(), edit_scenes.clone());
    let s = setup.clone();
    ui.on_remove_network(move |n| {
        let n = header_number(n);
        // its key goes with it
        let address = s.borrow_mut().header_mut(n).address.clone();
        if Maker::of(&address).is_some_and(Maker::pairs) {
            let _ = views::keep_key(&keys_path, &address, "");
        }
        // scene layers aimed at it light every output instead (a later device may reuse its number)
        let aimed = SCENES.with_borrow(|s| {
            s.iter()
                .flat_map(|s| &s.scene)
                .flat_map(|s| &s.layer)
                .any(|l| l.target == shimmer_scenes::Target::Header(n))
        });
        if aimed {
            esc(true, true, &|all| {
                all.iter_mut()
                    .flat_map(|s| &mut s.layer)
                    .filter(|l| l.target == shimmer_scenes::Target::Header(n))
                    .for_each(|l| l.target = shimmer_scenes::Target::All)
            });
        }
        c(&|s| {
            s.header
                .retain(|h| h.number != n || n < shimmer_config::FIRST_NETWORK)
        });
    });
    // An output's brightness and on or off: saved and sent at once, as the white balance it scales
    // (a network device turned off leaves the daemon's list, so WLED shows its own lighting)
    let change_output: Rc<dyn Fn(u8, bool, &dyn Fn(&mut shimmer_config::HeaderSetup))> = {
        let (setup, headers, weak, path, blinking, api) = (
            setup.clone(),
            headers.clone(),
            ui.as_weak(),
            path.clone(),
            blinking.clone(),
            api.clone(),
        );
        Rc::new(move |n, rebuild, op| {
            let mut s = setup.borrow_mut();
            op(s.header_mut(n));
            // an output turned on comes onto the canvas
            if s.place_lit() {
                if let Some(ui) = weak.upgrade() {
                    show_layout(&ui, &mut s);
                }
            }
            let Some(ui) = weak.upgrade() else { return };
            if let Err(e) = shimmer_config::save(&path, &*s) {
                show_problem(&ui, format!("Could not save the setup.\n{e}").into());
            }
            if n >= shimmer_config::FIRST_NETWORK {
                api.send(Command::Network(s.network()));
                api.send(Command::Writes(s.writes()));
                api.send(Command::Models(s.models()));
                let placing = s.placing("");
                api.send(Command::Layout {
                    header: n,
                    layout: String::new(),
                    points: s.header_mut(n).points(&placing),
                    sizes: s.header_mut(n).sizes(&placing),
                    slices: s.header_mut(n).slices(&placing),
                });
            }
            let placing = s.placing("");
            api.send(shimmer_api::balance(s.header_mut(n), &placing));
            if let Some(i) = row_of(&*headers, n).filter(|_| rebuild) {
                headers.set_row_data(i, header_view(&mut s, n, &blinking.lock().unwrap()));
                ui.set_device_counts(device_counts(&headers.iter().collect::<Vec<_>>()).into());
            }
        })
    };
    let c = change_output.clone();
    ui.on_set_output_brightness(move |n, v| {
        let v = v.clamp(0, 100) as u8;
        c(header_number(n), false, &|h| {
            h.brightness = (v != 100).then_some(v)
        });
    });
    let c = change_output.clone();
    ui.on_set_output_on(move |n, on| c(header_number(n), true, &|h| h.off = !on));
    let c = change_output.clone();
    ui.on_set_output_write(move |n, on| c(header_number(n), true, &|h| h.write = on));
    let c = change_output.clone();
    ui.on_set_output_model(move |n, i| {
        c(header_number(n), true, &|h| {
            h.model = h.models.get(i as usize).cloned().unwrap_or_default()
        })
    });
    let (c, a) = (change_output.clone(), api.clone());
    ui.on_set_output_kept(move |n, which, value| {
        use shimmer_api::SlashSetting as S;
        c(header_number(n), true, &|h| {
            let Some(key) = h.address.strip_prefix(shimmer_config::USB) else {
                return;
            };
            let (k, on) = (&mut h.kept, value == 1);
            if which == 4 {
                k.open = on;
                return;
            }
            if !k.open {
                return;
            }
            let level = if k.level == 0 { 20 } else { k.level };
            let setting = match which {
                0 => {
                    k.battery = Some(on);
                    S::Battery(on)
                }
                1 => {
                    k.lid = Some(on);
                    S::Lid(on)
                }
                2 => {
                    k.dim = Some(on);
                    S::Dim {
                        on,
                        level,
                        switched: true,
                    }
                }
                _ => {
                    k.level = views::SLASH_LEVELS
                        .get(value as usize)
                        .copied()
                        .unwrap_or(20);
                    // the level goes with the switch's state: one not sent from here goes as off
                    S::Dim {
                        on: *k.dim.get_or_insert(false),
                        level: k.level,
                        switched: false,
                    }
                }
            };
            a.send(Command::Slash {
                key: key.to_string(),
                setting,
            });
        })
    });
    let c = change_output.clone();
    ui.on_set_output_accepted(move |n, yes| {
        c(header_number(n), true, &|h| {
            h.accepted = yes;
            h.off |= !yes;
        })
    });
    // Undo and Redo put a whole earlier setup back through the same edit, header by header.
    let restore = {
        let (e, setup) = (edit.clone(), setup.clone());
        move |undo: bool| {
            let now = setup.borrow().clone();
            let Some(mut back) = HISTORY.with_borrow_mut(|h| h.step(undo, &now)) else {
                return;
            };
            RESTORING.set(true);
            let numbers: Vec<u8> = now
                .numbers()
                .into_iter()
                .filter(|&n| back.header.iter().any(|h| h.number == n))
                .collect();
            for n in numbers {
                let cs = std::mem::take(&mut back.header_mut(n).component);
                e(i32::from(n), true, &|all| *all = cs.clone());
            }
            RESTORING.set(false);
        }
    };
    let r = restore.clone();
    ui.global::<LayoutState>().on_undo(move || r(true));
    ui.global::<LayoutState>().on_redo(move || restore(false));

    // Saved layouts: each change works on a copy of the setup; its places then go through the
    // edit above header by header (saved, sent, shown), and Undo starts afresh.
    let change_layouts = {
        let (e, setup, a) = (edit.clone(), setup.clone(), api.clone());
        Rc::new(move |op: &dyn Fn(&mut Setup) -> bool| {
            let mut next = setup.borrow().clone();
            if !op(&mut next) {
                return false;
            }
            HISTORY.with_borrow_mut(|h| *h = History::default());
            {
                let mut s = setup.borrow_mut();
                (s.layout, s.layouts) = (next.layout.clone(), next.layouts.clone());
                s.backup = next.backup.clone();
            }
            RESTORING.set(true);
            for n in next.numbers() {
                let cs = std::mem::take(&mut next.header_mut(n).component);
                e(i32::from(n), true, &|all| *all = cs.clone());
            }
            RESTORING.set(false);
            a.send(spaces_command(&setup.borrow()));
            true
        })
    };
    let (c, weak) = (change_layouts.clone(), ui.as_weak());
    ui.global::<LayoutState>().on_switch_layout(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        let name = ui
            .global::<LayoutState>()
            .get_layouts()
            .row_data(i.max(0) as usize)
            .unwrap_or_default();
        c(&|s| s.switch_layout(&name));
    });
    let c = change_layouts.clone();
    ui.global::<LayoutState>().on_new_layout(move || {
        c(&|s| {
            s.new_layout();
            true
        });
    });
    let (c, weak, s, e) = (
        change_layouts.clone(),
        ui.as_weak(),
        setup.clone(),
        edit_scenes.clone(),
    );
    ui.global::<LayoutState>().on_rename_layout(move |name| {
        let old = s.borrow().layout_name().to_string();
        if !c(&|s| s.rename_layout(&name)) {
            if let Some(ui) = weak.upgrade() {
                show_problem(
                    &ui,
                    "A layout needs a name that no other layout has.".into(),
                );
            }
            return;
        }
        // the scenes on it follow its new name
        let new = s.borrow().layout_name().to_string();
        if SCENES.with_borrow(|all| all.iter().flat_map(|a| &a.scene).any(|sc| sc.layout == old)) {
            e(false, true, &|all| {
                for sc in all.iter_mut().filter(|sc| sc.layout == old) {
                    sc.layout.clone_from(&new);
                }
            });
        }
    });
    // Canvases of the layout in use: saved, sent with the points they place, and shown
    let edit_spaces: Rc<dyn Fn(&dyn Fn(&mut Setup))> = {
        let (setup, path, a, weak, sl, show) = (
            setup.clone(),
            path.clone(),
            api.clone(),
            ui.as_weak(),
            send_layouts.clone(),
            show_canvas.clone(),
        );
        Rc::new(move |op| {
            let Some(ui) = weak.upgrade() else { return };
            {
                let mut s = setup.borrow_mut();
                op(&mut s);
                if let Err(e) = shimmer_config::save(&path, &*s) {
                    show_problem(&ui, format!("Could not save the setup.\n{e}").into());
                }
                a.send(spaces_command(&s));
                let placing = s.placing("");
                for n in s.numbers() {
                    let h = s.header_mut(n);
                    a.send(Command::Layout {
                        header: n,
                        layout: String::new(),
                        points: h.points(&placing),
                        sizes: h.sizes(&placing),
                        slices: h.slices(&placing),
                    });
                }
                show_layout(&ui, &mut s);
            }
            sl(None); // scenes on this layout by its name
            show(false); // the Scenes page's canvases
        })
    };
    // a setting of a space's own effect: changed in place, so a dragged slider keeps its hold
    let (s, p, a, weak) = (setup.clone(), path.clone(), api.clone(), ui.as_weak());
    ui.global::<LayoutState>()
        .on_space_param(move |id, i, v, c| {
            let Some(ui) = weak.upgrade() else { return };
            let canvases = ui.global::<LayoutState>().get_canvases();
            let Some((r, mut view)) = (0..canvases.row_count())
                .filter_map(|r| canvases.row_data(r).map(|c| (r, c)))
                .find(|(_, c)| c.id == id)
            else {
                return;
            };
            let mut setup = s.borrow_mut();
            let Some(sp) = setup
                .spaces_mut()
                .iter_mut()
                .find(|sp| i32::from(sp.id) == id)
            else {
                return;
            };
            let Some(mut effect) = sp.effect else { return };
            if !views::change_param(&view.params, &mut effect, i, v, c) {
                view.params = views::param_views(&effect);
                canvases.set_row_data(r, view);
            }
            sp.effect = Some(effect);
            if let Err(e) = shimmer_config::save(&p, &*setup) {
                show_problem(&ui, format!("Could not save the setup.\n{e}").into());
            }
            a.send(spaces_command(&setup));
        });
    let (e, weak) = (edit_spaces.clone(), ui.as_weak());
    ui.global::<LayoutState>().on_add_space(move || {
        e(&|s| {
            s.add_space();
        });
        if let Some(ui) = weak.upgrade() {
            let g = ui.global::<LayoutState>();
            g.set_canvas(g.get_canvases().row_count() as i32 - 1);
        }
    });
    let (e, weak) = (edit_spaces.clone(), ui.as_weak());
    ui.global::<LayoutState>().on_rename_space(move |id, name| {
        let ok = std::cell::Cell::new(true);
        e(&|s| ok.set(s.rename_space(id as u16, &name)));
        if !ok.get() {
            if let Some(ui) = weak.upgrade() {
                show_problem(
                    &ui,
                    "A canvas needs a name that no other canvas on this layout has.".into(),
                );
            }
        }
    });
    let (e, weak) = (edit_spaces.clone(), ui.as_weak());
    ui.global::<LayoutState>().on_remove_space(move |id| {
        e(&|s| s.remove_space(id as u16));
        if let Some(ui) = weak.upgrade() {
            ui.global::<LayoutState>().set_canvas(0);
        }
    });
    let e = edit_spaces.clone();
    ui.global::<LayoutState>()
        .on_set_canvas_rect(move |id, x, y, w, h, keep| {
            e(&|s| s.set_canvas_rect(u16::try_from(id).unwrap_or(0), [x, y, w, h], keep));
        });
    let e = edit_spaces.clone();
    ui.global::<LayoutState>()
        .on_set_space_effect(move |id, i| {
            let effect = usize::try_from(i - 1)
                .ok()
                .and_then(|i| Kind::ALL.get(i))
                .map(|k| k.defaults());
            e(&|s| {
                s.spaces_mut()
                    .iter_mut()
                    .filter(|sp| i32::from(sp.id) == id)
                    .for_each(|sp| sp.effect = effect)
            });
        });
    let c = change_layouts.clone();
    ui.global::<LayoutState>().on_auto_arrange(move || {
        c(&|s| {
            s.back_up_layout(backup_label(s, "Auto-arrange"));
            s.auto_arrange()
        });
    });
    let c = change_layouts.clone();
    ui.global::<LayoutState>().on_restore_backup(move |i| {
        c(&|s| s.restore_backup(i.max(0) as usize, backup_label(s, "a restore")));
    });
    ui.global::<LayoutState>().on_delete_layout(move || {
        change_layouts(&|s| s.delete_layout());
    });

    // Scenes canvas: picks, moves and resizes, groups, the layout each scene uses and its parts.
    let g = ui.global::<SceneState>();
    let (weak, show) = (ui.as_weak(), show_canvas.clone());
    g.on_show_scene(move || {
        PICKED.with_borrow_mut(Vec::clear);
        let Some(ui) = weak.upgrade() else { return };
        ui.global::<SceneState>().set_part(-1);
        show(true);
        if let Some(scene) = scene_at(ui.global::<SceneState>().get_selected()) {
            show_details(&ui, &scene);
        }
    });
    let sl = send_layouts.clone();
    g.on_send_layouts(move || sl(None));
    let weak = ui.as_weak();
    g.on_pick(move |kind, a, b, add| {
        let Some(ui) = weak.upgrade() else { return };
        let g = ui.global::<SceneState>();
        let Some(scene) = scene_at(g.get_selected()) else {
            return;
        };
        let item = item_of(kind, a, b);
        let mates = scene.group_of(item);
        let picked = PICKED.with_borrow_mut(|p| {
            if !add {
                *p = mates;
            } else if p.contains(&item) {
                p.retain(|i| !mates.contains(i));
            } else {
                p.extend(
                    mates
                        .into_iter()
                        .filter(|i| !p.contains(i))
                        .collect::<Vec<_>>(),
                );
            }
            p.clone()
        });
        // the panel follows the thing clicked
        match item {
            shimmer_scenes::Item::Layer(j) => {
                g.set_layer(j as i32);
                g.set_part(-1);
            }
            shimmer_scenes::Item::Part(j, bit) => {
                g.set_layer(j as i32);
                let at = scene.layer.get(j).and_then(|l| {
                    part_views(&l.effect)
                        .iter()
                        .position(|p| p.bit == i32::from(bit))
                });
                g.set_part(at.map_or(-1, |i| i as i32));
            }
            shimmer_scenes::Item::Component(..) => {}
        }
        mark_picked(&ui, &scene, &picked);
        if !matches!(item, shimmer_scenes::Item::Component(..)) {
            show_details(&ui, &scene);
        }
    });
    let weak = ui.as_weak();
    g.on_clear_pick(move || {
        PICKED.with_borrow_mut(Vec::clear);
        let Some(ui) = weak.upgrade() else { return };
        if let Some(scene) = scene_at(ui.global::<SceneState>().get_selected()) {
            mark_picked(&ui, &scene, &[]);
        }
    });
    // A component of a scene's layout moved by (dx, dy) mm: through the header edit when the
    // layout is the one in use, else in that saved layout alone.
    let move_components: Rc<dyn Fn(&str, &[(u8, usize)], f32, f32)> = {
        let (setup, path, e, sl, show, weak) = (
            setup.clone(),
            path.clone(),
            edit.clone(),
            send_layouts.clone(),
            show_canvas.clone(),
            ui.as_weak(),
        );
        Rc::new(move |layout, items, dx, dy| {
            // kept on the component's own canvas
            let shift = |p: &mut Place, [w, h]: [f32; 2]| {
                p.x = (p.x + dx).clamp(0.0, w);
                p.y = (p.y + dy).clamp(0.0, h);
            };
            let mut s = in_layout(&setup.borrow(), layout);
            let size = |s: &mut Setup, n: u8, j: usize| {
                let space = s.header_mut(n).component.get(j).map_or(0, |c| c.space);
                s.canvas_size(space)
            };
            if s.layout_name() == setup.borrow().layout_name() {
                for &(n, j) in items {
                    let max = size(&mut s, n, j);
                    e(i32::from(n), false, &|cs| {
                        if let Some(p) = cs.get_mut(j).and_then(|c| c.place.as_mut()) {
                            shift(p, max);
                        }
                    });
                }
                return;
            }
            for &(n, j) in items {
                let max = size(&mut s, n, j);
                if let Some(p) = s
                    .header_mut(n)
                    .component
                    .get_mut(j)
                    .and_then(|c| c.place.as_mut())
                {
                    shift(p, max);
                }
            }
            s.store_layout();
            let saved = {
                let mut real = setup.borrow_mut();
                real.layouts = s.layouts;
                shimmer_config::save(&path, &*real)
            };
            if let (Err(err), Some(ui)) = (saved, weak.upgrade()) {
                show_problem(&ui, format!("Could not save the setup.\n{err}").into());
            }
            sl(None);
            show(true);
        })
    };
    let (e, weak, mc, setup_now) = (
        edit_scenes.clone(),
        ui.as_weak(),
        move_components.clone(),
        setup.clone(),
    );
    g.on_move_picked(move |dx, dy| {
        let Some(ui) = weak.upgrade() else { return };
        let g = ui.global::<SceneState>();
        let i = g.get_selected().max(0) as usize;
        let Some(scene) = scene_at(i as i32) else {
            return;
        };
        let picked = PICKED.with_borrow(Clone::clone);
        let (mut dx, mut dy) = (dx, dy);
        // the first picked box lands on a device edge near it
        let rows: Vec<SceneBox> = g.get_boxes().iter().collect();
        let lead = rows.iter().find(|b| b.picked);
        if let Some(b) = lead.filter(|_| g.get_snap() && !g.get_edit_components()) {
            let devices = SCENE_SETUP.with_borrow_mut(device_rects);
            let (sx, sy) = snap([b.x + dx, b.y + dy, b.w, b.h], &devices, false);
            (dx, dy) = (dx + sx, dy + sy);
        }
        // canvas pixels of the canvas shown to mm of that canvas
        let shown = g
            .get_canvas_ids()
            .row_data(g.get_canvas().max(0) as usize)
            .map_or(0, |id| u16::try_from(id).unwrap_or(0));
        let mut layout = in_layout(&setup_now.borrow(), &scene.layout);
        let [w, h] = layout.canvas_size(shown);
        let (across, down) = (
            w / shimmer_canvas::WIDTH as f32,
            h / shimmer_canvas::HEIGHT as f32,
        );
        // all stop where the first of them meets the canvas's edge: boxes whole, components by
        // their middle
        let mut held: Vec<[f32; 4]> = (rows.iter().filter(|b| b.picked))
            .map(|b| [b.x, b.y, b.w, b.h])
            .collect();
        for item in &picked {
            if let shimmer_scenes::Item::Component(n, j) = *item {
                let place = layout.header_mut(n).component.get(j).and_then(|c| c.place);
                held.extend(place.map(|p| [p.x / across, p.y / down, 0.0, 0.0]));
            }
        }
        (dx, dy) = kept_together(&held, dx, dy);
        let parts: Vec<_> = picked
            .iter()
            .filter(|i| !matches!(i, shimmer_scenes::Item::Component(..)))
            .copied()
            .collect();
        if !parts.is_empty() {
            e(true, true, &|all| {
                let Some(s) = all.get_mut(i) else { return };
                for &item in &parts {
                    move_item(s, item, |[x, y, w, h]| [x + dx, y + dy, w, h]);
                }
            });
        }
        let components: Vec<(u8, usize)> = picked
            .iter()
            .filter_map(|i| match *i {
                shimmer_scenes::Item::Component(n, j) => Some((n, j)),
                _ => None,
            })
            .collect();
        if !components.is_empty() {
            mc(&scene.layout, &components, dx * across, dy * down);
        }
    });
    let (e, weak) = (edit_scenes.clone(), ui.as_weak());
    g.on_resize(move |kind, a, b, w, h| {
        let Some(ui) = weak.upgrade() else { return };
        let g = ui.global::<SceneState>();
        let i = g.get_selected().max(0) as usize;
        let rows: Vec<SceneBox> = g.get_boxes().iter().collect();
        let (mut w, mut h) = (w, h);
        if let Some(old) = rows.iter().find(|r| (r.kind, r.a, r.b) == (kind, a, b)) {
            if g.get_snap() {
                let devices = SCENE_SETUP.with_borrow_mut(device_rects);
                let (sw, sh) = snap([old.x, old.y, w, h], &devices, true);
                (w, h) = (w + sw, h + sh);
            }
        }
        e(true, true, &|all| {
            if let Some(s) = all.get_mut(i) {
                move_item(s, item_of(kind, a, b), |[x, y, _, _]| [x, y, w, h]);
            }
        });
    });
    let (e, weak) = (edit_scenes.clone(), ui.as_weak());
    g.on_group(move || {
        let picked = PICKED.with_borrow(Clone::clone);
        let Some(ui) = weak.upgrade() else { return };
        let i = ui.global::<SceneState>().get_selected().max(0) as usize;
        e(false, false, &|all| {
            if let Some(s) = all.get_mut(i) {
                for g in &mut s.group {
                    g.retain(|t| !picked.contains(t));
                }
                s.group.push(picked.clone());
                s.group.retain(|g| g.len() > 1);
            }
        });
    });
    let (e, weak) = (edit_scenes.clone(), ui.as_weak());
    g.on_ungroup(move || {
        let picked = PICKED.with_borrow(Clone::clone);
        let Some(ui) = weak.upgrade() else { return };
        let i = ui.global::<SceneState>().get_selected().max(0) as usize;
        e(false, false, &|all| {
            if let Some(s) = all.get_mut(i) {
                s.group.retain(|g| !g.iter().any(|t| picked.contains(t)));
            }
        });
    });
    let (e, s, sl, show) = (
        edit_scenes.clone(),
        setup.clone(),
        send_layouts.clone(),
        show_canvas.clone(),
    );
    g.on_set_layout(move |i, at| {
        let names = s.borrow().layout_names();
        let name = usize::try_from(at - 1)
            .ok()
            .and_then(|k| names.get(k).cloned())
            .unwrap_or_default();
        e(false, true, &|all| {
            if let Some(sc) = all.get_mut(i.max(0) as usize) {
                sc.layout.clone_from(&name);
            }
        });
        sl(None);
        show(true);
    });
    // a copy of the scene's layout for it alone, named after the scene where that name is free
    let (e, s, sl, path, weak, show) = (
        edit_scenes.clone(),
        setup.clone(),
        send_layouts.clone(),
        path.clone(),
        ui.as_weak(),
        show_canvas.clone(),
    );
    g.on_new_layout(move |i| {
        let Some(scene) = scene_at(i) else { return };
        let mut copy = in_layout(&s.borrow(), &scene.layout);
        copy.new_layout();
        copy.rename_layout(&scene.name);
        let name = copy.layout_name().to_string();
        let saved = {
            let mut real = s.borrow_mut();
            real.layouts = copy.layouts;
            let saved = shimmer_config::save(&path, &*real);
            if let Some(ui) = weak.upgrade() {
                show_layout(&ui, &mut real);
            }
            saved
        };
        if let (Err(err), Some(ui)) = (saved, weak.upgrade()) {
            show_problem(&ui, format!("Could not save the setup.\n{err}").into());
        }
        e(false, true, &|all| {
            if let Some(sc) = all.get_mut(i.max(0) as usize) {
                sc.layout.clone_from(&name);
            }
        });
        sl(None);
        show(true);
    });
    let (e, weak) = (edit_scenes.clone(), ui.as_weak());
    g.on_move_part(move |i, j, bit, up| {
        let (i, j, bit) = (i.max(0) as usize, j.max(0) as usize, bit.max(0) as u8);
        e(true, true, &|all| {
            if let Some(l) = all.get_mut(i).and_then(|s| s.layer.get_mut(j)) {
                l.effect.move_part(bit, up);
            }
        });
        // the moved part stays chosen
        let (Some(ui), Some(l)) = (
            weak.upgrade(),
            scene_at(i as i32).and_then(|s| s.layer.get(j).copied()),
        ) else {
            return;
        };
        let g = ui.global::<SceneState>();
        if g.get_layer() == j as i32 {
            let at = part_views(&l.effect)
                .iter()
                .position(|p| p.bit == i32::from(bit));
            g.set_part(at.map_or(-1, |k| k as i32));
            if let Some(scene) = scene_at(i as i32) {
                show_details(&ui, &scene);
            }
        }
    });
    let e = edit_scenes.clone();
    g.on_set_part_place(move |i, j, bit, whole, x, y, w, h| {
        let b = if whole {
            WHOLE
        } else if [x, y, w, h] == WHOLE {
            [80.0, 50.0, 160.0, 100.0]
        } else {
            [x, y, w, h]
        };
        e(true, true, &|all| {
            if let Some(s) = all.get_mut(i.max(0) as usize) {
                move_item(s, item_of(1, j, bit), |_| b);
            }
        });
    });

    // Layout page: each change is a change to the component's place.
    let place = |e: &Rc<dyn Fn(i32, bool, Change)>, n: i32, j: i32, p: Option<Place>| {
        e(n, false, &|cs| {
            if let Some(c) = cs.get_mut(j.max(0) as usize) {
                c.place = p;
                c.off_canvas &= p.is_none();
            }
        })
    };
    let layout = ui.global::<LayoutState>();
    // placed in the middle of the canvas the page shows
    let (e, weak, s) = (edit.clone(), ui.as_weak(), setup.clone());
    layout.on_place(move |n, j| {
        let shown = weak.upgrade().and_then(|ui| {
            let g = ui.global::<LayoutState>();
            g.get_canvases().row_data(g.get_canvas().max(0) as usize)
        });
        let id = shown.map_or(0, |c| u16::try_from(c.id).unwrap_or(0));
        let [w, h] = s.borrow().canvas_size(id);
        let centre = Place {
            x: w / 2.0,
            y: h / 2.0,
            ..Place::CENTRE
        };
        e(n, false, &|cs| {
            if let Some(c) = cs.get_mut(j.max(0) as usize) {
                (c.place, c.off_canvas, c.space) = (Some(centre), false, id);
            }
        })
    });
    // a component moves to another canvas, where it keeps its place
    let e = edit.clone();
    layout.on_set_component_space(move |n, j, id| {
        e(n, false, &|cs| {
            if let Some(c) = cs.get_mut(j.max(0) as usize) {
                c.space = u16::try_from(id).unwrap_or(0);
            }
        })
    });
    let e = edit.clone();
    layout.on_remove(move |n, j| {
        e(n, false, &|cs| {
            if let Some(c) = cs.get_mut(j.max(0) as usize) {
                (c.place, c.off_canvas) = (None, true);
            }
        })
    });
    // the width and height in mm of the canvas a component sits on
    let canvas_of = |s: &Rc<RefCell<Setup>>, n: i32, j: i32| {
        let mut s = s.borrow_mut();
        let space = s
            .header_mut(header_number(n))
            .component
            .get(j.max(0) as usize)
            .map_or(0, |c| c.space);
        s.canvas_size(space)
    };
    let placed = |s: &Rc<RefCell<Setup>>, n: i32, j: i32| {
        s.borrow_mut()
            .header_mut(header_number(n))
            .component
            .get(j.max(0) as usize)
            .and_then(|c| c.place)
    };
    let (e, weak, s) = (edit.clone(), ui.as_weak(), setup.clone());
    layout.on_moved(move |n, j, x, y| {
        let snap = weak
            .upgrade()
            .is_some_and(|ui| ui.global::<LayoutState>().get_snap());
        let at =
            |v: f32, max: f32| (if snap { (v / 10.0).round() * 10.0 } else { v }).clamp(0.0, max);
        let Some(old) = placed(&s, n, j) else { return };
        // dropped on another canvas: it moves there
        let space = s
            .borrow_mut()
            .header_mut(header_number(n))
            .component
            .get(j.max(0) as usize)
            .map_or(0, |c| c.space);
        let (to, x, y) = s.borrow().canvas_at(space, x, y);
        let [w, h] = s.borrow().canvas_size(to);
        let p = Place {
            x: at(x, w),
            y: at(y, h),
            ..old
        };
        e(n, false, &|cs| {
            if let Some(c) = cs.get_mut(j.max(0) as usize) {
                (c.place, c.space) = (Some(p), to);
            }
        });
    });
    let (e, s) = (edit.clone(), setup.clone());
    layout.on_set(move |n, j, x, y, rotation, sx, sy| {
        // a negative width mirrors the shape; the size stays between a tenth and ten times
        let size = |v: f32| v.signum() * v.abs().clamp(0.1, 10.0);
        let Some(old) = placed(&s, n, j) else { return };
        let [w, h] = canvas_of(&s, n, j);
        let p = Place {
            x: x.clamp(0.0, w),
            y: y.clamp(0.0, h),
            rotation: rotation.rem_euclid(360.0),
            scale_x: size(sx),
            scale_y: sy.clamp(0.1, 10.0),
            ..old
        };
        place(&e, n, j, Some(p));
    });
    // LED editor: each change is a change to the component's LED spots
    let component =
        |e: &Rc<dyn Fn(i32, bool, Change)>, n: i32, j: i32, change: &dyn Fn(&mut Component)| {
            e(n, false, &|cs| {
                if let Some(c) = cs.get_mut(j.max(0) as usize) {
                    change(c);
                }
            })
        };
    let e = edit.clone();
    layout.on_set_led_size(move |n, j, mm| {
        let mm = mm.clamp(
            0.0,
            2.0 * shimmer_canvas::MAX_RADIUS * shimmer_canvas::MM_PER_PX,
        );
        component(&e, n, j, &|c| {
            // a round patch under one pixel wide is one point; a zone grows by any amount
            let least = if c.slices {
                0.5
            } else {
                shimmer_canvas::MM_PER_PX
            };
            c.led_size = (mm >= least).then_some(mm)
        });
    });
    let e = edit.clone();
    layout.on_set_slices(move |n, j, on| component(&e, n, j, &|c| c.slices = on));
    // ── A backlight's zones ──
    // the shape of the canvas a component sits on, which its zones are shared out by
    let shape_of = move |s: &Rc<RefCell<Setup>>, n: i32, j: i32| {
        let [w, h] = canvas_of(s, n, j);
        w / h
    };
    type Zones<'a> = &'a dyn Fn(&mut Backlight);
    let zones: Rc<dyn Fn(i32, i32, Zones)> = {
        let (e, s) = (edit.clone(), setup.clone());
        Rc::new(move |n, j, change| {
            let shape = shape_of(&s, n, j);
            component(&e, n, j, &|c| {
                if c.kind == backlight::KIND {
                    change(
                        c.backlight
                            .get_or_insert_with(|| Backlight::new(c.leds, shape)),
                    );
                }
            })
        })
    };
    // the edge held: its component, the component and its zones before, and when its zone was lit last
    struct Held {
        at: (i32, i32),
        before: Component,
        zones: Backlight,
        edge: backlight::Edge,
        lit: Option<std::time::Instant>,
    }
    let held: Rc<RefCell<Option<Held>>> = Rc::default();
    let (h, s) = (held.clone(), setup.clone());
    layout.on_back_grab(move |n, j, side, zone, end| {
        let at = |v: i32| v.max(0) as usize;
        let before = (s.borrow_mut().header_mut(header_number(n)).component)
            .get(at(j))
            .cloned();
        *h.borrow_mut() = before.and_then(|before| {
            Some(Held {
                at: (n, j),
                zones: before.zones()?,
                before,
                edge: backlight::Edge {
                    side: at(side),
                    zone: at(zone),
                    end: at(end),
                },
                lit: None,
            })
        });
    });
    let (h, s, weak, a) = (held.clone(), setup.clone(), ui.as_weak(), api.clone());
    layout.on_back_pull(move |to| {
        let mut held = h.borrow_mut();
        let (Some(held), Some(ui)) = (held.as_mut(), weak.upgrade()) else {
            return;
        };
        let to = match ui.global::<LayoutState>().get_snap() {
            true => (to * 100.0).round() / 100.0,
            false => to,
        };
        let mut now = held.zones.clone();
        now.pull(held.edge, to);
        let (n, j) = held.at;
        views::move_zones(&ui, n, j, &now);
        let mut s = s.borrow_mut();
        let out = s.header_mut(header_number(n));
        // its zone alone is lit, to see where its lights are; test lights last 10 s
        let due = |t: std::time::Instant| t.elapsed() > std::time::Duration::from_secs(5);
        if held.lit.is_none_or(due) {
            held.lit = Some(std::time::Instant::now());
            let place = (held.edge.side, held.edge.zone);
            let led = now.order().iter().position(|&z| z == place);
            let first = out.starts().get(j.max(0) as usize).copied();
            if let (Some(led), Some(first)) = (led, first) {
                a.send(Command::LightOne {
                    header: header_number(n),
                    index: first + led as u16,
                });
            }
        }
        // the page's colours follow; saved when it is let go
        if let Some(c) = out.component.get_mut(j.max(0) as usize) {
            c.backlight = Some(now);
        }
    });
    let (h, s, e, a) = (held, setup.clone(), edit.clone(), api.clone());
    layout.on_back_let_go(move || {
        let Some(Held {
            at: (n, j), before, ..
        }) = h.borrow_mut().take()
        else {
            return;
        };
        a.send(Command::EndTest);
        let pulled = {
            let mut s = s.borrow_mut();
            let all = &mut s.header_mut(header_number(n)).component;
            let Some(c) = all.get_mut(j.max(0) as usize) else {
                return;
            };
            std::mem::replace(&mut c.backlight, before.backlight)
        };
        component(&e, n, j, &|c| c.backlight.clone_from(&pulled));
    });
    let z = zones.clone();
    layout.on_back_end(move |n, j, side, end, to| {
        z(n, j, &|b| {
            let side = side.clamp(0, 3) as usize;
            let last = b.sides[side].zones.len().saturating_sub(1);
            let end = end.clamp(0, 1) as usize;
            let zone = [0, last][end];
            b.pull(backlight::Edge { side, zone, end }, to);
        })
    });
    let z = zones.clone();
    layout.on_back_chain(move |n, j, side, border| {
        z(n, j, &|b| {
            b.toggle(side.max(0) as usize, border.max(0) as usize)
        })
    });
    let z = zones.clone();
    layout.on_back_count(move |n, j, side, count| {
        z(n, j, &|b| {
            b.set_count(side.clamp(0, 3) as usize, count.clamp(0, 255) as usize)
        })
    });
    let z = zones.clone();
    layout.on_back_even(move |n, j, side| z(n, j, &|b| b.even_out(side.clamp(0, 3) as usize)));
    let z = zones.clone();
    layout.on_back_depth(move |n, j, depth| {
        let depth = depth.clamp(*backlight::DEPTH.start(), *backlight::DEPTH.end());
        z(n, j, &|b| b.depth = depth)
    });
    let z = zones.clone();
    layout.on_back_glow(move |n, j, part| {
        z(n, j, &|b| {
            b.glow = (part / 100.0).clamp(0.0, 1.0) * backlight::GLOW
        })
    });
    // ── Matching a backlight to its screen ──
    let matching: Rc<RefCell<Option<matching::Matching>>> = Rc::default();
    let g = ui.global::<MatchState>();
    // where the window was, to put it back there: its corner, and whether it filled its screen
    let was: Rc<Cell<Option<(slint::PhysicalPosition, bool)>>> = Rc::default();
    let (m, s, weak, a, w) = (
        matching.clone(),
        setup.clone(),
        ui.as_weak(),
        api.clone(),
        was.clone(),
    );
    g.on_start(move |n, j, look| {
        let Some(ui) = weak.upgrade() else { return };
        let shape = shape_of(&s, n, j);
        let at = (header_number(n), j.max(0) as usize);
        let new = {
            let mut s = s.borrow_mut();
            let h = s.header_mut(at.0);
            if !h.lit() {
                ui.set_problem("Turn the light on first, then match it.".into());
                return;
            }
            let first = h.starts().get(at.1).copied().unwrap_or(0);
            (h.component.get(at.1))
                .and_then(|c| matching::Matching::new((at.0, at.1, first), c, shape, look))
        };
        let Some(new) = new else { return };
        let window = ui.window();
        w.set(Some((window.position(), window.is_maximized())));
        window.set_maximized(false);
        if let Some((x, y)) = DISPLAY.with_borrow(|d| shimmer_platform::display_corner(d)) {
            window.set_position(slint::PhysicalPosition::new(x, y));
        }
        window.set_fullscreen(true);
        new.draw(&ui);
        a.send(new.show(0.0, 0.0, false));
        *m.borrow_mut() = Some(new);
    });
    // ends it: the window goes back to where it was, the light to its lighting
    let end: Rc<dyn Fn()> = {
        let (m, weak, a) = (matching.clone(), ui.as_weak(), api.clone());
        Rc::new(move || {
            let Some(ui) = weak.upgrade() else { return };
            if m.borrow_mut().take().is_none() {
                return;
            }
            ui.global::<MatchState>().set_open(false);
            a.send(Command::EndTest);
            ui.window().set_fullscreen(false);
            if let Some((at, filled)) = was.take() {
                ui.window().set_position(at);
                ui.window().set_maximized(filled);
            }
        })
    };
    // changes the matching, then shows its step on the screen (`draw`) and on the light
    type Step<'a> = &'a dyn Fn(&mut matching::Matching, (f32, f32));
    let step: Rc<dyn Fn(bool, bool, Step)> = {
        let (m, weak, a) = (matching.clone(), ui.as_weak(), api.clone());
        Rc::new(move |draw, before, change| {
            let (mut m, Some(ui)) = (m.borrow_mut(), weak.upgrade()) else {
                return;
            };
            let Some(m) = m.as_mut() else { return };
            let g = ui.global::<MatchState>();
            change(m, (g.get_x(), g.get_y()));
            if draw {
                m.draw(&ui);
            }
            a.send(m.show(g.get_x(), g.get_y(), before));
        })
    };
    let st = step.clone();
    g.on_moved(move || st(false, false, &|_, _| {}));
    let held = Rc::new(Cell::new(false));
    let (st, h) = (step.clone(), held.clone());
    g.on_again(move || st(false, h.get(), &|_, _| {}));
    let st = step.clone();
    g.on_before(move |on| {
        held.set(on);
        st(false, on, &|_, _| {})
    });
    let st = step.clone();
    g.on_swap(move |x, y| st(false, false, &|m, _| m.swap(x as u8, y as u8)));
    let st = step.clone();
    g.on_pick(move |i| st(true, false, &|m, _| m.pick(i.max(0) as usize)));
    let st = step.clone();
    g.on_set_glow(move |part| st(false, false, &|m, _| m.set_glow(part)));
    let (st, en, m, e) = (step.clone(), end.clone(), matching.clone(), edit.clone());
    g.on_next(move || {
        let more = Cell::new(true);
        st(true, false, &|m, (x, y)| more.set(m.next(x, y)));
        if more.get() {
            return;
        }
        let done = m.borrow_mut().take();
        if let Some(done) = done {
            e(i32::from(done.header), true, &|all| {
                if let Some(c) = all.get_mut(done.index) {
                    *c = done.after(c.clone());
                }
            });
            *m.borrow_mut() = Some(done);
        }
        en();
    });
    let en = end.clone();
    g.on_back(move || {
        let more = Cell::new(true);
        step(true, false, &|m, _| more.set(m.back()));
        if !more.get() {
            en();
        }
    });
    g.on_cancel(move || end());
    let e = edit.clone();
    g.on_forget(move |n, j| {
        e(n, true, &|all| {
            if let Some(c) = all.get_mut(j.max(0) as usize) {
                c.matches.clear();
            }
        })
    });
    let z = zones.clone();
    layout.on_back_mirror(move |n, j, on| z(n, j, &|b| b.mirror = on));
    let (z, weak) = (zones.clone(), ui.as_weak());
    layout.on_back_start(move |n, j, side, zone| {
        z(n, j, &|b| {
            b.start_at(side.max(0) as usize, zone.max(0) as usize)
        });
        if let Some(ui) = weak.upgrade() {
            ui.global::<LayoutState>().invoke_end_back_light();
        }
    });
    layout.on_back_reverse(move |n, j| zones(n, j, &|b| b.back = !b.back));
    let a = api.clone();
    layout.on_light_led(move |h, led| {
        a.send(Command::LightOne {
            header: header_number(h),
            index: led.max(0) as u16,
        })
    });
    let a = api.clone();
    layout.on_lights_back(move || a.send(Command::EndTest));
    let e = edit.clone();
    layout.on_led_preset(move |n, j, preset| {
        component(&e, n, j, &|c| match preset {
            0 => c.set_shape(shimmer_canvas::Shape::Ring),
            1 => c.set_shape(shimmer_canvas::Shape::Line),
            _ => c.set_grid(),
        })
    });
    let e = edit.clone();
    layout.on_move_led(move |n, j, led, x, y| {
        component(&e, n, j, &|c| c.move_led(led.max(0) as usize, [x, y]))
    });
    let e = edit.clone();
    layout.on_move_spot(move |n, j, led, x, y| {
        component(&e, n, j, &|c| c.move_spot(led.max(0) as u16, [x, y]))
    });
    let e = edit.clone();
    layout.on_led_action(move |n, j, led, action| {
        let led = led.max(0) as u16;
        component(&e, n, j, &|c| match action {
            0 => c.reverse_leds(),
            1 => c.step_leds(),
            2 => c.add_spot(led),
            _ => c.remove_spot(led),
        })
    });
    // the LEDs picked in the LED editor, of the component it last picked in
    let picked = Rc::new(VecModel::<bool>::default());
    layout.set_picked(picked.clone().into());
    let picked_of = Rc::new(Cell::new((0, -1)));
    let leds_of = |s: &Rc<RefCell<Setup>>, n: i32, j: i32| {
        s.borrow_mut()
            .header_mut(header_number(n))
            .component
            .get(j.max(0) as usize)
            .cloned()
    };
    // sets the picks to `f(LED)` for every LED of the component, and the count with them
    let set_picks = {
        let (picked, picked_of, weak) = (picked.clone(), picked_of.clone(), ui.as_weak());
        Rc::new(
            move |n: i32, j: i32, leds: usize, f: &dyn Fn(usize, bool) -> bool| {
                let fresh = picked_of.replace((n, j)) != (n, j) || picked.row_count() != leds;
                let now: Vec<bool> = (0..leds)
                    .map(|i| f(i, !fresh && picked.row_data(i).unwrap_or(false)))
                    .collect();
                if let Some(ui) = weak.upgrade() {
                    ui.global::<LayoutState>()
                        .set_picked_count(now.iter().filter(|&&p| p).count() as i32);
                }
                picked.set_vec(now);
            },
        )
    };
    let (sp, s) = (set_picks.clone(), setup.clone());
    layout.on_pick(move |n, j, led, how| {
        let Some(c) = leds_of(&s, n, j) else { return };
        let led = led.max(0) as usize;
        sp(n, j, usize::from(c.leds), &|i, was| match how {
            0 => i == led,
            1 => was != (i == led),
            2 => true,
            _ => false,
        });
    });
    let (sp, s) = (set_picks.clone(), setup.clone());
    layout.on_pick_box(move |n, j, x0, y0, x1, y1, add| {
        let Some(c) = leds_of(&s, n, j) else { return };
        let at = c.locals();
        let inside = |i: usize| {
            at.get(i).is_some_and(|&(x, y)| {
                (x0.min(x1)..=x0.max(x1)).contains(&x) && (y0.min(y1)..=y0.max(y1)).contains(&y)
            })
        };
        sp(n, j, usize::from(c.leds), &|i, was| {
            (add && was) || inside(i)
        });
    });
    // the picked LEDs, when they are this component's
    let picks = Rc::new(move |n: i32, j: i32| {
        (0..picked.row_count())
            .filter(|&i| picked_of.get() == (n, j) && picked.row_data(i) == Some(true))
            .collect::<Vec<usize>>()
    });
    let (e, p) = (edit.clone(), picks.clone());
    layout
        .on_move_picked(move |n, j, x, y| component(&e, n, j, &|c| c.move_leds(&p(n, j), [x, y])));
    let (e, p) = (edit.clone(), picks.clone());
    layout.on_turn_picked(move |n, j, degrees| {
        component(&e, n, j, &|c| c.turn_leds(&p(n, j), degrees))
    });
    let (e, s) = (edit.clone(), setup.clone());
    layout.on_fit_box(move |n, j| {
        // only a change goes into the history
        let Some(mut c) = leds_of(&s, n, j) else {
            return;
        };
        let before = c.clone();
        c.fit_box();
        if c != before {
            component(&e, n, j, &|c| c.fit_box());
        }
    });
    let a = api.clone();
    layout.on_identify(move |h, first, count| {
        a.send(Command::Identify {
            header: header_number(h),
            first: first.max(0) as u16,
            count: count.max(0) as u16,
        })
    });
    let a = api.clone();
    layout.on_stop_identify(move |h, first, count| {
        a.send(Command::StopIdentify {
            header: header_number(h),
            first: first.max(0) as u16,
            count: count.max(0) as u16,
        })
    });
    let e = edit.clone();
    ui.on_add_component(move |n| {
        e(n, true, &|cs| {
            cs.push(Component {
                name: format!("Component {}", cs.len() + 1),
                kind: "Fan".into(),
                leds: 8,
                copies: 1,
                ..Default::default()
            })
        })
    });
    let e = edit.clone();
    ui.on_remove_component(move |n, j| {
        e(n, true, &|cs| {
            if (j as usize) < cs.len() {
                cs.remove(j as usize);
            }
        })
    });
    let e = edit.clone();
    ui.on_move_component(move |n, j, d| {
        e(n, true, &|cs| {
            let to = j + d;
            if j >= 0 && to >= 0 && (j as usize) < cs.len() && (to as usize) < cs.len() {
                cs.swap(j as usize, to as usize);
            }
        })
    });
    let (e, s, h) = (edit.clone(), setup.clone(), headers.clone());
    ui.on_edit_component(move |n, j, name, kind, leds, copies| {
        let new = Component {
            name: name.to_string(),
            kind: kind.to_string(),
            leds: leds.clamp(1, i32::from(shimmer_config::MAX_NETWORK_LEDS)) as u16,
            copies: copies.clamp(1, 8) as u8,
            ..Default::default()
        };
        let [w, h_mm] = canvas_of(&s, n, j);
        let j = j.max(0) as usize;
        let name_only = s
            .borrow_mut()
            .header_mut(header_number(n))
            .component
            .get(j)
            .is_some_and(|old| {
                (&old.kind, old.leds, old.copies) == (&new.kind, new.leds, new.copies)
            });
        let row_name = new.name.clone();
        e(n, !name_only, &|cs| {
            if let Some(c) = cs.get_mut(j) {
                // keeps everything else (LED spots no longer matching the LED count follow the shape)
                (c.name, c.kind) = (new.name.clone(), new.kind.clone());
                (c.leds, c.copies) = (new.leds, new.copies);
                if let Some(b) = &mut c.backlight {
                    b.refit(c.leds, w / h_mm);
                }
            }
        });
        if name_only {
            // keep the typed name in the list without rebuilding it, so the text box keeps focus
            let rows = row_of(&*h, header_number(n))
                .and_then(|i| h.row_data(i))
                .map(|v| v.components);
            if let Some(mut row) = rows.as_ref().and_then(|r| r.row_data(j)) {
                row.name = row_name.into();
                rows.unwrap().set_row_data(j, row);
            }
        }
    });

    // the model list: every known part, narrowed by the words searched for; choosing one gives the
    // component its LED layout
    let weak = ui.as_weak();
    ui.global::<ModelPicker>().on_search(move |text| {
        let Some(ui) = weak.upgrade() else { return };
        let g = ui.global::<ModelPicker>();
        g.set_total(shimmer_config::models().len() as i32);
        g.set_models(slint::ModelRc::new(slint::VecModel::from(
            views::model_rows(&text),
        )));
    });
    let (e, weak) = (edit.clone(), ui.as_weak());
    ui.global::<ModelPicker>().on_choose(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        let g = ui.global::<ModelPicker>();
        let (n, j) = (g.get_number(), g.get_component());
        let Some(model) = usize::try_from(i)
            .ok()
            .and_then(|i| shimmer_config::models().get(i))
        else {
            return;
        };
        e(n, true, &|cs| {
            if let Some(c) = cs.get_mut(j.max(0) as usize) {
                c.use_model(model);
            }
        });
    });

    // white balance: kept and sent at once; the row is updated in place so the sliders keep the drag
    let (e, h) = (edit.clone(), headers.clone());
    ui.on_set_balance(move |n, j, r, g, b| {
        let rgb = [r, g, b].map(|v| v.clamp(0, 100) as u8);
        let j = j.max(0) as usize;
        e(n, false, &|cs| {
            if let Some(c) = cs.get_mut(j) {
                c.balance = (rgb != [100; 3]).then_some(rgb);
            }
        });
        let rows = row_of(&*h, header_number(n))
            .and_then(|i| h.row_data(i))
            .map(|v| v.components);
        if let Some(mut row) = rows.as_ref().and_then(|r| r.row_data(j)) {
            (row.red, row.green, row.blue) = (r, g, b);
            rows.unwrap().set_row_data(j, row);
        }
    });
    let e = edit.clone();
    ui.on_set_order(move |n, j, i| {
        let order = ORDERS
            .get(i.max(0) as usize)
            .filter(|&&o| o != ORDERS[0])
            .map(|o| o.to_string());
        e(n, true, &|cs| {
            if let Some(c) = cs.get_mut(j.max(0) as usize) {
                c.order = order.clone();
            }
        });
    });
    let (e, h) = (edit.clone(), headers.clone());
    ui.on_set_gamma(move |n, j, g| {
        let g = (g.clamp(1.0, 3.0) * 10.0).round() / 10.0;
        let j = j.max(0) as usize;
        e(n, false, &|cs| {
            if let Some(c) = cs.get_mut(j) {
                c.gamma = (g != c.usual_gamma()).then_some(g);
            }
        });
        let rows = row_of(&*h, header_number(n))
            .and_then(|i| h.row_data(i))
            .map(|v| v.components);
        if let Some(mut row) = rows.as_ref().and_then(|r| r.row_data(j)) {
            row.gamma = g;
            rows.unwrap().set_row_data(j, row);
        }
    });

    // Settings, Backup: the components, saved layouts, scenes, schedule and brightness as one file. An import
    // goes through the same edits as the pages, after saving what was there.
    let current: Rc<dyn Fn() -> Backup> = {
        let (setup, weak) = (setup.clone(), ui.as_weak());
        Rc::new(move || Backup {
            brightness: weak.upgrade().map_or(100, |ui| {
                ui.global::<HomeState>().get_brightness().round() as u8
            }),
            setup: setup.borrow().clone(),
            scenes: SCENES.with_borrow(|s| s.clone().unwrap_or_default()),
            schedule: SCHEDULE.with_borrow(|s| s.0.clone()),
        })
    };
    const KIND: (&str, &str) = ("Shimmer RGB backup", "toml");
    let (c, weak) = (current.clone(), ui.as_weak());
    // Settings, Shortcuts: a key press while a field waits becomes that action's hotkey; the same
    // keys leave any other action
    let (a, rw) = (api.clone(), ui.as_weak());
    let set_key = move |action: i32, combo: String| {
        let Some(ui) = rw.upgrade() else { return };
        let s = ui.global::<Shortcuts>();
        let mut keys: Vec<String> = s.get_keys().iter().map(|k| k.to_string()).collect();
        keys.resize(shimmer_api::HOTKEY_ACTIONS, String::new());
        keys.iter_mut()
            .filter(|k| !combo.is_empty() && **k == combo)
            .for_each(|k| k.clear());
        if let Some(k) = keys.get_mut(action.max(0) as usize) {
            *k = combo;
        }
        a.send(Command::SetHotkeys(keys));
        s.set_waiting(-1);
        s.set_note("".into());
    };
    let (set, rw) = (Rc::new(set_key), ui.as_weak());
    let s = set.clone();
    ui.global::<Shortcuts>().on_pressed(move |action, text, ctrl, alt, shift, win| {
        let Some(key) = key_name(&text) else {
            // a modifier on its own: wait for the key that goes with it
            if !matches!(text.chars().next(), Some('\u{10}'..='\u{17}')) {
                if let Some(ui) = rw.upgrade() {
                    ui.global::<Shortcuts>().set_note("That key cannot be a shortcut: use a letter, a digit, an F key, an arrow, Home, End, Page Up, Page Down, Insert, Delete, Space or Pause.".into());
                }
            }
            return;
        };
        let mods = [(ctrl, "Ctrl"), (alt, "Alt"), (shift, "Shift"), (win, "Win")];
        let combo = mods.iter().filter(|m| m.0).map(|m| m.1).chain([key.as_str()]).collect::<Vec<_>>().join("+");
        if shimmer_platform::hotkey(&combo).is_some() {
            s(action, combo);
        } else if let Some(ui) = rw.upgrade() {
            ui.global::<Shortcuts>().set_note(format!("{combo} would take that key from typing: add Ctrl, Alt or Win (an F key may stand alone).").into());
        }
    });
    ui.global::<Shortcuts>()
        .on_clear(move |action| set(action, String::new()));
    // Devices, Other devices: a scan when the list opens, and the device report
    let a = api.clone();
    ui.global::<FoundState>()
        .on_detect(move || a.send(Command::Detect));
    let rw = ui.as_weak();
    ui.global::<FoundState>().on_export_report(move || {
        let Some(path) = shimmer_platform::pick_file(true, "Shimmer RGB device report.txt", ("Text file", "txt")) else { return };
        let text = FOUND.with_borrow(|f| device_report(env!("CARGO_PKG_VERSION"), f));
        let note = match std::fs::write(&path, text) {
            Ok(()) => format!("Saved to {}. It holds the devices listed here with their IDs and HID usages, no serial numbers; names are as the devices give them, so read it before sharing.", path.display()),
            Err(e) => format!("Could not save the report: {e}"),
        };
        if let Some(ui) = rw.upgrade() {
            ui.global::<FoundState>().set_note(note.into());
        }
    });
    // Devices: reports on a device, opened on GitHub or copied, and its question hidden
    let windows = match shimmer_platform::windows_build() {
        Some(b) => format!("{} (build {b})", if b >= 22000 { 11 } else { 10 }),
        None => "unknown".into(),
    };
    let found = ui.global::<FoundState>();
    found.set_version(env!("CARGO_PKG_VERSION").into());
    found.set_windows(windows.into());
    let text = |s: &FoundState, h: &HeaderView, kind| {
        report_text(h, kind, &s.get_version(), &s.get_windows())
    };
    let rw = ui.as_weak();
    found.on_report_text(move |h, kind| {
        rw.upgrade()
            .map(|ui| text(&ui.global::<FoundState>(), &h, kind).into())
            .unwrap_or_default()
    });
    let rw = ui.as_weak();
    found.on_copy_report(move |h, kind| {
        if let Some(ui) = rw.upgrade() {
            shimmer_platform::copy_text(&text(&ui.global::<FoundState>(), &h, kind));
        }
    });
    // hides a device's question (by output number) until the next start
    let hide = {
        let rw = ui.as_weak();
        move |n: i32| {
            let Some(ui) = rw.upgrade() else { return };
            let headers = ui.get_headers();
            let Some(i) = row_of(&headers, header_number(n)) else {
                return;
            };
            if let Some(mut view) = headers.row_data(i) {
                ANSWERED.with_borrow_mut(|a| a.insert(view.address.to_string()));
                view.ask = false;
                headers.set_row_data(i, view);
            }
        }
    };
    let (rw, h2) = (ui.as_weak(), hide.clone());
    found.on_open_report(move |h, kind| {
        let Some(ui) = rw.upgrade() else { return };
        let s = ui.global::<FoundState>();
        shimmer_platform::open_link(&report_link(&h, kind, &s.get_version(), &s.get_windows()));
        h2(h.number);
    });
    found.on_hide_question(hide);
    let rw = ui.as_weak();
    found.on_request_device(move || {
        if let Some(ui) = rw.upgrade() {
            let s = ui.global::<FoundState>();
            shimmer_platform::open_link(&request_link(&s.get_version(), &s.get_windows()));
        }
    });
    ui.on_open_settings_folder(|| {
        if let Ok(dir) = shimmer_platform::config_dir() {
            shimmer_platform::open_link(&dir.to_string_lossy());
        }
    });
    // the report goes to the clipboard, and the bug form opens with the version filled in
    let report_ui = ui.as_weak();
    ui.on_report_problem(move || {
        let Some(ui) = report_ui.upgrade() else { return };
        let dir = shimmer_platform::config_dir().unwrap_or_default();
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
        let (version, windows) = (env!("CARGO_PKG_VERSION"), shimmer_platform::windows_version());
        let devices = FOUND.with_borrow(|f| device_report(version, f));
        let crash = read("crash.txt") + &read("crash-seen.txt");
        let report = problem_report(
            &[
                ("Version", version.to_string()),
                ("Windows", windows.clone()),
                ("Window runs as administrator", shimmer_platform::is_elevated().to_string()),
                ("Start at login", ui.get_start_at_login().to_string()),
            ],
            &devices,
            &(read("log.txt.old") + &read(shimmer_platform::LOG)),
            &crash,
        );
        let copied = shimmer_platform::copy_text(&report);
        let encode = |v: &str| {
            v.bytes()
                .map(|b| match b {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => (b as char).to_string(),
                    b => format!("%{b:02X}"),
                })
                .collect::<String>()
        };
        shimmer_platform::open_link(&format!(
            "https://github.com/Armin-GS/shimmer-rgb/issues/new?template=6-bug.yml&version={}&windows={}",
            encode(version),
            encode(&windows)
        ));
        ui.set_report_note(
            if copied {
                "The report is copied: paste it into the form's Report field, and say what happened."
            } else {
                "The report could not be copied; the log is log.txt in your settings folder."
            }
            .into(),
        );
    });
    ui.on_export_backup(move || {
        let Some(path) = shimmer_platform::pick_file(true, "Shimmer RGB backup.toml", KIND) else {
            return;
        };
        let note = match shimmer_config::save(&path, &c()) {
            Ok(()) => format!("Exported to {}.", path.display()),
            Err(e) => format!("Could not export: {e}"),
        };
        if let Some(ui) = weak.upgrade() {
            ui.set_backup_note(note.into());
        }
    });
    let before = shimmer_platform::config_dir()?.join("before-import.toml");
    let (weak, a, e, cn) = (
        ui.as_weak(),
        api.clone(),
        edit.clone(),
        change_network.clone(),
    );
    let (es, esc, s) = (edit_schedule.clone(), edit_scenes.clone(), setup.clone());
    ui.on_import_backup(move || {
        let Some(path) = shimmer_platform::pick_file(false, "", KIND) else {
            return;
        };
        let import = || -> std::io::Result<()> {
            let backup = shimmer_config::load::<Backup>(&path)?;
            shimmer_config::save(&before, &current())?;
            {
                let mut s = s.borrow_mut();
                let label = backup_label(&s, "an import");
                s.back_up_layout(label);
                (s.layout, s.layouts) = (backup.setup.layout.clone(), backup.setup.layouts.clone());
            }
            // network devices as in the backup, then every component through the edit
            cn(&|s| {
                s.header
                    .retain(|h| h.number < shimmer_config::FIRST_NETWORK);
                s.header.extend(
                    backup
                        .setup
                        .header
                        .iter()
                        .filter(|h| h.number >= shimmer_config::FIRST_NETWORK)
                        .cloned(),
                );
                s.header.sort_by_key(|h| h.number);
            });
            let numbers = s.borrow().numbers();
            for n in numbers {
                let cs = backup
                    .setup
                    .header
                    .iter()
                    .find(|h| h.number == n)
                    .map_or_else(Vec::new, |h| h.component.clone());
                e(i32::from(n), true, &|all| *all = cs.clone());
            }
            esc(true, false, &|all| *all = backup.scenes.scene.clone());
            es(&|s| *s = backup.schedule.clone());
            a.send(Command::Brightness(backup.brightness.min(100)));
            Ok(())
        };
        let note = match import() {
            Ok(()) => format!("Imported {}.", path.display()),
            Err(e) => format!("Could not import: {e}"),
        };
        if let Some(ui) = weak.upgrade() {
            ui.set_backup_note(note.into());
        }
    });

    // ── Updates ─────────────────────────────────────────────────────
    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    };
    let u = ui.global::<UpdateState>();
    u.set_daily(!window.borrow().no_update_check);
    u.set_betas(window.borrow().betas);
    u.set_status(match window.borrow().update_checked {
        0 => "Not looked for yet.".into(),
        t => format!("Looked for {} hours ago.", now().saturating_sub(t) / 3600).into(),
    });
    // asks for the newest release on another thread; the answer shows on the Updates section
    let check: Rc<dyn Fn()> = {
        let (weak, w, wp) = (ui.as_weak(), window.clone(), window_path.clone());
        Rc::new(move || {
            let Some(ui) = weak.upgrade() else { return };
            let u = ui.global::<UpdateState>();
            if u.get_checking() || u.get_installing() {
                return;
            }
            u.set_checking(true);
            let betas = {
                let mut ws = w.borrow_mut();
                ws.update_checked = now();
                let _ = shimmer_config::save(&wp, &*ws);
                ws.betas
            };
            let weak = weak.clone();
            std::thread::spawn(move || {
                let found = shimmer_platform::releases::check(env!("CARGO_PKG_VERSION"), betas);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = weak.upgrade() else { return };
                    let u = ui.global::<UpdateState>();
                    u.set_checking(false);
                    match found {
                        Ok(r) => {
                            let v = r.as_ref().map_or(String::new(), |r| r.version.clone());
                            u.set_status(if v.is_empty() {
                                "This is the newest version.".into()
                            } else {
                                format!("Version {v} is out.").into()
                            });
                            u.set_up_to_date(v.is_empty());
                            u.set_available(v.into());
                            RELEASE.set(r);
                        }
                        Err(e) => {
                            shimmer_platform::note(
                                shimmer_platform::LOG,
                                &format!("window: update check failed: {e}"),
                            );
                            u.set_status(format!("Could not look: {e}").into())
                        }
                    }
                });
            });
        })
    };
    let c = check.clone();
    u.on_check(move || c());
    let (w, wp, c) = (window.clone(), window_path.clone(), check.clone());
    u.on_set_betas(move |on| {
        {
            let mut ws = w.borrow_mut();
            ws.betas = on;
            let _ = shimmer_config::save(&wp, &*ws);
        }
        c(); // what counts as newer changed
    });
    let (w, wp, weak) = (window.clone(), window_path.clone(), ui.as_weak());
    u.on_set_daily(move |on| {
        if let Some(ui) = weak.upgrade() {
            ui.global::<UpdateState>().set_daily(on);
        }
        let mut ws = w.borrow_mut();
        ws.no_update_check = !on;
        let _ = shimmer_config::save(&wp, &*ws);
    });
    u.on_notes(|| {
        if let Some(r) = RELEASE.with_borrow(Clone::clone) {
            shimmer_platform::open_link(&r.page);
        }
    });
    let weak = ui.as_weak();
    u.on_install(move || {
        let (Some(ui), Some(r)) = (weak.upgrade(), RELEASE.with_borrow(Clone::clone)) else {
            return;
        };
        let u = ui.global::<UpdateState>();
        u.set_installing(true);
        u.set_status(format!("Downloading version {}…", r.version).into());
        let weak = weak.clone();
        std::thread::spawn(move || {
            let done = update::start_install(&r).err().unwrap_or_default();
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.global::<UpdateState>().invoke_downloaded(done.into());
            });
        });
    });
    // downloaded: both programs quit, and the script installs and starts the new version
    let (weak, a) = (ui.as_weak(), api.clone());
    u.on_downloaded(move |problem| {
        if problem.is_empty() {
            a.send(Command::Quit);
            let _ = slint::quit_event_loop();
        } else if let Some(ui) = weak.upgrade() {
            let u = ui.global::<UpdateState>();
            u.set_installing(false);
            shimmer_platform::note(
                shimmer_platform::LOG,
                &format!("window: update download failed: {problem}"),
            );
            u.set_status(format!("Could not download it: {problem}").into());
        }
    });
    // the background program found a newer one while no window was open: look it up again to offer it
    let (weak, c) = (ui.as_weak(), check.clone());
    u.on_out(move || {
        if weak
            .upgrade()
            .is_some_and(|ui| ui.global::<UpdateState>().get_available().is_empty())
        {
            c();
        }
    });
    // once a day while the window is open, the first time a minute after it opens
    let (w, c) = (window.clone(), check.clone());
    let daily = move || {
        let ws = w.borrow();
        if !ws.no_update_check && now().saturating_sub(ws.update_checked) >= 24 * 3600 {
            drop(ws);
            c();
        }
    };
    let first_check = slint::Timer::default();
    let d = daily.clone();
    first_check.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_secs(60),
        move || d(),
    );
    let update_timer = slint::Timer::default();
    update_timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(3600),
        daily,
    );

    #[cfg(feature = "sim")]
    if headless {
        sim::listen(&ui);
    }
    ui.run()?;
    drop((first_check, update_timer));
    drop(ui); // releases the callbacks and with them the other handles to `api`
    drop(api); // closes the pipe; the daemon keeps the lighting and waits for the next UI
    Ok(())
}

/// Setups (or scenes) before each change (newest last) and those undone. Changes closer together than
/// `BURST` (a drag, typing a name, an import) are one step.
struct History<T> {
    undo: Vec<T>,
    redo: Vec<T>,
    last: Option<std::time::Instant>,
}

const BURST: std::time::Duration = std::time::Duration::from_millis(700);
const STEPS: usize = 50;

impl<T> Default for History<T> {
    fn default() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            last: None,
        }
    }
}

impl<T: Clone> History<T> {
    /// Keeps `before`, what a change is about to replace.
    fn record(&mut self, before: &T) {
        let now = std::time::Instant::now();
        if self.last.is_none_or(|t| now - t > BURST) {
            self.undo.push(before.clone());
            if self.undo.len() > STEPS {
                self.undo.remove(0);
            }
        }
        self.last = Some(now);
        self.redo.clear();
    }

    /// What to go back (`undo`) or forward to from `now`, which is kept for the other way.
    fn step(&mut self, undo: bool, now: &T) -> Option<T> {
        let (from, to) = if undo {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        let s = from.pop()?;
        to.push(now.clone());
        self.last = None;
        Some(s)
    }
}
/// Shows the schedule as kept here, with the scenes among the lighting choices.
fn refresh_schedule(ui: &MainWindow) {
    tell_time();
    SCHEDULE.with_borrow(|(s, active, held_at)| {
        SCENES.with_borrow(|sc| {
            show_schedule(
                ui,
                s,
                *active,
                RULE.get(),
                *held_at,
                sc.as_ref().unwrap_or(&Scenes::default()),
            )
        })
    });
    refresh_home(ui);
}

/// Shows the shuffle's settings and, in its list, the scenes and effects there are.
fn refresh_shuffle(ui: &MainWindow) {
    let none = Scenes::default();
    SHUFFLE.with_borrow(|s| {
        SCENES.with_borrow(|sc| show_shuffle(ui, s, sc.as_ref().unwrap_or(&none)))
    });
}

/// When a turn at `at` (seconds since 1970) comes, as "at 18:45".
fn turn_time(at: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let left = at.saturating_sub(now.unwrap_or_default().as_secs());
    let (_, minute, second) = shimmer_platform::local_time();
    let then = (u64::from(minute) * 60 + u64::from(second) + left) / 60;
    let day = if then >= 24 * 60 { "tomorrow at" } else { "at" };
    format!("{day} {:02}:{:02}", then / 60 % 24, then % 60)
}

/// Shows on the Home page what is showing now.
fn refresh_home(ui: &MainWindow) {
    let none = Scenes::default();
    SCHEDULE.with_borrow(|(s, active, held_at)| {
        SCENES.with_borrow(|sc| {
            RUNNING.with_borrow(|r| {
                show_now(
                    ui,
                    scheduled(s, *active, RULE.get(), *held_at),
                    held_at.is_some(),
                    EFFECT.get(),
                    r.as_deref(),
                    sc.as_ref().unwrap_or(&none),
                )
            })
        });
        let (day, minute, _) = shimmer_platform::local_time();
        let next = held_at.map_or_else(|| next_period(s, day, minute), |_| String::new());
        ui.global::<HomeState>().set_next(next.into());
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_problem_report_names_no_one() {
        let text = r"Could not save C:\Users\Sam\AppData\x for SAM on SAMSUNG; sam's PC, Ünï ok";
        assert_eq!(
            anonymous(text, Some(r"C:\Users\Sam"), Some("Sam")),
            r"Could not save %USERPROFILE%\AppData\x for <user> on SAMSUNG; <user>'s PC, Ünï ok"
        );
        assert_eq!(anonymous("abc", None, Some("a")), "abc");
    }

    use super::*;

    #[test]
    fn a_second_canvas_leaves_the_previewed_colours_as_they_are() {
        let mut s = Setup::default();
        let n = s.add_network().unwrap();
        let h = s.header_mut(n);
        (h.address, h.off) = ("10.0.0.2".into(), false);
        (h.component[0].leds, h.component[0].place) = (12, Some(Place::CENTRE));
        h.component[0].kind = backlight::KIND.into();
        let whole = [Layer::whole(Kind::RainbowWave.defaults())];
        let mut canvas = shimmer_canvas::Canvas::default();
        let mut lit = |s: &mut Setup| {
            let layers = shimmer_scenes::on_tiles(&whole, &s.tiles_of(""));
            lit_leds(s, &layers, 2.0, &mut canvas).remove(0).1
        };
        let alone = lit(&mut s);
        s.add_space();
        let near = |a: &[u8; 3], b: &[u8; 3]| (0..3).all(|i| a[i].abs_diff(b[i]) < 12);
        let beside = lit(&mut s);
        assert_eq!(alone.len(), 12);
        assert!(
            alone.iter().zip(&beside).all(|(a, b)| near(a, b)),
            "{alone:?} {beside:?}"
        );
    }

    #[test]
    fn undo_goes_back_one_burst_at_a_time_and_redo_forward() {
        let setup = |leds: u16| {
            let mut s = Setup::default();
            s.header_mut(1).component.push(Component {
                leds,
                ..Default::default()
            });
            s
        };
        let mut h = History::default();
        h.record(&setup(1));
        h.record(&setup(2)); // in the same burst: not a step of its own
        assert_eq!(h.undo.len(), 1);
        h.last = None; // the burst is over
        h.record(&setup(3));
        assert_eq!(h.step(true, &setup(4)), Some(setup(3)));
        assert_eq!(h.step(true, &setup(3)), Some(setup(1)));
        assert_eq!(h.step(true, &setup(1)), None);
        assert_eq!(h.step(false, &setup(1)), Some(setup(3)));
        h.record(&setup(3)); // a new change drops what was undone
        assert_eq!(h.step(false, &setup(5)), None);
    }
}

/// What each LED of every output shows under `layers`, on the tiles of the canvases, at `t` seconds
/// (the layers on every output and those on it alone), by output number, in chain order.
fn lit_leds(
    setup: &mut Setup,
    layers: &[Layer],
    t: f64,
    canvas: &mut shimmer_canvas::Canvas,
) -> Vec<(i32, Vec<[u8; 3]>)> {
    use shimmer_scenes::Target;
    let outputs = setup.network();
    let placing = setup.placing("");
    outputs
        .into_iter()
        .map(|(n, _)| {
            let own: Vec<Layer> = layers
                .iter()
                .filter(|l| l.target == Target::All || l.target == Target::Header(n))
                .map(|l| Layer {
                    target: Target::All,
                    ..*l
                })
                .collect();
            let h = setup.header_mut(n);
            let (points, sizes) = (h.points(&placing), h.sizes(&placing));
            let mut lit = vec![[0; 3]; points.len()];
            let mut under = lit.clone();
            let samples = shimmer_canvas::Samples::zoned(
                points
                    .iter()
                    .zip(sizes.iter().chain(std::iter::repeat(&0.0)))
                    .map(|(p, &r)| (p[0], p[1], r)),
                &h.slices(&placing),
            );
            shimmer_scenes::draw(
                &own,
                t,
                &samples,
                lit.len().max(1),
                canvas,
                &mut under,
                &mut lit,
                None,
            );
            (i32::from(n), lit)
        })
        .collect()
}

/// LED `led` of output `header` in `lit_leds`'s list.
fn lit_at(lit: &[(i32, Vec<[u8; 3]>)], header: i32, led: usize) -> Option<[u8; 3]> {
    lit.iter()
        .find(|(n, _)| *n == header)
        .and_then(|(_, l)| l.get(led).copied())
}
