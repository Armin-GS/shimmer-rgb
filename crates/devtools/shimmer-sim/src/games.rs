//! The games as the app sees them: Flight Simulator through the stand-in library, and match data
//! sent the way Counter-Strike 2, Dota 2, League of Legends, Forza and Rocket League send it.

use crate::app::{Link, Outcome, Rgbd, World, until};
use crate::lights::Wled;
use crate::{must, no_crash};
use serde_json::json;
use shimmer_api::{Blend, Command, Event, Follows, Kind, Layer, Scene, Target};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Rgb = [u8; 3];

const STEP: Duration = Duration::from_millis(100);

/// A light of 60 LEDs in rows of ten over the whole canvas, on output `header`.
fn grid(header: u8) -> Command {
    let at = |i: u16| {
        [
            16.0 + 32.0 * f32::from(i % 10),
            16.0 + 33.0 * f32::from(i / 10),
        ]
    };
    Command::Layout {
        header,
        layout: String::new(),
        points: (0..60).map(at).collect(),
        sizes: Vec::new(),
        slices: Vec::new(),
    }
}

/// The LED of `grid` in `row` (0 to 5) and `column` (0 to 9).
fn led(c: &[Rgb], row: usize, column: usize) -> Rgb {
    c.get(row * 10 + column).copied().unwrap_or_default()
}

fn receives(link: &Link, game: Kind, on: bool) -> Outcome {
    let what = format!("{} {}", game.name(), if on { "received" } else { "gone" });
    until(&what, 20.0, || {
        let all = link.events.lock().unwrap();
        let last = all.iter().rev().find_map(|e| match e {
            Event::Receiving(g) => Some(g.contains(&game)),
            _ => None,
        });
        (last.unwrap_or(false) == on).then_some(())
    })
}

