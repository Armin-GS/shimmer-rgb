# ASUS ROG keyboards, headsets, mats, stands, monitor and coolers (USB)

Driven from `data/protocols/asus-keyboards*.toml`, `asus-claymore*.toml`, `asus-balteus.toml`,
`asus-throne.toml`, `asus-headsets*.toml`, `asus-delta-s.toml`, `asus-pg43uq.toml` and
`asus-coolers.toml`. Other ASUS notes: `asus-rog-mouse.md` (mice and the mouse dock),
`asus-aura-usb.md` (motherboards and ARGB controllers), `asus-laptops.md`.

## Commands

| Command | Bytes | Devices | What it does | Storage |
|---|---|---|---|---|
| `C0 81` | Output report `00` (65 bytes): `C0 81`, the number of places not yet sent (one less on the Strix Flare II), `00`, then 15 places of key ID and colour; places past the keys carry ID `FF` | Falchion, Strix Flare, Strix Flare II and Animate, Azoth, Strix Scope, Scope RX, Scope TKL, Scope RX TKL Deluxe, Scope TKL Electro Punk, Scope NX TKL Moonlight White | Colour of each key | Volatile |
| `41 02`, `C0 81` | Output report `00` (65 bytes): `41 02` once at start (Claymore); then per frame eight reports of `C0 81`, `0F` (Claymore) or a count from `90` down by `0F` (Claymore II), `00`, then 15 places of key ID and colour; places past the keys are `FF FF FF FF` | Claymore, Claymore II, each with the numpad on the right or on the left (a model of its own: the key IDs and places differ) | Colour of each key | Volatile |
| `C0 81` | Output report `EE` (65 bytes): `C0 81 00 00`, then 15 LEDs as `00` and the colour | Balteus, Balteus Qi | Colour of every LED | Volatile |
| `C0 81` | Output report `00` (65 bytes): `C0 81`, the report's number, `00`, then 15 (then 3) LEDs as `00` and the colour | Throne, Throne Qi | Colour of every LED | Volatile |
| `02 A1 80` | Feature report `03` (8 bytes): `20 01`, `30 01`, `A0 01`, then `00` with red, `01` with blue, `02` with green | PG43UQ | Colour of the light | Volatile |
| `51 2C` | Output report `00` (65 bytes) on usage page `FF00`: `51 2C 00 00 1E 64 00 00 02` and the colour (static mode, normal speed, full brightness); no colour channel below 1 (black asks for random colours) | Azoth Extreme, Extreme SE, X; Falchion RX, Ace, Ace HFX, Ace 75 HE; Strix Scope II, II RX, II 96, II 96 RX, RX TKL wireless, RX EVA, RX EVA-02; TUF Gaming K1, K3, K3 Gen II and Miku editions; TX 98 | Colour of the whole keyboard | Volatile |
| `51 2C` through the ROG Omni receiver | Output report `02` (64 bytes) on the receiver's usage page `FF00`, the same bytes as above. The receiver names its paired keyboard: output report `01 A0 00 00` on its usage page `FF02`, then from byte 5 one product ID per 4 bytes (`1A85` Azoth, `1B42` Azoth Extreme, `1CF1` Azoth Extreme SE, `1AB0` Strix Scope II 96, `1B7A` Strix Scope II 96 RX, `1B06` Falchion RX Low Profile), read once while the receiver stays plugged in | Keyboards paired to the receiver | Colour of the whole keyboard | Volatile |
| `51 28` | Output report `CC` on usage page `FF00` (`FF53` on the Cetra RGB): `51 28 00 00 01` (static), then `64` (Delta II, Delta II KJP, Pelta), `01` (Cetra SpeedNova), or `00 04 00 00` (Clavis), `00 00 FF 00` (Cetra RGB), then the colour | Headsets and the Clavis | Colour of the light | Volatile |
| `60 10`, `80 00`, `60 20` | Output report `CC` (64 bytes) on usage page `FF00`: once at start `60 10 00 00 00` (pause the LED bus), then for each earcup controller (`CC`, `CE`) `80 00`, the controller, `00 01`, register `00` = `80 20`, `01` = `01`, `00` = `80 2F`, `01` = `01`; each frame `60 20 00 00` and 16 LEDs as red, blue, green | Delta S | Direct mode, then the colour of each LED | Volatile |
| `3B`, `40` | Output report `EC` (65 bytes): `3B 00 FF` (Strix LC) or `3B 00 E3 FF` (Ryujin I) once at start; then `40`, the channel (`00`, or `80` with apply on the Ryujin I), `00`, the count, the colours | Strix LC, Ryujin I | Direct mode, then the colour of each LED | Volatile |

Nothing else is sent: no effect, profile, brightness, pump, fan or save command (the keyboards'
and headsets' `50 55`).

## Tier

Normal (`../safety.md` rule 13): colour reports, and the coolers' volatile direct-mode switch.
