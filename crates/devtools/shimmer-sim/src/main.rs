//! Runs Shimmer RGB on a simulated PC and checks what comes out (`docs/simulation.md`):
//! `tools/sim.ps1 <check>`. Nothing here reaches a real device, the app's own settings or the PC's.

mod app;
mod devices;
mod lights;

use app::{Link, Outcome, Rgbd, Window, World, until};
use serde_json::json;
use shimmer_api::{Command, Event, Kind};
use std::path::PathBuf;

type Check = (&'static str, fn(&mut World) -> Outcome);

/// The checks by name, in the order they run.
const CHECKS: [Check; 3] = [("devices", device_list), ("smoke", smoke), ("parts", parts)];

fn main() {
    let word = std::env::args().nth(1).unwrap_or_default();
    let root = std::env::current_exe().unwrap_or_default();
    let root = root.with_file_name("runs");
    if word == "play" {
        let done = World::new(&root.join("play")).and_then(|mut w| play(&mut w));
        return done.unwrap_or_else(|e| println!("{e}"));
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

    let server = lights::OpenRgb::start(&[("Simulated RAM", 8)])?;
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
