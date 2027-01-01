//! Builds the tables of `data/devices/*.toml` (known USB devices, sorted by vendor and product
//! ID), `data/protocols/*.toml` and `data/boards/gigabyte-fusion2.toml`. A template that does not
//! fit a device it drives stops the build.

use std::fmt::Write;
use std::{env, fs, path::Path};

fn main() {
    let data = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../../data");
    let out = Path::new(&env::var("OUT_DIR").unwrap()).to_path_buf();
    fs::write(out.join("known_usb.rs"), known(&data.join("devices"))).unwrap();
    fs::write(out.join("protocols.rs"), protocols(&data.join("protocols"))).unwrap();
    fs::write(
        out.join("fusion2_boards.rs"),
        fusion2(&data.join("boards/gigabyte-fusion2.toml")),
    )
    .unwrap();
}

/// `LAYOUTS` (zones per layout) and `BOARDS` (name, device number, layout), in the file's order.
fn fusion2(path: &Path) -> String {
    println!("cargo:rerun-if-changed={}", path.display());
    let t: toml::Table = toml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let list = |k: &str| {
        t[k].as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_table().unwrap())
    };
    let int = |d: &toml::Table, k: &str| d[k].as_integer().unwrap();
    let mut out = String::from("pub static LAYOUTS: &[&[Zone]] = &[\n");
    for (i, l) in list("layout").enumerate() {
        assert_eq!(int(l, "id"), i as i64, "layouts are numbered in order");
        out += "    &[";
        for z in l["zones"]
            .as_array()
            .unwrap()
            .iter()
            .map(|z| z.as_table().unwrap())
        {
            let led = int(z, "led");
            assert!(led <= 10, "zone index {led}");
            let argb = z["argb"].as_bool().unwrap();
            let name = text(z, "name");
            write!(out, "Zone {{ led: {led}, argb: {argb}, name: {name:?} }}, ").unwrap();
        }
        out += "],\n";
    }
    let layouts = list("layout").count() as i64;
    out += "];\npub static BOARDS: &[(&str, u8, u8)] = &[\n";
    for b in list("board") {
        let (device, layout) = (int(b, "device"), int(b, "layout"));
        assert!(layout < layouts);
        writeln!(out, "    ({:?}, {device}, {layout}),", text(b, "name")).unwrap();
    }
    out + "];\n"
}

fn files(dir: &Path) -> Vec<(String, toml::Table)> {
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut all: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .map(|p| {
            println!("cargo:rerun-if-changed={}", p.display());
            let text = fs::read_to_string(&p).unwrap();
            let t = toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            (p.file_stem().unwrap().to_string_lossy().into_owned(), t)
        })
        .collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

fn devices(t: &toml::Table) -> impl Iterator<Item = &toml::Table> {
    t.get("device")
        .and_then(|d| d.as_array())
        .into_iter()
        .flatten()
        .filter_map(|d| d.as_table())
}

fn text<'a>(d: &'a toml::Table, k: &str) -> &'a str {
    d.get(k).and_then(|v| v.as_str()).unwrap_or_default()
}

fn hex(d: &toml::Table, k: &str) -> Option<u16> {
    u16::from_str_radix(text(d, k), 16).ok()
}

fn known(dir: &Path) -> String {
    let mut rows = Vec::new();
    for (_, file) in files(dir) {
        for d in devices(&file) {
            if let ("usb", Some(vid), Some(pid)) = (text(d, "bus"), hex(d, "vid"), hex(d, "pid")) {
                let s = |k| text(d, k).to_string();
                rows.push((vid, pid, s("name"), s("kind"), s("family")));
            }
        }
    }
    rows.sort();
    rows.dedup_by_key(|r| (r.0, r.1));
    let mut out = String::from("[\n");
    for (vid, pid, name, kind, family) in &rows {
        writeln!(out, "Known {{ vid: {vid:#06x}, pid: {pid:#06x}, name: {name:?}, kind: {kind:?}, family: {family:?} }},").unwrap();
    }
    out.push(']');
    out
}

