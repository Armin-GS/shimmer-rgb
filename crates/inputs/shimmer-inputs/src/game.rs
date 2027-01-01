//! Valve's game state integration for Counter-Strike 2 and Dota 2: the game posts the player's
//! state as JSON over HTTP to a port on this PC, as its config file in the game's folder tells it
//! (`install` writes that file). Only posts carrying this PC's token are read, and only the
//! player's own health and the few states the effects show; nothing is sent to the game and no
//! game process is touched. The port is open only while an effect follows a game.

use serde_json::Value;
use shimmer_effects::{Game, Kind, clock, posted, set_game};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// The port on 127.0.0.1 the game posts to.
pub const PORT: u16 = if cfg!(feature = "sim") { 39470 } else { 29470 };
/// Largest post read; the game's posts are a few kilobytes.
const MAX_POST: usize = 64 * 1024;
/// The game repeats its state at least this often during a match (`heartbeat` in the config);
/// with nothing for longer the match is over or the game closed.
const QUIET: Duration = Duration::from_secs(15);

static TOKEN: Mutex<String> = Mutex::new(String::new());
static ASKED: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);

/// The token the game's posts must carry (from the config file `install` wrote).
pub fn set_token(token: &str) {
    *TOKEN.lock().unwrap() = token.into();
}

/// Keeps the port open for about the next second (opening it if needed).
pub fn want() {
    ASKED.store(true, Relaxed);
    crate::ask(crate::GAMES);
    if !STARTED.swap(true, Relaxed) {
        let _ = std::thread::Builder::new().name("game".into()).spawn(serve);
    }
}

