//! Runs Shimmer RGB on a simulated PC and checks what comes out (`docs/simulation.md`):
//! `tools/sim.ps1 <check>`. Nothing here reaches a real device, the app's own settings or the PC's.

mod app;
mod devices;
mod games;
mod lights;
mod remote;
mod smart;

use app::{Link, Outcome, Rgbd, Window, World, until};
use serde_json::json;
use shimmer_api::{Command, Event, Kind};
use std::path::PathBuf;

type Check = (&'static str, fn(&mut World) -> Outcome);

/// The checks by name, in the order they run.
const CHECKS: [Check; 24] = [
    ("devices", device_list),
    ("smoke", smoke),
    ("parts", parts),
    ("signin", sign_in),
    ("update", update),
    ("damaged", damaged),
    ("mishaps", mishaps),
    ("rules", rules),
    ("sun", sun),
    ("timer", timer),
    ("shuffle", shuffle),
    ("crash", crash),
    ("picture", picture),
    ("editing", editing),
    ("names", names),
    ("find", find),
    ("backlight", backlight),
    ("match", match_screen),
    ("tray", tray),
    ("release", release),
    ("network", network),
    ("remote-picture", remote_picture),
    ("flight", games::flight),
    ("games", games::games),
];

fn main() {
    let word = std::env::args().nth(1).unwrap_or_default();
    let root = std::env::current_exe().unwrap_or_default();
    let root = root.with_file_name("runs");
    if word == "play" {
        let done = World::new(&root.join("play")).and_then(|mut w| play(&mut w));
        return done.unwrap_or_else(|e| println!("{e}"));
    }
    if word == "serve" {
        // "serve again" keeps the PC of the last run: its settings, layout and scenes; "closed"
        // starts OpenRGB's server stopped
        let dir = root.join("serve");
        let again = std::env::args().nth(2).is_some_and(|a| a == "again");
        let w = if again {
            World::open(&dir)
        } else {
            World::new(&dir)
        };
        let done = w.and_then(|mut w| serve(&mut w));
        return done.unwrap_or_else(|e| println!("{e}"));
    }
    if word == "ui" {
        let order: Vec<String> = std::env::args().skip(2).collect();
        return ui(&root.join("serve"), &order.join(" ")).unwrap_or_else(|e| println!("{e}"));
    }
    let mut failed = false;
    let mut ran = 0;
    for (name, check) in CHECKS.iter().filter(|c| word.is_empty() || c.0 == word) {
        ran += 1;
        match World::new(&root.join(name)).and_then(|mut w| check(&mut w)) {
            Ok(()) => println!("ok      {name}"),
            Err(e) => {
                failed = true;
                println!("FAILED  {name}: {e}");
            }
        }
    }
    if ran == 0 {
        println!("Checks: play, {}", CHECKS.map(|c| c.0).join(", "));
    }
    std::process::exit(i32::from(failed || ran == 0));
}

fn must(ok: bool, what: &str) -> Outcome {
    ok.then_some(()).ok_or_else(|| what.to_string())
}

/// The window on this PC's screen over a few simulated devices, for trying things by hand.
fn play(w: &mut World) -> Outcome {
    let (boards, files) = (devices::boards(), devices::from_protocols());
    let mut some: Vec<_> = boards.iter().take(1).collect();
    some.extend(files.iter().step_by(files.len() / 5).take(5));
    w.plug(&some)?;
    let wled = lights::Wled::start(60)?;
    println!("A simulated WLED light of 60 LEDs is at {}", wled.address);
    let daemon = Rgbd::start(w)?;
    let mut window = app::start(w, "shimmer-ui.exe", false)?;
    let _ = window.wait();
    daemon.quit(w)
}

/// A simulated PC that keeps running with the window off screen, for driving by hand from
/// another shell (`shimmer-sim ui <order>`). What the lights show is written to `lights.json`;
/// lines added to `control` act: `list name:leds[:columns],...` (OpenRGB's devices, a grid with
/// columns), `hang up` (OpenRGB's clients), `close` and `open` (its server), `stop`.
fn serve(w: &mut World) -> Outcome {
    let (boards, files) = (devices::boards(), devices::from_protocols());
    let named = |n: &str| files.iter().find(|d| d.name.contains(n));
    let mut some = vec![&boards[0]];
    some.extend(["BlackWidow", "Rival 3"].iter().filter_map(|n| named(n)));
    w.plug(&some)?;
    for d in &some {
        println!("plugged   {} ({})", d.name, d.key());
    }
    let wled = lights::Wled::start(30)?;
    let server = lights::OpenRgb::start(
        &[("Simulated board", 8, 0), ("Simulated mouse", 2, 0)],
        std::env::args().any(|a| a == "closed"),
    )?;
    println!("wled      {}", wled.address);
    // a run before this one leaves its orders and its window's port
    let _ = std::fs::write(w.dir.join("control"), "");
    let _ = std::fs::remove_file(w.dir.join("ui.port"));
    // beside a lighting app on the conflict list the background program does not start: the
    // window then runs alone and names the app
    let daemon = Rgbd::start(w)
        .inspect_err(|e| println!("no daemon {e}"))
        .ok();
    // the window takes one client at a time: leave it to `ui`
    let mut window = app::start(w, "shimmer-ui.exe", true)?;
    until("the window", 20.0, || w.file("ui.port").parse::<u16>().ok())?;
    println!("ready     {}", w.dir.display());
    // what each light shows now, newest frame per OpenRGB device
    let show = |w: &World| {
        let frames = wled.frames.lock().unwrap();
        let age = frames.last().map(|f| f.0.elapsed().as_millis());
        let sent = server.sent.lock().unwrap();
        let mut openrgb = std::collections::BTreeMap::new();
        for (device, colours) in sent.iter() {
            openrgb.insert(device.to_string(), colours.clone());
        }
        let shown = json!({"wled": frames.last().map(|f| f.1.clone()), "wled_frames": frames.len(),
            "wled_ms_ago": age, "openrgb_frames": sent.len(), "openrgb": openrgb});
        let _ = std::fs::write(w.dir.join("lights.json"), shown.to_string());
    };
    let mut done = 0;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(250));
        show(w);
        let control = w.file("control");
        let lines: Vec<&str> = control.lines().collect();
        for line in &lines[done.min(lines.len())..] {
            match line.split_once(' ').unwrap_or((line, "")) {
                ("list", zones) => {
                    // name:LEDs, or name:LEDs:columns for a grid
                    let zones: Vec<(&str, u32, u32)> = zones
                        .split(',')
                        .filter_map(|z| {
                            let mut p = z.split(':');
                            let (name, leds) = (p.next()?, p.next()?.parse().ok()?);
                            Some((
                                name,
                                leds,
                                p.next().and_then(|c| c.parse().ok()).unwrap_or(0),
                            ))
                        })
                        .collect();
                    server.list(&zones);
                }
                ("hang", _) => server.hang_up(),
                // OpenRGB's server stopped and started again
                ("close", _) => {
                    server
                        .closed
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    server.hang_up();
                }
                ("open", _) => server
                    .closed
                    .store(false, std::sync::atomic::Ordering::Relaxed),
                ("stop", _) => {
                    let _ = window.kill();
                    let _ = window.wait();
                    let quit = daemon.map_or(Ok(()), |d| d.quit(w));
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    show(w);
                    return quit;
                }
                _ => println!("unknown   {line}"),
            }
        }
        done = lines.len();
    }
}

/// Sends one order to the window of `serve` and prints the answer; `tree [text]` prints the
/// elements (holding `text`) one a line, `click <label>` clicks the first so labelled.
fn ui(dir: &std::path::Path, order: &str) -> Outcome {
    use std::io::{BufRead, Write};
    let port = std::fs::read_to_string(dir.join("ui.port")).map_err(|e| e.to_string())?;
    let s = std::net::TcpStream::connect(("127.0.0.1", port.trim().parse().unwrap_or(0)))
        .map_err(|e| e.to_string())?;
    let mut r = std::io::BufReader::new(s.try_clone().map_err(|e| e.to_string())?);
    let mut ask = |o: &str| -> Outcome<serde_json::Value> {
        (&s).write_all(format!("{o}\n").as_bytes())
            .map_err(|e| e.to_string())?;
        let mut line = String::new();
        r.read_line(&mut line).map_err(|e| e.to_string())?;
        serde_json::from_str(&line).map_err(|e| e.to_string())
    };
    let (word, rest) = order.split_once(' ').unwrap_or((order, ""));
    if word != "tree" && word != "click" {
        println!("{}", ask(order)?);
        return Ok(());
    }
    let all = ask("tree")?.as_array().cloned().unwrap_or_default();
    let n = |e: &serde_json::Value, i: usize| e["at"][i].as_f64().unwrap_or(0.0);
    if word == "click" {
        let e = all
            .iter()
            .find(|e| e["label"] == rest)
            .ok_or("not on show")?;
        let (x, y) = (n(e, 0) + n(e, 2) / 2.0, n(e, 1) + n(e, 3) / 2.0);
        ask(&format!("press {x} {y}"))?;
        println!("{}", ask(&format!("release {x} {y}"))?);
        return Ok(());
    }
    let t = |e: &serde_json::Value, k: &str| match &e[k] {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Bool(b) => b.to_string(),
        _ => String::new(),
    };
    let mut seen = std::collections::HashSet::new();
    let once = |e: &&serde_json::Value| seen.insert(e.to_string());
    for e in all
        .iter()
        .filter(|e| e.to_string().contains(rest))
        .filter(once)
    {
        println!(
            "{:>5.0} {:>4.0} {:>4.0}x{:<3.0} {:<10} {:?} {:?}{}{}",
            n(e, 0),
            n(e, 1),
            n(e, 2),
            n(e, 3),
            t(e, "role"),
            t(e, "label"),
            t(e, "value"),
            if t(e, "checked") == "true" {
                " [x]"
            } else {
                ""
            },
            if t(e, "enabled") == "false" {
                " (off)"
            } else {
                ""
            },
        );
    }
    Ok(())
}

/// Every device the app's data knows can be made, each with one entry per collection.
fn device_list(_: &mut World) -> Outcome {
    let (boards, files) = (devices::boards(), devices::from_protocols());
    println!(
        "        {} boards and hubs, {} other products",
        boards.len(),
        files.len()
    );
    must(
        boards.len() > 100 && files.len() > 300,
        "devices are missing",
    )?;
    must(
        boards
            .iter()
            .chain(&files)
            .all(|d| !d.collections.is_empty()),
        "a device without a collection",
    )
}

