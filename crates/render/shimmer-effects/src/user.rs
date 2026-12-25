//! Effects the user adds: each a folder in the effects folder holding `effect.toml` (its name and
//! settings) and `effect.wasm` (the module `shimmer_effect_host` runs). They are listed under one
//! kind, `Kind::User`, whose first setting picks the effect; that effect's settings follow,
//! kept in `Extra` like a built-in effect's. `load` reads the folder again whenever a file in
//! it changed.

use crate::{Effect, Extra, INPUT_BYTES, Kind, NUMBERS, Param, Rgb, TINTS, input_block, source};
use serde::Deserialize;
use shimmer_canvas::Canvas;
use shimmer_effect_host::{Effect as Sandboxed, Host};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::time::SystemTime;

/// Most user effects loaded at once (each holds one sandbox instance).
pub const MOST: usize = 32;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    name: String,
    #[serde(default, rename = "setting")]
    settings: Vec<Setting>,
    /// The inputs the effect reads from its input block; only these are started for it.
    #[serde(default)]
    inputs: Vec<Input>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Input {
    Audio,
    Screen,
    Games,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Setting {
    Number {
        label: String,
        min: u16,
        max: u16,
        default: u16,
        #[serde(default)]
        unit: String,
    },
    Choice {
        label: String,
        options: Vec<String>,
        #[serde(default)]
        default: u16,
    },
    Colour {
        label: String,
        default: Rgb,
    },
}

struct Loaded {
    /// The number it is saved under (`id_of` its folder).
    id: u16,
    name: &'static str,
    /// The picker, then the effect's settings (slots: numbers from 1, colours from 0).
    params: &'static [Param],
    /// `source` bits of the inputs it reads.
    inputs: u8,
    effect: Mutex<Running>,
    /// Set when its first failure or restart was reported: one message per effect and load.
    reported: AtomicBool,
}

struct Running {
    sandbox: Sandboxed,
    /// The value last given to each setting, so only changes are sent.
    sent: Vec<Option<f32>>,
    /// The last frame and when it was drawn: a call within `REUSE` of it with the same settings
    /// gets it again, so the module draws once however many devices ask for the frame.
    drawn: Canvas,
    drawn_at: Option<f64>,
}

/// How long a drawn frame is reused (at most 60 frames a second).
const REUSE: f64 = 1.0 / 60.0;

static LOADED: RwLock<Vec<Arc<Loaded>>> = RwLock::new(Vec::new());
/// The compiler and pool, made at the first load that finds an effect.
static HOST: OnceLock<Result<Host, String>> = OnceLock::new();
/// Each file of the effects folder at the last load, with when it last changed.
static SEEN: Mutex<Option<Vec<(PathBuf, Option<SystemTime>)>>> = Mutex::new(None);
/// Failures of loaded effects not yet taken by `problems`.
static FAILED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// When none loaded: the picker alone, with nothing to pick.
const NONE: &[Param] = &[Param::Choice {
    label: "Effect",
    slot: 0,
    options: &["None found"],
    default: 0,
}];

/// Loads every effect in `dir` (folders in name order, at most `MOST`) when the folder's effects
/// changed since the last call (or on the first), replacing those loaded before. Returns None
/// when nothing changed, otherwise a line for each folder that could not be loaded.
pub fn load(dir: &Path) -> Option<Vec<String>> {
    let mut problems = Vec::new();
    let mut found = Vec::new();
    let mut folders: Vec<_> = std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    folders.sort();
    let files: Vec<_> = folders
        .iter()
        .flat_map(|f| ["effect.toml", "effect.wasm"].map(|n| f.join(n)))
        .map(|p| (std::fs::metadata(&p).and_then(|m| m.modified()).ok(), p))
        .map(|(t, p)| (p, t))
        .collect();
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    if seen.as_ref() == Some(&files) {
        return None;
    }
    *seen = Some(files);
    // the old effects go first, so their sandboxes are back in the pool for the new ones
    LOADED
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    if folders.is_empty() {
        return Some(problems); // the sandbox only starts for effects to run
    }
    let host = match HOST.get_or_init(|| Host::new().map_err(|e| e.to_string())) {
        Ok(h) => h,
        Err(e) => return Some(vec![format!("Your effects cannot run.\n{e}")]),
    };
    for folder in folders {
        if found.len() == MOST {
            problems.push(format!("Only {MOST} of your effects are loaded."));
            break;
        }
        let what = folder.file_name().unwrap_or_default().to_string_lossy();
        match read(host, &folder) {
            Ok((m, sandbox)) => found.push((id_of(&what), m, sandbox)),
            Err(e) => problems.push(format!("Your effect \"{what}\" could not be loaded.\n{e}")),
        }
    }
    // the picker lists every name; leaked, as the built-in settings are static
    // shortcut: each reload leaks the names and settings (a few KB), fine for edits by hand; free
    // them if effects ever reload often
    let names: &'static [&'static str] =
        Vec::leak(found.iter().map(|(_, m, _)| leak(&m.name)).collect());
    let loaded = found
        .into_iter()
        .zip(names)
        .map(|((id, m, sandbox), name)| {
            let picker = Param::Choice {
                label: "Effect",
                slot: 0,
                options: names,
                default: 0,
            };
            let params: Vec<Param> = std::iter::once(picker)
                .chain(params_of(&m.settings))
                .collect();
            let inputs = m.inputs.iter().fold(0, |bits, i| {
                bits | match i {
                    Input::Audio => source::AUDIO,
                    Input::Screen => source::SCREEN,
                    Input::Games => source::GAMES,
                }
            });
            Arc::new(Loaded {
                id,
                name,
                params: Vec::leak(params),
                inputs,
                effect: Mutex::new(Running {
                    sandbox,
                    sent: vec![None; m.settings.len()],
                    drawn: Canvas::default(),
                    drawn_at: None,
                }),
                reported: AtomicBool::new(false),
            })
        })
        .collect();
    *LOADED.write().unwrap_or_else(PoisonError::into_inner) = loaded;
    Some(problems)
}

