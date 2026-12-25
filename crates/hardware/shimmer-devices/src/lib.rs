//! Device model, the vendored device database in data/devices, matching of enumerated hardware
//! against it, and the protocol drivers (vendors/) and device providers (providers/).

use serde::{Deserialize, Serialize};

pub mod protocols;
pub mod providers;
pub mod smart;
pub mod vendors;

/// Marker values: supported, not applicable, automatic and cannot be turned off, partial, not
/// supported, problematic.
pub const MARKERS: [&str; 6] = [
    "yes",
    "n/a",
    "automatic",
    "partial",
    "unsupported",
    "problematic",
];

/// One file of the vendored database: `data/devices/<vendor>.toml`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct VendorFile {
    pub device: Vec<Device>,
}

/// A known device. IDs are upper-case hex without `0x`, as written in the files.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub name: String,
    /// What the device is: keyboard, mouse, gpu, motherboard, ...
    pub kind: String,
    /// How it is reached: usb, i2c, ...
    pub bus: String,
    /// Protocol family a driver implements, e.g. "Asus Aura USB".
    pub family: String,
    pub vid: String,
    pub pid: String,
    /// PCI subsystem IDs, for I2C devices behind a GPU or chipset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spid: Option<String>,
    pub tier: Tier,
    /// Support markers for saving to the device, direct per-LED control and built-in
    /// effects, one of `MARKERS`. `save = "automatic"` means the device writes every change to its
    /// own memory and cannot be stopped, so streaming to it wears its flash (docs/safety.md rule 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects: Option<String>,
}

/// Safety tier (docs/safety.md, rule 2). Imported devices are always `ReadOnly`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tier {
    Verified,
    Experimental,
    ReadOnly,
}

/// A USB device in the vendored database, for matching what is plugged in.
#[derive(Debug, PartialEq)]
pub struct Known {
    pub vid: u16,
    pub pid: u16,
    pub name: &'static str,
    pub kind: &'static str,
    /// Protocol family a driver would implement.
    pub family: &'static str,
}

/// Every USB device of the database, sorted by vendor and product ID (built from data/devices).
static KNOWN: &[Known] = &include!(concat!(env!("OUT_DIR"), "/known_usb.rs"));

/// The database entry for a USB vendor and product ID.
pub fn known(vid: u16, pid: u16) -> Option<&'static Known> {
    KNOWN
        .binary_search_by_key(&(vid, pid), |k| (k.vid, k.pid))
        .ok()
        .map(|i| &KNOWN[i])
}

/// Identity that keeps the database free of duplicates: bus, vid, pid, svid, spid.
pub type DeviceKey = (String, String, String, Option<String>, Option<String>);

impl Device {
    pub fn key(&self) -> DeviceKey {
        (
            self.bus.clone(),
            self.vid.clone(),
            self.pid.clone(),
            self.svid.clone(),
            self.spid.clone(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    // The vendored files must parse and hold no duplicate identities.
    #[test]
    fn vendored_database_is_valid() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../data/devices");
        let mut seen = HashSet::new();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            let file: VendorFile =
                toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            for d in file.device {
                for m in [&d.save, &d.direct, &d.effects].into_iter().flatten() {
                    assert!(
                        MARKERS.contains(&m.as_str()),
                        "unknown marker {m:?} in {}",
                        path.display()
                    );
                }
                assert!(
                    seen.insert(d.key()),
                    "duplicate {:?} in {}",
                    d.key(),
                    path.display()
                );
            }
        }
        assert!(!seen.is_empty(), "no devices in {}", dir.display());
        assert!(
            KNOWN.len() > 4000
                && KNOWN
                    .windows(2)
                    .all(|w| (w[0].vid, w[0].pid) < (w[1].vid, w[1].pid))
        );
        assert_eq!(known(0x048D, 0x5702).map(|k| k.kind), Some("motherboard"));
        assert_eq!(known(0xFFFF, 0xFFFF), None);
    }
}
