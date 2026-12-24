//! The game effects, one function per game. Each draws its parts (`draw_parts`) from the game's
//! state (`game`) and its moments (`clock` stamps), with shapes that read on a grid of keys as
//! well as on a strip: stars circling while stunned, a cross while silenced, rings closing in
//! during a teleport, fireworks on a win.

use super::*;

// ─── Shapes and patterns ────────────────────────────────────────────

/// Each part's box as its width over its height, so round shapes stay round in a wide box.
fn aspects(e: &Effect) -> [f32; PARTS] {
    std::array::from_fn(|bit| {
        let [_, _, w, h] = e.place(bit as u8);
        w / h
    })
}

/// (u, v) as distances from the box's centre, in units of its shorter side.
fn centred(u: f32, v: f32, aspect: f32) -> (f32, f32) {
    if aspect >= 1.0 {
        ((u - 0.5) * aspect, v - 0.5)
    } else {
        (u - 0.5, (v - 0.5) / aspect)
    }
}

/// Distance from the box's centre, in units of its shorter side.
fn radius(u: f32, v: f32, aspect: f32) -> f32 {
    let (dx, dy) = centred(u, v, aspect);
    (dx * dx + dy * dy).sqrt()
}

/// 1 at distance 0, easing to 0 at `width` either side.
fn soft(d: f32, width: f32) -> f32 {
    let x = (1.0 - d.abs() / width).max(0.0);
    x * x * (3.0 - 2.0 * x)
}

/// `a` lightened by `b` at strength `v` (each channel added, kept to 255).
fn add(a: Rgb, b: Rgb, v: f32) -> Rgb {
    let v = v.clamp(0.0, 1.0);
    std::array::from_fn(|i| (f32::from(a[i]) + f32::from(b[i]) * v).min(255.0) as u8)
}

/// Where across a bar that fills as `fill` (`FILLS`) the point (u, v) is: 0 at the bottom (or
/// the left for bars filling up or down), 1 at the other side.
fn across(u: f32, v: f32, fill: u16) -> f32 {
    match fill {
        2 | 3 => u,
        _ => 1.0 - v,
    }
}

/// A heartbeat at `bpm`: two beats close together, then a rest; 0 to 1.
fn heartbeat(t: f32, bpm: f32) -> f32 {
    let p = (t * bpm / 60.0).fract();
    soft(p - 0.08, 0.08).max(0.6 * soft(p - 0.3, 0.08))
}

/// Points shimmering now and then on a grid of `cells` (across, down): a share `density` of the
/// cells shimmer, each about `rate` times a second at its own pace; 0 to 1.
fn sparkle(u: f32, v: f32, t: f32, cells: (f32, f32), rate: f32, density: f32) -> f32 {
    let (cx, cy) = ((u * cells.0).floor() as i32, (v * cells.1).floor() as i32);
    let n = noise((cx as u32).wrapping_mul(7919) ^ (cy as u32).wrapping_mul(104_729));
    if noise(n.to_bits()) > density {
        return 0.0;
    }
    let p = (t * rate * (0.6 + 0.8 * n) + n * 13.0).fract();
    soft(p - 0.06, 0.06)
}

/// Drifting fog, 0 to 1.
fn fog(u: f32, v: f32, aspect: f32, t: f32) -> f32 {
    let x = u * aspect;
    0.6 * value_noise(x * 2.5 + t * 0.25, v * 2.5 - t * 0.1)
        + 0.4 * value_noise(x * 6.0 - t * 0.4, v * 6.0 + t * 0.2)
}

/// Near the box's edge: 1 on it, 0 from `width` (of its shorter side) in.
fn rim(u: f32, v: f32, aspect: f32, width: f32) -> f32 {
    let (dx, dy) = centred(u, v, aspect);
    let (hx, hy) = centred(1.0, 1.0, aspect);
    soft((hx - dx.abs()).min(hy - dy.abs()), width)
}

/// Three stars circling the box's centre, each with a short fading trail; 0 to 1.
fn stars(u: f32, v: f32, aspect: f32, t: f32) -> f32 {
    let (dx, dy) = centred(u, v, aspect);
    let (rx, ry) = if aspect >= 1.0 {
        (0.3 * aspect.min(2.0), 0.28)
    } else {
        (0.3, 0.28 / aspect.max(0.5))
    };
    let mut lit = 0.0f32;
    for k in 0..3 {
        for s in 0..4 {
            let a = TAU * (0.6 * t - 0.035 * s as f32 + k as f32 / 3.0);
            let d = ((dx - rx * a.cos()).powi(2) + (dy - ry * a.sin()).powi(2)).sqrt();
            lit = lit.max(soft(d, 0.12 - 0.02 * s as f32) * (1.0 - 0.22 * s as f32));
        }
    }
    lit
}

/// An X from corner to corner; 0 to 1.
fn cross(u: f32, v: f32, width: f32) -> f32 {
    soft((u - v).abs().min((u + v - 1.0).abs()), width)
}

/// Diagonal stripes sliding along; 0 to 1.
fn hatch(u: f32, v: f32, aspect: f32, t: f32) -> f32 {
    soft(
        ((u * aspect + v) * 4.0 - t * 1.5).rem_euclid(1.0) - 0.25,
        0.25,
    )
}

/// Rings spreading out from the centre, fading towards the edge; 0 to 1.
fn ripples(u: f32, v: f32, aspect: f32, t: f32) -> f32 {
    let r = radius(u, v, aspect);
    (0.5 + 0.5 * (TAU * (r * 3.0 - t * 0.8)).cos()) * (1.0 - r).max(0.0)
}

/// Fireworks: three bursts at a time, each a flash then a ring spreading and fading, a new
/// one somewhere else every `every` seconds; 0 to 1.
fn fireworks(u: f32, v: f32, aspect: f32, t: f32, every: f32) -> f32 {
    let (dx, dy) = centred(u, v, aspect);
    let mut lit = 0.0f32;
    for k in 0..3u32 {
        let cycle = t / every + k as f32 / 3.0;
        let (n, age) = (cycle.floor() as u32 * 3 + k, cycle.fract());
        let (ex, ey) = centred(0.15 + 0.7 * noise(n), 0.2 + 0.6 * noise(n ^ 0x5BD1), aspect);
        let r = ((dx - ex).powi(2) + (dy - ey).powi(2)).sqrt();
        let ring = soft(r - 0.45 * age.sqrt(), 0.09) * (1.0 - age * age);
        lit = lit.max(ring).max(soft(r, 0.1) * soft(age, 0.15));
    }
    lit
}

/// Where a level up stamped `at` is: its line's height (1 at the bottom) and strength, while it
/// plays (worked out once a frame: reading the clock for each pixel is slow).
fn levelling(at: f32) -> Option<(f32, f32)> {
    since(at, 1.2).map(|p| (1.0 - p, burst(at, 1.2)))
}

/// A level up (`levelling`): a gold line rising from the bottom over 1.2 s, sparkles falling
/// behind it.
fn level_up(levelling: Option<(f32, f32)>, u: f32, v: f32, t: f32) -> Option<(Rgb, f32)> {
    let (rise, fade) = levelling?;
    let line = soft(v - rise, 0.15) * fade;
    let behind = if v > rise && v < rise + 0.4 {
        0.8 * fade * sparkle(u, v, t, (24.0, 8.0), 4.0, 0.5)
    } else {
        0.0
    };
    let a = line.max(behind);
    (a > 0.0).then_some((mix([255, 190, 40], [255, 245, 200], line * line), a))
}