/// A template part as Rust source or with the values its size depends on.
enum Tok {
    Fixed(String),
    /// A device value per packet: the first packet's index.
    Each(usize),
    Colours(String),
    /// Each LED's ID, then its colour: four bytes per LED.
    IdColours(String),
    /// A fixed byte, then the colour: four bytes per LED.
    TagColours(u8, String),
    /// Places from..to of the packet: (from, to, order, bytes per place).
    Places(usize, usize, String, usize),
    /// Bytes from..to of the frame's colour buffer, and the `Part` variant that writes them.
    Bytes(usize, usize, &'static str),
    At(usize),
    Xor(usize, usize),
}

/// Parses a template. N is decimal and may be left out after `row`, `channel` and `left`:
/// - hex bytes, `{value}`, `{each value}` (a value per packet), `{row N}`, `{channel N}`, `{bit}`
/// - `{first}`, `{last}`, `{count}`, `{packets}`, `{id N}` (the ID of the packet's place N)
/// - `{left N}`: places from the packet's first to the frame's end, less N
/// - `{rgb}` in any order, `{ids rgb}` (each LED's ID first), `{81 rgb}` (that byte first)
/// - `{rgb A B}`, `{r A B}`: the colours or one channel of places A to B (excluded) of the packet
/// - `{bytes A B}`: bytes A to B of the frame's colour buffer (R, G, B per place)
/// - `{565 A B}`: the same with two bytes per place (5 bits red, 6 green, 5 blue, low byte first)
/// - `{at N}`: moves to byte N; `{xor A B}`, `{xor frame N}`: checksums
fn template(s: &str, values: &[String], what: &str) -> Vec<Tok> {
    let mut toks = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        let (tok, tail) = if let Some(r) = rest.strip_prefix('{') {
            let end = r.find('}').unwrap_or_else(|| panic!("{what}: unclosed {{"));
            (&r[..end], &r[end + 1..])
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let b = u8::from_str_radix(&rest[..end], 16)
                .unwrap_or_else(|_| panic!("{what}: {:?} is not a hex byte", &rest[..end]));
            toks.push(Tok::Fixed(format!("Part::Byte({b:#04x})")));
            rest = rest[end..].trim_start();
            continue;
        };
        let words: Vec<&str> = tok.split_whitespace().collect();
        let num = |w: &str| {
            w.parse::<usize>()
                .unwrap_or_else(|_| panic!("{what}: {w:?} is not a number"))
        };
        toks.push(match words.as_slice() {
            ["row"] => Tok::Fixed("Part::Row(0)".into()),
            ["row", n] => Tok::Fixed(format!("Part::Row({})", num(n))),
            ["first"] => Tok::Fixed("Part::First".into()),
            ["last"] => Tok::Fixed("Part::Last".into()),
            ["count"] => Tok::Fixed("Part::Count".into()),
            ["id", n] => Tok::Fixed(format!("Part::Id({})", num(n))),
            ["channel"] => Tok::Fixed("Part::Channel(0)".into()),
            ["channel", n] => Tok::Fixed(format!("Part::Channel({})", num(n))),
            ["bit"] => Tok::Fixed("Part::Bit".into()),
            ["xor", "frame", n] => Tok::Fixed(format!("Part::FrameXor({})", num(n))),
            ["packets"] => Tok::Fixed("Part::Packets".into()),
            ["left"] => Tok::Fixed("Part::Left(0)".into()),
            ["left", n] => Tok::Fixed(format!("Part::Left({})", num(n))),
            ["each", w] => Tok::Each(
                values
                    .iter()
                    .position(|v| v == w)
                    .unwrap_or_else(|| panic!("{what}: unknown value {w}")),
            ),
            ["at", n] => Tok::At(num(n)),
            ["ids", w] if w.len() == 3 && w.chars().all(|c| "rgb".contains(c)) => {
                let order: Vec<String> = w
                    .chars()
                    .map(|c| "rgb".find(c).unwrap().to_string())
                    .collect();
                Tok::IdColours(order.join(", "))
            }
            ["xor", a, b] => Tok::Xor(num(a), num(b)),
            [kind @ ("bytes" | "565"), a, b] => {
                let (a, b) = (num(a), num(b));
                assert!(a < b && b < 65536, "{what}: bad bytes {a} to {b}");
                Tok::Bytes(a, b, if *kind == "565" { "Bytes565" } else { "Bytes" })
            }
            [w, a, b] if !w.is_empty() && w.len() <= 3 && w.chars().all(|c| "rgb".contains(c)) => {
                let (a, b) = (num(a), num(b));
                assert!(a < b && b < 256, "{what}: bad places {a} to {b}");
                let mut order: Vec<String> = w
                    .chars()
                    .map(|c| "rgb".find(c).unwrap().to_string())
                    .collect();
                let width = order.len();
                order.resize(3, "0".into());
                Tok::Places(a, b, order.join(", "), width)
            }
            [t, w] if t.len() == 2 && w.len() == 3 && w.chars().all(|c| "rgb".contains(c)) => {
                let tag = u8::from_str_radix(t, 16)
                    .unwrap_or_else(|_| panic!("{what}: {t:?} is not a hex byte"));
                let order: Vec<String> = w
                    .chars()
                    .map(|c| "rgb".find(c).unwrap().to_string())
                    .collect();
                Tok::TagColours(tag, order.join(", "))
            }
            [w] if w.len() == 3 && w.chars().all(|c| "rgb".contains(c)) => {
                let order: Vec<String> = w
                    .chars()
                    .map(|c| "rgb".find(c).unwrap().to_string())
                    .collect();
                Tok::Colours(order.join(", "))
            }
            [w] => match values.iter().position(|v| v == w) {
                Some(i) => Tok::Fixed(format!("Part::Value({i})")),
                None => panic!("{what}: unknown field {{{w}}}"),
            },
            _ => panic!("{what}: unknown field {{{tok}}}"),
        });
        rest = tail.trim_start();
    }
    toks
}

