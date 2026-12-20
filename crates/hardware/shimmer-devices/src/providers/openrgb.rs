//! OpenRGB's SDK server over TCP, protocol version 4 and below. Shimmer RGB reads the device list
//! and sends colours to zones; the packets that change a device's modes, zone sizes or saved
//! settings are never built (`docs/hardware/openrgb.md`). Integers are little endian.

/// OpenRGB's SDK server port unless the user changed it in OpenRGB.
pub const PORT: u16 = if cfg!(feature = "sim") { 36742 } else { 6742 };
/// The newest protocol version Shimmer RGB reads.
pub const VERSION: u32 = 4;
/// Most LEDs read for one zone (a colour packet holds four bytes for each).
pub const MAX_ZONE_LEDS: u32 = 1 << 16;
/// Bytes of a packet header: "ORGB", device index, packet id, payload size.
pub const HEADER: usize = 16;

pub const REQUEST_CONTROLLER_COUNT: u32 = 0;
pub const REQUEST_CONTROLLER_DATA: u32 = 1;
pub const REQUEST_PROTOCOL_VERSION: u32 = 40;
pub const SET_CLIENT_NAME: u32 = 50;
/// Sent by the server, without payload, when its device list changed.
pub const DEVICE_LIST_UPDATED: u32 = 100;
pub const UPDATE_ZONE_LEDS: u32 = 1051;
/// Puts a device in its direct (or nearest custom) mode, which takes streamed colours.
pub const SET_CUSTOM_MODE: u32 = 1100;
/// Every packet Shimmer RGB sends.
const SENT: [u32; 6] = [
    REQUEST_CONTROLLER_COUNT,
    REQUEST_CONTROLLER_DATA,
    REQUEST_PROTOCOL_VERSION,
    SET_CLIENT_NAME,
    UPDATE_ZONE_LEDS,
    SET_CUSTOM_MODE,
];

/// Appends a header for `size` payload bytes; any packet outside `SENT` panics.
fn header(out: &mut Vec<u8>, device: u32, id: u32, size: usize) {
    assert!(SENT.contains(&id), "packet {id} is never sent");
    out.extend_from_slice(b"ORGB");
    for v in [device, id, size as u32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

pub fn protocol_version(out: &mut Vec<u8>) {
    header(out, 0, REQUEST_PROTOCOL_VERSION, 4);
    out.extend_from_slice(&VERSION.to_le_bytes());
}

pub fn client_name(out: &mut Vec<u8>, name: &str) {
    header(out, 0, SET_CLIENT_NAME, name.len() + 1);
    out.extend_from_slice(name.as_bytes());
    out.push(0);
}

pub fn controller_count(out: &mut Vec<u8>) {
    header(out, 0, REQUEST_CONTROLLER_COUNT, 0);
}

/// Asks for device `device`'s data at protocol `version` (agreed with the server).
pub fn controller_data(out: &mut Vec<u8>, device: u32, version: u32) {
    if version == 0 {
        header(out, device, REQUEST_CONTROLLER_DATA, 0);
    } else {
        header(out, device, REQUEST_CONTROLLER_DATA, 4);
        out.extend_from_slice(&version.to_le_bytes());
    }
}

pub fn custom_mode(out: &mut Vec<u8>, device: u32) {
    header(out, device, SET_CUSTOM_MODE, 0);
}

/// Appends the colours of every LED of a zone, in order, each as red, green, blue and a zero.
pub fn zone_leds(
    out: &mut Vec<u8>,
    device: u32,
    zone: u32,
    colours: impl ExactSizeIterator<Item = [u8; 3]>,
) {
    let size = 4 + 4 + 2 + 4 * colours.len();
    header(out, device, UPDATE_ZONE_LEDS, size);
    out.extend_from_slice(&(size as u32).to_le_bytes()); // counts the whole payload
    out.extend_from_slice(&zone.to_le_bytes());
    out.extend_from_slice(&(colours.len() as u16).to_le_bytes());
    for [r, g, b] in colours {
        out.extend_from_slice(&[r, g, b, 0]);
    }
}

/// The device index, packet id and payload size of a header; none without the "ORGB" magic.
pub fn parse_header(b: &[u8; HEADER]) -> Option<(u32, u32, u32)> {
    let u = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    (&b[..4] == b"ORGB").then(|| (u(4), u(8), u(12)))
}

/// A device in OpenRGB's list, with what Shimmer RGB uses of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Controller {
    pub name: String,
    pub zones: Vec<Zone>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    pub name: String,
    pub leds: u32,
    /// Row and column of each LED, in LED order, from the zone's matrix map; empty without a
    /// map or when the map does not hold every LED.
    pub cells: Vec<[u16; 2]>,
}

/// Each LED's row and column from a matrix map (height, width, then a LED index or an empty
/// mark for each cell, row by row); empty unless every one of `leds` LEDs is in it.
fn cells(map: &[u8], leds: u32) -> Vec<[u16; 2]> {
    let mut r = Reader(map);
    let (Some(h), Some(w)) = (r.u32(), r.u32()) else {
        return Vec::new();
    };
    let size = h.saturating_mul(w).min(1 << 16);
    if leds > size {
        return Vec::new(); // more LEDs than the map can place
    }
    let mut at = vec![None; leds as usize];
    for i in 0..size {
        let Some(led) = r.u32() else {
            return Vec::new();
        };
        if let Some(cell) = at.get_mut(led as usize) {
            *cell = Some([(i / w) as u16, (i % w) as u16]);
        }
    }
    at.into_iter()
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    }
    /// A string: its length (counting the closing zero) and its bytes.
    fn string(&mut self) -> Option<String> {
        let n = self.u16()?;
        let b = self.take(n.into())?;
        Some(String::from_utf8_lossy(b.strip_suffix(&[0]).unwrap_or(b)).into_owned())
    }
}

