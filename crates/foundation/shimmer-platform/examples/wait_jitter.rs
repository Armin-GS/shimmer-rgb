//! Measures how late an ordinary channel wait and `sleep_precise` end, for 33 ms and 16 ms.
use std::time::{Duration, Instant};

fn report(name: &str, gap: Duration, mut wait: impl FnMut(Duration)) {
    let mut late: Vec<f64> = (0..120)
        .map(|_| {
            let t = Instant::now();
            wait(gap);
            (t.elapsed().as_secs_f64() - gap.as_secs_f64()) * 1000.0
        })
        .collect();
    late.sort_by(f64::total_cmp);
    println!(
        "{name:>8} {:>3} ms: median {:5.2} ms late, 95th {:5.2}, worst {:5.2}",
        gap.as_millis(),
        late[60],
        late[114],
        late[119]
    );
}

fn main() {
    let (_tx, rx) = std::sync::mpsc::channel::<()>();
    for ms in [33, 16] {
        let gap = Duration::from_millis(ms);
        report("channel", gap, |d| drop(rx.recv_timeout(d)));
        report("precise", gap, shimmer_platform::sleep_precise);
    }
}