/// The brightest of `layers` (colour, how much it covers), if any covers anything.
fn top(layers: &[(Rgb, f32)]) -> Option<(Rgb, f32)> {
    layers
        .iter()
        .copied()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .filter(|m| m.1 > 0.0)
}

/// Eased out: quick at first, landing gently; 0 to 1.
fn ease_out(p: f32) -> f32 {
    let q = 1.0 - p.clamp(0.0, 1.0);
    1.0 - q * q * q
}

/// How strongly a moment shows at any LED count: its `envelope` over time (which even a single
/// LED shows as a flash in the moment's colour and rhythm) with `detail` (0 to 1, the shapes a
/// grid of LEDs shows) over it, never below `floor` of the envelope.
fn reads(envelope: f32, detail: f32, floor: f32) -> f32 {
    envelope * (floor + (1.0 - floor) * detail.clamp(0.0, 1.0))
}

/// How far a state that turns on and off shows now, fading in and out (glide `FADES + i`).
fn fade(game: Kind, i: usize, on: bool) -> f32 {
    glide(game, FADES + i, if on { 1.0 } else { 0.0 })
}

/// Seconds since a moment stamped `at` (by `clock`), at the clock second `now`, while under
/// `length`; none before, after, or when it never happened.
fn age(at: f32, now: f32, length: f32) -> Option<f32> {
    let a = now - at;
    (at > 0.0 && (0.0..length).contains(&a)).then_some(a)
}

/// `n` beats `gap` seconds apart from a moment's start, each rising at once and fading over
/// most of the gap; 0 to 1.
fn beats(age: f32, n: u32, gap: f32) -> f32 {
    (0..n).fold(0.0f32, |lit, k| {
        let a = (age - k as f32 * gap) / (gap * 0.85);
        if (0.0..1.0).contains(&a) {
            lit.max((1.0 - a).powi(2) * (a * 20.0).min(1.0))
        } else {
            lit
        }
    })
}

/// A ring spreading from the point `from` of the box (across and down, 0 to 1) `age` seconds
/// after it began, `speed` of the box's shorter side a second, widening and fading over `life`;
/// 0 to 1.
fn ring_from(
    u: f32,
    v: f32,
    aspect: f32,
    from: (f32, f32),
    age: f32,
    speed: f32,
    life: f32,
) -> f32 {
    let (dx, dy) = centred(u, v, aspect);
    let (cx, cy) = centred(from.0, from.1, aspect);
    let r = ((dx - cx).powi(2) + (dy - cy).powi(2)).sqrt();
    let p = (age / life).min(1.0);
    soft(r - age * speed, 0.06 + 0.12 * p) * (1.0 - p) * (1.0 - p)
}

/// A light racing along `x` (0 to 1) with its head at `front` and a fading tail `tail` long; 0
/// to 1.
fn streak(x: f32, front: f32, tail: f32) -> f32 {
    let d = front - x;
    if d < 0.0 {
        soft(d, 0.03)
    } else {
        (1.0 - d / tail).max(0.0).powi(2)
    }
}

/// How far in from the box's nearest edge (u, v) is, in units of its shorter side: 0 on the
/// edge, 0.5 at the centre of a square.
fn inset(u: f32, v: f32, aspect: f32) -> f32 {
    let (dx, dy) = centred(u, v, aspect);
    let (hx, hy) = centred(1.0, 1.0, aspect);
    (hx - dx.abs()).min(hy - dy.abs())
}

/// Fine cracks across the box; 0 to 1.
fn cracks(u: f32, v: f32, aspect: f32) -> f32 {
    soft(value_noise(u * aspect * 5.0, v * 5.0) - 0.5, 0.035)
}

// ─── Bars ───────────────────────────────────────────────────────────

/// A health bar: filled to the health in a colour from `low` to `full`, the health just lost
/// fading out behind it, a heartbeat below a quarter, red when hurt and sparkles rising when
/// healed.
struct Health {
    level: f32,
    trail: f32,
    colour: Rgb,
    hurt: f32,
    healed: f32,
}

impl Health {
    fn new(game: Kind, g: &Game, full: Rgb, low: Rgb, t: f32) -> Health {
        let beat = if g.health < 0.25 {
            0.45 + 0.55 * heartbeat(t, 70.0 + 200.0 * (0.25 - g.health))
        } else {
            1.0
        };
        Health {
            level: g.health,
            trail: glide(game, 4, g.health),
            colour: scale(blend(low, full, g.health), beat),
            hurt: burst(g.hurt_at, 0.4),
            healed: burst(g.healed_at, 1.0),
        }
    }

    /// The colour at `at` along the bar and `v` down its box.
    fn at(&self, at: f32, v: f32, t: f32) -> Option<(Rgb, f32)> {
        if let Some(a) = cover(at, self.level) {
            let flow = 0.8 + 0.2 * value_noise(at * 10.0 - t * 1.5, v * 2.0 + t * 0.4);
            let mut c = mix(scale(self.colour, flow), [255, 0, 0], self.hurt);
            if self.healed > 0.0 {
                let shimmer = sparkle(at, v + t * 0.8, t, (24.0, 6.0), 3.0, 0.6);
                c = add(c, [200, 255, 220], self.healed * shimmer);
            }
            return Some((c, a));
        }
        cover(at, self.trail).map(|a| ([255, 170, 120], a * 0.8))
    }
}

/// A resource bar over `back`: filled to `level` in `colour` with a slow flowing sheen, what
/// was just spent fading out behind it, breathing below a fifth.
fn resource(level: f32, trail: f32, colour: Rgb, back: Rgb, at: f32, v: f32, t: f32) -> Rgb {
    let colour = if level < 0.2 {
        scale(colour, 0.4 + 0.6 * pulse(t, 0.7))
    } else {
        colour
    };
    let flow = 0.75 + 0.25 * value_noise(at * 6.0 - t * 0.8, v * 3.0);
    match (cover(at, level), cover(at, trail)) {
        (Some(a), _) => mix(back, scale(colour, flow), a),
        (None, Some(a)) => mix(back, add(colour, [255; 3], 0.4), 0.6 * a),
        _ => back,
    }
}

// ─── Cooldowns ──────────────────────────────────────────────────────

/// Per Dota 2 cooldown (abilities 0 to 5, items 6 to 11), as f32 bits: the seconds left the
/// game last sent, the `clock` second that arrived, the cooldown's full length, and when it
/// last began and ended.
static COOLDOWNS: [[AtomicU32; 5]; 12] = [const { [const { AtomicU32::new(0) }; 5] }; 12];

