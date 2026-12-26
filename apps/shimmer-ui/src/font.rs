//! The window's font: Windows' own, its line measurements corrected so that letters stand in the
//! middle of their line. As shipped they stand below it, so text centred in a button or a row
//! hangs lower than the icon or light beside it.

use slint::fontique_012::{fontique, shared_collection};

/// Loads the font under a name of its own and returns that name; `None` leaves the window with
/// the font as Windows has it.
pub fn centred() -> Option<&'static str> {
    const NAME: &str = "Shimmer Text";
    let fonts = std::path::Path::new(&std::env::var_os("SystemRoot")?).join("Fonts");
    // one file for every weight on Windows 11, one for each on Windows 10
    let files: &[&str] = if fonts.join("SegUIVar.ttf").exists() {
        &["SegUIVar.ttf"]
    } else {
        &["segoeuil.ttf", "segoeui.ttf", "seguisb.ttf", "segoeuib.ttf"]
    };
    for file in files {
        let mut font = std::fs::read(fonts.join(file)).ok()?;
        centre(&mut font)?;
        let name = fontique::FontInfoOverride {
            family_name: Some(NAME),
            ..Default::default()
        };
        shared_collection()
            .register_fonts(fontique::Blob::new(std::sync::Arc::new(font)), Some(name));
    }
    Some(NAME)
}

/// Moves the baseline in the line, whose height stays, so that the middle of the letters is the
/// middle of the line: near that of the capitals, a little towards that of the small letters.
fn centre(font: &mut [u8]) -> Option<()> {
    let number = |font: &[u8], at: usize| {
        Some(i32::from(i16::from_be_bytes(
            font.get(at..at + 2)?.try_into().ok()?,
        )))
    };
    let table = |font: &[u8], tag: &[u8; 4]| {
        let entry = font.get(12..)?.chunks_exact(16).find(|e| e[..4] == *tag)?;
        Some(u32::from_be_bytes(entry[8..12].try_into().ok()?) as usize)
    };
    let (hhea, os2) = (table(font, b"hhea")?, table(font, b"OS/2")?);
    let (up, down) = (number(font, hhea + 4)?, -number(font, hhea + 6)?);
    let (small, capital) = (number(font, os2 + 86)?, number(font, os2 + 88)?);
    let shift = (up - down) / 2 - (3 * capital + small) / 8;
    for (at, v) in [(hhea + 4, up - shift), (hhea + 6, -(down + shift))] {
        font.get_mut(at..at + 2)?
            .copy_from_slice(&i16::try_from(v).ok()?.to_be_bytes());
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_stand_in_the_middle_of_a_line_as_high_as_before() {
        // a font of two tables: hhea at 44, OS/2 at 60
        let mut font = vec![0u8; 160];
        for (i, (tag, at)) in [(b"hhea", 44u32), (b"OS/2", 60)].into_iter().enumerate() {
            font[12 + i * 16..16 + i * 16].copy_from_slice(tag);
            font[20 + i * 16..24 + i * 16].copy_from_slice(&at.to_be_bytes());
        }
        let mut set = |at: usize, v: i16| font[at..at + 2].copy_from_slice(&v.to_be_bytes());
        for (at, v) in [(48, 2210), (50, -514), (146, 1024), (148, 1434)] {
            set(at, v);
        }
        centre(&mut font).unwrap();
        let get = |at: usize| i32::from(i16::from_be_bytes([font[at], font[at + 1]]));
        let (up, down) = (get(48), -get(50));
        assert_eq!(up + down, 2210 + 514);
        let middle = (up - down) / 2; // above the baseline
        assert!((1024 / 2..=1434 / 2).contains(&middle), "{middle}");
        assert!(centre(&mut [0; 8]).is_none()); // not a font
    }
}
