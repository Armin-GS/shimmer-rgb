# Corsair lighting hubs (Lighting Node family) and the Zalman Z-Sync

Driver: `crates/hardware/shimmer-devices/src/vendors/corsair.rs`. Vendor `1B1C`, and `1C57` for
the Zalman Z-Sync, which uses the same commands. Every command is a 65-byte output report
(report ID 0) followed by a read of the hub's 17-byte reply; the driver refuses any report not
listed here as allowed.

## Devices

| Product ID | What it is | ARGB channels |
|---|---|---|
| `0C0B` | Lighting Node Pro | 2 |
| `0C10` | Commander Pro (lighting side only) | 2 |
| `0C1A` | Lighting Node Core | 1 |
| `0C1E` | LS100 Lighting Kit | 2 (up to 138 LEDs each) |
| `0C23` | LT100 | 1 (up to 108 LEDs) |
| `1D00` | Obsidian 1000D case | 2 |
| `1D04` | Spec-Omega RGB case | the case (30 LEDs, channel 0), then one ARGB channel (channel 1) |
| `7ED0` (vendor `1C57`) | Zalman Z-Sync | 8 (up to 24 LEDs each: 192 in total) |

Each ARGB channel is an output that starts empty; it takes up to 204 LEDs unless noted above.
When a Lighting Node Pro is opened, its firmware request (`02`) is sent once. Nothing else is
read from the hub apart from each command's reply.

Each command and its reply hold the system mutex `Global\CorsairLinkReadWriteGuardMutex`, shared
with other apps that use these hubs; the wait for it is at most 500 ms.

## Commands

| Command | Bytes after the report ID | What it does | Storage | Allowed |
|---|---|---|---|---|
| Firmware request | `02` | The reply holds the firmware version | Read | Yes |
| Port state | `38`, channel, `02` | Puts the channel under software control | Volatile | Yes |
| Stream start | `34`, channel | Starts a channel's colours (LT100 and LS100, before every frame's colours) | Volatile | Yes |
| Colours | `32`, channel, first LED, count (up to 50), colour (0 red, 1 green, 2 blue), the values | Sets one colour plane of up to 50 LEDs | Volatile | Yes |
| Show | `33 FF` | Shows the colours sent; also keeps software control alive | Volatile | Yes |
| Hardware port state | `38`, channel, `01` | Gives the channel back to the hub's effects | Volatile | No |
| Effects, LED count, protocol, brightness, temperature, reset | `35`, `3A`, `3B`, `39`, `36`, `37` | The hub's own effects and their setup | Not documented | No |
| Every other command, including the Commander Pro's fan and sensor commands | | | | No (never fan commands) |

A frame sends, for each lit channel, its port state, the stream start (LT100 and LS100) and the
three colour planes per 50 LEDs (on the LT100 at half brightness), 1 ms between channels, and
then one show for all of them. While lit, a frame goes out at least every second: software control
times out after 5 s. After that or a restart, the hub shows its own effects again.

## Tier

Caution (`../safety.md` rule 13): each channel is put under software control (`38`, volatile, and
`34` on the LT100 and LS100) before its colours.
