# NZXT lighting controllers (Hue 2 family)

Driver: `crates/hardware/shimmer-devices/src/vendors/nzxt.rs`. Vendor `1E71`. Every report is a
64-byte output report whose first byte is the command; the driver refuses any report not
listed here as allowed.

## Devices

| Product ID | What it is | ARGB channels |
|---|---|---|
| `2001` | Hue 2 | reported (4) |
| `2002` | Hue 2 Ambient | reported (2) |
| `2006`, `200D`, `200F` | Smart Device V2 | reported (2) |
| `2009`, `200E`, `2010` | RGB & Fan Controller | reported (2) |
| `2011`, `2019` | RGB & Fan Controller (newer cases) | reported (6) |
| `2012` | RGB Controller | reported (3) |
| `201F`, `2020`, `2022` | RGB & Fan Controller | 6 |
| `2021` | RGB Controller | 3 |
| `2005`, `200A`, `200B`, `200C`, `2016`, `2017` | N7 Z390, Z490, B550, Z590, Z690 and N5 Z690 motherboards | 3 |
| `201B`, `201D` | N7 B650E and Z790 motherboards | 6 |
| `2007`, `2014` | Kraken X3 cooler (X53, X63, X73) | ARGB header, then the pump's ring (8 LEDs) and logo (1 LED) |
| `3012` | Kraken Elite cooler (2024) | 2 |

"Reported": when the controller is opened, the firmware request (`10 01`) and the LED
information request (`20 03`) are sent and the channel count is read from the `21 03` reply,
byte 14 (at most six); the number in brackets is used when no such reply comes. Nothing else
is read.

## Kraken X2 and M2

Driven from `data/protocols/nzxt-kraken-x2.toml` (`170E`: X42, X52, X62, X72; `1715`: M22). Each
frame is two 64-byte output reports, 1 ms apart: `02 4C 02 00 04` with the ring's nine colours (R,
G, B), then `02 4C 01 00 04` with the logo's colour (G, R, B). No pump, fan or status command is
sent.

## Kraken Z3

Driven from `data/protocols/nzxt-kraken-z3.toml` (`3008`): its addressable header, one channel
of up to 40 LEDs set up by the user. Each frame is three 64-byte output reports with report ID
`22`: `22 10 01 00` with LEDs 1 to 20, `22 11 01 00` with LEDs 21 to 40 (G, R, B), then the
submit `22 A0 01 00 01 00 00 28 00 00 80 00 32 00 00 01`. Volatile. Pump speed (`72 01`), fan
speed (`72 02`) and the status read (`74 01`) are never sent; the cooler runs its pump and fans by
itself. Lighting only, risk 4 and off until the user accepts it (`../safety.md` rule 12).

Not driven: the 12 V RGB header of the N7 boards and the Kraken 2024 Plus (`3014`, its own
512-byte reports).

Each ARGB channel is an output that starts empty; it takes up to 40 LEDs. A Kraken X3's ring
and logo are outputs of a fixed size.

## Commands

| Command | Bytes | What it does | Storage | Allowed |
|---|---|---|---|---|
| Firmware request | `10 01` | Reply `11 01` | Read | Yes |
| LED information request | `20 03` | Reply `21 03`, byte 14 the channel count | Read | Yes |
| Colours, LEDs 1 to 20 | `22 10`, channel bit, `00`, then G R B per LED | Sets the LEDs' colours | Volatile | Yes |
| Colours, LEDs 21 to 40 | `22 11`, as above | As above | Volatile | Yes |
| Apply | `22 A0`, channel bit, `00 01 00 00 28 00 00 80 00 32 00 00 01` | Shows the colours sent | Volatile | Yes |
| Kraken X3 logo | `2A 04 04 04 00 32 00`, G R B, then `01 00 01 03` at bytes 56 to 59 | Sets the logo's colour | Volatile | Yes |
| Effects | `28 03`, `2A` for other channels, and others | The controller's own effects | Volatile | No |
| Fan and pump speeds | `62`, `72` and others | Fan and pump duty | Volatile | No (never fan or pump commands) |

A frame sends, for each lit channel, its colour reports (only those its LEDs need; on a Kraken
X3 both, even when the second is empty) and then its apply; a Kraken X3's logo goes last in its
own report. The controller shows its own lighting again after a restart.

## Tier

Normal (`../safety.md` rule 13): two read requests, colour, apply and logo reports only. The
Kraken Z3 is at risk 4 because it also runs a pump and fans.