/// Takes the lines saying which loaded effects failed or filled their memory since the last call.
pub fn problems() -> Vec<String> {
    std::mem::take(&mut *FAILED.lock().unwrap_or_else(PoisonError::into_inner))
}

fn report(l: &Loaded, why: impl FnOnce() -> String) {
    if !l.reported.swap(true, Relaxed) {
        let line = format!(
            "Your effect \"{}\" {}, so it was started again.",
            l.name,
            why()
        );
        FAILED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(line);
    }
}

/// The number a user effect is saved under in the picker's slot, made from its folder's name so
/// a saved effect stays itself when folders come and go; numbers below `MOST` pick by place.
// shortcut: two folder names with the same number pick the first; give the slot more bits if
// that ever matters
fn id_of(folder: &str) -> u16 {
    let h = folder.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    (MOST as u32 + h % (u32::from(u16::MAX) + 1 - MOST as u32)) as u16
}

/// The effect saved as `id` (`id_of`, or a place in the list).
fn loaded(id: u16) -> Option<Arc<Loaded>> {
    let all = LOADED.read().unwrap_or_else(PoisonError::into_inner);
    match usize::from(id) {
        place if place < MOST => all.get(place),
        _ => all.iter().find(|l| l.id == id),
    }
    .cloned()
}

/// Whether the user effect `e` picks is loaded.
pub fn is_loaded(e: &Effect) -> bool {
    loaded(e.extra.numbers[0]).is_some()
}

/// The effect made in `folder`, with its defaults.
pub fn in_folder(folder: &Path) -> Effect {
    let name = folder.file_name().unwrap_or_default();
    defaults(id_of(&name.to_string_lossy()))
}

/// The place in the picker of the effect saved as `id`; 0 when it is gone.
pub(crate) fn place(id: u16) -> u16 {
    let all = LOADED.read().unwrap_or_else(PoisonError::into_inner);
    match usize::from(id) {
        place if place < MOST => id,
        _ => all.iter().position(|l| l.id == id).unwrap_or(0) as u16,
    }
}

fn leak(s: &str) -> &'static str {
    String::leak(s.to_string())
}

fn read(host: &Host, folder: &Path) -> Result<(Manifest, Sandboxed), String> {
    let text = std::fs::read_to_string(folder.join("effect.toml")).map_err(|e| e.to_string())?;
    let m: Manifest = toml::from_str(&text).map_err(|e| e.message().to_string())?;
    let colours = m
        .settings
        .iter()
        .filter(|s| matches!(s, Setting::Colour { .. }))
        .count();
    if m.settings.len() - colours > NUMBERS - 1 {
        return Err(format!("at most {} number or choice settings", NUMBERS - 1));
    }
    if colours > TINTS {
        return Err(format!("at most {TINTS} colour settings"));
    }
    for s in &m.settings {
        match s {
            Setting::Number {
                min, max, default, ..
            } if !(min..=max).contains(&default) => {
                return Err("a number's default lies outside its range".into());
            }
            Setting::Choice {
                options, default, ..
            } if options.is_empty() || usize::from(*default) >= options.len() => {
                return Err("a choice needs options and a default among them".into());
            }
            _ => {}
        }
    }
    let wasm = std::fs::read(folder.join("effect.wasm")).map_err(|e| e.to_string())?;
    let sandbox = host.load(&wasm).map_err(|e| e.to_string())?;
    Ok((m, sandbox))
}

