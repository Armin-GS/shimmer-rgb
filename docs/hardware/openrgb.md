# OpenRGB (lights through its SDK server)

While OpenRGB runs, Shimmer RGB opens no device itself and lights every device OpenRGB drives
through OpenRGB's SDK server on this PC (TCP port 6742). The probe tools refuse to run beside
OpenRGB.

Shimmer RGB looks for OpenRGB every 5 s. When OpenRGB starts, Shimmer RGB lets go of its devices
without writing to them and connects to the SDK server (started on OpenRGB's SDK Server tab), trying
every 5 s until it answers. When OpenRGB quits, Shimmer RGB opens the devices again.

The other apps on the conflict list (SignalRGB, Armoury Crate, G-Helper, iCUE, NZXT CAM, MSI
Center's Mystic Light service, MSI Dragon Center, Alienware Command Center, AlienFX tools) make
Shimmer RGB let go of its devices the same way until they quit. Shimmer RGB does not start while one
runs.

## Packets

Every packet starts with a 16-byte header: `ORGB`, then the device index, the packet id and the
payload size, each a 32-bit little-endian integer. Shimmer RGB asks for protocol version 4 and reads
the version the server answers (a server that does not answer is version 0).

| Id | Packet | Payload Shimmer RGB sends | Reply read |
|---|---|---|---|
| 40 | Protocol version | its version, 4 | the server's version |
| 50 | Client name | `Shimmer RGB` and a zero | none |
| 0 | Device count | none | the count |
| 1 | Device data | the agreed version (none at version 0) | name and zones; later fields are not read |
| 1100 | Set custom mode | none | none |
| 1051 | Zone colours | payload size (all of it), zone index, LED count (16 bits), then red, green, blue and a zero for each LED | none |

The server sends packet 100 (device list changed, no payload) on its own; Shimmer RGB then reads the
device list again.

The packet builder refuses any id outside the table. Never sent: update mode (1101), save mode
(1102), resize zone (1000), and segment, profile, settings or plugin packets.

## Storage

| What | Storage |
|---|---|
| Set custom mode | Switches the device to its direct (or nearest custom) mode; sent once per device before its first colours |
| Zone colours | Shown until the next colours; Shimmer RGB sends a zone its colours when they change (at most at its frame rate), and black to every zone it lit when the PC sleeps, OpenRGB stops owning the devices, or Shimmer RGB quits |

## Zones

Each zone with LEDs is an output keyed by device name and zone name (a second device of the same
name is `<name> #2`). A zone with an LED count of 0 is left out until its size is set in OpenRGB. A
zone is sent exactly as many colours as OpenRGB reports LEDs.

## Tier

Caution (`../safety.md` rule 13): "Set custom mode" goes to each device once before its first
colours; the device's driver and safeguards are OpenRGB's.
