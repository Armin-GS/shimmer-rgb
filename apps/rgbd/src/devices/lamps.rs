//! The link to Windows Dynamic Lighting, used while Shimmer RGB drives the devices: lists the lamp
//! arrays it does not drive directly and sends each its colours, no sooner than the array's
//! shortest update time (`docs/hardware/windows-dynamic-lighting.md`).

use shimmer_api::Event;
use shimmer_devices::providers::lamparray::{self, Array};
use std::time::{Duration, Instant};

/// Time between array lists.
const RELIST: Duration = Duration::from_secs(10);
/// Time between checks whether Windows lets Shimmer RGB light the arrays.
const LOOK: Duration = Duration::from_secs(1);

pub(super) struct Link {
    ids: Vec<String>,
    arrays: Vec<Array>,
    /// When each array may take its next colours.
    next: Vec<Instant>,
    available: bool,
    relist: Instant,
    look: Instant,
    /// A failure was reported since the list last changed.
    told: bool,
}

impl Link {
    /// The first list is read at the first `upkeep`.
    pub fn new(on_event: &impl Fn(Event)) -> Self {
        on_event(Event::Lamps {
            arrays: Vec::new(),
            available: false,
        });
        let now = Instant::now();
        Self {
            ids: Vec::new(),
            arrays: Vec::new(),
            next: Vec::new(),
            available: false,
            relist: now,
            look: now,
            told: false,
        }
    }

    fn event(&self) -> Event {
        let arrays = self
            .arrays
            .iter()
            .map(|a| {
                (
                    a.key.clone(),
                    a.name.clone(),
                    a.lamps().min(usize::from(u16::MAX)) as u16,
                    a.spots.clone(),
                )
            })
            .collect();
        Event::Lamps {
            arrays,
            available: self.available,
        }
    }

    fn tell(&mut self, problem: String, on_event: &impl Fn(Event)) {
        if !self.told {
            self.told = true;
            on_event(Event::Problem(problem));
        }
    }

    /// Opens the arrays again when the list changed, and tells the UI of a change in the list or in
    /// whether they can be lit; returns when to look again.
    pub fn upkeep(&mut self, now: Instant, on_event: &impl Fn(Event)) -> Instant {
        if now < self.look {
            return self.look;
        }
        self.look = now + LOOK;
        let mut changed = false;
        if now >= self.relist {
            self.relist = now + RELIST;
            match lamparray::ids() {
                Ok(ids) if ids != self.ids => {
                    self.arrays = lamparray::open(&ids);
                    self.next = vec![now; self.arrays.len()];
                    (self.ids, self.told, changed) = (ids, false, true);
                }
                Ok(_) => {}
                Err(e) => self.tell(
                    format!("Windows Dynamic Lighting cannot list its devices ({e})."),
                    on_event,
                ),
            }
        }
        let available = !self.arrays.is_empty() && self.arrays.iter().all(Array::available);
        if changed || available != self.available {
            self.available = available;
            on_event(self.event());
        }
        self.look
    }

    /// Sends `colours` to the array at `address` ("lamparray:" and its key); empty `colours` turn
    /// it dark at once. Returns whether it shows them, `None` while it is missing or its pace holds
    /// the frame back.
    pub fn send(
        &mut self,
        address: &str,
        colours: &[[u8; 3]],
        on_event: &impl Fn(Event),
    ) -> Option<bool> {
        let key = address.strip_prefix(shimmer_config::LAMPS);
        let i = self
            .arrays
            .iter()
            .position(|a| Some(a.key.as_str()) == key)?;
        let now = Instant::now();
        if now < self.next[i] && !colours.is_empty() {
            return None;
        }
        match self.arrays[i].send(colours) {
            Ok(true) => {
                self.next[i] =
                    now + Duration::from_nanos(self.arrays[i].min_interval.max(0) as u64 * 100)
            }
            Ok(false) => {}
            Err(e) => {
                self.tell(
                    format!(
                        "Could not light {} through Windows Dynamic Lighting ({e}).",
                        self.arrays[i].name
                    ),
                    on_event,
                );
                return Some(false);
            }
        }
        Some(true)
    }
}
