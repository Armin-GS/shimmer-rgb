//! Writes `docs/compatibility/` (an index, a page per brand and one for brands with few models)
//! and `site/devices.json` (the same rows) from `data/devices`, `data/protocols` and the drivers:
//! `cargo run -p shimmer-devices --example compatibility`.

use shimmer_devices::{VendorFile, protocols, vendors};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;

/// Devices of the board and hub drivers confirmed on hardware; protocol files mark their own.
const TESTED: [(u16, u16); 1] = [(vendors::gigabyte_fusion2::VID, 0x5711)];

/// Brands with fewer models than this share one page.
const OWN_PAGE: usize = 5;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Status {
    Works,
    NeedsTesting,
    Recognized,
}

impl Status {
    fn text(self) -> &'static str {
        match self {
            Status::Works => "Works",
            Status::NeedsTesting => "Needs testing",
            Status::Recognized => "Recognized",
        }
    }
}

fn status(vid: u16, pid: u16) -> Status {
    let files = protocols::driven(vid, pid);
    if TESTED.contains(&(vid, pid)) || files.iter().any(|d| d.tested) {
        Status::Works
    } else if !files.is_empty()
        || (vid == vendors::gigabyte_fusion2::VID && vendors::gigabyte_fusion2::PIDS.contains(&pid))
        || (vid == vendors::asus::board::VID
            && vendors::asus::board::PRODUCTS.iter().any(|p| p.0 == pid))
        || vendors::msi::board(vid, pid, "").is_some()
        || (vid, pid) == (vendors::asrock::VID, vendors::asrock::PID)
        || vendors::nzxt::product(vid, pid).is_some()
        || vendors::corsair::product(vid, pid).is_some()
        || vendors::lianli::product(vid, pid).is_some()
        || (vid == vendors::asus_laptop::VID
            && (vendors::asus_laptop::KEYBOARD_PIDS.contains(&pid)
                || vendors::asus_laptop::XGM_PIDS.contains(&pid)
                || [
                    vendors::asus_laptop::MATRIX_PID,
                    vendors::asus_laptop::REAR_PID,
                ]
                .contains(&pid)))
    {
        Status::NeedsTesting
    } else {
        Status::Recognized
    }
}

/// Brand title of a database file; by default the most common first word of its names.
fn brand(stem: &str, names: &[String]) -> String {
    let fixed = match stem {
        "cooler" | "coolermaster" => "Cooler Master",
        "das" => "Das Keyboard",
        "dark" => "Dark Project",
        "lian" => "Lian Li",
        "royal" => "Royal Kludge",
        "turtle" => "Turtle Beach",
        "aqua" => "Aqua Computer",
        "attack" => "Attack Shark",
        "mars" => "Mars Gaming",
        "rama" => "Rama Works",
        "sound" => "Creative",
        "tt" => "Thermaltake",
        "g5" | "g9x" | "mx518" => "Logitech",
        "sinowealth" => "SinoWealth",
        "qmk" => "QMK and VIA keyboards",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.into();
    }
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for n in names {
        *count
            .entry(n.split_whitespace().next().unwrap_or(stem))
            .or_default() += 1;
    }
    let best = count.into_iter().max_by_key(|&(_, c)| c).map(|(w, _)| w);
    best.unwrap_or(stem).into()
}

fn kind(k: &str) -> &str {
    match k {
        "gpu" => "Graphics card",
        "ledstrip" => "LED strip",
        "mousemat" => "Mouse pad",
        "headsetstand" | "headset_stand" => "Headset stand",
        "accessory" | "" => "Accessory",
        "keyboard" => "Keyboard",
        "mouse" => "Mouse",
        "motherboard" => "Motherboard",
        "cooler" => "Cooler or fan",
        "headset" => "Headset",
        "gamepad" => "Gamepad",
        "monitor" => "Monitor",
        "speaker" => "Speaker",
        "case" => "Case",
        "keypad" => "Keypad",
        "laptop" => "Laptop",
        "light" => "Light",
        "microphone" => "Microphone",
        other => other,
    }
}

struct Row {
    brand: String,
    name: String,
    kind: String,
    id: String,
    status: Status,
}

fn hex(s: &str) -> u16 {
    u16::from_str_radix(s, 16).unwrap_or(0)
}

