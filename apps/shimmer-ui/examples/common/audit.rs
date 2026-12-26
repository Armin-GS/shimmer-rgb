//! Looks over a page's elements for the faults an eye catches late: a part against its parent's
//! edge, two controls that touch or overlap, neighbours a few pixels out of line, a shadow cut off
//! by a scrolling region, one such region inside another, and a control below the window's end.

use i_slint_backend_testing::{ElementHandle, ElementQuery};
use slint::ComponentHandle;

#[derive(Clone, Debug)]
struct Part {
    kind: String,
    name: String,
    /// Left, top, right, bottom.
    at: [f32; 4],
    /// Stands in a sheet over the page.
    above: bool,
    /// The innermost row or card around it, by place in the list.
    row: Option<usize>,
}

/// What holds others: they keep `EDGE` from its sides.
const HOLDERS: &[&str] = &[
    "Card",
    "ListItem",
    "LayerRow",
    "RuleRow",
    "DeviceTile",
    "GameRow",
    "FoundRow",
    "PartRow",
    "Floating",
];
/// What is pressed or typed into.
const CONTROLS: &[&str] = &[
    "Button",
    "IconButton",
    "HoldButton",
    "TimedButton",
    "ComboBox",
    "LineEdit",
    "SpinBox",
    "CheckBox",
    "Switch",
    "Chip",
    "Slider",
    "ListItem",
    "LayerRow",
    "RuleRow",
    "DeviceTile",
    "GameRow",
    "FoundRow",
    "Card",
    "Text",
];
const EDGE: f32 = 4.0;
const GAP: f32 = 4.0;
/// How far the shadow of a control and of a card reaches (`ui/components/surfaces.slint`).
const SHADE: f32 = 10.0;
const CARD_SHADE: f32 = 21.0;

fn kind_of(e: &ElementHandle) -> Option<String> {
    let mut all: Vec<String> = e.type_name().into_iter().map(|t| t.to_string()).collect();
    all.extend(e.bases().into_iter().flatten().map(|b| b.to_string()));
    let known = |t: &&String| CONTROLS.contains(&t.as_str()) || HOLDERS.contains(&t.as_str());
    all.iter().find(known).cloned()
}

fn inside(a: &Part, b: &Part) -> bool {
    let (x, y) = ((a.at[0] + a.at[2]) / 2.0, (a.at[1] + a.at[3]) / 2.0);
    let area = |p: &Part| (p.at[2] - p.at[0]) * (p.at[3] - p.at[1]);
    area(b) > area(a) * 1.01 && x > b.at[0] && x < b.at[2] && y > b.at[1] && y < b.at[3]
}

fn rect(e: &ElementHandle) -> [f32; 4] {
    let (p, s) = (e.absolute_position(), e.size());
    [p.x, p.y, p.x + s.width, p.y + s.height]
}

fn inside_of(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] >= b[0] - 0.5 && a[2] <= b[2] + 0.5 && a[1] >= b[1] - 0.5 && a[3] <= b[3] + 0.5
}

fn is(e: &ElementHandle, kind: &str) -> bool {
    e.type_name().is_some_and(|t| t == kind) || e.bases().into_iter().flatten().any(|b| b == kind)
}

fn is_row(row: Option<usize>, parts: &[Part]) -> bool {
    row.is_some_and(|r| !matches!(parts[r].kind.as_str(), "Card" | "Floating"))
}

