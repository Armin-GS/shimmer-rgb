# Lian Li fan hubs and Strimer

Driver: `crates/hardware/shimmer-devices/src/vendors/lianli.rs`. Vendor `0CF2`, HID interface 1.
Every report starts with `E0`; the driver refuses any report not listed here as allowed.
Colours go out as R, B, G, each LED scaled down so that red, green and blue add up to at most
460 (the maker's limit; full white becomes `99 99 99`).

## Devices

| Product ID | What it is | Outputs |
|---|---|---|
| `A101` | Uni Hub AL | 4 channels, up to 4 fans of 8 fan and 12 edge LEDs each |
| `A102` | Uni Hub SL Infinity | 4 channels, up to 4 fans of 8 inner and 12 outer LEDs each |
| `A103`, `A105` | Uni Hub SL V2 | 4 channels, up to 6 fans of 16 LEDs each |
| `A104` | Uni Hub AL V2 | As the SL V2 |
| `A200` | Strimer L Connect | 24-pin cable (120 LEDs), GPU cable (108 LEDs for two 8-pin plugs, 162 for three) |

Not driven: Uni Hub SL (`A100`, no per-LED colours over HID), the original Uni Hub (`7750`)
and the AL10 hub (USB control transfers), and GA II coolers.

Fan channels start empty and take fans in chain order: 16 LEDs per SL V2 or AL V2 fan, 20 per SL
Infinity or AL fan (inner or fan ring first, then the outer or edge ring). The Strimer's 24-pin
cable has a fixed size; its GPU cable output takes 108 or 162 LEDs.

Motherboard sync must be off in the maker's software: the driver never changes it.

## Commands

| Device | Command | Bytes after `E0` | What it does | Storage | Allowed |
|---|---|---|---|---|---|
| SL V2, AL V2 | Fan count | `10 60`, channel in the high nibble and fans (1 to 6) in the low | Sets how many fans the channel lights | Volatile | Yes |
| SL V2, AL V2 | Colours | `30`+channel, then R B G per LED | The channel's LEDs | Volatile | Yes |
| SL V2, AL V2 | Show | `10`+channel `01 02 00 00` | Static colours at full brightness | Volatile | Yes |
| SL Infinity | Colours | `30`+2×channel (inner), `31`+2×channel (outer) | Each fan's 8 or 12 LEDs | Volatile | Yes |
| SL Infinity | Show | `10`+2×channel `01 02`, `11`+2×channel `01 02` | Shows the inner, then outer, colours | Volatile | Yes |
| AL | Fan count | `10 40`, channel+1, fans (1 to 4) | Sets how many fans the channel lights | Volatile | Yes |
| AL | Colours | `30`+2×channel (fan ring), `31`+2×channel (edge ring) | Each fan's 8 or 12 LEDs | Volatile | Yes |
| AL | Show | `10`+ring+2×channel `01 02 00 00` | Static colours at full brightness | Volatile | Yes |
| Strimer | Strip mode | `10` to `1B`, `01 02` (feature report) | Sets each of the 12 strips to take colours, once | Volatile | Yes |
| Strimer | Colours | `30` to `35` (24-pin strips of 20), `36` to `3B` (GPU strips of 27) | The strip's LEDs | Volatile | Yes |
| Strimer | Show | `2C 00 3F` (24-pin), `2C 03 C0` (two 8-pin), `2C 0F C0` (three 8-pin), feature report | Shows the strips' colours | Volatile | Yes |
| All | Motherboard sync | `10 61` (hubs), `10 40`, `20`, `50` (Strimer) | Hands the lighting to the motherboard header | Not documented | No |
| All | Fan speed and fan mode | `20` and others | Fan duty | Not documented | No (never fan commands) |
| All | Other effects | `10`+channel with another effect | The hub's own effects | Volatile | No |

Report sizes: 353 bytes on the SL V2 and SL Infinity, 65 (fan count and show) and 146
(colours) on the AL, 255 on the Strimer. A 5 ms pause follows each hub report (on the SL Infinity
instead 12 ms after each channel and 7 ms after each frame). The Strimer takes at most one frame
every 100 ms; faster frames stutter.

## Tier

Caution (`../safety.md` rule 13): the fan count of each channel, or the Strimer's strip mode, is set
(volatile) before the colours.
