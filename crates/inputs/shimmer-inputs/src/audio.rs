//! Loopback capture of a Windows audio output, metered into loudness, three bands and `BANDS`
//! narrow bands. Stops about a second after the last `want`.

use shimmer_effects::{Audio, BANDS, set_audio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::time::Duration;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    DEVICE_STATE_ACTIVE, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STGM_READ,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::core::HSTRING;

static LEASE: crate::Lease = crate::Lease::new(crate::AUDIO);

/// Time between reads of the capture.
const TICK: Duration = Duration::from_millis(20);
/// Ticks without a `want` before the capture stops; also ticks between checks of the output.
const RECHECK: u32 = 50;

/// The chosen output's endpoint id; empty for the default output.
static CHOSEN: Mutex<String> = Mutex::new(String::new());
/// Strength of the values, in percent.
static SENSITIVITY: AtomicU8 = AtomicU8::new(100);

/// Keeps the capture running for about a second, starting it if needed.
pub fn want() {
    LEASE.want("audio", || {
        crate::serve("Sound for the audio effects", &LEASE, capture, || {
            set_audio(Audio::default())
        })
    });
}

/// Chooses the output by endpoint id; empty or unplugged: the default output.
pub fn choose(id: &str) {
    id.clone_into(&mut CHOSEN.lock().unwrap());
}

/// Sets the strength of the values, in percent (50 to 200).
pub fn set_sensitivity(percent: u8) {
    SENSITIVITY.store(percent.clamp(50, 200), Relaxed);
}

/// The active outputs, as (endpoint id, name).
pub fn outputs() -> Vec<(String, String)> {
    #[cfg(feature = "sim")]
    return vec![("speakers".into(), "Simulated speakers".into())];
    // SAFETY: plain COM calls on this thread's interfaces; the property value is read while it
    // holds a string and cleared after
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let list = || -> windows::core::Result<Vec<(String, String)>> {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let all = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            Ok((0..all.GetCount()?)
                .filter_map(|i| all.Item(i).ok())
                .filter_map(|d| {
                    let store = d.OpenPropertyStore(STGM_READ).ok()?;
                    let mut v = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
                    let name = (v.Anonymous.Anonymous.vt == VT_LPWSTR)
                        .then(|| v.Anonymous.Anonymous.Anonymous.pwszVal.to_string().ok())
                        .flatten();
                    let _ = PropVariantClear(&mut v);
                    Some((id(&d).ok()?, name?))
                })
                .collect())
        };
        list().unwrap_or_default()
    }
}

unsafe fn id(device: &IMMDevice) -> windows::core::Result<String> {
    // SAFETY: GetId's string is freed once copied
    unsafe {
        let p = device.GetId()?;
        let s = p.to_string();
        CoTaskMemFree(Some(p.0 as _));
        s.map_err(|_| windows::core::Error::empty())
    }
}

/// The chosen output while it is active, else the default.
unsafe fn pick(devices: &IMMDeviceEnumerator) -> windows::core::Result<IMMDevice> {
    // SAFETY: plain COM calls on the caller's enumerator
    unsafe {
        let chosen = CHOSEN.lock().unwrap().clone();
        if !chosen.is_empty() {
            if let Ok(d) = devices.GetDevice(&HSTRING::from(chosen)) {
                if d.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE) {
                    return Ok(d);
                }
            }
        }
        devices.GetDefaultAudioEndpoint(eRender, eConsole)
    }
}

