//! The devices plugged in that have or may have lighting: every HID collection, one entry per
//! product, matched against the device list. Devices with no list entry and no lighting or
//! vendor-defined collection are left out.

use shimmer_api::{Found, FoundStatus};
use shimmer_transport::HidInfo;

/// HID usage page of Windows Dynamic Lighting (LampArray) devices.
const LIGHTING_PAGE: u16 = 0x59;

/// The devices in `list` with lighting, controlled first, then by name.
pub fn found(list: &[HidInfo]) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    for h in list {
        match out.iter_mut().find(|f| (f.vid, f.pid) == (h.vid, h.pid)) {
            Some(f) => f.usages.push([h.usage_page, h.usage]),
            None => out.push(Found {
                name: h.product.clone(),
                vid: h.vid,
                pid: h.pid,
                kind: String::new(),
                status: FoundStatus::Unknown,
                usages: vec![[h.usage_page, h.usage]],
            }),
        }
    }
    out.retain_mut(|f| {
        let known = shimmer_devices::known(f.vid, f.pid);
        let controlled = list
            .iter()
            .any(|h| (h.vid, h.pid) == (f.vid, f.pid) && super::usb::drives(h));
        f.status = match known {
            _ if controlled => FoundStatus::Controlled,
            Some(k) => FoundStatus::Known(k.family.into()),
            None if f.usages.iter().any(|u| u[0] == LIGHTING_PAGE) => FoundStatus::DynamicLighting,
            None if f.usages.iter().any(|u| u[0] >= 0xFF00) => FoundStatus::Unknown,
            None => return false,
        };
        if let Some(k) = known {
            (f.name, f.kind) = (k.name.into(), k.kind.into());
        }
        if f.name.is_empty() {
            f.name = format!("USB device {:04X}:{:04X}", f.vid, f.pid);
        }
        f.usages.sort_unstable();
        f.usages.dedup();
        true
    });
    out.sort_by_key(|f| (rank(&f.status), f.name.to_lowercase()));
    out
}

fn rank(s: &FoundStatus) -> u8 {
    match s {
        FoundStatus::Controlled => 0,
        FoundStatus::Known(_) => 1,
        FoundStatus::DynamicLighting => 2,
        FoundStatus::Unknown => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_are_grouped_by_product_matched_and_ordered() {
        let hid = |vid, pid, usage_page, product: &str| HidInfo {
            vid,
            pid,
            usage_page,
            usage: if usage_page == 0xFF89 { 0xCC } else { 1 },
            interface: 0,
            maker: String::new(),
            product: product.into(),
        };
        let list = [
            hid(0x1234, 0x0001, 0x01, "Plain keyboard"), // no lighting sign
            hid(0x1234, 0x0002, 0xFF00, ""),             // vendor page, not in the list
            hid(0x1234, 0x0003, 0x59, "Lamp desk"),
            hid(0x048D, 0x5702, 0xFF89, "ITE Device"),
            hid(0x048D, 0x5702, 0xFF89, "ITE Device"),
            hid(0x048D, 0x5702, 0x01, "ITE Device"),
        ];
        let f = found(&list);
        let brief: Vec<_> = f
            .iter()
            .map(|f| (f.name.as_str(), f.status.clone()))
            .collect();
        assert_eq!(f.len(), 3);
        assert_eq!(brief[0].1, FoundStatus::Controlled);
        assert_eq!(
            (f[0].kind.as_str(), f[0].usages.clone()),
            ("motherboard", vec![[0x01, 1], [0xFF89, 0xCC]]),
            "named from the list, one entry, usages once each"
        );
        assert_eq!(brief[1], ("Lamp desk", FoundStatus::DynamicLighting));
        assert_eq!(brief[2], ("USB device 1234:0002", FoundStatus::Unknown));
    }
}
