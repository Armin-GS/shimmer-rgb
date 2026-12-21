//! Rocket League's Stats API: once turned on in the game's `TAStatsAPI.ini` (`install`), the game
//! sends JSON messages (`{"Event": ..., "Data": ...}`) on a local TCP port while a match runs.
//! Read while an effect follows it: the viewed player's team, the score, the clock, the ball,
//! every hit, kickoff, goal, replay and crossbar moment, the viewed player's plays and the
//! result, and while spectating boost and demolitions. Nothing is sent to the game and no game
//! process is touched.
//!
//! What the effect gets: the Rocket League fields of `Game` (`boost` and on), and for effects
//! that read the first fields: `live` a match is on, `health` boost (0 to 1, while spectating),
//! `flashed` a goal fading over `GOAL`, `burning` the scorer's team (0 blue, 1 orange),
//! `planted` overtime, `mana` the viewed player's team, `stunned` demolished, `night` the match
//! is over and that team won.

use serde_json::Value;
use shimmer_effects::{Game, Kind, set_game};
use std::io::{self, ErrorKind, Read};
use std::net::{Ipv4Addr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

static LEASE: crate::Lease = crate::Lease::new(crate::GAMES);

/// The game's default port for the TCP stream.
pub const PORT: u16 = if cfg!(feature = "sim") { 39123 } else { 49123 };
/// Messages kept unparsed at most; a state message is a few kilobytes.
const MAX_PENDING: usize = 1024 * 1024;
/// How long a goal shows.
const GOAL: Duration = Duration::from_secs(3);
/// With no message for this long the match is over or the game closed.
const QUIET: Duration = Duration::from_secs(5);
/// State messages a second the set-up asks the game for.
pub const RATE: u32 = 30;

/// Keeps the game's stream read for about the next second.
pub fn want() {
    LEASE.want("rocket", || {
        crate::serve("Rocket League's Stats API", &LEASE, capture, || {
            set_game(Kind::RocketLeague, Game::default())
        })
    });
}

/// What the messages so far say: the viewed player's team and boost as the first fields of
/// `Game` give them, and the rest of the match in `rich` (moments on `shimmer_effects::clock`).
#[derive(Default)]
struct State {
    heard: Option<Instant>,
    /// The viewed player's team: 1 blue, 2 orange, 0 not known yet.
    team: f32,
    boost: f32,
    demolished: bool,
    overtime: bool,
    goal: Option<(Instant, f32)>,
    won: bool,
    viewed: String,
    rich: Game,
}

/// A ball's speed (Unreal units a second) as a share of its top speed.
fn ball_share(speed: f64) -> f32 {
    (speed / 6000.0).clamp(0.0, 1.0) as f32
}

impl State {
    /// Takes in one message.
    fn take(&mut self, message: &Value, now: Instant) {
        // some builds send `Data` as JSON text rather than an object
        let parsed;
        let data = match &message["Data"] {
            Value::String(s) => {
                parsed = serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
                &parsed
            }
            d => d,
        };
        let team = |v: &Value| v.as_u64().map(|n| if n == 1 { 1.0 } else { 0.0 });
        // the game's team index (0 blue, 1 orange) as `Game` keeps teams: 1 blue, 2 orange
        let side = |v: &Value| {
            v.as_u64()
                .filter(|&n| n < 2)
                .map_or(0.0, |n| n as f32 + 1.0)
        };
        let me =
            |p: &Value| !self.viewed.is_empty() && p["Name"].as_str() == Some(self.viewed.as_str());
        let at = shimmer_effects::clock();
        let r = &mut self.rich;
        match message["Event"].as_str().unwrap_or("") {
            "UpdateState" => {
                let game = &data["Game"];
                // the camera follows other players in goal replays and on the podium, and a
                // target with no name is none: only a live view says who is playing
                let target = game["Target"]["Name"].as_str().unwrap_or("");
                let live_view = game["bReplay"].as_bool() != Some(true)
                    && game["bHasWinner"].as_bool() != Some(true);
                if game["bHasTarget"].as_bool() == Some(true) && !target.is_empty() && live_view {
                    self.viewed = target.to_string();
                }
                let player = data["Players"].as_array().and_then(|all| {
                    all.iter().find(|p| {
                        !self.viewed.is_empty() && p["Name"].as_str() == Some(&self.viewed)
                    })
                });
                if let Some(p) = player {
                    self.team = side(&p["TeamNum"]);
                    self.boost = p["Boost"].as_f64().map_or(0.0, |b| (b / 100.0) as f32);
                    self.demolished = p["bDemolished"].as_bool() == Some(true);
                    let flag = |k: &str| p[k].as_bool() == Some(true);
                    (r.boosting, r.supersonic) = (flag("bBoosting"), flag("bSupersonic"));
                }
                r.team = self.team;
                self.overtime = game["bOvertime"].as_bool() == Some(true);
                if let Some(left) = game["TimeSeconds"].as_f64() {
                    r.clock_left = left as f32;
                }
                for t in game["Teams"].as_array().into_iter().flatten() {
                    // six hex digits, RRGGBB
                    let colour = (t["ColorPrimary"].as_str())
                        .map(|c| c.trim_start_matches('#'))
                        .filter(|c| c.len() == 6)
                        .and_then(|c| u32::from_str_radix(c, 16).ok())
                        .map_or(0.0, |c| c as f32 + 1.0);
                    let n = side(&t["TeamNum"]);
                    if n == 1.0 {
                        r.blue_colour = colour;
                    } else if n == 2.0 {
                        r.orange_colour = colour;
                    }
                    let goals = t["Score"].as_f64().unwrap_or(0.0) as f32;
                    // blue's until the player's team is known, as the effect shows it
                    if side(&t["TeamNum"]) == r.team.max(1.0) {
                        r.score = goals;
                    } else {
                        r.score_other = goals;
                    }
                }
                r.ball_team = side(&game["Ball"]["TeamNum"]);
                r.ball_speed = ball_share(game["Ball"]["Speed"].as_f64().unwrap_or(0.0));
                r.replay = game["bReplay"].as_bool() == Some(true);
                if game["bHasWinner"].as_bool() != Some(true) {
                    self.won = false;
                    r.winner = 0.0;
                }
            }
            "GoalScored" => {
                self.goal = Some((now, team(&data["Scorer"]["TeamNum"]).unwrap_or(0.0)));
                // the goal speed as the game shows it (km/h), or in Unreal units a second
                let speed = data["GoalSpeed"].as_f64().unwrap_or(0.0);
                let kmh = if speed > 300.0 { speed * 0.036 } else { speed };
                r.goal_power = (kmh / 140.0).clamp(0.2, 1.0) as f32;
                r.goal_team = side(&data["Scorer"]["TeamNum"]);
                r.goal_mine = me(&data["Scorer"]);
                r.goal_at = at;
            }
            // replays show past touches again
            "BallHit" | "CrossbarHit" if r.replay => {}
            "BallHit" => {
                let hitters = data["Players"].as_array();
                r.hit_team = hitters
                    .and_then(|p| p.first())
                    .map_or(0.0, |p| side(&p["TeamNum"]));
                r.hit_mine = hitters.is_some_and(|p| p.iter().any(me));
                r.hit_power = ball_share(data["Ball"]["PostHitSpeed"].as_f64().unwrap_or(0.0));
                r.hit_at = at;
            }
            "CrossbarHit" => {
                r.crossbar_power = ball_share(data["BallSpeed"].as_f64().unwrap_or(0.0));
                r.crossbar_at = at;
            }
            // the first number shows a second after the countdown begins
            "CountdownBegin" => r.kickoff_at = at + 1.0,
            "RoundStarted" => r.round_at = at,
            "GoalReplayStart" => r.replay = true,
            "GoalReplayEnd" => r.replay = false,
            "GoalReplayWillEnd" => r.replay_end_at = at,
            "ClockUpdatedSeconds" => {
                r.clock_left = data["TimeSeconds"].as_f64().unwrap_or(0.0) as f32;
                self.overtime = data["bOvertime"].as_bool() == Some(true);
            }
            "StatfeedEvent" => {
                let name = format!("{} {}", data["EventName"], data["Type"]).to_lowercase();
                let demolition = name.contains("demol");
                if me(&data["MainTarget"]) {
                    let play = match () {
                        _ if demolition => Game::DEMOLITION,
                        _ if name.contains("epic") => Game::EPIC_SAVE,
                        _ if name.contains("save") => Game::SAVE,
                        _ if name.contains("shot") => Game::SHOT,
                        _ if name.contains("assist") => Game::ASSIST,
                        _ => 0.0,
                    };
                    if play > 0.0 {
                        (r.play, r.play_at) = (play, at);
                    }
                } else if demolition && me(&data["SecondaryTarget"]) {
                    r.demolished_at = at;
                }
            }
            "MatchEnded" => {
                self.won = self.team > 0.0 && side(&data["WinnerTeamNum"]) == self.team;
                r.winner = side(&data["WinnerTeamNum"]);
                r.ended_at = at;
            }
            "MatchDestroyed" => {
                *self = State::default();
                return;
            }
            _ => {}
        }
        self.heard = Some(now);
    }

    /// What the effect shows at `now`.
    fn game(&self, now: Instant) -> Game {
        let live = self.heard.is_some_and(|at| now.duration_since(at) < QUIET);
        let goal = self.goal.map_or((0.0, 0.0), |(at, team)| {
            (
                (1.0 - now.duration_since(at).as_secs_f32() / GOAL.as_secs_f32()).max(0.0),
                team,
            )
        });
        if !live {
            return Game::default();
        }
        Game {
            live,
            health: self.boost,
            flashed: goal.0,
            burning: goal.1,
            planted: self.overtime,
            mana: (self.team - 1.0).max(0.0),
            stunned: self.demolished,
            night: self.won,
            boost: self.boost,
            overtime: self.overtime,
            ..self.rich
        }
    }
}

/// Splits the complete JSON messages off the front of `pending`, keeping an unfinished one.
/// Bytes that are not JSON (a separator between messages, a broken message) are skipped up to
/// the next `{`.
fn messages(pending: &mut Vec<u8>) -> Vec<Value> {
    let mut out = Vec::new();
    loop {
        let mut stream = serde_json::Deserializer::from_slice(pending).into_iter::<Value>();
        let mut used = 0;
        let skip = loop {
            match stream.next() {
                Some(Ok(v)) => {
                    out.push(v);
                    used = stream.byte_offset();
                }
                Some(Err(e)) => break !e.is_eof(),
                None => {
                    used = stream.byte_offset();
                    break false;
                }
            }
        };
        if !skip {
            pending.drain(..used);
            return out;
        }
        let next = pending
            .get(used + 1..)
            .and_then(|rest| rest.iter().position(|&b| b == b'{'))
            .map_or(pending.len(), |i| used + 1 + i);
        pending.drain(..next);
    }
}

/// Reads the stream until no frame asked for a second. With the game closed or no match on the
/// port is closed, which is not a failure: the effect shows its idle look.
fn capture() -> windows::core::Result<()> {
    let (mut asked, mut state) = (Instant::now(), State::default());
    let mut stream: Option<TcpStream> = None;
    let mut pending = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        if LEASE.asked() {
            asked = Instant::now();
        } else if asked.elapsed() > Duration::from_secs(1) {
            set_game(Kind::RocketLeague, Game::default());
            return Ok(());
        }
        let now = Instant::now();
        match &mut stream {
            None => {
                stream = TcpStream::connect_timeout(
                    &(Ipv4Addr::LOCALHOST, PORT).into(),
                    Duration::from_millis(300),
                )
                .ok();
                if let Some(s) = &stream {
                    let _ = s.set_read_timeout(Some(Duration::from_millis(100)));
                    pending.clear();
                } else {
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
            Some(s) => match s.read(&mut chunk) {
                Ok(0) => {
                    stream = None; // the game closed the stream
                    std::thread::sleep(Duration::from_secs(1));
                }
                Ok(n) => {
                    pending.extend_from_slice(&chunk[..n]);
                    for m in messages(&mut pending) {
                        state.take(&m, now);
                    }
                    if pending.len() > MAX_PENDING {
                        pending.clear();
                    }
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => stream = None,
            },
        }
        set_game(Kind::RocketLeague, state.game(now));
    }
}

/// The section of the game's ini the Stats API reads.
const SECTION: &str = "[TAGame.MatchStatsExporter_TA]";

/// `ini` with `PacketSendRate` set to `rate` in the Stats API's section (added when missing);
/// every other line is kept as it was.
fn with_rate(ini: &str, rate: u32) -> String {
    let newline = if ini.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = ini.lines().map(String::from).collect();
    let setting = format!("PacketSendRate={rate}");
    match lines
        .iter()
        .position(|l| l.trim().eq_ignore_ascii_case(SECTION))
    {
        Some(at) => {
            let end = lines[at + 1..]
                .iter()
                .position(|l| l.trim_start().starts_with('['))
                .map_or(lines.len(), |i| at + 1 + i);
            match lines[at + 1..end].iter().position(|l| {
                l.trim_start()
                    .to_ascii_lowercase()
                    .starts_with("packetsendrate")
            }) {
                Some(i) => lines[at + 1 + i] = setting,
                None => lines.insert(at + 1, setting),
            }
        }
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(SECTION.into());
            lines.push(setting);
        }
    }
    lines.join(newline) + newline
}

/// The rate `ini` sets, if it sets one.
fn rate(ini: &str) -> Option<f32> {
    let mut in_section = false;
    ini.lines().map(str::trim).find_map(|l| {
        if l.starts_with('[') {
            in_section = l.eq_ignore_ascii_case(SECTION);
            return None;
        }
        let (key, value) = l.split_once('=')?;
        (in_section && key.trim().eq_ignore_ascii_case("PacketSendRate"))
            .then(|| value.trim().parse().ok())
            .flatten()
    })
}

/// The game's Stats API ini in each copy found (Steam's library folders, and where the Epic
/// Games launcher installed it): `TAStatsAPI.ini`, or `DefaultStatsAPI.ini` where only that one
/// exists.
fn inis(steam: Option<&Path>) -> Vec<PathBuf> {
    let from_steam = steam
        .and_then(|s| crate::game::find_cfg(s, r"steamapps\common\rocketleague\TAGame\Config"));
    #[cfg(feature = "sim")]
    let manifests = Some(shimmer_platform::sim::dir().join("Epic"));
    #[cfg(not(feature = "sim"))]
    let manifests = std::env::var_os("ProgramData")
        .map(|d| PathBuf::from(d).join(r"Epic\EpicGamesLauncher\Data\Manifests"));
    // the launcher's own records, else the entry it adds to Windows' installed programs (the
    // per-user launcher keeps no records in ProgramData)
    let from_epic = manifests
        .and_then(|m| epic_install(&m))
        .or_else(|| shimmer_platform::installed_at("EpicGames-Sugar"))
        .map(|f| f.join(r"TAGame\Config"))
        .filter(|c| c.is_dir());
    from_steam
        .into_iter()
        .chain(from_epic)
        .map(|config| {
            let own = config.join("TAStatsAPI.ini");
            let default = config.join("DefaultStatsAPI.ini");
            if !own.exists() && default.exists() {
                default
            } else {
                own
            }
        })
        .collect()
}

/// Rocket League's folder from the Epic Games launcher's install manifests (`*.item`, JSON).
fn epic_install(manifests: &Path) -> Option<PathBuf> {
    std::fs::read_dir(manifests)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "item"))
        .find_map(|e| {
            let v: Value = serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?;
            let rocket = v["AppName"] == "Sugar"
                || v["DisplayName"]
                    .as_str()
                    .is_some_and(|n| n.to_lowercase().starts_with("rocket league"));
            rocket
                .then(|| v["InstallLocation"].as_str().map(PathBuf::from))
                .flatten()
        })
}

