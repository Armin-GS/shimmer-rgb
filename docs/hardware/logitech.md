# Logitech devices with fixed lighting reports (USB)

Driven from `data/protocols/logitech-*.toml`; each file lists its exact bytes. Vendor `046D`.
These devices take their lighting reports at fixed feature indices; no reply is read.

| Devices | Reports | Each frame |
|---|---|---|
| G410, G413, G512 SE, G513, G810 (both IDs), G Pro | Long reports `12` (64 bytes) on HID interface 1, usage `FF43:0604`; the commit as short report `11` (20 bytes) on usage `FF43:0602` | Keys as their ID and colour, up to 14 per report, then the commit |
| G910 (both IDs) | As above; the M key lights setup (`11 FF 09`) at start also goes to the short-report collection | As above |
| G815 | Short reports `11` (20 bytes), usage `FF43:0602` | Keys and zones, then the commit |
| G213 | Short reports `11` (20 bytes) | Five zones as their number and colour, 10 ms apart, then the commit |
| G560 | Short reports `11` (20 bytes) at feature index `04` | Four zones (two per speaker) as their number and colour, 15 ms apart; both speakers form one device |
| G600 | Feature report `F1`, 8 bytes, interface 1 | The colour, then `00 04` |
| G19 | Feature report `07`, 4 bytes, interface 1 | The colour (the screen is not written) |

No effect stored on the device, profile, key assignment or save command is sent.

## Not driven

- Mice and devices on the newer protocol, and the G633, G635, G733, G933 and G935: their feature
  indices are looked up on the device, and protocol files cannot use a reply in later reports.
- G402: it has no colour, only a brightness report.

## Tier

Normal (`../safety.md` rule 13): volatile start and colour reports only.