/// The manifest's settings as `Param`s: numbers and choices in `Extra::numbers` from slot 1,
/// colours in `Extra::colours` from slot 0.
fn params_of(settings: &[Setting]) -> Vec<Param> {
    let (mut number, mut colour) = (1, 0);
    settings
        .iter()
        .map(|s| match s {
            Setting::Number {
                label,
                min,
                max,
                default,
                unit,
            } => {
                number += 1;
                Param::Number {
                    label: leak(label),
                    slot: number - 1,
                    min: *min,
                    max: *max,
                    default: *default,
                    unit: leak(unit),
                }
            }
            Setting::Choice {
                label,
                options,
                default,
            } => {
                number += 1;
                Param::Choice {
                    label: leak(label),
                    slot: number - 1,
                    options: Vec::leak(options.iter().map(|o| leak(o)).collect()),
                    default: *default,
                }
            }
            Setting::Colour { label, default } => {
                colour += 1;
                Param::Tint {
                    label: leak(label),
                    slot: colour - 1,
                    default: *default,
                }
            }
        })
        .collect()
}

/// The settings of the user effect saved as `id` (the picker first), or of the first when it
/// is gone; the picker alone when none loaded.
pub(crate) fn params(id: u16) -> &'static [Param] {
    loaded(id).or_else(|| loaded(0)).map_or(NONE, |l| l.params)
}

/// The inputs (`source` bits) user effect `e` reads; none for another kind of effect.
pub fn inputs(e: &Effect) -> u8 {
    match loaded(e.extra.numbers[0]) {
        Some(l) if e.kind == Kind::User => l.inputs,
        _ => 0,
    }
}

/// The user effect at place `pick` in the picker with its default settings.
pub fn defaults(pick: u16) -> Effect {
    let id = loaded(pick).map_or(pick, |l| l.id);
    let mut e = Kind::User.defaults();
    e.extra = Extra::default();
    e.extra.numbers[0] = id;
    for p in params(id) {
        match *p {
            Param::Number { slot, default, .. } | Param::Choice { slot, default, .. }
                if slot > 0 =>
            {
                e.extra.numbers[slot] = default
            }
            Param::Tint { slot, default, .. } => e.extra.colours[slot] = default,
            _ => {}
        }
    }
    e
}

