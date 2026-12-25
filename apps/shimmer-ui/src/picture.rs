//! Makes a picture or an animated GIF into one of the user's effects: a folder with its frames,
//! scaled to the canvas, and a player for them (`shimmer_api::picture_module`).

use image::codecs::gif::GifDecoder;
use image::imageops::FilterType::Triangle;
use image::{AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageReader, Limits, RgbaImage};
use shimmer_api::{PICTURE, PICTURE_FRAMES};
use shimmer_canvas::Rgb;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

/// The file types read, as the file dialog takes them.
pub const FILES: (&str, &str) = ("Pictures", "png;*.jpg;*.jpeg;*.gif;*.bmp");
/// A longer animation shows its first so many frames.
const MOST_READ: usize = 3000;

fn limits() -> Limits {
    let mut l = Limits::default();
    l.max_image_width = Some(16_384);
    l.max_image_height = Some(16_384);
    l.max_alloc = Some(1 << 30);
    l
}

/// The picture filling the canvas, its sides cut where its shape differs; see-through is black.
fn scaled(mut p: RgbaImage) -> Vec<Rgb> {
    for px in p.pixels_mut() {
        let a = u16::from(px[3]);
        px.0 = [px[0], px[1], px[2], 255].map(|v| (u16::from(v) * a / 255) as u8);
        px[3] = 255;
    }
    let (w, h) = (PICTURE.0 as u32, PICTURE.1 as u32);
    let p = DynamicImage::from(p).resize_to_fill(w, h, Triangle);
    p.to_rgb8().pixels().map(|p| p.0).collect()
}

fn gif_frames(path: &Path) -> image::ImageResult<impl Iterator<Item = Frame>> {
    let mut d = GifDecoder::new(BufReader::new(File::open(path)?))?;
    d.set_limits(limits())?;
    Ok(d.into_frames().take(MOST_READ).map_while(Result::ok))
}

/// How long a frame shows, in ms; players take a delay too short to be meant as a tenth of a second.
fn delay(f: &Frame) -> u32 {
    let (n, d) = f.delay().numer_denom_ms();
    match n / d.max(1) {
        0..=10 => 100,
        ms => ms,
    }
}

/// The frames of the picture at `path`, at most `PICTURE_FRAMES` spread evenly over its time, and
/// how many seconds they last.
fn read(path: &Path) -> image::ImageResult<(Vec<Vec<Rgb>>, f32)> {
    let mut reader = ImageReader::open(path)?.with_guessed_format()?;
    if reader.format() != Some(image::ImageFormat::Gif) {
        reader.limits(limits());
        let mut d = reader.into_decoder()?;
        let turned = d.orientation()?;
        let mut p = DynamicImage::from_decoder(d)?;
        p.apply_orientation(turned);
        return Ok((vec![scaled(p.into_rgba8())], 1.0));
    }
    let delays: Vec<u32> = gif_frames(path)?.map(|f| delay(&f)).collect();
    let whole: u32 = delays.iter().sum();
    let shortest = delays.iter().copied().min().unwrap_or(100);
    let count = (whole / shortest).clamp(1, PICTURE_FRAMES as u32);
    let mut frames: Vec<Vec<Rgb>> = Vec::new();
    let mut ends = 0;
    for f in gif_frames(path)? {
        ends += delay(&f);
        // every shown moment that falls within this frame
        let moment = |n: usize| n as u32 * whole / count;
        if frames.len() < count as usize && moment(frames.len()) < ends {
            let p = scaled(f.into_buffer());
            while frames.len() < count as usize && moment(frames.len()) < ends {
                frames.push(p.clone());
            }
        }
    }
    if frames.is_empty() {
        // no frame could be read: say why
        GifDecoder::new(BufReader::new(File::open(path)?))?
            .into_frames()
            .next()
            .transpose()?;
    }
    Ok((frames, whole as f32 / 1000.0))
}