/// Returns a template as Rust. Filled for `leds` LEDs it must fit `length` bytes and never move
/// back.
fn checked(toks: &[Tok], leds: usize, length: usize, what: &str) -> String {
    let mut at = 0;
    let mut parts = Vec::new();
    for t in toks {
        match t {
            Tok::Fixed(p) => {
                at += 1;
                parts.push(p.clone());
            }
            Tok::Each(i) => {
                at += 1;
                parts.push(format!("Part::Each({i})"));
            }
            Tok::Colours(o) => {
                at += leds * 3;
                parts.push(format!("Part::Colours([{o}])"));
            }
            Tok::IdColours(o) => {
                at += leds * 4;
                parts.push(format!("Part::IdColours([{o}])"));
            }
            Tok::TagColours(t, o) => {
                at += leds * 4;
                parts.push(format!("Part::TagColours({t:#04x}, [{o}])"));
            }
            Tok::Places(a, b, o, w) => {
                at += (b - a) * w;
                parts.push(format!(
                    "Part::Places {{ from: {a}, to: {b}, order: [{o}], width: {w} }}"
                ));
            }
            Tok::Bytes(a, b, kind) => {
                at += b - a;
                parts.push(format!("Part::{kind}({a}, {b})"));
            }
            Tok::At(n) => {
                assert!(*n >= at, "{what}: {{at {n}}} moves back from byte {at}");
                at = *n;
                parts.push(format!("Part::At({n})"));
            }
            Tok::Xor(a, b) => {
                assert!(a <= b && *b < length, "{what}: bad {{xor {a} {b}}}");
                at += 1;
                parts.push(format!("Part::Xor({a}, {b})"));
            }
        }
        assert!(
            at <= length,
            "{what}: {at} bytes, more than the {length} of a report"
        );
    }
    format!("&[{}]", parts.join(", "))
}