/// Reads the reply to `controller_data` at protocol `version`: the device's name and zones.
/// Fields after the zones are not read.
pub fn parse_controller(payload: &[u8], version: u32) -> Option<Controller> {
    let mut r = Reader(payload);
    r.take(4 + 4)?; // data size, device type
    let name = r.string()?;
    for _ in 0..if version >= 1 { 5 } else { 4 } {
        r.string()?; // vendor (from version 1), description, version, serial, location
    }
    let modes = r.u16()?;
    r.take(4)?; // active mode
    for _ in 0..modes {
        r.string()?;
        // value, flags, speed limits, brightness limits (from version 3), colour limits, speed,
        // brightness (from version 3), direction, colour mode
        r.take(4 * if version >= 3 { 12 } else { 9 })?;
        let colours = r.u16()?;
        r.take(4 * usize::from(colours))?;
    }
    let count = r.u16()?;
    let mut zones = Vec::with_capacity(count.into());
    for _ in 0..count {
        let name = r.string()?;
        r.take(4 + 4 + 4)?; // type, fewest and most LEDs
        let leds = r.u32()?.min(MAX_ZONE_LEDS); // a count past any real zone would size every packet
        let matrix = r.u16()?;
        let cells = cells(r.take(matrix.into())?, leds);
        if version >= 4 {
            for _ in 0..r.u16()? {
                r.string()?;
                r.take(4 + 4 + 4)?; // segment type, first LED, LEDs
            }
        }
        zones.push(Zone { name, leds, cells });
    }
    Some(Controller { name, zones })
}

/// A zone with LEDs, found by its device's index and its own.
#[derive(Clone, Debug, PartialEq)]
pub struct ZoneAt {
    /// "<device>/<zone>", the same across restarts; a second device of the same name is
    /// "<device> #2".
    pub key: String,
    /// "<zone> (<device>)".
    pub name: String,
    pub device: u32,
    pub zone: u32,
    pub leds: u32,
    pub cells: Vec<[u16; 2]>,
}