fn serve() {
    let mut told = false;
    loop {
        if ASKED.swap(false, Relaxed) {
            if let Err(e) = listen() {
                if !told {
                    told = true;
                    if let Some(report) = crate::REPORT.get() {
                        report(format!("Game state cannot be received on port {PORT}: {e}"));
                    }
                }
                std::thread::sleep(Duration::from_secs(5));
            }
            clear();
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Both games' states back to "no match".
fn clear() {
    set_game(Kind::CounterStrike, Game::default());
    set_game(Kind::Dota2, Game::default());
}

/// Reads posts until no frame asked for a second.
fn listen() -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, PORT))?;
    listener.set_nonblocking(true)?;
    let (mut asked_at, mut heard_at) = (Instant::now(), None::<Instant>);
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some((kind, g)) = receive(stream).ok().flatten() {
                    let g = match kind {
                        Kind::Dota2 | Kind::CounterStrike => moments(&posted(kind), g, clock()),
                        _ => g,
                    };
                    set_game(kind, g);
                    heard_at = Some(Instant::now());
                }
                continue;
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        }
        let now = Instant::now();
        if ASKED.swap(false, Relaxed) {
            asked_at = now;
        } else if now - asked_at > Duration::from_secs(1) {
            return Ok(());
        }
        if heard_at.is_some_and(|t| now - t > QUIET) {
            heard_at = None;
            clear();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Reads one HTTP post, answers it, and returns the state it carries if it is the game's.
fn receive(mut stream: TcpStream) -> io::Result<Option<(Kind, Game)>> {
    let Some(body) = read_post(&mut stream)? else {
        return Ok(None);
    };
    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
    Ok(state(&body, &TOKEN.lock().unwrap()))
}

/// The body of an HTTP post; none when it is too large or cut short.
pub(crate) fn read_post(stream: &mut TcpStream) -> io::Result<Option<Vec<u8>>> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut buf = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 || buf.len() + n > MAX_POST {
            return Ok(None);
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let total = (end + 4).saturating_add(content_length(&buf[..end]).unwrap_or(0));
            if total > MAX_POST {
                return Ok(None);
            }
            while buf.len() < total {
                let n = stream.read(&mut chunk)?;
                if n == 0 {
                    return Ok(None);
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            return Ok(Some(buf[end + 4..total].to_vec()));
        }
    }
}

fn content_length(head: &[u8]) -> Option<usize> {
    let head = std::str::from_utf8(head).ok()?;
    head.lines().find_map(|l| {
        let (name, value) = l.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("content-length")
            .then(|| value.trim().parse().ok())?
    })
}

/// The game and state in a post, if it carries `token` (never an empty one). Counter-Strike 2 and
/// Dota 2 are told apart by Steam's app id. Spectating someone else counts as dead.
pub fn state(body: &[u8], token: &str) -> Option<(Kind, Game)> {
    let v: Value = serde_json::from_slice(body).ok()?;
    if token.is_empty() || v["auth"]["token"].as_str() != Some(token) {
        return None;
    }
    if v["provider"]["appid"] == 570 {
        return Some((Kind::Dota2, dota(&v)));
    }
    let p = &v["player"]["state"];
    let share =
        |key: &str, full: f64| (p[key].as_f64().unwrap_or(0.0) / full).clamp(0.0, 1.0) as f32;
    let own =
        v["provider"]["steamid"].is_string() && v["provider"]["steamid"] == v["player"]["steamid"];
    let live = v["map"].is_object() || p.is_object();
    let round = &v["round"];
    let side = |name: &Value| match name.as_str() {
        Some("CT") => 1.0,
        Some("T") => 2.0,
        _ => 0.0,
    };
    // while the bomb is defused or exploded this round; `moments` stamps when it began
    let bomb = |state: &str| if round["bomb"] == state { 1.0 } else { 0.0 };
    let mine = |key: &str, full: f64| if own { share(key, full) } else { 0.0 };
    Some((
        Kind::CounterStrike,
        Game {
            live,
            health: mine("health", 100.0),
            flashed: mine("flashed", 255.0),
            burning: mine("burning", 255.0),
            armour: mine("armor", 100.0),
            smoked: mine("smoked", 255.0) > 0.0,
            kills: if own {
                p["round_kills"].as_f64().unwrap_or(0.0) as f32
            } else {
                0.0
            },
            planted: round["bomb"] == "planted",
            defused_at: bomb("defused"),
            exploded_at: bomb("exploded"),
            team: side(&v["player"]["team"]),
            winner: if round["phase"] == "over" {
                side(&round["win_team"])
            } else {
                0.0
            },
            ..Game::default()
        },
    ))
}

/// Dota 2 sends the player's own hero as one object; while spectating it is split by team and
/// has no `health_percent`. Abilities are `ability0` on, items `slot0` to `slot5` (an empty
/// slot is named "empty"); an ability is ready when it can be cast, an item when it is there and
/// off cooldown.
fn dota(v: &Value) -> Game {
    let (h, p) = (&v["hero"], &v["player"]);
    let share = |key: &str| (h[key].as_f64().unwrap_or(0.0) / 100.0).clamp(0.0, 1.0) as f32;
    let number = |o: &Value, key: &str| o[key].as_f64().unwrap_or(0.0);
    let alive = h["alive"] == true;
    let bits =
        |ready: &dyn Fn(usize) -> bool| (0..6).filter(|&i| ready(i)).fold(0u8, |b, i| b | 1 << i);
    let ability = |i: usize| &v["abilities"][format!("ability{i}")];
    let item = |i: usize| &v["items"][format!("slot{i}")];
    let castable = |a: &Value| a["can_cast"] == true && number(a, "level") > 0.0;
    let team = |name: &Value| match name.as_str() {
        Some("radiant") => 1.0,
        Some("dire") => 2.0,
        _ => 0.0,
    };
    let held = |i: usize| item(i)["name"].as_str().is_some_and(|n| n != "empty");
    let states = [
        ("silenced", Game::SILENCED),
        ("hexed", Game::HEXED),
        ("disarmed", Game::DISARMED),
        ("muted", Game::MUTED),
        ("magicimmune", Game::MAGIC_IMMUNE),
        ("break", Game::BROKEN),
    ];
    Game {
        live: v["map"].is_object(),
        health: if alive { share("health_percent") } else { 0.0 },
        mana: if alive { share("mana_percent") } else { 0.0 },
        stunned: alive && h["stunned"] == true,
        night: v["map"]["daytime"] == false,
        respawn: if alive {
            0.0
        } else {
            number(h, "respawn_seconds") as f32
        },
        buyback: number(h, "buyback_cooldown") == 0.0
            && number(p, "gold") >= number(h, "buyback_cost")
            && h["buyback_cost"].is_number(),
        disabled: alive && (h["stunned"] == true || h["silenced"] == true || h["hexed"] == true),
        smoked: alive && h["smoked"] == true,
        level: number(h, "level") as f32,
        ultimate: (0..10)
            .map(ability)
            .any(|a| a["ultimate"] == true && castable(a)),
        abilities: bits(&|i| castable(ability(i))),
        items: bits(&|i| held(i) && number(item(i), "cooldown") == 0.0),
        items_held: bits(&held),
        kills: number(p, "kills") as f32,
        deaths: number(p, "deaths") as f32,
        team: team(&p["team_name"]),
        winner: team(&v["map"]["win_team"]),
        ability_slots: (0..6).filter(|&i| ability(i).is_object()).count() as f32,
        ultimate_slot: (0..6)
            .find(|&i| ability(i)["ultimate"] == true)
            .map_or(0.0, |i| i as f32 + 1.0),
        teleport_cooldown: number(&v["items"]["teleport0"], "cooldown") as f32,
        cooldowns: std::array::from_fn(|i| match i {
            0..6 => number(ability(i), "cooldown") as f32,
            _ => number(item(i - 6), "cooldown") as f32,
        }),
        status: states
            .iter()
            .filter(|(key, _)| alive && h[*key] == true)
            .fold(0, |bits, (_, bit)| bits | bit),
        ..Game::default()
    }
}

/// The moments of Dota 2, Counter-Strike 2 and League of Legends: those of the last post `prev`
/// carried over, the new ones in `g` stamped with `now` (`shimmer_effects::clock`). Hurt is a
/// drop of health, healed a rise of at least 4% (slower regeneration is not a moment); a
/// level, a kill and a teleport scroll's cooldown starting count from the second post of a
/// match. Counter-Strike 2's bomb is stamped when it is planted, defused or explodes. The
/// seconds to respawn are kept from the death, for the respawn bar.
pub(crate) fn moments(prev: &Game, mut g: Game, now: f32) -> Game {
    let stamp = |on: bool, was_at: f32| match (on, was_at > 0.0) {
        (true, false) => now,
        (true, true) => was_at,
        _ => 0.0,
    };
    g.planted_at = stamp(g.planted, prev.planted_at);
    g.defused_at = stamp(g.defused_at > 0.0, prev.defused_at);
    g.exploded_at = stamp(g.exploded_at > 0.0, prev.exploded_at);
    let dead = g.respawn > 0.0;
    g.respawn_full = match () {
        _ if !dead => 0.0,
        _ if prev.respawn > 0.0 && prev.respawn_full > 0.0 => prev.respawn_full,
        _ => g.respawn,
    };
    if !prev.live || !g.live {
        return g;
    }
    (g.hurt_at, g.healed_at, g.levelled_at) = (prev.hurt_at, prev.healed_at, prev.levelled_at);
    (g.killed_at, g.teleported_at) = (prev.killed_at, prev.teleported_at);
    if prev.health > 0.0 && g.health > 0.0 {
        if g.health < prev.health - 0.005 {
            g.hurt_at = now;
        }
        if g.health > prev.health + 0.04 {
            g.healed_at = now;
        }
    }
    if prev.level > 0.0 && g.level > prev.level {
        g.levelled_at = now;
    }
    if g.kills > prev.kills {
        g.killed_at = now;
    }
    if g.teleport_cooldown > prev.teleport_cooldown + 1.0 {
        g.teleported_at = now;
    }
    g
}

/// Where a game keeps its config files under a Steam library (its `cfg` folder, and the folder
/// in it the file goes in) and the parts of its state it is asked to send.
fn place(game: Kind) -> Option<(&'static str, &'static str, &'static [&'static str])> {
    match game {
        Kind::CounterStrike => Some((
            r"steamapps\common\Counter-Strike Global Offensive\game\csgo\cfg",
            "",
            &["provider", "map", "round", "player_id", "player_state"],
        )),
        Kind::Dota2 => Some((
            r"steamapps\common\dota 2 beta\game\dota\cfg",
            "gamestate_integration",
            &["provider", "map", "player", "hero", "abilities", "items"],
        )),
        _ => None,
    }
}