/// Captures until nothing asks for it or the output to capture changes.
fn capture() -> windows::core::Result<()> {
    #[cfg(feature = "sim")]
    return crate::sim::audio(&LEASE);
    // SAFETY: plain COM calls on this thread's interfaces; the buffer pointer is read only between
    // GetBuffer and ReleaseBuffer, for the frame count GetBuffer gave
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let (device, chosen) = (pick(&devices)?, CHOSEN.lock().unwrap().clone());
        let first = id(&device)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let f = *format;
        // only a 32-bit float mix format is read (3: float, 0xFFFE: extensible)
        let float = f.wBitsPerSample == 32 && matches!(f.wFormatTag, 3 | 0xFFFE);
        let done = if float {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                1_000_000,
                0,
                format,
                None,
            )
        } else {
            Err(windows::core::Error::empty())
        };
        CoTaskMemFree(Some(format as _));
        done?;
        let reader: IAudioCaptureClient = client.GetService()?;
        let channels = usize::from(f.nChannels.max(1));
        let mut meter = Meter::new(f.nSamplesPerSec.max(8000) as f32);
        client.Start()?;
        let (mut ticks, mut idle) = (0, 0);
        while idle < RECHECK {
            std::thread::sleep(TICK);
            idle = if LEASE.asked() { 0 } else { idle + 1 };
            while reader.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                reader.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let n = frames as usize * channels;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    (0..frames).for_each(|_| meter.push(0.0));
                } else {
                    let samples = std::slice::from_raw_parts(data as *const f32, n);
                    for frame in samples.chunks_exact(channels) {
                        meter.push(frame.iter().sum::<f32>() / channels as f32);
                    }
                }
                reader.ReleaseBuffer(frames)?;
            }
            set_audio(meter.tick(SENSITIVITY.load(Relaxed)));
            ticks += 1;
            if *CHOSEN.lock().unwrap() != chosen
                || (ticks % RECHECK == 0 && id(&pick(&devices)?)? != first)
            {
                break;
            }
        }
        set_audio(Audio::default());
        client.Stop()
    }
}

/// Turns samples into `Audio`: loudness, bass (under 150 Hz), mid and treble (over 4 kHz), each
/// scaled by its own recent peak; `BANDS` narrow bands, half an octave apart from 50 Hz up, scaled
/// by their shared recent peak.
struct Meter {
    low: [f32; 2],
    lows: [f32; 2],
    sums: [f32; 4],
    count: u32,
    peaks: [f32; 4],
    out: [f32; 4],
    /// Each band's band-pass coefficients (`b0`, `a1`, `a2`; `b1` is 0, `b2` is `-b0`) and state.
    filters: [[f32; 3]; BANDS],
    states: [[f32; 2]; BANDS],
    band_sums: [f32; BANDS],
    band_peak: f32,
    bands: [f32; BANDS],
}

impl Meter {
    fn new(rate: f32) -> Self {
        let pole = |hz: f32| 1.0 - (-std::f32::consts::TAU * hz / rate).exp();
        // constant-gain band-pass filters half an octave wide, centres under the Nyquist limit
        let filters = std::array::from_fn(|i| {
            let hz = (50.0 * 2f32.powf(i as f32 / 2.0)).min(0.45 * rate);
            let w = std::f32::consts::TAU * hz / rate;
            let alpha = w.sin() / (2.0 * 2.9);
            let a0 = 1.0 + alpha;
            [alpha / a0, -2.0 * w.cos() / a0, (1.0 - alpha) / a0]
        });
        Meter {
            low: [pole(150.0), pole(4000.0)],
            lows: [0.0; 2],
            sums: [0.0; 4],
            count: 0,
            peaks: [0.0; 4],
            out: [0.0; 4],
            filters,
            states: [[0.0; 2]; BANDS],
            band_sums: [0.0; BANDS],
            band_peak: 0.0,
            bands: [0.0; BANDS],
        }
    }

    fn push(&mut self, x: f32) {
        for (l, a) in self.lows.iter_mut().zip(self.low) {
            *l += a * (x - *l);
        }
        let [bass, below4k] = self.lows;
        for (s, v) in self
            .sums
            .iter_mut()
            .zip([x, bass, below4k - bass, x - below4k])
        {
            *s += v * v;
        }
        for ((&[b0, a1, a2], z), sum) in self
            .filters
            .iter()
            .zip(&mut self.states)
            .zip(&mut self.band_sums)
        {
            let y = b0 * x + z[0];
            (z[0], z[1]) = (z[1] - a1 * y, -b0 * x - a2 * y);
            *sum += y * y;
        }
        self.count += 1;
    }