/// A cooldown kept in `state` (one of `COOLDOWNS`) with `left` seconds to go as the game last
/// sent it: the share still to wait (0 when ready, counting down smoothly between the whole
/// seconds the game sends), and when it last began and ended (`clock` seconds).
fn cooldown(state: &[AtomicU32; 5], left: f32) -> (f32, f32, f32) {
    let [sent, at, full, began, ended] = state;
    let get = |a: &AtomicU32| f32::from_bits(a.load(Relaxed));
    let now = clock();
    let old = get(sent);
    if left != old {
        if left > old + 0.5 {
            full.store(left.to_bits(), Relaxed);
            began.store(now.to_bits(), Relaxed);
        }
        if left <= 0.0 && old > 0.0 {
            ended.store(now.to_bits(), Relaxed);
        }
        sent.store(left.to_bits(), Relaxed);
        at.store(now.to_bits(), Relaxed);
    }
    let est = (left - (now - get(at))).max(left - 1.0).max(0.0);
    let share = if left > 0.0 {
        (est / get(full).max(left)).min(1.0)
    } else {
        0.0
    };
    (share, get(began), get(ended))
}

// ─── Dota 2 ─────────────────────────────────────────────────────────

/// Dota 2's parts (`Kind::params` names them), each in its box: day and night, health, mana,
/// abilities, items, buffs, disables, death and respawn, teleport, level up, kills and the
/// match result. States fade in and out; each moment flashes the part in its own colour and
/// rhythm (what one LED shows) with its shape over it (what a grid shows). Out of a match: dim
/// when every part is on, else dark.
pub(crate) fn dota(e: &Effect, t: f32, c: &mut Canvas) {
    const D: Kind = Kind::Dota2;
    let g = game(D);
    let tint = |i: usize| e.tint(i);
    if !g.live {
        return idle(e, tint(1), c);
    }
    let ar = aspects(e);
    let now = clock();
    let white = [255; 3];
    let dead = g.respawn > 0.0;
    let has = |bit: u8| !dead && g.status & bit != 0;
    // states, each fading in and out
    let alive = fade(D, 0, !dead);
    let respawning = fade(D, 1, dead);
    let stun = fade(D, 2, !dead && g.stunned);
    let hex = fade(D, 3, has(Game::HEXED));
    let silence = fade(D, 4, has(Game::SILENCED));
    let disarm = fade(D, 5, has(Game::DISARMED));
    let broken = fade(D, 6, has(Game::BROKEN));
    let immune = fade(D, 7, has(Game::MAGIC_IMMUNE));
    let smoke = fade(D, 8, !dead && g.smoked);
    let ended = fade(D, 9, g.winner > 0.0);
    let health = Health::new(D, &g, tint(0), tint(1), t);
    let mana_trail = glide(D, 5, g.mana);
    let cds: [(f32, f32, f32); 12] =
        std::array::from_fn(|i| cooldown(&COOLDOWNS[i], g.cooldowns[i]));
    let (slots, ult) = (
        (g.ability_slots as usize).clamp(1, 6),
        g.ultimate_slot as usize,
    );
    let night = glide(D, 2, if g.night { 1.0 } else { 0.0 });
    // the respawn bar fills towards the respawn
    let done = 1.0 - g.respawn / g.respawn_full.max(g.respawn).max(1.0);
    let won = g.team > 0.0 && g.team == g.winner;
    let winners = if g.winner < 1.5 { tint(14) } else { tint(15) };
    // moments: a cast and a cooldown ending, per slot; a kill, a level up, a teleport
    let cast: [Option<f32>; 12] = std::array::from_fn(|i| age(cds[i].1, now, 0.7));
    let back: [Option<f32>; 12] = std::array::from_fn(|i| age(cds[i].2, now, 0.6));
    let kill = age(g.killed_at, now, 1.0);
    let level = levelling(g.levelled_at);
    let teleport = age(g.teleported_at, now, TELEPORT + 0.7);
    // a slot that was just cast drains white downwards; one just ready pops bright
    let moments = |lit: Rgb, i: usize, up: f32| {
        let mut lit = lit;
        if let Some(a) = cast[i] {
            let p = a / 0.7;
            let drain = cover(up, 1.0 - ease_out(p)).unwrap_or(0.0);
            lit = add(lit, white, 0.85 * drain + 0.3 * (1.0 - p));
        }
        if let Some(a) = back[i] {
            lit = add(lit, white, 0.8 * (1.0 - a / 0.6).powi(2));
        }
        lit
    };
    draw_parts(e, c, [0; 3], |bit, u, v| match bit {
        // by day a warm light from above, at night stars in the dark; night falls from the top
        // with a warm glow along the horizon while it passes
        5 => {
            let sun = 0.7 + 0.3 * (1.0 - v) * value_noise(u * ar[5] * 2.0 + t * 0.1, v * 2.0);
            let stars = sparkle(u, v, t, (32.0, 10.0), 0.4, 0.35);
            let dark = add(tint(11), [200, 215, 255], 0.8 * stars);
            let horizon = night * 1.4 - 0.2;
            let k = ((horizon - v) / 0.25 + 0.5).clamp(0.0, 1.0);
            let glow = soft(v - horizon, 0.15) * 4.0 * night * (1.0 - night);
            let lit = mix(scale(tint(10), sun), dark, k * k * (3.0 - 2.0 * k));
            Some((add(lit, [255, 120, 40], 0.8 * glow), 1.0))
        }
        // the bar's end glows; health just lost burns away in sparks
        0 if alive > 0.0 => {
            let at = along(u, v, e.number(0));
            health.at(at, v, t).map(|(lit, a)| {
                let lit = if at > health.level {
                    let sparks = sparkle(u, v - t * 0.6, t, (40.0, 10.0), 5.0, 0.5);
                    add(lit, [255, 220, 160], 0.6 * sparks)
                } else {
                    add(lit, white, 0.45 * soft(at - health.level, 0.025))
                };
                (lit, a * alive)
            })
        }
        // mana as health: a glowing end, what was just spent dissolving
        1 if alive > 0.0 => {
            let at = along(u, v, e.number(1));
            let mut lit = resource(g.mana, mana_trail, tint(2), tint(3), at, v, t);
            if at < g.mana {
                lit = add(lit, [200, 230, 255], 0.4 * soft(at - g.mana, 0.025));
            } else if at < mana_trail {
                let sparks = sparkle(u, v + t * 0.5, t, (40.0, 10.0), 5.0, 0.5);
                lit = add(lit, [180, 220, 255], 0.6 * sparks);
            }
            Some((lit, alive))
        }
        // abilities: recovering ones fill from the bottom with a glowing edge; the ultimate
        // shimmers with a glint passing while ready
        2 => {
            let at = along(u, v, e.number(2));
            segment(at, slots).map(|i| {
                let colour = if i + 1 == ult { tint(5) } else { tint(4) };
                let up = across(u, v, e.number(2));
                let left = cds[i].0;
                let ready = !dead && g.abilities & 1 << i != 0;
                let lit = match () {
                    _ if dead => scale(colour, 0.06),
                    _ if ready && i + 1 == ult => {
                        let local = (at * slots as f32).fract();
                        let glint = soft(local - ((t * 0.35).fract() * 1.6 - 0.3), 0.12);
                        let shimmer = sparkle(u, v, t, (18.0, 4.0), 1.5, 0.4);
                        let base = scale(colour, 0.75 + 0.25 * pulse(t, 0.5));
                        add(base, white, 0.35 * shimmer + 0.5 * glint)
                    }
                    _ if ready => scale(colour, 0.85 + 0.15 * value_noise(u * 8.0 + t, v * 3.0)),
                    _ if left > 0.0 => {
                        let (base, fill) = (scale(colour, 0.07), 1.0 - left);
                        let lit =
                            cover(up, fill).map_or(base, |a| mix(base, scale(colour, 0.38), a));
                        add(lit, colour, 0.7 * soft(up - fill, 0.03))
                    }
                    _ => scale(colour, 0.06),
                };
                (moments(lit, i, up), 1.0)
            })
        }
        // items as abilities; muted, they are crossed by grey stripes
        3 => segment(along(u, v, e.number(3)), 6).and_then(|i| {
            if g.items_held & 1 << i == 0 {
                return None;
            }
            let up = across(u, v, e.number(3));
            let left = cds[6 + i].0;
            let mut lit = if g.items & 1 << i != 0 {
                scale(tint(6), 0.88 + 0.12 * value_noise(u * 8.0 - t, v * 3.0))
            } else if left > 0.0 {
                let fill = 1.0 - left;
                let lit =
                    cover(up, fill).map_or(tint(7), |a| mix(tint(7), scale(tint(6), 0.45), a));
                add(lit, tint(6), 0.6 * soft(up - fill, 0.03))
            } else {
                tint(7)
            };
            lit = moments(lit, 6 + i, up);
            if g.status & Game::MUTED != 0 && !dead {
                lit = mix(lit, [70, 70, 80], 0.7 * hatch(u, v, ar[3], t));
            }
            Some((lit, 1.0))
        }),
        // magic immune: a golden aura; smoked: drifting fog
        10 if immune > 0.0 || smoke > 0.0 => {
            let gold = if immune > 0.0 {
                let aura = rim(u, v, ar[10], 0.3) * (0.6 + 0.4 * pulse(t, 1.0));
                aura.max(0.5 * sparkle(u, v + t * 0.3, t, (30.0, 10.0), 2.0, 0.3))
            } else {
                0.0
            };
            let mist = if smoke > 0.0 {
                fog(u, v, ar[10], t)
            } else {
                0.0
            };
            top(&[
                (tint(18), immune * (0.25 + 0.75 * gold)),
                (tint(19), smoke * (0.45 + 0.45 * mist)),
            ])
        }
        // stunned: stars circling; hexed: ripples; silenced: a cross; disarmed: stripes; broken:
        // cracks; each fading in and out, the strongest showing
        4 if stun + hex + silence + disarm + broken > 0.0 => {
            // only the patterns of states showing are worked out
            let when = |on: f32, f: &dyn Fn() -> f32| if on > 0.0 { f() } else { 0.0 };
            let s = when(stun, &|| stars(u, v, ar[4], t));
            let rings = when(hex, &|| ripples(u, v, ar[4], t));
            let x = when(silence, &|| cross(u, v, 0.08) * (0.6 + 0.4 * pulse(t, 1.5)));
            let stripes = when(disarm, &|| hatch(u, v, ar[4], t));
            let lines = when(broken, &|| cracks(u, v, ar[4]));
            top(&[
                (
                    add(mix(scale(tint(8), 0.3), tint(8), s), white, s * s * s * 0.5),
                    stun * (0.35 + 0.65 * s),
                ),
                (
                    mix(scale(tint(16), 0.15), tint(16), rings),
                    reads(hex, rings, 0.5),
                ),
                (tint(9), reads(silence, x, 0.25)),
                (tint(17), reads(disarm, stripes, 0.3)),
                ([150, 150, 165], reads(broken, lines, 0.2)),
            ])
        }
        // dead: a dark red bloom, then embers drifting up while the bar fills towards the
        // respawn with a glowing head (quickening in the last three seconds); a golden edge
        // while buyback is ready
        6 if respawning > 0.0 => {
            let at = along(u, v, e.number(4));
            let embers = value_noise(u * ar[6] * 4.0, v * 4.0 + t * 0.5);
            let back = scale(tint(12), 0.06 + 0.14 * embers);
            let fill = match g.respawn < 3.0 {
                true => scale(tint(12), 0.6 + 0.4 * pulse(t, 2.0)),
                false => scale(tint(12), 0.75),
            };
            let mut lit = cover(at, done).map_or(back, |a| mix(back, fill, a));
            if done > 0.0 {
                lit = add(lit, [255, 220, 200], 0.8 * soft(at - done, 0.03));
            }
            lit = add(lit, tint(12), 0.8 * soft(done, 0.05));
            if g.buyback {
                let edge = rim(u, v, ar[6], 0.25) * (0.4 + 0.6 * pulse(t, 0.8));
                lit = add(lit, tint(13), edge);
            }
            Some((lit, respawning))
        }
        // channelling: rings closing in, quickening, over a glow that builds; landing: a burst
        9 => teleport.map(|a| {
            let r = radius(u, v, ar[9]);
            let lit = if a < TELEPORT {
                let built = a / TELEPORT;
                let rings = 0.5 + 0.5 * (TAU * (r * 4.0 + a * (1.0 + 2.0 * built))).cos();
                reads(built, rings * (1.0 - 0.6 * r).max(0.0), 0.35)
            } else {
                let q = (a - TELEPORT) / 0.7;
                reads(1.0 - q, soft(r - ease_out(q) * 0.9, 0.15), 0.5)
            };
            (add(tint(22), white, 0.3 * lit), lit)
        }),
        // a gold line rising with sparkles falling behind it, over a gold glow
        8 => level.map(|(rise, strength)| {
            let line = soft(v - rise, 0.15) * strength;
            let behind = if v > rise && v < rise + 0.4 {
                0.8 * strength * sparkle(u, v, t, (24.0, 8.0), 4.0, 0.5)
            } else {
                0.0
            };
            let lit = line.max(behind).max(0.3 * strength);
            (mix(tint(21), [255, 245, 200], line * line), lit)
        }),
        // a slash across, throwing sparks, over a red flash
        7 => kill.map(|a| {
            let p = a / 1.0;
            let at = ease_out(a / 0.45) * 1.6 - 0.3;
            let slash = if a < 0.45 {
                soft(u - at - (v - 0.5) * 0.5, 0.09)
            } else {
                0.0
            };
            let sparks = sparkle(u + p * 0.2, v, t, (40.0, 12.0), 6.0, 0.4) * soft(u - at, 0.35);
            let lit = slash.max(reads(0.9 * (1.0 - p).powf(1.2), sparks, 0.55));
            (mix(tint(20), white, slash), lit)
        }),
        // your team won: fireworks in its colour; the other team won: its colour falls like a
        // curtain and sweeps by
        11 if ended > 0.0 => {
            if won {
                let f = fireworks(u, v, ar[11], t, 1.4);
                let lit = add(mix(scale(winners, 0.2), winners, f), white, f * f * f * 0.6);
                Some((lit, ended))
            } else {
                let sweep = 0.15 + 0.35 * (0.5 + 0.5 * (u * TAU - t * 2.0).sin());
                Some((
                    scale(winners, sweep),
                    ended * cover(v, ended).unwrap_or(0.0),
                ))
            }
        }
        _ => None,
    })
}

