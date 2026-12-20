//! RAM lighting over the system SMBus through PawnIO: its library from the PawnIO installation,
//! one signed SMBus module (Intel i801 or AMD PIIX4 first port) from this program's folder.
//! Loaded only when RAM lighting is on and the program runs with administrator rights. Every
//! transfer passes `guard` and holds the shared SMBus mutex; nothing else reaches the bus.

use shimmer_devices::vendors::{corsair::ram, ene::ram as ene, kingston::ram as fury};
use shimmer_platform::NamedMutex;
use std::ffi::{c_char, c_void};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

/// Whether RAM lighting is on (the user's choice, kept in the preferences).
pub static ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Whether memory with ENE controllers is looked for too (the user's choice: detection moves the
/// modules to new addresses).
pub static ENE_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How long RAM writes wait after the PC wakes, while the firmware and other tools settle.
const WAKE_HOLD: Duration = Duration::from_secs(10);
/// Until when RAM writes wait (`woke`).
static HELD_UNTIL: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

/// Holds every RAM write for `WAKE_HOLD` from now: called when the PC wakes.
pub fn woke() {
    if let Ok(mut until) = HELD_UNTIL.lock() {
        *until = Some(Instant::now() + WAKE_HOLD);
    }
}

fn held() -> bool {
    HELD_UNTIL
        .lock()
        .map_or(true, |u| u.is_some_and(|t| Instant::now() < t))
}

/// The mutex tools that share the SMBus take around each transfer sequence.
const SMBUS_MUTEX: &str = r"Global\Access_SMBUS.HTP.Method";

type Hresult = i32;
/// What `GetProcAddress` returns.
type Proc = unsafe extern "system" fn() -> isize;
type Open = unsafe extern "system" fn(*mut *mut c_void) -> Hresult;
type Load = unsafe extern "system" fn(*mut c_void, *const u8, usize) -> Hresult;
type Execute = unsafe extern "system" fn(
    *mut c_void,
    *const c_char,
    *const u64,
    usize,
    *mut u64,
    usize,
    *mut usize,
) -> Hresult;

const READ: u64 = 1;
const WRITE: u64 = 0;
const QUICK: u64 = 0;
const BYTE_DATA: u64 = 2;
const WORD_DATA: u64 = 3;
const BLOCK_DATA: u64 = 5;

/// What a transfer does, for `guard`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Transfer<'a> {
    /// The address alone, no data: whether anything answers there.
    Quick,
    ReadByte {
        register: u8,
    },
    ReadWord {
        register: u8,
    },
    WriteByte {
        register: u8,
        value: u8,
    },
    WriteBlock {
        register: u8,
        data: &'a [u8],
    },
    /// An ENE controller's 16-bit register: selected, then one byte or two read, bytes written
    /// one after another, or a block written.
    EneRead {
        register: u16,
    },
    EneReadWord {
        register: u16,
    },
    EneWrite {
        register: u16,
        values: &'a [u8],
    },
    EneBlock {
        register: u16,
        data: &'a [u8],
    },
}

/// Whether a transfer may reach the bus: only what a RAM driver sends. 48 to 57 (DDR5 PMIC and
/// SPD hub, DDR4 SPD) is refused except for two things, both as the drivers' reference does:
/// reads of a Kingston Fury module's hub type and data registers, and ENE transfers at 4E and
/// 4F (the scan skips those where a DDR5 slot puts a power controller).
fn guard(address: u8, t: Transfer) -> bool {
    let hub_read = matches!(t, Transfer::ReadByte { register }
        if (0x50..=0x53).contains(&address) && [fury::HUB_TYPE.0, fury::HUB_DATA].contains(&register));
    let ene_transfer = matches!(
        t,
        Transfer::Quick
            | Transfer::EneRead { .. }
            | Transfer::EneReadWord { .. }
            | Transfer::EneWrite { .. }
            | Transfer::EneBlock { .. }
    );
    if (0x48..=0x57).contains(&address)
        && !hub_read
        && !(matches!(address, ene::BOARD | 0x4F) && ene_transfer)
    {
        return false;
    }
    match t {
        Transfer::Quick => ram::ours(address) || fury::ours(address) || ene::ours(address),
        Transfer::ReadByte { register } => {
            ram::ours(address) && [ram::VENDOR, ram::MODEL].contains(&register)
                || ene::byte_read_allowed(address, register)
                || hub_read
        }
        Transfer::ReadWord { register } => fury::read_allowed(address, register),
        Transfer::WriteByte { register, value } => fury::allowed(address, register, value),
        Transfer::WriteBlock { register, data } => ram::allowed(address, register, data),
        Transfer::EneRead { register } | Transfer::EneReadWord { register } => {
            ene::read_allowed(address, register)
        }
        Transfer::EneWrite { register, values } => ene::write_allowed(address, register, values),
        Transfer::EneBlock { register, data } => ene::block_allowed(address, register, data),
    }
}

