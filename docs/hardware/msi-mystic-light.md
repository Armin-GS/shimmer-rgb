# MSI Mystic Light motherboards (USB, 185-byte controller)

Driver: `crates/hardware/shimmer-devices/src/vendors/msi.rs`. Reports are HID feature reports on
the collection with usage page `0001`, usage `0000` (vendor `1462`, and `0DB0` for one board);
the driver refuses any report not listed here as allowed.

## Boards

`BOARDS` lists 94 boards by product ID with, for each: the zones of the board's own LEDs (when
driven zone by zone) and its LEDs (when driven LED by LED), its 12 V RGB headers, ARGB headers,
JPIPE LEDs and Corsair headers, whether it only takes colours zone by zone (the X570 Gaming Pro
Carbon WiFi, Godlike, Ace, Creation and Gaming Edge), and whether its ARGB headers are Gen 2.
Three boards share a product ID with a board laid out differently; they are told apart by the
motherboard name in the firmware's SMBIOS table (`BY_NAME`).

## How a board takes colours

When a board is opened, an empty colour report (`53`, then 724 zeros) is sent once. A board
that accepts it, and does not only take zones, is driven LED by LED. Otherwise its
configuration report (`52`) is read and must be 185 bytes; the board is then driven zone by
zone.

### LED by LED

Outputs: the board's own LEDs together with its RGB headers (one LED each, after the board's
LEDs), then the ARGB headers and the Corsair header, at most three, each up to 120 LEDs. A Gen 2
board drives no Corsair header.

The configuration report goes first and again whenever a header's LED count changes. When the
LEDs in all (each header's count, or 1 for a header the board lacks, plus the board's LEDs and
RGB headers) are fewer than 235, one colour report (`06 00`) carries the board's LEDs, the RGB
headers and each header in turn, an empty header as one dark LED; it is sent every frame.
From 235 on, each header has its own report, sent only when its colours changed: `04 00`,
`04 01`, then `05 00` for the third (`04 02` on a Gen 2 board), and the board's report
(`06 00`) last. Each is followed by a 10 ms wait, except on Gen 2 boards.

### Zone by zone

One output with a colour for each zone, in this order: the board's zones, JPIPE, the RGB
headers, the ARGB headers, the Corsair headers. Every zone is set to a static colour in the
configuration report, sent when a colour changed; zones the board does not have stay red.

## 162-byte controller

Five product IDs (`1720`, `7B17`, `7B18`, `7B85`, `B926`) are driven from
`data/protocols/msi-162-byte.toml`. Report `52` is read first and must be 162 bytes; a board
with another controller is not driven. Each frame is one `52` feature report that sets the ten
board zones, JRGB1, JRGB2 and JRAINBOW1 to a static colour each (13 outputs), with the save
flag (byte `A1`) at 00.

## Commands

| Command | Bytes | What it does | Storage | Allowed |
|---|---|---|---|---|
| Probe | feature report `53`, then zeros, 725 bytes | Accepted only by boards that take colours LED by LED | Volatile | Yes |
| Configuration read | get feature report `52` | The current configuration, 185 bytes | Read | Yes |
| Per-LED configuration | feature report `52`, 185 bytes | Zones of ten bytes (effect, colour, options, colour 2, flags, padding), an LED count after each JRAINBOW zone, then the save byte `00`. One report for everything: JRGB1 and JPIPE on (`01`), JRAINBOW1 and 2 `00 … 28 … 80`, JRAINBOW3 `01 … 28 … 82`, the board's LEDs direct (`25 … A9 … 9F`). A report per header: JRGB1 and JPIPE `00`, each JRAINBOW zone direct (`25 … 29`), the board's LEDs `25 … A9 … B1` | Volatile | Yes, only as the driver builds it |
| Zone configuration | feature report `52`, 185 bytes | Every zone static (`01`, colour, `28`, colour 2 `FF 00 00`), JRAINBOW counts `64`, `64` and `0A`, save byte `00`; only the zones' colours vary | Volatile | Yes, only the colours vary |
| Colours | feature report `53 25`, channel, `00`, then R G B per LED, 725 bytes | `06 00`: the board's LEDs and RGB headers (and, below 235 LEDs, every header); `04 00`, `04 01`: JRAINBOW1 and 2; `05 00` or `04 02`: the third header | Volatile | Yes |
| Configuration with save `01` | feature report `52`, last byte `01` | Stores the configuration in the controller | Flash | No |
| Other effects in the configuration | feature report `52` | The board's own effects | Volatile until saved | No |
| Gen 2 port mode | output report `01 84` | Turns Gen 2 ARGB on or off for a port | Not documented | No |
| Firmware request | output report `01 B0` | Reply byte 2: controller firmware | Read | Not sent |

While the board is driven, channels never lit do not show its own effect. After a restart the board
shows its stored effect again.

## Tier

Risky (`../safety.md` rule 13), for both controllers. Lighting controllers of some MSI boards can
stop working for good after software sets their effects. Only the reports above are sent, all
volatile, with the save byte `00`. Each output starts off until its warning is accepted.
