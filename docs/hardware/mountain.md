# Mountain keyboards and mouse (USB)

Driven from `data/protocols/mountain-*.toml`.

| Device | Reports | Start | Each frame | Storage |
|---|---|---|---|---|
| Everest Max | Output, 65 bytes, report ID 0, interface 3 | `14 00 00 00 01 06`; `14 2C 0A 00 FF 64` and `FF` to the end | One colour buffer, three bytes at each key's place (`FF FF FF` where no key is), sent as `14 2C 00 01`, the report number (`00` to `06`), `4B 00` and 19 places each, 5 ms after each and 5 ms more after the frame | Volatile |
| Macropad | Output, 65 bytes, report ID 0, interface 2 | `11`; `14 00 00 00 01 06` (a third setup report without its report ID byte is not sent) | One report: `14 2C 00 01 00 4B 00` and each key's colour | Volatile |
| Everest 60 | Feature, 65 bytes, report ID 0, interface 0 | `07 46 23 EA`; `16 46 23 EA 01 00 00 00 07`; `34 46 23 EA 64 C0` | `34 46 23 EA 64 C0`, then `35 46 23 EA`, the number of keys, `00 00 00` and up to 14 keys as ID and colour; a feature read after each report | Volatile |
| Makalu 67 | Feature report `A1`, 64 bytes, interface 1 | `A1 3C`, `01` at byte 16, `64` at byte 41 | `A1 3C`, `0F` at byte 16, eight colours from byte 17, `64` at byte 41 | Volatile |

No DPI, polling rate, debounce, angle snapping, lift-off distance, profile or save command is
sent. The Everest Max has a model for each side its numpad can sit on: left
(`mountain-everest-max.toml`, the default) and right (`mountain-everest-max-right.toml`).

## Tier

Normal (`../safety.md` rule 13): volatile start and colour reports only.
