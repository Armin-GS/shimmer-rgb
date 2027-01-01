# Cooler Master keyboards, mouse and mats, the AMD Wraith Prism and the Intel Arc A770 (USB)

Driven from `data/protocols/cooler-master-*.toml`, `amd-wraith-prism.toml` and
`intel-arc-a770.toml`. Every report is an output report of 65 bytes with report ID 0, on HID
interface 1 (the MP750 mats on any).

## Keyboards

Each key has three bytes (R, G, B) at its place in one colour buffer; each model cuts that
buffer into its own reports.

| Model | Start | Each frame | After |
|---|---|---|---|
| CK530 V2, MK730 | `51 00 00 00 05` | `56 81 … 0A … BB BB BB BB`; `56 83 00 00 01 … 80 01 00 C1` with buffer bytes 0 to 35 from byte 28; `56 83 01 00` with bytes 36 to 77 from byte 22; `56 83 02 00` with bytes 78 to 135 from byte 7; `56 83 03` to `09` with 60 bytes each | `51 28 00 00 FF`, 3 ms |
| CK550 V2 | `51 00 00 00 05` | `56 81 … 09 …`; `56 83 00 00 01 … 80 01 00 FF … FF FF FF FF` with bytes 0 to 39 from byte 25; `56 83 01` to `08` with 60 bytes each | `51 28 00 00 FF`, 3 ms |
| MK850 | `51 00 00 00 05`, `51 28 00 00 FF` | `56 83 01` to `08` with 60 bytes each | `51 28 00 00 FF`, 3 ms |
| MK750 | `41 02 00 00 00` | `C0 02` with the report number (`00`, `02` … `18`) and 42 bytes each, 1 ms apart | `51 28 00 00 FF`, 3 ms |
| SK622 | `41 80`, `12`, `12 20`, `12 01`, `12 22`, `42 … 01 … 01 01`, `43 … 01`, `56 81 … 09 …` | `56 83 00 00 01 … 80 01 00 00 FF … FF FF` with bytes 0 to 39 from byte 25; `56 83 01` to `06` with 60 bytes each | `51 28 00 00 FF` |
| SK650, SK652, SK653 | As SK622, with `0C` in `56 81` | `56 83 00 00 01 … 80 01 00 C1 … FF FF FF FF` with bytes 0 to 12 from byte 52; `56 83 01` to `09` with 60 bytes each | `51 28 00 00 FF` |
| CK552 | `41 80`, `51 28 00 00 01`, `56 81 … 01 …`, `56 83 … 04 F0 00 C1`, `51 28 00 00 FF` | `56 42 00 00 02`, the keys in the report, the keys sent before it, `00`, up to 18 keys' colours; 1 ms apart | |

## Mouse, mats and cooler

| Command | Bytes | Devices | What it does | Storage |
|---|---|---|---|---|
| `41 80`, `51 A8`, `51 28` | `41 80`; `51 A8`, the report number (`00`, `02`, `04`), `00`, up to 12 colours; `51 28 00 00 B0` | MM711, MP860 | Colour of every LED | Volatile |
| `01 04`, `06` | `01 04` and the colour; then `06` | MP750 L, MP750 M | Colour of the mat | Volatile |
| `51 2C`, `51 28` | Start `41 80` and `51 A0 01 00 00 03 00 00 05 06`; per zone `51 2C 01 00`, the zone (`05` logo, `00` ring, `06` fan LEDs), `FF 00 01 FF FF`, the colour, `00 00 00`, `FF` to the end; then `51 28 00 00 E0` | Wraith Prism | Colour of each zone | Volatile |

Intel Arc A770 (interface 1, usage page `FF00`): start `41 03` and `51 28`; each frame eight
reports `C0 01`, the zone (`0F`, `02`, `05`, `08`), `00`, then each LED's number and colour at 60
per cent of the requested value, and the logo report `C0 01 01 00 96 99 99 99` (a fixed white);
volatile.

## ARGB controllers

Hubs whose channels the user sets up (`cooler-master-argb.toml`, `cooler-master-argb-small.toml`,
`cooler-master-gen2-a1.toml`); output reports of 65 bytes. Each lit channel's colours go as one byte
buffer, three bytes per LED, cut into reports.

| Controller | Channels | Start | Each frame |
|---|---|---|---|
| ARGB LED controller | 4 of up to 48 LEDs | `80 01 01` | Per channel `00 10 02`, the channel, `30` and 59 bytes; `01` and 63; `82` and 62; 1 ms. Then `80 01 03` |
| A-RGB LED small controller | 1 of up to 48 LEDs | `80 01 01 02 02` | `00 07 00 60` and 60 bytes; `01`, `02`, `03`, `84` and 63 each; 10 ms |
| Gen2 LED controller A1 | 3 of up to 60 LEDs | `80 01 02 01`, an empty frame for every channel, `80 06 02` with each channel's setup | Per channel `00 09`, the channel bit, `00 90` and 59 bytes; `01 09` and 62; `82 09` and 62; 4 ms |

The ARGB controller's 12 V RGB header and motherboard pass-through, and the Gen2 controller's
daisy-chained second-generation mode, are not driven.

No DPI, polling rate, profile, effect, fan or save command is sent.

## Tier

Normal (`../safety.md` rule 13): volatile start and colour reports only.