/// How a module is driven.
#[derive(Debug)]
enum Family {
    Corsair(ram::Kind),
    /// The colour bytes it holds, `None` until the setup was sent.
    Kingston(std::sync::Mutex<Option<Vec<u8>>>),
    /// Its colour register, and whether direct colours were switched on.
    Ene(u16, std::sync::atomic::AtomicBool),
}

/// A lighting module found at start.
#[derive(Debug)]
pub struct Module {
    pub address: u8,
    pub leds: u16,
    pub name: &'static str,
    /// The warning of a Risky family (docs/safety.md rule 13); empty for every other.
    pub risk: &'static str,
    family: Family,
}

/// The bus and the modules found on it, once per start.
pub struct Ram {
    handle: *mut c_void,
    execute: Execute,
    turn: NamedMutex,
    /// Whether the bus is an AMD one (PIIX4), where ASUS boards also put a controller at 4E.
    amd: bool,
    /// The firmware's SPD write protection as the Intel SMBus controller reports it (read once,
    /// when the module starts); none on an AMD bus, which does not report it.
    pub spd_protected: Option<bool>,
    pub modules: Vec<Module>,
}

// SAFETY: the PawnIO handle may be used from any thread; transfers are serialised by the mutex
unsafe impl Send for Ram {}
// SAFETY: as above
unsafe impl Sync for Ram {}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn push(modules: &mut Vec<Module>, address: u8, leds: u16, name: &'static str, family: Family) {
    modules.push(Module {
        address,
        leds,
        name,
        risk: "",
        family,
    });
}

impl Ram {
    /// Opens the bus and looks for lighting modules: done once.
    pub fn open() -> Result<Self, String> {
        if !shimmer_platform::is_elevated() {
            return Err(
                "needs Start at login, which runs Shimmer RGB with administrator rights".into(),
            );
        }
        // the memory modules and slots, for the Corsair models' LED counts, the names of ENE
        // memory, the Kingston Fury DDR4 check and the DDR5 power controllers; empty when unread
        let firmware = shimmer_platform::firmware().unwrap_or_default();
        let here = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut ram = Self::load(here.parent().unwrap_or(&here)).map_err(|e| e.to_string())?;
        ram.scan(&firmware)?;
        Ok(ram)
    }