/// The config file that tells the game to post `parts` of its state to Shimmer RGB with `token`
/// (Valve's key-value text).
pub fn config(token: &str, parts: &[&str]) -> String {
    let data: String = parts
        .iter()
        .map(|p| format!("    \"{p}\" \"1\"\n"))
        .collect();
    format!(
        "\"Shimmer RGB\"\n{{\n  \"uri\" \"http://127.0.0.1:{PORT}/\"\n  \"timeout\" \"1.0\"\n  \"buffer\" \"0.0\"\n  \"throttle\" \"0.1\"\n  \"heartbeat\" \"10.0\"\n  \"auth\"\n  {{\n    \"token\" \"{token}\"\n  }}\n  \"data\"\n  {{\n{data}  }}\n}}\n"
    )
}

/// Name of the config file in the game's folder.
pub const CONFIG_FILE: &str = "gamestate_integration_shimmerrgb.cfg";

/// The game's `cfg` folder in one of Steam's library folders, if the game is installed.
pub(crate) fn find_cfg(steam: &Path, cfg: &str) -> Option<PathBuf> {
    libraries(steam)
        .map(|lib| lib.join(cfg))
        .find(|cfg| cfg.is_dir())
}

/// Steam's library folders: its own, then those listed in `steamapps/libraryfolders.vdf` there.
pub(crate) fn libraries(steam: &Path) -> impl Iterator<Item = PathBuf> {
    let list = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf"))
        .unwrap_or_default();
    let libraries: Vec<PathBuf> = list
        .lines()
        .filter_map(|l| {
            let mut parts = l.split('"').skip(1).step_by(2);
            if parts.next()? != "path" {
                return None;
            }
            Some(PathBuf::from(parts.next()?.replace("\\\\", "\\")))
        })
        .collect();
    std::iter::once(steam.to_path_buf()).chain(libraries)
}