// ─── Counter-Strike 2 ───────────────────────────────────────────────

/// Seconds from a Counter-Strike 2 bomb's plant to its explosion.
const BOMB: f32 = 40.0;

/// How bright the bomb's light is `e` seconds after the plant: short beeps that come faster
/// as the explosion nears (one a second at first, eight a second at the end) over a glow that
/// rises, then steady in the last second; 0 to 1.
fn bomb(e: f32) -> f32 {
    let x = (e / BOMB).clamp(0.0, 1.0);
    // the beeps counted so far: the integral of a rate rising from 1 to 8 a second
    let beeps = e + 70.0 * x.powi(4);
    let beep = (1.0 - beeps.fract() * 6.0).max(0.0);
    (0.08 + 0.3 * x * x)
        .max(beep * beep)
        .max(soft(1.0 - x, 0.03))
}

/// Counter-Strike 2's parts, each in its box, lowest first: the bomb, the health bar, armour,
/// the round's kills, fire, smoke, the round's end (the bomb's blast or defuse, then who won)
/// and a flash over everything. Dim out of
/// a match, or while dead with nothing else to show.
pub(crate) fn counter_strike(e: &Effect, t: f32, c: &mut Canvas) {
    let g = game(Kind::CounterStrike);
    let alive = g.health > 0.0;
    let defused = since(g.defused_at, 2.0);
    let exploded = since(g.exploded_at, 2.5);
    let bomb_shown = g.planted || defused.is_some() || exploded.is_some();
    if !g.live || (!alive && g.winner == 0.0 && !bomb_shown) {
        return idle(e, e.colour2, c);
    }
    let ar = aspects(e);
    let health = Health::new(Kind::CounterStrike, &g, e.colour, e.colour2, t);
    let armour_trail = glide(Kind::CounterStrike, 5, g.armour);
    let beep = match g.planted {
        true if g.planted_at != 0.0 => bomb(clock() - g.planted_at),
        true => 0.4 * pulse(t, 1.0),
        false => 0.0,
    };
    let kills = (g.kills.max(0.0) as usize).min(5);
    let side = |team: f32| if team < 1.5 { e.tint(5) } else { e.tint(6) };
    let new_kill = burst(g.killed_at, 0.8);
    draw_parts(e, c, [0; 3], |bit, u, v| match bit {
        // the bomb beeping faster as the explosion nears
        3 if g.planted => Some((e.tint(2), beep)),
        0 if alive => health.at(along(u, v, e.number(0)), v, t),
        // armour with a sheen passing along it now and then
        4 if alive && (g.armour > 0.0 || armour_trail > 0.0) => {
            let at = along(u, v, e.number(1));
            let sheen = 0.35 * soft((at * 3.0 - t * 0.6).rem_euclid(3.0) - 0.5, 0.25);
            let lit = cover(at, g.armour).map(|a| (add(e.tint(3), [255; 3], sheen), a));
            lit.or_else(|| cover(at, armour_trail).map(|a| ([200, 220, 255], 0.7 * a)))
        }
        // one light per kill this round, the newest flashing; five shimmer through the hues
        5 if alive && kills > 0 => segment(u, 5).filter(|&i| i < kills).map(|i| {
            let lit = match kills {
                5 => blend(e.tint(4), hue(u + t * 0.4), 0.6),
                _ => e.tint(4),
            };
            let new = if i + 1 == kills { new_kill } else { 0.0 };
            (add(lit, [255; 3], new), 1.0)
        }),
        // flames rising, yellow at their hottest
        2 if g.burning > 0.0 => {
            let heat = value_noise(u * ar[2] * 5.0, v * 4.0 + t * 2.5) * (0.3 + 0.9 * v);
            let lit = blend(e.tint(1), [255, 220, 80], (heat - 0.4).max(0.0) * 1.5);
            Some((lit, (g.burning * heat * 1.3).min(1.0)))
        }
        7 if alive && g.smoked => Some((e.tint(7), 0.35 + 0.5 * fog(u, v, ar[7], t))),
        // the bomb exploding: a blast spreading from the centre; defused: a blue wash
        6 if exploded.is_some() || defused.is_some() => {
            let r = radius(u, v, ar[6]);
            if let Some(p) = exploded {
                let front = p * 3.0;
                let lit = if r < front {
                    1.0 - p
                } else {
                    soft(r - front, 0.2)
                };
                Some((blend([255, 250, 220], [255, 80, 0], p * 1.5), lit))
            } else {
                let p = defused.unwrap_or(1.0);
                let lit = if r < p * 2.0 {
                    1.0
                } else {
                    soft(r - p * 2.0, 0.15)
                };
                Some((e.tint(5), lit * (1.0 - p)))
            }
        }
        // the round won: fireworks in your side's colour; lost: the winners' colour, dim
        6 if g.winner > 0.0 => {
            let w = side(g.winner);
            if g.team == g.winner {
                let f = fireworks(u, v, ar[6], t, 1.2);
                Some((
                    add(mix(scale(w, 0.2), w, f), [255; 3], f * f * f * 0.6),
                    1.0,
                ))
            } else {
                Some((scale(w, 0.1 + 0.2 * pulse(t, 0.4)), 1.0))
            }
        }
        1 if g.flashed > 0.0 => Some((e.tint(0), g.flashed)),
        _ => None,
    })
}