/// The faults of what `ui` shows, a line each.
pub fn faults<T: ComponentHandle>(ui: &T) -> Vec<String> {
    let all = ElementQuery::from_root(ui).match_descendants().find_all();
    let held = |kind: &str| -> Vec<([f32; 4], [f32; 4])> {
        let holders = all.iter().filter(|e| is(e, kind));
        holders
            .flat_map(|h| {
                h.query_descendants()
                    .find_all()
                    .into_iter()
                    .map(move |e| (rect(&e), rect(h)))
            })
            .collect()
    };
    let scrolled = held("ScrollView");
    let sheets = [held("Floating"), held("FirstRun")].concat();
    // scrolled out of sight
    let hidden = |at: &[f32; 4]| {
        scrolled.iter().any(|(r, v)| {
            r == at && (0..2).any(|i| at[i] < v[i] - 0.5 || at[i + 2] > v[i + 2] + 0.5)
        })
    };
    let mut out = Vec::new();
    let views: Vec<&ElementHandle> = all
        .iter()
        .filter(|e| is(e, "ScrollView") && e.computed_opacity() > 0.0)
        .collect();
    for v in &views {
        let at = rect(v);
        for e in v.query_descendants().find_all() {
            let r = rect(&e);
            if r[2] <= r[0] || r[3] <= r[1] {
                continue;
            }
            // lists that open over the page and rows that scroll sideways are regions of their own
            if is(&e, "ScrollView") && r != at && r[3] - r[1] > 80.0 && inside_of(&r, &at) {
                out.push(format!(
                    "nested: a scrolling region at {:.0},{:.0} in one at {:.0},{:.0}",
                    r[0], r[1], at[0], at[1]
                ));
            }
            if is(&e, "Raised") && inside_of(&r, &at) {
                let room = (r[0] - at[0]).min(at[2] - r[2]);
                let reach = if r[3] - r[1] > 90.0 {
                    CARD_SHADE
                } else {
                    SHADE
                };
                if room < reach - 0.5 {
                    out.push(format!(
                        "shadow {room:.0}: {:.0}x{:.0} at {:.0},{:.0}",
                        r[2] - r[0],
                        r[3] - r[1],
                        r[0],
                        r[1]
                    ));
                }
            }
        }
    }
    let end = ui.window().size().height as f32 / ui.window().scale_factor();
    let mut parts: Vec<Part> = all
        .iter()
        .filter(|e| e.computed_opacity() > 0.0)
        .filter_map(|e| {
            let at = rect(e);
            (at[2] > at[0] + 1.0 && at[3] > at[1] + 1.0 && !hidden(&at)).then_some(())?;
            Some(Part {
                kind: kind_of(e)?,
                name: e
                    .accessible_label()
                    .or(e.id())
                    .unwrap_or_default()
                    .to_string(),
                at,
                above: is(e, "Floating") || sheets.iter().any(|(r, _)| *r == at),
                row: None,
            })
        })
        .collect();
    // an element made of others is found once for each of them
    let mut once: Vec<Part> = Vec::new();
    for p in parts.drain(..) {
        let same = |o: &&mut Part| o.at == p.at && (o.kind == p.kind || p.kind == "Text");
        match once.iter_mut().find(same) {
            Some(o) if o.name.contains("::") => o.name = p.name,
            Some(_) => {}
            None => once.push(p),
        }
    }
    let mut parts = once;
    let area = |p: &Part| (p.at[2] - p.at[0]) * (p.at[3] - p.at[1]);
    for i in 0..parts.len() {
        parts[i].row = (0..parts.len())
            .filter(|&j| {
                HOLDERS.contains(&parts[j].kind.as_str())
                    && parts[j].above == parts[i].above
                    && inside(&parts[i], &parts[j])
            })
            .min_by(|&p, &q| area(&parts[p]).total_cmp(&area(&parts[q])));
    }
    let parts = parts;
    let say = |p: &Part| {
        let name: String = p.name.chars().take(28).collect();
        format!(
            "{} \"{name}\" at {:.0},{:.0} {:.0}x{:.0}",
            p.kind,
            p.at[0],
            p.at[1],
            p.at[2] - p.at[0],
            p.at[3] - p.at[1]
        )
    };
    for (i, a) in parts.iter().enumerate() {
        if a.at[3] > end + 0.5 && a.kind != "Text" {
            out.push(format!("below the window: {}", say(a)));
        }
        if let Some(h) = a.row.map(|r| &parts[r]) {
            let room = [
                a.at[0] - h.at[0],
                a.at[1] - h.at[1],
                h.at[2] - a.at[2],
                h.at[3] - a.at[3],
            ];
            // a line of text, or the click area of a checkbox, may be as tall as its row; what
            // counts is its sides
            let step = if matches!(a.kind.as_str(), "Text" | "CheckBox") {
                2
            } else {
                1
            };
            let least = room.iter().copied().step_by(step).fold(f32::MAX, f32::min);
            if least < EDGE - 0.5 {
                out.push(format!("edge {least:.0}: {} in {}", say(a), say(h)));
            }
        }
        for b in &parts[i + 1..] {
            // a text's own box says little about where its letters are
            if a.kind == "Text" || b.kind == "Text" {
                continue;
            }
            // a row is held against its neighbours as a whole, not part by part
            let apart = a.row != b.row && (is_row(a.row, &parts) || is_row(b.row, &parts));
            if a.above != b.above || apart || inside(a, b) || inside(b, a) {
                continue;
            }
            let over = |i: usize| a.at[i + 2].min(b.at[i + 2]) - a.at[i].max(b.at[i]);
            let (x, y) = (over(0), over(1));
            if x > 0.5 && y > 0.5 {
                out.push(format!("overlap {x:.0}x{y:.0}: {} and {}", say(a), say(b)));
            } else if (y > 0.5 && x > -GAP + 0.5) || (x > 0.5 && y > -GAP + 0.5) {
                out.push(format!("gap {:.0}: {} and {}", -x.min(y), say(a), say(b)));
            } else if y > 0.0 {
                // in one row: on one line, unless one is much taller
                let (ha, hb) = (a.at[3] - a.at[1], b.at[3] - b.at[1]);
                let off = ((a.at[1] + a.at[3]) - (b.at[1] + b.at[3])).abs() / 2.0;
                if ha.max(hb) < 48.0 && x > -40.0 && off > 0.6 && off < 9.0 {
                    out.push(format!("line {off:.0}: {} and {}", say(a), say(b)));
                }
            } else if x > 0.0 && y > -40.0 {
                // one under the other: one left edge
                let off = (a.at[0] - b.at[0]).abs();
                if off > 0.6 && off < 6.0 {
                    out.push(format!("left {off:.0}: {} and {}", say(a), say(b)));
                }
            }
        }
    }
    out
}