/// Writes the config file with `token` into `game`'s folder under Steam's folder (`None` without
/// Steam; for Rocket League, turns its Stats API on, also in an Epic Games copy); returns where.
pub fn install(steam: Option<&Path>, token: &str, game: Kind) -> io::Result<PathBuf> {
    if game == Kind::RocketLeague {
        return crate::rocket::install(steam);
    }
    let steam = steam.ok_or_else(|| io::Error::new(ErrorKind::NotFound, "Steam was not found"))?;
    let (cfg, folder, parts) = place(game).ok_or_else(|| {
        io::Error::new(
            ErrorKind::Unsupported,
            format!("{} sends no game state", game.name()),
        )
    })?;
    let not_found = || {
        io::Error::new(
            ErrorKind::NotFound,
            format!("{} was not found in Steam's library folders", game.name()),
        )
    };
    let folder = find_cfg(steam, cfg).ok_or_else(not_found)?.join(folder);
    let file = folder.join(CONFIG_FILE);
    shimmer_platform::as_user(|| {
        std::fs::create_dir_all(&folder)?;
        std::fs::write(&file, config(token, parts))
    })?;
    Ok(file)
}

/// Where `game`'s config file from `install` is or would be; none when the game is not found.
fn config_path(steam: &Path, game: Kind) -> Option<PathBuf> {
    let (cfg, folder, _) = place(game)?;
    Some(find_cfg(steam, cfg)?.join(folder).join(CONFIG_FILE))
}

/// Whether `install` wrote `game`'s config file.
pub fn installed(steam: Option<&Path>, game: Kind) -> bool {
    if game == Kind::RocketLeague {
        return crate::rocket::installed(steam);
    }
    steam
        .and_then(|s| config_path(s, game))
        .is_some_and(|f| f.is_file())
}

