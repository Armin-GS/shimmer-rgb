//! The thread of each USB device or board: opens it, then sends its frames until the link quits.

use super::{Board, Driven, Family, Mail, Shared, laptop, model, open_laptop};
use shimmer_devices::vendors::{
    asrock, asus::board as aura, asus::mouse, corsair, gigabyte, lianli, msi, nzxt,
};
use shimmer_transport::Hid;
use std::io;
use std::time::{Duration, Instant};

/// An unchanged frame is sent again after this long.
const REFRESH: Duration = Duration::from_secs(1);
/// Least time between RAM frames.
const RAM_FRAME_MS: u64 = 80;

/// A device's thread: opens it and streams its frames.
pub(super) fn drive(d: &'static Driven, mail: &Shared) {
    finish(
        mail,
        open_driven(d).and_then(|mut devs| stream(d, &mut devs, mail)),
    );
}

/// The device's collection, then the protocol's second one.
fn open_driven(d: &Driven) -> io::Result<Vec<impl Hid + use<>>> {
    let open = |i, page, usage| shimmer_transport::open_hid_match(d.vid, d.pid, i, page, usage);
    let mut devs = vec![open(d.interface, d.usage_page, d.usage)?];
    if let Some((i, page, usage)) = d.protocol.second {
        devs.push(open((i >= 0).then_some(i.into()), Some(page), usage)?);
    }
    Ok(devs)
}

/// A board's thread.
pub(super) fn drive_board(b: &Board, mail: &Shared) {
    let open = |page, usage| shimmer_transport::open_hid_match(b.vid, b.pid, None, page, usage);
    let result = match &b.family {
        Family::Aura(l) => {
            let (page, usage) = aura::collection(b.pid);
            open(page, usage).and_then(|mut dev| stream_aura(l, &b.fixed, &mut dev, mail))
        }
        Family::Msi(m, mode) => open(Some(msi::PAGE), Some(msi::USAGE))
            .and_then(|mut dev| stream_msi(m, *mode, &b.fixed, &mut dev, mail)),
        Family::Nzxt(_) => {
            open(None, None).and_then(|mut dev| stream_nzxt(b.pid, &b.fixed, &mut dev, mail))
        }
        Family::Corsair(_) => shimmer_platform::NamedMutex::open(corsair::MUTEX).and_then(|turn| {
            open(None, None)
                .and_then(|mut dev| stream_corsair(b.pid, &b.fixed, &mut dev, &turn, mail))
        }),
        Family::Asrock(l) => open(None, None).and_then(|mut dev| stream_asrock(l, &mut dev, mail)),
        Family::LianLi(k) => {
            shimmer_transport::open_hid_match(b.vid, b.pid, Some(lianli::INTERFACE), None, None)
                .and_then(|mut dev| stream_lianli(*k, &mut dev, mail))
        }
        Family::Ram(r) => stream_ram(r, mail),
        Family::Hub(d) => open_driven(d).and_then(|mut devs| stream(d, &mut devs, mail)),
        Family::Laptop(l) => stream_laptop(b.pid, l, mail),
        Family::OmniKeyboard => shimmer_transport::open_hid_match(
            b.vid,
            mouse::OMNI_PID,
            None,
            Some(mouse::OMNI_KEYBOARD_PAGE),
            None,
        )
        .and_then(|mut dev| {
            pump(
                mail,
                1,
                |_, _| 1,
                |c| dev.write(&mouse::omni_keyboard_colour(c[0][0])),
            )
        }),
        Family::Fusion2 {
            zones,
            orders,
            limits,
        } => open(Some(gigabyte::USAGE_PAGE), Some(gigabyte::USAGE)).and_then(|dev| {
            let mut f = gigabyte::Fusion2::new(dev, b.pid);
            stream_fusion2(zones, orders, limits, &mut f, mail)
        }),
        Family::Unread => Ok(()),
    };
    finish(mail, result);
}

/// Opens what laptop device `pid` needs and sends each frame until the link quits.
fn stream_laptop(pid: u16, l: &laptop::Layout, mail: &Shared) -> io::Result<()> {
    let (aura, wide, _) = laptop::collections(pid, model());
    let lamps = matches!(l.keyboard, Some(laptop::Keyboard::Lamps { .. }));
    let needs_aura = (l.keyboard.is_some() && !lamps)
        || l.outputs.iter().any(|o| o.part == laptop::Part::RearLight);
    let aura = match open_laptop(pid, aura) {
        Err(e) if needs_aura => return Err(e),
        r => r.ok().flatten(),
    };
    let array = lamps
        .then(|| {
            shimmer_transport::open_hid_match(
                laptop::VID,
                pid,
                None,
                Some(laptop::LIGHTING_PAGE),
                None,
            )
        })
        .transpose()?;
    let wide = match l.slash.is_some()
        || l.matrix.is_some()
        || l.outputs.iter().any(|o| o.part == laptop::Part::Dock)
    {
        true => open_laptop(pid, wide)?,
        false => None,
    };
    let acpi = (pid == laptop::ACPI_PID)
        .then(laptop::Acpi::open)
        .transpose()?;
    let mut d = laptop::Driver::new(l.clone(), aura, array, wide, acpi);
    d.start()?;
    pump(
        mail,
        l.outputs.len(),
        |ch, _| usize::from(l.outputs[ch].leds),
        |colours| {
            let once = std::mem::take(&mut mail.0.lock().unwrap().once);
            for k in once {
                d.keep(k)?;
            }
            d.frame(colours).map(drop)
        },
    )
}

