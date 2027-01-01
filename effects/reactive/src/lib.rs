//! The screen's colours as a dim backdrop, sixteen sound bars from bass to treble, and the player's
//! health along the top during a match. Reads the input block (`docs/effects-sdk.md`).

const WIDTH: usize = 320;
const HEIGHT: usize = 200;

// The input block's layout (`docs/effects-sdk.md`); numbers are little-endian f32.
const INPUT_BYTES: usize = 5048;
const BANDS_AT: usize = 4 * 4; // after loudness, bass, mid and treble
const GAMES_AT: usize = 80;
const GAME_BYTES: usize = 54 * 4;
const SCREEN_AT: usize = 1160;
const GRID: (usize, usize) = (48, 27);

// zeroed, so they take no room in the module file
static mut PIXELS: [u8; WIDTH * HEIGHT * 3] = [0; WIDTH * HEIGHT * 3];
static mut INPUT: [u8; INPUT_BYTES] = [0; INPUT_BYTES];

struct State {
    screen: f32,
    bars: [f32; 3],
    health_bar: bool,
}

static mut STATE: State = State {
    screen: 0.35,
    bars: [255.0, 40.0, 140.0],
    health_bar: true,
};

// The effect runs on one thread and the host calls one export at a time.
fn state() -> &'static mut State {
    unsafe { &mut *&raw mut STATE }
}

fn buffer() -> &'static mut [u8; WIDTH * HEIGHT * 3] {
    unsafe { &mut *&raw mut PIXELS }
}

fn input() -> &'static [u8; INPUT_BYTES] {
    unsafe { &*&raw const INPUT }
}

fn number(at: usize) -> f32 {
    let b = &input()[at..at + 4];
    f32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

#[unsafe(no_mangle)]
pub extern "C" fn pixels() -> i32 {
    buffer().as_ptr() as i32
}

/// The address where the host writes the input block before each frame.
#[unsafe(no_mangle)]
pub extern "C" fn inputs() -> i32 {
    input().as_ptr() as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn set(index: i32, value: f32) {
    let s = state();
    match index {
        0 => s.screen = value / 100.0,
        1 => {
            let v = value as u32;
            s.bars = [(v >> 16) & 255, (v >> 8) & 255, v & 255].map(|c| c as f32);
        }
        2 => s.health_bar = value < 1.0,
        _ => {}
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn frame(_t: f32) {
    let (s, pixels, input) = (state(), buffer(), input());
    // the first of Counter-Strike 2, Dota 2 and League of Legends with a match on and the player
    // alive
    let health = (0..3)
        .map(|g| GAMES_AT + g * GAME_BYTES)
        .find(|&at| number(at) > 0.5 && number(at + 4) > 0.0)
        .map(|at| number(at + 4));
    let mut bands = [0.0f32; WIDTH];
    for (x, b) in bands.iter_mut().enumerate() {
        *b = number(BANDS_AT + x * 16 / WIDTH * 4);
    }
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let cell = SCREEN_AT + (y * GRID.1 / HEIGHT * GRID.0 + x * GRID.0 / WIDTH) * 3;
            let mut rgb = [0, 1, 2].map(|c| f32::from(input[cell + c]) * s.screen);
            // a sound bar, brighter at the top
            let band = bands[x];
            let up = 1.0 - y as f32 / HEIGHT as f32;
            if up < band {
                let a = 0.4 + 0.6 * up / band;
                rgb = [0, 1, 2].map(|c| rgb[c] + (s.bars[c] - rgb[c]) * a);
            }
            // the health bar, from red to green
            if let Some(h) = health.filter(|_| s.health_bar && y < 12) {
                if (x as f32) < h * WIDTH as f32 {
                    rgb = [255.0 * (1.0 - h), 255.0 * h, 40.0];
                }
            }
            let at = (y * WIDTH + x) * 3;
            for c in 0..3 {
                pixels[at + c] = rgb[c] as u8;
            }
        }
    }
}
