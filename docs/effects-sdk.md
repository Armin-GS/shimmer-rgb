# Writing your own effects

Shimmer RGB runs effects you write as WebAssembly modules in a sandbox. An effect cannot reach
anything outside itself: it imports nothing, its memory is capped, and each frame has a budget of
instructions. An effect that fails, runs too long or fills its memory is started afresh with the
same settings, so a mistake in an effect never grows Shimmer RGB's own memory.

## What an effect is

A folder in the effects folder, `%APPDATA%\Shimmer RGB\effects`, holding two files:

- `effect.toml`: the effect's name and its settings.
- `effect.wasm`: the compiled module.

Effects are listed under Effects, "Your effects", whose first setting picks one. Shimmer RGB
checks the folder every two seconds and loads it again when an effect was added, changed or
removed, so a rebuilt effect shows up without a restart. Each can be used wherever a built-in effect can: alone, as a scene
layer, on a schedule or in an automatic rule. A folder that cannot be loaded shows a problem
message naming it.

A picture or GIF added under "Your effects" becomes such a folder too, with its frames inside a
small module that shows them in turn.

## The module

The module imports nothing and exports:

| Export | Type | What it does |
|---|---|---|
| `memory` | memory | The module's memory |
| `pixels` | `() -> i32` | Where the frame buffer starts in `memory`: 320 by 200 pixels, row by row from the top left, three bytes each (red, green, blue), 192,000 bytes |
| `frame` | `(t: f32)` | Draws the frame at `t` seconds into the frame buffer |
| `set` | `(index: i32, value: f32)` | Optional. Setting `index` (its place in `effect.toml`, from 0) changed to `value` |
| `inputs` | `() -> i32` | Optional. Where in `memory` Shimmer RGB writes the input block (5,048 bytes, below) before each frame |

`set` is called for each setting before the first frame and again whenever one changes. Numbers
and choices arrive as they are (a choice as the index of its option); colours arrive as
`0xRRGGBB`.

Limits: 16 MB of memory and 100 million instructions a frame (about 1,500 a pixel). At 60
frames a second, keep a frame well under a millisecond or two; `cargo run -p shimmer-effects
--example check_effects -- <folder>` shows how long yours takes. An effect that goes past either
limit draws dark for that frame and is started afresh with its settings; one that fills three
quarters of its memory is started afresh too. Either way a problem message names the effect the
first time it happens. `effects/leaky` keeps memory it never frees on purpose, to show this.

## Inputs

An effect that lists inputs in its `effect.toml` (`inputs = ["audio", "screen", "games"]`, any of
the three) gets them in its input block each frame; only the inputs some running effect lists
are started, so an effect that does not ask for the screen never has it captured. Inputs not
listed, or not running, read as zeros. Numbers are little-endian `f32`.

| Bytes | What |
|---|---|
| 0 to 79 | Sound, each 0 to 1: loudness, bass, mid, treble, then 16 bands from bass to treble |
| 80 to 1,159 | Five games of 54 numbers each (216 bytes), in this order: Counter-Strike 2, Dota 2, League of Legends, Forza, Rocket League |
| 1,160 to 5,047 | The screen as 48 by 27 cells, row by row from the top left, three bytes each (red, green, blue): the average colour under each cell |

Each game's numbers, in order: live (1 while a match or race runs), health, flashed, burning,
bomb planted, mana, stunned, night, revs, seconds to respawn, buyback ready, disabled, smoked,
hero level, ultimate ready, abilities ready (one bit each), items ready (one bit each), kills,
deaths, then five moments (hurt, healed, levelled up, kill, teleport) as times on Shimmer RGB's
own clock (a new value means it just happened), team, winner, respawn length, ability slots,
ultimate slot, items held (one bit each) and the teleport cooldown; then twelve cooldowns in
seconds (abilities 1 to 6, items 1 to 6), status (one bit each: silenced 1, hexed 2, disarmed
4, muted 8, magic immune 16, broken 32), armour, three bomb moments (planted, defused,
exploded), brake, throttle, gear (0 for reverse), the gear change moment, slip (0 to 1 past
the tyres' grip) and speed in metres a second.

Shares (health, mana, armour, revs, flashed, burning, brake, throttle) run 0 to 1, flags are 0
or 1, and health, mana and armour glide between the game's updates as the built-in effects show
them. Which numbers a game fills in depends on what it reports:

- Counter-Strike 2: health, armour, flashed, burning, smoked (in a smoke), bomb planted and its
  moments, kills this round, team and the round's winner while the round is over (1
  Counter-Terrorists, 2 Terrorists), hurt.
- Dota 2: everything from mana to the status; team and winner are 1 Radiant, 2 Dire.
- League of Legends: health, mana or energy, level, and the hurt, healed and levelled moments.
- Forza: revs, brake, throttle, gear and its moment, slip and speed.
- Rocket League: the boost as health, the team as mana (0 blue, 1 orange), a goal as flashed
  (fading from 1) with the scorer's team as burning, demolished as stunned, overtime as bomb
  planted and a win as night.

## effect.toml

```toml
name = "Waves"

[[setting]]
kind = "number"      # a slider from min to max
label = "Speed"
min = 0
max = 100
default = 40
unit = "%"

[[setting]]
kind = "choice"      # one of the options; the value is its index
label = "Direction"
options = ["Across", "Down"]
default = 0

[[setting]]
kind = "colour"      # a colour; the value is 0xRRGGBB
label = "Colour"
default = [34, 211, 238]
```

An effect has at most 7 number or choice settings and 16 colours.

## Writing one in Rust

`effects/waves` is a complete example without inputs; `effects/reactive` reads all three. Any
language that compiles to WebAssembly works the same way; in Rust:

1. Install the target once: `rustup target add wasm32-unknown-unknown`.
2. Make a library with `crate-type = ["cdylib"]`, and export `pixels`, `frame` and `set` with
   `#[unsafe(no_mangle)] pub extern "C"`.
3. Keep the frame buffer in a static of its own filled with zeros, so it adds nothing to the
   module file.
4. Build and install it: `tools\build-effect.ps1 effects\waves` builds the module and copies it
   with its `effect.toml` into the effects folder.
5. Check it: `cargo run -p shimmer-effects --example check_effects -- "%APPDATA%\Shimmer RGB\effects"`
   loads every effect as Shimmer RGB does and prints any problem.
6. Pick it under Effects, "Your effects".
