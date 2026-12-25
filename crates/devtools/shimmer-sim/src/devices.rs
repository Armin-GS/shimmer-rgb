//! The simulated devices: an entry of the world's `devices` list for each HID collection Shimmer
//! RGB can drive. They are made from the app's own device data, so they show that the app talks to
//! a device as that data says, never that the data is right.

use serde_json::{Value, json};
use shimmer_devices::{protocols, vendors};

/// One device: its name and the collections it has.
#[derive(Clone)]
pub struct Device {
    pub name: String,
    pub vid: u16,
    pub pid: u16,
    pub collections: Vec<Value>,
}

impl Device {
    /// Its key on the Devices page, as `Event::Usb` gives it (a board's outputs add to it).
    pub fn key(&self) -> String {
        format!("{:04X}:{:04X}", self.vid, self.pid)
    }

    fn new(name: &str, vid: u16, pid: u16) -> Self {
        Self {
            name: name.into(),
            vid,
            pid,
            collections: Vec::new(),
        }
    }

    /// Adds a collection that gives `answers` (hex starts of reports sent and their replies).
    fn with(
        mut self,
        (interface, page, usage): (i32, u16, u16),
        reports: &[(u8, usize)],
        answers: &[(&str, Vec<u8>)],
    ) -> Self {
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        self.collections.push(json!({
            "vid": self.vid, "pid": self.pid, "interface": interface, "usage_page": page,
            "usage": usage, "maker": "Simulated", "product": self.name,
            "reports": reports.iter().map(|r| json!([r.0, r.1])).collect::<Vec<_>>(),
            "answers": answers.iter().map(|a| json!([a.0, hex(&a.1)])).collect::<Vec<_>>(),
        }));
        self
    }
}

/// `n` zero bytes with `at` put in at their places.
fn reply(n: usize, at: &[(usize, &[u8])]) -> Vec<u8> {
    let mut b = vec![0; n];
    for (i, v) in at {
        b[*i..i + v.len()].copy_from_slice(v);
    }
    b
}

/// Every device a protocol file drives, one per product.
pub fn from_protocols() -> Vec<Device> {
    let mut all: Vec<Device> = Vec::new();
    for d in protocols::all() {
        if all.iter().any(|a| (a.vid, a.pid) == (d.vid, d.pid)) {
            continue;
        }
        let reports: Vec<(u8, usize)> = (d.protocol.check.iter())
            .map(|c| (c.0, c.1.into()))
            .collect();
        let at = (
            d.interface.unwrap_or(0),
            d.usage_page.unwrap_or(0xFF00),
            d.usage.unwrap_or(1),
        );
        let mut device = Device::new(d.name, d.vid, d.pid).with(at, &reports, &[]);
        if let Some((i, page, usage)) = d.protocol.second {
            let second = (i32::from(i).max(0), page, usage.unwrap_or(1));
            if second != at {
                device = device.with(second, &reports, &[]);
            }
        }
        all.push(device);
    }
    all
}

/// The boards and hubs driven by code of their own, with the answers their drivers ask for.
pub fn boards() -> Vec<Device> {
    let mut all = Vec::new();
    {
        use vendors::gigabyte_fusion2 as g;
        for pid in g::PIDS {
            let info = reply(
                64,
                &[
                    (0, &[0xCC]),
                    (4, &[1, 2, 3, 4]), // firmware version
                    (8, &[0x33, 0x33, 0x33, 0x01]),
                    (12, b"IT5711"),
                    (44, &0x0001_0002u32.to_le_bytes()), // green, red, blue
                    (48, &0x0001_0002u32.to_le_bytes()),
                ],
            );
            let more = reply(64, &[(0, &[0xCC])]);
            all.push(
                Device::new("Gigabyte RGB Fusion motherboard", g::VID, pid).with(
                    (1, g::USAGE_PAGE, g::USAGE),
                    &[(0xCC, 64)],
                    &[("cc60", info), ("cc61", more)],
                ),
            );
        }
    }
    for (pid, name, kind) in vendors::asus::board::PRODUCTS {
        use vendors::asus::board as b;
        let (page, usage) = b::collection(pid);
        let answers = match kind {
            b::Kind::Board => vec![
                (
                    "ec82",
                    reply(65, &[(0, &[0xEC, 2]), (2, b"AULA3-SIM-0001")]),
                ),
                (
                    "ecb0",
                    reply(65, &[(0, &[0xEC, 0x30]), (6, &[2]), (31, &[5])]),
                ),
            ],
            _ => Vec::new(),
        };
        let at = (2, page.unwrap_or(0xFF72), usage.unwrap_or(0xA1));
        all.push(Device::new(name, b::VID, pid).with(at, &[], &answers));
    }
    for b in vendors::msi::BOARDS {
        use vendors::msi as m;
        let vid = [m::VID, m::VID_2]
            .into_iter()
            .find(|&v| m::board(v, b.pid, "").is_some());
        if let Some(vid) = vid {
            let name = format!("MSI Mystic Light motherboard {:04X}", b.pid);
            let reports = [(0x52, m::CONFIG_LEN), (0x53, m::COLOURS_LEN)];
            all.push(Device::new(&name, vid, b.pid).with((0, m::PAGE, m::USAGE), &reports, &[]));
        }
    }
    for (pid, name, channels) in vendors::nzxt::PRODUCTS {
        let count = reply(64, &[(0, &[0x21, 3]), (14, &[channels])]);
        all.push(Device::new(name, vendors::nzxt::VID, pid).with(
            (0, 0xFF00, 1),
            &[],
            &[("2003", count)],
        ));
    }
    for (vid, pid, name, _) in vendors::corsair::PRODUCTS {
        all.push(Device::new(name, vid, pid).with((0, 0xFF00, 1), &[], &[]));
    }
    for (pid, name, _) in vendors::lianli::PRODUCTS {
        use vendors::lianli as l;
        all.push(Device::new(name, l::VID, pid).with((l::INTERFACE, 0xFF72, 0xA1), &[], &[]));
    }
    {
        use vendors::asrock as a;
        // LED counts of the zones, then which of them are there
        let counts = reply(65, &[(4, &[1, 1, 10, 10, 5, 3, 2, 40])]);
        let on = reply(65, &[(4, &[0xFF])]);
        all.push(
            Device::new("ASRock Polychrome motherboard", a::VID, a::PID).with(
                (0, 0xFF00, 1),
                &[],
                &[("00140002", counts), ("00140001", on)],
            ),
        );
    }
    all
}