/// Set up tells what is missing, every light and warning of the aircraft shows, a pause and a
/// quit dim it, and the library is let go with the effect.
pub fn flight(w: &mut World) -> Outcome {
    let light = Wled::start(60)?;
    w.set("sdk", json!(false))?;
    let daemon = Rgbd::start(w)?;
    let link = Link::open();
    link.send(Command::Network(vec![(4, light.address.clone())]));
    link.send(grid(4));
    let answer = |link: &Link, says: &str| {
        link.send(Command::SetUpGame(Kind::FlightSim));
        link.wait(says, |e| match e {
            Event::Problem(p) | Event::Status(p) => p.contains(says).then_some(()),
            _ => None,
        })
    };
    answer(&link, "not installed")?;
    let apps = w.dir.join("Steam/steamapps");
    std::fs::create_dir_all(&apps).map_err(|e| e.to_string())?;
    std::fs::write(apps.join("appmanifest_2537590.acf"), "").map_err(|e| e.to_string())?;
    answer(&link, "SDK Installer")?;
    w.set("sdk", json!(true))?;
    std::thread::sleep(STEP); // until the PC has it
    answer(&link, "Flight Simulator found")?;

    link.send(Command::Effect(Some(Kind::FlightSim.defaults())));
    until("the idle look", 5.0, || {
        (!light.shown().is_empty()).then_some(())
    })?;
    std::thread::sleep(Duration::from_secs(1));
    let idle = light.shown();
    // navigation, beacon, strobe, landing, stall, overspeed, on ground, autopilot, gear,
    // throttle, airspeed
    let shows = |w: &mut World, what: &str, values: [f64; 11], look: &dyn Fn(&[Rgb]) -> bool| {
        w.set("flight", json!(values))?;
        std::thread::sleep(STEP);
        until(what, 6.0, || look(&light.shown()).then_some(()))
    };
    let mut v = [0.0; 11];
    v[0] = 1.0;
    shows(w, "red left and green right", v, &|c| {
        let (l, r) = (led(c, 2, 0), led(c, 2, 9));
        l[0] > 150 && l[1] < 60 && r[1] > 150 && r[0] < 60
    })?;
    receives(&link, Kind::FlightSim, true)?;
    let one = |i: usize| {
        let mut v = [0.0; 11];
        v[i] = 1.0;
        v
    };
    shows(w, "the beacon", one(1), &|c| {
        led(c, 2, 4)[0] > 120 && led(c, 2, 4)[1] < 60
    })?;
    shows(w, "white strobes at the wing tips", one(2), &|c| {
        led(c, 2, 0).iter().all(|&x| x > 120) && led(c, 2, 4).iter().all(|&x| x < 40)
    })?;
    shows(w, "the landing lights", one(3), &|c| {
        let m = led(c, 2, 4);
        m[0] > 120 && m[1] > 100 && m[2] > 80
    })?;
    shows(w, "the autopilot along the top", one(7), &|c| {
        led(c, 0, 4)[2] > 80 && led(c, 2, 4)[2] < 40
    })?;
    shows(w, "the stall warning", one(4), &|c| {
        c.iter().all(|l| l[0] > 150 && l[1] < 60)
    })?;
    shows(w, "the overspeed warning", one(5), &|c| {
        c.iter().all(|l| l[0] > 150 && l[1] > 70 && l[2] < 40)
    })?;
    let mut v = [0.0; 11];
    (v[8], v[9]) = (0.5, 0.5);
    shows(w, "half throttle and the gear moving", v, &|c| {
        let gear = led(c, 4, 4);
        led(c, 5, 1).iter().any(|&x| x > 100)
            && led(c, 5, 8).iter().all(|&x| x < 40)
            && gear[0] > 150
            && gear[1] < 90
    })?;
    v[8] = 1.0;
    shows(w, "the gear down", v, &|c| {
        led(c, 4, 4)[1] > 150 && led(c, 4, 4)[0] < 90
    })?;
    v[8] = 0.0;
    shows(w, "the gear up", v, &|c| led(c, 4, 4) == [0; 3])?;

    let back = |what: &str| until(what, 6.0, || (light.shown() == idle).then_some(()));
    w.set("flight_paused", json!(true))?;
    back("idle while paused")?;
    w.set("flight_paused", json!(false))?;
    until("the flight after the pause", 6.0, || {
        (light.shown() != idle).then_some(())
    })?;
    w.set("flight", json!(null))?;
    back("idle after the simulator quit")?;
    receives(&link, Kind::FlightSim, false)?;
    w.set("flight", json!(v))?;
    until("the flight after a restart", 6.0, || {
        (light.shown() != idle).then_some(())
    })?;
    link.send(Command::Effect(Some(Kind::Solid.defaults())));
    until("the connection closed", 6.0, || {
        let log = w.file("flight.log");
        (log.matches("open").count() == log.matches("close").count()).then_some(())
    })?;
    until("the library let go", 6.0, || {
        let out = std::process::Command::new("tasklist")
            .args(["/m", "SimConnect.dll", "/fo", "csv", "/nh"])
            .output()
            .ok()?;
        (!String::from_utf8_lossy(&out.stdout).contains("rgbd.exe")).then_some(())
    })?;
    drop(link);
    daemon.quit(w)?;
    no_crash(w)
}

/// Posts `body` to the app as Counter-Strike 2 and Dota 2 do.
fn post(body: &serde_json::Value) -> Outcome {
    let e = |e: std::io::Error| format!("the game's post: {e}");
    let body = body.to_string();
    let mut s = until("the port for posts", 5.0, || {
        TcpStream::connect(("127.0.0.1", 39470)).ok()
    })?;
    write!(
        s,
        "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .map_err(e)?;
    let mut answer = String::new();
    s.read_to_string(&mut answer).map_err(e)?;
    must(answer.starts_with("HTTP/1.1 200"), "the post was refused")
}

/// Sends `packet` to Forza's Data Out port until `on` is cleared.
fn race(packet: Arc<Mutex<Vec<u8>>>, on: Arc<AtomicBool>) -> Outcome {
    let s = UdpSocket::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        while on.load(Relaxed) {
            let _ = s.send_to(&packet.lock().unwrap(), ("127.0.0.1", 39471));
            std::thread::sleep(Duration::from_millis(16));
        }
    });
    Ok(())
}

/// League of Legends' live data server: answers every request with the active player.
fn league(on: Arc<AtomicBool>) -> Outcome {
    let l = TcpListener::bind(("127.0.0.1", 32999)).map_err(|e| e.to_string())?;
    l.set_nonblocking(true).map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let body = json!({"championStats": {"currentHealth": 450.0, "maxHealth": 600.0,
            "resourceType": "MANA", "resourceValue": 100.0, "resourceMax": 400.0}, "level": 3})
        .to_string();
        while on.load(Relaxed) {
            let Ok((mut s, _)) = l.accept() else {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            };
            let _ = s.set_nonblocking(false);
            let _ = s.set_read_timeout(Some(Duration::from_millis(300)));
            // the app first only looks whether the port is open
            if s.read(&mut [0; 2048]).is_ok_and(|n| n > 0) {
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        }
    });
    Ok(())
}

