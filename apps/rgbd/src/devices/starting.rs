//! Which devices are being started, on disk: a device whose start took the program or the PC down is
//! still named there at the next start, and is left alone until the user turns it off and on.
//! Devices start side by side, so after a crash with several of them starting, the next start tries
//! these one at a time; if it happens again, the one named then is to blame.
//! `devices-starting.txt` in the settings folder holds a line for each: its state, then its key.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Mutex;

/// What the search for memory modules is noted as.
pub const RAM: &str = "ram";

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Starting,
    /// Starting beside others when the program went down.
    Suspect,
    Held,
}

const WORDS: [(&str, State); 3] = [
    ("starting", State::Starting),
    ("suspect", State::Suspect),
    ("held", State::Held),
];

/// Whether a device may be started.
#[derive(Debug, PartialEq)]
pub enum May {
    Yes,
    /// Another one is tried first.
    Later,
    /// It took the program down and waits for the user.
    No,
}

struct Noted {
    file: PathBuf,
    all: BTreeMap<String, State>,
    /// One at a time, until this program ends.
    one_by_one: bool,
}

static NOTED: Mutex<Option<Noted>> = Mutex::new(None);

/// Reads what the last run left in `file`.
pub fn read(file: PathBuf) {
    let text = shimmer_platform::as_user(|| std::fs::read_to_string(&file)).unwrap_or_default();
    let mut all: BTreeMap<String, State> = (text.lines())
        .filter_map(|l| l.split_once(' '))
        .filter_map(|(w, key)| Some((key.into(), WORDS.iter().find(|s| s.0 == w)?.1)))
        .collect();
    let starting = all.values().filter(|s| **s == State::Starting).count();
    let was = if starting > 1 {
        State::Suspect
    } else {
        State::Held
    };
    for s in all.values_mut().filter(|s| **s == State::Starting) {
        *s = was;
    }
    let one_by_one = all.values().any(|s| *s == State::Suspect);
    let noted = Noted {
        file,
        all,
        one_by_one,
    };
    let _ = noted.write();
    *NOTED.lock().unwrap() = Some(noted);
}

impl Noted {
    /// Writes the file through to the disk, so it outlives a crash of the PC; none when nothing is
    /// noted.
    fn write(&self) -> io::Result<()> {
        let text: String = (self.all.iter())
            .filter_map(|(key, s)| Some(format!("{} {key}\n", WORDS.iter().find(|w| w.1 == *s)?.0)))
            .collect();
        shimmer_platform::as_user(|| {
            if text.is_empty() {
                return match self.file.exists() {
                    true => std::fs::remove_file(&self.file),
                    false => Ok(()),
                };
            }
            let mut f = std::fs::File::create(&self.file)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()
        })
    }
}

/// Device `key` is to be started now: notes it, unless it must wait.
pub fn begin(key: &str) -> May {
    let mut noted = NOTED.lock().unwrap();
    let Some(n) = noted.as_mut() else {
        return May::Yes;
    };
    if n.all.get(key) == Some(&State::Held) {
        return May::No;
    }
    if n.one_by_one && n.all.values().any(|s| *s == State::Starting) {
        return May::Later;
    }
    n.all.insert(key.into(), State::Starting);
    let _ = n.write(); // unwritten, a crash only goes unnoticed
    May::Yes
}

/// Device `key` showed a frame or failed without harm.
pub fn end(key: &str) {
    drop_if(key, |s| s == State::Starting);
}

/// The user turned device `key` off: it may be started again.
pub fn release(key: &str) {
    drop_if(key, |_| true);
}

fn drop_if(key: &str, is: impl Fn(State) -> bool) {
    let mut noted = NOTED.lock().unwrap();
    let Some(n) = noted.as_mut() else { return };
    if n.all.get(key).is_some_and(|s| is(*s)) {
        n.all.remove(key);
        let _ = n.write();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_that_took_the_program_down_is_found_and_held_until_released() {
        let file =
            std::env::temp_dir().join(format!("shimmer-starting-{}.txt", std::process::id()));
        let on_disk = || std::fs::read_to_string(&file).unwrap_or_default();
        read(file.clone());
        assert_eq!(
            [begin("bad"), begin("good"), begin("shown")],
            [May::Yes, May::Yes, May::Yes]
        );
        end("shown");
        assert_eq!(on_disk(), "starting bad\nstarting good\n");
        // down with two starting: the next start takes them one at a time
        read(file.clone());
        assert_eq!([begin("good"), begin("bad")], [May::Yes, May::Later]);
        end("good");
        assert_eq!([begin("bad"), begin("good")], [May::Yes, May::Later]);
        // down again, with one: that one is held, the others start side by side
        read(file.clone());
        assert_eq!(
            [begin("bad"), begin("good"), begin("shown")],
            [May::No, May::Yes, May::Yes]
        );
        end("bad");
        assert_eq!(begin("bad"), May::No, "only the user releases it");
        release("bad");
        assert_eq!(begin("bad"), May::Yes);
        for key in ["bad", "good", "shown"] {
            end(key);
        }
        assert!(!file.exists(), "nothing left to note");
    }
}