// ─── League of Legends ──────────────────────────────────────────────

/// League of Legends' parts, each in its box: health, mana or energy, and level ups. Dead, the
/// health part breathes grey; dim out of a match.
pub(crate) fn league(e: &Effect, t: f32, c: &mut Canvas) {
    let g = game(Kind::League);
    if !g.live {
        return idle(e, e.colour2, c);
    }
    let alive = g.health > 0.0;
    let health = Health::new(Kind::League, &g, e.colour, e.colour2, t);
    let mana_trail = glide(Kind::League, 5, g.mana);
    let dead = scale(grey_to(e.colour2, 0.3), 0.1 + 0.1 * pulse(t, 0.3));
    let level = levelling(g.levelled_at);
    draw_parts(e, c, [0; 3], |bit, u, v| match bit {
        0 if !alive => Some((dead, 1.0)),
        0 => health.at(along(u, v, e.number(0)), v, t),
        1 if alive && (g.mana > 0.0 || mana_trail > 0.0) => {
            let at = along(u, v, e.number(1));
            let lit = resource(g.mana, mana_trail, e.tint(0), [0; 3], at, v, t);
            Some((lit, 1.0))
        }
        2 => level_up(level, u, v, t),
        _ => None,
    })
}

// ─── Forza ──────────────────────────────────────────────────────────

/// The shortest a flash is lit (s): the output's flash limit takes a sixth of a second from dark to
/// full, so a shorter one never gets bright.
const FLASH: f32 = 0.2;

