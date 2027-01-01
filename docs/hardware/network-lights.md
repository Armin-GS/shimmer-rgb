# Lights on the network

Network lights other than WLED (`wled.md`), driven over the local network. Only the commands listed
here are sent. Drivers: `crates/hardware/shimmer-devices/src/smart/`.

## Search

Runs for two seconds, only on "Find my lights" or when a network device is added:

| Question | Goes to | Finds |
|---|---|---|
| DNS service discovery for `_wled`, `_nanoleafapi`, `_hue`, `_elg` | multicast 224.0.0.251:5353 | WLED, Nanoleaf, Hue bridges, Elgato |
| `scan` | multicast 239.255.255.250:4001, answered to port 4002 of the PC, open for the search only | Govee |
| `GetService` | broadcast, port 56700 | LIFX |
| `getPilot` | broadcast, port 38899 | WiZ |
| `get_sysinfo` | broadcast, port 9999 | Kasa |

## What is sent

| Light | Colours | Way | At most | Before and after |
|---|---|---|---|---|
| Govee, per segment | `razer` frames (BB, length, B0, 1, count, colours, exclusive or) in Base64 | UDP 4003 | 20 a second | `turn` on and streaming on; streaming off afterwards, which restores its own scene |
| Govee, one colour | `colorwc`, `turn` | UDP 4003 | 10 a second | turned off afterwards: its earlier state is not read |
| Nanoleaf | external control, version 2 (version 1 on NL22) | HTTP 16021 to switch, UDP 60222 for colours | 10 a second | the effect, colour or white chosen before is selected again |
| Philips Hue | `xy`, `bri`, `on` of one lamp at a time | HTTPS to the bridge | 10 a second for all lamps together | each lamp's state read at the start is set again |
| LIFX | `SetColor`, or `SetExtendedColorZones` on a strip or beam | UDP 56700 | 16 a second | colours and power read at the start are set again |
| WiZ | `setPilot` | UDP 38899 | 10 a second | the scene, white or colour read at the start is set again |
| Elgato | `/elgato/lights`: colour on a strip, brightness and white on a key light | HTTP 9123 | 5 a second | the state read at the start is set again |
| TP-Link Kasa | `transition_light_state`, `set_light_state` on a strip | TCP 9999 | 4 a second | the state read at the start is set again |

A Govee segment is the smallest part that takes a colour of its own. Given fewer colours than
segments, the light fills those between with the mean of their neighbours; a frame with more is
ignored.

A light with one colour shows the mean of the canvas under it. Colours are sent when they change.

## Periodic check

Every five seconds each light is checked and its colours are sent again:

| Light | Check |
|---|---|
| Govee, per segment | streaming asked for again, and the frame repeated twice; its state is not read |
| Nanoleaf | `state/on` and `effects/select` read; external control again after an effect of its own or a power cut |
| Philips Hue, WiZ, Elgato, TP-Link Kasa | its state read; while it is off, unchanged colours are not sent |
| LIFX, Govee with one colour | the colour sent again, which does not switch the light on |

The check never switches a light on. WLED has no check.

Not driven: Kasa and Tapo lights that need an account, and Hue's entertainment stream.

## Keys

Nanoleaf and Hue give a key after their button is pressed. It is kept in `network-keys.toml` in the
settings folder, is left out of exports and reports, and is deleted with the light.

## Storage

All commands above change only what the light shows; none writes a scene, schedule or setting. Some
lights keep their last state for the next time they are switched on.

## Tier

Lights not confirmed on hardware are marked "needs testing" on the Devices page.
