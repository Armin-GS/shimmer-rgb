//! Key presses for the Typing effect: Windows' raw keyboard input, received by a hidden
//! message-only window while the effect runs (also when another program has the focus). Only
//! the moment a key goes down and where that key sits on a standard keyboard (its spot, used for
//! the ring's centre) are passed on; the key itself is never kept or logged, and the keys reach
//! every other program as before.

use shimmer_effects::key_pressed;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

static LEASE: crate::Lease = crate::Lease::new(crate::KEYS);

/// Keeps the key presses received for about the next second.
pub fn want() {
    LEASE.want("keys", || {
        crate::serve("Key presses for the Typing effect", &LEASE, capture, || {})
    });
}

/// The hidden window, destroyed (and the keyboard let go) when dropped.
struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        let off = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 6,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: HWND::default(),
        };
        // SAFETY: this thread's own window and registration
        unsafe {
            let _ = RegisterRawInputDevices(&[off], size_of::<RAWINPUTDEVICE>() as u32);
            let _ = DestroyWindow(self.0);
        }
    }
}

/// Receives key presses until no frame asked for a second.
fn capture() -> windows::core::Result<()> {
    #[cfg(feature = "sim")]
    return crate::sim::keys(&LEASE);
    // SAFETY: a window class and a message-only window on this thread, used only here; raw
    // input is read into a RAWINPUT of the size given
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = w!("ShimmerRgbKeys");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(default_proc),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc); // already registered on a second run: the class stays usable
        let window = Window(CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            w!(""),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance),
            None,
        )?);
        // keyboard (generic desktop page 1, usage 6), also while another program has the focus
        let on = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 6,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: window.0,
        };
        RegisterRawInputDevices(&[on], size_of::<RAWINPUTDEVICE>() as u32)?;
        let mut asked = Instant::now();
        loop {
            if LEASE.asked() {
                asked = Instant::now();
            } else if asked.elapsed() > Duration::from_secs(1) {
                return Ok(());
            }
            if MsgWaitForMultipleObjects(None, false, 250, QS_ALLINPUT) != WAIT_OBJECT_0 {
                continue;
            }
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_INPUT {
                    if let Some((code, e0)) = went_down(HRAWINPUT(msg.lParam.0 as _)) {
                        let (across, down) = spot(code, e0);
                        key_pressed(across, down);
                    }
                }
                DispatchMessageW(&msg);
            }
        }
    }
}

