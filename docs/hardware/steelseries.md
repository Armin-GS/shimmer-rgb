# SteelSeries mice, keyboards, headsets, speakers and mats (USB)

Driven from `data/protocols/steelseries-*.toml`; this note lists every command those files send.
Each device entry gives the HID interface and the number of LEDs (zones); keyboards also list
each key's HID usage ID and its column and row. Every report starts with report ID 0; reports
shorter than the device's own are padded with zeros.

## Commands

| Command | Bytes after the report ID | Mice | What it does | Storage |
|---|---|---|---|---|
| `05 00` | `05 00`, colour | Rival 100, 105, 106, 110, 300S | Colour of the one LED | Volatile |
| `07 00` | `07 00 01` | same | Steady effect, sent once at start | Volatile |
| `08` | `08`, zone (1 logo, 2 wheel), colour | Rival, Rival 300 | Colour of a zone | Volatile |
| `07` | `07`, zone, `01` | same | Steady effect of a zone, sent once at start | Volatile |
| `0A 00` | `0A 00`, zone mask `0F`, the colour of each of the four zones | Rival 3 | Colours of every zone, in one report | Volatile |
| `06 00` | `06 00 04` | same | Steady effect, sent once at start | Volatile |
| `21` | `21`, zone bit (1, 2, 4), 3 zero bytes per zone before it, colour | Aerox 3, Aerox 5, Rival 3 Gen 2 | Colour of a zone | Volatile |
| `21 00` | `21 00`, colour | Prime Mini | Colour | Volatile |
| `21` or `61` | command, `01`, zone index, colour | Aerox 3, 5 and 9 Wireless, Prime Wireless, Prime Mini Wireless | Colour of a zone; `21` on the cable, `61` through the 2.4 GHz dongle | Volatile |
| `21 FF 03` | `21`, zone mask `FF 03` (every zone), the colour of each zone in order | Rival 5 | Colours of the wheel, eight strip zones and logo, in one report | Volatile |
| `5B 00` (feature: 263 bytes on the Rival 310, Sensei 310 and Sensei TEN, 36 on the others) | `5B 00`, LED, duration `10 27` (Rival 310, Sensei 310, Sensei TEN) or `E8 03` (others), repeat `01` at byte 20, colour count `01` at byte 28, colour, colour | Rival 310, Sensei 310, Sensei TEN and relatives | A one-colour sequence on an LED (0 logo, 1 wheel) | Volatile |
| `05 00` (feature, 579 bytes) | `05 00`, LED at bytes 3 and 8, `55 00 91 00`, duration `10 27`, repeat `01` at byte 25, `04` at byte 30, colour, `FF`, `FF` at 39, `54` at 41, `FF 54` at 44, colour, `56` | Rival 600 | A one-colour sequence on one of eight LEDs | Volatile |
| `62 01` | `62 01`, colour, then the colour again at byte 18 (Prime) or `FF` at byte 22 (Prime+ and others) | Prime, Prime+ | Colour | Volatile |
| `05 00` (feature, 579 bytes) | `05 00`, LED (0 logo, 1 wheel), colour, `FF 32 C8 C8`, `01` at byte 13, the LED at byte 14 | Rival 700, 710 | Colour of an LED | Volatile |
| `3A` (feature, 643 bytes) | `3A`, number of keys, then key ID and colour per key | Apex 5, 7, 7 TKL, Pro, Pro TKL | Colour of every key | Volatile |
| `40` (feature, 513 bytes) | as `3A` | Apex 9 Mini, 9 TKL | Colour of every key | Volatile |
| `4B`, then `40` or `61` (feature, 642 bytes) | `4B` once at start; then as `3A` (`40` on the cable, `61` wireless) | Apex Pro TKL (2023) | Starts direct colours; colour of every key | Volatile |
| `40` or `21` (feature, 642 bytes) | as `3A` (`40` on the cable, `21` wireless) | Apex Pro Mini | Colour of every key | Volatile |
| `0B 00` | `0B 00`, the colour of each of ten zones | Apex 3 | Colours of every zone | Volatile |
| `90`, `21 FF`, `23 10` | `90 00 00 00` once at start; `21 FF`, the colour of each of eight zones, `FF` at byte 57; then `23 10` | Apex 3 TKL | Colours of every zone, then shows them | Volatile |

The stored lighting comes back when the device is plugged in again. The save command (`09`) of the
Rival 3, Rival 5 and Rival 3 Wireless is sent only with writing to the device turned on for that
mouse, once after the start packets. No sensitivity, polling rate, button, sleep, key actuation,
onboard-mode, profile, brightness, screen or firmware command is sent.

## More devices

| Command | Bytes after the report ID | Devices | What it does | Storage |
|---|---|---|---|---|
| `61 01` | `61 01`, the zone, its colour (65 bytes); 1 ms apart, 10 ms after each frame | Aerox 3, 5, 9 Wireless (on the cable and the dongle) | Colour of one zone | Volatile |
| `03`, `05` | Per LED: `03 00 00 00 30 00 10 27`, `01` at byte 23, `04` at 31, the colour at 32 and 47; then `05 00`, 10 plus the LED's number, `FF`, `5C` at byte 9; 60 ms after each report | Rival 650 | Colour of one LED | Volatile |
| `E8`, `03`, `03 00 30`, `05`, `1C` | `E8`; `03 00 00 00 30 00 10 27`, `01` at 23 and 31, both colours from 32; `03 00 30 00 2C`; `05 00 10 FF`, `5C` at 9; `1C 00 55 00 0E 01 01`; 100 ms after each frame | Rival 3 Wireless | Colour of both LEDs | Volatile |
| Start, colours (513-byte feature reports) | M750: `01 00 85`, `03 01 00 FF`, `01 00 85` from byte 4 at start, then `01 8E 01 03 06 16` from byte 3 and each key's colour from byte 9. M750 TKL: six start reports (`03 00 81`, `01 00 04 01`, `05 01 01 01 00 EB 0C 0C`, `04 01 00 00 00 01`, `03 01 04 00 2D 01`, `04 01 00 FE 00 06`), then `FF 01 03 06 12` from byte 4 with the colours from byte 9, then `03 01 04 00 2D 01` | Apex M750, Apex M750 TKL PUBG Edition | Colour of every key | Volatile |
| `81 43 01`, `8A 42` | Report ID `06`, per LED: `81 43 01 22`, `81 43 01 23`, `8A 42 00 20 41 00` with the colour and `FF 32 C8 C8`, `8A 42 00 20 41 08` with the LED's number and `01`, `8A 42 00 20 60` with the number, `8A 42 20 05` | Arctis 5, Arctis Pro | Colour of one LED | Volatile |
| `A7 0F` | Report ID `06`, `A7 0F`, four colours | Arena 7, Arena 9 | Colour of both speakers' ring and rear light | Volatile |
| `0E`, `0D` | Feature report of 525 bytes: `0E`, the LED count at byte 3, 12 bytes per LED from byte 5 (colour, `FF 32 C8` on two-zone mats, `01` at its tenth byte, its number at its twelfth); then output report `0D` | QcK Prism mats | Colour of every zone | Volatile |

## Not driven

- Rival 500: its colour sequences use a different encoding.
- Rival 95, Sensei RAW, Kana v2, Kinzu v2: no colour LEDs to set.
- Arctis Pro GameDAC: its start reads the firmware and writes equalizer settings, and its reports
  have several lengths.
- The keyboards' OLED screens.

## Tier

Normal (`../safety.md` rule 13): colour reports only.