    /// The values since the last tick, scaled by `sensitivity` percent.
    fn tick(&mut self, sensitivity: u8) -> Audio {
        let (n, gain) = (self.count.max(1) as f32, f32::from(sensitivity) / 100.0);
        // rises fast, falls slowly
        let ease = |out: &mut f32, v: f32| *out += (v - *out) * if v > *out { 0.6 } else { 0.15 };
        for i in 0..4 {
            let rms = (self.sums[i] / n).sqrt();
            // the peak halves in about 3 s; its floor keeps silence and hiss low
            self.peaks[i] = rms.max(self.peaks[i] * 0.995).max(0.005 / gain);
            ease(&mut self.out[i], (rms / self.peaks[i] * gain).min(1.0));
        }
        let rms = self.band_sums.map(|s| (s / n).sqrt());
        self.band_peak = rms
            .iter()
            .fold(self.band_peak * 0.995, |p, &r| p.max(r))
            .max(0.003 / gain);
        for (out, r) in self.bands.iter_mut().zip(rms) {
            ease(out, (r / self.band_peak * gain).min(1.0));
        }
        (self.sums, self.band_sums, self.count) = ([0.0; 4], [0.0; BANDS], 0);
        let [level, bass, mid, treble] = self.out;
        Audio {
            level,
            bass,
            mid,
            treble,
            bands: self.bands,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listen(m: &mut Meter, hz: f32, ticks: usize, sensitivity: u8) -> Audio {
        let mut a = Audio::default();
        for t in 0..ticks {
            for i in 0..960 {
                let s = (t * 960 + i) as f32 / 48_000.0;
                m.push(0.3 * (std::f32::consts::TAU * hz * s).sin());
            }
            a = m.tick(sensitivity);
        }
        a
    }

    #[test]
    fn bass_and_treble_land_in_their_bands_and_silence_fades() {
        let mut m = Meter::new(48_000.0);
        let low = listen(&mut m, 60.0, 50, 100);
        assert!(low.level > 0.8 && low.bass > 0.8, "{low:?}");
        let high = listen(&mut m, 9_000.0, 50, 100);
        assert!(high.treble > 0.8 && high.treble > high.bass, "{high:?}");
        let quiet = (0..100).fold(Audio::default(), |_, _| m.tick(100));
        assert!(quiet.level < 0.01 && quiet.treble < 0.01, "{quiet:?}");
    }

    #[test]
    fn a_tone_lights_its_own_band_of_the_spectrum() {
        // band i is centred on 50 * 2^(i/2) Hz; band 8 is 800 Hz
        let a = listen(&mut Meter::new(48_000.0), 800.0, 50, 100);
        let top = (0..BANDS)
            .max_by(|&i, &j| a.bands[i].total_cmp(&a.bands[j]))
            .unwrap();
        assert_eq!(top, 8, "{:?}", a.bands);
        assert!(
            a.bands[8] > 0.8 && a.bands[0] < 0.2 && a.bands[BANDS - 1] < 0.2,
            "{:?}",
            a.bands
        );
        let low = listen(&mut Meter::new(8_000.0), 60.0, 50, 100);
        assert!(
            low.bands.iter().all(|v| v.is_finite()) && low.bands[0] > 0.5,
            "stable at a low sample rate: {:?}",
            low.bands
        );
    }

    #[test]
    fn half_the_sensitivity_reads_a_steady_tone_at_about_half() {
        let half = listen(&mut Meter::new(48_000.0), 60.0, 50, 50);
        assert!((0.4..0.6).contains(&half.level), "{half:?}");
    }
}
