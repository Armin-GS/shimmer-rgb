# QMK keyboards (USB)

Driven from `data/protocols/qmk-*.toml`; each file lists its exact bytes. The keyboard needs QMK
firmware built with the lighting stream commands. Packets go only to the raw HID collection
(interface 1, usage page `FF60`, usage `0061`).

| Command | Meaning | Sent |
|---|---|---|
| `21`, `22`, `23`, `27`, `28` | QMK version, protocol version, model identifier, LED count, firmware type | No: no reply is read |
| `24` | Colours: first LED, count (up to 9), then 3 bytes per LED | Each frame |
| `25` | Stream mode on | At start |
| `26` | Back to the keyboard's own lighting | No: the app turns the keys dark when it lets go |

On other firmware the keys keep their own lighting; the app cannot tell, as it reads no reply.

| Brand | Models |
|---|---|
| Keychron | K2 Pro, K8 Pro, K8 TKL, K10 Pro, Q0, Q1 (ANSI and ISO), Q5, Q6 (ANSI and ISO), Q12, V1, V2, V3, V5, V6 |
| Glorious | GMMK 2 65% and 96% (ANSI and ISO), GMMK Pro (ANSI and ISO: one product ID, picked as the device's Model) |
| Others | Massdrop CTRL, KBDFans KBD67 V2, Feker IK75 |
| Any other QMK keyboard with an RGB matrix (518 models, `qmk-rgb-matrix.toml`) | Experimental: the same commands, one report per nine LEDs, with the keyboard's own LED count and places |

## Not driven

- QMK keyboards whose USB IDs another model shares, or that keep QMK's placeholder vendor ID
  `FEED`: the IDs do not identify the layout.
- Freja 65: its brightness depends on the sum of every colour in the frame.

## Tier

Normal (`../safety.md` rule 13): volatile start and colour reports only; nothing is saved to the
keyboard.
