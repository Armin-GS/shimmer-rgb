# Project structure

How the repository is organized, the dependency rule between layers, and where a new feature goes.

## Top level

| Folder | Holds |
|---|---|
| `crates/<layer>/<crate>` | Rust libraries, grouped by layer (below) |
| `apps/<app>` | Rust binaries; each one only wires libraries together |
| `ui/` | Presentation only, in Slint: `screens/`, `components/`, `theme/` (colours, spacing, fonts), `icons/`. No logic |
| `data/devices/` | Device database, one file per brand (generated, committed) |
| `data/protocols/` | Packet templates of one protocol each and the devices they drive; a device family that fits the template fields needs only a file here |
| `data/boards/` | Motherboard header layouts |
| `data/probed.toml` | Devices found by bus probing or on the network (no USB or PCI ID) |
| `effects/` | Example user effects: `waves`, `reactive` (sound, screen and games) and `leaky` (a leak test) |
| `packaging/` | Package identity for `rgbd.exe`, its manifest and resources, the PawnIO modules, the read-me shipped in the package |
| `tools/` | Developer scripts: toolchain (`env.ps1`, `env.sh`), `package.ps1`, `identity.ps1`, `build-effect.ps1`, `soak.ps1`, `sim.ps1` |
| `docs/` | Reference notes (`index.md`) |

## Layers

A crate may depend only on crates in its own layer or lower ones. Apps sit on top and may use
anything. The window talks to the daemon only through `interface/shimmer-api`.

| # | Layer | Crate | Owns |
|---|---|---|---|
| 0 | `foundation` | `shimmer-types` | Colours, geometry, units, IDs, errors |
| 0 | `foundation` | `shimmer-diag` | Allocation counting, private-memory readings, resource numbers |
| 0 | `foundation` | `shimmer-platform` | Windows wrappers: power and session events, app scan, named pipes, tray, file dialogs, autostart |
| 1 | `hardware` | `shimmer-transport` | HID transport (hidapi) and a recording mock |
| 1 | `hardware` | `shimmer-devices` | Device model, database, matching, protocol files (`protocols.rs`), drivers in `src/vendors/`, providers in `src/providers/` (WLED, OpenRGB SDK, Windows Dynamic Lighting) |
| 1 | `hardware` | `shimmer-safety` | Current and flash limiters |
| 2 | `render` | `shimmer-canvas` | Canvas, device transforms, LED sampling tables, layers and blending |
| 2 | `render` | `shimmer-effects` | Built-in effects (`lib.rs`), game effects (`games.rs`), user effects (`user.rs`) |
| 2 | `render` | `shimmer-effect-host` | WebAssembly sandbox: Wasmtime pool, memory and fuel caps, recycling |
| 3 | `inputs` | `shimmer-inputs` | Sound, screen, a picture sent over the network (`remote_picture.rs`), processor and graphics load, key presses, and the games: Counter-Strike 2 and Dota 2 (`game.rs`), League of Legends, Forza, Rocket League, Microsoft Flight Simulator (`flight.rs`) |
| 4 | `control` | `shimmer-config` | Settings, layouts, setup and schedule storage |
| 4 | `control` | `shimmer-scenes` | Scenes as layer stacks, blended per LED |
| 5 | `interface` | `shimmer-api` | Commands, events, the JSON-lines pipe codec, the daemon client |
| | `devtools` | `shimmer-sim` | Runs the app on a simulated PC and checks what comes out (`simulation.md`); other crates carry its hooks in `sim.rs` behind the feature `sim` |
| | `devtools` | `shimmer-simconnect` | A stand-in `SimConnect.dll` for the simulation: a simulated flight from the world file |
| | `apps` | `rgbd` | Daemon and tray: one worker per device controller, one for network devices, OpenRGB zones and Dynamic Lighting arrays; pipes; sleep and shutdown handling |
| | `apps` | `shimmer-ui` | The window: thin glue between `shimmer-api` and `ui/` |
| | `apps` | `shimmerctl` | Command-line control over the control pipe |

## Where a new feature goes

| Adding | Place |
|---|---|
| A device that fits an existing protocol | A `[[device]]` entry in its `data/protocols/` file |
| A new protocol that fits the template fields | A new file in `data/protocols/`, with a golden-byte test in `protocols.rs` and a note in `docs/hardware/` |
| A protocol that needs code (replies, addresses, checksums) | `shimmer-devices/src/vendors/<vendor>.rs` |
| A device ecosystem reached through another system | `shimmer-devices/src/providers/<name>.rs` |
| A safety limit | `shimmer-safety`, never inside a driver or effect |
| A built-in effect | `shimmer-effects` |
| An example user effect | `effects/<effect>/` (`effects-sdk.md`) |
| An input source or game | `shimmer-inputs`, with its simulated source in its `sim.rs` |
| A setting | `shimmer-config`, a command in `shimmer-api`, a row in `ui/screens/settings.slint` |
| A page | `ui/screens/`, commands in `shimmer-api`, wiring in `apps/shimmer-ui` |
| A theme or restyle | `ui/theme/` |
| A command-line action | `apps/shimmerctl` |