    /// Loads PawnIO and the first SMBus module that starts on this PC.
    #[cfg_attr(feature = "sim", allow(unused, unreachable_code))]
    fn load(modules: &Path) -> io::Result<Self> {
        #[cfg(feature = "sim")]
        return Err(io::Error::other("no memory bus in a simulation"));
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        let lib = shimmer_platform::pawnio_folder().join("PawnIOLib.dll");
        // SAFETY: a NUL-terminated path; the library stays loaded for the process
        let module = unsafe { LoadLibraryW(wide(&lib.to_string_lossy()).as_ptr()) };
        if module.is_null() {
            return Err(io::Error::other("PawnIO is not installed (pawnio.eu)"));
        }
        let get = |name: &[u8]| {
            // SAFETY: `name` is NUL-terminated; the module is loaded
            unsafe { GetProcAddress(module, name.as_ptr()) }
                .ok_or_else(|| io::Error::other("PawnIO's library is missing a function"))
        };
        // SAFETY: the exports have these signatures (PawnIOLib.h)
        let (open, load, execute): (Open, Load, Execute) = unsafe {
            (
                std::mem::transmute::<Proc, Open>(get(b"pawnio_open\0")?),
                std::mem::transmute::<Proc, Load>(get(b"pawnio_load\0")?),
                std::mem::transmute::<Proc, Execute>(get(b"pawnio_execute\0")?),
            )
        };
        let mut last = io::Error::other("no SMBus module started");
        for file in ["SmbusI801.bin", "SmbusPIIX4.bin"] {
            let blob = std::fs::read(modules.join(file))?;
            let mut handle = std::ptr::null_mut();
            // SAFETY: `handle` receives a PawnIO handle; `blob` outlives the call. PawnIO's
            // driver loads only modules signed with its key.
            let started =
                unsafe { open(&mut handle) == 0 && load(handle, blob.as_ptr(), blob.len()) == 0 };
            if !started {
                last = io::Error::other(format!("PawnIO did not start {file}"));
                continue;
            }
            let mut ram = Self {
                handle,
                execute,
                turn: NamedMutex::open(SMBUS_MUTEX)?,
                amd: file == "SmbusPIIX4.bin",
                spd_protected: None,
                modules: Vec::new(),
            };
            if !ram.amd {
                // a value the module stored when it started; it reads no register now
                let mut out = [0];
                ram.spd_protected = ram
                    .call("ioctl_write_protection ", &[], &mut out)
                    .ok()
                    .map(|_| out[0] != 0);
            }
            // the memory sits on the PIIX4's first port
            if file == "SmbusPIIX4.bin" {
                let _held = ram.turn.lock(1000)?;
                ram.call("ioctl_piix4_port_sel\0", &[0], &mut [0])?;
            }
            return Ok(ram);
        }
        Err(last)
    }

    fn call(&self, function: &str, input: &[u64], out: &mut [u64]) -> io::Result<()> {
        let mut got = 0;
        // SAFETY: `function` is NUL-terminated; the slices outlive the call
        let r = unsafe {
            (self.execute)(
                self.handle,
                function.as_ptr().cast(),
                input.as_ptr(),
                input.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut got,
            )
        };
        if r == 0 {
            Ok(())
        } else {
            Err(io::Error::other(format!("SMBus transfer failed ({r:#x})")))
        }
    }

    /// One transfer, refused unless `guard` allows it; what a read returns. An ENE transfer is
    /// checked whole, then sent as the register select and the reads or writes.
    fn transfer(&self, address: u8, t: Transfer) -> io::Result<u16> {
        if !guard(address, t) {
            return Err(io::Error::other("refused: not an allowed SMBus transfer"));
        }
        let select = |register: u16| {
            let word = [(register >> 8) as u8, register as u8];
            self.raw(address, WRITE, ene::SELECT, WORD_DATA, &word)
        };
        let ene_byte = || self.raw(address, READ, ene::READ, BYTE_DATA, &[]);
        match t {
            Transfer::Quick => self.raw(address, WRITE, 0, QUICK, &[]),
            Transfer::ReadByte { register } => self.raw(address, READ, register, BYTE_DATA, &[]),
            Transfer::ReadWord { register } => self.raw(address, READ, register, WORD_DATA, &[]),
            Transfer::WriteByte { register, value } => {
                self.raw(address, WRITE, register, BYTE_DATA, &[value])
            }
            Transfer::WriteBlock { register, data } => {
                self.raw(address, WRITE, register, BLOCK_DATA, data)
            }
            Transfer::EneRead { register } => {
                select(register)?;
                ene_byte()
            }
            Transfer::EneReadWord { register } => {
                select(register)?;
                Ok(ene_byte()? << 8 | ene_byte()?)
            }
            Transfer::EneWrite { register, values } => {
                select(register)?;
                for &v in values {
                    self.raw(address, WRITE, ene::WRITE, BYTE_DATA, &[v])?;
                }
                Ok(0)
            }
            Transfer::EneBlock { register, data } => {
                select(register)?;
                self.raw(address, WRITE, ene::BLOCK, BLOCK_DATA, data)
            }
        }
    }

