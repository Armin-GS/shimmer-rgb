//! What every kind of board, hub and protocol hub is sent, as text to compare two builds by.

use crate::app::{Link, Outcome, Rgbd, World};
use crate::devices::{self, Device};
use serde_json::json;
use shimmer_api::{Command, Event, Kind};
use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;
use std::time::Duration;

/// LEDs given to a channel without a fixed count.
const LEDS: u16 = 70;
/// Most outputs in one run of the background program.
const MOST: usize = 120;

/// Boards of each family, protocol hubs, and some other protocol devices. MSI boards share one
/// driver, so only some are taken.
fn devices() -> Vec<Device> {
    let msi = |d: &Device| d.name.starts_with("MSI");
    let (some, mut all): (Vec<_>, Vec<_>) = devices::boards().into_iter().partition(msi);
    all.extend(some.into_iter().step_by(12));
    let files = devices::from_protocols();
    let hub = |d: &Device| {
        shimmer_devices::protocols::all()
            .iter()
            .any(|p| (p.vid, p.pid) == (d.vid, d.pid) && p.protocol.channels > 0)
    };
    all.extend(files.iter().filter(|d| hub(d)).cloned());
    all.extend(files.into_iter().filter(|d| !hub(d)).step_by(40));
    all
}

/// Lights the devices in runs of a few and writes `reports.txt` in `dir`. For each device: the first
/// two bytes of every different report from its start to its end, then the different reports of a
/// steady colour and of a steady picture.
pub fn write(dir: &Path) -> Outcome {
    let mut text = String::new();
    let all = devices();
    for (n, some) in all.chunks(20).enumerate() {
        let mut w = World::new(&dir.join(n.to_string()))?;
        let picture: Vec<_> = (0..48)
            .map(|i| json!([5 * i, 250 - 5 * i, 40 + i]))
            .collect();
        w.set("screen", json!(picture))?;
        w.plug(&some.iter().collect::<Vec<_>>())?;
        let daemon = Rgbd::start(&w)?;
        let link = Link::open();
        std::thread::sleep(Duration::from_millis(1500));
        let outputs = link.wait("the devices listed", |e| match e {
            Event::Usb { devices, .. } if !devices.is_empty() => Some(devices.clone()),
            _ => None,
        })?;
        if outputs.len() > MOST {
            println!("        run {n}: {} of {} outputs", MOST, outputs.len());
        }
        let first = shimmer_config::FIRST_USB;
        let numbered = || (first..).zip(outputs.iter().take(MOST));
        let address = |k: &str| format!("usb:{k}");
        link.send(Command::Network(
            numbered().map(|(h, o)| (h, address(&o.0))).collect(),
        ));
        for (header, o) in numbered() {
            let leds = if o.2 == 0 { LEDS } else { o.2 };
            let at = |i| [f32::from(i) * 319.0 / f32::from(leds.max(2) - 1), 90.0];
            link.send(Command::Layout {
                header,
                layout: String::new(),
                points: (0..leds).map(at).collect(),
                sizes: Vec::new(),
                slices: Vec::new(),
            });
        }
        let mut plain = Kind::Solid.defaults();
        plain.colour = [250, 120, 10];
        link.send(Command::Effect(Some(plain)));
        let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
        let count =
            |w: &World| -> Vec<usize> { some.iter().map(|d| w.sent(d.vid, d.pid).len()).collect() };
        wait(2000);
        let plain = [count(&w), {
            wait(1500);
            count(&w)
        }];
        link.send(Command::Effect(Some(Kind::Screen.defaults())));
        wait(2000);
        let picture = [count(&w), {
            wait(1500);
            count(&w)
        }];
        drop(link);
        daemon.quit(&mut w)?;
        for (i, d) in some.iter().enumerate() {
            let sent = w.sent(d.vid, d.pid);
            let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
            let list = |part: &[(u64, String, Vec<u8>)], most: usize| -> BTreeSet<String> {
                let line = |(_, kind, b): &(u64, String, Vec<u8>)| {
                    let b = hex(&b[..b.len().min(most)]);
                    format!("{kind} {}", b.trim_end_matches("00"))
                };
                part.iter().map(line).collect()
            };
            let parts = [
                ("starts", list(&sent, 2)),
                ("plain", list(&sent[plain[0][i]..plain[1][i]], usize::MAX)),
                (
                    "picture",
                    list(&sent[picture[0][i]..picture[1][i]], usize::MAX),
                ),
            ];
            for (what, lines) in parts {
                let _ = writeln!(text, "{} {} {what}: {}", d.key(), d.name, lines.len());
                lines.iter().for_each(|l| {
                    let _ = writeln!(text, "  {l}");
                });
            }
        }
    }
    let file = dir.join("reports.txt");
    std::fs::write(&file, text).map_err(|e| e.to_string())?;
    println!("        {} devices in {}", all.len(), file.display());
    Ok(())
}
