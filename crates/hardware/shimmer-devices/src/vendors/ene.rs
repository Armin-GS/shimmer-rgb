//! Devices built on ENE lighting controllers.

/// ENE controllers on the system SMBus (docs/hardware/ene-ram.md): memory modules and ASUS Aura
/// motherboard controllers. Every memory module starts at address 77 and is moved to the first
/// free address of its list. Registers are 16 bits wide, selected with a word write to command
/// `00` (high byte first).
pub mod ram {
    /// Address of every memory module before it is moved.
    pub const START: u8 = 0x77;
    /// Addresses an ENE controller is looked for at and moved to, in order.
    pub const AURA: [u8; 18] = [
        0x39, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x4F, 0x66, 0x67, 0x70, 0x71, 0x72, 0x73,
        0x74, 0x75, 0x76,
    ];
    /// Another address of an ASUS Aura motherboard controller on AMD buses. No module is moved
    /// here.
    pub const BOARD: u8 = 0x4E;
    /// Addresses a T-Force XTREEM module is looked for at and moved to, in order.
    pub const XTREEM: [u8; 9] = [0x39, 0x3A, 0x67, 0x70, 0x71, 0x72, 0x73, 0x75, 0x76];
    /// SMBus commands: select a register, write a byte to it, write a block from it, read it.
    pub const SELECT: u8 = 0x00;
    pub const WRITE: u8 = 0x01;
    pub const BLOCK: u8 = 0x03;
    pub const READ: u8 = 0x81;
    /// Values that identify an XTREEM module: 16-bit registers (words) and plain byte registers.
    pub const XTREEM_WORDS: [(u16, u16); 2] = [(0xF01C, 0x0000), (0x4000, 0x7742)];
    pub const XTREEM_BYTES: [(u8, u8); 6] = [
        (0x9B, 0x1B),
        (0x9C, 0x1C),
        (0x9D, 0x1D),
        (0x9E, 0x1E),
        (0x9F, 0x1F),
        (0xA0, 0x20),
    ];
    /// Registers read: the controller's name (16 bytes), the maker string (21 bytes; "Micron" means
    /// another protocol) and the configuration table (64 bytes; byte 2 is the LED count).
    pub const NAME: u16 = 0x1000;
    pub const MAKER: u16 = 0x1030;
    pub const MAKER_LEN: u16 = 21;
    pub const CONFIG: u16 = 0x1C00;
    /// Registers written, for ENE controllers and XTREEM modules: the slot to move, its new address
    /// (shifted left by one), the direct-colour switch and the colour apply.
    pub const SLOT: u16 = 0x80F8;
    pub const ADDRESS: u16 = 0x80F9;
    pub const DIRECT: u16 = 0x8020;
    pub const APPLY: u16 = 0x802F;
    pub const XTREEM_SLOT: u16 = 0xE0F8;
    pub const XTREEM_ADDRESS: u16 = 0xE0F9;
    pub const XTREEM_DIRECT: u16 = 0xE020;
    pub const XTREEM_APPLY: u16 = 0xE02F;
    /// Direct colours, R B G per LED, in blocks of 15 bytes (versions 1 and 2) or 30 (XTREEM).
    pub const COLOURS_V1: u16 = 0x8000;
    pub const COLOURS_V2: u16 = 0x8100;
    pub const COLOURS_XTREEM: u16 = 0xE300;
    pub const XTREEM_LEDS: u16 = 15;

    /// The controllers driven, by reported name, and their colour register.
    pub const CONTROLLERS: [(&str, u16); 8] = [
        ("LED-0116", COLOURS_V1),
        ("AUMA0-E8K4-0101", COLOURS_V1),
        ("DIMM_LED-0102", COLOURS_V1),
        ("DIMM_LED-0103", COLOURS_V1),
        ("AUDA0-E6K5-0101", COLOURS_V2),
        ("AUMA0-E6K5-0104", COLOURS_V2),
        ("AUMA0-E6K5-0105", COLOURS_V2),
        ("AUMA0-E6K5-0106", COLOURS_V2),
    ];

