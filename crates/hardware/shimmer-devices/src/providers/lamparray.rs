//! Windows Dynamic Lighting: lamp arrays (HID LampArray devices) reached through Windows' own
//! lighting interface, which arbitrates between apps (`docs/hardware/windows-dynamic-lighting.md`).
//! Colours go to each lamp by index; nothing is ever written to device memory.

use crate::vendors::{asus_laptop, gigabyte_fusion2 as fusion2};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Devices::Lights::LampArray;
use windows::UI::Color;
use windows::core::{HSTRING, Result};

/// Whether Shimmer RGB takes the device (`vid`, `pid`) from Windows Dynamic Lighting and drives it
/// itself: Gigabyte RGB Fusion 2 boards (their Dynamic Lighting mode turned off) and ASUS laptop
/// keyboards (their lamp array driven directly); Windows does not get them twice. Any other
/// device with a Dynamic Lighting collection is left to Windows.
pub fn driven_directly(vid: u16, pid: u16) -> bool {
    (vid == fusion2::VID && fusion2::PIDS.contains(&pid))
        || (vid == asus_laptop::VID && asus_laptop::KEYBOARD_PIDS.contains(&pid))
}

/// Keys for arrays by vendor and product ("048D:5711"), a second of the same product "#2".
pub fn keys(ids: &[(u16, u16)]) -> Vec<String> {
    ids.iter()
        .enumerate()
        .map(|(i, &(v, p))| {
            let n = ids[..i].iter().filter(|&&id| id == (v, p)).count();
            if n == 0 {
                format!("{v:04X}:{p:04X}")
            } else {
                format!("{v:04X}:{p:04X} #{}", n + 1)
            }
        })
        .collect()
}

/// Each lamp in mm from the centre of the array's box, from its position in metres from the
/// box's top left corner; empty when the array reports no box (its lamps then form a strip).
pub fn spots(size: [f32; 2], positions: &[[f32; 2]]) -> Vec<[f32; 2]> {
    if size[0] <= 0.0 && size[1] <= 0.0 {
        return Vec::new();
    }
    positions
        .iter()
        .map(|p| {
            [
                (p[0] - size[0] / 2.0) * 1000.0,
                (p[1] - size[1] / 2.0) * 1000.0,
            ]
        })
        .collect()
}

/// One lamp array and the buffers its colours are sent from.
pub struct Array {
    pub key: String,
    pub name: String,
    pub spots: Vec<[f32; 2]>,
    lamps: LampArray,
    indices: Vec<i32>,
    /// The colours sent last; alpha 0 until the first send, so the first colours always go out.
    colours: Vec<Color>,
    /// Shortest time between two updates, in 100 ns units.
    pub min_interval: i64,
}

impl Array {
    pub fn lamps(&self) -> usize {
        self.indices.len()
    }

    /// Whether Windows lets Shimmer RGB light the array now; arrays on a Windows that cannot say
    /// count as available.
    pub fn available(&self) -> bool {
        self.lamps.IsAvailable().unwrap_or(true)
    }

    /// Sends one colour per lamp, those past `colours` dark; returns false when they are the
    /// colours already sent and nothing went out.
    pub fn send(&mut self, colours: &[[u8; 3]]) -> Result<bool> {
        let mut changed = false;
        for (i, c) in self.colours.iter_mut().enumerate() {
            let [r, g, b] = colours.get(i).copied().unwrap_or([0; 3]);
            let new = Color {
                A: 255,
                R: r,
                G: g,
                B: b,
            };
            changed |= *c != new;
            *c = new;
        }
        if changed {
            self.lamps
                .SetColorsForIndices(&self.colours, &self.indices)?;
        }
        Ok(changed)
    }
}

/// The ids of the lamp arrays Windows lists now.
#[cfg_attr(feature = "sim", allow(unused, unreachable_code))]
pub fn ids() -> Result<Vec<String>> {
    #[cfg(feature = "sim")]
    return Ok(Vec::new());
    let found =
        DeviceInformation::FindAllAsyncAqsFilter(&LampArray::GetDeviceSelector()?)?.join()?;
    found
        .into_iter()
        .map(|d| d.Id().map(|id| id.to_string()))
        .collect()
}

/// Opens the arrays with `ids` that Shimmer RGB does not drive itself, keyed by `keys`; an array
/// that cannot be opened is left out.
pub fn open(ids: &[String]) -> Vec<Array> {
    let mut found = Vec::new();
    for id in ids.iter().map(HSTRING::from) {
        let Ok(lamps) = LampArray::FromIdAsync(&id).and_then(|op| op.join()) else {
            continue;
        };
        let (Ok(vid), Ok(pid)) = (lamps.HardwareVendorId(), lamps.HardwareProductId()) else {
            continue;
        };
        if driven_directly(vid, pid) {
            continue;
        }
        let name = DeviceInformation::CreateFromIdAsync(&id)
            .and_then(|op| op.join())
            .and_then(|d| d.Name())
            .map_or_else(
                |_| format!("Lamp array {vid:04X}:{pid:04X}"),
                |n| n.to_string(),
            );
        let count = lamps.LampCount().unwrap_or(0).clamp(0, i32::from(u16::MAX));
        let positions: Vec<[f32; 2]> = (0..count)
            .map(|i| {
                lamps
                    .GetLampInfo(i)
                    .and_then(|l| l.Position())
                    .map_or([0.0; 2], |p| [p.X, p.Y])
            })
            .collect();
        let size = lamps.BoundingBox().map_or([0.0; 2], |b| [b.X, b.Y]);
        let min_interval = lamps.MinUpdateInterval().map_or(0, |t| t.Duration);
        found.push((
            vid,
            pid,
            Array {
                key: String::new(),
                name,
                spots: spots(size, &positions),
                indices: (0..count).collect(),
                colours: vec![Color::default(); count as usize],
                lamps,
                min_interval,
            },
        ));
    }
    let keys = keys(&found.iter().map(|f| (f.0, f.1)).collect::<Vec<_>>());
    found
        .into_iter()
        .zip(keys)
        .map(|((_, _, a), key)| Array { key, ..a })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_shimmer_drives_itself_are_left_to_it() {
        assert!(driven_directly(fusion2::VID, fusion2::PIDS[0]));
        assert!(driven_directly(0x0B05, 0x19B6), "an ASUS laptop keyboard");
        assert!(!driven_directly(0x0B05, 0x1A70));
    }

    #[test]
    fn keys_name_the_product_and_count_repeats() {
        assert_eq!(
            keys(&[(0x1532, 0x0099), (0x046D, 1), (0x1532, 0x0099)]),
            ["1532:0099", "046D:0001", "1532:0099 #2"]
        );
    }

    #[test]
    fn positions_become_mm_around_the_box_centre() {
        assert_eq!(
            spots([0.4, 0.1], &[[0.0, 0.0], [0.2, 0.05]]),
            vec![[-200.0, -50.0], [0.0, 0.0]]
        );
        assert!(
            spots([0.0, 0.0], &[[0.0, 0.0]]).is_empty(),
            "no box: a strip"
        );
    }
}
