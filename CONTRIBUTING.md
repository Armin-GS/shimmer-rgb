# Contributing

Shimmer RGB is a Windows lighting controller in Rust with a Slint UI. Pull requests go to `main`.

## Issues, pull requests and releases

- Every bug, device request and device test report is an issue, from the forms under **New
  issue**.
- Open an issue before a large change, to agree on its approach.
- One change per pull request, on a branch named `feature/<name>` or `fix/<name>`. Its
  description says "Fixes #N" for the issue it settles.
- Pull requests are squash-merged: each lands on `main` as one commit, titled in the commit
  style below.
- A release is a `release: vX.Y.Z` commit that sets the version, tagged `vX.Y.Z`
  ([semantic versioning](https://semver.org)). Pre-releases are `vX.Y.Z-beta.N` while features
  change and `vX.Y.Z-rc.N` for fixes only. Pushing the tag publishes the installer and the
  portable zip; the notes list the `feat`, `fix` and `perf` commits since the previous tag.

## Build

The project builds with the `x86_64-pc-windows-gnullvm` Rust toolchain and
[llvm-mingw](https://github.com/mstorsjo/llvm-mingw) (UCRT, x86_64); no Visual Studio is needed.
With both on `PATH`:

```powershell
cargo build -p rgbd
cargo run -p shimmer-ui
```

`shimmer-ui` starts `rgbd.exe` from its own folder. `rgbd` owns the devices and keeps running
when the window closes; quit it from its tray icon before rebuilding it.
`tools/package.ps1` builds the release folder and zip in `dist/`.

## Checks before a pull request

```powershell
cargo fmt --all
cargo test --workspace
cargo run -p shimmer-ui --example screens
```

The last command draws every page with demo data into `target/screens/*.png`, without devices or
the background program: look at the pages a change touches, at both sizes. CI runs the same
checks, plus Clippy and a dependency policy (`deny.toml`).

## Rules that keep hardware and the project safe

- Read `docs/safety.md` before touching anything in `crates/hardware` or `apps/rgbd/src/devices`.
  Every new write path goes through the test ladder in `docs/testing.md` (golden bytes, mock
  transport, dry run, fake device, then real device).
- Effects use volatile (direct-mode) commands only. Nothing that writes device flash or EEPROM
  runs in the frame loop. Firmware, bootloader, erase and factory-reset commands are blocked.
- No kernel drivers, no reading game memory, no fan, pump, voltage or Super I/O access.
- No code copied or translated from GPL, unlicensed or noncommercial projects. Device facts
  (IDs, byte layouts, LED counts and positions) go into `data/devices/` in this project's format.
- No allocation in the per-frame path after warm-up.
- Captures may contain serial numbers: only sanitized payloads become tests.

## Layout

`docs/structure.md` maps the crates, the layer dependency rule and where a new feature goes.
Screens, theme and strings live in `ui/` and hold no logic; every UI action is a command in
`shimmer-api`.

## Style

- Comments and documents state what the code does, in plain English and as briefly as possible;
  no examples, scenarios or history. Canadian spelling in prose.
- Commit subjects: `type(area): summary`, where type is `feat` (a new device or feature), `fix`
  (something wrong now works), `perf`, `refactor`, `docs`, `test`, `ci`, `build` or `chore`.
  `feat`, `fix` and `perf` summaries are written for users: the release notes list them under New,
  Fixes and Faster. The body has a few one-line bullets.