    /// The Risky-tier warning (docs/safety.md rule 13) of the switch that allows the scan.
    pub const RISK: &str = "memory with these controllers has failed to boot, or lost its SPD data, after lighting software moved or probed it, mostly on DDR5 and after sleep. Shimmer RGB moves each module once per start of the background program, never after sleep.";

    /// The display name of a controller: ASUS for motherboard controllers, else the maker of the
    /// first known part number in `parts`.
    pub fn shown(name: &str, parts: &[&str]) -> &'static str {
        if name.starts_with("LED-") || name.starts_with("AUMA0") {
            return "ASUS Aura motherboard (SMBus)";
        }
        let maker = parts.iter().find_map(|p| match p.get(..2) {
            Some("F4" | "F5") => Some("G.Skill RGB memory"),
            Some("TF" | "FF") => Some("TeamGroup T-Force RGB memory"),
            Some("AX") => Some("ADATA XPG RGB memory"),
            Some("GL") => Some("GeIL RGB memory"),
            _ => None,
        });
        maker.unwrap_or("RGB memory")
    }

    /// Whether an ENE controller can answer at `address`.
    pub fn ours(address: u8) -> bool {
        address == START || address == BOARD || AURA.contains(&address)
    }

    /// Whether `address` is clear of the DDR5 power controllers, which answer at 48 plus the slot
    /// number on a board with `slots` memory slots.
    pub fn clear_of_pmic(address: u8, ddr5: bool, slots: usize) -> bool {
        !ddr5 || !(0x48..0x50).contains(&address) || usize::from(address - 0x48) >= slots
    }

    /// The colour register for a controller's name; `None` for one that is not driven.
    pub fn colours_register(name: &str) -> Option<u16> {
        CONTROLLERS.iter().find(|c| c.0 == name).map(|c| c.1)
    }

    /// Most LEDs of a colour register. Version 1 colours end before the direct switch at `8020`,
    /// version 2 before the effect colours at `8160`.
    pub fn max_leds(base: u16) -> u16 {
        match base {
            COLOURS_V1 => 10,
            COLOURS_V2 => 14,
            _ => XTREEM_LEDS,
        }
    }

    /// Whether a plain byte register may be read (`XTREEM_BYTES`).
    pub fn byte_read_allowed(address: u8, register: u8) -> bool {
        ours(address) && XTREEM_BYTES.iter().any(|b| b.0 == register)
    }

    /// Whether a 16-bit register may be read.
    pub fn read_allowed(address: u8, register: u16) -> bool {
        ours(address)
            && ((NAME..NAME + 16).contains(&register)
                || (MAKER..MAKER + MAKER_LEN).contains(&register)
                || (CONFIG..CONFIG + 64).contains(&register)
                || XTREEM_WORDS.iter().any(|w| w.0 == register))
    }

    /// Whether `values` may be written one after another to a 16-bit register: moving a module
    /// (only at 77, slots 0 to 7, to an address of its list), the direct switch and the colour
    /// apply. The save value (`AA` to `80A0`) and every mode, speed and effect register are
    /// refused.
    pub fn write_allowed(address: u8, register: u16, values: &[u8]) -> bool {
        let moved_to = |list: &[u8]| {
            address == START && matches!(values, [v] if v & 1 == 0 && list.contains(&(v >> 1)))
        };
        ours(address)
            && match register {
                SLOT | XTREEM_SLOT => address == START && matches!(values, [v] if *v < 8),
                ADDRESS => moved_to(&AURA),
                XTREEM_ADDRESS => moved_to(&XTREEM),
                DIRECT | APPLY => values == [1],
                XTREEM_DIRECT => values == [0, 1],
                XTREEM_APPLY => values == [0xA0],
                _ => false,
            }
    }

    /// Whether a block may be written from a 16-bit register: only within one direct colour
    /// buffer.
    pub fn block_allowed(address: u8, register: u16, data: &[u8]) -> bool {
        let block = |base| if base == COLOURS_XTREEM { 30 } else { 15 };
        ours(address)
            && !data.is_empty()
            && [COLOURS_V1, COLOURS_V2, COLOURS_XTREEM]
                .iter()
                .any(|&base| {
                    register >= base
                        && data.len() <= block(base)
                        && usize::from(register - base) + data.len()
                            <= usize::from(max_leds(base)) * 3
                })
    }

    /// The block writes (register, bytes) that show `colours` on `leds` LEDs from `base`: R B G per
    /// LED, missing ones dark. `apply` follows them.
    pub fn writes(base: u16, colours: &[[u8; 3]], leds: u16) -> Vec<(u16, Vec<u8>)> {
        let block = if base == COLOURS_XTREEM { 30 } else { 15 };
        let bytes: Vec<u8> = (0..usize::from(leds.min(max_leds(base))))
            .flat_map(|i| {
                let [r, g, b] = colours.get(i).copied().unwrap_or_default();
                [r, b, g]
            })
            .collect();
        bytes
            .chunks(block)
            .enumerate()
            .map(|(i, c)| (base + (i * block) as u16, c.to_vec()))
            .collect()
    }

    /// The apply write (register, value) after a frame's colours.
    pub fn apply(base: u16) -> (u16, u8) {
        if base == COLOURS_XTREEM {
            (XTREEM_APPLY, 0xA0)
        } else {
            (APPLY, 1)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn colours_go_red_blue_green_in_blocks() {
            let w = writes(COLOURS_V2, &[[1, 2, 3]; 8], 8);
            assert_eq!(w.len(), 2);
            assert_eq!((w[0].0, &w[0].1[..3]), (0x8100, &[1, 3, 2][..]));
            assert_eq!((w[1].0, w[1].1.len()), (0x810F, 9));
            assert!(w.iter().all(|(r, d)| block_allowed(0x70, *r, d)));
            let x = writes(COLOURS_XTREEM, &[], XTREEM_LEDS);
            assert_eq!(x.iter().map(|b| b.1.len()).collect::<Vec<_>>(), [30, 15]);
            assert!(x.iter().all(|(r, d)| block_allowed(0x39, *r, d)));
            let v1: usize = writes(COLOURS_V1, &[], 14).iter().map(|b| b.1.len()).sum();
            assert_eq!(v1, 30, "stops before 8020");
        }

        #[test]
        fn only_moves_switches_and_colours_are_written() {
            assert!(write_allowed(START, SLOT, &[3]) && !write_allowed(0x70, SLOT, &[3]));
            assert!(write_allowed(START, ADDRESS, &[0x74 << 1]));
            assert!(write_allowed(START, ADDRESS, &[0x4F << 1]));
            assert!(!write_allowed(START, XTREEM_ADDRESS, &[0x4F << 1]));
            assert!(!write_allowed(START, ADDRESS, &[0x50 << 1]), "SPD");
            assert!(!write_allowed(0x70, 0x80A0, &[0xAA]), "save");
            assert!(!write_allowed(0x70, 0x8021, &[1]), "mode");
            assert!(write_allowed(0x70, XTREEM_DIRECT, &[0, 1]));
            assert!(!block_allowed(0x70, 0x8160, &[0; 3]), "effect colours");
            assert!(!block_allowed(0x70, COLOURS_V1 + 28, &[0; 3]), "into 8020");
            assert!(!ours(0x50) && ours(0x4F) && ours(BOARD) && ours(0x74));
            assert!(
                !write_allowed(START, ADDRESS, &[BOARD << 1]),
                "never moved to 4E"
            );
            assert!(clear_of_pmic(0x4E, true, 4) && clear_of_pmic(0x4F, false, 8));
            assert!(!clear_of_pmic(0x4E, true, 8) && clear_of_pmic(0x4F, true, 6));
            assert!(read_allowed(0x70, 0x4000) && read_allowed(0x70, CONFIG + 63));
            assert_eq!(
                shown("DIMM_LED-0103", &["X", "TF3D416G3200"]),
                "TeamGroup T-Force RGB memory"
            );
            assert_eq!(
                shown("AUMA0-E6K5-0106", &[]),
                "ASUS Aura motherboard (SMBus)"
            );
        }
    }
}