/// Shown when Windows drives the Gigabyte board at the start.
const WINDOWS_HAS_IT: &str = "Windows Dynamic Lighting controls the motherboard lighting. In Windows Settings, Personalization, Dynamic Lighting, turn it off for this board (or turn off \"Use Dynamic Lighting on my devices\"); Shimmer RGB takes the board over within a few seconds";
/// Shown when Windows takes the Gigabyte board while it is lit.
const WINDOWS_TOOK_IT: &str = "Windows Dynamic Lighting took over the motherboard lighting. Turn Dynamic Lighting off for this board in Windows Settings, Personalization, Dynamic Lighting; Shimmer RGB takes the board back within a few seconds";
/// After a start, and when lit again from dark, a Gigabyte board's headers are claimed every
/// `SETTLE` for `SETTLE_FOR`: the controller can restart its stored effect late.
const SETTLE: Duration = Duration::from_secs(2);
const SETTLE_FOR: Duration = Duration::from_secs(30);
/// How often a lit Gigabyte board checks whether Windows took it.
const LOOK_AGAIN: Duration = Duration::from_secs(5);

/// Starts a Gigabyte board, then sends each frame: the changed headers and a commit, then the
/// changed single-colour zones. A board Windows Dynamic Lighting uses is left alone. Every zone
/// goes dark at the end.
fn stream_fusion2<H: Hid>(
    zones: &[gigabyte::Zone],
    orders: &[Option<[usize; 3]>; 6],
    limits: &[u16; 6],
    f: &mut gigabyte::Fusion2<H>,
    mail: &Shared,
) -> io::Result<()> {
    let pid = f.pid();
    let windows = || {
        shimmer_platform::dynamic_lighting_uses(&format!("VID_{:04X}&PID_{pid:04X}", gigabyte::VID))
    };
    f.info()?; // reads whether it has a Dynamic Lighting mode
    if f.has_lamp_array() && windows() {
        return Err(io::Error::new(io::ErrorKind::ResourceBusy, WINDOWS_HAS_IT));
    }
    f.start()?;
    let (mut settle, mut claimed, mut looked) = (Instant::now(), Instant::now(), Instant::now());
    let (mut shown, mut singles) = (vec![Vec::new(); zones.len()], Vec::new());
    let mut was_dark = false;
    pump(
        mail,
        zones.len(),
        |ch, n| match zones[ch].argb {
            true => n.min(limits[zones[ch].header() as usize].into()),
            false => 1,
        },
        |colours| {
            let now = Instant::now();
            if f.has_lamp_array() && now - looked >= LOOK_AGAIN {
                looked = now;
                if windows() {
                    return Err(io::Error::new(io::ErrorKind::ResourceBusy, WINDOWS_TOOK_IT));
                }
            }
            let dark = colours.iter().flatten().all(|&p| p == [0; 3]);
            if std::mem::replace(&mut was_dark, dark) && !dark {
                f.start()?; // the controller may run its own effect after dark
                settle = now;
            }
            let claim = now - settle < SETTLE_FOR && now - claimed >= SETTLE;
            if claim {
                claimed = now;
                f.reassert()?;
            }
            let mut streamed = false;
            for ((z, c), was) in zones.iter().zip(colours).zip(&mut shown) {
                if !z.argb || c.is_empty() || (c == was && !claim) {
                    continue;
                }
                // a header without a valid stored colour order is not streamed
                if let Some(order) = orders[z.header() as usize] {
                    f.stream(z.header(), order, c)?;
                    streamed = true;
                }
            }
            if streamed {
                f.commit()?;
            }
            singles.clear();
            singles.extend(
                zones
                    .iter()
                    .zip(colours)
                    .zip(&shown)
                    .filter(|((z, c), was)| !z.argb && !c.is_empty() && (*c != *was || claim))
                    .map(|((z, c), _)| (z.led, c[0])),
            );
            f.zone_colours(&singles)?;
            for (was, c) in shown.iter_mut().zip(colours) {
                was.clone_from(c);
            }
            Ok(())
        },
    )?;
    f.stop()
}

fn finish(mail: &Shared, result: io::Result<()>) {
    let mut m = mail.0.lock().unwrap();
    if let Err(e) = result {
        (m.error, m.sent) = (Some(e.to_string()), Some(false));
    }
    m.done = true;
}

/// The report, if its driver may send it; `what` names it in the error.
fn checked<'a>(p: &'a [u8], allowed: fn(&[u8]) -> bool, what: &str) -> io::Result<&'a [u8]> {
    match allowed(p) {
        true => Ok(p),
        false => Err(io::Error::other(format!(
            "{what} outside the allowed commands"
        ))),
    }
}

/// The colours kept of a channel's `n`: its fixed LEDs, or at most `most` where that is 0.
fn sized(fixed: &[u16], most: usize) -> impl Fn(usize, usize) -> usize {
    move |ch, n| match fixed[ch] {
        0 => n.min(most),
        f => f.into(),
    }
}

