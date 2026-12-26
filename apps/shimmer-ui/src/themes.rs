//! The window's colours, each filling the same roles of the `Theme` global in `ui/theme/`, and what
//! each theme (the look of the surfaces, `ui/components/surfaces.slint`) and its light variant make
//! of them.

use crate::{MainWindow, Theme};
use slint::{Color, ComponentHandle};

/// Name, then window, panel, raised, hover, line, selected, text high, mid, low, accent, verified,
/// attention, danger. Steel, the default, comes first.
pub const COLOURS: [(&str, [u32; 13]); 11] = [
    (
        "Steel",
        [
            0x07070A, 0x141619, 0x24272B, 0x2F3338, 0x4A525A, 0x004BA8, 0xE9ECEF, 0xAEB5BD,
            0x8D959E, 0x3E78B2, 0x4FD1B4, 0xF2B544, 0xF06A6A,
        ],
    ),
    (
        "Seafoam coral",
        [
            0x0D1716, 0x132120, 0x1A2B29, 0x223633, 0x2C423F, 0x1F4A43, 0xFFFFFF, 0xA9C4BE,
            0x87A39D, 0x84DCC6, 0xA5FFD6, 0xFFA69E, 0xFF686B,
        ],
    ),
    (
        "Deep current",
        [
            0x03050B, 0x121822, 0x1E2431, 0x272E3F, 0x2C3447, 0x005E7C, 0xEAF2FF, 0xA9BCE0,
            0x8597C2, 0x0094C6, 0x4FE0C8, 0xF5B451, 0xFF6B7A,
        ],
    ),
    (
        "Sunset spectrum",
        [
            0x100D16, 0x18141E, 0x201B28, 0x2A2334, 0x352E41, 0x662E9B, 0xF4EEFA, 0xBFB2D2,
            0x9D8FB3, 0xF9C80E, 0x43BCCD, 0xF86624, 0xEA3546,
        ],
    ),
    (
        "Burgundy harbour",
        [
            0x0E191D, 0x142328, 0x1C2F34, 0x314950, 0x223E46, 0x5F0F40, 0xF2F5F4, 0xB3C4C7,
            0x8FA3A8, 0xFB8B24, 0x4FD1B8, 0xE36414, 0x9A031E,
        ],
    ),
    (
        "Meadow dusk",
        [
            0x120B12, 0x1A111A, 0x231823, 0x382937, 0x443343, 0x5A3357, 0xF1F3E6, 0xD6DBB2,
            0xA89FA8, 0xE57A44, 0xBCD8C1, 0xE3D985, 0xFF6670,
        ],
    ),
    (
        "Slate and brass",
        [
            0x1E2019, 0x262924, 0x2E322F, 0x393E41, 0x454B4E, 0x587B7F, 0xEDEAE4, 0xD3D0CB,
            0x9B9993, 0xE2C044, 0x7FC4C9, 0xE58A4E, 0xF2665E,
        ],
    ),
    (
        "Ember tide",
        [
            0x11141C, 0x1D222D, 0x292E3C, 0x32384A, 0x394054, 0x33407F, 0xF2F4FC, 0xC2CAE8,
            0x9AA3CC, 0x45F0DF, 0x6FE3A6, 0x8380B6, 0x931F1D,
        ],
    ),
    (
        "Tidepool",
        [
            0x0B1113, 0x11191C, 0x172226, 0x1F2C31, 0x26363C, 0x24434A, 0xE9EFEC, 0xA3B3B0,
            0x84948F, 0xFFA86B, 0x45D0C0, 0xB8A6FF, 0xFF6A6A,
        ],
    ),
    (
        "Copper basalt",
        [
            0x121110, 0x1A1816, 0x22201D, 0x2B2825, 0x3A3632, 0x2F4A42, 0xEEEAE4, 0xB8B0A6,
            0x968E84, 0x4FC2A6, 0x74B7FF, 0xE3925B, 0xFF6A6A,
        ],
    ),
    (
        "Night orchard",
        [
            0x0D0F18, 0x141721, 0x1A1E2B, 0x212637, 0x2B3145, 0x33406B, 0xECEEF7, 0xABB1C7,
            0x8C93AB, 0xF7B955, 0x5ED6E0, 0xB8A6FF, 0xFF5C7A,
        ],
    ),
];