/// Every zone of `controllers` (in OpenRGB's order) that has LEDs.
pub fn zones(controllers: &[Controller]) -> Vec<ZoneAt> {
    let mut out = Vec::new();
    for (d, c) in controllers.iter().enumerate() {
        let same = controllers[..d].iter().filter(|o| o.name == c.name).count();
        let device = if same == 0 {
            c.name.clone()
        } else {
            format!("{} #{}", c.name, same + 1)
        };
        for (z, zone) in c.zones.iter().enumerate().filter(|(_, z)| z.leds > 0) {
            let (key, name) = (
                format!("{device}/{}", zone.name),
                format!("{} ({device})", zone.name),
            );
            out.push(ZoneAt {
                key,
                name,
                device: d as u32,
                zone: z as u32,
                leds: zone.leds,
                cells: zone.cells.clone(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_have_the_orgb_header_and_little_endian_fields() {
        let mut out = Vec::new();
        protocol_version(&mut out);
        assert_eq!(out, b"ORGB\0\0\0\0\x28\0\0\0\x04\0\0\0\x04\0\0\0");
        out.clear();
        client_name(&mut out, "Shimmer RGB");
        assert_eq!(&out[8..], b"\x32\0\0\0\x0c\0\0\0Shimmer RGB\0");
        out.clear();
        controller_data(&mut out, 3, 4);
        assert_eq!(out, b"ORGB\x03\0\0\0\x01\0\0\0\x04\0\0\0\x04\0\0\0");
        out.clear();
        custom_mode(&mut out, 2);
        assert_eq!(out, b"ORGB\x02\0\0\0\x4c\x04\0\0\0\0\0\0");
        assert_eq!(
            parse_header(out[..HEADER].try_into().unwrap()),
            Some((2, SET_CUSTOM_MODE, 0))
        );
        assert_eq!(parse_header(&[0; HEADER]), None);
    }

    #[test]
    fn zone_colours_go_out_as_rgb_and_a_zero_after_the_zone_and_count() {
        let mut out = Vec::new();
        zone_leds(&mut out, 1, 2, [[1, 2, 3], [4, 5, 6]].into_iter());
        assert_eq!(out, b"ORGB\x01\0\0\0\x1b\x04\0\0\x12\0\0\0\x12\0\0\0\x02\0\0\0\x02\0\x01\x02\x03\0\x04\x05\x06\0");
    }

    #[test]
    fn packets_that_change_modes_sizes_or_saved_settings_cannot_be_built() {
        // 1000 resize zone, 1101 update mode, 1102 save mode
        for id in [1000, 1101, 1102] {
            assert!(
                std::panic::catch_unwind(|| header(&mut Vec::new(), 0, id, 0)).is_err(),
                "packet {id}"
            );
        }
    }

    /// A controller reply at `version` with one mode (two colours) and the given zones.
    fn reply(version: u32, name: &str, zones: &[(&str, u32)]) -> Vec<u8> {
        let mut b = vec![0; 4 + 4]; // data size (not read), type
        let s = |b: &mut Vec<u8>, s: &str| {
            b.extend_from_slice(&(s.len() as u16 + 1).to_le_bytes());
            b.extend_from_slice(s.as_bytes());
            b.push(0);
        };
        s(&mut b, name);
        for _ in 0..if version >= 1 { 5 } else { 4 } {
            s(&mut b, "x");
        }
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        s(&mut b, "Direct");
        b.extend(vec![7; 4 * if version >= 3 { 12 } else { 9 }]);
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend([9; 8]);
        b.extend_from_slice(&(zones.len() as u16).to_le_bytes());
        for &(zone, leds) in zones {
            s(&mut b, zone);
            b.extend([0; 12]);
            b.extend_from_slice(&leds.to_le_bytes());
            b.extend_from_slice(&16u16.to_le_bytes()); // a 1 by 2 matrix
            b.extend([1, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
            if version >= 4 {
                b.extend_from_slice(&1u16.to_le_bytes());
                s(&mut b, "half");
                b.extend([0; 12]);
            }
        }
        b.extend([5; 10]); // LEDs and colours, not read
        b
    }

    #[test]
    fn a_controller_reply_gives_its_name_and_zones_at_each_version() {
        for version in [0, 2, 4] {
            let c = parse_controller(
                &reply(version, "Board", &[("D_LED1", 30), ("Logo", 0)]),
                version,
            );
            let zones = vec![
                Zone {
                    name: "D_LED1".into(),
                    leds: 30,
                    cells: Vec::new(),
                },
                Zone {
                    name: "Logo".into(),
                    leds: 0,
                    cells: Vec::new(),
                },
            ];
            assert_eq!(
                c,
                Some(Controller {
                    name: "Board".into(),
                    zones
                }),
                "version {version}"
            );
        }
        assert_eq!(
            parse_controller(&reply(4, "Board", &[("Z", 1)])[..60], 4),
            None,
            "cut short"
        );
        let keys = parse_controller(&reply(4, "Keys", &[("K", 2)]), 4).unwrap();
        assert_eq!(
            keys.zones[0].cells,
            vec![[0, 0], [0, 1]],
            "a 1 by 2 matrix holding LEDs 0 and 1"
        );
        let big = parse_controller(&reply(4, "Board", &[("Z", u32::MAX)]), 4).unwrap();
        assert_eq!(
            big.zones[0].leds, MAX_ZONE_LEDS,
            "a count past any real zone is cut"
        );
    }

    #[test]
    fn zones_with_leds_get_keys_that_tell_devices_of_the_same_name_apart() {
        let c = |name: &str, leds| Controller {
            name: name.into(),
            zones: vec![Zone {
                name: "Z".into(),
                leds,
                cells: Vec::new(),
            }],
        };
        let z = zones(&[c("RAM", 5), c("Board", 0), c("RAM", 5)]);
        assert_eq!(
            z.iter()
                .map(|z| (z.key.as_str(), z.device))
                .collect::<Vec<_>>(),
            vec![("RAM/Z", 0), ("RAM #2/Z", 2)]
        );
        assert_eq!(z[1].name, "Z (RAM #2)");
    }

    #[test]
    fn a_matrix_map_places_every_led_or_none() {
        // one row of two cells holding LEDs 1 and 0
        let map: Vec<u8> = [1u32, 2, 1, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        assert_eq!(cells(&map, 2), vec![[0, 1], [0, 0]]);
        assert_eq!(cells(&map, 3), Vec::<[u16; 2]>::new(), "a LED left out");
        assert_eq!(
            cells(&map, u32::MAX),
            Vec::<[u16; 2]>::new(),
            "a count past the map is refused before any memory is taken"
        );
    }
}
