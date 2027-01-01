<p align="center">
  <img src="ui/icons/shimmer.png" width="112" alt="Shimmer RGB icon">
</p>

<h1 align="center">Shimmer RGB</h1>

<p align="center">
  A lightweight RGB lighting controller for Windows that stays light after weeks of uptime.
</p>

<p align="center">
  <a href="https://github.com/Armin-GS/shimmer-rgb/actions/workflows/ci.yml"><img src="https://github.com/Armin-GS/shimmer-rgb/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/Armin-GS/shimmer-rgb/releases"><img src="https://img.shields.io/github/v/release/Armin-GS/shimmer-rgb?include_prereleases&sort=semver" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/licence-MIT-2ea44f" alt="MIT licence">
</p>

<p align="center">
  <a href="https://armin-gs.github.io/shimmer-rgb/">Website</a> ·
  <a href="#install">Install</a> ·
  <a href="docs/compatibility/README.md">Devices</a> ·
  <a href="docs/effects-sdk.md">Your own effects</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

![The Home page: what is lighting now and why, brightness, the scenes, the shuffle and the devices](docs/images/home.png)

## Why

- **Small.** The background program uses about 10 MB of memory and does not grow with uptime.
- **Isolated devices.** A device that stops answering is let go of on its own; every other device
  keeps its lighting.
- **Hardware first.** Untested devices start turned off, effects never write to a device's
  memory, and fans, pumps and firmware are never touched.
- **Private.** Open source under the MIT licence, with no account. Its only internet request is
  the list of Shimmer RGB releases, once a day, which you can turn off. It sends nothing about you
  or your devices.

## Features

| Feature | What it does |
|---|---|
| **One canvas** | Place, turn and stretch every device on a canvas, so an effect flows across all of them. |
| **Known parts** | Pick a fan, pump head or strip from about 300 known models and it takes that part's LED layout. Fans and pumps can read each LED's slice of the circle for smoother rings. |
| **TV and monitor backlights** | Set a backlight's zones on each side and drag their ends and borders into place: each zone copies the picture beside it and allows for the light its neighbours add. Four test colours matched by eye set its colours, balance and gamma. HDR displays keep their true colours, and black bars are left out. The picture comes from the PC's screen or from an LG TV running PicCap. |
| **33 effects** | Twelve react to sound, the screen, processor or graphics load, typing or a game. Each comes back with its last settings; a scene keeps its own. |
| **Games** | Counter-Strike 2, Dota 2, League of Legends, Forza, Rocket League and Microsoft Flight Simulator, from the data each game publishes for this purpose. Each game event has its own look. Game memory is never read. |
| **Pictures and GIFs** | Add your own; they play across the devices as on a screen. |
| **Scenes** | Stack effects as layers; a layer's opacity can follow the music or a load. Every change can be undone. |
| **Shuffle** | Chosen effects and scenes take turns, mixed or in order, every few minutes to once a day. |
| **Schedule and rules** | A weekly schedule that can follow sunrise and sunset, a timer that turns the lights off, and rules that switch the lighting when an app runs or fills the screen, when a display is connected, when you are in a call, step away or lock the PC, or when it runs on battery. |
| **Your own effects** | Write effects in Rust, or anything that compiles to WebAssembly. They run in a sandbox with a memory cap and are reloaded as you rebuild them. |
| **Control from anywhere** | A tray menu, global shortcuts and `shimmerctl` for scripts and stream decks. |

![The Effects page: Rainbow wave running, with its settings beside the effects](docs/images/effects.png)

## Devices

Shimmer RGB drives more than 1,400 models and recognizes about 5,900, listed by brand in the
[compatibility list](docs/compatibility/README.md). Among them:

- Motherboard headers: Gigabyte, ASUS Aura, MSI Mystic Light, ASRock Polychrome.
- Lighting hubs and coolers: NZXT, Corsair, Lian Li, Cooler Master, Thermaltake, Razer.
- Memory over SMBus through [PawnIO](https://pawnio.eu): Corsair, Kingston Fury, G.Skill,
  TeamGroup, XPG and GeIL (opt-in).
- ASUS laptops: the keyboard (per key, zones or one colour, with its lightbar, logo and rear
  strip), the Slash bar, the AniMe Matrix, the rear light, the XG Mobile light and TUF keyboards.
- Keyboards, mice, headsets and mats from Razer, SteelSeries, HyperX, Logitech, Corsair, ASUS and
  many more, plus QMK keyboards with an RGB matrix.
- Lights on your network, found for you: WLED, Govee, Nanoleaf, Philips Hue, LIFX, WiZ, Elgato and
  TP-Link Kasa. All but WLED need testing.
- Windows Dynamic Lighting devices, and anything a running OpenRGB can light.

Most devices are driven from documented protocols that have not been confirmed on the device
itself. They show a "needs testing" mark and start turned off. If you own one,
[report how it went](https://github.com/Armin-GS/shimmer-rgb/issues/new?template=1-device-report.yml):
the check mark and the flag on its panel on the Devices page open the report form with the device
filled in.

![The Layout page: two canvases, each with its own effect, and the devices placed on them](docs/images/layout.png)

## Install

Download from [Releases](https://github.com/Armin-GS/shimmer-rgb/releases): the installer
(`Shimmer-RGB-<version>-setup.msi`, which asks for the folder and shortcuts) or the portable zip
(`Shimmer-RGB-<version>-portable.zip`, unzip anywhere and start `shimmer-ui.exe`). Versions marked
"Pre-release" (`-beta.N`, `-rc.N`) are test builds. Releases are not code-signed: on the first
start Windows shows "Windows protected your PC"; choose "More info", then "Run anyway".

1. Quit other lighting apps first. Shimmer RGB will not start next to most of them, and says which
   one it found. Next to OpenRGB, it lights everything through OpenRGB's SDK server instead.
2. Start Shimmer RGB, read the short notice, and press **Scan** on the Devices page.
3. Turn devices on, and for motherboard headers and hubs say what is plugged in.

The background program (`rgbd.exe`) owns the devices and keeps the lighting running after you
close the window; its tray icon has scenes, effects, brightness, lights off and Quit. Settings live
in `%APPDATA%\Shimmer RGB`; Settings › About saves them to one file, opens that folder, and copies
a problem report for the bug form.

```powershell
shimmerctl scene Evening
shimmerctl effect "Rainbow wave"
shimmerctl brightness 40
shimmerctl off-in 30
shimmerctl status
shimmerctl toggle
```

`shimmerctl` on its own lists every command; `shimmerctl list` shows your scene and effect names.

![The Scenes page: a Dota 2 scene with its parts placed on the canvas](docs/images/scenes.png)

## Safety

- It only talks to devices it has identified, and only sends packets that are known.
- Effects never write to device memory. A device that can store its lighting has its own switch,
  off by default.
- No kernel driver of its own; memory is reached only through the signed PawnIO driver, whose
  installer comes with Shimmer RGB and runs only when you turn on RAM lighting.
- It never touches fans, pumps, voltages or firmware.
- Every device shows where its commands come from and how risky it is; experimental devices stay
  off until you accept them.

The full rules and how the code enforces them: [`docs/safety.md`](docs/safety.md).

## Building from source

You need Windows, Rust stable with the `x86_64-pc-windows-gnullvm` target, and
[llvm-mingw](https://github.com/mstorsjo/llvm-mingw). No Visual Studio.

```powershell
cargo build -p rgbd
cargo run -p shimmer-ui
```

| Command | What it does |
|---|---|
| `tools\package.ps1` | Release build into `dist\Shimmer RGB`, plus a zip (`-Msi` adds the installer, with WiX 5 and its UI extension) |
| `tools\test-installer.ps1` | Installs, updates and removes that installer, for a build runner (it stops where Shimmer RGB is installed) |
| `cargo test` | Every test; none of them touches a device |
| `cargo run -p shimmer-ui --example screens` | Draws every page with demo data into `target/screens/`, without devices |
| `tools\soak.ps1` | Watches the background program's memory and handles for 72 hours and reports the growth |

How the code is organized: [`docs/structure.md`](docs/structure.md). All reference notes:
[`docs/index.md`](docs/index.md).

## Contributing

Bug reports, device test reports and pull requests are welcome: see
[`CONTRIBUTING.md`](CONTRIBUTING.md).

## Licence

MIT, see [`LICENSE`](LICENSE). The packages also carry PawnIO's SMBus modules (LGPL 2.1) and its
installer (GPL 2.0), unchanged; `packaging/pawnio/` says where their source is.

## Acknowledgements

Shimmer RGB was developed with the help of [Claude](https://claude.ai), Anthropic's AI assistant,
which worked alongside me on the code, the device research and the documentation.
