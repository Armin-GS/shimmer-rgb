//! Draws the app icon into `ui/icons/shimmer.png` (256 px) and `ui/icons/shimmer.ico` (16 to 256
//! px): `cargo run -p shimmer-ui --example make_icon`.

use std::f32::consts::TAU;

/// Straight RGBA of the icon at `size` px, 4 x 4 samples a pixel.
fn draw(size: u32) -> Vec<u8> {
    const S: u32 = 4;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let mut acc = [0.0f32; 4];
            for sy in 0..S {
                for sx in 0..S {
                    // -1..1 across the icon
                    let x = ((px * S + sx) as f32 + 0.5) / (size * S) as f32 * 2.0 - 1.0;
                    let y = ((py * S + sy) as f32 + 0.5) / (size * S) as f32 * 2.0 - 1.0;
                    let [r, g, b, a] = sample(x, y);
                    // premultiplied while summing
                    acc[0] += r * a;
                    acc[1] += g * a;
                    acc[2] += b * a;
                    acc[3] += a;
                }
            }
            let a = acc[3] / (S * S) as f32;
            let c = |v: f32| {
                if acc[3] > 0.0 {
                    (v / acc[3] * 255.0).round() as u8
                } else {
                    0
                }
            };
            out.extend([c(acc[0]), c(acc[1]), c(acc[2]), (a * 255.0).round() as u8]);
        }
    }
    out
}

/// Colour and coverage at (`x`, `y`) in -1..1.
fn sample(x: f32, y: f32) -> [f32; 4] {
    // rounded square, corner radius a fifth of the side
    let (qx, qy) = ((x.abs() - 0.6).max(0.0), (y.abs() - 0.6).max(0.0));
    if (qx * qx + qy * qy).sqrt() > 0.36 {
        return [0.0; 4];
    }
    let r = (x * x + y * y).sqrt();
    if !(0.36..=0.7).contains(&r) {
        return [0.08, 0.086, 0.098, 1.0];
    }
    // six equal segments clockwise from the top
    const RING: [u32; 6] = [0xE24B4A, 0xEF9F27, 0x97C459, 0x1D9E75, 0x378ADD, 0x7F77DD];
    let turn = (x.atan2(-y) / TAU).rem_euclid(1.0);
    let c = RING[(turn * 6.0) as usize % 6];
    let ch = |shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
    [ch(16), ch(8), ch(0), 1.0]
}

fn png(size: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut enc = png::Encoder::new(&mut bytes, size, size);
    enc.set_color(png::ColorType::Rgba);
    enc.write_header()
        .unwrap()
        .write_image_data(&draw(size))
        .unwrap();
    bytes
}

fn main() -> std::io::Result<()> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/icons");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("shimmer.png"), png(256))?;
    // ICO: a header, one 16-byte entry per size, then each size as a PNG
    let sizes = [16u32, 24, 32, 48, 64, 256];
    let images: Vec<Vec<u8>> = sizes.iter().map(|&s| png(s)).collect();
    let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (&s, img) in sizes.iter().zip(&images) {
        let side = if s == 256 { 0 } else { s as u8 }; // 0 stands for 256
        ico.extend([side, side, 0, 0, 1, 0, 32, 0]);
        ico.extend((img.len() as u32).to_le_bytes());
        ico.extend(offset.to_le_bytes());
        offset += img.len() as u32;
    }
    images.iter().for_each(|img| ico.extend(img));
    std::fs::write(dir.join("shimmer.ico"), ico)?;
    println!("{}", dir.display());
    Ok(())
}
