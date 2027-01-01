# ROCCAT mice, keyboards, headsets, dock and mat (USB)

Driven from `data/protocols/roccat-*.toml`; each file lists its exact bytes. Vendor `1E7D`.

| Devices | Reports | Start | Each frame |
|---|---|---|---|
| Burst Core, Burst Pro, Kain 100, Kain 120, Kone Pro, Kone AIMO, Kone AIMO Remastered, Kone XP, Kova AIMO | Feature | `0E 06 01 01 00 FF` (software control) | `0D` with the report length and the colours (`0A 08` on the Kova); 1 ms rest |
| Kain 200 AIMO (cable) | Feature, 22 bytes, interface 2 | | `08 09 33 00`, two colours, the XOR of bytes 0 to 9 |
| Kone Pro Air (receiver and cable) | Output, 65 bytes | | `10 10 0B 00 09 64 64 64 06` and the colours; 5 ms rest |
| Burst Pro Air, Kone XP Air (receiver and cable) | Feature `06`, 30 bytes, with the device index | Lighting setup reports, 30 to 70 ms apart | `4D 06`, a length byte and the colours |
| Kone XP Air dock | Feature | Dock lighting setup (`02`, 39 bytes), `01 FF FF` | `03` and four colours, each followed by `FF` |
| Sense AIMO | Feature | `01 FF` | `03` and two colours, each followed by `FF` |
| Sense AIMO XXL | Feature; start on interface 0 (usage page `FF01`), colours on interface 3 (usage page `0001`, usage `0000`) | `01 FF` | `03` and two colours, each followed by `FF` |
| Elo 7.1 USB, Elo 7.1 Air, Syn Pro Air | Output | Setup reports 10 ms apart | The colour report |
| Vulcan Pro, Vulcan Pro TKL, Vulcan II Max, Vulcan II Mini, Pyro | Start: feature, interface 1 (usage page FF01); colours: output, 65 bytes, interface 3 (usage page FF00) | `0D` lighting setup, `0E 05 01` (software control), and on the Pyro, Pro TKL and II Max the key light layout (`11`) | `A1`, the report number and the key colours |
| Vulcan 100 AIMO, Vulcan 120 AIMO, Vulcan TKL | Start: feature, 3 bytes, interface 1 (usage page 000B); colours: output, 65 bytes, interface 3 (usage page 0001, usage 0000) | `15 00 01` (software control) | Seven reports: `A1 01 01 B4`, then 12 columns of 12 key places, each its reds, greens and blues |
| Magma, Magma Mini | Start: feature, 5 bytes, interface 1 (usage page FF01); colours: output, 65 bytes, interface 3 (usage page FF00) | `0E 05 01 00 00` (software control) | `A1 01 40`, the five reds, greens and blues |

No DPI, polling rate, profile, key assignment or save command is sent.

## Not driven

- Kain 200 AIMO through the receiver: its check byte is an arithmetic sum of the colours, which
  protocol files cannot express.
- Torch microphone: its frame derives bytes from the colours.

## Tier

Normal (`../safety.md` rule 13): volatile start and colour reports only.