/// Rocket League's Stats API: the state of the match 30 times a second.
fn rocket(on: Arc<AtomicBool>) -> Outcome {
    let l = TcpListener::bind(("127.0.0.1", 39123)).map_err(|e| e.to_string())?;
    l.set_nonblocking(true).map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let state = json!({"Event": "UpdateState", "Data": {
            "Players": [{"Name": "A", "TeamNum": 0}, {"Name": "B", "TeamNum": 1}],
            "Game": {"bHasTarget": true, "Target": {"Name": "B", "TeamNum": 1}, "TimeSeconds": 142,
                "Ball": {"Speed": 3000, "TeamNum": 1},
                "Teams": [{"TeamNum": 0, "Score": 1}, {"TeamNum": 1, "Score": 2}]}}})
        .to_string();
        let mut client: Option<TcpStream> = None;
        while on.load(Relaxed) {
            if let Ok((s, _)) = l.accept() {
                client = Some(s);
            }
            if client
                .as_mut()
                .is_some_and(|c| c.write_all(state.as_bytes()).is_err())
            {
                client = None;
            }
            std::thread::sleep(Duration::from_millis(33));
        }
    });
    Ok(())
}

/// A packet of Forza's Data Out at `revs` (0 to 1) with the brake down as much.
fn packet(revs: f32) -> Vec<u8> {
    let mut p = vec![0u8; 324];
    p[0] = 1;
    for (i, v) in [(8, 8000.0), (12, 1000.0), (16, 1000.0 + 7000.0 * revs)] {
        p[i..i + 4].copy_from_slice(&f32::to_le_bytes(v));
    }
    p[256..260].copy_from_slice(&40.0f32.to_le_bytes());
    p[244 + 72] = (revs * 255.0) as u8;
    p[244 + 75] = 3;
    p
}

