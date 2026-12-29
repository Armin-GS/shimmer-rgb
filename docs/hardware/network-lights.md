# Lights on the network

Lights that are neither on USB nor WLED (`wled.md`): Shimmer RGB talks to each over the local network
the way its maker's own app or published interface does. Every command it may send is listed here.
Drivers are in `crates/hardware/shimmer-devices/src/smart/`.

## Finding them

Only when the user presses "Find my lights" or adds a network device, for two seconds:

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
| Govee, per segment | `razer` frames (BB, length, B0, 1, count, colours, exclusive or) in Base64 | UDP 4003 | 20 a second | `turn` on and streaming on; streaming off afterwards, which brings its own scene back |
| Govee, one colour | `colorwc`, `turn` | UDP 4003 | 10 a second | turned off afterwards, as it tells its earlier state only to port 4002 |
| Nanoleaf | external control, version 2 (version 1 on NL22) | HTTP 16021 to switch, UDP 60222 for colours | 10 a second | the effect, colour or white chosen before is selected again |
| Philips Hue | `xy`, `bri`, `on` of one lamp at a time | HTTPS to the bridge | 10 a second for all lamps together | each lamp's state read at the start is set again |
| LIFX | `SetColor`, or `SetExtendedColorZones` on a strip or beam | UDP 56700 | 16 a second | colours and power read at the start are set again |
| WiZ | `setPilot` | UDP 38899 | 10 a second | the scene, white or colour read at the start is set again |
| Elgato | `/elgato/lights`: colour on a strip, brightness and white on a key light | HTTP 9123 | 5 a second | the state read at the start is set again |
| TP-Link Kasa | `transition_light_state`, `set_light_state` on a strip | TCP 9999 | 4 a second | the state read at the start is set again |

A Govee light's segment is the smallest part that takes a colour of its own (six LEDs on the H6167,
which has 12): the LEDs of one share a driver chip. Given fewer colours than segments, the light
fills those between with the mean of their neighbours; a frame with more is ignored.

A light with one colour shows the mean of the canvas under it. While nothing changes nothing is sent
but the check below.

## Keeping hold of a light

A light's own app, a schedule kept in the light or a power cut can take it over. Every five seconds,
whatever is shown, each light is checked and its colours are sent again:

| Light | Check |
|---|---|
| Govee, per segment | streaming asked for again, and the frame repeated twice; it tells its state only to port 4002, which the PC does not keep open |
| Nanoleaf | `state/on` and `effects/select` read; external control again after an effect of its own or a power cut |
| Philips Hue, WiZ, Elgato, TP-Link Kasa | its state read; while it is switched off elsewhere, colours that stand still are not sent |
| LIFX, Govee with one colour | the colour sent again, which does not switch the light on |

A light its own app switched off is not switched on by the check; it is taken back once it is on.
WLED needs none: its stream of frames holds it.

Kasa and Tapo lights that ask for the owner's account are not driven. Hue's faster entertainment
stream is not used.

## Keys

Nanoleaf and Hue give a key after a button on them was pressed. It is kept in `network-keys.toml` in
the settings folder, apart from the setup: exports and reports do not carry it, and removing the
light deletes it.

## Storage

All commands above change what the light shows now; none writes a scene, schedule or setting. Some
makers' lights keep their last state for the next time they are switched on.

## Tier

Untested on real lights until a user confirms them: the Devices page marks them "needs testing".
Confirmed so far: the search, the segment frames and their limit on a Govee H6167.
