//! Soft waves of one colour over a background, moving across or down the canvas.
//!
//! An effect is a WebAssembly module that imports nothing and exports `memory`, `pixels`, `frame`
//! and `set` (`docs/effects-sdk.md`). The canvas is 320 by 200 pixels, three bytes each (red,
//! green, blue), row by row.

const WIDTH: usize = 320;
const HEIGHT: usize = 200;

// zeroed, so it takes no room in the module file
static mut PIXELS: [u8; WIDTH * HEIGHT * 3] = [0; WIDTH * HEIGHT * 3];

struct State {
    speed: f32,
    down: bool,
    colour: [f32; 3],
    background: [f32; 3],
}

static mut STATE: State = State {
    speed: 40.0,
    down: false,
    colour: [34.0, 211.0, 238.0],
    background: [10.0, 6.0, 30.0],
};

// The effect runs on one thread and the host calls one export at a time.
fn state() -> &'static mut State {
    unsafe { &mut *&raw mut STATE }
}

fn buffer() -> &'static mut [u8; WIDTH * HEIGHT * 3] {
    unsafe { &mut *&raw mut PIXELS }
}

/// The address of the frame buffer.
#[unsafe(no_mangle)]
pub extern "C" fn pixels() -> i32 {
    buffer().as_ptr() as i32
}

/// Sets setting `index` (its place in `effect.toml`) to `value`.
#[unsafe(no_mangle)]
pub extern "C" fn set(index: i32, value: f32) {
    let s = state();
    let rgb = |v: f32| {
        let v = v as u32;
        [(v >> 16) & 255, (v >> 8) & 255, v & 255].map(|c| c as f32)
    };
    match index {
        0 => s.speed = value,
        1 => s.down = value >= 1.0,
        2 => s.colour = rgb(value),
        3 => s.background = rgb(value),
        _ => {}
    }
}

/// Draws the frame at `t` seconds.
#[unsafe(no_mangle)]
pub extern "C" fn frame(t: f32) {
    let (s, pixels) = (state(), buffer());
    let shift = t * s.speed / 100.0 * 2.0;
    // the brightness of one row or column, shared by the rest
    let length = if s.down { HEIGHT } else { WIDTH };
    let mut wave = [0.0f32; WIDTH];
    for (i, w) in wave[..length].iter_mut().enumerate() {
        let x = i as f32 / length as f32 * 3.0 - shift;
        let v = 0.5 + 0.5 * (x * core::f32::consts::TAU).sin();
        *w = v * v; // narrower crests, softer troughs
    }
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let v = wave[if s.down { y } else { x }];
            let at = (y * WIDTH + x) * 3;
            for ch in 0..3 {
                let c = s.background[ch] + (s.colour[ch] - s.background[ch]) * v;
                pixels[at + ch] = c as u8;
            }
        }
    }
}