fn not_found() -> io::Error {
    io::Error::new(
        ErrorKind::NotFound,
        "Rocket League was not found in Steam's library folders or the Epic Games launcher's games (for another store, set PacketSendRate in its TAStatsAPI.ini by hand)",
    )
}

/// Turns the Stats API on in every copy's ini (`RATE` messages a second); returns the first file.
pub fn install(steam: Option<&Path>) -> io::Result<PathBuf> {
    let files = inis(steam);
    for file in &files {
        let old = std::fs::read_to_string(file).or_else(|e| {
            if e.kind() == ErrorKind::NotFound {
                Ok(String::new())
            } else {
                Err(e)
            }
        })?;
        shimmer_platform::as_user(|| std::fs::write(file, with_rate(&old, RATE)))?;
    }
    files.into_iter().next().ok_or_else(not_found)
}

/// Whether a copy's ini turns the Stats API on.
pub fn installed(steam: Option<&Path>) -> bool {
    inis(steam)
        .iter()
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .filter_map(|t| rate(&t))
        .any(|r| r > 0.0)
}

/// Turns the Stats API off again (a rate of 0) in every copy's ini that turns it on.
pub fn remove(steam: Option<&Path>) -> io::Result<()> {
    for file in inis(steam) {
        match std::fs::read_to_string(&file) {
            Ok(text) if rate(&text).is_some_and(|r| r > 0.0) => {
                shimmer_platform::as_user(|| std::fs::write(&file, with_rate(&text, 0)))?
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_split_off_as_they_complete() {
        let mut pending =
            br#"{"Event":"A","Data":{}}{"Event":"B","Data":{"x":1}} {"Event":"C","Da"#.to_vec();
        let got = messages(&mut pending);
        assert_eq!(
            got.iter()
                .map(|m| m["Event"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["A", "B"]
        );
        assert_eq!(
            pending, br#" {"Event":"C","Da"#,
            "the unfinished message waits for the rest"
        );
        pending.extend_from_slice(br#"ta":{}}"#);
        assert_eq!(messages(&mut pending).len(), 1);
        assert!(pending.is_empty());
        let mut junk = b"not json at all".to_vec();
        assert!(messages(&mut junk).is_empty() && junk.is_empty());
        let mut separated = b"{\"Event\":\"A\"}\0{\"Event\":\"B\"}\0{\"Ev".to_vec();
        assert_eq!(
            messages(&mut separated).len(),
            2,
            "a separator between messages loses none"
        );
        assert_eq!(separated, b"{\"Ev");
    }

    #[test]
    fn the_viewed_player_goals_and_the_result_are_read() {
        let now = Instant::now();
        let mut s = State::default();
        assert!(!s.game(now).live, "nothing heard: idle");
        let update = r#"{"Event":"UpdateState","Data":{"Players":[{"Name":"A","TeamNum":0},{"Name":"B","TeamNum":1,"Boost":45,"bDemolished":false}],
            "Game":{"bHasTarget":true,"Target":{"Name":"B","TeamNum":1},"bOvertime":true,"bHasWinner":false}}}"#;
        s.take(&serde_json::from_str(update).unwrap(), now);
        let g = s.game(now);
        assert!(g.live && g.planted && !g.stunned && !g.night);
        assert_eq!((g.mana, g.health, g.flashed), (1.0, 0.45, 0.0));
        // `Data` as JSON text, as some builds send it
        let goal = serde_json::json!({"Event": "GoalScored", "Data": r#"{"Scorer":{"Name":"A","TeamNum":0}}"#});
        s.take(&goal, now);
        let g = s.game(now + Duration::from_millis(1500));
        assert_eq!(
            (g.flashed, g.burning),
            (0.5, 0.0),
            "half way through the goal, the blue scorer"
        );
        assert_eq!(s.game(now + GOAL).flashed, 0.0);
        s.take(
            &serde_json::from_str(r#"{"Event":"MatchEnded","Data":{"WinnerTeamNum":1}}"#).unwrap(),
            now,
        );
        assert!(
            s.game(now).night,
            "orange won and the viewed player is orange"
        );
        assert!(!s.game(now + QUIET).live, "quiet: the match is over");
        s.take(
            &serde_json::from_str(r#"{"Event":"MatchDestroyed","Data":{}}"#).unwrap(),
            now,
        );
        assert!(!s.game(now).live);
    }

    #[test]
    fn hits_plays_scores_and_the_clock_are_read_for_the_viewed_player() {
        let now = Instant::now();
        let mut s = State::default();
        let take = |s: &mut State, json: &str| s.take(&serde_json::from_str(json).unwrap(), now);
        take(
            &mut s,
            r#"{"Event":"UpdateState","Data":{"Players":[{"Name":"A","TeamNum":0},{"Name":"B","TeamNum":1}],
            "Game":{"bHasTarget":true,"Target":{"Name":"B","TeamNum":1},"TimeSeconds":42,"Ball":{"Speed":3000,"TeamNum":1},
            "Teams":[{"TeamNum":0,"Score":3,"ColorPrimary":"1A2B3C"},{"TeamNum":1,"Score":1,"ColorPrimary":"bad"}]}}}"#,
        );
        let g = s.game(now);
        assert_eq!(
            (g.blue_colour, g.orange_colour),
            (0x1A2B3C as f32 + 1.0, 0.0),
            "a team's colour as the game sends it; none when unreadable"
        );
        assert_eq!(
            (g.team, g.clock_left, g.ball_team, g.ball_speed),
            (2.0, 42.0, 2.0, 0.5)
        );
        assert_eq!(
            (g.score, g.score_other),
            (1.0, 3.0),
            "the viewed player's team first"
        );
        // the replay camera on another player, or no target, leaves the team as it was
        for game in [
            r#"{"bReplay":true,"bHasTarget":true,"Target":{"Name":"A","TeamNum":0}}"#,
            r#"{"bHasTarget":true,"Target":{"Name":"","TeamNum":0}}"#,
            r#"{"bHasTarget":false}"#,
        ] {
            take(
                &mut s,
                &format!(
                    r#"{{"Event":"UpdateState","Data":{{"Players":[{{"Name":"A","TeamNum":0}},{{"Name":"B","TeamNum":1}}],"Game":{game}}}}}"#
                ),
            );
            assert_eq!(s.game(now).team, 2.0, "{game}");
        }
        take(
            &mut s,
            r#"{"Event":"BallHit","Data":{"Players":[{"Name":"B","TeamNum":1}],"Ball":{"PostHitSpeed":6000}}}"#,
        );
        take(
            &mut s,
            r#"{"Event":"StatfeedEvent","Data":{"EventName":"EpicSave","MainTarget":{"Name":"B","TeamNum":1}}}"#,
        );
        let g = s.game(now);
        assert!(g.hit_mine && g.hit_at > 0.0 && g.hit_power == 1.0 && g.hit_team == 2.0);
        assert_eq!(g.play, Game::EPIC_SAVE);
        take(
            &mut s,
            r#"{"Event":"StatfeedEvent","Data":{"EventName":"Demolish","MainTarget":{"Name":"A","TeamNum":0},"SecondaryTarget":{"Name":"B","TeamNum":1}}}"#,
        );
        assert!(
            s.game(now).demolished_at > 0.0,
            "demolished by another player"
        );
        take(
            &mut s,
            r#"{"Event":"GoalScored","Data":{"GoalSpeed":140,"Scorer":{"Name":"B","TeamNum":1}}}"#,
        );
        let g = s.game(now);
        assert!(g.goal_mine && g.goal_team == 2.0 && g.goal_power == 1.0);
    }

    #[test]
    fn the_epic_games_copy_is_found_from_its_manifest() {
        let dir = std::env::temp_dir().join(format!("shimmer-epic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("A.item"), r#"{"AppName":"Other","DisplayName":"Another game","InstallLocation":"D:\\Games\\Other"}"#).unwrap();
        std::fs::write(dir.join("notes.txt"), "not a manifest").unwrap();
        assert_eq!(epic_install(&dir), None, "no Rocket League among the games");
        std::fs::write(dir.join("B.item"), r#"{"AppName":"Sugar","DisplayName":"Rocket League®","InstallLocation":"D:\\Games\\rocketleague"}"#).unwrap();
        assert_eq!(
            epic_install(&dir),
            Some(PathBuf::from(r"D:\Games\rocketleague"))
        );
        assert_eq!(epic_install(&dir.join("missing")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_ini_gets_only_its_rate_changed() {
        assert_eq!(
            with_rate("", 30),
            "[TAGame.MatchStatsExporter_TA]\nPacketSendRate=30\n"
        );
        let ini = "[Other]\r\nA=1\r\n[TAGame.MatchStatsExporter_TA]\r\nPort=49123\r\nPacketSendRate=0\r\n[Next]\r\nPacketSendRate=9\r\n";
        let on = with_rate(ini, 30);
        assert_eq!(
            on,
            ini.replace("PacketSendRate=0", "PacketSendRate=30"),
            "only the section's rate changes, line ends kept"
        );
        assert_eq!(
            (rate(&on), rate(ini), rate("[Next]\nPacketSendRate=9")),
            (Some(30.0), Some(0.0), None)
        );
        assert_eq!(
            with_rate("[TAGame.MatchStatsExporter_TA]\nPort=1\n", 30),
            "[TAGame.MatchStatsExporter_TA]\nPacketSendRate=30\nPort=1\n"
        );
    }
}
