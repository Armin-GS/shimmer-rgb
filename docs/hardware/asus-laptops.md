# ASUS laptops (built-in lighting)

Driver: `crates/hardware/shimmer-devices/src/vendors/asus_laptop.rs`. Anything not listed here is
never sent.

## Parts

The firmware's model name (SMBIOS system product and board) decides which parts exist:

| Part | Device | Models |
|---|---|---|
| Keyboard, lightbar, logo, rear strip | Aura collection of the keyboard device (`0B05`: `1A30`, `1854`, `1869`, `1866`, `19B6`, `1822`, `1837`, `184A`, `183D`, `8502`, `1807`, `17E0`, `1ABE`, `1B4C`, `1B6E`, `1B2C`, `8854`, `1CE7`, `1CE6`, `1BF2`, `1BF3`, `1CD7`, `1CD8`, `4B42`), feature report `5D` of 64 bytes | Every ROG and TUF laptop with a USB keyboard, and the ROG Ally (`RC7`) |
| Keyboard as a lamp array | the same device's lamp array collection (usage page `59`), driven directly | `G614`, `G615`, `G634`, `G635`, `G814`, `G815`, `G834`, `G835` and the Slash models |
| Slash bar, 7 segments (35 on `GA405`, `GU405`, `GU606`, `GX651`) | feature report `5E` of 128 bytes on `193B`, or `5D` of 128 bytes on the keyboard device | `GA403`, `GU605`, `GA605` and the 35-segment models |
| AniMe Matrix | feature report `5E` of 640 bytes on `193B` | `GA401` (1245 LEDs), `GA402` (1450), `GU604` (1711), `G615`, `G635`, `G815`, `G835` (810) |
| Rear light | output report `5D` on `18C6` | ROG Flow Z13 |
| XG Mobile light | feature report `5E` of 300 bytes on `1970`, `1A9A`, `1C28`, `1C29`, `1BC1` | Any laptop with the dock plugged in |
| TUF keyboard | ASUS's ACPI interface (`\\.\ATKACPI`, the ASUS System Control Interface driver) | `TUF`, `TX Gaming`, `TX Air` |

Nothing is sent to Vivobook, Zenbook, ProArt and ExpertBook keyboards, which the laptop sets itself.

## Keyboard kind

The keyboard answers a backlight query (output reports `5D B9`, `5D` "ASUS Tech.Inc.",
`5D 05 20 31 00 20`, then feature report `5D` read back): byte 9 is its kind (`02` four zones,
`03` per key, `04` or `00` one colour), byte 13 its parts (`01` logo, `02` lightbar, `80` rear
strip), byte 14 more parts (`10` one-zone red effect: a white keyboard, when the kind is
`02`, `03` or `04`). A Strix or Scar keyboard that reports no parts has a logo and lightbar. Then:

- Lamp array models with a lamp array: the lamp array.
- `GA503`, `GU502`, the Slash models without one, and white keyboards (`GA401`, `FX517Z`,
  `FX516P`, `X13`, `GZ301VIC`, `FA617N`, `FA617X`, `GA502IU`, `HN7306`, `H760`, `H740`,
  `M6500X`, or the `10` bit above): the static mode command.
- Otherwise by kind: per key, four zones, or one colour.

The lamp array is read once (feature report base+1: lamp count; for each lamp, base+2 with its
number sent, then base+3 read: its place in µm). Its report IDs start at `00` or `40`, whichever
answers.

## Commands

All keyboard commands are feature reports `5D` padded to the collection's length.

