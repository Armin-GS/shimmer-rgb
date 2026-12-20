//! Looks at the chosen display, else the main one (Desktop Duplication), and hands the effects a
//! small grid of its colours (`shimmer_effects::SCREEN`). The GPU shrinks each new frame through its
//! mip chain, so the processor reads a few thousand pixels, not millions; a still screen costs
//! nothing. Nothing is kept beyond the grid, which lives in memory only. Duplication needs a
//! per-monitor DPI aware process (`shimmer_platform::dpi_aware`).

use shimmer_effects::{SCREEN, set_screen};
use std::ops::Range;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{E_NOTIMPL, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTPUT_DESC,
    IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput1,
};
use windows::core::Interface;

static LEASE: crate::Lease = crate::Lease::new(crate::SCREEN);

/// The longest wait for a new frame, and so the slowest the lease is checked.
const WAIT_MS: u32 = 100;
/// The shortest time between two frames read (about 30 a second).
const GAP: Duration = Duration::from_millis(33);
const CELLS: usize = SCREEN.0 * SCREEN.1;

/// Keeps the capture running for about the next second (starting it if needed).
pub fn want() {
    LEASE.want("screen", || {
        crate::serve("The screen for the Screen effect", &LEASE, capture, || {
            set_screen(&[[0; 3]; CELLS])
        })
    });
}

/// The chosen display's device name; empty: the main one.
static CHOSEN: Mutex<String> = Mutex::new(String::new());

/// Follows the display with this device name from now on (empty, or one not connected: the main
/// display).
pub fn choose(name: &str) {
    name.clone_into(&mut CHOSEN.lock().unwrap());
}

/// The displays on the desktop now, as (device name, "Display 2, 2560 x 1440", "(main)" added
/// for the main one).
pub fn displays() -> Vec<(String, String)> {
    #[cfg(feature = "sim")]
    return vec![("display".into(), "Simulated display (main)".into())];
    let mut all: Vec<(String, String)> = Vec::new();
    for (_, _, d) in outputs().unwrap_or_default() {
        let (n, r) = (name(&d), d.DesktopCoordinates);
        if all.iter().all(|(a, _)| *a != n) {
            let main = if (r.left, r.top) == (0, 0) {
                " (main)"
            } else {
                ""
            };
            let label = format!(
                "Display {}, {} x {}{main}",
                n.trim_start_matches(r"\\.\DISPLAY"),
                r.right - r.left,
                r.bottom - r.top
            );
            all.push((n, label));
        }
    }
    all
}

/// Every output on the desktop with the adapter that drives it.
fn outputs() -> windows::core::Result<Vec<(IDXGIAdapter1, IDXGIOutput, DXGI_OUTPUT_DESC)>> {
    // SAFETY: plain DXGI calls on objects made here
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let adapters = (0..).map_while(|i| factory.EnumAdapters1(i).ok());
        Ok(adapters
            .flat_map(|a| {
                (0..)
                    .map_while(|i| a.EnumOutputs(i).ok())
                    .map(|o| (a.clone(), o))
                    .collect::<Vec<_>>()
            })
            .filter_map(|(a, o)| {
                o.GetDesc()
                    .ok()
                    .filter(|d| d.AttachedToDesktop.as_bool())
                    .map(|d| (a, o, d))
            })
            .collect())
    }
}

/// An output's device name, such as `\\.\DISPLAY1`.
fn name(d: &DXGI_OUTPUT_DESC) -> String {
    String::from_utf16_lossy(
        &d.DeviceName[..d
            .DeviceName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(d.DeviceName.len())],
    )
}

