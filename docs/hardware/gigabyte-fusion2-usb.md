# Gigabyte RGB Fusion 2 USB (motherboard lighting controller)

Anything not listed here as allowed is blocked (`../safety.md` rule 3).

## Controller

- An ITE USB chip that drives the 5 V ARGB headers, the 12 V RGB header and the board's own LEDs.
- It has no fan, pump, voltage or sensor functions. The board's Super I/O chip is never addressed
  (`../safety.md` rule 12).
- USB IDs: `048D:5711` (IT5711), `048D:8297`, `048D:8950`, `048D:5702` and `0414:A100`. Vendor
  usage page `0xFF89`, usage `0xCC`.
- All traffic is 64-byte feature reports with report ID `0xCC`; byte 1 is the command.

## Board layouts

Each board's zones come from `data/boards/gigabyte-fusion2.toml`, matched on the firmware's board
name (DMI) and the controller's device number (byte 2 of the `60` reply). A board not listed takes
its chip's generic list. Each zone is an output: an addressable header (colour packets, LEDs up to
the header's LED-count code) or a single-colour zone (one static effect).

Zone index to colour packet header: zones 3 and 6 stream to `59`, 7 to `62`, 8 to `63`, 9 to
`64`, 10 to `65`, others to `58`.

## Commands

| Command | Effect | Storage | Our use |
|---|---|---|---|
| `60`, then get feature report | Reads product string, firmware version, chip ID, LED-count code per header, channel order (calibration) per header, feature flags (bit `0x02`: LampArray) | read | Allowed |
| `61`, then get feature report (IT5711) | Reads calibration of headers 3 to 6 | read | Allowed |
| Gen2 scan: `3C`, `3D`, `38`, `39` per header, wait 700 ms, then the same plus 2, then get feature report | Detects strips on a header: segment count (at most 15) and LEDs per segment | read | Not run: the scan is followed by `47 00`, a flash write |
| Effect packet, header `20` to `27` (zones 0 to 7) and `90` to `92` (zones 8 to 10) | Zone bitmask, effect type, brightness range, two colours (BGR), four timings in ms, four parameters | volatile | Allowed only with values inside the documented ranges. A single-colour zone gets static (`01`), brightness `FF` (`5A` on the IT5702 and IT8297) to 0, its colour in bytes 14 to 16 as B, G, R |
| `28` | Applies effect packets (`28 FF 07` applies all on IT5711) | volatile | Allowed. After single-colour zones: `28` with their bitmask; `28 FF` after each zone on the IT5702 and IT8297 |
| `32` + bitmask | Turns a header's built-in effect off, so it shows streamed colours | volatile | Allowed |
| Colour packet: header byte `58`, `59`, `62`, `63` (ARGB 1 to 4), `64`, `65` (onboard) | 16-bit byte offset, byte count, up to 19 LEDs; channel order from the read calibration | volatile | Allowed: the frame stream |
| `34` + three bytes | Sets the LED-count code per header (32, 64, 256, 512 or 1024) | unknown | Only when the value differs from the one read back, and only on a user change |
| `31` + 0/1 | Board audio "beat" mode | unknown | Only `31 00`, at start |
| `48` + 0/1 | LampArray (Windows Dynamic Lighting) mode on or off | volatile (back on after each power-up) | `48 00` only: sent when the board is opened and after each wake, unless Windows Dynamic Lighting uses the board. `48 01` blocked |
| `33` | Writes calibration (channel order), normally followed by a reset and `5E` | flash | **Blocked.** A wrong channel order is corrected in software |
| `47` + 0/1 | Persistent lighting | flash | **Blocked** unless the device is confirmed to have memory and the user chooses "Save to device" |
| `5E` | Saves the current lighting state to flash | flash | Same as `47` |

Start sequence (`Fusion2::start`), all volatile. IT5702 and IT8297: read `60`, then `32 03`; frames
are the colour packets alone (no `28` after them, no repeated `32`). Others: read `60` (and `61` on
the IT5711), then `48 00` (unless Windows Dynamic Lighting uses the board), `20` to `27` and `90` to
`92` zeroed, `28 FF 07` (fast apply), `31 00`, then `32` with every built-in effect off (`7B` on the
IT5711), with 50 ms after every `32`.

After power-up the firmware runs its own effect from its effect registers, and `32` alone does not
stop it: the registers must be emptied first. `32` is sent again every 2 s for 30 s after opening
and after each wake, because the controller can restart its stored effect seconds later.

On the IT5711 the lighting commands go to the collection with usage page `0xFF89`, usage `0xCC`
(interface 1); the same interface's usage `0x10` collection rejects them, and interface 0 is the
LampArray collection (usage page `0x59`). Support flag `0x01` means the controller accepts the
persistent-lighting command (`47`).

## Safety notes for this device

- Current: the ARGB headers share the board's 5 V supply. `../safety.md` rule 9 applies per header
  (`shimmer_safety::limit_current`: 2.4 A, LEDs counted once per copy on a splitter). The header
  rating is in the board manual.
- Device memory: the device is treated as having none (`save = "n/a"`), although the firmware has a
  save command; "Save to device" stays hidden.
- One transfer in flight, about 30 FPS, only the headers and zones whose colours changed
  (`../safety.md` rule 6).
- While Windows Dynamic Lighting uses the board, nothing is sent. Windows' setting is read every 5 s
  while the board is lit, and the board is let go when Windows takes it, then tried again every few
  seconds.
- The first lit frame after a dark one sends the start sequence again and repeats `32` for 30 s.
- On exit, sleep and shutdown: stop streaming, built-in effects back on with `32`, then one
  static black effect on every zone and `28`, so the lights stay off (`Fusion2::stop`).

## Tier

Caution (`../safety.md` rule 13): `31 00` and `48 00` go out when the board is opened. Known
failures on Gigabyte boards come from RGB controller firmware updates and reads of SMBus address
0x68; firmware commands are blocked, and this driver uses USB only.
