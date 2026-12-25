//! `shimmerctl`: switches scenes, effects and brightness in a running Shimmer RGB, for scripts,
//! shortcuts and stream decks. It sends one line to the background program's control pipe and
//! never starts the background program or touches a device itself.

use shimmer_api::{CONTROL_PIPE, Kind};
use std::io::{BufRead, BufReader, Write};
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "Usage: shimmerctl <command>

  scene <name>        run a scene (shimmerctl list shows them)
  scene               stop the running scene
  effect <name>       run an effect with its default settings, such as \"effect Rainbow wave\"
  effect              stop the effect
  colour <colour>     one colour everywhere, as #FF8000 or a name such as red
  brightness <0-100>  set the brightness
  brighter, dimmer    brightness 10 up or down
  toggle              lights off, or back to the brightness before
  off-in <minutes>    lights off after a while (0 keeps them on)
  next                the next scene
  schedule            back to the schedule
  list                the scenes and effects
  status              what shows now (status json: the same for a script)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let line = args.join(" ");
    let (word, name) = line
        .split_once(' ')
        .map_or((line.as_str(), ""), |(w, n)| (w, n.trim()));
    let scenes = || {
        let path = shimmer_platform::config_dir().map(|d| d.join("scenes.toml"));
        path.and_then(|p| shimmer_config::load::<shimmer_config::Scenes>(&p))
            .map(|s| s.scene)
            .unwrap_or_default()
    };
    let problem = match word {
        "list" => {
            println!("Scenes:");
            scenes().iter().for_each(|s| println!("  {}", s.name));
            println!("Effects:");
            Kind::ALL.iter().for_each(|k| println!("  {}", k.name()));
            return ExitCode::SUCCESS;
        }
        "scene"
            if !name.is_empty() && !scenes().iter().any(|s| s.name.eq_ignore_ascii_case(name)) =>
        {
            Some(format!(
                "No scene is called \"{name}\"; shimmerctl list shows them."
            ))
        }
        "effect"
            if !name.is_empty()
                && !Kind::ALL
                    .iter()
                    .any(|k| k.name().eq_ignore_ascii_case(name)) =>
        {
            Some(format!(
                "No effect is called \"{name}\"; shimmerctl list shows them."
            ))
        }
        "status" if name.is_empty() || name == "json" => match ask("status") {
            Ok(answer) if name == "json" => {
                println!("{answer}");
                return ExitCode::SUCCESS;
            }
            Ok(answer) => {
                println!("{}", told(&answer));
                return ExitCode::SUCCESS;
            }
            Err(e) => Some(e),
        },
        "colour" | "color" if shimmer_api::colour_named(name).is_some() => None,
        "colour" | "color" => {
            Some("Give a colour as a hex code (#FF8000) or a name: red, green, blue, cyan, amber, violet, white, black.".into())
        }
        "off-in" if name.parse::<u16>().is_ok_and(|m| m <= 1440) => None,
        "off-in" => Some("Give the minutes as a number from 0 to 1440.".into()),
        "brightness" if name.parse::<u8>().is_ok_and(|v| v <= 100) => None,
        "brightness" => Some("Give the brightness as a number from 0 to 100.".into()),
        "scene" | "effect" => None,
        "brighter" | "dimmer" | "toggle" | "next" | "schedule" if name.is_empty() => None,
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    if let Some(p) = problem {
        eprintln!("{p}");
        return ExitCode::FAILURE;
    }
    match send(&line) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// The answer of `status` as a person reads it.
fn told(answer: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(answer).unwrap_or_default();
    let text = |k: &str| v[k].as_str();
    let mut out = vec![match (text("scene"), text("effect")) {
        (Some(s), _) => format!("Scene: {s}"),
        (_, Some(e)) => format!("Effect: {e}"),
        _ => "The colours set by hand".into(),
    }];
    out.push(format!("Brightness: {}%", v["brightness"]));
    if let Some(p) = text("period") {
        out.push(format!("Schedule: {p}"));
    }
    if v["rule"].is_u64() {
        out.push(format!("Automation: rule {} holds", v["rule"]));
    }
    if v["held"] == true {
        out.push("Held by a change by hand".into());
    }
    if v["off_in"].as_u64() > Some(0) {
        out.push(format!("Lights off in {} min", v["off_in"]));
    }
    if v["dark"] == true {
        out.push("The lights are dark now".into());
    }
    for t in v["trouble"].as_array().into_iter().flatten() {
        out.push(format!("Problem: {}", t.as_str().unwrap_or_default()));
    }
    out.join("\n")
}

/// Writes `line` to the control pipe, waiting up to 2 s while another `shimmerctl` holds it.
fn send(line: &str) -> Result<(), String> {
    send_to(CONTROL_PIPE, line, false).map(drop)
}

/// `send`, and the line the background program answers with.
fn ask(line: &str) -> Result<String, String> {
    send_to(CONTROL_PIPE, line, true)
}

fn send_to(name: &str, line: &str, answered: bool) -> Result<String, String> {
    const PIPE_BUSY: Option<i32> = Some(231); // ERROR_PIPE_BUSY
    let path = format!(r"\\.\pipe\{name}");
    for _ in 0..20 {
        let open = (std::fs::OpenOptions::new().read(answered).write(true)).open(&path);
        match open {
            Ok(mut pipe) => {
                let mut answer = String::new();
                return pipe
                    .write_all(format!("{line}\n").as_bytes())
                    .and_then(|()| match answered {
                        true => BufReader::new(pipe).read_line(&mut answer).map(drop),
                        false => Ok(()),
                    })
                    .map(|()| answer.trim_end().to_string())
                    .map_err(|e| format!("Could not talk to Shimmer RGB: {e}"));
            }
            Err(e) if e.raw_os_error() == PIPE_BUSY => {
                std::thread::sleep(Duration::from_millis(100))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err("Shimmer RGB is not running.".into());
            }
            Err(e) => return Err(format!("Could not reach Shimmer RGB: {e}")),
        }
    }
    Err("Shimmer RGB is busy; try again.".into())
}

#[cfg(test)]
mod tests {
    use shimmer_platform::{Way, pipe_server, wait_for_client};
    use std::io::{BufRead, BufReader, Read, Write};

    #[test]
    fn a_line_reaches_the_pipe_and_no_server_means_not_running() {
        let name = format!("shimmerctl-test-{}", std::process::id());
        assert_eq!(
            super::send_to(&name, "next", false),
            Err("Shimmer RGB is not running.".into())
        );
        let server = pipe_server(&name, Way::Both).unwrap();
        let client = std::thread::spawn(move || super::send_to(&name, "scene Gaming", false));
        wait_for_client(&server).unwrap();
        let mut got = String::new();
        (&server).read_to_string(&mut got).unwrap();
        assert_eq!(client.join().unwrap(), Ok(String::new()));
        assert_eq!(got, "scene Gaming\n");
    }

    #[test]
    fn status_is_answered_and_told() {
        let name = format!("shimmerctl-ask-{}", std::process::id());
        let server = pipe_server(&name, Way::Both).unwrap();
        let client = std::thread::spawn(move || super::send_to(&name, "status", true));
        wait_for_client(&server).unwrap();
        let mut got = String::new();
        BufReader::new(&server).read_line(&mut got).unwrap();
        assert_eq!(got, "status\n");
        let answer = r#"{"scene":"Evening","effect":null,"brightness":60,"period":"Night","rule":null,"held":true,"off_in":12,"dark":false,"trouble":["WLED 1 does not answer."]}"#;
        (&server)
            .write_all(format!("{answer}\n").as_bytes())
            .unwrap();
        let told = client.join().unwrap().unwrap();
        assert_eq!(told, answer);
        assert_eq!(
            super::told(&told),
            "Scene: Evening\nBrightness: 60%\nSchedule: Night\nHeld by a change by hand\nLights off in 12 min\nProblem: WLED 1 does not answer."
        );
    }
}