    /// One SMBus transfer as PawnIO takes it: address, direction, command, size, then the 34-byte
    /// data union in five words (a block starts with its length; a byte or word comes first).
    fn raw(&self, address: u8, rw: u64, command: u8, size: u64, data: &[u8]) -> io::Result<u16> {
        let mut input = [0u64; 9];
        input[..4].copy_from_slice(&[address.into(), rw, command.into(), size]);
        let mut bytes = [0u8; 40];
        if size == BLOCK_DATA {
            bytes[0] = data.len() as u8;
            bytes[1..=data.len()].copy_from_slice(data);
        } else {
            bytes[..data.len()].copy_from_slice(data);
        }
        for (w, c) in input[4..].iter_mut().zip(bytes.chunks(8)) {
            *w = u64::from_le_bytes(c.try_into().unwrap());
        }
        let mut out = [0u64; 5];
        self.call("ioctl_smbus_xfer\0", &input, &mut out)?;
        Ok(out[0] as u16)
    }

    /// Whether anything answers a quick write at `address`.
    fn answers(&self, address: u8) -> bool {
        self.transfer(address, Transfer::Quick).is_ok()
    }

    /// Looks for each family's modules at its addresses, holding the SMBus mutex for the whole
    /// scan: Corsair, Kingston Fury DDR5, Kingston Fury DDR4 (only when the firmware lists a
    /// Kingston Fury DDR4 part, since those share the Corsair addresses), then ENE controllers
    /// when their switch is on (at 4E too on an AMD bus; never at a DDR5 power controller).
    fn scan(&mut self, firmware: &shimmer_platform::Firmware) -> Result<(), String> {
        let memory = &firmware.memory;
        // an unread table counts as DDR5 in eight slots: no power-controller address is probed
        let ddr5 = memory.is_empty() || memory.iter().any(|m| m.0 == shimmer_platform::DDR5);
        let slots = if memory.is_empty() { 8 } else { firmware.slots };
        let clear = |a: &u8| ene::clear_of_pmic(*a, ddr5, slots);
        let _held = self
            .turn
            .lock(2000)
            .map_err(|_| "another tool holds the SMBus; restart Shimmer RGB to try again")?;
        let part = memory.first().map_or("", |m| m.1.as_str());
        for address in ram::DDR5.chain(ram::DDR4) {
            if !self.answers(address) {
                continue;
            }
            let read = |register| self.transfer(address, Transfer::ReadByte { register }).ok();
            let kind = read(ram::VENDOR)
                .zip(read(ram::MODEL))
                .and_then(|(v, m)| ram::kind(v as u8, m as u8))
                // Vengeance RGB Pro is DDR4 only
                .filter(|&k| k != ram::Kind::VengeancePro || ram::DDR4.contains(&address));
            if let Some(kind) = kind {
                let (name, leds) = ram::model(kind, part);
                push(
                    &mut self.modules,
                    address,
                    leds,
                    name,
                    Family::Corsair(kind),
                );
            }
        }
        for address in fury::DDR5 {
            if self.answers(address) && self.fury_ddr5(address) {
                let name = "Kingston Fury RGB";
                let family = Family::Kingston(Default::default());
                push(&mut self.modules, address, fury::LEDS_DDR5, name, family);
            }
        }
        let fury_ddr4 = memory
            .iter()
            .any(|(kind, p)| *kind == shimmer_platform::DDR4 && fury::part(p));
        for address in fury::DDR4.filter(|_| fury_ddr4) {
            let taken = self.modules.iter().any(|m| m.address == address);
            if let Some(name) = self.fury_ddr4(address).filter(|_| !taken) {
                let family = Family::Kingston(Default::default());
                push(&mut self.modules, address, fury::LEDS_DDR4, name, family);
            }
        }
        if ENE_ON.load(std::sync::atomic::Ordering::Relaxed) {
            let parts: Vec<&str> = memory.iter().map(|m| m.1.as_str()).collect();
            self.move_ene(&clear);
            for address in ene::XTREEM {
                if self.xtreem(address) {
                    let name = "TeamGroup T-Force XTREEM RGB memory";
                    let family = Family::Ene(ene::COLOURS_XTREEM, Default::default());
                    push(&mut self.modules, address, ene::XTREEM_LEDS, name, family);
                }
            }
            let board = Some(ene::BOARD).filter(|_| self.amd);
            for address in ene::AURA.into_iter().chain(board).filter(clear) {
                let answers = self.answers(address);
                std::thread::sleep(Duration::from_millis(1));
                if let Some((name, base, leds)) = answers.then(|| self.ene(address)).flatten() {
                    let family = Family::Ene(base, Default::default());
                    push(
                        &mut self.modules,
                        address,
                        leds,
                        ene::shown(&name, &parts),
                        family,
                    );
                }
            }
        }
        Ok(())
    }

