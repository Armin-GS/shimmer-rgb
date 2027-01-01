//! Load and temperature of the graphics card, read twice a second while an effect asks: Windows'
//! GPU engine performance counters and the temperature the display driver reports. Read only.

use shimmer_effects::{set_graphics_load, set_graphics_temperature};
use std::time::{Duration, Instant};
use windows::Wdk::Graphics::Direct3D::*;
use windows::Win32::System::Performance::*;
use windows::core::{Error, HRESULT};

static LEASE: crate::Lease = crate::Lease::new(crate::SENSORS);

const EVERY: Duration = Duration::from_millis(500);

/// Keeps the readings going for about a second.
pub fn want() {
    LEASE.want("graphics", || {
        crate::serve("The graphics card load", &LEASE, capture, || {
            set_graphics_load(0.0);
            set_graphics_temperature(0.0);
        })
    });
}

/// Handles of the graphics adapters, closed when dropped.
struct Adapters(Vec<u32>);

impl Adapters {
    /// Every adapter Windows lists; empty when listing fails.
    fn open() -> Self {
        let mut list = D3DKMT_ENUMADAPTERS2 {
            NumAdapters: 0,
            pAdapters: std::ptr::null_mut(),
        };
        // SAFETY: the first call only counts; the second fills `info`, which holds that many
        unsafe {
            if D3DKMTEnumAdapters2(&mut list).is_err() {
                return Adapters(Vec::new());
            }
            let mut info = vec![D3DKMT_ADAPTERINFO::default(); list.NumAdapters as usize];
            list.pAdapters = info.as_mut_ptr();
            if D3DKMTEnumAdapters2(&mut list).is_err() {
                return Adapters(Vec::new());
            }
            info.truncate(list.NumAdapters as usize);
            Adapters(info.iter().map(|a| a.hAdapter).collect())
        }
    }

    /// The highest adapter temperature in °C (reported in tenths); None when none reports one.
    fn warmest(&self) -> Option<f32> {
        let read = |adapter: u32| {
            let mut perf = D3DKMT_ADAPTER_PERFDATA::default();
            let mut q = D3DKMT_QUERYADAPTERINFO {
                hAdapter: adapter,
                Type: KMTQAITYPE_ADAPTERPERFDATA,
                pPrivateDriverData: (&raw mut perf).cast(),
                PrivateDriverDataSize: size_of::<D3DKMT_ADAPTER_PERFDATA>() as u32,
            };
            // SAFETY: `q` points at `perf` with its size
            let ok = unsafe { D3DKMTQueryAdapterInfo(&mut q) }.is_ok();
            (ok && perf.Temperature > 0).then(|| perf.Temperature as f32 / 10.0)
        };
        self.0.iter().filter_map(|&a| read(a)).reduce(f32::max)
    }
}

impl Drop for Adapters {
    fn drop(&mut self) {
        for &adapter in &self.0 {
            // SAFETY: a handle `open` received, closed once
            let _ = unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: adapter }) };
        }
    }
}

/// The open engine counters; the query closes when dropped.
struct Counters {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    buf: Vec<u64>,
}

impl Drop for Counters {
    fn drop(&mut self) {
        // SAFETY: the query `open` opened, closed once
        unsafe { PdhCloseQuery(self.query) };
    }
}

fn check(status: u32) -> windows::core::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(Error::from_hresult(HRESULT(status as i32)))
    }
}

impl Counters {
    fn open() -> windows::core::Result<Self> {
        let mut c = Counters {
            query: PDH_HQUERY::default(),
            counter: PDH_HCOUNTER::default(),
            buf: Vec::new(),
        };
        // SAFETY: plain PDH calls filling this value's handles
        unsafe {
            check(PdhOpenQueryW(None, 0, &mut c.query))?;
            check(PdhAddEnglishCounterW(
                c.query,
                windows::core::w!(r"\GPU Engine(*)\Utilization Percentage"),
                0,
                &mut c.counter,
            ))?;
            // a rate counter needs two samples; this is the first
            check(PdhCollectQueryData(c.query))?;
        }
        Ok(c)
    }

    /// The load since the last read (0 to 1); None when the engines changed between the two calls
    /// or there are none.
    fn read(&mut self) -> windows::core::Result<Option<f32>> {
        let (mut size, mut count) = (0u32, 0u32);
        // SAFETY: the item array is read only within the count and buffer the second call filled
        unsafe {
            check(PdhCollectQueryData(self.query))?;
            if PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                None,
            ) != PDH_MORE_DATA
            {
                return Ok(None);
            }
            self.buf.resize((size as usize).div_ceil(8), 0);
            if PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                Some(self.buf.as_mut_ptr().cast()),
            ) != 0
            {
                return Ok(None);
            }
            let items = std::slice::from_raw_parts(
                self.buf.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(),
                count as usize,
            );
            let named: Vec<(String, f64)> = items
                .iter()
                .filter(|i| i.FmtValue.CStatus == PDH_CSTATUS_VALID_DATA)
                .map(|i| {
                    (
                        i.szName.to_string().unwrap_or_default(),
                        i.FmtValue.Anonymous.doubleValue,
                    )
                })
                .collect();
            Ok(Some(busiest(named.iter().map(|(n, v)| (n.as_str(), *v)))))
        }
    }
}

/// Reads until nothing asked for a second.
fn capture() -> windows::core::Result<()> {
    let (mut counters, adapters) = (Counters::open()?, Adapters::open());
    let (mut shown, mut asked) = (0.0f32, Instant::now());
    loop {
        std::thread::sleep(EVERY);
        if LEASE.asked() {
            asked = Instant::now();
        } else if asked.elapsed() > Duration::from_secs(1) {
            set_graphics_load(0.0);
            set_graphics_temperature(0.0);
            return Ok(());
        }
        set_graphics_temperature(adapters.warmest().unwrap_or(0.0));
        if let Some(v) = counters.read()? {
            shown += (v - shown) / 2.0;
            set_graphics_load(shown);
        }
    }
}

/// The load of the busiest engine, 0 to 1. Each item is one process's percentage of one engine
/// (`pid_<n>_luid_<adapter>_phys_<n>_eng_<n>_engtype_<kind>`); an engine's items add up.
fn busiest<'a>(items: impl IntoIterator<Item = (&'a str, f64)>) -> f32 {
    let mut engines: Vec<(&str, f64)> = Vec::new();
    for (name, v) in items {
        let engine = name.find("luid").map_or(name, |i| &name[i..]);
        match engines.iter_mut().find(|(e, _)| *e == engine) {
            Some((_, sum)) => *sum += v,
            None => engines.push((engine, v)),
        }
    }
    (engines.iter().map(|(_, s)| *s).fold(0.0, f64::max) / 100.0).clamp(0.0, 1.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_is_the_busiest_engine_summed_over_processes() {
        let e = |pid: u32, eng: u32| {
            format!("pid_{pid}_luid_0x00000000_0x0000D1A2_phys_0_eng_{eng}_engtype_3D")
        };
        let (a, b, c) = (e(4, 0), e(9, 0), e(9, 3));
        assert_eq!(
            busiest([(a.as_str(), 30.0), (b.as_str(), 25.0), (c.as_str(), 40.0)]),
            0.55
        );
        assert_eq!(busiest([(c.as_str(), 140.0)]), 1.0, "capped");
        assert_eq!(busiest([]), 0.0);
        // a PC may lack these counters
        if let Ok(mut c) = Counters::open() {
            std::thread::sleep(Duration::from_millis(100));
            assert!(c.read().unwrap().is_none_or(|v| (0.0..=1.0).contains(&v)));
        }
    }
}
