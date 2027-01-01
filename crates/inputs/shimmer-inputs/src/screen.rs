//! Captures the chosen display, else the main one (Desktop Duplication), averaged into the screen
//! grid (`shimmer_effects::SCREEN`). The GPU shrinks each new frame through its mip chain before it
//! is read. An HDR picture is read as light: SDR white is full, and brighter colours keep their hue
//! at full. Needs a per-monitor DPI aware process (`shimmer_platform::dpi_aware`).

use shimmer_effects::{SCREEN, from_light, set_screen, to_light};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{E_NOTIMPL, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11ShaderResourceView,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTPUT_DESC,
    IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput1, IDXGIOutput5,
};
use windows::core::Interface;

static LEASE: crate::Lease = crate::Lease::new(crate::SCREEN);

/// The longest wait for a new frame, in ms; the lease is checked at least this often.
const WAIT_MS: u32 = 100;
/// The shortest time between two frames read.
const GAP: Duration = Duration::from_millis(33);
/// Time between readings of an HDR display's SDR white level.
const WHITE: Duration = Duration::from_secs(5);
pub(crate) const CELLS: usize = SCREEN.0 * SCREEN.1;

/// Keeps the capture running for about a second, starting it if needed.
pub fn want() {
    LEASE.want("screen", || {
        crate::serve("The screen for the Screen effect", &LEASE, capture, || {
            set_screen(&[[0; 3]; CELLS])
        })
    });
}

/// The chosen display's device name; empty for the main one.
static CHOSEN: Mutex<String> = Mutex::new(String::new());

/// Chooses the display by device name; empty or not connected: the main display.
pub fn choose(name: &str) {
    name.clone_into(&mut CHOSEN.lock().unwrap());
}

/// The displays on the desktop, as (device name, label with number and size).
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

/// Every output on the desktop with its adapter and description.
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

/// An output's device name (`\\.\DISPLAY<n>`).
fn name(d: &DXGI_OUTPUT_DESC) -> String {
    String::from_utf16_lossy(
        &d.DeviceName[..d
            .DeviceName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(d.DeviceName.len())],
    )
}