/// The least time between two frames.
struct Pace(Duration, Option<Instant>);

impl Pace {
    fn new(ms: u64) -> Self {
        Self(Duration::from_millis(ms), None)
    }

    /// Waits until the next frame may go out.
    fn wait(&mut self) {
        if let Some(left) = self.1.and_then(|last| self.0.checked_sub(last.elapsed())) {
            std::thread::sleep(left);
        }
        self.1 = Some(Instant::now());
    }
}

/// `pump_every` with `REFRESH`.
fn pump(
    mail: &Shared,
    channels: usize,
    size: impl Fn(usize, usize) -> usize,
    send: impl FnMut(&[Vec<[u8; 3]>]) -> io::Result<()>,
) -> io::Result<()> {
    pump_every(REFRESH, mail, channels, size, send)
}

/// Hands each new frame, one colour list per channel, to `send`, and the last one again after
/// `repeat`, until the link quits. `size(channel, n)` gives the colours kept of `n`; no colours
/// means dark at the same length, and a channel never lit stays empty. `NotConnected` means a
/// wireless device asleep: its frame counts as neither shown nor failed and is retried every
/// `REFRESH`.
fn pump_every(
    repeat: Duration,
    mail: &Shared,
    channels: usize,
    size: impl Fn(usize, usize) -> usize,
    mut send: impl FnMut(&[Vec<[u8; 3]>]) -> io::Result<()>,
) -> io::Result<()> {
    let (lock, wake) = &**mail;
    let mut asleep = false;
    let mut colours = vec![Vec::new(); channels];
    let (mut shown, mut sent_at) = (None::<Vec<Vec<[u8; 3]>>>, Instant::now());
    loop {
        // pending settings send even an unchanged frame
        let once;
        {
            let mut m = lock.lock().unwrap();
            let after = if asleep { REFRESH } else { repeat };
            while !m.fresh.contains(&true) && !m.quit && sent_at.elapsed() < after {
                m = wake
                    .wait_timeout(m, after.saturating_sub(sent_at.elapsed()))
                    .unwrap()
                    .0;
            }
            if m.fresh.contains(&true) {
                let Mail {
                    colours: given,
                    fresh,
                    ..
                } = &mut *m;
                for (ch, ((c, g), f)) in colours.iter_mut().zip(given).zip(fresh).enumerate() {
                    if std::mem::take(f) {
                        let n = if g.is_empty() {
                            c.len()
                        } else {
                            size(ch, g.len())
                        };
                        c.clear();
                        c.extend(g.iter().take(n));
                        c.resize(n, [0; 3]);
                    }
                }
            } else if m.quit {
                return Ok(());
            } else if shown.is_none() {
                sent_at = Instant::now();
                continue;
            }
            once = !m.once.is_empty();
        }
        if !asleep && !once && shown.as_ref() == Some(&colours) && sent_at.elapsed() < repeat {
            continue;
        }
        let r = send(&colours);
        let was = asleep;
        asleep = matches!(&r, Err(e) if e.kind() == io::ErrorKind::NotConnected);
        {
            let mut m = lock.lock().unwrap();
            m.sent = (!asleep).then_some(r.is_ok());
            m.woke |= was && !asleep;
        }
        if !asleep {
            r?;
        }
        match &mut shown {
            Some(s) => s.clone_from(&colours),
            None => shown = Some(colours.clone()),
        }
        sent_at = Instant::now();
    }
}

/// Checks the device, sends its start packets and streams its frames. `devs`: its collection, then
/// the protocol's second one.
fn stream<H: Hid>(d: &Driven, devs: &mut [H], mail: &Shared) -> io::Result<()> {
    let second = devs.len() - 1;
    if let Some((id, len)) = d.protocol.check {
        let mut r = [0u8; 1024];
        r[0] = id;
        let n = devs[0].get_feature(&mut r)?;
        if !(usize::from(len)..=usize::from(len) + 1).contains(&n) {
            return Err(io::Error::other(format!(
                "report {id:02X} is {n} bytes, not {len}"
            )));
        }
    }
    // start packets never wait for an answer
    for p in d.start() {
        let dev = &mut devs[if d.protocol.second_for.0 { second } else { 0 }];
        match d.start_feature() {
            true => dev.send_feature(&p)?,
            false => dev.write(&p)?,
        }
        std::thread::sleep(Duration::from_millis(d.protocol.start_gap_ms.into()));
    }
    let (mut out, mut saved, end) = (Vec::new(), false, d.end());
    let hub = usize::from(d.protocol.channels);
    pump_every(
        Duration::from_secs(d.protocol.repeat_s.into()),
        mail,
        hub.max(1),
        |_, n| match hub {
            0 => d.leds.into(),
            _ => n.min(d.leds.into()),
        },
        |c| {
            // saved once, after the start packets or when writing is turned on
            let write = mail.0.lock().unwrap().write;
            if write && !saved {
                for p in d.save() {
                    let dev = &mut devs[if d.protocol.second_for.0 { second } else { 0 }];
                    send(d, dev, &p, d.start_feature())?;
                }
            }
            saved = write;
            let wait = |ms: u64| {
                if ms > 0 {
                    std::thread::sleep(Duration::from_millis(ms));
                }
            };
            // a hub's channels go out one after another; one never lit sends nothing
            for (ch, c) in c.iter().enumerate() {
                let d = match hub {
                    0 => *d,
                    _ if c.is_empty() => continue,
                    _ => d.on_channel(ch, c.len()),
                };
                d.frame(c, &mut out);
                if let Some(busy) = d.protocol.ready {
                    ready(&mut devs[0], &out[0], busy)?;
                }
                for (i, p) in out.iter().enumerate() {
                    let dev = &mut devs[if d.on_second(i) { second } else { 0 }];
                    send(&d, dev, p, d.feature(i))?;
                    wait(match d.protocol.before_feature {
                        Some(ms) if i < d.protocol.before.len() => ms.into(),
                        _ => d.protocol.gap_ms.into(),
                    });
                }
                wait(d.protocol.rest_ms.into());
            }
            for p in &end {
                send(d, &mut devs[0], p, d.protocol.feature)?;
            }
            Ok(())
        },
    )
}

