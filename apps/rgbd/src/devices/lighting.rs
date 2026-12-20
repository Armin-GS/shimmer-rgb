//! The lighting worker, on its own thread: keeps the effect or scene set by hand, which every
//! device follows, tells the UI what runs, and saves it (`shimmer_config::Running`) so it runs
//! again at the next start.

use shimmer_api::{Command, Event, Scene};
use shimmer_config::Running;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// Written this long after the last change, so a slider drag writes once.
const SAVE_AFTER: Duration = Duration::from_secs(2);

pub fn run(rx: Receiver<super::Job>, on_event: impl Fn(Event), path: PathBuf) {
    let saved = shimmer_config::load::<Running>(&path).unwrap_or_else(|e| {
        on_event(Event::Problem(format!(
            "Could not read the saved effect.\n{e}"
        )));
        Running::default()
    });
    let (mut effect, mut scene) = (saved.effect, saved.scene);
    on_event(Event::Effect(effect));
    on_event(Event::Scene(scene.as_ref().map(|s| s.name.clone())));
    on_event(Event::Status("Ready".into()));
    let (mut pending, mut save_due) = (None, None::<Instant>);
    loop {
        let due = save_due.unwrap_or_else(|| Instant::now() + Duration::from_secs(3600));
        let command = match super::next(&rx, &mut pending, due, |_, _| false) {
            Err(super::Quit) => break,
            Ok(None) => {
                if save_due.is_some_and(|t| t <= Instant::now()) {
                    save_due = None;
                    save(&path, effect, &scene, &on_event);
                }
                continue;
            }
            Ok(Some((command, _done))) => command,
        };
        let before = (effect, scene.clone());
        match command {
            Command::Effect(e) => (effect, scene) = (e, None),
            Command::Scene(s) => (effect, scene) = (None, s),
            Command::SceneEdited(s) => (effect, scene) = (None, Some(s)),
            // a deleted scene stops
            Command::SetScenes(all)
                if scene
                    .as_ref()
                    .is_some_and(|s| all.iter().all(|a| a.name != s.name)) =>
            {
                scene = None
            }
            Command::AllOff => (effect, scene) = (None, None),
            _ => continue,
        }
        if effect != before.0 {
            on_event(Event::Effect(effect));
        }
        if scene != before.1 {
            on_event(Event::Scene(scene.as_ref().map(|s| s.name.clone())));
        }
        if (effect, &scene) != (before.0, &before.1) {
            save_due = Some(Instant::now() + SAVE_AFTER);
        }
    }
    if save_due.is_some() {
        save(&path, effect, &scene, &on_event);
    }
}

fn save(
    path: &Path,
    effect: Option<shimmer_api::Effect>,
    scene: &Option<Scene>,
    on_event: &impl Fn(Event),
) {
    let running = Running {
        effect,
        scene: scene.clone(),
    };
    if let Err(e) = shimmer_config::save(path, &running) {
        on_event(Event::Problem(format!("Could not save the effect.\n{e}")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shimmer_api::Kind;
    use std::sync::mpsc;

    #[test]
    fn the_running_effect_is_told_and_kept_for_the_next_start() {
        let path =
            std::env::temp_dir().join(format!("shimmer-running-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let (tx, rx) = mpsc::channel();
        let fire = Kind::Fire.defaults();
        tx.send((Command::Effect(Some(fire)), None)).unwrap();
        tx.send((
            Command::Colour {
                header: 60,
                first: 0,
                count: 1,
                rgb: [1, 2, 3],
            },
            None,
        ))
        .unwrap();
        drop(tx);
        let events = std::sync::Mutex::new(Vec::new());
        run(rx, |e| events.lock().unwrap().push(e), path.clone());
        let events = events.into_inner().unwrap();
        assert!(events.contains(&Event::Effect(Some(fire))));
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, Event::Effect(_)))
                .count(),
            2,
            "a colour on one output leaves the effect running"
        );
        let saved = shimmer_config::load::<Running>(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(saved.effect, Some(fire));
    }
}