/// Forza's parts, lowest first: speed streaks, the rev lights (segments from the low colour to
/// the redline colour, all flashing past the shift point), the brake light, sliding and a
/// sweep at each gear change. Dim out of a race.
pub(crate) fn forza(e: &Effect, t: f32, c: &mut Canvas) {
    let g = game(Kind::Forza);
    if !g.live {
        return idle(e, e.colour, c);
    }
    let ar = aspects(e);
    let shift = f32::from(e.number(0).min(100)) / 100.0;
    let flash = g.revs > shift && t % (2.0 * FLASH) < FLASH;
    // streaks pass faster with speed, up to about 250 km/h
    let pace = (g.speed / 70.0).min(1.0);
    let gear = since(g.shifted_at, 0.3);
    draw_parts(e, c, [0; 3], |bit, u, v| match bit {
        4 if pace > 0.02 => {
            let streak = value_noise(u * ar[4] * 1.5 + t * pace * 12.0, v * 14.0);
            Some((e.tint(2), ((streak - 0.55) * 4.0).clamp(0.0, 1.0) * pace))
        }
        0 => {
            const LIGHTS: f32 = 12.0;
            segment(u, LIGHTS as usize).map(|i| {
                let lit = (g.revs * LIGHTS - i as f32).clamp(0.0, 1.0);
                let colour = match () {
                    _ if flash && g.revs > 0.98 => [255, 255, 255],
                    _ if flash => e.colour2,
                    _ => blend(e.colour, e.colour2, (i as f32 + 0.5) / LIGHTS),
                };
                (mix(scale(colour, 0.06), colour, lit), 1.0)
            })
        }
        // brighter at the outer edges, as brake lights sit; flickering while the tyres slide
        1 if g.brake > 0.02 => {
            let flicker = if g.slip > 0.3 && (t * 15.0).fract() < 0.5 {
                0.6
            } else {
                1.0
            };
            let edges = 0.6 + 0.4 * (2.0 * u - 1.0).abs();
            Some((e.tint(0), g.brake * edges * flicker))
        }
        // streaks of the sliding colour racing across
        3 if g.slip > 0.02 => {
            let n = value_noise(u * ar[3] * 3.0 + t * 8.0, v * 20.0);
            Some((e.tint(1), g.slip * ((n - 0.3) * 1.6).clamp(0.0, 1.0)))
        }
        2 => gear.map(|p| ([255; 3], 0.8 * soft(u - p * 1.3, 0.15))),
        _ => None,
    })
}

// ─── Flight Simulator ───────────────────────────────────────────────

/// Flight Simulator's parts, lowest first: the navigation lights (red on the left, green on
/// the right), the landing lights, the throttle (segments from the idle colour to the full
/// one), the gear (red while it moves, green once down), the autopilot, the beacon, the
/// strobes and the stall (red) and overspeed (amber) warnings. Each shows while it is switched
/// on or sounding in the aircraft. Dim out of a flight.
pub(crate) fn flight_sim(e: &Effect, t: f32, c: &mut Canvas) {
    let g = game(Kind::FlightSim);
    if !g.live {
        return idle(e, e.colour, c);
    }
    let on = |bit: u8| g.status & bit != 0;
    // the beacon flashes once a second, the strobes every 1.2 s
    let beacon = soft(t.fract() - 0.2, 0.2);
    let strobe = t % 1.2 < FLASH;
    let warn = t % (2.0 * FLASH) < FLASH;
    draw_parts(e, c, [0; 3], |bit, u, v| match bit {
        2 if on(Game::NAV) && u < 0.5 => Some(([255, 20, 20], (1.0 - u / 0.35).clamp(0.0, 1.0))),
        2 if on(Game::NAV) => Some(([20, 255, 60], ((u - 0.65) / 0.35).clamp(0.0, 1.0))),
        5 if on(Game::LANDING) => {
            let d = ((u - 0.5).powi(2) + (v - 0.5).powi(2)).sqrt();
            Some((e.tint(0), (1.0 - d * 1.6).clamp(0.0, 1.0)))
        }
        0 => {
            const STEPS: f32 = 10.0;
            segment(u, STEPS as usize).map(|i| {
                let lit = (g.throttle * STEPS - i as f32).clamp(0.0, 1.0);
                let colour = blend(e.colour, e.colour2, (i as f32 + 0.5) / STEPS);
                (mix(scale(colour, 0.06), colour, lit), 1.0)
            })
        }
        1 if g.gear > 0.01 => segment(u, 3).map(|_| match g.gear >= 0.99 {
            true => ([40, 220, 80], 1.0),
            false => ([255, 40, 30], 1.0),
        }),
        6 if on(Game::AUTOPILOT) => Some((e.tint(1), 0.6 + 0.4 * (t * 1.5).sin())),
        3 if on(Game::BEACON) && beacon > 0.0 => Some(([255, 30, 20], 0.8 * beacon)),
        4 if on(Game::STROBE) && strobe => Some(([255; 3], (2.0 * u - 1.0).powi(2))),
        7 if warn && on(Game::STALL) => Some(([255, 0, 0], 1.0)),
        7 if warn && on(Game::OVERSPEED) => Some(([255, 140, 0], 1.0)),
        _ => None,
    })
}

// ─── Rocket League ──────────────────────────────────────────────────

/// When the match clock last changed, and to what, as f32 bits: the last seconds tick on it.
static CLOCK_TICK: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];

/// Seconds since the match clock changed to `left`, at the clock second `now`.
fn since_tick(left: f32, now: f32) -> f32 {
    let [was, at] = &CLOCK_TICK;
    if f32::from_bits(was.load(Relaxed)) != left {
        was.store(left.to_bits(), Relaxed);
        at.store(now.to_bits(), Relaxed);
    }
    now - f32::from_bits(at.load(Relaxed))
}

