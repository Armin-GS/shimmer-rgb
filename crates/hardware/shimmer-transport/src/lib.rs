//! Byte-level transports to devices (HID, USB, network sockets) and the record transport used by
//! tests and dry runs. Knows nothing about protocols or devices.

#[cfg(feature = "sim")]
mod sim;
#[cfg(not(feature = "sim"))]
pub use hidapi::HidDevice;
#[cfg(feature = "sim")]
pub use sim::{HidPort, hid_list, open_hid, open_hid_feature, open_hid_interface, open_hid_match};
use std::collections::VecDeque;
use std::io;

/// A HID device as drivers see it: feature reports, plus output and input reports. Byte 0 is the
/// report ID.
pub trait Hid {
    fn send_feature(&mut self, report: &[u8]) -> io::Result<()>;
    /// Fills `report` (byte 0 set to the report ID by the caller) and returns the length read.
    fn get_feature(&mut self, report: &mut [u8]) -> io::Result<usize>;
    fn write(&mut self, report: &[u8]) -> io::Result<()>;
    /// Reads one input report; 0 bytes when nothing arrived within `timeout_ms`.
    fn read(&mut self, report: &mut [u8], timeout_ms: i32) -> io::Result<usize>;
    /// Asks the device for input report `report[0]` and returns the length read.
    fn get_input(&mut self, _report: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("no input report requests"))
    }
}

/// Keeps every report sent and answers reads from queued replies: unit tests and dry runs. With no
/// reply queued, a read fails, so a dry run never invents device data.
#[derive(Default)]
pub struct Record {
    pub sent: Vec<Vec<u8>>,
    pub replies: VecDeque<Vec<u8>>,
}

impl Hid for Record {
    fn send_feature(&mut self, report: &[u8]) -> io::Result<()> {
        self.sent.push(report.to_vec());
        Ok(())
    }

    fn get_feature(&mut self, report: &mut [u8]) -> io::Result<usize> {
        let reply = self
            .replies
            .pop_front()
            .ok_or_else(|| io::Error::other("dry run: no reply queued"))?;
        let n = reply.len().min(report.len());
        report[..n].copy_from_slice(&reply[..n]);
        Ok(n)
    }

    fn write(&mut self, report: &[u8]) -> io::Result<()> {
        self.send_feature(report)
    }

    fn read(&mut self, report: &mut [u8], _timeout_ms: i32) -> io::Result<usize> {
        self.get_feature(report)
    }

    fn get_input(&mut self, report: &mut [u8]) -> io::Result<usize> {
        self.get_feature(report)
    }
}

#[cfg(not(feature = "sim"))]
impl Hid for hidapi::HidDevice {
    fn send_feature(&mut self, report: &[u8]) -> io::Result<()> {
        self.send_feature_report(report).map_err(io::Error::other)
    }

    fn get_feature(&mut self, report: &mut [u8]) -> io::Result<usize> {
        self.get_feature_report(report).map_err(io::Error::other)
    }

    fn write(&mut self, report: &[u8]) -> io::Result<()> {
        hidapi::HidDevice::write(self, report)
            .map(drop)
            .map_err(io::Error::other)
    }

    fn read(&mut self, report: &mut [u8], timeout_ms: i32) -> io::Result<usize> {
        self.read_timeout(report, timeout_ms)
            .map_err(io::Error::other)
    }
}

/// A HID collection opened through hidapi, with its path for the input report requests hidapi
/// does not make.
#[cfg(not(feature = "sim"))]
pub struct HidPort {
    dev: hidapi::HidDevice,
    path: std::ffi::CString,
    /// A second handle to the collection, opened at the first input report request (an integer,
    /// so the port can move between threads).
    input: Option<isize>,
}

#[cfg(not(feature = "sim"))]
impl Drop for HidPort {
    fn drop(&mut self) {
        if let Some(h) = self.input {
            // SAFETY: the handle came from CreateFileA and is closed once
            unsafe { windows_sys::Win32::Foundation::CloseHandle(h as _) };
        }
    }
}

#[cfg(not(feature = "sim"))]
impl Hid for HidPort {
    fn send_feature(&mut self, report: &[u8]) -> io::Result<()> {
        self.dev.send_feature(report)
    }

    fn get_feature(&mut self, report: &mut [u8]) -> io::Result<usize> {
        self.dev.get_feature(report)
    }

