# ASUS ROG mice (Aura mouse protocol) and the ROG Omni receiver

Anything not listed here as allowed is blocked.

## ROG Gladius III Wireless AimPoint

Each connection is a USB device of its own:

| Connection | USB ID | Channel |
|---|---|---|
| Cable | `0B05:1A70` | interface 0 (usage page `0xFF01`), report ID `0x00` |
| Its own 2.4 GHz dongle | `0B05:1A72` | interface 0 (usage page `0xFF01`), report ID `0x00` |
| Bluetooth | `0B05:1A74` | not used |
| ROG Omni receiver | `0B05:1ACE` | interface 2, collection 3 (usage page `0xFF01`), report ID `0x03` |

- Cable or its own dongle (`asus-aura-mouse-direct.toml`, one LED): before the first colour,
  `51 28 03 00 02 64 02` switches every zone to direct colours; each colour then goes out as
  `51 29 FF 00 00 R G B`.
- Omni receiver (`asus-aura-mouse-omni.toml`, one LED): each colour sets every zone (`3`) to
  static mode at full brightness (`64`), `03 51 28 03 00 00 64 R G B`; the next report waits for
  the mouse's answer.
- When lighting stops the mouse is sent black.

Lighting zones: logo `0`, scroll wheel `1`, underglow `2`, all `3`.

## Omni receiver

- Interface 2 of the receiver has three HID collections: `col01` the receiver itself, `col02` the
  paired keyboard's channel (usage page `0xFF00`), `col03` the paired mouse's channel (`0xFF01`).
  Collections of one receiver share the instance part of their device path.
- Pair list (read only): output report `01 A0 00 00` on `col01`, then read 64 bytes. From byte 5,
  every 4 bytes are one paired device, its product ID in the first two bytes (little endian); `0000`
  ends the list. The Gladius III appears as `1A72`, its own-dongle ID.
- Mouse commands go to `col03` with report ID `0x03` in byte 0, in 64-byte reports.
- Pairing is stored in both the receiver and the device. Pairing commands are never sent.

## Commands (byte 0 is the report ID: `0x00` direct, `0x03` through the Omni receiver)

| Bytes after the report ID | Effect | Storage | Our use |
|---|---|---|---|
| `12 03 <zone index>` | Read a zone's lighting (mode, brightness, colour) | read | Allowed |
| `12 07` | Read battery | read | Allowed |
| `12 00` | Read active profile | read | Allowed |
| `51 28 <zone> 00 <mode> <brightness> <R> <G> <B> <direction> <random> <speed>` | Set a zone's lighting | volatile until saved | Allowed: static mode on zone `3` (all) through the Omni receiver, the switch to direct colours, and restoring each zone |
| `51 29 FF 00 00 <R> <G> <B>` | Direct colour on every LED, after `51 28 03 00 02 64 02` | volatile | Allowed on the cable and the mouse's own dongle |
| `50 03` | Save settings to the mouse's memory | flash | Only through "Save to device" |
| `51 31 ...`, `51 35 ...`, `51 37 ...`, `50 02 ...` | DPI, polling rate, angle snapping, lift-off, power saving, profile switch | flash or settings | **Blocked**: not lighting |

Modes: static `00`, breathing `01`, colour cycle `02`, rainbow `03`, reactive `04`, comet `05`,
battery `06`, off `F0`. Brightness: 0 to 100 on the Gladius III.

## Safety notes

- The mouse's memory is written (`50 03`) only by an explicit "Save to device".
- Through the Omni receiver, one report is in flight: each waits up to 2 s for the mouse's answer.
  Colours go out when they change and every 30 s otherwise. A mouse that does not answer is asked
  again each second.
- The pair list is read (`01 A0 00 00` on usage page `FF02`) when the receiver is plugged in, when
  the device list changes, after the PC wakes and when its mouse answers again. With no answer the
  last list stays. The mouse is named after its paired product ID; a receiver paired only with a
  keyboard shows no mouse.

## Other ASUS Aura mice

Driven from `data/protocols/asus-aura-mouse-*.toml`, on the vendor collection each entry names
(usage page `0xFF01`): output reports of 65 bytes (the first 64 on a mouse with 64-byte reports),
report ID 0 (`EC` on the Bulwark Dock, `03` through the Harpe II Ace's receiver). All volatile:

| Command | Bytes from 1 | Used for |
|---|---|---|
| `51 29` | LEDs in the packet (1 to 5), 0, first LED, colours | Mice with per-LED colours |
| `51 28` | zone, 0, mode 0 (static), brightness (the model's maximum, 4 or 100), colour, 0, 0, 0 | Most mice and the Bulwark Dock, one packet per zone (logo 0, scroll wheel 1, underglow 2) |
| `51 28 03 00 02 64 02`, then `51 29 FF 00 00` and every LED's colour | Sent once, then each frame | The Spatha X (`asus-aura-mouse-direct.toml`) |

Nothing else is sent: no save, DPI or power command, and no reads.

## Tier

Caution (`../safety.md` rule 13): the frame stream sets a zone's static lighting, volatile until
saved.
