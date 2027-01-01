# Corsair keyboards, mice, mats, stand and headsets (USB)

Driven from `data/protocols/corsair-*.toml`; each file lists its exact bytes. Vendor `1B1C`.
The lighting hubs are in `corsair-lighting-node.md`.

| Family | Devices | Start | Each frame |
|---|---|---|---|
| Older protocol (report `07`, `7F`) | K65 RGB, Lux and Rapidfire; K68; K70, Lux, Rapidfire (and Red), MKII, MKII Low Profile, MKII SE; K95 RGB; K95 Platinum; Strafe; Strafe MK2; MM800 Polaris; ST100; Sabre RGB and Optical; Scimitar, Pro and Elite; M65 Pro and Elite; Glaive and Glaive Pro; Dark Core and SE; Harpoon and Harpoon Pro; Nightsword; Ironclaw | `07 05 02` and `07 04 02` (software lighting), on keyboards the key modes (`07 40`), 50 ms apart on the mice | Colour planes in reports of 60 bytes (`7F`) and a commit, or each zone's colour (`07 22`, `07 AA`) |
| Newer protocol (report `08`, `09` through a receiver) | K55 Pro, K55 Pro XT, K57 (cable), K60 Pro, Low Profile and SE, K65 Mini, K70 TKL, Dark Core RGB Pro (cable and receiver), Dark Core RGB Pro SE (cable), Harpoon Wireless, Ironclaw Wireless, M55, Sabre Pro, Sabre RGB Pro Wireless, MM700 | Software control (`08 01 03 00 02`), brightness where the device takes it (`08 01 02 00 E8 03`), the lighting endpoint (`08 0D 00 01`) | The colours written to the lighting endpoint (`08 06`, then `08 07` for the rest) |
| Headsets | Void Pro and Void Elite (all IDs), Virtuoso (all IDs), Virtuoso SE, Virtuoso XT, HS80 (cable, USB and wireless receivers) | `C8 01` on the Void; software control on the Virtuoso | Each zone's colour |

No DPI, polling rate, profile, button mode, button assignment, hardware lighting, firmware query or
save command is sent, and no reply is read. After an HS80 on a receiver wakes, it can show its own
lighting until the app restarts it.

## Not driven

- K100, K70 Pro, K95 Platinum XT: their start reads the device's endpoints and properties and
  uses the replies.
- K55 RGB: its start mixes feature and output reports.
- Commander Core and Core XT: fan and pump controllers (`../safety.md` rule 12).
- Elite Capellix LCD, iCUE Nexus: screens.

## Tier

Normal (`../safety.md` rule 13): volatile start and colour reports only.
