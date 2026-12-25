//! A picture or an animation made into a user effect: a small module that only shows its frames
//! (`picture.wat`, compiled to `picture.wasm`) with the pixels as its data. Whoever reads the image
//! file makes it; what draws it later sees nothing but pixels, inside the sandbox.

use crate::Rgb;

/// The size of a frame; each pixel covers two by two of the canvas.
pub const PICTURE: (usize, usize) = (160, 100);
/// Frames kept at most.
pub const PICTURE_FRAMES: usize = 60;

const PLAYER: &[u8] = include_bytes!("picture.wasm");
/// Where the player reads its frames.
const FRAMES_AT: u32 = 193_024;

/// A number as WebAssembly writes it: seven bits a byte, the lowest first.
fn number(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// Bytes `data` for memory at `at`, as a segment of the data section.
fn segment(out: &mut Vec<u8>, at: u32, data: &[u8]) {
    out.extend([0, 0x41]); // memory 0, i32.const
    let mut at = at as i32;
    loop {
        let low = (at & 0x7F) as u8;
        at >>= 7;
        let last = at == 0 && low & 0x40 == 0;
        out.push(if last { low } else { low | 0x80 });
        if last {
            break;
        }
    }
    out.push(0x0B); // end
    number(out, data.len() as u32);
    out.extend(data);
}

/// The module showing `frames` (each `PICTURE` pixels, row by row; the first `PICTURE_FRAMES`),
/// going round once in `seconds`.
pub fn picture_module(frames: &[Vec<Rgb>], seconds: f32) -> Vec<u8> {
    let frames = &frames[..frames.len().min(PICTURE_FRAMES)];
    let rate = frames.len() as f32 / seconds.max(0.02);
    let mut pixels = Vec::with_capacity(frames.len() * PICTURE.0 * PICTURE.1 * 3);
    for f in frames {
        let shown = f.iter().copied().chain(std::iter::repeat([0; 3]));
        pixels.extend(shown.take(PICTURE.0 * PICTURE.1).flatten());
    }
    let mut head = (frames.len().max(1) as u32).to_le_bytes().to_vec();
    head.extend(rate.to_le_bytes());
    let mut section = Vec::with_capacity(pixels.len() + 32);
    number(&mut section, 2);
    segment(&mut section, 0, &head);
    segment(&mut section, FRAMES_AT, &pixels);
    let mut module = PLAYER.to_vec();
    module.push(11); // the data section, last in a module
    number(&mut module, section.len() as u32);
    module.extend(section);
    module
}

#[cfg(test)]
mod tests {
    use super::*;
    use shimmer_canvas::{Canvas, HEIGHT, WIDTH};
    use shimmer_effect_host::Host;

    #[test]
    fn the_player_is_its_source_compiled() {
        let made = wat::parse_str(include_str!("picture.wat")).unwrap();
        if std::env::var_os("SHIMMER_WRITE").is_some() {
            std::fs::write("src/picture.wasm", &made).unwrap();
        }
        assert!(made == PLAYER, "run this test with SHIMMER_WRITE set");
    }

    #[test]
    fn a_picture_shows_its_frames_in_turn_and_whole() {
        let (w, h) = PICTURE;
        let frame = |n: usize| -> Vec<Rgb> {
            (0..w * h)
                .map(|i| [n as u8, (i % w) as u8, (i / w) as u8])
                .collect()
        };
        let all: Vec<_> = (0..PICTURE_FRAMES + 5).map(frame).collect();
        let host = Host::new().unwrap();
        let mut c = Canvas::default();
        let mut e = host.load(&picture_module(&all, 6.0)).unwrap();
        for (t, n) in [(0.0, 0), (0.55, 5), (5.95, 59), (6.05, 0)] {
            e.render(t, &[], &mut c).unwrap();
            let right = (0..WIDTH * HEIGHT).all(|i| {
                let (x, y) = (i % WIDTH / 2, i / WIDTH / 2);
                c.px[i] == [n, x as u8, y as u8]
            });
            assert!(right, "at {t} s");
        }
        e.set(0, 0.0); // stopped
        e.render(3.0, &[], &mut c).unwrap();
        assert_eq!((c.px[0], e.recycled()), ([0, 0, 0], 0));
        let mut still = host.load(&picture_module(&[frame(9)], 0.0)).unwrap();
        still.render(100.0, &[], &mut c).unwrap();
        assert_eq!(c.px[WIDTH * HEIGHT - 1], [9, 159, 99]);
    }
}