/// The simulation itself works: a board, a USB device and a WLED light are found and lit, the
/// window shows them, a device can be unplugged, and Quit turns everything dark.
fn smoke(w: &mut World) -> Outcome {
    let (boards, files) = (devices::boards(), devices::from_protocols());
    let board = &boards[0];
    let device = files
        .iter()
        .find(|d| d.name.contains("BlackWidow"))
        .ok_or("no BlackWidow in the list")?;
    w.plug(&[board, device])?;
    let wled = lights::Wled::start(30)?;
    let mut daemon = Rgbd::start(w)?;
    let link = Link::open();
    let found = link.wait("the devices listed", |e| match e {
        Event::Usb { devices, .. } if !devices.is_empty() => Some(devices.clone()),
        _ => None,
    })?;
    let one = found
        .iter()
        .find(|d| d.0 == device.key())
        .ok_or("the keyboard is not listed")?;
    must(
        found.iter().any(|d| d.0.starts_with(&board.key())),
        "the board is not listed",
    )?;
    let row = |n: u16| (0..n).map(|i| [f32::from(i), 10.0]).collect::<Vec<_>>();
    let outputs = [
        (4, wled.address.clone(), 30),
        (shimmer_config::FIRST_USB, format!("usb:{}", one.0), one.2),
    ];
    link.send(Command::Network(
        outputs.iter().map(|o| (o.0, o.1.clone())).collect(),
    ));
    for (header, _, leds) in &outputs {
        link.send(Command::Layout {
            header: *header,
            layout: String::new(),
            points: row(*leds),
            sizes: Vec::new(),
            slices: Vec::new(),
        });
    }
    let mut red = Kind::Solid.defaults();
    red.colour = [255, 0, 0];
    link.send(Command::Effect(Some(red)));
    until("red on the WLED light", 5.0, || {
        let now = wled.shown();
        (!now.is_empty() && now.iter().all(|c| c[0] > 200 && c[1] == 0 && c[2] == 0)).then_some(())
    })?;
    until("reports to the keyboard", 5.0, || {
        let sent = w.sent(device.vid, device.pid);
        sent.iter().any(|r| r.2.contains(&255)).then_some(())
    })?;
    let shown = link.events.lock().unwrap().clone();
    let problems: Vec<_> = shown
        .iter()
        .filter_map(|e| match e {
            Event::Problem(p) => Some(p.as_str()),
            _ => None,
        })
        .collect();
    must(
        problems.is_empty(),
        &format!("problems shown: {problems:?}"),
    )?;
    w.plug(&[board])?;
    link.wait("the keyboard unplugged", |e| match e {
        Event::Usb { devices, .. } => devices.iter().all(|d| d.0 != device.key()).then_some(()),
        _ => None,
    })?;
    drop(link);

    let mut window = Window::open(w)?;
    window.click("Devices")?;
    until("the board on the Devices page", 10.0, || {
        let all = window.tree().ok()?;
        let has =
            |e: &serde_json::Value| e["label"].as_str().is_some_and(|l| l.contains("Gigabyte"));
        all.iter().any(has).then_some(())
    })?;
    let shot: PathBuf = w.dir.join("devices.png");
    window.shot(&shot)?;
    println!("        window drawn to {}", shot.display());
    must(daemon.runs(), "the background program stopped")?;
    drop(window);
    daemon.quit(w)?;
    let crash = w.file("settings/crash.txt");
    must(crash.is_empty(), &format!("crashes: {crash}"))
}