/// For a raw input message that is a keyboard key going down (a repeat while held counts too):
/// its scan code and whether it has the E0 prefix.
fn went_down(input: HRAWINPUT) -> Option<(u16, bool)> {
    let mut raw = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    // SAFETY: `raw` has the size passed; only the header type, the scan code and the flags are read
    let read = unsafe {
        GetRawInputData(
            input,
            RID_INPUT,
            Some((&raw mut raw).cast()),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if read == u32::MAX || raw.header.dwType != RIM_TYPEKEYBOARD.0 {
        return None;
    }
    let k = unsafe { raw.data.keyboard };
    (k.Flags as u32 & RI_KEY_BREAK == 0).then_some((k.MakeCode, k.Flags as u32 & RI_KEY_E0 != 0))
}

/// Where a key sits on a full-size keyboard, across and down, each 0 to 1 (the middle for a
/// key not in the table).
fn spot(code: u16, e0: bool) -> (f32, f32) {
    let (x, y) = KEYBOARD
        .iter()
        .find(|&&(c, e, ..)| c == code && e == e0)
        .map_or((11.0, 3.0), |&(_, _, x, y)| (x, y));
    ((x + 0.5) / 22.5, (y + 0.5) / 6.5)
}

/// Scan code (set 1), E0 prefix, column and row of a key's centre in key widths on a full-size
/// keyboard (22.5 wide, 6.5 deep, the function row at 0).
#[rustfmt::skip]
const KEYBOARD: &[(u16, bool, f32, f32)] = &[
    (0x01, false, 0.0, 0.0), (0x3B, false, 2.0, 0.0), (0x3C, false, 3.0, 0.0), (0x3D, false, 4.0, 0.0),
    (0x3E, false, 5.0, 0.0), (0x3F, false, 6.5, 0.0), (0x40, false, 7.5, 0.0), (0x41, false, 8.5, 0.0),
    (0x42, false, 9.5, 0.0), (0x43, false, 11.0, 0.0), (0x44, false, 12.0, 0.0), (0x57, false, 13.0, 0.0),
    (0x58, false, 14.0, 0.0), (0x37, true, 15.25, 0.0), (0x46, false, 16.25, 0.0), (0x45, true, 17.25, 0.0),
    (0x29, false, 0.0, 1.5), (0x02, false, 1.0, 1.5), (0x03, false, 2.0, 1.5), (0x04, false, 3.0, 1.5),
    (0x05, false, 4.0, 1.5), (0x06, false, 5.0, 1.5), (0x07, false, 6.0, 1.5), (0x08, false, 7.0, 1.5),
    (0x09, false, 8.0, 1.5), (0x0A, false, 9.0, 1.5), (0x0B, false, 10.0, 1.5), (0x0C, false, 11.0, 1.5),
    (0x0D, false, 12.0, 1.5), (0x0E, false, 13.5, 1.5), (0x52, true, 15.25, 1.5), (0x47, true, 16.25, 1.5),
    (0x49, true, 17.25, 1.5), (0x45, false, 18.75, 1.5), (0x35, true, 19.75, 1.5), (0x37, false, 20.75, 1.5),
    (0x4A, false, 21.75, 1.5),
    (0x0F, false, 0.25, 2.5), (0x10, false, 1.5, 2.5), (0x11, false, 2.5, 2.5), (0x12, false, 3.5, 2.5),
    (0x13, false, 4.5, 2.5), (0x14, false, 5.5, 2.5), (0x15, false, 6.5, 2.5), (0x16, false, 7.5, 2.5),
    (0x17, false, 8.5, 2.5), (0x18, false, 9.5, 2.5), (0x19, false, 10.5, 2.5), (0x1A, false, 11.5, 2.5),
    (0x1B, false, 12.5, 2.5), (0x2B, false, 13.75, 2.5), (0x53, true, 15.25, 2.5), (0x4F, true, 16.25, 2.5),
    (0x51, true, 17.25, 2.5), (0x47, false, 18.75, 2.5), (0x48, false, 19.75, 2.5), (0x49, false, 20.75, 2.5),
    (0x4E, false, 21.75, 3.0),
    (0x3A, false, 0.4, 3.5), (0x1E, false, 1.75, 3.5), (0x1F, false, 2.75, 3.5), (0x20, false, 3.75, 3.5),
    (0x21, false, 4.75, 3.5), (0x22, false, 5.75, 3.5), (0x23, false, 6.75, 3.5), (0x24, false, 7.75, 3.5),
    (0x25, false, 8.75, 3.5), (0x26, false, 9.75, 3.5), (0x27, false, 10.75, 3.5), (0x28, false, 11.75, 3.5),
    (0x1C, false, 13.4, 3.5), (0x4B, false, 18.75, 3.5), (0x4C, false, 19.75, 3.5), (0x4D, false, 20.75, 3.5),
    (0x2A, false, 0.6, 4.5), (0x56, false, 1.25, 4.5), (0x2C, false, 2.25, 4.5), (0x2D, false, 3.25, 4.5),
    (0x2E, false, 4.25, 4.5), (0x2F, false, 5.25, 4.5), (0x30, false, 6.25, 4.5), (0x31, false, 7.25, 4.5),
    (0x32, false, 8.25, 4.5), (0x33, false, 9.25, 4.5), (0x34, false, 10.25, 4.5), (0x35, false, 11.25, 4.5),
    (0x36, false, 13.1, 4.5), (0x48, true, 16.25, 4.5), (0x4F, false, 18.75, 4.5), (0x50, false, 19.75, 4.5),
    (0x51, false, 20.75, 4.5), (0x1C, true, 21.75, 5.0),
    (0x1D, false, 0.6, 5.5), (0x5B, true, 1.9, 5.5), (0x38, false, 3.1, 5.5), (0x39, false, 6.9, 5.5),
    (0x38, true, 10.6, 5.5), (0x5C, true, 11.9, 5.5), (0x5D, true, 12.9, 5.5), (0x1D, true, 14.0, 5.5),
    (0x4B, true, 15.25, 5.5), (0x50, true, 16.25, 5.5), (0x4D, true, 17.25, 5.5), (0x52, false, 19.25, 5.5),
    (0x53, false, 20.75, 5.5),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_land_where_they_sit_on_a_keyboard() {
        let (esc, q, p, enter) = (
            spot(0x01, false),
            spot(0x10, false),
            spot(0x19, false),
            spot(0x1C, true),
        );
        assert!(esc.0 < 0.05 && esc.1 < 0.1, "Esc top left");
        assert!(q.0 < p.0 && q.1 == p.1, "Q left of P on one row");
        assert!(
            enter.0 > 0.95 && enter.1 > 0.8,
            "number pad Enter at the bottom right"
        );
        assert_ne!(
            spot(0x47, false),
            spot(0x47, true),
            "Home and number pad 7 apart"
        );
        assert!(
            KEYBOARD
                .iter()
                .all(|&(_, _, x, y)| (0.0..22.5).contains(&x) && (0.0..6.5).contains(&y))
        );
    }
}

extern "system" fn default_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: Windows' own handling of a message for this window
    unsafe { DefWindowProcW(window, message, w, l) }
}