/// Captures until nothing asks for it or the choice changes. Fails when the duplication is lost
/// (a mode or display change, the lock screen); the caller restarts it.
fn capture() -> windows::core::Result<()> {
    #[cfg(feature = "sim")]
    return crate::sim::screen(&LEASE);
    // SAFETY: plain D3D11 and DXGI calls on this thread's objects; the mapped pointer is read only
    // between Map and Unmap, within RowPitch * height bytes
    unsafe {
        // the chosen display, else the main one (at the desktop's origin), else the first; the
        // device must be made on the adapter that drives it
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
            .map(|(a, o, d)| (a.clone(), (o.clone(), name(d))))
            .ok_or_else(windows::core::Error::empty)?;
        let (output, on) = output;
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
        // DuplicateOutput1 gives an HDR picture as half floats; DuplicateOutput always gives 8-bit
        // colour, cut off at 80 nits
        let dup = match output.cast::<IDXGIOutput5>() {
            Ok(o) => o.DuplicateOutput1(
                &device,
                0,
                &[DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT],
            )?,
            Err(_) => output.cast::<IDXGIOutput1>()?.DuplicateOutput(&device)?,
        };
        // shortcut: textures take the mode's size; a frame of another size (portrait) is an error
        let mode = dup.GetDesc().ModeDesc;
        let (w, h) = (mode.Width, mode.Height);
        // the smallest mip level with at least two pixels per cell each way
        let level = (1..16)
            .take_while(|k| (w >> k) as usize >= SCREEN.0 * 2 && (h >> k) as usize >= SCREEN.1 * 2)
            .count() as u32;
        let (lw, lh) = (w >> level, h >> level);
        let texture = |format,
                       width,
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
                Format: format,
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
        // the mip chain, its view, and the small copy the processor reads
        type Shrink = (ID3D11Texture2D, ID3D11ShaderResourceView, ID3D11Texture2D);
        let shrink = |format| -> windows::core::Result<Shrink> {
            let mips = texture(
                format,
                w,
                h,
                level + 1,
                D3D11_USAGE_DEFAULT,
                D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0,
                0,
                D3D11_RESOURCE_MISC_GENERATE_MIPS.0,
            )?;
            let small = texture(
                format,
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
            Ok((mips, view.ok_or_else(windows::core::Error::empty)?, small))
        };
        // remade when the frame format changes
        let mut made: Option<(DXGI_FORMAT, Shrink)> = None;
        let (mut white, mut white_read) = (shimmer_platform::sdr_white(&on), Instant::now());
        let (mut cells, mut shown) = ([[0u32; 4]; CELLS], [[0u8; 3]; CELLS]);
        let (mut asked, mut settled) = (Instant::now(), true);
        let mut film = Film::new(asked);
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
                    // no new frame: keep easing towards the last one
                    if !settled {
                        settled = !film.ease(&cells, &mut shown, Instant::now());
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
            let hdr = frame.ok_or_else(windows::core::Error::empty).and_then(|f| f.cast::<ID3D11Texture2D>()).and_then(|desktop| {
                // a copy between textures of another format or size silently does nothing
                let mut d = D3D11_TEXTURE2D_DESC::default();
                desktop.GetDesc(&mut d);
                let hdr = d.Format == DXGI_FORMAT_R16G16B16A16_FLOAT;
                if !(hdr || d.Format == DXGI_FORMAT_B8G8R8A8_UNORM) || (d.Width, d.Height) != (w, h) {
                    return Err(windows::core::Error::new(E_NOTIMPL, "this display sends its picture in a form the Screen effect does not read (turned to portrait)"));
                }
                if made.as_ref().is_none_or(|(f, _)| *f != d.Format) {
                    // the sRGB format makes the GPU average light, not values
                    let format = if hdr { d.Format } else { DXGI_FORMAT_B8G8R8A8_UNORM_SRGB };
                    made = Some((d.Format, shrink(format)?));
                }
                if let Some((_, (mips, ..))) = &made {
                    context.CopySubresourceRegion(mips, 0, 0, 0, 0, &desktop, 0, None);
                }
                Ok(hdr)
            });
            dup.ReleaseFrame()?;
            let hdr = hdr?;
            let Some((_, (mips, view, small))) = &made else {
                continue;
            };
            context.GenerateMips(view);
            context.CopySubresourceRegion(small, 0, 0, 0, 0, mips, level, None);
            if hdr && white_read.elapsed() > WHITE {
                (white, white_read) = (shimmer_platform::sdr_white(&on), Instant::now());
            }
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(small, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let bytes = std::slice::from_raw_parts(
                mapped.pData as *const u8,
                mapped.RowPitch as usize * lh as usize,
            );
            let (pitch, size) = (mapped.RowPitch as usize, (lw as usize, lh as usize));
            if hdr {
                average(bytes, pitch, size, &mut cells, |px| light_hdr(px, white));
            } else {
                average(bytes, pitch, size, &mut cells, light);
            }
            context.Unmap(small, 0);
            settled = !film.ease(&cells, &mut shown, Instant::now());
            set_screen(&shown);
            std::thread::sleep(GAP);
        }
        set_screen(&[[0; 3]; CELLS]);
        Ok(())
    }
}

/// The light of an 8-bit pixel (blue, green, red, unused).
fn light(px: &[u8; 4]) -> [f32; 3] {
    [px[2], px[1], px[0]].map(to_light)
}

/// The light of an HDR pixel (RGBA half floats, 1 is 80 nits), 1 for SDR white, which is `white`
/// times 80 nits. Negative parts (colours outside BT.709) are 0.
fn light_hdr(px: &[u8; 8], white: f32) -> [f32; 3] {
    std::array::from_fn(|k| (half(u16::from_le_bytes([px[2 * k], px[2 * k + 1]])) / white).max(0.0))
}

/// The value of a half float; 0 for infinity and NaN.
fn half(v: u16) -> f32 {
    let (exponent, part) = (i32::from(v >> 10 & 31), f32::from(v & 1023) / 1024.0);
    let size = match exponent {
        0 => part * 2f32.powi(-14),
        31 => 0.0,
        e => (1.0 + part) * 2f32.powi(e - 15),
    };
    if v >> 15 == 0 { size } else { -size }
}

/// Averages an image (`pitch` bytes a row, `size` in pixels, `N` bytes a pixel) into the grid by
/// the light of its pixels. Each cell is red, green, blue and a count of 1.
fn average<const N: usize>(
    image: &[u8],
    pitch: usize,
    size: (usize, usize),
    cells: &mut Cells,
    light: impl Fn(&[u8; N]) -> [f32; 3],
) {
    average_at(size, cells, |x, y| {
        light(image[y * pitch + x * N..].first_chunk().unwrap())
    });
}

/// Averages an image of size (w, h) into the grid by the light `light` gives for pixel (x, y).
pub(crate) fn average_at(
    (w, h): (usize, usize),
    cells: &mut Cells,
    light: impl Fn(usize, usize) -> [f32; 3],
) {
    let mut sums = [[0.0f32; 4]; CELLS];
    for y in 0..h {
        let cy = y * SCREEN.1 / h;
        for x in 0..w {
            let sum = &mut sums[cy * SCREEN.0 + x * SCREEN.0 / w];
            let [r, g, b] = light(x, y);
            for (s, v) in sum.iter_mut().zip([r, g, b, 1.0]) {
                *s += v;
            }
        }
    }
    for (cell, [r, g, b, n]) in cells.iter_mut().zip(sums) {
        // over white: scaled to full, keeping the hue
        let full = r.max(g).max(b).max(n).max(1.0);
        let [r, g, b] = [r, g, b].map(|v| from_light(v / full).into());
        *cell = [r, g, b, 1];
    }
}

// ─── Film bars ────────────────────────────────────────────────────
/// The highest value of any colour in a black cell.
const BLACK: u32 = 12;
/// How long bars stand before they are cut off, how long a picture fills them before they are
/// taken back in, and how long the area glides.
const ENTER: Duration = Duration::from_millis(1000);
const LEAVE: Duration = Duration::from_millis(200);
const GLIDE: Duration = Duration::from_millis(500);
/// The share of the bars' cells that must stay black; subtitles and controls may cover the rest.
const STAY: f32 = 0.6;

/// The picture's part of the grid: left, right, top and bottom, in cells; ends exclusive.
type Area = [usize; 4];
const WHOLE: Area = [0, SCREEN.0, 0, SCREEN.1];

pub(crate) type Cells = [[u32; 4]; CELLS];

fn black(c: &[u32; 4]) -> bool {
    c[..3].iter().all(|v| v / c[3].max(1) <= BLACK)
}

/// The area inside even black bars on both sides of an axis, at least half the axis; the whole
/// grid without bars, None when all is black.
fn inside_bars(cells: &Cells) -> Option<Area> {
    let at = |x: usize, y: usize| black(&cells[y * SCREEN.0 + x]);
    // a bar is black in its outer quarters; subtitles may cover its middle half
    let bar = |n: usize, at: &dyn Fn(usize) -> bool| (0..n / 4).chain(n - n / 4..n).all(at);
    let span = |n: usize, bar: &dyn Fn(usize) -> bool| {
        let (a, b) = ((0..n).find(|&i| !bar(i))?, (0..n).rfind(|&i| !bar(i))? + 1);
        let even = a > 0 && b < n && a.abs_diff(n - b) <= 1 && (b - a) * 2 >= n;
        Some(if even { (a, b) } else { (0, n) })
    };
    let (top, bottom) = span(SCREEN.1, &|y| bar(SCREEN.0, &|x| at(x, y)))?;
    let (left, right) = span(SCREEN.0, &|x| bar(SCREEN.1, &|y| at(x, y)))?;
    Some([left, right, top, bottom])
}

/// Tracks black bars and the area inside them, gliding between areas.
pub(crate) struct Film {
    /// The area a glide started from, the one it goes to, and its start.
    from: [f32; 4],
    to: Area,
    began: Instant,
    /// A different area seen, and since when.
    seen: Option<(Area, Instant)>,
}

impl Film {
    pub fn new(now: Instant) -> Self {
        Self {
            from: WHOLE.map(|v| v as f32),
            to: WHOLE,
            began: now - GLIDE,
            seen: None,
        }
    }

    /// The area at `now`, eased in and out.
    fn area(&self, now: Instant) -> [f32; 4] {
        let p = now.saturating_duration_since(self.began).as_secs_f32() / GLIDE.as_secs_f32();
        let p = p.clamp(0.0, 1.0);
        let p = p * p * (3.0 - 2.0 * p);
        std::array::from_fn(|i| self.from[i] + (self.to[i] as f32 - self.from[i]) * p)
    }

    /// Whether at least `STAY` of the cells outside the followed area are black.
    fn still_bars(&self, cells: &Cells) -> bool {
        let [left, right, top, bottom] = self.to;
        let out = (0..CELLS).filter(|i| {
            let (x, y) = (i % SCREEN.0, i / SCREEN.0);
            !(left..right).contains(&x) || !(top..bottom).contains(&y)
        });
        let (all, dark) = out.fold((0, 0), |(n, d), i| (n + 1, d + u32::from(black(&cells[i]))));
        all > 0 && dark as f32 >= all as f32 * STAY
    }

    /// Updates the followed area from `cells`; whether a glide or a change is under way.
    fn look(&mut self, cells: &Cells, now: Instant) -> bool {
        let gliding = now.saturating_duration_since(self.began) < GLIDE;
        // an all black grid tells nothing
        let Some(area) = inside_bars(cells).filter(|a| *a != self.to) else {
            self.seen = None;
            return gliding;
        };
        let bars = self.still_bars(cells);
        // covered bars count as unchanged; an area inside the followed one is a real change
        let inner = area[0] >= self.to[0] && area[1] <= self.to[1];
        let inner = inner && area[2] >= self.to[2] && area[3] <= self.to[3];
        if bars && !inner {
            self.seen = None;
            return gliding;
        }
        let since = match self.seen {
            Some((a, since)) if a == area => since,
            // a picture over the bars may give a different area each frame; any counts
            Some((_, since)) if !inner => since,
            _ => now,
        };
        self.seen = Some((area, since));
        if now.saturating_duration_since(since) >= if inner { ENTER } else { LEAVE } {
            (self.from, self.to, self.began) = (self.area(now), area, now);
            self.seen = None;
        }
        true
    }

    /// Moves the shown grid halfway to the picture, the followed area stretched over the whole
    /// grid. Returns whether anything is still moving.
    pub fn ease(&mut self, cells: &Cells, shown: &mut [[u8; 3]; CELLS], now: Instant) -> bool {
        let mut moved = self.look(cells, now);
        let [left, right, top, bottom] = self.area(now);
        // the two cells around a point of the shown grid, and its share of the way between them
        let spot = |i: usize, n: usize, from: f32, to: f32| {
            let at = from + (i as f32 + 0.5) * (to - from) / n as f32 - 0.5;
            let at = at.clamp(from.ceil(), (to.floor() - 1.0).max(from.ceil()));
            (at as usize, (at as usize + 1).min(n - 1), at.fract())
        };
        for (i, s) in shown.iter_mut().enumerate() {
            let (x0, x1, fx) = spot(i % SCREEN.0, SCREEN.0, left, right);
            let (y0, y1, fy) = spot(i / SCREEN.0, SCREEN.1, top, bottom);
            for k in 0..3 {
                let cell = |x: usize, y: usize| {
                    let c = &cells[y * SCREEN.0 + x];
                    c[k] as f32 / c[3].max(1) as f32
                };
                let row = |y: usize| cell(x0, y) + (cell(x1, y) - cell(x0, y)) * fx;
                let to = (row(y0) + (row(y1) - row(y0)) * fy) as u16;
                let from = u16::from(s[k]);
                // rounded towards the target, so it always arrives
                let next = if from < to {
                    (from + to).div_ceil(2)
                } else {
                    (from + to) / 2
                };
                moved |= next != from;
                s[k] = next as u8;
            }
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_averages_each_cell_and_eases_towards_it() {
        // 96 x 54, left half red, right half blue, padded rows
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
        average(&img, pitch, (w, h), &mut cells, light);
        assert_eq!(cells[0], [255, 0, 0, 1]);
        assert_eq!(cells[CELLS - 1], [0, 0, 255, 1]);
        // white and black rows average to half the light
        let stripes: Vec<u8> = (0..w * h * 4)
            .map(|i| if i / (w * 4) % 2 == 0 { 255 } else { 0 })
            .collect();
        let mut half = [[0; 4]; CELLS];
        average(&stripes, w * 4, (w, h), &mut half, light);
        assert!(half.iter().all(|c| *c == [188, 188, 188, 1]));
        // white at 200 nits: left half white, right half a red five times as bright
        let one = |v: f32| -> [u8; 2] {
            let e = v.log2().floor();
            let part = ((v / e.exp2() - 1.0) * 1024.0) as u16;
            (((e as i32 + 15) as u16) << 10 | part).to_le_bytes()
        };
        let (full, over, dim) = (one(2.5), one(12.5), one(1.25));
        let hdr: Vec<u8> = (0..w * h)
            .flat_map(|i| match i % w {
                x if x < w / 2 => [full, full, full, full].concat(),
                _ => [over, dim, [0; 2], full].concat(),
            })
            .collect();
        let mut lit = [[0; 4]; CELLS];
        average(&hdr, w * 8, (w, h), &mut lit, |px| light_hdr(px, 2.5));
        assert_eq!(lit[0], [255, 255, 255, 1], "ordinary white is full");
        assert_eq!(lit[CELLS - 1], [255, 89, 0, 1], "brighter keeps its hue");
        assert_eq!(super::half(0xBC00), -1.0);
        let mut shown = [[0; 3]; CELLS];
        let now = Instant::now();
        let mut film = Film::new(now);
        for _ in 0..10 {
            film.ease(&cells, &mut shown, now);
        }
        assert_eq!(shown[0], [255, 0, 0]);
        assert_eq!(shown[CELLS - 1], [0, 0, 255]);
        assert!(
            !film.ease(&cells, &mut shown, now),
            "settled once it arrived"
        );
        // one step off either way still arrives
        shown[0] = [254, 1, 1];
        assert!(film.ease(&cells, &mut shown, now));
        assert_eq!(shown[0], [255, 0, 0]);
    }

    /// Red above blue, between black bars of `top` and `bottom` rows.
    fn film(top: usize, bottom: usize) -> Cells {
        std::array::from_fn(|i| match i / SCREEN.0 {
            y if y < top || y >= SCREEN.1 - bottom => [0, 0, 0, 1],
            y if y < SCREEN.1 / 2 => [255, 0, 0, 1],
            _ => [0, 0, 255, 1],
        })
    }

    /// Shows `cells` for `ms` at 30 frames a second from `now`; the area's largest step.
    fn run(f: &mut Film, cells: &Cells, now: &mut Instant, ms: u64) -> f32 {
        let (mut shown, mut most) = ([[0; 3]; CELLS], 0.0f32);
        for _ in 0..ms / 33 {
            let before = f.area(*now);
            *now += Duration::from_millis(33);
            f.ease(cells, &mut shown, *now);
            let after = f.area(*now);
            most = (0..4).fold(most, |m, i| m.max((after[i] - before[i]).abs()));
        }
        most
    }

    const FILM: [f32; 4] = [0.0, 48.0, 4.0, 23.0];
    const FULL: [f32; 4] = [0.0, 48.0, 0.0, 27.0];

    #[test]
    fn a_films_bars_glide_out_after_a_while_and_back_in_soon() {
        let mut now = Instant::now();
        let mut f = Film::new(now);
        run(&mut f, &film(4, 4), &mut now, 900);
        assert_eq!(f.area(now), FULL, "a dark scene may still end");
        let step = run(&mut f, &film(4, 4), &mut now, 700);
        assert!(step > 0.0 && step < 0.5, "smooth: {step} cells a frame");
        assert_eq!(f.area(now), FILM);
        let mut shown = [[0; 3]; CELLS];
        for _ in 0..10 {
            f.ease(&film(4, 4), &mut shown, now);
        }
        assert!(!f.ease(&film(4, 4), &mut shown, now), "settled");
        let ends = (shown[0], shown[CELLS - 1]);
        assert_eq!(ends, ([255, 0, 0], [0, 0, 255]), "no black at the edges");
        run(&mut f, &film(0, 0), &mut now, 300);
        assert!(f.area(now)[2] < 4.0, "on its way within 0.3 s");
        run(&mut f, &film(0, 0), &mut now, 500);
        assert_eq!(f.area(now), FULL);
    }

    #[test]
    fn subtitles_buttons_and_black_scenes_leave_the_bars_as_they_are() {
        let mut now = Instant::now();
        let mut f = Film::new(now);
        // subtitles in the lower bar
        let mut words = film(4, 4);
        (14..34).for_each(|x| words[24 * SCREEN.0 + x] = [90, 90, 90, 1]);
        run(&mut f, &words, &mut now, 1700);
        assert_eq!(f.area(now), FILM);
        // controls over the whole lower bar
        run(&mut f, &film(4, 0), &mut now, 200);
        let mut buttons = film(4, 4);
        (0..SCREEN.0).for_each(|x| buttons[24 * SCREEN.0 + x] = [60, 60, 60, 1]);
        (0..SCREEN.0).for_each(|x| buttons[25 * SCREEN.0 + x] = [30, 30, 30, 1]);
        run(&mut f, &buttons, &mut now, 3000);
        assert_eq!(f.area(now), FILM);
        run(&mut f, &[[0, 0, 0, 1]; CELLS], &mut now, 3000);
        assert_eq!(f.area(now), FILM, "black between two scenes");
        // narrower bars
        run(&mut f, &film(2, 2), &mut now, 800);
        assert_eq!(f.area(now), [0.0, 48.0, 2.0, 25.0]);
        // black at the top only is no bar
        let mut f = Film::new(now);
        run(&mut f, &film(6, 0), &mut now, 3000);
        assert_eq!(f.area(now), FULL);
        // bars at the sides
        let sides: Cells = std::array::from_fn(|i| match i % SCREEN.0 {
            6..42 => [200, 200, 0, 1],
            _ => [0, 0, 0, 1],
        });
        run(&mut f, &sides, &mut now, 1700);
        assert_eq!(f.area(now), [6.0, 42.0, 0.0, 27.0]);
    }
}