/// A row of `leds` LEDs across a canvas 320 pixels wide, for output `header`.
/// An output set up with one strip of `leds` in the middle of the canvas.
fn strip(number: u8, address: String, leds: u16) -> shimmer_config::HeaderSetup {
    shimmer_config::HeaderSetup {
        number,
        address,
        component: vec![shimmer_config::Component {
            name: "Lights".into(),
            kind: "Strip".into(),
            leds,
            copies: 1,
            place: Some(shimmer_config::Place::CENTRE),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn across(header: u8, leds: u16) -> Command {
    let at = |i| [f32::from(i) * 319.0 / f32::from(leds - 1), 90.0];
    Command::Layout {
        header,
        layout: String::new(),
        points: (0..leds).map(at).collect(),
        sizes: Vec::new(),
        slices: Vec::new(),
    }
}

/// The rest of the simulation works: sound and screen reach the effects, sleep and wake reach a
/// device, a device that refuses is reported and lit again once mended, and OpenRGB's server
/// takes over.
fn parts(w: &mut World) -> Outcome {
    let files = devices::from_protocols();
    let device = files
        .iter()
        .find(|d| d.name.contains("BlackWidow"))
        .ok_or("no BlackWidow in the list")?;
    w.plug(&[device])?;
    let wled = lights::Wled::start(30)?;
    let daemon = Rgbd::start(w)?;
    let link = Link::open();
    let leds = link.wait("the keyboard listed", |e| match e {
        Event::Usb { devices, .. } => devices.iter().find(|d| d.0 == device.key()).map(|d| d.2),
        _ => None,
    })?;
    let usb = shimmer_config::FIRST_USB;
    link.send(Command::Network(vec![
        (4, wled.address.clone()),
        (usb, format!("usb:{}", device.key())),
    ]));
    link.send(across(4, 30));
    link.send(across(usb, leds));

    let sum = |c: &[[u8; 3]]| c.iter().flatten().map(|&v| u32::from(v)).sum::<u32>();
    w.set("sound", json!([0.0, 0.0, 0.0, 0.0]))?;
    link.send(Command::Effect(Some(Kind::AudioPulse.defaults())));
    until("frames without sound", 5.0, || {
        (!wled.shown().is_empty()).then_some(())
    })?;
    std::thread::sleep(std::time::Duration::from_secs(1));
    let quiet = sum(&wled.shown());
    w.set("sound", json!([1.0, 1.0, 1.0, 1.0]))?;
    until("brighter with sound", 5.0, || {
        (sum(&wled.shown()) > quiet * 2 + 300).then_some(())
    })?;

    w.set("screen", json!([[255, 0, 0], [0, 0, 255]]))?;
    link.send(Command::Effect(Some(Kind::Screen.defaults())));
    until("the screen's colours", 5.0, || {
        let c = wled.shown();
        let (left, right) = (c.first()?, c.last()?);
        (left[0] > 100 && left[2] < 60 && right[2] > 100 && right[0] < 60).then_some(())
    })?;

    let mut white = Kind::Solid.defaults();
    white.colour = [255, 255, 255];
    link.send(Command::Effect(Some(white.clone())));
    // colour packets: command 0B, a row of keys from byte 13
    let last = |w: &World| {
        let sent = w.sent(device.vid, device.pid);
        let colours = sent.iter().rev().find(|r| r.2.get(8) == Some(&0x0B))?;
        Some(colours.2[13..76].iter().any(|&b| b != 0))
    };
    until("a lit keyboard", 5.0, || {
        (last(w) == Some(true)).then_some(())
    })?;
    w.event("sleep")?;
    until("a dark keyboard in sleep", 5.0, || {
        (last(w) == Some(false)).then_some(())
    })?;
    w.event("wake")?;
    until("a lit keyboard after sleep", 15.0, || {
        (last(w) == Some(true)).then_some(())
    })?;

    w.fault("refuse")?;
    let mut blue = white;
    blue.colour = [0, 0, 255];
    link.send(Command::Effect(Some(blue)));
    link.wait("the refusal reported", |e| match e {
        Event::Problem(p) if p.contains(&device.name) => Some(()),
        _ => None,
    })?;
    let before = w.sent(device.vid, device.pid).len();
    w.fault("")?;
    until("reports once it is mended", 60.0, || {
        (w.sent(device.vid, device.pid).len() > before).then_some(())
    })?;

    let server = lights::OpenRgb::start(&[("Simulated RAM", 8, 0)], false)?;
    w.set("apps", json!(["openrgb.exe"]))?;
    let zone = link.wait("OpenRGB's zones", |e| match e {
        Event::OpenRgb(z) => z.first().map(|z| z.0.clone()),
        _ => None,
    })?;
    let output = shimmer_config::FIRST_OPENRGB;
    link.send(Command::Network(vec![(output, format!("openrgb:{zone}"))]));
    link.send(across(output, 8));
    until("blue through OpenRGB", 10.0, || {
        let sent = server.sent.lock().unwrap();
        sent.last()?
            .1
            .iter()
            .all(|c| c[2] > 200 && c[0] == 0)
            .then_some(())
    })?;
    drop(link);
    daemon.quit(w)
}

/// Started at sign-in before the taskbar takes icons: the program runs on, lights a device, and
/// adds its icon once it can.
fn sign_in(w: &mut World) -> Outcome {
    w.set("taskbar", json!(false))?;
    let wled = lights::Wled::start(30)?;
    let mut daemon = Rgbd::start(w)?;
    let link = Link::open();
    link.send(Command::Network(vec![(4, wled.address.clone())]));
    link.send(across(4, 30));
    link.send(Command::Effect(Some(Kind::Solid.defaults())));
    until("light without a taskbar", 5.0, || {
        wled.shown().iter().any(|c| *c != [0; 3]).then_some(())
    })?;
    until("a second try", 5.0, || {
        (w.file("tray.log").matches("refused").count() > 1).then_some(())
    })?;
    w.set("taskbar", json!(true))?;
    until("the icon", 5.0, || {
        w.file("tray.log").contains("added").then_some(())
    })?;
    must(daemon.runs(), "the background program stopped")?;
    drop(link);
    daemon.quit(w)?;
    let crash = w.file("settings/crash.txt");
    must(crash.is_empty(), &format!("crashes: {crash}"))
}

/// The crash record is empty.
fn no_crash(w: &World) -> Outcome {
    let crash = w.file("settings/crash.txt");
    must(crash.is_empty(), &format!("crashes: {crash}"))
}

/// Started on the settings files of 0.1.0-beta.1: the device lights by itself, and the scenes,
/// the schedule and the preferences are all there.
fn update(w: &mut World) -> Outcome {
    const OLD: &str = "../../../crates/control/shimmer-config/tests/0.1.0-beta.1";
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let old = |name: &str| {
        std::fs::read_to_string(exe.with_file_name(OLD).join(name)).map_err(|e| e.to_string())
    };
    let wled = lights::Wled::start(30)?;
    let backup: shimmer_config::Backup =
        toml::from_str(&old("backup.toml")?).map_err(|e| e.to_string())?;
    let mut setup = backup.setup.clone();
    setup.header[2].address = wled.address.clone();
    let write = |w: &World, name: &str, text: String| {
        std::fs::write(w.dir.join("settings").join(name), text).map_err(|e| e.to_string())
    };
    let text = |v: Result<String, toml::ser::Error>| v.map_err(|e| e.to_string());
    write(w, "setup.toml", text(toml::to_string(&setup))?)?;
    write(w, "scenes.toml", text(toml::to_string(&backup.scenes))?)?;
    let mut schedule = backup.schedule.clone();
    schedule.on = false; // the effect that ran, whatever the hour
    schedule.rule.clear();
    write(w, "schedule.toml", text(toml::to_string(&schedule))?)?;
    // under the name this version gave it
    write(w, "board-lighting.toml", old("lighting.toml")?)?;
    write(w, "preferences.toml", old("preferences.toml")?)?;
    let mut daemon = Rgbd::start(w)?;
    until("light on its own", 10.0, || {
        wled.shown().iter().any(|c| *c != [0; 3]).then_some(())
    })?;
    let link = Link::open();
    link.wait("the scenes", |e| match e {
        Event::Scenes(s) => (*s == backup.scenes.scene).then_some(()),
        _ => None,
    })?;
    link.wait("the schedule", |e| match e {
        Event::Schedule(s) => (*s == schedule).then_some(()),
        _ => None,
    })?;
    link.wait("the brightness", |e| match e {
        Event::Brightness(v) => (*v == 65).then_some(()),
        _ => None,
    })?;
    drop(link);
    let mut window = Window::open(w)?;
    window.click("Scenes")?;
    // the list in the bar, beside its label
    std::thread::sleep(std::time::Duration::from_millis(500));
    for order in [
        "press 355 28",
        "release 355 28",
        "press 305 67",
        "release 305 67",
    ] {
        window.order(order)?;
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    std::thread::sleep(std::time::Duration::from_secs(1));
    window.shot(&w.dir.join("scenes.png"))?;
    window.order("size 1280 800")?;
    window.click("Settings")?;
    window.click("General")?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    window.shot(&w.dir.join("settings.png"))?;
    window.click("Scenes")?;
    must(
        window
            .tree()?
            .iter()
            .all(|e| e["label"] != "Choose a scene in the bar."),
        "no scene was picked",
    )?;
    must(daemon.runs(), "the background program stopped")?;
    drop(window);
    daemon.quit(w)?;
    // the files as the version before left them are kept
    must(
        w.file("settings/backups/earlier version/board-lighting.toml") == old("lighting.toml")?
            && w.file("settings/backups/earlier version/scenes.toml")
                == text(toml::to_string(&backup.scenes))?,
        "no copy of the settings before the update",
    )?;
    no_crash(w)
}

/// Every settings file damaged: both programs start, say so, and keep a copy of each file they
/// write over.
fn damaged(w: &mut World) -> Outcome {
    const BROKEN: &str = "not [ a = settings file";
    let files = [
        "preferences",
        "schedule",
        "scenes",
        "lighting",
        "network-lighting",
        "effect-settings",
        "setup",
        "window",
    ];
    for f in files {
        w.settings(&format!("{f}.toml"), BROKEN)?;
    }
    let mut daemon = Rgbd::start(w)?;
    let link = Link::open();
    link.wait("the problem told", |e| match e {
        Event::Problem(p) => p.contains(".damaged").then_some(()),
        _ => None,
    })?;
    link.send(Command::Effect(Some(Kind::Fire.defaults())));
    link.send(Command::Brightness(50));
    link.send(Command::SetScenes(Vec::new()));
    drop(link);
    let mut window = Window::open(w)?;
    until("the problem in the window", 10.0, || {
        let all = window.tree().ok()?;
        all.iter()
            .any(|e| e["label"].as_str().is_some_and(|l| l.contains(".damaged")))
            .then_some(())
    })?;
    window.shot(&w.dir.join("damaged.png"))?;
    must(daemon.runs(), "the background program stopped")?;
    drop(window);
    daemon.quit(w)?;
    for f in files {
        must(
            w.file(&format!("settings/{f}.toml.damaged")) == BROKEN,
            &format!("{f}.toml was not kept"),
        )?;
    }
    must(
        w.file("settings/preferences.toml")
            .contains("brightness = 50"),
        "the new brightness was not saved",
    )?;
    no_crash(w)
}

/// A device unplugged while an effect runs and while the PC sleeps is lit again once back, the
/// others light on meanwhile, and the window outlives the background program.
fn mishaps(w: &mut World) -> Outcome {
    let files = devices::from_protocols();
    let device = files
        .iter()
        .find(|d| d.name.contains("BlackWidow"))
        .ok_or("no BlackWidow in the list")?;
    w.plug(&[device])?;
    let wled = lights::Wled::start(30)?;
    let daemon = Rgbd::start(w)?;
    let link = Link::open();
    let leds = link.wait("the keyboard listed", |e| match e {
        Event::Usb { devices, .. } => devices.iter().find(|d| d.0 == device.key()).map(|d| d.2),
        _ => None,
    })?;
    let usb = shimmer_config::FIRST_USB;
    // in the setup file as well, for the start after the crash
    let setup = shimmer_config::Setup {
        header: vec![
            strip(4, wled.address.clone(), 30),
            strip(usb, format!("usb:{}", device.key()), leds),
        ],
        ..Default::default()
    };
    w.settings(
        "setup.toml",
        &toml::to_string(&setup).map_err(|e| e.to_string())?,
    )?;
    shimmer_api::setup_commands(&setup)
        .into_iter()
        .for_each(|c| link.send(c));
    link.send(Command::Effect(Some(Kind::RainbowWave.defaults())));
    let count = |w: &World| w.sent(device.vid, device.pid).len();
    let more = |w: &World, what: &str| {
        let before = count(w);
        until(what, 20.0, || (count(w) > before + 20).then_some(()))
    };
    more(w, "a lit keyboard")?;
    w.plug(&[])?;
    let frames = wled.frames.lock().unwrap().len();
    until("the other light going on", 5.0, || {
        (wled.frames.lock().unwrap().len() > frames + 30).then_some(())
    })?;
    w.plug(&[device])?;
    more(w, "the keyboard lit again once back")?;
    w.event("sleep")?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    w.plug(&[])?;
    w.event("wake")?;
    std::thread::sleep(std::time::Duration::from_secs(1));
    w.plug(&[device])?;
    more(w, "the keyboard lit again after sleep")?;
    drop(link);
    let mut window = Window::open(w)?;
    std::thread::sleep(std::time::Duration::from_secs(1));
    drop(daemon); // killed, as a crash would
    until("the window saying so", 10.0, || {
        let all = window.tree().ok()?;
        all.iter()
            .any(|e| {
                e["label"]
                    .as_str()
                    .is_some_and(|l| l.contains("background program stopped"))
            })
            .then_some(())
    })?;
    drop(window);
    // opened again, the window starts it and the lights resume
    let (frames, sent) = (wled.frames.lock().unwrap().len(), count(w));
    let window = Window::open(w)?;
    let lit = until("lights after a crash", 15.0, || {
        (wled.frames.lock().unwrap().len() > frames + 10 && count(w) > sent + 20).then_some(())
    });
    drop(window);
    // the window started it, so it is not stopped with this check
    w.event("quit")?;
    until("quitting", 10.0, || (!app::serving()).then_some(()))?;
    lit?;
    no_crash(w)
}

/// Whether the light shows `rgb` on every LED.
fn all(wled: &lights::Wled, rgb: [u8; 3]) -> Option<()> {
    let c = wled.shown();
    (!c.is_empty() && c.iter().all(|&l| l == rgb)).then_some(())
}

/// Each kind of rule shows its lighting while its condition holds, and the light goes back after.
fn rules(w: &mut World) -> Outcome {
    use shimmer_api::{Lighting, Rule, Schedule, When};
    let wled = lights::Wled::start(30)?;
    let daemon = Rgbd::start(w)?;
    let link = Link::open();
    link.send(Command::Network(vec![(4, wled.address.clone())]));
    link.send(across(4, 30));
    let solid = |rgb| {
        let mut e = Kind::Solid.defaults();
        e.colour = rgb;
        e
    };
    let own = [0, 0, 200];
    link.send(Command::Effect(Some(solid(own))));
    until("the own lighting", 5.0, || all(&wled, own))?;
    let kinds = [
        (When::App("Game.exe".into()), "front", json!("game.exe")),
        (
            When::Running("OBS64.exe".into()),
            "apps",
            json!(["obs64.exe"]),
        ),
        (When::FullScreen, "full_screen", json!(true)),
        (When::Idle(1), "idle", json!(60)),
        (When::Locked, "locked", json!(true)),
        (When::Battery, "battery", json!(true)),
        (When::Call, "call", json!(true)),
        (
            When::Display("LG TV".into()),
            "displays",
            json!(["DELL U2720Q", "LG TV"]),
        ),
    ];
    let colour = |i: usize| [200, 20 * i as u8, 0];
    let rule = (kinds.iter().enumerate())
        .map(|(i, (when, ..))| Rule {
            on: true,
            when: when.clone(),
            lighting: Lighting::Effect(solid(colour(i))),
            brightness: 100,
            fade: 0,
        })
        .collect();
    link.send(Command::SetSchedule(Schedule {
        rule,
        ..Default::default()
    }));
    for (i, (when, key, value)) in kinds.iter().enumerate() {
        w.set(key, value.clone())?;
        until(&format!("{when:?}"), 5.0, || all(&wled, colour(i)))?;
        w.set(key, json!(null))?;
        until(&format!("back after {when:?}"), 5.0, || all(&wled, own))?;
    }
    drop(link);
    // a display connected while its rule is open can be picked at once
    w.set("displays", json!(["DELL U2720Q"]))?;
    let mut window = Window::open(w)?;
    window.click("Automation")?;
    window.click("LG TV in use")?;
    w.set("displays", json!(["DELL U2720Q", "Beamer"]))?;
    std::thread::sleep(std::time::Duration::from_secs(3));
    window.click("Display")?;
    window.shot(&w.dir.join("displays.png"))?;
    // from LG TV, the rule's own, one up to the new one
    window.order("key Up")?;
    window.order("key Return")?;
    until("the rule holds by its new display", 8.0, || {
        let all = window.tree().ok()?;
        all.iter()
            .any(|e| {
                e["label"]
                    .as_str()
                    .is_some_and(|l| l.contains("Beamer in use, holds now"))
            })
            .then_some(())
    })?;
    drop(window);
    daemon.quit(w)?;
    no_crash(w)
}

/// A period from half an hour before sunset: dark before it, lit after it, moved with the season,
/// and shown in the window.
fn sun(w: &mut World) -> Outcome {
    use shimmer_api::{Lighting, Period, Schedule, Sun};
    // New York: sunset at 20:31 on day 172 (summer time), 16:32 on day 355
    w.set("zone", json!("Eastern Standard Time"))?;
    w.set("date", json!([172, -240]))?;
    w.set("clock", json!(19 * 3600))?;
    let wled = lights::Wled::start(30)?;
    let daemon = Rgbd::start(w)?;
    let link = Link::open();
    link.send(Command::Network(vec![(4, wled.address.clone())]));
    link.send(across(4, 30));
    link.send(Command::Effect(Some(Kind::Solid.defaults())));
    let red = shimmer_api::Effect {
        colour: [200, 0, 0],
        ..Kind::Solid.defaults()
    };
    link.send(Command::SetSchedule(Schedule {
        on: true,
        period: vec![Period {
            name: "Evening".into(),
            days: [true; 7],
            start: 0,
            end: 1430,
            brightness: 100,
            fade: 0,
            fade_minutes: 0,
            lighting: Lighting::Effect(red),
            start_sun: Some(Sun {
                set: true,
                minutes: -30,
            }),
            end_sun: None,
        }],
        ..Default::default()
    }));
    let start = |link: &Link, near: u16| {
        link.wait("the start by the sun", |e| match e {
            Event::Schedule(s) => (s.period.first())
                .filter(|p| p.start.abs_diff(near) < 6)
                .map(|p| p.start),
            _ => None,
        })
    };
    let summer = start(&link, 20 * 60 + 1)?;
    until("the own lighting before it", 5.0, || {
        all(&wled, Kind::Solid.defaults().colour)
    })?;
    // the clock is looked at every 20 s, and at once after a wake
    w.set("clock", json!((u32::from(summer) + 1) * 60))?;
    w.event("wake")?;
    until("the period after it", 5.0, || all(&wled, [200, 0, 0]))?;
    w.set("date", json!([355, -300]))?;
    w.event("wake")?;
    start(&link, 16 * 60 + 2)?;
    drop(link);
    let mut window = Window::open(w)?;
    window.click("Schedule")?;
    std::thread::sleep(std::time::Duration::from_millis(700));
    // Monday evening on the week
    for order in ["press 850 103", "release 850 103"] {
        window.order(order)?;
    }
    std::thread::sleep(std::time::Duration::from_millis(500));
    window.shot(&w.dir.join("sun.png"))?;
    window.order("size 1230 640")?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    window.shot(&w.dir.join("sun-small.png"))?;
    let all = window.tree()?;
    must(
        all.iter().any(|e| e["value"] == "Sunset"),
        "the page does not show the sun",
    )?;
    drop(window);
    daemon.quit(w)?;
    no_crash(w)
}

/// Runs `shimmerctl` in world `w`: what it printed, or its complaint.
fn ctl(w: &World, words: &str) -> Outcome<String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let out = std::process::Command::new(exe.with_file_name("shimmerctl.exe"))
        .env("SHIMMER_SIM", &w.dir)
        .args(words.split(' '))
        .output()
        .map_err(|e| e.to_string())?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    match out.status.success() {
        true => Ok(text(&out.stdout)),
        false => Err(format!("shimmerctl {words}: {}", text(&out.stderr))),
    }
}

/// `shimmerctl` sets a colour and tells what shows; the off timer turns the lights dark at its end
/// (a simulated minute is a second), and a colour by hand, the hotkey's switch or a wake brings
/// them back.
fn timer(w: &mut World) -> Outcome {
    let wled = lights::Wled::start(30)?;
    let daemon = Rgbd::start(w)?;
    let link = Link::open();
    link.send(Command::Network(vec![(4, wled.address.clone())]));
    link.send(across(4, 30));
    let status = |w: &World| -> Outcome<serde_json::Value> {
        serde_json::from_str(&ctl(w, "status json")?).map_err(|e| e.to_string())
    };
    ctl(w, "colour #C80000")?;
    until("the colour", 5.0, || all(&wled, [200, 0, 0]))?;
    let dark = || all(&wled, [0; 3]);
    let ends = |w: &World, what: &str| {
        ctl(w, "off-in 3")?;
        let s = status(w)?;
        must(
            s["effect"] == "Solid colour" && s["off_in"] == 1 && s["dark"] == false,
            &format!("status: {s}"),
        )?;
        until(what, 6.0, dark)?;
        must(status(w)?["dark"] == true, "status does not say dark")
    };
    ends(w, "dark after the wait")?;
    ctl(w, "colour blue")?;
    until("a colour by hand", 5.0, || all(&wled, [0, 0, 255]))?;
    ends(w, "dark again")?;
    ctl(w, "toggle")?;
    until("the switch", 5.0, || all(&wled, [0, 0, 255]))?;
    ends(w, "dark a third time")?;
    w.event("sleep")?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    w.event("wake")?;
    until("light after a wake", 10.0, || all(&wled, [0, 0, 255]))?;
    ctl(w, "off-in 3")?;
    ctl(w, "off-in 0")?;
    std::thread::sleep(std::time::Duration::from_secs(4));
    must(dark().is_none(), "a wait that was ended still came")?;
    must(ctl(w, "colour reddish").is_err(), "a colour that is none")?;
    w.event("menu")?;
    until("the tray menu", 3.0, || {
        w.file("menu.log")
            .contains("Lights off in > 30 minutes")
            .then_some(())
    })?;
    ctl(w, "off-in 90")?;
    drop(link);
    let mut window = Window::open(w)?;
    until("the time left on Home", 5.0, || {
        let all = window.tree().ok()?;
        all.iter()
            .any(|e| {
                e["label"]
                    .as_str()
                    .is_some_and(|l| l.contains("Off in 2 min"))
            })
            .then_some(())
    })?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    window.shot(&w.dir.join("timer.png"))?;
    drop(window);
    daemon.quit(w)?;
    no_crash(w)
}

/// The shuffle shows an effect and a scene in turn (a simulated minute is a second), waits while a
/// rule shows, goes on after a restart, and stops when something else is picked by hand; the
/// lights switch turns them dark and back.
fn shuffle(w: &mut World) -> Outcome {
    use shimmer_api::{Layer, Lighting, Rule, Scene, Schedule, Shuffle, When};
    let wled = lights::Wled::start(30)?;
    let daemon = Rgbd::start(w)?;
    let link = Link::open();
    link.send(Command::Network(vec![(4, wled.address.clone())]));
    link.send(across(4, 30));
    let solid = |rgb| {
        let mut e = Kind::Solid.defaults();
        e.colour = rgb;
        e
    };
    let (red, blue, green) = ([200, 0, 0], [0, 0, 200], [0, 200, 0]);
    link.send(Command::SetScenes(vec![Scene {
        name: "Red".into(),
        layer: vec![Layer::whole(solid(red))],
        ..Default::default()
    }]));
    link.send(Command::Effect(Some(solid(blue))));
    until("the effect by hand", 5.0, || all(&wled, blue))?;
    let set = Shuffle {
        on: true,
        every: 3,
        random: false,
        effects: vec![Kind::Solid],
        scenes: vec!["Red".into(), "Deleted".into()],
        turned: 0,
    };
    link.send(Command::SetShuffle(set));
    until("the first turn at once", 2.0, || all(&wled, red))?;
    link.wait("what comes next", |e| match e {
        Event::Shuffle { set, next, at } => {
            (set.on && next == "Solid colour" && at.is_some()).then_some(())
        }
        _ => None,
    })?;
    until("the effect's turn", 6.0, || all(&wled, blue))?;
    // a setting of the effect that shows is no other effect
    link.send(Command::Effect(Some(solid(green))));
    until("a changed setting", 2.0, || all(&wled, green))?;
    until("the scene's turn", 6.0, || all(&wled, red))?;
    until("the effect as it was left", 6.0, || all(&wled, green))?;
    link.send(Command::ToggleLights);
    until("the lights off", 3.0, || all(&wled, [0; 3]))?;
    link.send(Command::ToggleLights);
    until("the lights on", 3.0, || {
        all(&wled, red).or(all(&wled, green))
    })?;
    let rule = [90, 0, 90];
    link.send(Command::SetSchedule(Schedule {
        rule: vec![Rule {
            on: true,
            when: When::Locked,
            lighting: Lighting::Effect(solid(rule)),
            brightness: 100,
            fade: 0,
        }],
        ..Default::default()
    }));
    w.set("locked", json!(true))?;
    until("the rule", 6.0, || all(&wled, rule))?;
    std::thread::sleep(std::time::Duration::from_secs(5));
    must(all(&wled, rule).is_some(), "a turn came over the rule")?;
    w.set("locked", json!(false))?;
    until("the turns after the rule", 8.0, || all(&wled, red))?;
    until("the next one", 6.0, || all(&wled, green))?;
    let mut window = {
        drop(link);
        Window::open(w)?
    };
    std::thread::sleep(std::time::Duration::from_millis(1500));
    window.shot(&w.dir.join("shuffle.png"))?;
    drop(window);
    daemon.quit(w)?;
    let daemon = Rgbd::start(w)?;
    let link = Link::open();
    link.send(Command::Network(vec![(4, wled.address.clone())]));
    link.send(across(4, 30));
    until("red after a restart", 12.0, || all(&wled, red))?;
    until("green after a restart", 8.0, || all(&wled, green))?;
    link.send(Command::Effect(Some(Kind::Plasma.defaults())));
    link.wait("the stop", |e| match e {
        Event::Shuffle { set, next, .. } => (!set.on && next.is_empty()).then_some(()),
        _ => None,
    })?;
    std::thread::sleep(std::time::Duration::from_secs(4));
    must(all(&wled, red).is_none(), "a turn came after the stop")?;
    drop(link);
    daemon.quit(w)?;
    no_crash(w)
}

/// A device whose start takes the program down is found and left alone, with a Windows
/// notification and the other device lit, until it is turned off and on again.
fn crash(w: &mut World) -> Outcome {
    let files = devices::from_protocols();
    let named = |n: &str| (files.iter().find(|d| d.name.contains(n))).ok_or("no such device");
    let (bad, good) = (named("BlackWidow")?, named("Rival 3")?);
    let mut plugged = vec![bad.clone(), good.clone()];
    for c in &mut plugged[0].collections {
        c["fault"] = json!("crash");
    }
    w.plug(&[&plugged[0], &plugged[1]])?;
    let usb = shimmer_config::FIRST_USB;
    let output =
        |number, d: &devices::Device, leds| strip(number, format!("usb:{}", d.key()), leds);
    let setup = shimmer_config::Setup {
        header: vec![output(usb, bad, 20), output(usb + 1, good, 2)],
        ..Default::default()
    };
    let text = toml::to_string(&setup).map_err(|e| e.to_string())?;
    w.settings("setup.toml", &text)?;
    w.settings(
        "lighting.toml",
        &toml::to_string(&shimmer_config::Running {
            effect: Some(Kind::Solid.defaults()),
            scene: None,
        })
        .map_err(|e| e.to_string())?,
    )?;
    // it goes down with both starting, then with the one to blame
    for _ in 0..2 {
        let mut p = app::start(w, "rgbd.exe", false)?;
        until("the crash", 10.0, || p.try_wait().ok().flatten())?;
    }
    let sent = |w: &World, d: &devices::Device| {
        (w.sent(d.vid, d.pid).iter())
            .filter(|r| r.1 != "open")
            .count()
    };
    let before = (sent(w, bad), sent(w, good));
    let mut daemon = Rgbd::start(w)?;
    until("the other device lit", 10.0, || {
        (sent(w, good) > before.1).then_some(())
    })?;
    until("the notification", 10.0, || {
        w.file("notices.log")
            .contains("started Razer")
            .then_some(())
    })?;
    std::thread::sleep(std::time::Duration::from_secs(2));
    must(daemon.runs(), "it went down again")?;
    must(
        !w.file("notices.log").contains("SteelSeries"),
        "the other device was blamed",
    )?;
    must(sent(w, bad) == before.0, "the held device was written to")?;
    // mended, then turned off and on
    w.plug(&[bad, good])?;
    let link = Link::open();
    let network = |on: bool| {
        let all = setup.header.iter().skip(usize::from(!on));
        Command::Network(all.map(|h| (h.number, h.address.clone())).collect())
    };
    link.send(network(false));
    std::thread::sleep(std::time::Duration::from_millis(300));
    link.send(network(true));
    link.send(across(usb, 20));
    until("the device lit once tried again", 10.0, || {
        (sent(w, bad) > before.0).then_some(())
    })?;
    until("nothing noted", 5.0, || {
        w.file("settings/devices-starting.txt")
            .is_empty()
            .then_some(())
    })?;
    drop(link);
    daemon.quit(w)?;
    no_crash(w)
}

/// A picture added on the Effects page plays across the devices at once; a file that is no picture
/// is refused, and the lighting stays.
fn picture(w: &mut World) -> Outcome {
    // 40 by 20 pixels, red on the left and blue on the right, as a 24-bit BMP
    let (across_px, down) = (40_u32, 20_u32);
    let mut bmp = b"BM".to_vec();
    for v in [54 + across_px * down * 3, 0, 54, 40, across_px, down] {
        bmp.extend(v.to_le_bytes());
    }
    bmp.extend([1, 0, 24, 0]);
    bmp.extend([0; 24]);
    for i in 0..across_px * down {
        let left = i % across_px < across_px / 2;
        bmp.extend(if left { [0, 0, 255] } else { [255, 0, 0] });
    }
    let (good, bad) = (w.dir.join("My desk.bmp"), w.dir.join("notes.png"));
    std::fs::write(&good, bmp).map_err(|e| e.to_string())?;
    std::fs::write(&bad, "hello").map_err(|e| e.to_string())?;

    let wled = lights::Wled::start(30)?;
    let setup = shimmer_config::Setup {
        header: vec![strip(4, wled.address.clone(), 30)],
        ..Default::default()
    };
    let text = toml::to_string(&setup).map_err(|e| e.to_string())?;
    w.settings("setup.toml", &text)?;
    let daemon = Rgbd::start(w)?;
    Link::open().send(Command::Effect(Some(Kind::Solid.defaults())));
    let mut window = Window::open(w)?;
    window.click("Effects")?;
    window.click("Search effects")?;
    window.order("type Your effects")?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    window.click("Your effects")?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    let own = Kind::Solid.defaults().colour;
    w.set("file", json!(good.to_string_lossy()))?;
    must(wled.shown().iter().all(|c| *c == own), "an empty list ran")?;
    window.click("Add a picture or GIF")?;
    let shown = || {
        let c = wled.shown();
        let (left, right) = (c.first()?, c.last()?);
        (left[0] > 200 && left[2] < 40 && right[2] > 200 && right[0] < 40).then_some(())
    };
    until("the picture on the lights", 6.0, shown)?;
    std::thread::sleep(std::time::Duration::from_millis(700));
    window.shot(&w.dir.join("picture.png"))?;
    w.set("file", json!(bad.to_string_lossy()))?;
    window.click("Add a picture or GIF")?;
    until("a word on the wrong file", 5.0, || {
        let all = window.tree().ok()?;
        (all.iter()
            .any(|e| e.to_string().contains("Could not add the picture")))
        .then_some(())
    })?;
    window.order("size 1230 640")?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    window.shot(&w.dir.join("picture-small.png"))?;
    must(shown().is_some(), "the lighting changed")?;
    drop(window);
    daemon.quit(w)?;
    no_crash(w)
}

/// A renamed scene has its new name on every page and in every file that names it, also when the
/// rename is undone; a taken name gets a number, and what was typed counts however typing ends.
fn names(w: &mut World) -> Outcome {
    use shimmer_api::{Layer, Lighting, Rule, Scene, Schedule, Shuffle, When};
    let scene = |name: &str| Scene {
        name: name.into(),
        layer: vec![Layer::whole(Kind::Solid.defaults())],
        ..Default::default()
    };
    let text = |v: toml::Value| toml::to_string(&v).map_err(|e| e.to_string());
    let value = |v: Result<toml::Value, toml::ser::Error>| v.map_err(|e| e.to_string());
    let scenes = shimmer_config::Scenes {
        scene: vec![scene("Evening"), scene("Gaming")],
    };
    w.settings(
        "scenes.toml",
        &text(value(toml::Value::try_from(&scenes))?)?,
    )?;
    let schedule = Schedule {
        rule: vec![Rule {
            on: true,
            when: When::Locked,
            lighting: Lighting::Scene("Evening".into()),
            brightness: 100,
            fade: 0,
        }],
        ..Default::default()
    };
    w.settings(
        "schedule.toml",
        &text(value(toml::Value::try_from(&schedule))?)?,
    )?;
    let prefs = shimmer_config::Preferences {
        shuffle: Shuffle {
            scenes: vec!["Evening".into(), "Gaming".into()],
            ..Default::default()
        },
        ..Default::default()
    };
    w.settings(
        "preferences.toml",
        &text(value(toml::Value::try_from(&prefs))?)?,
    )?;
    let daemon = Rgbd::start(w)?;
    let mut window = Window::open(w)?;
    let pause = || std::thread::sleep(std::time::Duration::from_millis(900)); // a step of its own
    // on every page and in every file that names the scene
    let everywhere = |window: &mut Window, w: &World, new: &str, old: &str| -> Outcome {
        for (page, says) in [
            ("Scenes", new.to_string()),
            ("Automation", format!("Scene: {new}, 100%")),
            ("Home", new.to_string()),
        ] {
            window.click(page)?;
            until(&format!("\"{says}\" on {page}"), 5.0, || {
                let all = window.tree().ok()?;
                let shows = |t: &str| all.iter().any(|e| e["label"] == t);
                (shows(&says) && !shows(old)).then_some(())
            })
            .map_err(|e| {
                let _ = window.shot(&w.dir.join("names-failed.png"));
                let all = window.tree().unwrap_or_default();
                let labels: Vec<_> = all.iter().map(|e| e["label"].to_string()).collect();
                format!("{e}: {}", labels.join(" "))
            })?;
        }
        for file in ["scenes", "schedule", "preferences"] {
            until(&format!("{new} in {file}.toml"), 5.0, || {
                let text = w.file(&format!("settings/{file}.toml"));
                (text.contains(&format!("\"{new}\"")) && !text.contains(&format!("\"{old}\"")))
                    .then_some(())
            })?;
        }
        window.click("Scenes")
    };
    // the first scene, from the empty picker in the bar
    window.click("Scenes")?;
    window.order("press 345 24")?;
    window.order("release 345 24")?;
    window.order("key Return")?;
    everywhere(&mut window, w, "Evening", "TV")?;
    window.click("Rename this scene")?;
    window.order("type TV")?;
    window.order("key Return")?;
    everywhere(&mut window, w, "TV", "Evening")?;
    window.shot(&w.dir.join("names.png"))?;
    pause();
    // a taken name gets a number, and what was typed counts without Enter
    window.click("Rename this scene")?;
    window.order("type Gaming")?;
    window.click("Rename this scene")?;
    everywhere(&mut window, w, "Gaming (2)", "TV")?;
    pause();
    window.click("Rename this scene")?;
    window.order("type Films")?;
    window.click("Effects")?;
    everywhere(&mut window, w, "Films", "Gaming (2)")?;
    for back in ["Gaming (2)", "TV", "Evening"] {
        window.click("Undo")?;
        everywhere(&mut window, w, back, "Films")?;
    }
    drop(window);
    daemon.quit(w)?;
    no_crash(w)
}

/// Undo and Redo on the Scenes page, by button and by key, and a list worked with the keys alone.
fn editing(w: &mut World) -> Outcome {
    let daemon = Rgbd::start(w)?;
    let mut window = Window::open(w)?;
    let pause = || std::thread::sleep(std::time::Duration::from_millis(900)); // a step of its own
    let saved = |w: &World| -> Vec<String> {
        let file = w.file("settings/scenes.toml");
        let all: shimmer_config::Scenes = toml::from_str(&file).unwrap_or_default();
        all.scene.into_iter().map(|s| s.name).collect()
    };
    let scenes = |w: &World, what: &str, names: &[&str]| {
        until(what, 5.0, || (saved(w) == names).then_some(()))
            .map_err(|e| format!("{e}: {:?}", saved(w)))
    };
    window.click("Scenes")?;
    window.click("New scene")?;
    scenes(w, "a new scene", &["Scene 1"])?;
    pause();
    window.order("type Evening")?;
    window.order("key Return")?;
    scenes(w, "its name", &["Evening"])?;
    pause();
    window.click("Undo")?;
    scenes(w, "the name undone", &["Scene 1"])?;
    window.click("Undo")?;
    scenes(w, "the scene undone", &[])?;
    window.click("Redo")?;
    window.click("Redo")?;
    scenes(w, "both redone", &["Evening"])?;
    window.order("size 1230 640")?;
    pause();
    window.shot(&w.dir.join("scenes-small.png"))?;
    window.click("Home")?;
    window.click("Scenes")?;
    pause();
    for order in ["ctrl down", "type z", "ctrl up"] {
        window.order(order)?;
    }
    scenes(w, "Ctrl+Z", &["Scene 1"])?;

    // the light variant, at once and kept
    window.order("size 1280 800")?;
    window.click("Settings")?;
    window.click("General")?;
    window.click("Light")?;
    until("the light variant kept", 5.0, || {
        w.file("settings/window.toml")
            .contains("light = true")
            .then_some(())
    })?;
    pause();
    window.shot(&w.dir.join("light.png"))?;
    // another theme, picked with the keys, kept beside the colour
    let theme = |window: &mut Window| -> Outcome<(f64, f64)> {
        until("the themes", 5.0, || {
            let all = window.tree().ok()?;
            let e = all
                .iter()
                .find(|e| e["role"] == "Combobox" && e["value"] == "Glass")?;
            let n = |i: usize| e["at"][i].as_f64().unwrap_or(0.0);
            Some((n(0) + n(2) / 2.0, n(1) + n(3) / 2.0))
        })
    };
    let (x, y) = theme(&mut window)?;
    window.order(&format!("press {x} {y}"))?;
    window.order(&format!("release {x} {y}"))?;
    pause();
    window.order("key Down")?;
    window.order("key Return")?;
    until("the soft theme kept", 5.0, || {
        let f = w.file("settings/window.toml");
        (f.contains("look = \"Soft\"") && f.contains("light = true")).then_some(())
    })?;
    pause();
    window.shot(&w.dir.join("soft.png"))?;

    window.click("Schedule")?;
    pause();
    let held = "Hold until this period ends";
    let value = |window: &mut Window| -> Outcome<(String, f64, f64)> {
        until("the list", 5.0, || {
            let all = window.tree().ok()?;
            let e = all.iter().find(|e| {
                e["role"] == "Combobox" && e["value"].as_str().is_some_and(|v| v != "")
            })?;
            let n = |i: usize| e["at"][i].as_f64().unwrap_or(0.0);
            let text = e["value"].as_str()?.to_string();
            Some((text, n(0) + n(2) / 2.0, n(1) + n(3) / 2.0))
        })
    };
    let (text, x, y) = value(&mut window)?;
    must(text == held, &format!("another list: {text}"))?;
    window.order(&format!("press {x} {y}"))?;
    window.order(&format!("release {x} {y}"))?;
    pause();
    window.order("key Down")?;
    pause();
    window.shot(&w.dir.join("list.png"))?;
    must(value(&mut window)?.0 == held, "chosen before Enter")?;
    window.order("key Return")?;
    pause();
    let now = value(&mut window)?.0;
    must(now != held, "Enter chose nothing")?;
    // closed again, with the keys back on the list itself
    window.order("key Up")?;
    pause();
    must(value(&mut window)?.0 == held, "the keys did not come back")?;
    drop(window);
    daemon.quit(w)?;
    no_crash(w)
}

/// A WLED light found on the network from the Devices page: nothing typed, its own name and LED
/// count taken, and lit at once.
fn find(w: &mut World) -> Outcome {
    let wled = lights::Wled::start(48)?;
    let daemon = Rgbd::start(w)?;
    Link::open().send(Command::Effect(Some(Kind::Solid.defaults())));
    let mut window = Window::open(w)?;
    let shows = |window: &mut Window, text: &str| {
        until(&format!("\"{text}\" on show"), 6.0, || {
            let all = window.tree().ok()?;
            (all.iter().any(|e| e.to_string().contains(text))).then_some(())
        })
    };
    window.click("Devices")?;
    window.click("Add network device")?;
    shows(&mut window, "No new light answered")?;
    window.shot(&w.dir.join("none.png"))?;
    let at = lights::Wled::findable("Desk lamp", 48)?;
    w.set("network", json!({"mdns": at}))?;
    window.click("Look again")?;
    shows(&mut window, "48 LEDs")?;
    window.order("size 1230 640")?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    window.shot(&w.dir.join("found.png"))?;
    window.click("Desk lamp")?;
    until("the light lit", 6.0, || {
        all(&wled, Kind::Solid.defaults().colour)
    })?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    window.shot(&w.dir.join("used.png"))?;
    let setup = w.file("settings/setup.toml");
    must(
        setup.contains("Desk lamp") && setup.contains("localhost") && setup.contains("leds = 48"),
        &format!("the setup holds something else: {setup}"),
    )?;
    drop(window);
    daemon.quit(w)?;
    no_crash(w)
}

/// One click on the tray icon opens the window, and so does a double-click, once.
fn tray(w: &mut World) -> Outcome {
    let daemon = Rgbd::start(w)?;
    let opened = |w: &World| w.file("opened.log").lines().count();
    w.event("click")?;
    until("opened by a click", 5.0, || (opened(w) == 1).then_some(()))?;
    std::thread::sleep(std::time::Duration::from_millis(1200));
    w.event("click")?;
    w.event("click")?;
    until("opened by a double-click", 5.0, || {
        (opened(w) == 2).then_some(())
    })?;
    std::thread::sleep(std::time::Duration::from_millis(600));
    must(opened(w) == 2, "a double-click opened twice")?;
    daemon.quit(w)?;
    no_crash(w)
}

/// A newer version is told of once in a notification while no window is open, and a click on it
/// opens Settings, Updates; nothing is looked for once the daily look is off.
fn release(w: &mut World) -> Outcome {
    let file = |end: &str| {
        let url = format!("https://github.com/Armin-GS/shimmer-rgb/x{end}");
        json!({"name": format!("x{end}"), "browser_download_url": url})
    };
    let ends = [
        "-setup.msi",
        "-setup.msi.sha256",
        "-portable.zip",
        "-portable.zip.sha256",
    ];
    let out = |version: &str| {
        json!([{"tag_name": version, "draft": false, "prerelease": false,
            "html_url": "https://github.com/Armin-GS/shimmer-rgb", "assets": ends.map(file)}])
    };
    w.settings(
        "window.toml",
        "welcomed = true\nclose_note_shown = true\nno_update_check = true\n",
    )?;
    w.set("releases", out("v9.0.0"))?;
    let daemon = Rgbd::start(w)?;
    let told = |w: &World| w.file("notices.log").matches("is out").count();
    std::thread::sleep(std::time::Duration::from_secs(4));
    must(told(w) == 0, "looked with the daily look off")?;
    w.settings("window.toml", "welcomed = true\nclose_note_shown = true\n")?;
    until("the notification", 6.0, || (told(w) == 1).then_some(()))?;
    std::thread::sleep(std::time::Duration::from_secs(3));
    must(told(w) == 1, "told twice")?;
    w.event("notice")?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    let mut window = Window::open(w)?;
    until("the Updates section", 6.0, || {
        let all = window.tree().ok()?;
        (all.iter()
            .any(|e| e.to_string().contains("Version 9.0.0 is out")))
        .then_some(())
    })?;
    window.shot(&w.dir.join("release.png"))?;
    drop(window);
    daemon.quit(w)?;
    let daemon = Rgbd::start(w)?;
    std::thread::sleep(std::time::Duration::from_secs(3));
    must(told(w) == 1, "told again after a restart")?;
    daemon.quit(w)?;
    no_crash(w)
}

/// Every maker's light found, paired where it has to be, lit in the effect's colour through its
/// own commands, and given back as it was at Quit; its key stays out of the setup.
/// A light becomes a backlight on the Devices page; its zones are pulled, opened, numbered and
/// carried to another canvas on the Layout page, and copy the screen where they are.
fn backlight(w: &mut World) -> Outcome {
    use shimmer_config::Setup;
    let wled = lights::Wled::start(12)?;
    let mut setup = Setup::default();
    let n = setup.add_network().ok_or("no room")?;
    let h = setup.header_mut(n);
    (h.name, h.address, h.off) = ("Strip".into(), wled.address.clone(), false);
    h.component[0].name = "TV".into();
    h.component[0].leds = 12;
    setup.add_space();
    w.settings(
        "setup.toml",
        &toml::to_string(&setup).map_err(|e| e.to_string())?,
    )?;
    // the left half of the screen red, the right half blue
    w.set("screen", json!([[255, 0, 0], [0, 0, 255]]))?;
    let daemon = Rgbd::start(w)?;
    Link::open().send(Command::Effect(Some(Kind::Screen.defaults())));
    let mut window = Window::open(w)?;
    let pause = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
    let part = |w: &World| {
        let s: Setup = toml::from_str(&w.file("settings/setup.toml")).ok()?;
        s.header
            .iter()
            .find(|h| h.number == n)?
            .component
            .first()
            .cloned()
    };
    let kept = |w: &World, what: &str, ok: &dyn Fn(&shimmer_config::Component) -> bool| {
        until(what, 5.0, || part(w).filter(|c| ok(c)).map(drop))
            .map_err(|e| format!("{e}: {:?}", part(w).and_then(|c| c.zones())))
    };
    let middle = |window: &mut Window, label: &str| {
        until(&format!("\"{label}\" on show"), 5.0, || {
            let all = window.tree().ok()?;
            let e = all.iter().find(|e| e["label"] == label)?;
            let n = |i: usize| e["at"][i].as_f64().unwrap_or(0.0);
            Some((n(0) + n(2) / 2.0, n(1) + n(3) / 2.0))
        })
    };

    window.click("Devices")?;
    window.click("Strip")?;
    pause(300);
    let (x, y) = until("its type", 5.0, || {
        let all = window.tree().ok()?;
        let e = all
            .iter()
            .find(|e| e["role"] == "Combobox" && e["value"] == "Strip")?;
        let n = |i: usize| e["at"][i].as_f64().unwrap_or(0.0);
        Some((n(0) + n(2) / 2.0, n(1) + n(3) / 2.0))
    })?;
    window.order(&format!("press {x} {y}"))?;
    window.order(&format!("release {x} {y}"))?;
    pause(300);
    window.order("key Down")?;
    window.order("key Return")?;
    kept(w, "the type kept", &|c| c.kind == "Backlight")?;
    window.shot(&w.dir.join("devices.png"))?;

    window.click("Layout")?;
    window.click("TV zone 1")?;
    // a zone beside the middle of the screen holds a little of the blend from red to blue
    let near = |a: [u8; 3], b: [u8; 3]| (0..3).all(|i| a[i].abs_diff(b[i]) <= 16);
    let shows = |what: &str, want: &[(usize, [u8; 3])]| {
        until(what, 5.0, || {
            let now = wled.shown();
            want.iter()
                .all(|&(i, c)| now.get(i).is_some_and(|&v| near(v, c)))
                .then_some(())
        })
        .map_err(|e| format!("{e}: {:?}", wled.shown()))
    };
    let (red, blue, dark, lit) = ([255, 0, 0], [0, 0, 255], [0; 3], [48; 3]);
    let halves = [
        (0, red),
        (2, red),
        (3, red),
        (4, blue),
        (6, blue),
        (8, blue),
        (11, red),
    ];
    shows("each zone in the colour beside it", &halves)?;
    // half the value is about a fifth of the light, on a screen and so on its backlight
    w.set("screen", json!([[128, 128, 128]]))?;
    shows(
        "a grey as bright as the screen's",
        &[(0, [56; 3]), (6, [56; 3])],
    )?;
    w.set("screen", json!([[255, 0, 0], [0, 0, 255]]))?;
    shows("red and blue again", &halves)?;

    // the start of the top pulled in: its zone alone is lit meanwhile, then both ends and the
    // bottom have moved, in one step back with Undo
    let (x, y) = middle(&mut window, "Top start")?;
    let (end, _) = middle(&mut window, "Top end")?;
    let long = end - x;
    window.order(&format!("press {x} {y}"))?;
    let mut slowest = 0;
    for i in 1..=30 {
        let start = std::time::Instant::now();
        window.order(&format!(
            "move {} {y}",
            x + long * 0.2 * f64::from(i) / 30.0
        ))?;
        slowest = slowest.max(start.elapsed().as_millis());
    }
    let held = (x + long * 0.2, y);
    shows(
        "the held zone lit alone",
        &[(2, lit), (3, dark), (11, dark)],
    )?;
    pause(700);
    window.shot(&w.dir.join("pulled.png"))?;
    println!("        a step of the drag takes {slowest} ms at most");
    // a step draws the whole window, which this build does slowly
    must(
        slowest < 500,
        &format!("a step of the drag took {slowest} ms"),
    )?;
    window.order(&format!("release {} {}", held.0, held.1))?;
    let ends = |side: usize, from: f32, to: f32| {
        move |c: &shimmer_config::Component| {
            let r = c.zones().map(|b| b.sides[side].range()).unwrap_or_default();
            (r[0] - from).abs() < 0.006 && (r[1] - to).abs() < 0.006
        }
    };
    kept(w, "the top's ends", &ends(1, 0.2, 0.8))?;
    kept(w, "the bottom's ends", &ends(3, 0.2, 0.8))?;
    shows("the screen again", &halves)?;
    pause(900);
    window.click("Undo")?;
    kept(w, "the pull undone", &ends(1, 0.0, 1.0))?;
    window.click("Redo")?;
    kept(w, "the pull redone", &ends(1, 0.2, 0.8))?;

    // a border opened with its chain
    let (x, y) = middle(&mut window, "Top border 2")?;
    window.order(&format!("move {x} {y}"))?;
    window.click("Let these two zones part or overlap")?;
    kept(w, "the border open", &|c| {
        c.zones().is_some_and(|b| b.open(1, 2) && b.open(3, 2))
    })?;
    window.click("Split evenly again")?;
    kept(w, "the border joined", &|c| {
        c.zones().is_some_and(|b| !b.open(1, 2))
    })?;

    // zone 1 at the right end of the top, and the other way round
    window.click("Pick zone 1")?;
    shows("zone 1 lit", &[(0, lit), (1, dark)])?;
    window.shot(&w.dir.join("pick.png"))?;
    window.click("TV zone 6")?;
    kept(w, "the first zone", &|c| {
        c.zones()
            .is_some_and(|b| b.order()[..2] == [(1, 3), (2, 0)])
    })?;
    window.click("Reverse")?;
    kept(w, "the way round", &|c| {
        c.zones()
            .is_some_and(|b| b.order()[..2] == [(1, 3), (1, 2)])
    })?;
    shows(
        "the screen in the new order",
        &[(0, blue), (2, red), (3, red)],
    )?;
    // a film's black bars: the zones above and below keep the picture's colours
    w.set("film_bars", json!(4))?;
    pause(2500);
    let film = [(0, blue), (2, red), (6, red), (9, blue)];
    shows("the film between its bars", &film)?;
    w.set("film_bars", json!(0))?;
    window.click("Run a light from 1 to 12")?;
    shows("the light at zone 3", &[(2, lit), (0, dark)])?;
    window.shot(&w.dir.join("run.png"))?;
    window.click("Stop Run a light from 1 to 12")?;
    shows("the screen after it", &[(0, blue), (3, red)])?;

    // carried by its name onto the other canvas
    let (x, y) = middle(&mut window, "TV zone 1")?;
    let (to, down) = middle(&mut window, "Space 1")?;
    window.order(&format!("press {x} {y}"))?;
    for i in 1..=10 {
        let k = f64::from(i) / 10.0;
        window.order(&format!(
            "move {} {}",
            x + (to - x) * k,
            y + (down + 60.0 - y) * k
        ))?;
    }
    pause(200);
    window.shot(&w.dir.join("carried.png"))?;
    window.order(&format!("release {to} {}", down + 60.0))?;
    kept(w, "the other canvas", &|c| c.space != 0)?;
    shows("the screen on that canvas", &[(0, blue), (3, red)])?;
    window.shot(&w.dir.join("moved.png"))?;
    drop(window);
    daemon.quit(w)
}

/// A backlight with red and green swapped, a weak blue and a gamma of its own is matched to the
/// screen by someone who only compares hues; afterwards colours it never saw look right too.
fn match_screen(w: &mut World) -> Outcome {
    use shimmer_config::{Setup, tune};
    let wled = lights::Wled::start(12)?;
    let mut setup = Setup::default();
    let n = setup.add_network().ok_or("no room")?;
    let h = setup.header_mut(n);
    (h.name, h.address, h.off) = ("Strip".into(), wled.address.clone(), false);
    let c = &mut h.component[0];
    (c.name, c.leds, c.kind) = ("TV".into(), 12, "Backlight".into());
    c.place = Some(shimmer_config::Place::CENTRE);
    w.settings(
        "setup.toml",
        &toml::to_string(&setup).map_err(|e| e.to_string())?,
    )?;
    let daemon = Rgbd::start(w)?;
    Link::open().send(Command::Effect(Some(Kind::Screen.defaults())));
    let mut window = Window::open(w)?;
    let pause = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
    // hue and paleness (CIE u' and v') of light from a red, green and blue at these points (CIE x
    // and y) and strengths: LEDs as in strips, and a screen's
    let hue = |light: [f32; 3], points: [[f32; 3]; 3]| {
        let mut sum = [0.0f32; 3];
        for (l, [x, y, strong]) in light.into_iter().zip(points) {
            let one = [x / y, 1.0, (1.0 - x - y) / y];
            (0..3).for_each(|k| sum[k] += l * strong * one[k]);
        }
        let all = (sum[0] + 15.0 * sum[1] + 3.0 * sum[2]).max(1e-6);
        [4.0 * sum[0] / all, 9.0 * sum[1] / all]
    };
    const LEDS: [[f32; 3]; 3] = [[0.685, 0.312, 0.34], [0.18, 0.69, 0.6], [0.137, 0.08, 0.06]];
    const SCREEN: [[f32; 3]; 3] = [
        [0.64, 0.33, 0.2126],
        [0.3, 0.6, 0.7152],
        [0.15, 0.06, 0.0722],
    ];
    let wall = |led: usize| {
        let v = wled.shown().get(led).copied().unwrap_or_default();
        let light = v.map(|v| (f32::from(v) / 255.0).powf(1.8));
        hue([light[1], light[0], light[2]], LEDS)
    };
    let screen = |c: [u8; 3]| hue(c.map(shimmer_canvas::to_light), SCREEN);
    let off = |c: [u8; 3]| {
        let (a, b) = (wall(0), screen(c));
        (a[0] - b[0]).hypot(a[1] - b[1])
    };
    let part = |w: &World| {
        let s: Setup = toml::from_str(&w.file("settings/setup.toml")).ok()?;
        (s.header.iter().find(|h| h.number == n)?.component.first()).cloned()
    };
    // colours the matching does not use, as the wall shows them
    let unseen = |w: &mut World, what: &str| -> Result<f32, String> {
        let mut most = 0.0f32;
        for c in [[230, 60, 30], [40, 170, 60], [120, 120, 120], [90, 60, 200]] {
            w.set("screen", json!([c]))?;
            pause(900);
            most = most.max(off(c));
        }
        println!("        {what}: hues off by {most:.3} at most");
        Ok(most)
    };
    let before = unseen(w, "before")?;

    window.click("Devices")?;
    window.click("Strip")?;
    pause(300);
    window.shot(&w.dir.join("before.png"))?;
    window.click("Match to the screen")?;
    let same = |v: [u8; 3], c: [u8; 3]| (0..3).all(|i| v[i].abs_diff(c[i]) <= 2);
    let zones = |what: &str, c: [u8; 3]| {
        until(what, 5.0, || {
            wled.shown().iter().any(|v| same(*v, c)).then_some(())
        })
    };
    zones("red beside red", [255, 0, 0])?;
    window.shot(&w.dir.join("order.png"))?;
    window.click("Swap red and green")?;
    window.click("They are")?;

    // looks for the spot of the pad where the wall is closest to the screen's colour
    let find = |window: &mut Window, shown: [u8; 3]| -> Result<f32, String> {
        let at = until("the pad", 5.0, || {
            let all = window.tree().ok()?;
            let e = all.iter().find(|e| e["label"] == "Look of the wall")?;
            Some([0, 1, 2, 3].map(|i| e["at"][i].as_f64().unwrap_or(0.0)))
        })?;
        let mut look = |[x, y]: [f64; 2]| -> Result<f32, String> {
            let (x, y) = (
                at[0] + (x + 1.0) / 2.0 * at[2],
                at[1] + (y + 1.0) / 2.0 * at[3],
            );
            window.order(&format!("press {x} {y}"))?;
            window.order(&format!("release {x} {y}"))?;
            pause(70);
            Ok(off(shown))
        };
        let (mut spot, mut step) = ([0.0f64; 2], 0.4);
        let mut best = look(spot)?;
        while step > 0.015 {
            let mut better = false;
            for (x, y) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                let next = [spot[0] + x * step, spot[1] + y * step];
                if next.iter().any(|v| v.abs() > 0.98) {
                    continue;
                }
                let is = look(next)?;
                if is < best - 0.001 {
                    (spot, best, better) = (next, is, true);
                    break;
                }
            }
            if !better {
                step /= 2.0;
            }
        }
        look(spot)
    };
    for (i, shown) in tune::ROUND.into_iter().enumerate() {
        pause(200);
        let left = find(&mut window, shown)?;
        println!("        colour {}: made alike to {left:.3}", i + 1);
        window.shot(&w.dir.join(format!("colour{}.png", i + 1)))?;
        window.click("Next")?;
    }
    until("the test picture", 5.0, || {
        let all = window.tree().ok()?;
        all.iter()
            .any(|e| e["label"] == "Match colour 3")
            .then_some(())
    })?;
    window.shot(&w.dir.join("look.png"))?;
    window.click("Match colour 3")?;
    pause(200);
    find(&mut window, [255, 194, 26])?;
    window.click("Next")?;
    must(
        part(w).is_some_and(|c| c.matches.is_empty()),
        "nothing kept before Done",
    )?;
    window.click("Done")?;
    let kept = until("the matches kept", 5.0, || {
        part(w).filter(|c| c.matches.len() == 5)
    })?;
    must(kept.order.as_deref() == Some("GRB"), "the order kept")?;
    let curve = tune::solve(&kept.matches).curve;
    println!("        its own gamma of 1.8 found as {curve:.2}");
    must((1.55..2.1).contains(&curve), "its own gamma found")?;
    let after = unseen(w, "after")?;
    must(
        after < 0.015 && after < before / 5.0,
        &format!("hues off by {before:.3} before and {after:.3} after"),
    )?;
    window.shot(&w.dir.join("after.png"))?;

    // left with Esc: all as it was
    window.click("Match again")?;
    zones("the test again", [0, 255, 0])?;
    window.order("key Escape")?;
    let still = unseen(w, "after Esc")?;
    must((still - after).abs() < 0.004, "Esc changes nothing")?;
    must(part(w) == Some(kept), "the matches still there")?;
    window.click("Set by hand")?;
    until("the matches gone", 5.0, || {
        part(w).filter(|c| c.matches.is_empty())
    })?;
    drop(window);
    daemon.quit(w)
}

fn network(w: &mut World) -> Outcome {
    let lights = smart::Lights::start()?;
    w.set("network", lights.network.clone())?;
    let daemon = Rgbd::start(w)?;
    let solid = |colour| {
        Command::Effect(Some(shimmer_api::Effect {
            colour,
            ..Kind::Solid.defaults()
        }))
    };
    Link::open().send(solid([255, 0, 0]));
    let mut window = Window::open(w)?;
    let shows = |window: &mut Window, text: &str| {
        until(&format!("\"{text}\" on show"), 8.0, || {
            let all = window.tree().ok()?;
            (all.iter().any(|e| e.to_string().contains(text))).then_some(())
        })
    };
    window.click("Devices")?;
    let names = [
        ("Shapes 53AA", "3 LEDs"),
        ("Hue Bridge - 1A2B3C", "2 LEDs"),
        ("Govee H619A 724E", "20 LEDs"),
        ("Reading lamp", "1 LED"),
        ("WiZ F94D", "1 LED"),
        ("Elgato Light Strip", "1 LED"),
        ("Window bulb", "1 LED"),
    ];
    for (i, (name, leds)) in names.into_iter().enumerate() {
        window.click("Add network device")?;
        shows(&mut window, "Look again")?;
        if i == 0 {
            for (name, _) in names {
                shows(&mut window, name)?;
            }
            window.shot(&w.dir.join("found.png"))?;
        }
        window.click(name)?;
        if i == 0 {
            shows(&mut window, "Hold the power button")?;
            std::thread::sleep(std::time::Duration::from_millis(1500));
            window.shot(&w.dir.join("pairing.png"))?;
            lights
                .pressed
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        shows(&mut window, &format!("{leds} set up"))?;
    }
    // the zone finder: one more than the light has, and it stops taking frames; back by one, it goes on
    window.click("Govee H619A 724E")?;
    std::thread::sleep(std::time::Duration::from_millis(600));
    window.shot(&w.dir.join("zones.png"))?;
    let taken = || lights.govee.lock().unwrap().frames;
    let press = |window: &mut Window, up: bool| -> Outcome {
        let all = window.tree()?;
        let e = all
            .iter()
            .find(|e| e["label"] == "Zones")
            .ok_or("no zone finder")?;
        let n = |i: usize| e["at"][i].as_f64().unwrap_or(0.0);
        let x = n(0) + n(2) - if up { 37.0 } else { 13.0 };
        let y = n(1) + n(3) / 2.0;
        window.order(&format!("press {x} {y}"))?;
        window.order(&format!("release {x} {y}")).map(drop)
    };
    press(&mut window, true)?;
    std::thread::sleep(std::time::Duration::from_millis(600));
    let stuck = taken();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    must(
        taken() == stuck,
        "the light took a frame with too many zones",
    )?;
    press(&mut window, false)?;
    until("blinking again", 4.0, || {
        (taken() > stuck + 2).then_some(())
    })?;
    std::thread::sleep(std::time::Duration::from_secs(8));
    window.order("size 1230 640")?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    window.shot(&w.dir.join("all.png"))?;
    let near = |a: [u8; 3], b: [u8; 3]| (0..3).all(|i| a[i].abs_diff(b[i]) <= 3);
    let show = |colour: [u8; 3]| {
        for (maker, light) in lights.all() {
            until(&format!("{maker} in {colour:?}"), 8.0, || {
                let l = light.lock().unwrap();
                (!l.colours.is_empty() && l.colours.iter().all(|c| near(*c, colour))).then_some(())
            })
            .map_err(|e| format!("{e}: {:?}", light.lock().unwrap().colours))?;
        }
        Ok::<(), String>(())
    };
    show([255, 0, 0])?;
    // their own apps take lights over while colours stand still: they come back by themselves,
    // and those switched off there stay off until they are on again
    let taken = [("Govee", &lights.govee), ("Nanoleaf", &lights.nanoleaf)];
    let off = [
        ("Hue", &lights.hue),
        ("Elgato", &lights.elgato),
        ("WiZ", &lights.wiz),
        ("Kasa", &lights.kasa),
    ];
    let clear = |l: &std::sync::Mutex<smart::Told>, own: bool, off: bool| {
        let mut l = l.lock().unwrap();
        (l.own, l.off) = (own, off);
        l.colours.clear();
    };
    taken.iter().for_each(|(_, l)| clear(l, true, false));
    off.iter().for_each(|(_, l)| clear(l, false, true));
    let back = |all: &[(&str, &std::sync::Arc<std::sync::Mutex<smart::Told>>)]| {
        all.iter().try_for_each(|(name, l)| {
            let again = || (!l.lock().unwrap().colours.is_empty()).then_some(());
            until(&format!("{name} taken back"), 8.0, again)
        })
    };
    back(&taken[..1])?;
    std::thread::sleep(std::time::Duration::from_secs(6));
    must(
        !lights.nanoleaf.lock().unwrap().own,
        "Nanoleaf kept its own effect",
    )?;
    for (name, l) in off {
        let lit = !l.lock().unwrap().colours.is_empty();
        must(
            !lit,
            &format!("{name} was lit though switched off in its app"),
        )?;
        clear(l, false, false);
    }
    back(&off)?;
    window.click("Effects")?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    drop(window);
    // and also under an effect that never stands still
    let link = Link::open();
    link.send(Command::Effect(Some(Kind::RainbowWave.defaults())));
    std::thread::sleep(std::time::Duration::from_secs(1));
    taken.iter().for_each(|(_, l)| clear(l, true, false));
    back(&taken[..1])?;
    until("Nanoleaf's effect over", 8.0, || {
        (!lights.nanoleaf.lock().unwrap().own).then_some(())
    })?;
    link.send(solid([255, 0, 0]));
    drop(link);
    show([255, 0, 0])?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    Link::open().send(solid([0, 0, 255]));
    show([0, 0, 255])?;
    let (setup, keys) = (
        w.file("settings/setup.toml"),
        w.file("settings/network-keys.toml"),
    );
    must(
        keys.contains("leafkey") && keys.contains("huekey") && !setup.contains("key"),
        "a key is not where it belongs",
    )?;
    daemon.quit(w)?;
    // as each was before
    let last = |l: &std::sync::Mutex<smart::Told>| l.lock().unwrap().last.clone();
    for (maker, light, back) in [
        ("Govee", &lights.govee, "uwABsQAL"),
        ("Nanoleaf", &lights.nanoleaf, "Northern Lights"),
        ("Hue", &lights.hue, "\"ct\":366"),
        (
            "LIFX",
            &lights.lifx,
            "colour [34, 12, 78, 56, BC, 9A, A0, 0F] power [00, 00]",
        ),
        ("WiZ", &lights.wiz, "\"temp\":2700"),
        ("Elgato", &lights.elgato, "\"hue\":30.0"),
        ("Kasa", &lights.kasa, "\"on_off\":0"),
    ] {
        must(
            last(light).contains(back),
            &format!("{maker} ended with {}", last(light)),
        )?;
    }
    no_crash(w)
}

/// The Screen effect follows a picture sent to this PC: ports, connection, HDR and the Inputs page.
fn remote_picture(w: &mut World) -> Outcome {
    let wled = lights::Wled::start(30)?;
    w.set("screen", json!([[0, 255, 0]]))?;
    let setup = shimmer_config::Setup {
        header: vec![strip(4, wled.address.clone(), 30)],
        ..Default::default()
    };
    w.settings(
        "setup.toml",
        &toml::to_string(&setup).map_err(|e| e.to_string())?,
    )?;
    let daemon = Rgbd::start(w)?;
    let link = Link::open();
    link.send(Command::Network(vec![(4, wled.address.clone())]));
    link.send(across(4, 30));
    let ends = |what: &str, left: [u8; 3], right: [u8; 3]| {
        until(what, 6.0, || {
            let c = wled.shown();
            let near = |a: &[u8; 3], b: [u8; 3]| (0..3).all(|i| a[i].abs_diff(b[i]) <= 6);
            (near(c.first()?, left) && near(c.last()?, right)).then_some(())
        })
        .map_err(|e| format!("{e}: {:?}", (wled.shown().first(), wled.shown().last())))
    };
    let (red, green, blue) = ([255, 0, 0], [0, 255, 0], [0, 0, 255]);
    let mut effect = Kind::Screen.defaults();
    link.send(Command::Effect(Some(effect.clone())));
    ends("the screen", green, green)?;
    must(!remote::port_open(), "the port is open with no use for it")?;

    let sender = remote::Sender::start([red, blue]);
    effect.extra.numbers[1] = 1;
    link.send(Command::Effect(Some(effect.clone())));
    ends("the picture sent", red, blue)?;
    let (_, before) = sender.counts();
    sender.pause(true);
    std::thread::sleep(std::time::Duration::from_millis(1500));
    sender.pause(false);
    ends("the picture after a pause", red, blue)?;
    until("more pictures", 3.0, || {
        (sender.counts().1 > before + 10).then_some(())
    })?;
    must(sender.counts().0 == 1, "the connection was lost")?;

    let grey = [148; 3];
    sender.show([grey, grey]);
    ends("a grey as it is", grey, grey)?;
    let said = remote::post(r#"{"command":"sysinfo"}"#)?;
    must(said.contains("hyperhdr"), "no answer to who is there")?;
    let kind = |name: &str| {
        let table = format!("\"flatbuffers_user_lut_filename\":\"{name}\"");
        remote::post(&format!(
            "{{\"command\":\"videomodehdr\",{table},\"HDR\":1}}"
        ))
    };
    kind("lut_lin_tables_hdr.3d")?;
    ends("HDR white", [255; 3], [255; 3])?;
    link.send(Command::RemoteHdr(2));
    ends("never HDR", grey, grey)?;
    link.send(Command::RemoteHdr(0));
    ends("HDR as told", [255; 3], [255; 3])?;
    kind("lut_lin_tables.3d")?;
    ends("no HDR again", grey, grey)?;
    sender.show([red, blue]);
    ends("the picture again", red, blue)?;
    drop(link);

    let mut window = Window::open(w)?;
    window.click("Inputs")?;
    let shows = |window: &mut Window, text: &str| {
        until(&format!("\"{text}\" on show"), 5.0, || {
            let all = window.tree().ok()?;
            all.iter().any(|e| e["label"] == text).then_some(())
        })
    };
    shows(&mut window, "192.168.1.20")?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    window.shot(&w.dir.join("connected.png"))?;
    shows(&mut window, "The TV is connected")?;
    drop(sender);
    shows(&mut window, "Waiting for the TV")?;
    ends("dark after the sender", [0; 3], [0; 3])?;
    window.shot(&w.dir.join("waiting.png"))?;
    window.click("Effects")?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    window.shot(&w.dir.join("effects.png"))?;
    drop(window);

    effect.extra.numbers[1] = 0;
    let link = Link::open();
    link.send(Command::Effect(Some(effect)));
    ends("the screen again", green, green)?;
    until("a closed port", 5.0, || {
        (!remote::port_open()).then_some(())
    })?;
    drop(link);
    daemon.quit(w)
}