/// Switches every effect channel to direct mode, then sends the lit channels of each frame.
fn stream_aura(
    l: &aura::Layout,
    fixed: &[u16],
    dev: &mut impl Hid,
    mail: &Shared,
) -> io::Result<()> {
    let mut write = |p: &[u8]| dev.write(checked(p, aura::allowed, "an ASUS Aura packet")?);
    if l.start {
        write(&aura::start())?;
    }
    for effect in 0..l.modes {
        write(&aura::direct_mode(l.kind, effect))?;
    }
    let mut out = Vec::new();
    pump(mail, fixed.len(), sized(fixed, l.max), |colours| {
        out.clear();
        for (c, ch) in colours.iter().zip(&l.channels) {
            if !c.is_empty() {
                aura::direct(l.kind, l.max, ch.direct, c, &mut out);
            }
        }
        out.iter().try_for_each(|p| write(p))
    })
}

/// Sends each frame of an MSI board. Once switched over, channels never lit go dark.
fn stream_msi(
    m: &msi::Board,
    mode: msi::Mode,
    fixed: &[u16],
    dev: &mut impl Hid,
    mail: &Shared,
) -> io::Result<()> {
    let mut sent = msi::Sent::default();
    pump(
        mail,
        fixed.len(),
        sized(fixed, msi::MAX_HEADER_LEDS),
        |colours| {
            msi::frame(m, mode, colours, &mut sent, |report, wait| {
                dev.send_feature(checked(report, msi::allowed, "an MSI report")?)?;
                std::thread::sleep(Duration::from_millis(wait));
                Ok(())
            })
        },
    )
}

/// Sends each frame of an NZXT controller.
fn stream_nzxt(pid: u16, fixed: &[u16], dev: &mut impl Hid, mail: &Shared) -> io::Result<()> {
    let mut out = Vec::new();
    pump(
        mail,
        fixed.len(),
        sized(fixed, nzxt::MAX_CHANNEL_LEDS),
        |colours| {
            out.clear();
            nzxt::frame(pid, colours, &mut out);
            out.iter()
                .try_for_each(|p| dev.write(checked(p, nzxt::allowed, "an NZXT report")?))
        },
    )
}

/// Sends a Corsair hub its opening request, then each frame, with 1 ms before each channel and the
/// show. The shared mutex `turn` is held for each report and its reply.
fn stream_corsair(
    pid: u16,
    fixed: &[u16],
    dev: &mut impl Hid,
    turn: &shimmer_platform::NamedMutex,
    mail: &Shared,
) -> io::Result<()> {
    let send = |dev: &mut _, p: &[u8; corsair::LEN]| {
        let _held = turn.lock(500)?;
        corsair::send(dev, fixed.len(), p)
    };
    if let Some(p) = corsair::hello(pid) {
        send(dev, &p)?;
    }
    let mut out = Vec::new();
    pump(
        mail,
        fixed.len(),
        sized(fixed, corsair::max_leds(pid)),
        |colours| {
            out.clear();
            corsair::frame(pid, colours, &mut out);
            out.iter().enumerate().try_for_each(|(i, p)| {
                if i > 0 && matches!(p[1], 0x38 | 0x33) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                send(dev, p)
            })
        },
    )
}

/// Sends each frame of an ASRock board, always whole: outputs never lit are dark.
fn stream_asrock(l: &asrock::Layout, dev: &mut impl Hid, mail: &Shared) -> io::Result<()> {
    let board = l.board_leds() > 0;
    // each output's ARGB header slot; none for the board's own LEDs
    let slots: Vec<Option<usize>> = std::iter::once(None)
        .filter(|_| board)
        .chain((0..3).filter(|&i| l.argb[i]).map(Some))
        .collect();
    let mut out = Vec::new();
    pump(
        mail,
        slots.len(),
        |ch, n| match slots[ch] {
            None => l.board_leds(),
            Some(_) => n.min(asrock::MAX_HEADER_LEDS),
        },
        |colours| {
            let mut headers: [&[[u8; 3]]; 3] = [&[], &[], &[]];
            let mut own: &[[u8; 3]] = &[];
            for (slot, c) in slots.iter().zip(colours) {
                match slot {
                    Some(i) => headers[*i] = c,
                    None => own = c,
                }
            }
            asrock::frame(l, own, headers, &mut out);
            out.iter()
                .try_for_each(|p| dev.write(checked(p, asrock::allowed, "an ASRock report")?))
        },
    )
}

