//! Plays every game event demo ("Try a game event") and saves frames of each, a fifth, half
//! and four fifths of the way through, in sheets of six events to `target/game-events/*.png`
//! (each sheet three frames wide, the first sheet of a game starting with its sample match),
//! and the same frames as a device with few LEDs shows them (`*-keys-*.png`): a grid of 22 by 6
//! keys, each lit by the point at its centre, with one LED at the canvas centre in the corner.
//! With `time`, prints how long a whole-canvas frame of each event takes instead.
//!
//! `cargo run --release -p shimmer-ui --example game_events -- [game name | time]`
use shimmer_api::{Kind, demo, sample_when_idle};
use shimmer_canvas::{Canvas, HEIGHT, WIDTH};
use std::time::{Duration, Instant};

fn save(name: &str, frames: &[Vec<[u8; 3]>], cols: usize) {
    let rows = frames.len().div_ceil(cols);
    let (w, h) = (cols * (WIDTH + 4), rows * (HEIGHT + 4));
    let mut img = vec![40u8; w * h * 3];
    for (n, f) in frames.iter().enumerate() {
        let (ox, oy) = ((n % cols) * (WIDTH + 4), (n / cols) * (HEIGHT + 4));
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let at = ((oy + y) * w + ox + x) * 3;
                img[at..at + 3].copy_from_slice(&f[y * WIDTH + x]);
            }
        }
    }
    std::fs::create_dir_all("target/game-events").unwrap();
    let file = std::fs::File::create(format!("target/game-events/{name}.png")).unwrap();
    let mut enc = png::Encoder::new(file, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.write_header().unwrap().write_image_data(&img).unwrap();
}

/// `frame` as a grid of 22 by 6 keys sees it, each key the colour at its centre, with a
/// swatch in the top left corner of what one LED at the canvas centre shows.
fn keys(frame: &[[u8; 3]]) -> Vec<[u8; 3]> {
    const COLS: usize = 22;
    const ROWS: usize = 6;
    let (kw, kh) = (WIDTH / COLS, HEIGHT / ROWS);
    let one = frame[HEIGHT / 2 * WIDTH + WIDTH / 2];
    (0..WIDTH * HEIGHT)
        .map(|i| {
            let (x, y) = (i % WIDTH, i / WIDTH);
            if x < 44 && y < 44 {
                return if x < 4 || y < 4 || x >= 40 || y >= 40 {
                    [90; 3]
                } else {
                    one
                };
            }
            let (cx, cy) = ((x / kw).min(COLS - 1), (y / kh).min(ROWS - 1));
            if x % kw < 2 || y % kh < 2 {
                return [20; 3];
            }
            frame[(cy * kh + kh / 2) * WIDTH + cx * kw + kw / 2]
        })
        .collect()
}

fn main() {
    let only: Option<String> = std::env::args().nth(1);
    if only.as_deref() == Some("time") {
        let mut c = Canvas::default();
        for kind in [
            Kind::Dota2,
            Kind::CounterStrike,
            Kind::League,
            Kind::Forza,
            Kind::RocketLeague,
            Kind::FlightSim,
        ] {
            let e = kind.defaults();
            for (i, &(name, _)) in kind.events().iter().enumerate() {
                demo(kind, Some(i as u8));
                let t0 = Instant::now();
                for f in 0..50 {
                    e.render(f64::from(f) / 50.0, &mut c);
                }
                println!(
                    "{:>7.3} ms  {} {name}",
                    t0.elapsed().as_secs_f64() * 1000.0 / 50.0,
                    kind.name()
                );
            }
            demo(kind, None);
        }
        return;
    }
    sample_when_idle(true);
    let start = Instant::now();
    let mut c = Canvas::default();
    for kind in [
        Kind::Dota2,
        Kind::CounterStrike,
        Kind::League,
        Kind::Forza,
        Kind::RocketLeague,
        Kind::FlightSim,
    ] {
        if only.as_deref().is_some_and(|o| o != kind.name()) {
            continue;
        }
        let e = kind.defaults();
        let mut frames = vec![];
        e.render(start.elapsed().as_secs_f64(), &mut c);
        frames.push(c.px.to_vec());
        for (i, &(name, length)) in kind.events().iter().enumerate() {
            demo(kind, Some(i as u8));
            let began = Instant::now();
            for at in [0.2, 0.5, 0.8] {
                // drawn at 50 frames a second, as the devices are, so glides see every step
                while began.elapsed() < Duration::from_secs_f32(length * at) {
                    e.render(start.elapsed().as_secs_f64(), &mut c);
                    std::thread::sleep(Duration::from_millis(20));
                }
                frames.push(c.px.to_vec());
            }
            println!("{} {i}: {name}", kind.name());
        }
        demo(kind, None);
        let sparse: Vec<_> = frames.iter().map(|f| keys(f)).collect();
        for (n, (chunk, few)) in frames.chunks(18).zip(sparse.chunks(18)).enumerate() {
            let name = kind.name().replace(' ', "");
            save(&format!("{name}-{n}"), chunk, 3);
            save(&format!("{name}-keys-{n}"), few, 3);
        }
    }
}