/// Draws `e` (a `Kind::User` effect) at `t` seconds; dark when its effect is missing or fails.
pub(crate) fn render(e: &Effect, t: f64, c: &mut Canvas) {
    let Some(l) = loaded(e.extra.numbers[0]) else {
        return c.paint(|_, _| [0; 3]);
    };
    let mut r = l.effect.lock().unwrap_or_else(|p| p.into_inner());
    let mut changed = false;
    // each setting as the module reads it: a number or choice as is, a colour as 0xRRGGBB
    for (i, p) in l.params[1..].iter().enumerate() {
        let v = match *p {
            Param::Number { slot, .. } | Param::Choice { slot, .. } => {
                f32::from(e.extra.numbers[slot])
            }
            Param::Tint { slot, .. } => {
                let [r, g, b] = e.extra.colours[slot];
                (u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)) as f32
            }
            _ => continue,
        };
        if r.sent[i] != Some(v) {
            r.sent[i] = Some(v);
            r.sandbox.set(i as i32, v);
            changed = true;
        }
    }
    if !changed
        && r.drawn_at
            .is_some_and(|at| (0.0..REUSE).contains(&(t - at)))
    {
        return c.px.copy_from_slice(&r.drawn.px);
    }
    let mut block = [0; INPUT_BYTES];
    let input: &[u8] = if l.inputs == 0 {
        &[]
    } else {
        input_block(&mut block);
        &block
    };
    let before = r.sandbox.recycled();
    let drawn = r.sandbox.render(t as f32, input, c);
    r.drawn.px.copy_from_slice(&c.px);
    r.drawn_at = drawn.is_ok().then_some(t);
    match drawn {
        Err(e) => {
            c.paint(|_, _| [0; 3]);
            report(&l, || Sandboxed::describe(&e));
        }
        Ok(()) if r.sandbox.recycled() > before => {
            report(&l, || "filled most of its memory".into())
        }
        Ok(()) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    /// An effect that fills the canvas with its colour setting (index 1, as 0xRRGGBB).
    const FILL: &str = r#"(module
        (memory (export "memory") 4)
        (global $c (mut i32) (i32.const 0))
        (func (export "pixels") (result i32) (i32.const 1024))
        (func (export "set") (param i32 f32)
            (if (i32.eq (local.get 0) (i32.const 1))
                (then (global.set $c (i32.trunc_f32_u (local.get 1))))))
        (func (export "frame") (param f32) (local $i i32)
            (local.set $i (i32.const 1024))
            (loop $px
                (i32.store8 (local.get $i) (i32.shr_u (global.get $c) (i32.const 16)))
                (i32.store8 offset=1 (local.get $i) (i32.shr_u (global.get $c) (i32.const 8)))
                (i32.store8 offset=2 (local.get $i) (global.get $c))
                (local.set $i (i32.add (local.get $i) (i32.const 3)))
                (br_if $px (i32.lt_u (local.get $i) (i32.const 193024))))))"#;

    /// An effect that counts its frames in the first pixel's red.
    const COUNT: &str = r#"(module
        (memory (export "memory") 4)
        (global $n (mut i32) (i32.const 0))
        (func (export "pixels") (result i32) (i32.const 1024))
        (func (export "frame") (param f32)
            (global.set $n (i32.add (global.get $n) (i32.const 1)))
            (i32.store8 (i32.const 1024) (global.get $n))))"#;

    #[test]
    fn effects_load_from_their_folders_with_their_settings() {
        let dir = std::env::temp_dir().join(format!("shimmer-user-effects-{}", std::process::id()));
        let fill = dir.join("a-fill");
        std::fs::create_dir_all(&fill).unwrap();
        std::fs::create_dir_all(dir.join("b-broken")).unwrap();
        std::fs::write(fill.join("effect.wasm"), wat::parse_str(FILL).unwrap()).unwrap();
        let manifest = r#"name = "Fill"
            inputs = ["audio", "games"]
            [[setting]]
            kind = "number"
            label = "Speed"
            min = 0
            max = 100
            default = 40
            [[setting]]
            kind = "colour"
            label = "Colour"
            default = [10, 20, 30]"#;
        std::fs::write(fill.join("effect.toml"), manifest).unwrap();
        let problems = load(&dir).expect("a first load");
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("Your effect \"b-broken\" could not be loaded.\n"));

        let mut e = defaults(0);
        let fill = e;
        assert_eq!((e.kind, e.params().len()), (Kind::User, 3));
        assert_eq!(inputs(&e), source::AUDIO | source::GAMES);
        assert_eq!(
            crate::INPUT_BYTES,
            80 + 5 * 54 * 4 + 3888,
            "audio, five games, the screen grid"
        );
        assert_eq!((e.extra.numbers[1], e.extra.colours[0]), (40, [10, 20, 30]));
        let mut c = Canvas::default();
        e.render(0.0, &mut c);
        assert!(c.px.iter().all(|p| *p == [10, 20, 30]));
        e.extra.colours[0] = [200, 100, 50];
        e.render(0.1, &mut c);
        assert_eq!(c.px[0], [200, 100, 50]);
        // an effect that is not there draws dark
        e.extra.numbers[0] = 5;
        e.render(0.2, &mut c);
        assert_eq!(c.px[0], [0; 3]);

        // the folder is read again only when it changed
        assert!(load(&dir).is_none());
        let spin = dir.join("0-spin");
        std::fs::create_dir_all(&spin).unwrap();
        std::fs::write(spin.join("effect.toml"), "name = \"Spin\"").unwrap();
        let endless = r#"(module (memory (export "memory") 4)
            (func (export "pixels") (result i32) (i32.const 1024))
            (func (export "frame") (param f32) (loop $l (br $l))))"#;
        std::fs::write(spin.join("effect.wasm"), wat::parse_str(endless).unwrap()).unwrap();
        assert_eq!(load(&dir).map(|p| p.len()), Some(1), "b-broken still");
        // a folder sorting before it moves Fill down the picker, and the saved Fill stays Fill
        fill.render(0.3, &mut c);
        assert_eq!((c.px[0], fill.number(0)), ([10, 20, 30], 1));
        let spinning = defaults(0);
        assert_eq!(spinning.params()[0], params(0)[0], "one picker lists both");
        spinning.render(0.0, &mut c);
        spinning.render(0.1, &mut c);
        assert_eq!(
            super::problems(),
            ["Your effect \"Spin\" took longer than one frame allows, so it was started again."],
            "reported once"
        );
        // however many devices ask within a sixtieth of a second, the module draws once
        let count = dir.join("c-count");
        std::fs::create_dir_all(&count).unwrap();
        std::fs::write(count.join("effect.toml"), "name = \"Count\"").unwrap();
        std::fs::write(count.join("effect.wasm"), wat::parse_str(COUNT).unwrap()).unwrap();
        assert!(load(&dir).is_some());
        let counting = defaults(2);
        let frames: Vec<u8> = [1.0, 1.001, 1.01, 1.1]
            .map(|t| {
                counting.render(t, &mut c);
                c.px[0][0]
            })
            .into();
        assert_eq!(frames, [1, 1, 1, 2]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(load(&dir), Some(vec![]));
        assert_eq!(params(0), NONE);
    }
}