/// Sends the lit RAM modules of each frame over the SMBus, at most one frame every `RAM_FRAME_MS`.
fn stream_ram(ram: &crate::devices::smbus::Ram, mail: &Shared) -> io::Result<()> {
    let modules = &ram.modules;
    let mut pace = Pace::new(RAM_FRAME_MS);
    pump(
        mail,
        modules.len(),
        |ch, _| modules[ch].leds.into(),
        |colours| {
            pace.wait();
            modules
                .iter()
                .zip(colours)
                .filter(|(_, c)| !c.is_empty())
                .try_for_each(|(m, c)| ram.set(m, c))
        },
    )
}

/// Sends each frame of a Lian Li controller. A fan hub: each lit channel's reports, a gap after
/// each. A Strimer: its start reports once, then each lit cable's strips and show, at most one
/// frame every `STRIMER_FRAME_MS`.
fn stream_lianli(kind: lianli::Kind, dev: &mut impl Hid, mail: &Shared) -> io::Result<()> {
    fn allowed(p: &[u8]) -> io::Result<&[u8]> {
        checked(p, lianli::allowed, "a Lian Li report")
    }
    let strimer = kind == lianli::Kind::Strimer;
    if strimer {
        for p in lianli::strimer_start() {
            dev.send_feature(allowed(&p)?)?;
        }
    }
    let (mut out, mut pace) = (Vec::new(), Pace::new(lianli::STRIMER_FRAME_MS));
    pump(
        mail,
        if strimer { 2 } else { 4 },
        |ch, n| match (kind, ch) {
            (lianli::Kind::Strimer, 0) => lianli::STRIMER_24_PIN,
            (lianli::Kind::Strimer, _) => n.min(lianli::STRIMER_GPU),
            (lianli::Kind::SlInfinity | lianli::Kind::Al, _) => n.min(lianli::SL_INFINITY_LEDS),
            (lianli::Kind::SlV2, _) => n.min(lianli::SL_V2_LEDS),
        },
        |colours| {
            if kind == lianli::Kind::SlInfinity {
                for (ch, c) in colours.iter().enumerate() {
                    out.clear();
                    lianli::channel(kind, ch as u8, c, &mut out);
                    if out.is_empty() {
                        continue;
                    }
                    for p in &out {
                        dev.write(allowed(p)?)?;
                    }
                    std::thread::sleep(Duration::from_millis(lianli::INFINITY_CHANNEL_MS));
                }
                std::thread::sleep(Duration::from_millis(lianli::INFINITY_FRAME_MS));
                return Ok(());
            }
            if !strimer {
                out.clear();
                for (ch, c) in colours.iter().enumerate() {
                    lianli::channel(kind, ch as u8, c, &mut out);
                }
                return out.iter().try_for_each(|p| {
                    dev.write(allowed(p)?)?;
                    std::thread::sleep(Duration::from_millis(lianli::HUB_GAP_MS));
                    Ok(())
                });
            }
            pace.wait();
            for (cable, c) in colours.iter().enumerate() {
                out.clear();
                let Some(show) = lianli::strimer(cable as u8, c, &mut out) else {
                    continue;
                };
                for p in &out {
                    dev.write(allowed(p)?)?;
                }
                dev.send_feature(allowed(&show)?)?;
            }
            Ok(())
        },
    )
}

/// Unrelated input reports skipped while waiting for a device's answer.
const MAX_READS: usize = 10;

/// Status reads, 20 ms apart, before a busy device's frame is given up.
const READY_TRIES: usize = 50;

/// Reads the status report shaped as `first` until its byte `at` is no longer `busy`.
fn ready(dev: &mut impl Hid, first: &[u8], (at, busy): (u8, u8)) -> io::Result<()> {
    let mut r = [0u8; 1024];
    for _ in 0..READY_TRIES {
        r[0] = first[0];
        let n = dev.get_input(&mut r[..first.len()])?;
        if n <= usize::from(at) || r[usize::from(at)] != busy {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "the device stayed busy",
    ))
}