/// Captures until nothing wants it. Fails when the duplication is lost (a full-screen mode
/// change, the lock screen, a display change); the caller starts again.
fn capture() -> windows::core::Result<()> {
    #[cfg(feature = "sim")]
    return crate::sim::screen(&LEASE);
    // SAFETY: plain D3D11 and DXGI calls on this thread's objects; the mapped pointer is read
    // only between Map and Unmap, within RowPitch * height bytes
    unsafe {
        // the chosen display, else the main one (at the desktop's origin), else the first; the
        // device is made on the adapter that drives it
        let chosen = CHOSEN.lock().unwrap().clone();
        let all = outputs()?;
        let (adapter, output) = all
            .iter()
            .find(|(_, _, d)| !chosen.is_empty() && name(d) == chosen)
            .or_else(|| {
                all.iter().find(|(_, _, d)| {
                    (d.DesktopCoordinates.left, d.DesktopCoordinates.top) == (0, 0)
                })
            })
            .or(all.first())
            .map(|(a, o, _)| (a.clone(), o.clone()))
            .ok_or_else(windows::core::Error::empty)?;
        let (mut device, mut context) = (None, None);
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let (device, context) = (
            device.ok_or_else(windows::core::Error::empty)?,
            context.ok_or_else(windows::core::Error::empty)?,
        );
        let output: IDXGIOutput1 = output.cast()?;
        let dup = output.DuplicateOutput(&device)?;
        // shortcut: the textures take the mode's size and 8-bit colour; a frame of another size or
        // format (portrait, HDR) stops the capture with a message; read them by sizing the textures
        // from the first frame and converting half floats when a user needs it
        let mode = dup.GetDesc().ModeDesc;
        let (w, h) = (mode.Width, mode.Height);
        // the smallest mip level that still has at least two pixels per cell each way
        let level = (1..16)
            .take_while(|k| (w >> k) as usize >= SCREEN.0 * 2 && (h >> k) as usize >= SCREEN.1 * 2)
            .count() as u32;
        let (lw, lh) = (w >> level, h >> level);
        let texture = |width,
                       height,
                       mips,
                       usage,
                       bind: i32,
                       cpu: i32,
                       misc: i32|
         -> windows::core::Result<ID3D11Texture2D> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: mips,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: usage,
                BindFlags: bind as u32,
                CPUAccessFlags: cpu as u32,
                MiscFlags: misc as u32,
            };
            let mut t = None;
            device.CreateTexture2D(&desc, None, Some(&mut t))?;
            t.ok_or_else(windows::core::Error::empty)
        };
        let mips = texture(
            w,
            h,
            level + 1,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0,
            0,
            D3D11_RESOURCE_MISC_GENERATE_MIPS.0,
        )?;
        let small = texture(
            lw,
            lh,
            1,
            D3D11_USAGE_STAGING,
            0,
            D3D11_CPU_ACCESS_READ.0,
            0,
        )?;
        let mut view = None;
        device.CreateShaderResourceView(&mips, None, Some(&mut view))?;
        let view = view.ok_or_else(windows::core::Error::empty)?;
        let (mut cells, mut shown) = ([[0u32; 4]; CELLS], [[0u8; 3]; CELLS]);
        let (mut asked, mut settled) = (Instant::now(), true);
        while asked.elapsed() < Duration::from_secs(1) && *CHOSEN.lock().unwrap() == chosen {
            if LEASE.asked() {
                asked = Instant::now();
            }
            let (mut info, mut frame) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
            let wait = if settled {
                WAIT_MS
            } else {
                GAP.as_millis() as u32
            };
            match dup.AcquireNextFrame(wait, &mut info, &mut frame) {
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                    // nothing changed on screen: finish easing towards the last frame
                    if !settled {
                        settled = !ease(&cells, &mut shown);
                        set_screen(&shown);
                    }
                    continue;
                }
                r => r?,
            }
            if info.LastPresentTime == 0 {
                dup.ReleaseFrame()?; // only the pointer moved
                continue;
            }
            let copied = frame.ok_or_else(windows::core::Error::empty).and_then(|f| f.cast::<ID3D11Texture2D>()).and_then(|desktop| {
                // a copy between textures of another format or size would silently do nothing
                let mut d = D3D11_TEXTURE2D_DESC::default();
                desktop.GetDesc(&mut d);
                if d.Format != DXGI_FORMAT_B8G8R8A8_UNORM || (d.Width, d.Height) != (w, h) {
                    return Err(windows::core::Error::new(E_NOTIMPL, "this display sends its picture in a form the Screen effect does not read (HDR on, or turned to portrait)"));
                }
                context.CopySubresourceRegion(&mips, 0, 0, 0, 0, &desktop, 0, None);
                Ok(())
            });
            dup.ReleaseFrame()?;
            copied?;
            context.GenerateMips(&view);
            context.CopySubresourceRegion(&small, 0, 0, 0, 0, &mips, level, None);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&small, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let bytes = std::slice::from_raw_parts(
                mapped.pData as *const u8,
                mapped.RowPitch as usize * lh as usize,
            );
            average(
                bytes,
                mapped.RowPitch as usize,
                lw as usize,
                lh as usize,
                &mut cells,
            );
            context.Unmap(&small, 0);
            settled = !ease(&cells, &mut shown);
            set_screen(&shown);
            std::thread::sleep(GAP);
        }
        set_screen(&[[0; 3]; CELLS]);
        Ok(())
    }
}

/// Averages a BGRA image (`pitch` bytes a row) into the screen grid: each cell gets the sum of
/// its pixels' red, green and blue, and their count.
fn average(bgra: &[u8], pitch: usize, w: usize, h: usize, cells: &mut [[u32; 4]; CELLS]) {
    cells.fill([0; 4]);
    for y in 0..h {
        let row = &bgra[y * pitch..][..w * 4];
        let cy = y * SCREEN.1 / h;
        for (x, px) in row.chunks_exact(4).enumerate() {
            let c = &mut cells[cy * SCREEN.0 + x * SCREEN.0 / w];
            c[0] += u32::from(px[2]);
            c[1] += u32::from(px[1]);
            c[2] += u32::from(px[0]);
            c[3] += 1;
        }
    }
}