| Command | Bytes | What it does | Storage |
|---|---|---|---|
| Lamp array control | `5D C0 03 01` on the Aura collection; lamp array control report (base+6) `01`, then `00` | Takes the lamp array from the firmware's own effect, once at start | Volatile |
| Lamp colours | base+4: the count (up to 8), `01` on the frame's last report, 8 lamp numbers (2 bytes each), then 8 colours as R G B and intensity `FF` | Colour of each lamp | Volatile |
| Direct mode | `5D BC 00` (per key, and older four-zone Strix), `5D BC 01` (four zones, one colour), once at start, then 50 ms | Lets the keyboard take direct colours | Volatile |
| Per key | `5D BC 00 01 01 01`, the first of 167 buffer places, the count (16), `00`, the colours; then `5D BC 00 01 04 00 00 00 00` and places 167 to 177 (lightbar, logo, lid) | Colour of every key and zone LED | Volatile |
| Rear strip | `5D BC 00 01 05 00`, the first LED plus 1, the count (16), `00`, the colours (39 LEDs) | Colour of each rear LED | Volatile |
| Four zones | `5D BC 00 01 04 00 00 00 00`, zones 1 to 4, zone 1 twice, then the lightbar's six LEDs from the right (from the left on the `G513`) | Colour of each zone | Volatile |
| One colour | `5D BC 01 01 00 00 00 00 00 R G B` | Keyboard colour | Volatile |
| Static mode | `5D B3 00 00 R G B EB 00 00 R G B`, then `5D B5 00 00 00`, at most every 300 ms; black is sent as `01 01 01` (black asks for random colours); white keyboards take the brightness on red | Keyboard colour | Shown until the next; the apply command `5D B4` is never sent |
| Slash start | `5E` (or `5D`) "ASUS Tech.Inc.", `C2`, `D1 01 00 01`, `D8 02 00 01 00` (lighting on), `D2 02 01 08 AC`, `D3 03 01 08 AC FF FF 01 05 FF FF`, `D4 00 00 01 AC`, once at start | Wakes the bar and selects its custom pattern | Not documented; sent once, never in the frame loop |
| Slash segments | `D3 00 00`, the segment count, one brightness byte a segment | Brightness of each segment | Volatile |
| Slash on battery | `D8 01 00 01`, then `00` (lit) or `80` (dark on battery) | Whether the bar lights on battery power | Kept by the bar; sent once when the user changes it |
| Slash lid closed | `D8 00 00 02 A5`, then `00` (lit) or `80` (dark with the lid closed) | Whether the bar lights with the lid closed | Kept by the bar; sent once when the user changes it |
| Slash dimming | `D5 00 00 03`, then `00` (on) or `80` (off) and the battery level in percent (`FF`: always); when the switch changes, the record `A8` is read (`D2 02 01 08 A8`, then a feature read) and written back as `D3 03` with byte 8 set to `01` (on) or `00` (off), unless it is empty, and the custom pattern is selected again (the last three start packets) | Dims the bar below the battery level | Kept by the bar; sent once when the user changes it |
| Matrix start | `5E` "ASUS Tech.Inc.", `C3 01 00` (display on), `C0 04 03` (full brightness), `C4 01 80` (built-in animation off), once at start | Lets the matrix show frames | Volatile |
| Matrix frame | `5E C0 02`, the first LED plus 1 and the count (2 bytes each), one brightness byte an LED, a report per page; then `C0 03` | Brightness of every LED | Volatile |
| Rear light | output reports `5D B3 00 00 R G B EB 00 00 R G B` and `5D B5 00 00 00`, at most every 300 ms | Light colour | As the static mode |
| XG Mobile | `5E` "ASUS Tech.Inc.", `5E E4 02` once at start; on a change `5E C5 50`, `5E BD 00 01` (on) or `5E C5 00`, `5E BD 00 00` (off) | Light on or off (lit above a quarter brightness) | Not documented; sent only when it changes |
| TUF keyboard | ACPI method DEVS on device `00100056` (then `0010005A` when the first is not there) with `B3 00 R G B 00`, at most every 300 ms | Keyboard colour | Volatile (`B3` sets; `B4`, which also saves, is never sent) |

The Slash bar, the matrix and white keyboards have white LEDs: each colour becomes one
brightness (0.299 red, 0.587 green, 0.114 blue). The XG Mobile light is only turned on or off.
None of these has colour calibration.

The Slash settings change only with "Allow changes" on (off by default). The controller does not
report its battery and lid settings, so the Devices page shows the values last sent from it.

Never sent: the backlight power settings (`5D BD`), the brightness level (`5A BA C5 C4`), the
apply command `5D B4`, the Slash and matrix save and built-in animation commands, and any other
ACPI device (fans, power and performance modes are never touched).

## Windows Dynamic Lighting

Shimmer RGB writes these keyboards' lamp arrays itself. With Dynamic Lighting on for the keyboard,
Windows lights it too; turn it off in Windows Settings, Personalization, Dynamic Lighting.

## Tier

Caution (`../safety.md` rule 13): volatile mode switches and setup before the colours.