fn protocols(dir: &Path) -> String {
    let mut out = String::new();
    let mut driven = Vec::new();
    for (n, (id, p)) in files(dir).into_iter().enumerate() {
        let length = p.get("length").and_then(|v| v.as_integer()).unwrap() as usize;
        let values: Vec<String> = p
            .get("values")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let per_packet = match p.get("per_packet").unwrap() {
            toml::Value::Integer(n) => format!("PerPacket::Fixed({n})"),
            toml::Value::String(v) => format!(
                "PerPacket::Value({})",
                values.iter().position(|x| x == v).unwrap()
            ),
            v => panic!("{id}: per_packet {v}"),
        };
        let list = |k: &str| -> Vec<Vec<Tok>> {
            p.get(k)
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .map(|s| template(s.as_str().unwrap(), &values, &format!("{id} {k}")))
                .collect()
        };
        let (start, before, then) = (list("start"), list("before"), list("then"));
        let (save, end) = (list("save"), list("end"));
        // one template for every packet, or one per packet
        let frames = match p.get("frame") {
            Some(toml::Value::String(s)) => vec![template(s, &values, &format!("{id} frame"))],
            _ => list("frame"),
        };
        assert!(!frames.is_empty(), "{id}: no frame");
        let len_of = |k: &str| {
            p.get(k)
                .and_then(|v| v.as_integer())
                .map_or(length, |l| usize::try_from(l).unwrap())
        };
        let fixed = |ts: &[Vec<Tok>], k: &str, length: usize| {
            let v: Vec<String> = ts
                .iter()
                .map(|t| checked(t, 0, length, &format!("{id} {k}")))
                .collect();
            format!("&[{}]", v.join(", "))
        };
        let as_rust = |leds: usize, what: &str| {
            let v: Vec<String> = frames
                .iter()
                .map(|f| checked(f, leds, length, what))
                .collect();
            format!("&[{}]", v.join(", "))
        };
        let mut frame_rust = as_rust(0, &format!("{id} frame"));
        for d in devices(&p) {
            let name = text(d, "name");
            let what = format!("{id} {name}");
            let dv: Vec<u8> = d
                .get("values")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .map(|v| v.as_integer().unwrap() as u8)
                .collect();
            assert_eq!(dv.len(), values.len(), "{what}: values");
            let int = |k: &str| d.get(k).and_then(|v| v.as_integer());
            let per = match p.get("per_packet").unwrap() {
                toml::Value::Integer(n) => *n as usize,
                toml::Value::String(v) => dv[values.iter().position(|x| x == v).unwrap()].into(),
                _ => unreachable!(),
            };
            let leds = int("leds").unwrap_or_else(|| panic!("{what}: leds")) as usize;
            assert!(per > 0 && leds > 0, "{what}: no LEDs");
            let ints = |k: &str| -> Vec<i64> {
                d.get(k)
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                    .flat_map(|v| match v.as_array() {
                        Some(pair) => pair.iter().map(|x| x.as_integer().unwrap()).collect(),
                        None => vec![v.as_integer().unwrap()],
                    })
                    .collect()
            };
            // the LED at each place of the frame, 254 or 255 for none; every LED at least once
            let slots = ints("slots");
            let mut lit: Vec<i64> = slots.iter().copied().filter(|&s| s < 254).collect();
            lit.sort();
            lit.dedup();
            assert!(
                slots.is_empty() || lit == (0..leds as i64).collect::<Vec<_>>(),
                "{what}: slots must place every LED"
            );
            let places = if slots.is_empty() { leds } else { slots.len() };
            assert!(
                frames.len() == 1 || places.div_ceil(per) <= frames.len(),
                "{what}: more packets than frame templates"
            );
            frame_rust = as_rust(per.min(places), &what);
            for t in frames.iter().flatten() {
                if let Tok::Each(i) = t {
                    assert!(
                        i + places.div_ceil(per) <= dv.len(),
                        "{what}: too few values for each packet"
                    );
                }
            }
            let grid = d.get("grid").and_then(|v| v.as_array()).map(|g| {
                let (r, c) = (g[0].as_integer().unwrap(), g[1].as_integer().unwrap());
                assert_eq!((r * c) as usize, leds, "{what}: grid");
                format!("Some(({r}, {c}))")
            });
            let ids = ints("ids");
            let by_id = frames.iter().flatten().any(|t| match t {
                Tok::IdColours(_) => true,
                Tok::Fixed(p) => p.starts_with("Part::Id("),
                _ => false,
            });
            assert_eq!(
                ids.len(),
                if by_id { places } else { 0 },
                "{what}: one ID per LED, only with {{ids ...}} or {{id N}}"
            );
            let at = ints("at");
            assert!(
                at.is_empty() || at.len() == leds * 2,
                "{what}: one [column, row] per LED"
            );
            let as_u8 = |v: &[i64]| -> Vec<u8> { v.iter().map(|&x| x as u8).collect() };
            let at_rust: Vec<String> = at
                .chunks(2)
                .map(|p| format!("[{}, {}]", p[0], p[1]))
                .collect();
            let opt = |v: Option<String>| v.unwrap_or_else(|| "None".into());
            driven.push((
                hex(d, "vid").unwrap(),
                hex(d, "pid").unwrap(),
                format!(
                    "Driven {{ vid: {:#06x}, pid: {:#06x}, interface: {}, usage_page: {}, usage: {}, name: {name:?}, kind: {:?}, leds: {leds}, grid: {}, ids: &{:?}, at: &[{}], slots: &{:?}, protocol: &P{n}, values: &{dv:?}, tested: {}, source: {}, channel: 0 }},",
                    hex(d, "vid").unwrap(),
                    hex(d, "pid").unwrap(),
                    opt(int("interface").map(|i| format!("Some({i})"))),
                    opt(hex(d, "usage_page").map(|u| format!("Some({u:#06x})"))),
                    opt(hex(d, "usage").map(|u| format!("Some({u:#06x})"))),
                    text(d, "kind"),
                    opt(grid),
                    as_u8(&ids),
                    at_rust.join(", "),
                    as_u8(&slots),
                    d.get("tested").and_then(|v| v.as_bool()).unwrap_or(false),
                    {
                        let s = d.get("source").or(p.get("source")).map_or(2, |v| v.as_integer().unwrap());
                        assert!((1..=5).contains(&s), "{what}: source 1 to 5");
                        s
                    },
                ),
            ));
        }
        writeln!(
            out,
            "static P{n}: Protocol = Protocol {{ id: {id:?}, feature: {}, answers: {}, save: {}, save_known: {}, gap_ms: {}, start_gap_ms: {}, rest_ms: {}, repeat_s: {}, then_as: {}, before_feature: {}, start_as: {}, second: {}, second_for: ({}, {}), check: {}, ready: {}, risk: {:?}, scale: {}, floor: {}, channels: {}, length: {length}, per_packet: {per_packet}, start: {}, before: {}, frame: {frame_rust}, then: {}, end: {} }};",
            text(&p, "report") == "feature",
            p.get("answers").and_then(|v| v.as_bool()).unwrap_or(false),
            fixed(&save, "save", len_of("start_length")),
            p.get("save_known").and_then(|v| v.as_bool()).unwrap_or(false),
            p.get("gap_ms").map_or(0, |v| u8::try_from(v.as_integer().unwrap()).unwrap()),
            p.get("start_gap_ms").map_or(0, |v| u8::try_from(v.as_integer().unwrap()).unwrap()),
            p.get("rest_ms").map_or(0, |v| u16::try_from(v.as_integer().unwrap()).unwrap()),
            p.get("repeat_s").map_or(1, |v| u16::try_from(v.as_integer().unwrap()).unwrap()),
            match p.get("then_report") {
                Some(r) => {
                    let l = p.get("then_length").and_then(|v| v.as_integer()).unwrap();
                    for t in &then {
                        checked(t, 0, l as usize, &format!("{id} then"));
                    }
                    format!("Some(({}, {l}))", r.as_str() == Some("feature"))
                }
                None => "None".into(),
            },
            match p.get("before_report").and_then(|v| v.as_str()) {
                Some("feature") => format!("Some({})", p.get("before_gap_ms").map_or(0, |v| u8::try_from(v.as_integer().unwrap()).unwrap())),
                Some(r) => panic!("{id}: before_report {r}"),
                None => "None".into(),
            },
            match p.get("start_report") {
                Some(r) => {
                    let l = p.get("start_length").and_then(|v| v.as_integer()).unwrap();
                    for t in &start {
                        checked(t, 0, l as usize, &format!("{id} start"));
                    }
                    format!("Some(({}, {l}))", r.as_str() == Some("feature"))
                }
                None => "None".into(),
            },
            match p.get("second").and_then(|v| v.as_array()) {
                Some(s) => {
                    let n = |i: usize| s[i].as_str().map(|h| i64::from_str_radix(h, 16).unwrap());
                    let i = s[0].as_integer().unwrap();
                    let usage = s.get(2).map_or("None".into(), |_| format!("Some({:#06x})", n(2).unwrap()));
                    format!("Some(({i}, {:#06x}, {usage}))", n(1).unwrap())
                }
                None => "None".into(),
            },
            p.get("start_on_second").and_then(|v| v.as_bool()).unwrap_or(false),
            p.get("then_on_second").and_then(|v| v.as_bool()).unwrap_or(false),
            match p.get("check").and_then(|v| v.as_array()) {
                Some(c) => format!("Some(({}, {}))", c[0].as_integer().unwrap() as u8, c[1].as_integer().unwrap() as u16),
                None => "None".into(),
            },
            match p.get("ready").and_then(|v| v.as_array()) {
                Some(r) => format!("Some(({}, {}))", r[0].as_integer().unwrap() as u8, r[1].as_integer().unwrap() as u8),
                None => "None".into(),
            },
            p.get("risk").and_then(|v| v.as_str()).unwrap_or(""),
            p.get("scale").map_or(100, |v| u8::try_from(v.as_integer().unwrap()).ok().filter(|s| *s <= 100).expect("scale: 0 to 100")),
            p.get("floor").map_or(0, |v| u8::try_from(v.as_integer().unwrap()).unwrap()),
            p.get("channels").map_or(0, |v| u8::try_from(v.as_integer().unwrap()).unwrap()),
            fixed(&start, "start", len_of("start_length")),
            fixed(&before, "before", length),
            fixed(&then, "then", len_of("then_length")),
            fixed(&end, "end", length),
        )
        .unwrap();
    }
    driven.sort_by_key(|d| (d.0, d.1));
    out.push_str("static DRIVEN: &[Driven] = &[\n");
    for (_, _, d) in &driven {
        out.push_str(d);
        out.push('\n');
    }
    out.push_str("];\n");
    out
}
