//! Processor load from the system's idle, kernel and user times, sampled by the calling frame.

use shimmer_effects::set_load;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::GetSystemTimes;

/// The last sample: its time, the idle, kernel and user times, and the load shown.
static LAST: Mutex<Option<(Instant, [u64; 3], f32)>> = Mutex::new(None);

/// Updates the load when the last sample is at least 250 ms old, easing halfway to the new value.
/// A sample older than 2 s restarts from 0.
pub fn want() {
    crate::ask(crate::SENSORS);
    let mut last = LAST.lock().unwrap();
    if last.is_some_and(|(at, ..)| at.elapsed() < Duration::from_millis(250)) {
        return;
    }
    let Some(now) = times() else { return };
    let shown = match *last {
        Some((at, before, shown)) if at.elapsed() < Duration::from_secs(2) => {
            shown + (busy(before, now) - shown) / 2.0
        }
        _ => 0.0,
    };
    set_load(shown);
    *last = Some((Instant::now(), now, shown));
}

/// The share of time not idle between two samples of [idle, kernel, user]; kernel includes idle.
fn busy(before: [u64; 3], now: [u64; 3]) -> f32 {
    let [idle, kernel, user] = [0, 1, 2].map(|i| now[i].saturating_sub(before[i]));
    let total = kernel + user;
    if total == 0 {
        0.0
    } else {
        (total - idle.min(total)) as f32 / total as f32
    }
}

fn times() -> Option<[u64; 3]> {
    let mut t = [FILETIME::default(); 3];
    let [idle, kernel, user] = &mut t;
    // SAFETY: three valid FILETIME locations for the call to fill
    unsafe { GetSystemTimes(Some(idle), Some(kernel), Some(user)) }.ok()?;
    Some(t.map(|f| u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_is_the_share_of_time_not_idle() {
        // 100 ticks: 30 idle (within kernel's 60), 40 user
        assert_eq!(busy([5, 10, 20], [35, 70, 60]), 0.7);
        assert_eq!(busy([1, 2, 3], [1, 2, 3]), 0.0, "no time passed");
        assert_eq!(busy([0, 0, 0], [50, 50, 0]), 0.0, "all idle");
        assert!(times().is_some());
    }
}
