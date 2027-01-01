//! Lamp arrays reached through Windows Dynamic Lighting
//! (`docs/hardware/windows-dynamic-lighting.md`). Nothing is written to device memory.

use crate::vendors::{asus_laptop, gigabyte_fusion2 as fusion2};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Devices::Lights::LampArray;
use windows::UI::Color;
use windows::core::{HSTRING, Result};

/// Whether the device is driven by Shimmer RGB's own driver and left out of Windows Dynamic
/// Lighting: Gigabyte RGB Fusion 2 boards and ASUS laptop keyboards.
pub fn driven_directly(vid: u16, pid: u16) -> bool {
    (vid == fusion2::VID && fusion2::PIDS.contains(&pid))
        || (vid == asus_laptop::VID && asus_laptop::KEYBOARD_PIDS.contains(&pid))
}

/// A key per array, "VID:PID"; a repeated product adds " #2", " #3".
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

/// Each lamp in mm from the centre of the array's box. `positions` are metres from the box's top
/// left corner. Empty when the array reports no box.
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

pub struct Array {
    pub key: String,
    pub name: String,
    pub spots: Vec<[f32; 2]>,
    lamps: LampArray,
    indices: Vec<i32>,
    /// The colours sent last; alpha 0 before the first send.
    colours: Vec<Color>,
    /// Shortest time between two updates, in 100 ns units.
    pub min_interval: i64,
}

impl Array {
    pub fn lamps(&self) -> usize {
        self.indices.len()
    }

    /// Whether Windows lets Shimmer RGB light the array; true where Windows cannot say.
    pub fn available(&self) -> bool {
        self.lamps.IsAvailable().unwrap_or(true)
    }

    /// Sends one colour per lamp, those past `colours` dark. Returns false, sending nothing, when
    /// they did not change.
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

/// The IDs of the lamp arrays Windows lists.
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

/// Opens the arrays with `ids` that have no driver of their own; skips those that fail to open.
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