/// The columns and rows of the grid that hold the picture. A film's black bars (dark on both
/// sides, top and bottom or left and right, around a picture at least half the screen) are left
/// out, so the lights show the picture; anything else keeps the whole grid.
fn picture(cells: &[[u32; 4]; CELLS]) -> (Range<usize>, Range<usize>) {
    let lit = |x: usize, y: usize| {
        let c = &cells[y * SCREEN.0 + x];
        c[..3].iter().any(|v| v / c[3].max(1) > 24)
    };
    let span = |n: usize, any: &dyn Fn(usize) -> bool| match (
        (0..n).find(|&i| any(i)),
        (0..n).rfind(|&i| any(i)),
    ) {
        (Some(a), Some(b)) if a > 0 && b < n - 1 && (b + 1 - a) * 2 >= n => a..b + 1,
        _ => 0..n,
    };
    let cols = span(SCREEN.0, &|x| (0..SCREEN.1).any(|y| lit(x, y)));
    let rows = span(SCREEN.1, &|y| (0..SCREEN.0).any(|x| lit(x, y)));
    (cols, rows)
}

/// Moves the shown grid halfway to the new one (its picture stretched over the whole grid), so a
/// cut on screen fades over a few frames instead of flashing the desk. Returns whether anything
/// moved (false once it arrived).
fn ease(cells: &[[u32; 4]; CELLS], shown: &mut [[u8; 3]; CELLS]) -> bool {
    let (cols, rows) = picture(cells);
    let mut moved = false;
    for (i, s) in shown.iter_mut().enumerate() {
        let (x, y) = (i % SCREEN.0, i / SCREEN.0);
        let c = &cells[(rows.start + y * rows.len() / SCREEN.1) * SCREEN.0
            + cols.start
            + x * cols.len() / SCREEN.0];
        let n = c[3].max(1);
        for i in 0..3 {
            let (from, to) = (u16::from(s[i]), (c[i] / n) as u16);
            // rounded towards the target, so it always arrives
            let next = if from < to {
                (from + to).div_ceil(2)
            } else {
                (from + to) / 2
            };
            moved |= next != from;
            s[i] = next as u8;
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_averages_each_cell_and_eases_towards_it() {
        // a 96 x 54 image: left half red, right half blue, padded rows as the GPU gives them
        let (w, h, pitch) = (96, 54, 96 * 4 + 16);
        let mut img = vec![0u8; pitch * h];
        for y in 0..h {
            for x in 0..w {
                let px = &mut img[y * pitch + x * 4..][..4];
                px.copy_from_slice(if x < w / 2 {
                    &[0, 0, 255, 255]
                } else {
                    &[255, 0, 0, 255]
                });
            }
        }
        let mut cells = [[0; 4]; CELLS];
        average(&img, pitch, w, h, &mut cells);
        assert!(cells.iter().all(|c| c[3] == 4), "two by two pixels a cell");
        let mut shown = [[0; 3]; CELLS];
        for _ in 0..10 {
            ease(&cells, &mut shown);
        }
        assert_eq!(shown[0], [255, 0, 0]);
        assert_eq!(shown[CELLS - 1], [0, 0, 255]);
        assert!(!ease(&cells, &mut shown), "settled once it arrived");
        // one step off either way still arrives
        shown[0] = [254, 1, 1];
        assert!(ease(&cells, &mut shown));
        assert_eq!(shown[0], [255, 0, 0]);
    }

    #[test]
    fn black_bars_around_a_film_are_left_out() {
        // rows 0 to 3 and 23 to 26 black; red above blue between them
        let mut cells = [[0, 0, 0, 1]; CELLS];
        for y in 4..23 {
            for x in 0..SCREEN.0 {
                cells[y * SCREEN.0 + x] = if y < 13 {
                    [255, 0, 0, 1]
                } else {
                    [0, 0, 255, 1]
                };
            }
        }
        assert_eq!(picture(&cells), (0..SCREEN.0, 4..23));
        let mut shown = [[0; 3]; CELLS];
        for _ in 0..10 {
            ease(&cells, &mut shown);
        }
        assert_eq!(
            (shown[0], shown[CELLS - 1]),
            ([255, 0, 0], [0, 0, 255]),
            "top and bottom rows show the picture"
        );
        // dark only at the top (a night sky): the whole screen
        for x in 0..SCREEN.0 {
            cells[(SCREEN.1 - 1) * SCREEN.0 + x] = [0, 255, 0, 1];
        }
        assert_eq!(picture(&cells), (0..SCREEN.0, 0..SCREEN.1));
    }
}
