# Thermaltake accessories and fan controllers (USB)

## Argent accessories

Driven from `data/protocols/thermaltake-argent.toml`: the Argent MP1 mat, E1 and HS1 headphone
stands and the mouse bungee. HID interface 1.

| Command | Bytes | What it does | Storage |
|---|---|---|---|
| Start | Output reports `41 03` and `12 22` of 64 bytes | Hands the lighting to the host | Volatile |
| Colour | Output report of 65 bytes, report ID 0: `C0 01`, the number of LEDs in the report, `00`, then up to 15 LEDs as their ID and colour; 1 ms apart | Colour of each LED | Volatile |

No effect, profile or save command is sent.

## Riing, Riing Quad and LEDBOX fan controllers

Lighting only, risk 4 and off until the user accepts it (`../safety.md` rule 12). Five channels
whose LED counts the user sets.

| Controllers | File | Report | Colour command |
|---|---|---|---|
| Riing (`1FA5` to `1FB5`), up to 20 LEDs a channel | `thermaltake-riing.toml` | Output, 65 bytes | `32 52`, the channel (`01` to `05`), per-LED mode `18`, the colours (G, R, B) |
| Riing Quad and LEDBOX (`2260` to `2270`, `232B`), up to 60 LEDs a channel | `thermaltake-riing-quad.toml` | Output, 193 bytes | `32 52`, the channel, direct mode `24`, the colours (G, R, B) |

The start is `FE 33` (volatile). The answers to each report are not read. Fan speed (`32 51`) and
the speed read (`33 51`) are never sent; the controllers run their fans by themselves.

## Not driven

- Riing Trio controllers (`2135` to `2145`): each channel goes as a number of 19-LED reports that
  follows its LED count, which protocol files cannot express.
- DPSG power supplies (`../safety.md` rule 12).

## Tier

Argent accessories: Normal (`../safety.md` rule 13), volatile start and colour reports only. Fan
controllers: Caution (a volatile start before the colours), at risk 4 because they also run fans.
