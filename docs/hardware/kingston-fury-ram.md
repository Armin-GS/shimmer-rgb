# Kingston Fury memory, DDR4 and DDR5 (SMBus)

Driver: `crates/hardware/shimmer-devices/src/vendors/kingston.rs` (`ram`), run by the daemon
(`apps/rgbd/src/devices/smbus.rs`) under the same conditions as Corsair memory (`corsair-ram.md`).

## Before anything is sent

- DDR5: addresses 60 to 63 are each probed with a quick write. Where something answers, its SPD
  hub (50 to 53) is read at registers `00` and `80`, then the module is asked for its signature
  between begin and apply. It counts when the hub reads `51` and above 0 and the signature spells
  "FURY". The hub is never written.
- DDR4 (only when the firmware lists a Kingston Fury DDR4 part, starting `KF`): at 58 to 5F not
  taken by Corsair, a word read of register `01` comes first; where nothing answers, nothing is
  written. Then the signature and a model code of `21` or `23`, 10 ms after each step.
- Modules are looked for once, when the daemon starts, holding the SMBus mutex.

## Commands

Every exchange is framed: `08` = `53` (begin) first, `08` = `44` (apply) last.

| Command | Address | Register | Bytes | What it does | Storage |
|---|---|---|---|---|---|
| Read byte | 50 to 53 | `00`, `80` | 1 read each | Hub type (`51`) and a data byte | Read |
| Read word | module | `01` to `04` | high byte of each | The signature `F`, `U`, `R`, `Y` | Read |
| Read word | module | `06` | high byte | Model code (DDR5: read only; DDR4: `23` Beast RGB, `21` Beast RGB White) | Read |
| Write byte | module | `08` | `53` or `44` | Begin, apply | Volatile |
| Write byte | module | `0B`, `09`, `0C`, `20` | `00`, `10`, `01`, `50` | Once before the first colours, framed by begin and apply: LED index 0, direct mode, direction, brightness 80; the first frame repeats `0B` and `09` after its begin | Volatile |
| Write byte | module | `50` onward | one colour byte | Red, green, blue of each LED in turn: 12 LEDs (to `73`) on DDR5, 10 (to `6D`) on DDR4. Only bytes that changed are sent, each tried up to five times 3 ms apart | Volatile |

A frame is begin, 3 ms, the colour bytes, apply, 3 ms.

## Never sent

- Effect modes, speeds, timings, background colours, slot count and anything stored.
- Any write to 48 to 57, and any read there other than the two hub registers.

## Tier

Caution (`../safety.md` rule 13): begin and apply bytes frame every exchange, and the direct
mode is set (volatile) before the first colours.
