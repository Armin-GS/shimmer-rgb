# Simulation

A simulated build runs the whole program, the background program and the window, on a made-up PC:
its devices, games, sound, screen and sleep come from a file, and every report a device would get is
written to a log. It tests the app without touching a device, and it is how a device nobody at hand
owns can be tried.

It is the same code with the Cargo feature `sim`, built into `target/sim`. Nothing is copied, so a
change to the app is in the simulation at its next build. A release build with the feature does
not compile, and packages never use it.

## Running it

| Command | Does |
|---|---|
| `tools\sim.ps1` | Builds, then runs every check |
| `tools\sim.ps1 smoke` | One check |
| `tools\sim.ps1 play` | Opens the window over a few simulated devices, to try things by hand |
| `tools\sim.ps1 serve` | Keeps a simulated PC running with the window off screen; `target\sim\debug\shimmer-sim.exe ui <order>` drives it from another shell (`shimmer-sim.exe serve again` starts once more on the last run's settings) |

It runs beside the real program: its pipes, ports, settings and files are its own. Each check's
folder stays in `target/sim/debug/runs/<check>` until it runs again.

## What it shows, and what it cannot

| Shown | Not shown |
|---|---|
| Which reports go out, when, and to which device | Whether the device data itself is right: a simulated device is made from that data |
| What the app does when a device refuses, stalls, answers wrongly or is unplugged | How the colours look, flicker, and what firmware does after a restart or a replug |
| The window: every page, button and key, with pictures | Scaling between displays, the graphics-card renderer |
| WLED, OpenRGB's server, and the data games send | The games themselves |
| Sleep, wake, the display going off, the tray menu, hotkeys | Windows sending these |

Simulated nowhere: RAM, Windows Dynamic Lighting arrays and the ACPI keyboard of ASUS laptops. Those
find nothing.

## The world file

`world.json` in the folder named by `SHIMMER_SIM` (default `sim-data` beside the program) is the PC.
A change is picked up within about 20 ms.

| Key | Holds |
|---|---|
| `devices` | HID collections: `vid`, `pid`, `interface`, `usage_page`, `usage`, `maker`, `product`, `reports`, `answers`, `fault`, `slow_ms` (`shimmer-transport/src/sim.rs`) |
| `apps`, `windows`, `front`, `idle`, `locked` | Programs running, those with a window, the one in front, seconds without input, whether the PC is locked |
| `full_screen`, `battery`, `call` | Whether a program fills the screen, the PC runs on its battery, the microphone or camera is in use |
| `displays` | The names of the displays in use |
| `board`, `product` | Motherboard and system names |
| `dynamic_lighting` | Devices Windows lights itself, as `VID_xxxx&PID_xxxx` |
| `sound` | Loudness, bass, middle and treble, 0 to 1 |
| `screen` | Colours of the screen's columns, left to right |
| `film_bars` | Black rows of the 27 on the screen, above and below |
| `clock` | Seconds since Monday 0:00, in place of the PC's clock |
| `date`, `zone` | The day of the year and the minutes local time is ahead of UTC, and the time zone's key, for the sun's times |
| `file` | What a file dialog answers |
| `releases` | The releases on GitHub, as its API lists them |
| `network` | Where the search for lights on the network asks, by way: `mdns`, `govee`, `lifx`, `wiz`, `kasa` (`lights::Wled::findable`, `smart::Lights`) |
| `taskbar` | `false` while the taskbar takes no icon (as just after sign-in); each try is a line of `tray.log` |
| `events` | Things that happen, added at the end: `sleep`, `wake`, `display 0`, `display 1`, `shutdown`, `quit`, `menu`, `click` (on the tray icon), `notice` (a click on the last notification), `item <id>`, `hotkey <place>`, `key <across> <down>` |
| `record` | `false` stops the report logs, for long runs |
| `flight` | Flight Simulator running, as the values the app asks it for in their order: the navigation, beacon, strobe and landing lights, stall and overspeed warnings, on the ground, autopilot (0 or 1), gear down and throttle (0 to 1), airspeed in knots; read by the stand-in `SimConnect.dll` (`shimmer-simconnect`) beside the program. Steam lists the game when `Steam/steamapps/appmanifest_2537590.acf` is in the folder; `flight_paused` `true` pauses it, `sdk` `false` takes the library away, `flight.log` lists each connection |

What the app would do to the PC is written to files in the same folder: `sent/` (reports, one
file per collection), `links.log`, `clipboard.log`, `alerts.log`, `elevated.log`, `menu.log`,
`dialogs.log` and `settings/`.

## The window without a screen

With `SHIMMER_SIM_HEADLESS` set the window draws off screen and takes orders on a local port:
list what is on show, move, click, scroll, type, change size, save a picture
(`apps/shimmer-ui/src/sim.rs`). `shimmer-sim` uses it to press buttons by their names.

## Adding a check

A function in `crates/devtools/shimmer-sim/src/main.rs` and a line in its `CHECKS`: it gets an empty
PC, plugs in devices, starts the programs and looks at what comes out.
