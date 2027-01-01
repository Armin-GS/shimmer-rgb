# ASUS Aura USB lighting controllers

Driver: `crates/hardware/shimmer-devices/src/vendors/asus.rs` (section `board`). Every report is an
output report of 65 bytes with report ID `0xEC`; the driver refuses any packet not listed here as
allowed.

## Devices

| Product ID | What it is | Kind |
|---|---|---|
| `18F3`, `1939`, `19AF`, `1AA6`, `1BED` | Motherboard: its own LEDs, 12 V RGB headers and ARGB headers | board |
| `1B29` | ROG Strix LC III cooler | board |
| `1867`, `1872`, `18A3`, `18A5` | Separate ARGB header controller on some boards | ARGB |
| `1889` | ROG Aura Terminal | Terminal |

Product `19AF` takes the commands on its collection with usage page `FF72`, usage `00A1`; the
others have one. A controller that also shows a Windows Dynamic Lighting collection is left to
Windows.

## Channels

- Board: the firmware name and configuration table are read once. Reply byte 6 is the number
  of ARGB headers; 4 means three headers and a Polymo panel (19 LEDs). Reply byte 31 is the
  board's own LEDs together with its 12 V RGB headers (one LED each, last). Six boards are laid
  out differently from their table and are recognised by firmware name (`AULA3-AR32-0207`,
  `-0213`, `-0218`) or by the motherboard name in the firmware's SMBIOS table (`BY_NAME`).
  Direct channels: the board's LEDs `04`, the Polymo panel `00`, header i `i` (or `i + 1` after
  a Polymo panel). Up to 120 LEDs a header.
- ARGB: the configuration request is sent once and its reply is not used; two headers, direct
  channels `00` and `01`, up to 120 LEDs each.
- Terminal: nothing is read; four headers, direct channels `00` to `03`, up to 90 LEDs each,
  and the logo LED on direct channel `04`.

Each channel is an output: the board's own LEDs, the Polymo panel and the logo have a fixed count;
each header starts empty.

## Commands

| Command | Bytes after `EC` | What it does | Storage | Allowed |
|---|---|---|---|---|
| Firmware request | `82` | Reply `EC 02`, firmware name at bytes 2 to 17 | Read | Yes |
| Configuration request | `B0` | Reply `EC 30`, the configuration table | Read | Yes |
| Start | `52 53 00 01` | Sent once before the first frame by products `1AA6`, `1B29` and `1BED` | Volatile | Yes |
| Direct mode (board) | `35`, effect channel, `00 00 FF` | Switches an effect channel to direct colours | Volatile | Yes |
| Direct mode (ARGB, Terminal) | `3B`, effect channel, `00 FF 00 00 00` | As above | Volatile | Yes |
| Direct colours | `40`, channel, LED offset, count, then R G B per LED | Up to 20 LEDs a packet | Volatile | Yes |
| Apply | `40`, `0x80` + channel | Shows the channel's colours: on a board, `0x80` is set in the channel byte of a channel's last colour packet; on the others, a packet of its own follows the colours | Volatile | Yes |
| Other effects | `35` or `3B` with another mode | The controller's own effects | Volatile until committed | No |
| Effect colours | `36` | Colours of the controller's own effects | Volatile until committed | No |
| Commit | `3F 55` | Saves the effect to the controller's memory | Flash | No |

Before the first frame, every effect channel is switched to direct mode: on a board `00` to the
number of headers (one more with a Polymo panel), on an ARGB controller `00` to `02`, on the
Terminal `00` to `04`. Each frame then sends the lit channels in the order above (the board's
LEDs first, the Terminal's logo last). Channels never lit stay dark. An output turned off is sent
dark. After a restart the controller shows its stored effect again.

## Not driven

ASUS boards with an ENE controller on SMBus: see `ene-ram.md`.

## Tier

Caution (`../safety.md` rule 13): every effect channel is switched to direct mode (volatile) before
the first frame.
