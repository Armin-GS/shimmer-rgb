# ASRock Polychrome USB motherboards

Driver: `crates/hardware/shimmer-devices/src/vendors/asrock.rs`. Vendor `26CE`, product `01A2`.
Every report is a 65-byte output report (report ID 0); the driver refuses any report not listed
here as allowed. Replies are 64-byte input reports.

## Zones

The board reports eight zones, in this order: 12 V RGB headers 1 and 2, ARGB headers 1 and 2, the
chipset (PCH), the I/O cover, the board edge (PCB), and ARGB header 3 (on some boards the audio
area). Table 1, byte 4 of the reply, has bit n set for each zone n that is there; table 2, bytes 4
to 11, holds each zone's LED count, `1E` for a zone that is not there. Table 2 is read first, then
table 1. On the X570 Taichi Razer Edition (by the motherboard name in the firmware's SMBIOS table)
the zones are fixed instead: both 12 V headers, ARGB headers 1 and 2, 30 chipset, 7 I/O cover and 12
edge LEDs.

Outputs: the board's own LEDs (the 12 V headers, one LED each, then the chipset, I/O cover and edge
LEDs) with a fixed size, and each ARGB header, empty at first, with up to 80 LEDs. ARGB header 3
counts only when its table count is above `1E`. Colours go out as R G B.

## Commands

| Command | Bytes after the report ID | What it does | Storage | Allowed |
|---|---|---|---|---|
| Read table | `14 00`, table (`01` zones, `02` LED counts) | Answers with the table | Read | Yes |
| Colours, first part | `10 00 FF E3 00 00 2F 01`, then 54 colour bytes | Starts a frame of every zone's LEDs | Volatile | Yes |
| Colours, next parts | `10 00 FF E4`, then 57 colour bytes | Continues the frame (15 parts) | Volatile | Yes |
| Read zone | `11 00`, zone | Answers with the zone's effect | Read | No (not needed) |
| Zone effect | `10 00`, zone, effect, colour, speed | Sets one zone's own effect | Not documented | No |
| Write table | `15 00`, table, values | Changes the zone, LED count or colour-order table | Stored | No |
| Save | `12` | Saves the effects | Flash | No |

A frame holds, in order: the lit 12 V headers (3 bytes each), ARGB header 1 (240 bytes), ARGB
header 2 (240 bytes), the chipset, I/O cover and edge LEDs, then ARGB header 3 (240 bytes)
when the board has it; the rest of the 909 bytes are zero. Each frame goes out whole, so unlit zones
are dark while any output is on. After a restart the board shows its own effects again.

## Tier

Risky (`../safety.md` rule 13). These controllers can get stuck on a few colours. Only the zone
tables are read and only colour reports are sent, never an effect, mode or save. Each output starts
off until its warning is accepted.