    fn write(&mut self, report: &[u8]) -> io::Result<()> {
        Hid::write(&mut self.dev, report)
    }

    fn read(&mut self, report: &mut [u8], timeout_ms: i32) -> io::Result<usize> {
        Hid::read(&mut self.dev, report, timeout_ms)
    }

    fn get_input(&mut self, report: &mut [u8]) -> io::Result<usize> {
        use windows_sys::Win32::Storage::FileSystem::*;
        use windows_sys::Win32::{
            Devices::HumanInterfaceDevice::HidD_GetInputReport, Foundation::*,
        };
        let h = match self.input {
            Some(h) => h,
            None => {
                // SAFETY: a NUL-terminated path; the handle is kept and closed on drop
                let h = unsafe {
                    CreateFileA(
                        self.path.as_ptr().cast(),
                        GENERIC_READ | GENERIC_WRITE,
                        FILE_SHARE_READ | FILE_SHARE_WRITE,
                        std::ptr::null(),
                        OPEN_EXISTING,
                        0,
                        std::ptr::null_mut(),
                    )
                };
                if h == INVALID_HANDLE_VALUE {
                    return Err(io::Error::last_os_error());
                }
                *self.input.insert(h as isize)
            }
        };
        let len = u32::try_from(report.len()).map_err(io::Error::other)?;
        // SAFETY: the buffer is `len` bytes long and outlives the call
        match unsafe { HidD_GetInputReport(h as _, report.as_mut_ptr().cast(), len) } {
            true => Ok(report.len()),
            false => Err(io::Error::last_os_error()),
        }
    }
}

/// One HID collection as Windows lists it. Serial numbers and device paths are left out: they
/// identify one unit, and nothing here needs them.
#[derive(Clone, Debug, PartialEq)]
pub struct HidInfo {
    pub vid: u16,
    pub pid: u16,
    pub usage_page: u16,
    pub usage: u16,
    /// USB interface number (-1 when Windows gives none).
    pub interface: i32,
    pub maker: String,
    pub product: String,
}

/// Every HID collection plugged in: its IDs and usages from Windows and the maker and product
/// names every USB device reports. No device is opened for writing and no command is sent.
#[cfg(not(feature = "sim"))]
pub fn hid_list() -> io::Result<Vec<HidInfo>> {
    let api = hidapi::HidApi::new().map_err(io::Error::other)?;
    let text = |s: Option<&str>| s.unwrap_or_default().trim().to_string();
    Ok(api
        .device_list()
        .map(|d| HidInfo {
            vid: d.vendor_id(),
            pid: d.product_id(),
            usage_page: d.usage_page(),
            usage: d.usage(),
            interface: d.interface_number(),
            maker: text(d.manufacturer_string()),
            product: text(d.product_string()),
        })
        .collect())
}