fn send(d: &Driven, dev: &mut impl Hid, packet: &[u8], feature: bool) -> io::Result<()> {
    if feature {
        dev.send_feature(packet)?;
        if d.protocol.answers {
            // the answer must be read; it is not checked
            let mut reply = [0u8; 1024];
            let reply = &mut reply[..packet.len()];
            reply[0] = packet[0];
            dev.get_feature(reply)?;
        }
        return Ok(());
    }
    dev.write(packet)?;
    if !d.protocol.answers {
        return Ok(());
    }
    let mut reply = [0u8; 64];
    for _ in 0..MAX_READS {
        if dev.read(&mut reply, 2000)? == 0 {
            break;
        }
        if reply[..3] == packet[..3] {
            return Ok(());
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotConnected,
        "no answer from the device (asleep or off)",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use shimmer_devices::protocols;
    use shimmer_transport::Record;
    use std::sync::Arc;

    #[test]
    fn a_device_that_answers_again_is_marked_woke() {
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            m.colours = vec![vec![[1, 2, 3]]];
            m.fresh = vec![true];
        }
        let mut calls = 0;
        pump(
            &mail,
            1,
            |_, n| n,
            |_| {
                calls += 1;
                if calls == 1 {
                    return Err(io::ErrorKind::NotConnected.into());
                }
                mail.0.lock().unwrap().quit = true;
                Ok(())
            },
        )
        .unwrap();
        let m = mail.0.lock().unwrap();
        assert!(m.woke && m.sent == Some(true));
    }

    #[test]
    fn a_device_writes_its_memory_once_and_only_when_turned_on() {
        let d = &protocols::driven(0x1038, 0x1824)[0];
        for write in [false, true] {
            let mail: Shared = Arc::default();
            {
                let mut m = mail.0.lock().unwrap();
                (m.colours, m.fresh, m.quit, m.write) =
                    (vec![vec![[9, 8, 7]; 4]], vec![true], true, write);
            }
            let mut dev = Record::default();
            stream(d, std::slice::from_mut(&mut dev), &mail).unwrap();
            let saves = dev.sent.iter().filter(|p| p[..2] == [0, 0x09]).count();
            assert_eq!(saves, usize::from(write));
            assert_eq!(dev.sent.last().unwrap()[1], 0x0A, "the frame follows");
        }
    }

    #[test]
    fn packets_named_for_the_second_collection_go_there() {
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            (m.colours, m.fresh, m.quit) = (vec![vec![[9, 8, 7]; 200]], vec![true], true);
        }
        // start and commit on the first collection, keys on the second
        let d = &protocols::driven(0x046D, 0xC335)[0];
        let mut devs = [Record::default(), Record::default()];
        stream(d, &mut devs, &mail).unwrap();
        assert!(devs[0].sent.iter().all(|p| p[0] == 0x12));
        assert!(devs[1].sent.iter().all(|p| p[0] == 0x11));
        assert_eq!(devs[1].sent.len(), d.start().len() + d.protocol.then.len());
    }

    #[test]
    fn a_device_that_answers_is_read_after_each_frame_report() {
        let d = &protocols::driven(0x3282, 0x0005)[0];
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            (m.colours, m.fresh, m.quit) = (vec![vec![[9, 8, 7]; 147]], vec![true], true);
        }
        let mut dev = Record::default();
        dev.replies = vec![vec![0; 65]; 12].into();
        stream(d, std::slice::from_mut(&mut dev), &mail).unwrap();
        assert!(
            dev.replies.is_empty(),
            "one read per frame report, none at the start"
        );
        assert_eq!(dev.sent.len(), 3 + 12);
    }

    #[test]
    fn a_busy_device_is_asked_until_ready_before_each_frame() {
        let d = &protocols::driven(0x187C, 0x0550)[0];
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            let n = d.leds.into();
            (m.colours, m.fresh, m.quit) = (vec![vec![[1, 2, 3]; n]], vec![true], true);
        }
        let busy = |s| vec![0, 0, s];
        let mut dev = Record::default();
        dev.replies = vec![busy(34), busy(34), busy(33)].into();
        stream(d, std::slice::from_mut(&mut dev), &mail).unwrap();
        assert!(dev.replies.is_empty(), "asked until no longer busy");
        assert_eq!(dev.sent.len(), d.packets());

        mail.0.lock().unwrap().fresh = vec![true];
        let mut dev = Record::default();
        dev.replies = vec![busy(34); READY_TRIES].into();
        assert!(stream(d, std::slice::from_mut(&mut dev), &mail).is_err());
        assert!(dev.sent.is_empty(), "nothing sent while busy");
    }

    #[test]
    fn a_hub_sends_each_lit_channel_with_its_own_template() {
        let d = &protocols::driven(0x1532, 0x0F1F)[0];
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            let mut colours = vec![Vec::new(); 6];
            (colours[0], colours[5]) = (vec![[1, 2, 3]; 3], vec![[4, 5, 6]; 200]);
            (m.colours, m.fresh, m.quit) = (colours, vec![true; 6], true);
        }
        let mut devs = [Record::default(), Record::default()];
        stream(d, &mut devs, &mail).unwrap();
        assert_eq!(devs[1].sent.len(), 2, "start on interface 0");
        assert!(devs[1].sent.iter().all(|p| p.len() == 91));
        let sent = &devs[0].sent;
        assert_eq!(sent.len(), 2, "channels never lit send nothing");
        assert_eq!(&sent[0][..9], &[0, 0x04, 0, 0, 0, 3, 1, 2, 3]);
        assert_eq!(&sent[1][..9], &[0, 0x84, 5, 5, 0, 80, 4, 5, 6]);
        assert_eq!(sent[1].len(), 321);

        let d = &protocols::driven(0x2516, 0x1011)[0];
        {
            let mut m = mail.0.lock().unwrap();
            let mut colours = vec![Vec::new(); 4];
            colours[2] = vec![[1, 2, 3]; 30];
            (m.colours, m.fresh, m.quit) = (colours, vec![true; 4], true);
        }
        let mut dev = Record::default();
        stream(d, std::slice::from_mut(&mut dev), &mail).unwrap();
        let firsts: Vec<_> = dev.sent.iter().map(|p| p[1]).collect();
        assert_eq!(
            firsts,
            [0x80, 0x00, 0x01, 0x82, 0x80],
            "start, one channel, end"
        );
        assert_eq!(&dev.sent[1][..9], &[0, 0, 0x10, 2, 2, 0x30, 1, 2, 3]);
        assert_eq!(&dev.sent[4][..4], &[0, 0x80, 1, 3]);
    }

    #[test]
    fn a_report_of_another_length_stops_the_device_before_any_write() {
        let d = &protocols::driven(0x1462, 0x7B17)[0];
        let mail: Shared = Arc::default();
        mail.0.lock().unwrap().quit = true;
        let mut dev = Record::default();
        dev.replies = vec![vec![0x52; 185]].into();
        assert!(stream(d, std::slice::from_mut(&mut dev), &mail).is_err());
        assert!(dev.sent.is_empty());
        dev.replies = vec![vec![0x52; 162]].into();
        stream(d, std::slice::from_mut(&mut dev), &mail).unwrap();
    }

    #[test]
    fn a_device_gets_its_start_packets_then_changed_frames_then_dark() {
        let d = &protocols::driven(0x1532, 0x0053)[0];
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            (m.colours, m.fresh) = (vec![vec![[9, 8, 7]; 3]], vec![true]);
        }
        let m2 = mail.clone();
        let t = std::thread::spawn(move || {
            let mut dev = Record::default();
            stream(d, std::slice::from_mut(&mut dev), &m2).unwrap();
            dev.sent
        });
        let (lock, wake) = &*mail;
        let wait_taken = || {
            while lock.lock().unwrap().fresh[0] {
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        wait_taken();
        {
            let mut m = lock.lock().unwrap();
            (m.colours, m.fresh) = (vec![vec![[9, 8, 7]; 3]], vec![true]); // unchanged
        }
        wake.notify_one();
        wait_taken();
        {
            let mut m = lock.lock().unwrap();
            (m.colours, m.fresh, m.quit) = (vec![Vec::new()], vec![true], true); // dark, then quit
        }
        wake.notify_one();
        let sent = t.join().unwrap();
        assert_eq!(sent.len(), 4, "two frames of a packet and the switch each");
        assert_eq!(&sent[0][11..14], &[9, 8, 7]);
        assert_eq!(&sent[2][11..20], &[0; 9], "the last frame is dark");
        assert_eq!(mail.0.lock().unwrap().sent, Some(true));
    }

    #[test]
    fn a_board_lights_only_the_channels_handed_colours() {
        let layout = aura::Layout {
            kind: aura::Kind::Board,
            start: true,
            modes: 2,
            max: 120,
            channels: vec![
                aura::Channel {
                    direct: 4,
                    fixed: 3,
                },
                aura::Channel {
                    direct: 0,
                    fixed: 0,
                },
            ],
        };
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            (m.colours, m.fresh) = (vec![Vec::new(), vec![[5, 6, 7]; 2]], vec![false, true]);
        }
        let m2 = mail.clone();
        let t = std::thread::spawn(move || {
            let mut dev = Record::default();
            stream_aura(&layout, &[3, 0], &mut dev, &m2).unwrap();
            dev.sent
        });
        let (lock, wake) = &*mail;
        while lock.lock().unwrap().fresh[1] {
            std::thread::sleep(Duration::from_millis(1));
        }
        {
            let mut m = lock.lock().unwrap();
            (m.colours[1], m.fresh[1], m.quit) = (Vec::new(), true, true); // dark, then quit
        }
        wake.notify_one();
        let sent = t.join().unwrap();
        let heads: Vec<_> = sent.iter().map(|p| p[..6].to_vec()).collect();
        assert_eq!(
            heads,
            [
                [0xEC, 0x52, 0x53, 0x00, 0x01, 0x00],
                [0xEC, 0x35, 0x00, 0x00, 0x00, 0xFF],
                [0xEC, 0x35, 0x01, 0x00, 0x00, 0xFF],
                [0xEC, 0x40, 0x80, 0x00, 0x02, 0x05],
                [0xEC, 0x40, 0x80, 0x00, 0x02, 0x00],
            ],
            "the board's own LEDs (channel 4) are never sent"
        );
        assert_eq!(&sent[3][5..11], &[5, 6, 7, 5, 6, 7]);
    }

    #[test]
    fn a_gigabyte_board_starts_then_gets_its_headers_and_zones_then_goes_dark() {
        use gigabyte::Zone;
        static ZONES: [Zone; 2] = [
            Zone {
                led: 5,
                argb: true,
                name: "ARGB",
            },
            Zone {
                led: 2,
                argb: false,
                name: "Accent",
            },
        ];
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            (m.colours, m.fresh) = (vec![vec![[5, 6, 7]; 40], vec![[9, 8, 7]]], vec![true; 2]);
        }
        let m2 = mail.clone();
        let t = std::thread::spawn(move || {
            let mut info = vec![0u8; 64];
            info[0] = 0xCC;
            let mut dev = Record::default();
            dev.replies.push_back(info);
            let mut f = gigabyte::Fusion2::new(dev, 0x5702);
            stream_fusion2(&ZONES, &[Some([1, 0, 2]); 6], &[32; 6], &mut f, &m2).unwrap();
            f.into_inner().sent
        });
        let (lock, wake) = &*mail;
        while lock.lock().unwrap().fresh.contains(&true) {
            std::thread::sleep(Duration::from_millis(1));
        }
        lock.lock().unwrap().quit = true;
        wake.notify_one();
        let sent = t.join().unwrap();
        let heads: Vec<_> = sent.iter().map(|p| p[..4].to_vec()).collect();
        assert_eq!(
            heads,
            [
                [0xCC, 0x60, 0, 0],    // info read
                [0xCC, 0x32, 0x03, 0], // headers to streamed colours
                [0xCC, 0x58, 0, 0],    // cut to its 32 LEDs
                [0xCC, 0x58, 57, 0],
                [0xCC, 0x22, 0x04, 0], // the accent zone, static
                [0xCC, 0x28, 0xFF, 0],
                [0xCC, 0x32, 0, 0], // quit: dark
                [0xCC, 0x20, 0xFF, 0],
                [0xCC, 0x28, 0xFF, 0],
            ]
        );
        assert_eq!(
            (sent[3][4], &sent[2][5..8]),
            (13 * 3, &[6, 5, 7][..]),
            "GRB order"
        );
        assert_eq!(&sent[4][14..17], &[7, 8, 9]);
    }

    #[test]
    fn an_msi_board_is_configured_then_sent_its_lit_channels() {
        static BOARD: msi::Board = msi::Board {
            pid: 0x7C90,
            zones: 6,
            leds: 6,
            rgb: 1,
            argb: 2,
            jpipe: 0,
            corsair: 0,
            zone_only: false,
            gen2: false,
        };
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            m.colours = vec![Vec::new(), vec![[5, 6, 7]; 3], Vec::new()];
            m.fresh = vec![false, true, false];
        }
        let m2 = mail.clone();
        let t = std::thread::spawn(move || {
            let mut dev = Record::default();
            stream_msi(&BOARD, msi::Mode::Leds, &[7, 0, 0], &mut dev, &m2).unwrap();
            dev.sent
        });
        let (lock, wake) = &*mail;
        while lock.lock().unwrap().fresh[1] {
            std::thread::sleep(Duration::from_millis(1));
        }
        {
            let mut m = lock.lock().unwrap();
            (m.colours[1], m.fresh[1], m.quit) = (vec![[1, 1, 1]; 4], true, true);
        }
        wake.notify_one();
        let sent = t.join().unwrap();
        assert_eq!(sent[0], msi::config([3, 1, 1], true));
        // the board's 7 LEDs dark, the header, one dark LED for header 2
        assert_eq!(&sent[1][..5], &[0x53, 0x25, 0x06, 0x00, 0x00]);
        assert_eq!(&sent[1][26..38], &[5, 6, 7, 5, 6, 7, 5, 6, 7, 0, 0, 0]);
        assert_eq!(
            sent[2],
            msi::config([4, 1, 1], true),
            "a new LED count, a new configuration"
        );
        assert_eq!(&sent[3][26..29], &[1, 1, 1]);
        assert_eq!(sent.len(), 4);
    }

    #[test]
    fn an_asrock_board_sends_each_output_in_its_header_slot() {
        let l = asrock::Layout {
            rgb: 0,
            argb: [true, false, true],
            board: [2, 0, 0],
        };
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            m.colours = vec![Vec::new(), Vec::new(), vec![[5, 6, 7]; 3]];
            (m.fresh, m.quit) = (vec![false, false, true], true);
        }
        let mut dev = Record::default();
        stream_asrock(&l, &mut dev, &mail).unwrap();
        let data: Vec<u8> = std::iter::once(&dev.sent[0][9..63])
            .chain(dev.sent[1..].iter().map(|p| &p[5..62]))
            .flatten()
            .copied()
            .collect();
        assert_eq!(dev.sent.len(), 16);
        let third = 2 * 240 + 2 * 3;
        assert_eq!(
            &data[third - 6..third + 3],
            &[0, 0, 0, 0, 0, 0, 5, 6, 7],
            "header 3 after the board"
        );
    }

    #[test]
    fn a_strimer_gets_its_start_then_the_lit_cable_and_its_show() {
        let mail: Shared = Arc::default();
        {
            let mut m = mail.0.lock().unwrap();
            m.colours = vec![Vec::new(), vec![[5, 6, 7]; 200]];
            (m.fresh, m.quit) = (vec![false, true], true);
        }
        let mut dev = Record::default();
        stream_lianli(lianli::Kind::Strimer, &mut dev, &mail).unwrap();
        let sent = dev.sent;
        assert_eq!(sent.len(), 12 + 6 + 1, "start, six GPU strips, show");
        assert_eq!(&sent[12][..5], &[0xE0, 0x36, 5, 7, 6]);
        assert_eq!(
            &sent[18][..4],
            &[0xE0, 0x2C, 0x0F, 0xC0],
            "capped to a triple cable"
        );
    }
}