    /// Moves every module at 77 to the first address of its list where nothing answers, slot by
    /// slot, while something answers at 77: an XTREEM module with its own registers, any other
    /// with the ENE ones; only to an address `clear` allows.
    fn move_ene(&self, clear: &dyn Fn(&u8) -> bool) {
        let pause = || std::thread::sleep(Duration::from_millis(1));
        let write = |register, value| {
            let t = Transfer::EneWrite {
                register,
                values: &[value],
            };
            let w = self.transfer(ene::START, t);
            pause();
            w
        };
        for slot in 0..8 {
            let at_start = self.answers(ene::START);
            pause();
            if !at_start {
                return;
            }
            let (list, registers) = if self.xtreem(ene::START) {
                (&ene::XTREEM[..], (ene::XTREEM_SLOT, ene::XTREEM_ADDRESS))
            } else {
                (&ene::AURA[..], (ene::SLOT, ene::ADDRESS))
            };
            let Some(&free) = list.iter().filter(|a| clear(a)).find(|&&a| {
                let answers = self.answers(a);
                pause();
                !answers
            }) else {
                return;
            };
            if write(registers.0, slot)
                .and(write(registers.1, free << 1))
                .is_err()
            {
                return;
            }
        }
    }

    /// Whether an XTREEM module answers at `address`: its two marking words, then its marking
    /// bytes.
    fn xtreem(&self, address: u8) -> bool {
        ene::XTREEM_WORDS.iter().all(|&(register, want)| {
            self.transfer(address, Transfer::EneReadWord { register })
                .ok()
                == Some(want)
        }) && ene::XTREEM_BYTES.iter().all(|&(register, want)| {
            self.transfer(address, Transfer::ReadByte { register }).ok() == Some(want.into())
        })
    }

    /// The name, colour register and LED count of an ENE controller at `address`: its name is
    /// one driven here and its maker string does not hold "Micron"; the name and configuration
    /// table are read again (up to 20 times) until the name is known and the LED count below 15.
    fn ene(&self, address: u8) -> Option<(String, u16, u16)> {
        let text = |from: u16, len: u16| -> String {
            (from..from + len)
                .filter_map(|register| self.transfer(address, Transfer::EneRead { register }).ok())
                .map(|v| v as u8)
                .filter(|&b| b > 0)
                .map(char::from)
                .collect()
        };
        ene::colours_register(&text(ene::NAME, 16))?;
        if text(ene::MAKER, ene::MAKER_LEN).contains("Micron") {
            return None;
        }
        (0..20).find_map(|_| {
            let name = text(ene::NAME, 16);
            let config: Vec<u16> = (ene::CONFIG..ene::CONFIG + 64)
                .map(|register| {
                    self.transfer(address, Transfer::EneRead { register })
                        .unwrap_or(0)
                })
                .collect();
            let leds = config[2].min(ene::max_leds(ene::colours_register(&name)?));
            (config[2] < 15 && leds > 0).then(|| {
                let base = ene::colours_register(&name)?;
                Some((name, base, leds))
            })?
        })
    }

    /// Whether a Kingston Fury DDR5 module answers at `address`: its hub reads type `51` and a
    /// data byte above 0, and between begin and apply its registers 1 to 4 spell "FURY" (the
    /// model word is read too).
    fn fury_ddr5(&self, address: u8) -> bool {
        let Some(hub) = fury::hub(address) else {
            return false;
        };
        let byte = |register| self.transfer(hub, Transfer::ReadByte { register }).ok();
        let hub_type = byte(fury::HUB_TYPE.0);
        let hub_data = byte(fury::HUB_DATA);
        let apply = |value| {
            let t = Transfer::WriteByte {
                register: fury::APPLY,
                value,
            };
            self.transfer(address, t)
        };
        let word = |register| {
            self.transfer(address, Transfer::ReadWord { register })
                .ok()
                .map(|w| (w >> 8) as u8)
        };
        let _ = apply(fury::BEGIN);
        let signature: Vec<Option<u8>> = (1..=4).map(word).collect();
        let _model = word(fury::MODEL);
        let _ = apply(fury::END);
        hub_type == Some(fury::HUB_TYPE.1.into())
            && hub_data.is_some_and(|d| d > 0)
            && signature == fury::SIGNATURE.map(Some)
    }

