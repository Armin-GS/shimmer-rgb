//! A test effect that keeps a block of memory every frame and never frees it, so the host restarts
//! it. A bar filling from the left shows how full its memory is, with a white flash after each
//! restart.

const WIDTH: usize = 320;
const HEIGHT: usize = 200;
/// Bytes in use at which an effect is restarted: three quarters of its limit
/// (`docs/effects-sdk.md`).
const LIMIT: f32 = 16.0 * 1024.0 * 1024.0 * 0.75;

// zeroed, so it takes no room in the module file
static mut PIXELS: [u8; WIDTH * HEIGHT * 3] = [0; WIDTH * HEIGHT * 3];
static mut KEPT_EACH: usize = 32 * 1024;
static mut KEPT: usize = 0;
static mut FRAMES: u32 = 0;

fn buffer() -> &'static mut [u8; WIDTH * HEIGHT * 3] {
    unsafe { &mut *&raw mut PIXELS }
}

#[unsafe(no_mangle)]
pub extern "C" fn pixels() -> i32 {
    buffer().as_ptr() as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn set(index: i32, value: f32) {
    if index == 0 {
        unsafe { KEPT_EACH = value.clamp(1.0, 256.0) as usize * 1024 };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn frame(_t: f32) {
    // written, so the memory is committed, and never freed
    let block = vec![1u8; unsafe { KEPT_EACH }];
    std::mem::forget(block);
    let (kept, frames) = unsafe {
        KEPT += KEPT_EACH;
        FRAMES += 1;
        (KEPT, FRAMES)
    };
    let full = (kept as f32 / LIMIT).min(1.0);
    let fill = (full * WIDTH as f32) as usize;
    // a flash fading over the first 15 frames
    let flash = (1.0 - frames as f32 / 15.0).max(0.0);
    let bar = [255.0, 190.0 * (1.0 - full), 0.0];
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let base = if x < fill { bar } else { [12.0, 8.0, 20.0] };
            let at = (y * WIDTH + x) * 3;
            for c in 0..3 {
                buffer()[at + c] = (base[c] + (255.0 - base[c]) * flash) as u8;
            }
        }
    }
}