/// Adds the picture at `path` to the effects folder `dir` under its own name; returns its folder.
pub fn add(path: &Path, dir: &Path) -> Result<PathBuf, String> {
    let (frames, seconds) = read(path).map_err(|e| e.to_string())?;
    if frames.is_empty() {
        return Err("It has no picture in it.".into());
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name: String = stem
        .chars()
        .filter(|c| !c.is_control() && !"\"\\".contains(*c))
        .take(40)
        .collect();
    let name = match name.trim_matches([' ', '.']) {
        "" => "Picture",
        n => n,
    };
    let (name, folder) = (1..)
        .map(|n| match n {
            1 => name.to_string(),
            n => format!("{name} ({n})"),
        })
        .map(|n| (n.clone(), dir.join(n)))
        .find(|(_, f)| !f.exists())
        .expect("some number is free");
    let mut toml = format!("name = \"{name}\"\n");
    if frames.len() > 1 {
        toml += "\n[[setting]]\nkind = \"number\"\nlabel = \"Speed\"\nmin = 0\nmax = 200\ndefault = 100\nunit = \"%\"\n";
    }
    // made beside the folder and moved in whole, so no half-written effect is ever loaded
    let new = dir.with_file_name("effects-new");
    let made = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::create_dir_all(&new))
        .and_then(|()| {
            let module = shimmer_api::picture_module(&frames, seconds);
            std::fs::write(new.join("effect.wasm"), module)
        })
        .and_then(|()| std::fs::write(new.join("effect.toml"), toml))
        .and_then(|()| std::fs::rename(&new, &folder));
    made.map(|()| folder).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Rgba};

    #[test]
    fn a_picture_and_an_animation_become_effects() {
        let root = std::env::temp_dir().join(format!("shimmer-picture-{}", std::process::id()));
        let dir = root.join("effects");
        std::fs::create_dir_all(&root).unwrap();
        let gif = root.join("two \"colours\"..gif");
        let gif = gif.with_file_name(gif.file_name().unwrap().to_string_lossy().replace('"', "'"));
        let frame = |c: [u8; 4], ms| {
            let delay = Delay::from_numer_denom_ms(ms, 1);
            Frame::from_parts(RgbaImage::from_pixel(64, 64, Rgba(c)), 0, 0, delay)
        };
        // red for 300 ms, then blue for 100
        let all = [frame([255, 0, 0, 255], 300), frame([0, 0, 255, 255], 100)];
        GifEncoder::new(File::create(&gif).unwrap())
            .encode_frames(all)
            .unwrap();
        let (frames, seconds) = read(&gif).unwrap();
        assert_eq!((frames.len(), seconds), (4, 0.4));
        let shown: Vec<bool> = frames.iter().map(|f| f[0][0] > 200).collect();
        assert_eq!(shown, [true, true, true, false]);

        // half see-through white is grey
        let png = root.join("half.png");
        RgbaImage::from_pixel(300, 20, Rgba([255, 255, 255, 128]))
            .save(&png)
            .unwrap();
        let (still, _) = read(&png).unwrap();
        assert_eq!((still.len(), still[0].len()), (1, PICTURE.0 * PICTURE.1));
        assert_eq!(still[0][500], [128; 3]);

        let made = add(&gif, &dir).unwrap();
        assert_eq!(made.file_name().unwrap(), "two 'colours'");
        assert!(add(&gif, &dir).unwrap().ends_with("two 'colours' (2)"));
        add(&png, &dir).unwrap();
        assert_eq!(shimmer_api::load_user_effects(&dir), Some(vec![]));
        assert!(!root.join("effects-new").exists());

        let broken = root.join("broken.gif");
        std::fs::write(&broken, b"GIF89a, not really").unwrap();
        assert!(add(&broken, &dir).is_err());
        std::fs::write(root.join("text.png"), b"hello").unwrap();
        assert!(add(&root.join("text.png"), &dir).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
