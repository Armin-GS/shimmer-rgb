# Keyboards, mice and accessories of smaller brands (USB)

Driven from the files named below in `data/protocols/`, which list the exact bytes. Every command is
volatile unless a row says otherwise. No effect, profile, DPI, polling-rate or save command is sent.

| Brand and devices | File | Reports | Each frame |
|---|---|---|---|
| Wooting 60HE, Two HE | `wooting.toml` | Start: feature `D0 DA 21` (8 bytes); frame: output, 65 bytes, interface 2 | One buffer of 16-bit colours (5 bits red, 6 green, 5 blue, low byte first) at each key's place, in four reports |
| Fnatic STREAK, miniSTREAK (and Speed) | `fnatic-streak.toml`, `fnatic-ministreak.toml` | Output, 65 bytes, interface 1 | One buffer of 144 places (`FF FF FF` where no key is), cut in reports of 19 places with the buffer offset |
| Fnatic STREAK60 | `fnatic-streak60.toml` | Output, 65 bytes, interface 1 | Ten zones in one report, the last zone's blue in a second |
| SpeedLink ORIOS mouse, mousepad | `speedlink-orios-mouse.toml`, `-mat.toml` | Output report `04`, 64 bytes, interface 1 | `04 01 00 01`, the colour report, `04 02 00 02` |
| SpeedLink ORIOS keyboard | `speedlink-orios-keyboard.toml` | Output report `04`, 64 bytes, interface 1 | One buffer in seven reports of 56 bytes |
| Gigabyte Aorus ATC800 (lighting controller) | `gigabyte-aorus-atc800.toml` | Feature, 9 bytes, interface 0, usage page `FF01`; with writing to the device on: static mode (`C9`) and the temperature indicator off (`BE`), storage not documented | The logo colour (`BC`), then the ring two LEDs per report (`B0` to `B3`) |
| SRGBmods LC v1, LC v2, Pico LC, Wifi LC (WLED, Nanoleaf) | `srgbmods-*.toml` | Output, 65 bytes (513 on the LC v2); hubs whose channels the user sets up (1, 2 or 4) | Per lit channel, reports of 20 LEDs (169 on the LC v2): the report number from 1, the reports in the channel, the channel; 75 ms after each Nanoleaf frame |
| Vertagear RGB LED upgrade kits | `vertagear-led-kits.toml` | Output, 64 bytes; two channels of up to 40 LEDs | Per lit channel, reports of 20 LEDs (`22`, `10` plus the report number, the channel bit), then `22 A0` and the channel bit |
| LG UltraGear 27GN950, 38GL950G | `lg-ultragear.toml` | Output, 65 bytes; with writing to the device on: video sync mode (`53 43 CA`), a monitor setting whose storage is not documented | One command in three reports: `53 43 C1 02 91 00`, 48 colours (no channel below 1), the XOR of the command's bytes, `45 44` |
| Alienware AW3423DW, AW3821DW | `alienware-monitors.toml` | Output, 65 bytes, usage page `FF00` | One report per LED: its ID and colour |
| Alienware 15 R3 | `alienware-15-r3.toml` | Output report `02`, 12 bytes | `02 07 04`; per zone its mask and colour, then `02 04`; then `02 05` |
| Alienware lighting controller (AW-ELC): Aurora R12, R15, R16, ACT1250 desktops; m-, x- and Dell G-series laptops (the user picks the model; until then the map with the fewest lights) | `alienware-elc.toml` | Output, 34 bytes; the status input report is read before each frame until the controller is no longer busy | `03 21 00 04 FF FF`, `03 21 00 01 FF FF`; per light `03 27`, its colour, `00 01` and its ID; then `03 21 00 03 FF FF` (played, not saved). Power button and status lights left out. Risky: shown with a warning, off until accepted |
| Alienware and Dell laptop per-key keyboards | `alienware-laptop-keyboards.toml` | Feature report `CC`, 64 bytes, usage `CC`; driven only when that report reads back 64 bytes | `CC 94`; per 15 keys `CC 8C 02 00` and each key's ID and colour; then `CC 8C 13`, `CC 8B 01 FF` |
| Alienware AW610M | `alienware-aw610m.toml` | Output, 65 bytes | Per light `40 10 0C 00 01`, full brightness, its ID and colour |
| Alienware AW410K, AW510K | `alienware-aw410k-aw510k.toml` | Feature, then output, 65 bytes, interface 2, usage page `FF00` | Feature `0E`, the key count, `00 01`, then 10 ms; output reports `0E 01 00` and the report number from 1, four keys each: ID, `81 00 A5 00 0A`, colour, `00 00 00 00 01 00`. No mode or effect command. Risky: shown with a warning, off until accepted |
| Sony DualShock 4 | `sony-dualshock-4.toml` | Output report `05`, 32 bytes | Light bar colour, rumble off |
| Sony DualSense, DualSense Edge (USB) | `sony-dualsense.toml` | Output report `02`, 48 bytes | Light bar colour; microphone and player lights off, rumble and triggers off |
| Royal Kludge RK61, RK84 | `royal-kludge-rk61.toml`, `-rk84.toml` | Feature report `0A`, 65 bytes, interface 1 | One buffer in five reports, then `0A 07 06` and `0A 07 07` |
| Anne Pro 2 | `anne-pro-2.toml` | Output, 65 bytes, interface 1 | One buffer in four reports of 51 bytes and an apply report; 51 ms apart |
| XPG Summoner | `xpg-summoner.toml` | Feature report `07`, 265 bytes, interface 2 | Two reports of 64 places, four bytes each |
| Rama Works M65-B | `rama-m65b.toml` | Output, 64 bytes, usage page `FF60` | Nine LEDs per report with the first LED's index, then `07 42` |
| Patriot Viper V380 | `patriot-v380.toml` | Output report `FF`, 16 bytes, interface 3 | `FF 03 01 01 00 0A 00`, then the colour |
| Lenovo Legion 5 Pro | `lenovo-legion-5-pro.toml` | Feature report `CC`, 33 bytes, usage page `FF89` | Four zones in one report |
| Creative Sound BlasterX Katana | `creative-katana.toml` | Output, 65 bytes, interface 4 | Seven LEDs in one report |
| Fantech MAXFIT61 | `fantech-maxfit61.toml` | Output report `01`, 64 bytes, interface 2 | One buffer in eight reports, then two closing reports |
| Deepcool keyboard (tenkeyless) | `deepcool-keyboard.toml` | Output report `01`, 64 bytes, interface 2 | One buffer of 464 bytes in eight reports |
| EVGA X15, X17 | `evga-x15.toml`, `evga-x17.toml` | Feature report `07`, 40 bytes, interface 1 | Per zone `07 EA`, the zone, `02`, four LEDs as `FF` and colour; then `07 EA`, the zone, `01 01 01 01 01` |
| EVGA Z15, Z20 (ANSI and ISO) | `evga-z15*.toml`, `evga-z20*.toml` | Feature report `06`, 792 bytes, interface 1 | `06 EA 02 01 00 00 00 02`, four bytes per key place: `FF` and the colour |
| NZXT Function, Function TKL, Function MiniTKL | `nzxt-function*.toml` | Output report `43`, interface 1 | Start `43 81 00 84`, `43 81 00 86`; four reports with each zone's colour |
| NZXT Lift | `nzxt-lift.toml` | Output report `43`, interface 0 | Start as the Function; `43 97 00 10 01 3F` and the colour |
| MSI GS63 | `msi-gs63.toml` | Feature report `01`, 8 bytes | `02 40`, the zone, its colour, `EC`; seven zones |

The Fantech MAXFIT61, MK870TKL and K24 share one product ID, as do the Deepcool tenkeyless and
68 per cent boards and six MSI MAG monitors (`msi-monitor*.toml`: feature report `71` of 78 bytes
or `72` of 168, filler, then each LED's colour). Each model has its own file, picked as the
device's Model; the defaults are the MAXFIT61, the tenkeyless board and the MAG274QRF-QD.

## Not driven

- Wooting One: its colours pass through a gamma table and each report carries a CRC-16.
- Aqua Computer Farbwerk 360 and Nano: their colours go as USB bulk transfers, not HID reports.
- Gigabyte Aorus Liquid Cooler 360: its lighting shares the pump's controller (`../safety.md`
  rule 12).

## Tier

Normal (`../safety.md` rule 13), volatile start and colour reports only, except AW-ELC, AW410K and
AW510K: Risky.