/// The themes by name; the first is the default.
pub const LOOKS: [&str; 2] = ["Glass", "Soft"];

/// The index of the colour called `name`, Steel when there is none.
pub fn index(name: &str) -> usize {
    COLOURS.iter().position(|t| t.0 == name).unwrap_or(0)
}

/// `a` moved towards `b` by `f` (0 to 1).
fn mix(a: u32, b: u32, f: f32) -> Color {
    let ch = |v: u32, s: u32| ((v >> s) & 0xFF) as f32;
    let m = |s| (ch(a, s) + (ch(b, s) - ch(a, s)) * f).round() as u8;
    Color::from_rgb_u8(m(16), m(8), m(0))
}

/// Luminance of a colour, and the contrast of two, as WCAG 2.2 defines them.
fn luminance(v: u32) -> f32 {
    let ch = |s: u32| {
        let c = ((v >> s) & 0xFF) as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
}

fn contrast(a: u32, b: u32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn number(c: Color) -> u32 {
    u32::from(c.red()) << 16 | u32::from(c.green()) << 8 | u32::from(c.blue())
}

/// `v` darkened until it stands out from `ground` by `ratio`: every channel lowered alike, which
/// keeps a colour vivid where mixing with black dulls it.
fn reads(v: u32, ground: u32, ratio: f32) -> u32 {
    let lower = |by: u32| -> u32 {
        let ch = |s: u32| ((v >> s) & 0xFF).saturating_sub(by) << s;
        ch(16) | ch(8) | ch(0)
    };
    (0..=255)
        .map(lower)
        .find(|&v| contrast(v, ground) >= ratio)
        .unwrap_or(0)
}

/// `v` lightened until it stands out from `ground` by `ratio`, every channel raised alike.
fn glows(v: u32, ground: u32, ratio: f32) -> u32 {
    let raise = |by: u32| -> u32 {
        let ch = |s: u32| (((v >> s) & 0xFF) + by).min(255) << s;
        ch(16) | ch(8) | ch(0)
    };
    (0..=255)
        .map(raise)
        .find(|&v| contrast(v, ground) >= ratio)
        .unwrap_or(0xFF_FFFF)
}

/// The light variant of colour `c`: its deepest tone becomes the text, its fill tints the window and
/// what is raised on it, and its accents keep their hue, darkened until they read. A soft theme's
/// page is a little deeper, so the highlight on its raised parts has white to go to.
pub fn light(c: &[u32; 13], soft: bool) -> [u32; 13] {
    const WHITE: u32 = 0xFF_FFFF;
    let base = if soft { 0.13 } else { 0.10 };
    let tint = |f| number(mix(WHITE, c[5], f));
    let window = tint(base);
    let reads = |v, ratio| reads(v, window, ratio);
    let faded = |f| number(mix(c[0], window, f));
    [
        window,
        tint(0.03),
        tint(base + 0.06),
        tint(base + 0.12),
        tint(0.45),
        tint(0.30),
        c[0],
        reads(faded(0.30), 7.0),
        reads(faded(0.45), 4.6),
        reads(c[9], 3.2),
        reads(c[10], 3.2),
        reads(c[11], 4.6),
        reads(c[12], 4.6),
    ]
}

/// Colour `c` for the dark soft theme: the page is its panel tone, just light enough for a shade to
/// be darker than it, and what stands on it is lightened until it reads there.
pub fn soft_dark(c: &[u32; 13]) -> [u32; 13] {
    // a page darker than this swallows the shades that shape the surfaces
    const LEAST: f32 = 0.009;
    let window = (0..=64)
        .map(|by| {
            let ch = |s: u32| (((c[1] >> s) & 0xFF) + by).min(255) << s;
            ch(16) | ch(8) | ch(0)
        })
        .find(|&w| luminance(w) >= LEAST)
        .unwrap_or(c[1]);
    let up = |f| number(mix(window, 0xFF_FFFF, f));
    let glows = |v, ratio| glows(v, window, ratio);
    [
        window,
        up(0.03),
        up(0.06),
        up(0.10),
        up(0.22),
        c[5],
        glows(c[6], 10.0),
        glows(c[7], 7.0),
        glows(c[8], 4.6),
        glows(c[9], 3.2),
        glows(c[10], 3.2),
        glows(c[11], 4.6),
        glows(c[12], 4.6),
    ]
}

/// Colour `i` in the variant a theme shows.
pub fn variant(i: usize, soft: bool, as_light: bool) -> [u32; 13] {
    let (_, c) = COLOURS[i.min(COLOURS.len() - 1)];
    match (soft, as_light) {
        (_, true) => light(&c, soft),
        (true, false) => soft_dark(&c),
        (false, false) => c,
    }
}

/// Shows the window in colour `i` and theme `look`, light or dark. Link text is the accent lifted towards the body text, and
/// the notice fill a little of the attention colour on the window colour (Steel keeps its own).
pub fn apply(ui: &MainWindow, i: usize, look: usize, as_light: bool) {
    let soft = look == 1;
    let c = variant(i, soft, as_light);
    let rgb = |v: u32| Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8);
    let t = ui.global::<Theme>();
    t.set_soft(soft);
    t.set_light(as_light);
    t.set_window(rgb(c[0]));
    t.set_panel(rgb(c[1]));
    t.set_raised(rgb(c[2]));
    t.set_hover(rgb(c[3]));
    t.set_line(rgb(c[4]));
    t.set_selected(rgb(c[5]));
    t.set_text_high(rgb(c[6]));
    t.set_text_mid(rgb(c[7]));
    t.set_text_low(rgb(c[8]));
    t.set_accent(rgb(c[9]));
    t.set_verified(rgb(c[10]));
    t.set_attention(rgb(c[11]));
    t.set_danger(rgb(c[12]));
    let steel = i == 0 && !as_light && !soft;
    t.set_accent_text(if steel {
        rgb(0x7DA9DA)
    } else if as_light {
        rgb(reads(c[9], c[0], 4.6))
    } else if soft {
        rgb(glows(c[9], c[0], 4.6))
    } else {
        mix(c[9], c[6], 0.35)
    });
    t.set_attention_fill(if steel {
        rgb(0x2A2614)
    } else {
        mix(c[0], c[11], 0.14)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_derived_variant_reads_and_leaves_room_for_its_shadows() {
        for (i, (name, _)) in COLOURS.iter().enumerate() {
            for (soft, as_light) in [(false, true), (true, true), (true, false)] {
                let c = variant(i, soft, as_light);
                // text, its quieter kinds and the words in a status colour, and marks, on the page
                for (role, ratio) in [
                    (6, 7.0),
                    (7, 7.0),
                    (8, 4.5),
                    (11, 4.5),
                    (12, 4.5),
                    (9, 3.0),
                    (10, 3.0),
                ] {
                    let got = contrast(c[role], c[0]);
                    assert!(
                        got >= ratio,
                        "{name}, soft {soft}, light {as_light}: {role} is {got:.1}"
                    );
                }
                let page = luminance(c[0]);
                match (soft, as_light) {
                    // a highlight has to be lighter than the page, and a shade darker
                    (true, true) => assert!((0.6..0.88).contains(&page), "{name}: {page:.2}"),
                    (true, false) => assert!((0.008..0.03).contains(&page), "{name}: {page:.3}"),
                    _ => assert!(page > 0.7, "{name}: {page:.2}"),
                }
            }
        }
    }
}