/// Set up writes each game's file and Remove takes it back; in a scene with a layer for each of
/// the five games, each light follows only its own, and goes dim when its match ends.
pub fn games(w: &mut World) -> Outcome {
    let io = |e: std::io::Error| e.to_string();
    let common = w.dir.join("Steam/steamapps/common");
    let cs = common.join("Counter-Strike Global Offensive/game/csgo/cfg");
    let dota = common.join("dota 2 beta/game/dota/cfg");
    let rl = common.join("rocketleague/TAGame/Config");
    for d in [&cs, &dota, &rl] {
        std::fs::create_dir_all(d).map_err(io)?;
    }
    const INI: &str = "[Other]\r\nA=1\r\n[TAGame.MatchStatsExporter_TA]\r\nPort=49123\r\nPacketSendRate=0\r\n[Next]\r\nB=2\r\n";
    let ini = rl.join("TAStatsAPI.ini");
    std::fs::write(&ini, INI).map_err(io)?;
    let name = "gamestate_integration_shimmerrgb.cfg";
    let (cs, dota) = (cs.join(name), dota.join("gamestate_integration").join(name));

    let all = [
        Kind::CounterStrike,
        Kind::Dota2,
        Kind::League,
        Kind::Forza,
        Kind::RocketLeague,
    ];
    let lights: Vec<Wled> = all
        .iter()
        .map(|_| Wled::start(60))
        .collect::<Outcome<_>>()?;
    let daemon = Rgbd::start(w)?;
    let link = Link::open();
    let set_up = [Kind::CounterStrike, Kind::Dota2, Kind::RocketLeague];
    set_up
        .iter()
        .for_each(|&g| link.send(Command::SetUpGame(g)));
    link.wait("the games set up", |e| match e {
        Event::GamesSetUp(g) => set_up.iter().all(|k| g.contains(k)).then_some(()),
        _ => None,
    })?;
    let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
    must(
        read(&ini) == INI.replace("PacketSendRate=0", "PacketSendRate=30"),
        "Rocket League's file changed in more than its rate",
    )?;
    // each game sends the token its own file names
    let token = |p: &Path| {
        let t = read(p);
        let mut words = t.split('"').skip_while(|w| *w != "token").skip(2);
        words.next().unwrap_or_default().to_string()
    };
    let (cs_token, dota_token) = (token(&cs), token(&dota));
    must(!cs_token.is_empty(), "no token in the file")?;

    let number = |i: usize| 40 + i as u8;
    link.send(Command::Network(
        (lights.iter().enumerate())
            .map(|(i, l)| (number(i), l.address.clone()))
            .collect(),
    ));
    (0..5).for_each(|i| link.send(grid(number(i))));
    let layer = |(i, k): (usize, &Kind)| Layer {
        effect: k.defaults(),
        target: Target::Header(number(i)),
        blend: Blend::Normal,
        opacity: 100,
        visible: true,
        follows: Follows::Nothing,
        area: None,
        space: None,
    };
    link.send(Command::Scene(Some(Scene {
        name: "Five games".into(),
        layer: all.iter().enumerate().map(layer).collect(),
        ..Default::default()
    })));
    until("every light", 6.0, || {
        lights.iter().all(|l| !l.shown().is_empty()).then_some(())
    })?;
    std::thread::sleep(Duration::from_secs(1));
    let idle: Vec<_> = lights.iter().map(|l| l.shown()).collect();

    let on = Arc::new(AtomicBool::new(true));
    let car = Arc::new(Mutex::new(packet(0.2)));
    let cs_post = |health: u32, flashed: u32| {
        json!({"provider": {"appid": 730, "steamid": "7"}, "map": {"phase": "live"},
            "round": {"phase": "live"}, "auth": {"token": cs_token},
            "player": {"steamid": "7", "team": "CT", "state": {"health": health, "armor": 50,
                "flashed": flashed, "burning": 0}}})
    };
    let starts: [&dyn Fn() -> Outcome; 5] = [
        &|| post(&cs_post(100, 0)),
        &|| {
            post(
                &json!({"provider": {"appid": 570}, "map": {"daytime": true},
                "player": {"team_name": "radiant"}, "auth": {"token": dota_token},
                "hero": {"alive": true, "health_percent": 80, "mana_percent": 25, "level": 5}}),
            )
        },
        &|| league(on.clone()),
        &|| race(car.clone(), on.clone()),
        &|| rocket(on.clone()),
    ];
    for (i, start) in starts.iter().enumerate() {
        start()?;
        receives(&link, all[i], true)?;
        until(&format!("{} on its light", all[i].name()), 5.0, || {
            (lights[i].shown() != idle[i]).then_some(())
        })?;
        for later in i + 1..5 {
            must(
                lights[later].shown() == idle[later],
                &format!("{} moved with {}", all[later].name(), all[i].name()),
            )?;
        }
    }
    // what each match says shows
    until("League's health, three quarters green", 5.0, || {
        let c = lights[2].shown();
        (led(&c, 1, 1)[1] > 100 && led(&c, 1, 9)[1] < 60).then_some(())
    })?;
    *car.lock().unwrap() = packet(0.95);
    until("Forza's redline and brakes", 5.0, || {
        let c = lights[3].shown();
        (led(&c, 0, 9)[0] > 100 && led(&c, 5, 0)[0] > 100).then_some(())
    })?;
    post(&cs_post(100, 255))?;
    until("a white flash", 2.0, || {
        lights[0]
            .shown()
            .iter()
            .all(|c| c.iter().all(|&x| x > 180))
            .then_some(())
    })?;
    post(&cs_post(20, 0))?;
    let mut other = cs_post(100, 255);
    other["auth"]["token"] = json!("someone else's");
    post(&other)?;
    std::thread::sleep(Duration::from_millis(500));
    must(
        lights[0].shown().iter().any(|c| c.iter().any(|&x| x < 100)),
        "a post without the token was taken",
    )?;

    // every match over: posts simply stop, the servers close
    on.store(false, Relaxed);
    for (i, k) in all.iter().enumerate() {
        receives(&link, *k, false)?;
        until(&format!("{} idle again", k.name()), 5.0, || {
            (lights[i].shown() == idle[i]).then_some(())
        })?;
    }
    set_up
        .iter()
        .for_each(|&g| link.send(Command::RemoveGame(g)));
    until("every file as it was", 5.0, || {
        (!cs.exists() && !dota.exists() && read(&ini) == INI).then_some(())
    })?;
    drop(link);
    daemon.quit(w)?;
    no_crash(w)
}
