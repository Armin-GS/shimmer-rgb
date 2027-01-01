# Razer devices (USB)

Driven from `data/protocols/razer-*.toml`; this note lists every command those files send. Each
device file entry gives the device's HID collection, LED count and grid, transaction ID and
report ID.

## Report

Feature reports of 91 bytes:

| Byte | Value |
|---|---|
| 0 | report ID (0; 7 on the Leviathan V2 and V2 X) |
| 1 | status, 0 |
| 2 | transaction ID of the device |
| 3, 4 | packets left, 0 |
| 5 | protocol type, 0 |
| 6 | data size: bytes used of the arguments |
| 7, 8 | command class and command ID |
| 9 to 88 | arguments |
| 89 | XOR of bytes 3 to 88 |
| 90 | 0 |

## Commands

| Class, ID | Arguments | What it does | Storage |
|---|---|---|---|
| `0F 03` | 0, 0, row, first column, last column, colours | One row of the custom frame (extended matrix) | Volatile |
| `0F 02` | 0, 0, 8 | Shows the custom frame (extended matrix) | Volatile: storage byte 0 |
| `0F 02` | 0, 0, 8, then two bytes per device (data size 6) | Custom effect on the devices in `razer-start.toml`, sent once at start; their frames are rows alone | Volatile: storage byte 0 |
| `0F 02` | 0, 0, 8, 0, 1 (data size 6) | Custom effect on a mouse (`razer-mouse*.toml`): sent once at start, and after every frame on the mice in `razer-mouse-apply.toml` | Volatile: storage byte 0 |
| `03 0B` | FF, row, first column, last column, colours | One row of the custom frame (standard matrix) | Volatile |
| `03 0C` | first column, last column, colours | The custom frame of a single-row device | Volatile |
| `03 0A` | 5, 0 | Shows the custom frame (standard matrix and single row) | Volatile: storage byte 0 |
| `00 04` | 3, 0 | Software mode, sent once at start, only to the charging pad, mug holder, mouse dock and Firefly Hyperflux | Volatile: back to the device's own mode when unplugged |

A frame is one row command per row, then the show command; a mouse's frame is one row holding every
LED, followed by the custom effect only on the mice in `razer-mouse-apply.toml`. Rows carry at most
25 columns (16 on a single-row device); devices with longer rows are not driven. No other effect, no
brightness, save or firmware command is sent.

## Cynosa Chroma Pro

`razer-cynosa-pro.toml`: device mode `00 04 03` once at start, then per frame one row command
per row of 25 places (`0F 03`, columns `00` to `16`), 1 ms apart. Volatile.

## Headsets

| Command | Bytes | Headsets | What it does | Storage |
|---|---|---|---|---|
| `40 01` | Output report `40` (9 bytes): `40 01 00 00 08`, once at start | Kraken V3, Kraken Ultimate, Kraken 7.1 V2 | Takes the lighting into software control | Volatile |
| `40 03` | Output report `40` (9 bytes): `40 03 00` and the colour; 1 ms apart | Kraken V3, Kraken Ultimate | Colour of both ear cups | Volatile |
| `04 40 03` | Output report `04` (37 bytes): `04 40 03 11 89` and the colour; 1 ms apart | Kraken 7.1 V2 | Colour of both ear cups | Volatile |
| `FF 0A` | Feature report `FF` (64 bytes): `FF 0A 00 FF 04 12 F1 05 72` and the colour; 60 ms after each | Nari Essential, Nari Ultimate | Colour of both ear cups | Volatile |

No audio, microphone or save command is sent.

## Addressable controller and light strip set

Hubs whose channels the user sets up (`razer-argb-controller.toml`: six channels of up to 80 LEDs;
`razer-light-strip-set.toml`: three of up to 120). The start goes to interface 0 as 91-byte
reports: software mode (`00 04 03`) and, on the controller, the custom effect (`0F 02`). Each frame
goes to interface 1: one feature report per lit channel (`04`, or `84` for the last channel: the
channel twice, `00`, the LED count, less one on the strip set, then the colours); 10 ms apart on the
strip set. With writing to the device turned on, the controller is also sent full brightness per
channel (`0F 04`, storage byte 1) and 80 LEDs per channel (`0F 08`), and the strip set its two
setup reports (`00 37`, `00 47`), whose storage is not documented.

## Orbweaver Chroma

Driven from `data/protocols/razer-orbweaver.toml` (`0207`, interface 2): the standard matrix
frame with transaction ID `3F`, rows `01` to `04` and columns from `01`. The last row holds the
thumb key, a place without a key and four keys, so it is sent as columns `01` to `06` with that
place black. Then the custom effect (`03 0A 05 00`). Volatile.

## Hanbo Chroma cooler

Driven from `data/protocols/razer-hanbo.toml` (`1532:0F35`, interface 0, usage page `FF00`):
65-byte output reports. Lighting only, risk 4 and off until the user accepts it (`../safety.md`
rule 12).

| Command | Bytes | What it does | Storage | Allowed |
|---|---|---|---|---|
| Start | `82 01`, `80 01 00 01`, `80 01 01 01`, `82 01`, 2 ms apart | Direct lighting on the pump cap and the fans | Volatile | Yes |
| Pump cap | `32 01 07 00 00 00 00 00` and 16 colours (G, R, B) | Colours of the pump cap | Volatile | Yes |
| Fan | `40 01 07 00 00 00 00`, the fan (`01` to `03`) and 18 colours (G, R, B); 2 ms apart | Colours of one fan | Volatile | Yes |
| `70` | Brightness of the pump cap and fan lights | | | Never sent |
| Pump and fan speed | | | | Never sent |

## Not driven

Devices behind a wireless receiver that relays commands (they need a reply read after each one)
and devices with per-LED effect commands instead of a frame. The PWM controller drives fans only
(`../safety.md` rule 12). The BlackWidow Ultimate 2013 has only a brightness command, which the
keyboard stores.

## Tier

Normal (`../safety.md` rule 13), except Caution for the charging pad, mug holder, mouse dock and
Firefly Hyperflux, which are put in software mode (`00 04`, volatile) once at start, and for the
Hanbo cooler (direct lighting selected at start, volatile; risk 4 because it also runs a pump and
fans).