    /// The model of a Kingston Fury DDR4 module at `address`: nothing is written where nothing
    /// answers a read; else begin, the "FURY" signature and the model code, then apply, with
    /// 10 ms after each step.
    fn fury_ddr4(&self, address: u8) -> Option<&'static str> {
        let pause = || std::thread::sleep(Duration::from_millis(10));
        let word = |register| {
            let w = self.transfer(address, Transfer::ReadWord { register });
            pause();
            w.ok().map(|w| (w >> 8) as u8)
        };
        word(1)?;
        let apply = |value| {
            let t = Transfer::WriteByte {
                register: fury::APPLY,
                value,
            };
            let r = self.transfer(address, t);
            pause();
            r
        };
        apply(fury::BEGIN).ok()?;
        let signature: Option<Vec<u8>> = (1..=4).map(word).collect();
        let code = word(fury::MODEL);
        apply(fury::END).ok()?;
        (signature? == fury::SIGNATURE)
            .then(|| fury::model(code?, false))
            .flatten()
    }

    /// Shows `colours` on module `m`; skips the frame when another tool holds the bus or the PC
    /// woke less than `WAKE_HOLD` ago.
    pub fn set(&self, m: &Module, colours: &[[u8; 3]]) -> io::Result<()> {
        if held() {
            return Ok(());
        }
        let Ok(_held) = self.turn.lock(200) else {
            return Ok(());
        };
        match &m.family {
            Family::Corsair(kind) => ram::writes(*kind, colours).iter().try_for_each(|(r, d)| {
                let t = Transfer::WriteBlock {
                    register: *r,
                    data: d,
                };
                self.transfer(m.address, t).map(drop)
            }),
            Family::Ene(base, direct) => {
                use std::sync::atomic::Ordering::Relaxed;
                let write = |register, values: &[u8]| {
                    let t = Transfer::EneWrite { register, values };
                    self.transfer(m.address, t).map(drop)
                };
                if !direct.load(Relaxed) {
                    if *base == ene::COLOURS_XTREEM {
                        write(ene::XTREEM_DIRECT, &[0, 1])?;
                    } else {
                        write(ene::DIRECT, &[1])?;
                    }
                    direct.store(true, Relaxed);
                }
                for (register, data) in ene::writes(*base, colours, m.leds) {
                    let t = Transfer::EneBlock {
                        register,
                        data: &data,
                    };
                    self.transfer(m.address, t)?;
                }
                let (register, value) = ene::apply(*base);
                write(register, &[value])
            }
            Family::Kingston(state) => {
                let mut state = state.lock().unwrap();
                let byte = |(register, value): (u8, u8)| {
                    self.transfer(m.address, Transfer::WriteByte { register, value })
                        .map(drop)
                };
                let pause = || std::thread::sleep(Duration::from_millis(3));
                let first = state.is_none();
                if first {
                    fury::SETUP.into_iter().try_for_each(byte)?;
                }
                let last = state.get_or_insert_with(Vec::new);
                let writes = fury::writes(colours, m.leds, last);
                let [begin, colour_bytes @ .., end] = &writes[..] else {
                    return Ok(());
                };
                byte(*begin)?;
                pause();
                if first {
                    byte(fury::SETUP[1])?;
                    byte(fury::SETUP[2])?;
                }
                for &(register, value) in colour_bytes {
                    // up to four more tries, 3 ms apart; a byte that never went out is sent
                    // again next frame
                    let sent = (0..5).any(|i| {
                        if i > 0 {
                            pause();
                        }
                        byte((register, value)).is_ok()
                    });
                    if !sent {
                        last[usize::from(register - fury::COLOURS)] = !value;
                    }
                }
                byte(*end)?;
                pause();
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_wait_after_wake() {
        assert!(!held());
        woke();
        assert!(held());
    }

    #[test]
    fn the_guard_refuses_spd_and_pmic_and_anything_not_a_ram_command() {
        let colour = ram::writes(ram::Kind::VengeancePro, &[[1, 2, 3]; 10]).remove(0);
        let write = |register, data| Transfer::WriteBlock { register, data };
        assert!(guard(0x58, write(colour.0, &colour.1)));
        assert!(guard(
            0x5A,
            Transfer::ReadByte {
                register: ram::VENDOR
            }
        ));
        for address in 0x48..=0x57 {
            assert!(!guard(address, Transfer::ReadByte { register: 1 }));
            assert!(!guard(address, write(colour.0, &colour.1)));
        }
        assert!(!guard(0x58, Transfer::ReadByte { register: 0x00 }));
        assert!(!guard(
            0x60,
            Transfer::ReadByte {
                register: ram::VENDOR
            }
        ));
        let mut bad_crc = colour.1.clone();
        bad_crc[31] ^= 1;
        assert!(!guard(0x58, write(colour.0, &bad_crc)));
        assert!(!guard(0x58, write(0x20, &colour.1)));
        let dominator = ram::writes(ram::Kind::Dominator, &[]);
        assert!(
            dominator.iter().all(|(r, d)| guard(0x18, write(*r, d))),
            "DDR5"
        );
        assert!(!guard(0x1C, write(dominator[0].0, &dominator[0].1)));
        let byte = |register, value| Transfer::WriteByte { register, value };
        let fury = fury::writes(&[[1, 2, 3]; 12], fury::LEDS_DDR5, &mut Vec::new());
        assert!(
            fury.iter().all(|&(r, v)| guard(0x60, byte(r, v))),
            "Kingston DDR5"
        );
        assert!(fury::SETUP.iter().all(|&(r, v)| guard(0x63, byte(r, v))));
        assert!(guard(
            0x61,
            Transfer::ReadWord {
                register: fury::MODEL
            }
        ));
        for address in 0x48..=0x57 {
            assert!(!guard(address, byte(fury::APPLY, fury::BEGIN)));
            assert!(!guard(address, Transfer::ReadWord { register: 1 }));
        }
        assert!(!guard(0x60, byte(0x09, 0x00)), "another mode");
        assert!(!guard(
            0x60,
            Transfer::ReadByte {
                register: ram::VENDOR
            }
        ));
        // 48 to 57: only the Kingston hub's two reads, and ENE at 4E and 4F
        let hub = |register| Transfer::ReadByte { register };
        assert!(guard(0x50, hub(0x00)) && guard(0x53, hub(0x80)));
        assert!(!guard(0x54, hub(0x00)) && !guard(0x50, hub(0x81)) && !guard(0x50, byte(0, 0)));
        assert!(guard(0x4F, Transfer::Quick) && guard(ene::BOARD, Transfer::Quick));
        assert!(!guard(0x4D, Transfer::Quick));
        assert!(!guard(0x4F, hub(0x9B)), "no XTREEM module at 4F");
        let ene = |register, values| Transfer::EneWrite { register, values };
        assert!(guard(ene::START, ene(ene::SLOT, &[0])));
        assert!(guard(ene::START, ene(ene::ADDRESS, &[0x74 << 1])));
        assert!(guard(ene::START, ene(ene::XTREEM_ADDRESS, &[0x70 << 1])));
        assert!(
            !guard(ene::START, ene(ene::ADDRESS, &[0x50 << 1])),
            "never onto SPD"
        );
        assert!(!guard(0x70, ene(0x80A0, &[0xAA])), "never saved");
        assert!(
            guard(0x70, ene(ene::APPLY, &[1])) && guard(0x39, ene(ene::XTREEM_DIRECT, &[0, 1]))
        );
        let blocks = ene::writes(ene::COLOURS_V2, &[[1, 2, 3]; 8], 8);
        assert!(blocks.iter().all(|(register, data)| guard(
            0x70,
            Transfer::EneBlock {
                register: *register,
                data
            }
        )));
        let name = Transfer::EneRead {
            register: ene::NAME,
        };
        assert!(guard(0x4F, name) && !guard(0x50, name));
    }
}