/// Rocket League's parts (`Kind::params` names them), each in its box: the pitch in both teams'
/// colours leaning towards the team on the ball, the score, boost (while spectating), ball
/// hits and crossbar hits, the clock's last seconds and overtime, the kickoff, the viewed
/// player's plays and demolitions, goals and the result. `colour` is the blue team, `colour2`
/// orange; the viewed player's team is "yours". Each moment flashes its part in its own colour
/// and rhythm (what one LED shows) with its shape over it (what a grid shows).
pub(crate) fn rocket_league(e: &Effect, t: f32, c: &mut Canvas) {
    const R: Kind = Kind::RocketLeague;
    let g = game(R);
    if !g.live {
        return idle(e, e.colour, c);
    }
    // a team's own colour from the game, unless the effect's two are chosen
    let from_game = |packed: f32| {
        let v = (packed as u32).wrapping_sub(1);
        (e.number(1) == 0 && packed > 0.0).then(|| [(v >> 16) as u8, (v >> 8) as u8, v as u8])
    };
    let side = |n: f32| match n > 1.5 {
        true => from_game(g.orange_colour).unwrap_or(e.colour2),
        false => from_game(g.blue_colour).unwrap_or(e.colour),
    };
    let ar = aspects(e);
    let now = clock();
    let white = [255; 3];
    // the player's team, blue until the game says (`known` then)
    let known = g.team > 0.0;
    let me = if known { g.team } else { 1.0 };
    let (mine, theirs) = (side(me), side(3.0 - me));
    // moments in your colour, lighter than the pitch they light up
    let glow = add(mine, white, 0.35);
    // the team on the ball: 1 yours, -1 the other, 0 no one yet; the pitch leans over slowly
    let on_ball = match g.ball_team {
        b if b == me => 1.0,
        b if b > 0.0 => -1.0,
        _ => 0.0,
    };
    let lean = glide(R, FADES + 12, on_ball);
    let replay = fade(R, 0, g.replay);
    let overtime = fade(R, 1, g.overtime && g.winner == 0.0);
    let ended = fade(R, 2, g.winner > 0.0);
    let spectating = fade(R, 3, g.boost > 0.0 || g.boosting);
    let boosting = fade(R, 4, g.boosting);
    let supersonic = fade(R, 5, g.supersonic);
    let won = g.winner > 0.0 && (g.winner == me || !known);
    let boost_trail = glide(R, 4, g.health);
    let tick = since_tick(g.clock_left, now);
    let counting = !g.overtime && g.winner == 0.0 && !g.replay && g.clock_left > 0.0;
    let hit = age(g.hit_at, now, 0.7);
    let crossbar = age(g.crossbar_at, now, 1.2);
    let kickoff = age(g.kickoff_at, now, 3.0);
    let go = age(g.round_at, now, 0.9);
    let goal = age(g.goal_at, now, 4.0);
    let blast = age(g.replay_end_at, now, 1.0);
    let play = age(g.play_at, now, 1.6);
    let demolished = age(g.demolished_at, now, 3.4);
    draw_parts(e, c, [0; 3], |bit, u, v| match bit {
        // both colours across the pitch, yours on the left; the line between them moves
        // towards the other side while your team has the ball, with streaks flowing faster as
        // the ball speeds up; a replay turns it grey with lines rolling by
        0 => {
            let split = 0.5 + 0.28 * lean;
            let k = ((u - split) / 0.18 + 0.5).clamp(0.0, 1.0);
            let mut base = mix(mine, theirs, k * k * (3.0 - 2.0 * k));
            base = mix(
                base,
                if lean > 0.0 { mine } else { theirs },
                0.3 * lean.abs(),
            );
            let pace = (0.3 + 2.5 * g.ball_speed) * if lean < 0.0 { -1.0 } else { 1.0 };
            let flow = value_noise(u * ar[0] * 3.0 - t * pace, v * 2.5 + t * 0.1);
            let mut lit = scale(base, 0.15 + 0.14 * flow + 0.1 * g.ball_speed);
            if replay > 0.0 {
                let lines = soft((v * 8.0 - t * 1.5).rem_euclid(1.0) - 0.5, 0.15);
                lit = mix(
                    lit,
                    add(grey_to(lit, 0.2), white, 0.08 * lines),
                    0.7 * replay,
                );
            }
            Some((lit, 1.0))
        }
        // your goals from the left, the other team's from the right, five places each; the
        // newest pops in
        8 => segment(u, 10).map(|i| {
            let (ours, n, at) = if i < 5 {
                (true, g.score, i)
            } else {
                (false, g.score_other, 9 - i)
            };
            let colour = if ours { mine } else { theirs };
            let scored = at as f32 + 1.0 <= n.min(5.0);
            let newest = at as f32 + 1.0 == n.min(5.0) && (g.goal_team == me) == ours;
            let pop = goal
                .filter(|_| newest)
                .map_or(0.0, |a| (1.0 - a / 1.2).max(0.0).powi(2));
            let lit = if scored {
                scale(colour, 0.85)
            } else {
                scale(colour, 0.07)
            };
            (add(lit, white, 0.8 * pop), 1.0)
        }),
        // boost, sent only while spectating: a bar of flowing flame, faster and brighter while
        // boosting, white streaks when supersonic, breathing when nearly empty
        1 if spectating > 0.0 => {
            let at = along(u, v, e.number(0));
            let fire = 0.7 + 0.3 * value_noise(at * 8.0 - t * (3.0 + 6.0 * boosting), v * 2.0);
            let lit = if g.health < 0.15 {
                scale(mine, 0.4 + 0.6 * pulse(t, 1.2))
            } else {
                scale(add(mine, white, 0.15 + 0.25 * boosting), fire)
            };
            let streaks =
                ((value_noise(u * ar[1] * 2.0 - t * 6.0, v * 10.0) - 0.6) * 4.0).clamp(0.0, 1.0);
            let lit = add(
                lit,
                white,
                supersonic * streaks + 0.45 * soft(at - g.health, 0.025),
            );
            cover(at, g.health)
                .map(|a| (lit, a * spectating))
                .or_else(|| {
                    cover(at, boost_trail).map(|a| (add(mine, white, 0.5), 0.6 * a * spectating))
                })
        }
        // a ball hit: a ring in the hitter's colour, as strong as the hit, white at its heart
        // when it was yours; the crossbar: a white jolt, then ringing
        6 => {
            let ring = hit.map_or(([0; 3], 0.0), |a| {
                let strength = 0.35 + 0.65 * g.hit_power;
                let r = ring_from(u, v, ar[6], (0.5, 0.5), a, 1.6, 0.7);
                let colour = add(side(g.hit_team), white, if g.hit_mine { 0.45 } else { 0.0 });
                (colour, strength * reads((1.0 - a / 0.7).powi(2), r, 0.3))
            });
            let clang = crossbar.map_or(([0; 3], 0.0), |a| {
                let jolt = (1.0 - a / 0.15).max(0.0);
                let ringing = (0.5 + 0.5 * (TAU * 14.0 * a).sin()) * (-3.0 * a).exp();
                let bar = soft(inset(u, v, ar[6]), 0.12);
                let strength = 0.5 + 0.5 * g.crossbar_power;
                (e.tint(0), jolt.max(strength * reads(ringing, bar, 0.35)))
            });
            top(&[ring, clang])
        }
        // overtime: a heartbeat in your colour with a light sweeping through; the last ten
        // seconds: an edge closing in on each tick, more urgent and redder towards zero; the
        // twenty before them a faint tick at the edge
        3 => {
            if overtime > 0.0 {
                let band = soft((u * ar[3] - t * 0.4).rem_euclid(2.0) - 1.0, 0.3);
                let beat = 0.25 + 0.45 * heartbeat(t, 70.0);
                return Some((
                    add(mine, white, 0.2 * band),
                    overtime * reads(beat, band, 0.6),
                ));
            }
            if !counting || g.clock_left > 30.0 {
                return None;
            }
            let edge = inset(u, v, ar[3]);
            if g.clock_left > 10.0 {
                let lit = 0.18 * (1.0 - tick * 2.0).max(0.0) * soft(edge, 0.08);
                return Some((e.tint(4), lit));
            }
            let urgency = 1.0 - g.clock_left / 10.0;
            let band = soft(edge - ease_out(tick) * 0.5, 0.07);
            let envelope = (1.0 - tick).max(0.0).powi(2) * (0.5 + 0.5 * urgency);
            Some((
                mix(e.tint(4), [255, 50, 30], urgency),
                reads(envelope, band, 0.35),
            ))
        }
        // the countdown: a band closing in from the edges on each of its three seconds, white
        // turning to your colour; the round starting: a burst from the centre
        5 => {
            let count = kickoff.map_or(([0; 3], 0.0), |a| {
                let (k, f) = (a.floor(), a.fract());
                let band = soft(inset(u, v, ar[5]) - ease_out(f) * 0.5, 0.1);
                (
                    mix(white, glow, 0.3 * k),
                    reads((1.0 - f).powf(1.5), band, 0.45),
                )
            });
            let burst = go.map_or(([0; 3], 0.0), |a| {
                let p = a / 0.9;
                let ring = ring_from(u, v, ar[5], (0.5, 0.5), a, 2.0, 0.9);
                (
                    add(glow, white, 0.5 * (1.0 - p)),
                    reads((1.0 - p).powi(2), ring, 0.6),
                )
            });
            top(&[count, burst])
        }
        // the viewed player demolished: dark with red embers, then refilling from the bottom;
        // a shot races across; a save raises a shield (three beats and gold for an epic one);
        // an assist sends two rings to meet; a demolition shatters into sparks
        7 => {
            if let Some(a) = demolished {
                let embers = sparkle(u, v + a * 0.3, t, (30.0, 10.0), 1.5, 0.4);
                let flash = (1.0 - a / 0.15).max(0.0);
                let back = ((a - 2.8) / 0.6).clamp(0.0, 1.0);
                let refill = cover(1.0 - v, ease_out(back)).unwrap_or(0.0);
                let lit = add(scale([255, 40, 20], 0.5 * embers), white, flash);
                let lit = mix(lit, glow, refill);
                return Some((
                    lit,
                    (0.9 * (1.0 - back)).max(flash).max(refill * (1.0 - back)),
                ));
            }
            let a = play?;
            let colour = |slot: usize| e.tint(slot);
            match g.play {
                Game::SHOT => {
                    let s = streak(u, ease_out(a / 0.7) * 1.3 - 0.15, 0.5) * soft(v - 0.5, 0.35);
                    let env = (1.0 - a / 1.0).max(0.0).powf(1.5);
                    Some((add(glow, white, 0.5 * s), reads(env, s, 0.4)))
                }
                Game::SAVE | Game::EPIC_SAVE => {
                    let epic = g.play == Game::EPIC_SAVE;
                    let top_edge = 1.0 - 0.45 * ease_out(a / 0.3);
                    let wall: f32 = if v > top_edge { 0.8 } else { 0.0 };
                    let edge = soft(v - top_edge, 0.05);
                    let hold = 0.4 * (1.0 - a / 1.6).max(0.0);
                    let env = beats(a, if epic { 3 } else { 2 }, 0.35).max(hold);
                    let gold = if epic {
                        sparkle(u, v, t, (30.0, 10.0), 4.0, 0.4)
                    } else {
                        0.0
                    };
                    let lit = add(add(colour(1), white, 0.6 * edge), [255, 200, 60], gold);
                    Some((lit, reads(env, wall.max(edge).max(gold), 0.5)))
                }
                Game::ASSIST => {
                    let left = ring_from(u, v, ar[7], (0.15, 0.5), a, 0.8, 1.0);
                    let right = ring_from(u, v, ar[7], (0.85, 0.5), a, 0.8, 1.0);
                    let env = (1.0 - a / 1.0).max(0.0).powi(2);
                    Some((
                        glow,
                        reads(beats(a, 2, 0.3).max(env), left.max(right), 0.45),
                    ))
                }
                Game::DEMOLITION => {
                    let flash = (1.0 - a / 0.12).max(0.0);
                    let ring = ring_from(u, v, ar[7], (0.5, 0.5), a, 1.2, 1.2);
                    let shards = ring * sparkle(u, v, t, (40.0, 14.0), 8.0, 0.6);
                    let env = (1.0 - a / 1.2).max(0.0).powi(2);
                    Some((
                        add(colour(3), white, flash),
                        flash.max(reads(env, shards.max(ring * 0.5), 0.35)),
                    ))
                }
                _ => None,
            }
        }
        // a goal for your team: three beats with rings spreading and confetti falling (gold when
        // you scored); against: the other colour wipes in from the right, holds, then falls
        // away; the replay ending: the ball exploding in the scorer's colour
        2 => {
            if let Some(a) = blast {
                let p = a / 1.0;
                let ring = ring_from(u, v, ar[2], (0.5, 0.5), a, 1.8, 1.0);
                let lit = add(side(g.goal_team), white, 0.6 * (1.0 - p));
                return Some((lit, reads((1.0 - p).powi(2), ring, 0.5)));
            }
            let a = goal?;
            let strength = 0.6 + 0.4 * g.goal_power;
            // celebrated in the scorer's colour; a goal with the player's team not known yet
            // is celebrated too
            if g.goal_team == me || !known {
                let glow = add(side(g.goal_team), white, 0.35);
                let rings = (0..3).fold(0.0f32, |r, k| {
                    let ak = a - k as f32 * 0.55;
                    if ak < 0.0 {
                        r
                    } else {
                        r.max(ring_from(u, v, ar[2], (0.5, 0.5), ak, 1.2, 1.5))
                    }
                });
                let confetti = sparkle(u, v - a * 0.25, t, (36.0, 12.0), 3.0, 0.35);
                let env = beats(a, 3, 0.55).max(0.7 * (1.0 - a / 4.0).max(0.0).powf(1.2));
                let core = (1.0 - a / 0.3).max(0.0);
                let gold = if g.goal_mine { confetti } else { 0.0 };
                let lit = add(add(glow, white, 0.5 * rings + core), [255, 200, 60], gold);
                Some((
                    lit,
                    strength * reads(env, rings.max(confetti), 0.7).max(core),
                ))
            } else {
                let wipe = cover(1.0 - u, ease_out(a / 0.5)).unwrap_or(0.0);
                let fall =
                    cover(1.0 - v, 1.0 - ease_out(((a - 1.5) / 2.5).max(0.0))).unwrap_or(0.0);
                Some((scale(side(g.goal_team), 0.8), strength * 0.75 * wipe * fall))
            }
        }
        // won: fireworks in your colour with gold; lost: the winners' colour in slow falling
        // stripes
        4 if ended > 0.0 => {
            if won {
                let f = fireworks(u, v, ar[4], t, 1.3);
                let ours = side(g.winner);
                let lit = add(mix(scale(ours, 0.2), ours, f), e.tint(5), f * f * f * 0.7);
                Some((lit, ended))
            } else {
                let stripes = 0.5 + 0.5 * (TAU * (v * 3.0 - t * 0.3)).sin();
                Some((scale(side(g.winner), 0.12 + 0.18 * stripes), ended))
            }
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cooldowns_count_down_between_posts_and_bombs_beep_faster() {
        let state = [const { AtomicU32::new(0) }; 5];
        // a moment stamped at the clock's very start reads as none
        clock();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let (share, began, _) = cooldown(&state, 10.0);
        assert!(share > 0.99 && began > 0.0, "a new cooldown starts full");
        let start = std::time::Instant::now();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let (share, ..) = cooldown(&state, 10.0);
        let want = 1.0 - start.elapsed().as_secs_f32() / 10.0;
        assert!(
            share < 0.99 && (share - want).abs() < 0.01,
            "counts down between posts: {share}, about {want}"
        );
        let (share, _, ended) = cooldown(&state, 0.0);
        assert!(share == 0.0 && ended > 0.0, "ready");
        // beeps: one in a second at first, about seven a second near the end
        let count = |from: f32| {
            (0..1000)
                .map(|i| bomb(from + i as f32 / 1000.0))
                .collect::<Vec<_>>()
                .windows(2)
                .filter(|w| w[1] > 0.5 && w[0] <= 0.5)
                .count()
        };
        assert_eq!(count(0.5), 1);
        assert!((6..=8).contains(&count(38.0)), "{}", count(38.0));
        assert_eq!(bomb(40.0), 1.0, "steady at the end");
        assert_eq!((cross(0.5, 0.5, 0.1), cross(0.9, 0.5, 0.1)), (1.0, 0.0));
    }
}