/// Deletes the config file `install` wrote for `game`, if it is there.
pub fn remove(steam: Option<&Path>, game: Kind) -> io::Result<()> {
    if game == Kind::RocketLeague {
        return crate::rocket::remove(steam);
    }
    match steam
        .and_then(|s| config_path(s, game))
        .map(|f| shimmer_platform::as_user(|| std::fs::remove_file(f)))
    {
        Some(Err(e)) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POST: &str = r#"{"provider":{"name":"Counter-Strike: Global Offensive","appid":730,"steamid":"7"},
        "map":{"phase":"live"},"round":{"phase":"live","bomb":"planted"},
        "player":{"steamid":"7","state":{"health":50,"armor":100,"flashed":255,"burning":0}},
        "auth":{"token":"abc"}}"#;

    const DOTA: &str = r#"{"provider":{"name":"Dota 2","appid":570,"version":47},
        "map":{"name":"start","game_state":"DOTA_GAMERULES_STATE_GAME_IN_PROGRESS","daytime":false},
        "player":{"steamid":"7","name":"x"},
        "hero":{"id":1,"alive":true,"health_percent":80,"mana_percent":25,"stunned":true},
        "auth":{"token":"abc"}}"#;

    #[test]
    fn only_posts_with_the_token_are_read() {
        let g = Game {
            live: true,
            health: 0.5,
            flashed: 1.0,
            burning: 0.0,
            planted: true,
            armour: 1.0,
            ..Game::default()
        };
        assert_eq!(
            state(POST.as_bytes(), "abc"),
            Some((Kind::CounterStrike, g))
        );
        // the round over, the bomb defused, in smoke with two kills, on the CT side
        let over = POST
            .replace(
                r#""phase":"live","bomb":"planted""#,
                r#""phase":"over","bomb":"defused","win_team":"CT""#,
            )
            .replace(
                r#""steamid":"7","state""#,
                r#""steamid":"7","team":"CT","state""#,
            )
            .replace(
                r#""burning":0"#,
                r#""burning":0,"smoked":120,"round_kills":2"#,
            );
        let g = state(over.as_bytes(), "abc").unwrap().1;
        assert_eq!(
            (g.planted, g.defused_at, g.smoked, g.kills, g.team, g.winner),
            (false, 1.0, true, 2.0, 1.0, 1.0)
        );
        let before = Game {
            live: true,
            ..Game::default()
        };
        let stamped = moments(&before, g, 7.0);
        let later = moments(&stamped, g, 9.0);
        assert_eq!(
            (stamped.defused_at, later.defused_at),
            (7.0, 7.0),
            "stamped once"
        );
        assert_eq!(state(POST.as_bytes(), "other"), None);
        assert_eq!(
            state(POST.replace("\"abc\"", "\"\"").as_bytes(), ""),
            None,
            "an empty token never matches"
        );
        assert_eq!(state(b"not json", "abc"), None);
    }

    #[test]
    fn spectating_someone_else_counts_as_dead() {
        let g = state(
            POST.replace(r#""player":{"steamid":"7""#, r#""player":{"steamid":"8""#)
                .as_bytes(),
            "abc",
        )
        .unwrap()
        .1;
        assert_eq!((g.live, g.health, g.flashed), (true, 0.0, 0.0));
        // Dota 2 splits the heroes by team while spectating
        let g = state(
            DOTA.replace(r#""hero":{"#, r#""hero":{"team2":{},"#)
                .replace("\"health_percent\":80,", "")
                .as_bytes(),
            "abc",
        )
        .unwrap()
        .1;
        assert_eq!((g.live, g.health), (true, 0.0));
    }

    #[test]
    fn dota_2_posts_give_health_mana_stun_and_night() {
        let g = Game {
            live: true,
            health: 0.8,
            mana: 0.25,
            stunned: true,
            disabled: true,
            night: true,
            ..Game::default()
        };
        assert_eq!(state(DOTA.as_bytes(), "abc"), Some((Kind::Dota2, g)));
        let dead = state(
            DOTA.replace("\"alive\":true", "\"alive\":false").as_bytes(),
            "abc",
        )
        .unwrap()
        .1;
        assert_eq!((dead.health, dead.mana, dead.stunned), (0.0, 0.0, false));
        assert_eq!(state(DOTA.as_bytes(), "other"), None);
    }

    #[test]
    fn dota_2_posts_give_abilities_items_and_the_rest() {
        let post = DOTA
            .replace(r#""player":{"steamid":"7","name":"x"}"#, r#""player":{"steamid":"7","name":"x","kills":4,"deaths":2,"gold":900}"#)
            .replace(r#""stunned":true}"#, r#""stunned":false,"silenced":true,"smoked":true,"level":12,"buyback_cost":800,"buyback_cooldown":0},
                "abilities":{"ability0":{"level":1,"can_cast":true},"ability1":{"level":0,"can_cast":true},"ability2":{"level":2,"can_cast":false},
                    "ability3":{"level":1,"can_cast":true,"ultimate":true}},
                "items":{"slot0":{"name":"item_blink","cooldown":0},"slot1":{"name":"empty"},"slot2":{"name":"item_bkb","cooldown":30}}"#)
            .replace(r#""ability2":{"level":2,"#, r#""ability2":{"level":2,"cooldown":9,"#)
            .replace(r#""smoked":true,"#, r#""smoked":true,"muted":true,"magicimmune":true,"#);
        let g = state(post.as_bytes(), "abc").unwrap().1;
        assert_eq!(
            (g.abilities, g.ultimate, g.items),
            (0b1001, true, 0b1),
            "unlearned, on cooldown and empty are not ready"
        );
        assert_eq!(
            (
                g.disabled, g.stunned, g.smoked, g.level, g.kills, g.deaths, g.buyback
            ),
            (true, false, true, 12.0, 4.0, 2.0, true)
        );
        assert_eq!((g.cooldowns[2], g.cooldowns[8]), (9.0, 30.0));
        assert_eq!(g.status, Game::SILENCED | Game::MUTED | Game::MAGIC_IMMUNE);
        let dead = state(
            post.replace("\"alive\":true", "\"alive\":false,\"respawn_seconds\":37")
                .replace("\"gold\":900", "\"gold\":100")
                .as_bytes(),
            "abc",
        )
        .unwrap()
        .1;
        assert_eq!(
            (dead.respawn, dead.buyback, dead.disabled, dead.smoked),
            (37.0, false, false, false),
            "buyback needs the gold"
        );
    }

    #[test]
    fn dota_2_moments_are_stamped_when_they_happen_and_kept_after() {
        let post = DOTA
            .replace(r#""player":{"steamid":"7","name":"x"}"#, r#""player":{"steamid":"7","name":"x","kills":1,"team_name":"dire"}"#)
            .replace(r#""stunned":true}"#, r#""stunned":false,"level":3},
                "abilities":{"ability0":{"level":1,"can_cast":true},"ability1":{"level":1,"can_cast":true,"ultimate":true}},
                "items":{"slot0":{"name":"item_blink","cooldown":5},"teleport0":{"name":"item_tpscroll","cooldown":0}}"#);
        let first = state(post.as_bytes(), "abc").unwrap().1;
        assert_eq!(
            (
                first.team,
                first.ability_slots,
                first.ultimate_slot,
                first.items_held,
                first.items
            ),
            (2.0, 2.0, 2.0, 0b1, 0),
            "an item on cooldown is held, not ready"
        );
        let start = moments(&Game::default(), first, 5.0);
        assert_eq!(
            start.killed_at, 0.0,
            "the first post of a match is no moment"
        );
        let next = post
            .replace(r#""health_percent":80"#, r#""health_percent":60"#)
            .replace(r#""kills":1"#, r#""kills":2"#)
            .replace(r#""level":3"#, r#""level":4"#)
            .replace(r#""cooldown":0}"#, r#""cooldown":80}"#);
        let g = moments(&start, state(next.as_bytes(), "abc").unwrap().1, 9.0);
        assert_eq!(
            (
                g.hurt_at,
                g.healed_at,
                g.killed_at,
                g.levelled_at,
                g.teleported_at
            ),
            (9.0, 0.0, 9.0, 9.0, 9.0)
        );
        let later = moments(&g, state(next.as_bytes(), "abc").unwrap().1, 12.0);
        assert_eq!(
            (later.hurt_at, later.killed_at),
            (9.0, 9.0),
            "kept, not stamped again"
        );
        let won = next.replace(
            r#""daytime":false"#,
            r#""daytime":false,"win_team":"radiant""#,
        );
        assert_eq!(state(won.as_bytes(), "abc").unwrap().1.winner, 1.0);
        // the respawn bar keeps the seconds from the death
        let dead = |s: u32| {
            next.replace(
                r#""alive":true"#,
                &format!(r#""alive":false,"respawn_seconds":{s}"#),
            )
        };
        let died = moments(&later, state(dead(40).as_bytes(), "abc").unwrap().1, 13.0);
        let waiting = moments(&died, state(dead(30).as_bytes(), "abc").unwrap().1, 23.0);
        assert_eq!(
            (died.respawn_full, waiting.respawn_full, waiting.respawn),
            (40.0, 40.0, 30.0)
        );
    }

    #[test]
    fn a_post_is_answered_and_read_whole() {
        set_token("abc");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        let game = std::thread::spawn(move || {
            let mut c = TcpStream::connect(at).unwrap();
            write!(
                c,
                "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\ncontent-length: {}\r\n\r\n{POST}",
                POST.len()
            )
            .unwrap();
            let mut answer = String::new();
            c.read_to_string(&mut answer).unwrap();
            answer
        });
        let (stream, _) = listener.accept().unwrap();
        assert_eq!(receive(stream).unwrap().map(|(_, g)| g.health), Some(0.5));
        assert!(game.join().unwrap().starts_with("HTTP/1.1 200 OK"));
        // a length past any limit is refused, not read
        let other = std::thread::spawn(move || {
            TcpStream::connect(at).unwrap().write_all(
                format!(
                    "POST / HTTP/1.1\r\ncontent-length: {}\r\n\r\n{{}}",
                    usize::MAX
                )
                .as_bytes(),
            )
        });
        let (stream, _) = listener.accept().unwrap();
        assert!(receive(stream).unwrap().is_none());
        other.join().unwrap().unwrap();
    }

    #[test]
    fn the_config_names_the_port_and_token_and_is_found_in_a_library() {
        let root = std::env::temp_dir().join(format!("shimmer-steam-{}", std::process::id()));
        let library = root.join("Library");
        let cs = library.join(r"steamapps\common\Counter-Strike Global Offensive\game\csgo\cfg");
        let dota = library.join(r"steamapps\common\dota 2 beta\game\dota\cfg");
        std::fs::create_dir_all(&cs).unwrap();
        std::fs::create_dir_all(&dota).unwrap();
        std::fs::create_dir_all(root.join("Steam").join("steamapps")).unwrap();
        let vdf = format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
            library.display().to_string().replace('\\', "\\\\")
        );
        std::fs::write(root.join(r"Steam\steamapps\libraryfolders.vdf"), vdf).unwrap();
        let steam = root.join("Steam");
        let file = install(Some(&steam), "abc", Kind::CounterStrike).unwrap();
        assert_eq!(file, cs.join(CONFIG_FILE));
        let c = std::fs::read_to_string(&file).unwrap();
        assert!(
            c.contains(&format!("\"uri\" \"http://127.0.0.1:{PORT}/\""))
                && c.contains("\"token\" \"abc\"")
                && c.contains("\"player_state\" \"1\"")
        );
        // Dota 2's folder for these files is made when missing
        let file = install(Some(&steam), "abc", Kind::Dota2).unwrap();
        assert_eq!(file, dota.join("gamestate_integration").join(CONFIG_FILE));
        assert!(
            std::fs::read_to_string(&file)
                .unwrap()
                .contains("\"hero\" \"1\"")
        );
        assert!(install(Some(&steam), "abc", Kind::Fire).is_err());
        assert!(installed(Some(&steam), Kind::Dota2));
        remove(Some(&steam), Kind::Dota2).unwrap();
        assert!(
            !installed(Some(&steam), Kind::Dota2) && installed(Some(&steam), Kind::CounterStrike)
        );
        remove(Some(&steam), Kind::Dota2).unwrap(); // already gone: not an error
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            install(Some(&steam), "abc", Kind::CounterStrike).is_err(),
            "not installed: nothing written"
        );
    }
}