/// Opens the first HID collection with this vendor ID, one of `pids`, on USB interface
/// `interface` with this usage page (any usage), for devices whose vendor channel is known by its
/// interface.
#[cfg(not(feature = "sim"))]
pub fn open_hid_interface(
    vid: u16,
    pids: &[u16],
    interface: i32,
    usage_page: u16,
) -> io::Result<(hidapi::HidDevice, u16)> {
    let api = hidapi::HidApi::new().map_err(io::Error::other)?;
    let info = api
        .device_list()
        .find(|d| {
            d.vendor_id() == vid
                && pids.contains(&d.product_id())
                && d.interface_number() == interface
                && d.usage_page() == usage_page
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no matching HID interface"))?;
    Ok((
        info.open_device(&api).map_err(io::Error::other)?,
        info.product_id(),
    ))
}

/// Opens the first HID collection with this vendor ID, one of `pids`, this usage page and usage.
/// Matching both keeps us on the vendor lighting collection, never a keyboard, mouse or LampArray one.
#[cfg(not(feature = "sim"))]
pub fn open_hid(
    vid: u16,
    pids: &[u16],
    usage_page: u16,
    usage: u16,
) -> io::Result<(hidapi::HidDevice, u16)> {
    let api = hidapi::HidApi::new().map_err(io::Error::other)?;
    let info = api
        .device_list()
        .find(|d| {
            d.vendor_id() == vid
                && pids.contains(&d.product_id())
                && d.usage_page() == usage_page
                && d.usage() == usage
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no matching HID interface"))?;
    Ok((
        info.open_device(&api).map_err(io::Error::other)?,
        info.product_id(),
    ))
}

/// Opens the first HID collection with these IDs whose interface, usage page and usage match
/// where given.
#[cfg(not(feature = "sim"))]
pub fn open_hid_match(
    vid: u16,
    pid: u16,
    interface: Option<i32>,
    usage_page: Option<u16>,
    usage: Option<u16>,
) -> io::Result<HidPort> {
    let api = hidapi::HidApi::new().map_err(io::Error::other)?;
    let info = api
        .device_list()
        .find(|d| {
            (d.vendor_id(), d.product_id()) == (vid, pid)
                && interface.is_none_or(|i| d.interface_number() == i)
                && usage_page.is_none_or(|u| d.usage_page() == u)
                && usage.is_none_or(|u| d.usage() == u)
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no matching HID interface"))?;
    Ok(HidPort {
        dev: info.open_device(&api).map_err(io::Error::other)?,
        path: info.path().to_owned(),
        input: None,
    })
}

#[cfg(not(feature = "sim"))]
impl HidPort {
    /// The collection's feature reports as (report ID, bytes with the ID), from its report
    /// descriptor.
    pub fn feature_reports(&self) -> io::Result<Vec<(u8, usize)>> {
        let mut buf = vec![0u8; 4096];
        let n = self
            .dev
            .get_report_descriptor(&mut buf)
            .map_err(io::Error::other)?;
        Ok(feature_reports(&buf[..n]))
    }
}

/// The feature reports a HID report descriptor declares, as (report ID, bytes with the ID).
pub fn feature_reports(desc: &[u8]) -> Vec<(u8, usize)> {
    let (mut id, mut size, mut count) = (0u8, 0usize, 0usize);
    let mut bits: Vec<(u8, usize)> = Vec::new();
    let mut i = 0;
    while i < desc.len() {
        let prefix = desc[i];
        let len = [0, 1, 2, 4][usize::from(prefix & 3)];
        let data = desc.get(i + 1..i + 1 + len).unwrap_or_default();
        let value = data
            .iter()
            .rev()
            .fold(0usize, |v, &b| (v << 8) | usize::from(b));
        match prefix & 0xFC {
            0x84 => id = value as u8,
            0x74 => size = value,
            0x94 => count = value,
            0xB0 => match bits.iter_mut().find(|b| b.0 == id) {
                Some(b) => b.1 += size * count,
                None => bits.push((id, size * count)),
            },
            _ => {}
        }
        i += 1 + len;
    }
    bits.into_iter()
        .map(|(id, b)| (id, b.div_ceil(8) + 1))
        .collect()
}

/// Opens the first collection with these IDs (and usage page, where given) that has feature
/// report `id` of `min` to `max` bytes; returns it and its longest feature report.
#[cfg(not(feature = "sim"))]
pub fn open_hid_feature(
    vid: u16,
    pid: u16,
    usage_page: Option<u16>,
    id: u8,
    min: usize,
    max: usize,
) -> io::Result<(HidPort, usize)> {
    let api = hidapi::HidApi::new().map_err(io::Error::other)?;
    for info in api.device_list().filter(|d| {
        (d.vendor_id(), d.product_id()) == (vid, pid)
            && usage_page.is_none_or(|u| d.usage_page() == u)
    }) {
        let Ok(dev) = info.open_device(&api) else {
            continue;
        };
        let port = HidPort {
            dev,
            path: info.path().to_owned(),
            input: None,
        };
        let reports = port.feature_reports().unwrap_or_default();
        if reports
            .iter()
            .any(|r| r.0 == id && (min..=max).contains(&r.1))
        {
            let longest = reports.iter().map(|r| r.1).max().unwrap_or(min);
            return Ok((port, longest));
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "no HID collection with that feature report",
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn feature_reports_add_up_each_ids_fields() {
        // report 5D: 63 bytes; report 5A: 8 bits x 15; an input report is left out
        let desc = [
            0x06, 0x31, 0xFF, 0x09, 0x79, 0xA1, 0x01, 0x85, 0x5D, 0x75, 0x08, 0x95, 0x3F, 0xB1,
            0x02, 0x85, 0x5A, 0x95, 0x0F, 0xB1, 0x02, 0x95, 0x03, 0x81, 0x02, 0xC0,
        ];
        assert_eq!(super::feature_reports(&desc), [(0x5D, 64), (0x5A, 16)]);
    }
}
