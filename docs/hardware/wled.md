# WLED (network lights)

Colours are streamed over WLED's UDP realtime interface. Only the packet below is sent.

## Packet

DNRGB, to UDP port 21324 (WLED's default; the port is set in WLED's own settings):

| Byte | Value |
|---|---|
| 0 | `4` (DNRGB) |
| 1 | `2`: seconds WLED keeps the colours after the last packet |
| 2, 3 | index of the first LED in the packet, high byte first |
| 4 on | red, green, blue of each LED, up to 489 LEDs per packet |

A frame longer than 489 LEDs is sent as several packets, each with its start index. At most 1500
LEDs are streamed to one device.

## Storage

| What | Storage |
|---|---|
| Realtime colours | Volatile: shown until 2 s after the last packet, then WLED goes back to its own lighting |

WLED's HTTP and JSON interfaces are never used, so no setting, preset or saved state changes. WLED
applies its own brightness and gamma settings to the streamed colours.

## Tier

Normal (`../safety.md` rule 13): realtime colour packets only; nothing is saved.