fn main() -> std::io::Result<()> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut rows: Vec<Row> = Vec::new();
    let mut seen = HashSet::new();
    // brand of each USB vendor ID, from the file holding most of its devices
    let mut vid_brand: BTreeMap<u16, BTreeMap<String, usize>> = BTreeMap::new();
    let mut paths: Vec<_> = std::fs::read_dir(root.join("data/devices"))?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    paths.sort();
    for path in paths {
        let text = std::fs::read_to_string(&path)?;
        let file: VendorFile = toml::from_str(&text).expect("data/devices parses");
        let stem = path.file_stem().unwrap().to_string_lossy();
        let names: Vec<String> = file.device.iter().map(|d| d.name.clone()).collect();
        let brand = brand(&stem, &names);
        for d in file.device {
            let (vid, pid) = (hex(&d.vid), hex(&d.pid));
            let usb = d.bus == "usb";
            let id = match (&d.svid, &d.spid) {
                (Some(sv), Some(sp)) => format!("{}:{} ({}:{})", d.vid, d.pid, sv, sp),
                _ => format!("{}:{}", d.vid, d.pid),
            };
            if !seen.insert((d.name.clone(), id.clone())) {
                continue;
            }
            if usb {
                *vid_brand
                    .entry(vid)
                    .or_default()
                    .entry(brand.clone())
                    .or_default() += 1;
                seen.insert((String::new(), format!("{vid:04X}:{pid:04X}")));
            }
            rows.push(Row {
                brand: brand.clone(),
                // some names carry a "(PID 0x...)" suffix; the ID column shows it
                name: d.name.split(" (PID 0x").next().unwrap_or_default().into(),
                kind: kind(&d.kind).into(),
                id,
                status: if usb {
                    status(vid, pid)
                } else {
                    Status::Recognized
                },
            });
        }
    }
    // driven devices missing from the database
    let fusion = vendors::gigabyte_fusion2::PIDS.map(|p| {
        (
            vendors::gigabyte_fusion2::VID,
            p,
            "Gigabyte RGB Fusion 2 (motherboard)",
            "motherboard",
        )
    });
    let mouse = [vendors::asus::mouse::OMNI_PID]
        .into_iter()
        .chain(vendors::asus::mouse::DIRECT_PIDS)
        .map(|p| {
            (
                vendors::asus::mouse::VID,
                p,
                "ASUS ROG Gladius III Wireless AimPoint",
                "mouse",
            )
        });
    let aura = vendors::asus::board::PRODUCTS.map(|(p, name, kind)| {
        let k = if p == 0x1B29 {
            "cooler"
        } else if kind == vendors::asus::board::Kind::Board {
            "motherboard"
        } else {
            "ledstrip"
        };
        (vendors::asus::board::VID, p, name, k)
    });
    let hubs = vendors::nzxt::PRODUCTS
        .map(|(p, name, _)| (vendors::nzxt::VID, p, name, "ledstrip"))
        .into_iter()
        .chain(vendors::corsair::PRODUCTS.map(|(v, p, name, _)| (v, p, name, "ledstrip")))
        .chain(
            vendors::lianli::PRODUCTS
                .map(|(p, name, _)| (vendors::lianli::VID, p, name, "ledstrip")),
        );
    let files = protocols::all()
        .iter()
        .map(|d| (d.vid, d.pid, d.name, d.kind));
    for (vid, pid, name, k) in fusion
        .into_iter()
        .chain(mouse)
        .chain(aura)
        .chain(hubs)
        .chain(files)
    {
        let id = format!("{vid:04X}:{pid:04X}");
        if !seen.insert((String::new(), id.clone())) {
            continue;
        }
        let brand = match vid {
            0x048D => "Gigabyte".to_string(),
            _ => vid_brand
                .get(&vid)
                .and_then(|b| b.iter().max_by_key(|&(_, c)| c).map(|(b, _)| b.clone()))
                .unwrap_or_else(|| name.split_whitespace().next().unwrap_or("Other").into()),
        };
        rows.push(Row {
            brand,
            name: name.into(),
            kind: kind(k).into(),
            id,
            status: status(vid, pid),
        });
    }

    // memory on the SMBus: brand, model, ID
    let memory = [
        ("Corsair", "Vengeance RGB Pro (DDR4)", "SMBus 58 to 5F"),
        ("Corsair", "Vengeance RGB Pro SL (DDR4)", "SMBus 58 to 5F"),
        ("Corsair", "Vengeance RGB RT (DDR4)", "SMBus 58 to 5F"),
        ("Corsair", "Vengeance RGB RS (DDR4)", "SMBus 58 to 5F"),
        ("Corsair", "Dominator Platinum RGB (DDR4)", "SMBus 58 to 5F"),
        ("Kingston", "Fury Beast RGB (DDR4)", "SMBus 58 to 5F"),
        ("Kingston", "Fury Beast RGB White (DDR4)", "SMBus 58 to 5F"),
        ("Kingston", "Fury Beast RGB (DDR5)", "SMBus 60 to 63"),
        ("Kingston", "Fury Beast RGB White (DDR5)", "SMBus 60 to 63"),
        ("Kingston", "Fury Renegade RGB (DDR5)", "SMBus 60 to 63"),
        ("G.Skill", "Trident Z RGB", "SMBus, ENE controller"),
        ("G.Skill", "Trident Z5 RGB", "SMBus, ENE controller"),
        ("G.Skill", "Trident Z5 Neo RGB", "SMBus, ENE controller"),
        ("TeamGroup", "T-Force Delta RGB", "SMBus, ENE controller"),
        ("TeamGroup", "T-Force XTREEM ARGB", "SMBus, ENE controller"),
        ("ADATA", "XPG RGB memory", "SMBus, ENE controller"),
        ("GeIL", "RGB memory", "SMBus, ENE controller"),
    ];
    for (brand, name, id) in memory {
        rows.push(Row {
            brand: brand.into(),
            name: format!("{brand} {name}"),
            kind: "Memory".into(),
            id: id.into(),
            status: Status::NeedsTesting,
        });
    }

    let mut brands: BTreeMap<String, Vec<Row>> = BTreeMap::new();
    for r in rows {
        brands.entry(r.brand.clone()).or_default().push(r);
    }
    // [brand, model, kind, ID, status]; status 0 works, 1 needs testing, 2 recognized
    let rows: Vec<String> = brands
        .values()
        .flatten()
        .map(|r| {
            let row = [&r.brand, &r.name, &r.kind, &r.id]
                .map(|v| json(v))
                .join(",");
            format!("[{row},{}]", r.status as u8)
        })
        .collect();
    let site = format!("[\n{}\n]\n", rows.join(",\n"));
    std::fs::write(root.join("site/devices.json"), site)?;

    let dir = root.join("docs/compatibility");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;

    let mut index = String::from(INDEX_HEAD);
    let mut others: Vec<Row> = Vec::new();
    let mut total = [0usize; 3];
    let mut order: Vec<(&String, &mut Vec<Row>)> = brands.iter_mut().collect();
    order.sort_by_key(|(b, _)| b.to_lowercase());
    for (brand, list) in order {
        list.sort_by(|a, b| (a.status, &a.kind, &a.name).cmp(&(b.status, &b.kind, &b.name)));
        let counts = [Status::Works, Status::NeedsTesting, Status::Recognized]
            .map(|s| list.iter().filter(|r| r.status == s).count());
        (0..3).for_each(|i| total[i] += counts[i]);
        if list.len() < OWN_PAGE {
            others.append(list);
            continue;
        }
        let file = format!("{}.md", slug(brand));
        writeln!(
            index,
            "| [{brand}]({file}) | {} | {} | {} | {} |",
            list.len(),
            counts[0],
            counts[1],
            counts[2]
        )
        .unwrap();
        let mut page = format!(
            "# {brand}\n\n{} models: {} work, {} need testing, {} recognized. What each status means: [the index](README.md).\n\n| Model | Kind | ID | Status |\n|---|---|---|---|\n",
            list.len(),
            counts[0],
            counts[1],
            counts[2]
        );
        for r in list.iter() {
            writeln!(
                page,
                "| {} | {} | `{}` | {} |",
                cell(&r.name),
                r.kind,
                r.id,
                r.status.text()
            )
            .unwrap();
        }
        std::fs::write(dir.join(file), page)?;
    }
    others.sort_by(|a, b| (&a.brand, a.status, &a.name).cmp(&(&b.brand, b.status, &b.name)));
    let counts = [Status::Works, Status::NeedsTesting, Status::Recognized]
        .map(|s| others.iter().filter(|r| r.status == s).count());
    writeln!(
        index,
        "| [Other brands](other.md) | {} | {} | {} | {} |",
        others.len(),
        counts[0],
        counts[1],
        counts[2]
    )
    .unwrap();
    let mut page = format!(
        "# Other brands\n\nBrands with fewer than {OWN_PAGE} models. What each status means: [the index](README.md).\n\n| Brand | Model | Kind | ID | Status |\n|---|---|---|---|---|\n"
    );
    for r in &others {
        writeln!(
            page,
            "| {} | {} | {} | `{}` | {} |",
            r.brand,
            cell(&r.name),
            r.kind,
            r.id,
            r.status.text()
        )
        .unwrap();
    }
    std::fs::write(dir.join("other.md"), page)?;
    let sum: usize = total.iter().sum();
    writeln!(
        index,
        "| **All** | **{sum}** | **{}** | **{}** | **{}** |",
        total[0], total[1], total[2]
    )
    .unwrap();
    std::fs::write(dir.join("README.md"), index)?;
    println!(
        "{sum} models: {} work, {} need testing, {} recognized",
        total[0], total[1], total[2]
    );
    Ok(())
}

fn slug(brand: &str) -> String {
    brand
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// A JSON string.
fn json(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Escapes a model name for a table cell.
fn cell(s: &str) -> String {
    s.replace('|', "/")
}

const INDEX_HEAD: &str = "# Device compatibility

Every model Shimmer RGB knows, by brand, generated from the device data.

| Status | Meaning |
|---|---|
| Works | Driven by Shimmer RGB and confirmed on the device itself. |
| Needs testing | Driven from a documented protocol that is not confirmed on the device. It shows a \"needs testing\" mark and starts turned off; turning it on sends colours only, nothing the device stores. [Report how it went](https://github.com/Armin-GS/shimmer-rgb/issues/new?template=1-device-report.yml). |
| Recognized | Identified by its ID, but Shimmer RGB has no driver for it. It can be lit through OpenRGB or Windows Dynamic Lighting where those support it. Memory needs RAM lighting turned on in Settings. |

Devices on your network running WLED, and any device that supports Windows Dynamic Lighting,
work without being listed here. To request a device: [device request](https://github.com/Armin-GS/shimmer-rgb/issues/new?template=4-device-request.yml).

| Brand | Models | Works | Needs testing | Recognized |
|---|---|---|---|---|
";
