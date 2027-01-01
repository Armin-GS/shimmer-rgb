# HyperX mice and keyboards (USB)

Mice are driven from `data/protocols/hyperx-pulsefire*.toml`. The Pulsefire Core, Raid and Surge
take 264-byte feature reports with report ID `07` on HID interface 1 (usage page `FF01`); the
Pulsefire FPS Pro and Dart take output reports with report ID `00` (FPS Pro and wireless Dart on
interface 2, wired Dart on interface 1). The wired Pulsefire Haste takes 65-byte feature reports
on interface 3 (usage page `FF90`).

## Commands

| Command | Bytes after the report ID | Mice | What it does | Storage |
|---|---|---|---|---|
| `0A` | `0A`, colour (Raid: two colours), `FF` (Core) or `A0` (Raid) at byte 8 | Pulsefire Core, Raid | Colour of the mouse's LEDs | Volatile |
| `D8` | `D8 00 00 06`, logo and wheel colours, `64` at byte 11 | Pulsefire FPS Pro | Colour of both LEDs | Volatile |
| `14` | `14 00 0A 00 00 00 00`, then 32 places as planes (red from byte 8, green from 40, blue from 72; place 0 has no LED), the logo's colour at byte 108 | Pulsefire Surge | Colour of the ring and logo | Volatile |
| `D2` | `D2`, the zone (`00` logo, `10` wheel), `00 08`, the zone's colour twice, `64` at byte 11; one report per zone | Pulsefire Dart | Colour of one zone | Volatile |
| `04 F2` | `04 F2`, `02` at byte 8; before each colour | Pulsefire Haste (wired) | Direct lighting | Volatile |
| `81` | `81 R G B`, `02` at byte 8 | Pulsefire Haste (wired) | Colour of the logo | Volatile |

No profile, brightness, sensitivity, polling rate, button or save command is sent; the stored
lighting comes back when the mouse is plugged in again.

## Not driven

- Pulsefire Haste wireless: its commands go through the receiver and their storage is not
  documented (`04 02` with `AA 55` at the end, `03` with `AA 55`), so they are never sent
  (`../safety.md` rule 3).
- Cloud Flight headset: no lighting.

## Alloy Origins, Origins 60 and Origins 65 keyboards

Driven from `data/protocols/hyperx-alloy-origins.toml`: 65-byte feature reports with report ID
`00` on HID interface 3 (usage page `FF90` on the HP-branded Origins).

| Command | Bytes after the report ID | What it does | Storage |
|---|---|---|---|
| `04 F2` | `04 F2`, byte 9: `05` (Origins 60 and 65), `09` (Origins, HP ID) or `00` (Origins) | Opens a colour frame | Volatile |
| Colour slots | 16 slots of `81 R G B` per report: 128 slots (Origins), 80 (60 and 65) | Each key's colour at its slot; slots without a key stay dark | Volatile |

No profile, effect, brightness or save command is sent.

## Alloy Elite 2, mats and microphones

Driven from `hyperx-alloy-elite-2.toml`, `hyperx-fury-ultra.toml`, `hyperx-pulsefire-mat.toml`
and `hyperx-microphones.toml` with the same 65-byte feature reports: an `04 F2` report opens
each frame (byte 9: `09` on the Elite 2, `02` on the Pulsefire Mat; byte 4 `01` on the Fury
Ultra; nothing more on the Quadcast S and Duocast), then 16 slots of `81 R G B` per report: 145
slots (Elite 2), 128 (Fury Ultra), 2 (Pulsefire Mat, Quadcast S, Duocast).

## Alloy FPS RGB and Alloy Elite RGB

Driven from `hyperx-alloy-fps-rgb.toml` and `hyperx-alloy-elite.toml`: 264-byte feature reports
with report ID `07` on interface 2 (usage page `FF01`), 10 ms apart.

| Command | Bytes after the report ID | What it does | Storage |
|---|---|---|---|
| `16 01 A0`, `16 02 A0`, `16 03 A0` | Then the red, green or blue byte of every key place (146 places on the FPS RGB, 172 on the Elite) | One colour channel of every key | Volatile |
| `16 04 0A` | Each of the 22 light bar and media LEDs' channels at its own offset | Colour of the light bar and media keys (Elite) | Volatile |

## Alloy Origins Core

Driven from `hyperx-alloy-origins-core.toml` (both product IDs): 65-byte output reports with
report ID `00` on interface 2.

| Command | Bytes after the report ID | What it does | Storage |
|---|---|---|---|
| `10`, `15`, `13`, `14`, `95`, `20`, `B0` | The keyboard's setup, 36 reports | Not documented | Not documented: sent once after the start, only with writing to the device turned on |
| `A2` | Packet number, `00`, byte count, then the colours by channel | Colour of each key, 7 reports per frame | Volatile |

## Tier

Normal (`../safety.md` rule 13): every frame is colour reports (and the Alloy's frame header) only.
