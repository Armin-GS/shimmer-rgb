# Corsair memory, DDR4 and DDR5 (SMBus)

Driver: `crates/hardware/shimmer-devices/src/vendors/corsair.rs` (`ram`), run by the daemon
(`apps/rgbd/src/devices/smbus.rs`). It needs Settings > General > RAM lighting on, administrator
rights (Start at login) and PawnIO (pawnio.eu). One of the two signed SMBus modules shipped with
Shimmer RGB is loaded into PawnIO, and no other: `SmbusI801.bin` (Intel chipsets), else
`SmbusPIIX4.bin` (AMD chipsets, first port only). Every transfer passes the daemon's SMBus guard
(`../safety.md` rule 5).

## Before anything is sent

- Addresses 18 to 1B and 58 to 5F are each probed with a quick write; where something answers,
  the vendor (`43`) and model (`44`) bytes are read. Vengeance RGB Pro counts only at 58 to 5F.
- Each transfer sequence holds the shared SMBus mutex `Global\Access_SMBUS.HTP.Method`. The scan
  waits up to 2 s for it; a frame waits up to 200 ms and is skipped if it cannot get it.
- Modules are looked for once, when the daemon starts, never after sleep.

## Commands

| Command | Address | Register | Bytes | What it does | Storage |
|---|---|---|---|---|---|
| Quick write | 18 to 1B, 58 to 5F | none | none | Whether a module answers | None |
| Read byte | 18 to 1B, 58 to 5F | `43` | 1 read | Vendor byte: `1C` Vengeance RGB Pro, `1B` Dominator family | Read |
| Read byte | 18 to 1B, 58 to 5F | `44` | 1 read | Model byte: `4` (Vengeance RGB Pro), `3` or `4` (Dominator family) | Read |
| Block write | 58 to 5F | `31` | 32: `0A`, 10 colours (R G B), CRC-8 | Vengeance RGB Pro colours | Volatile |
| Block write | 18 to 1B, 58 to 5F | `31` then `32` | 32 then 6: `0C`, 12 colours, CRC-8 | Dominator family colours | Volatile |

The CRC-8 uses polynomial `07`, start value `00`, over every byte before it. The Dominator
family's LED count comes from the first three letters of the first part number the firmware
lists: `CMT` Dominator Platinum RGB (12), `CMH` Vengeance RGB Pro SL, or Vengeance RGB when `X5`
marks DDR5 (10), `CMN` Vengeance RGB RT (10), `CMG` Vengeance RGB RS (6), anything else 12.
Frames go out at most every 80 ms.

## Never sent

- Effect, mode, speed, brightness or save commands.
- Colours to Vengeance RGB Pro firmware before model 4 (no direct colours) and DDR4 Vengeance
  RGB (non-Pro).

## Tier

Normal (`../safety.md` rule 13): identification reads and volatile colour blocks only.
