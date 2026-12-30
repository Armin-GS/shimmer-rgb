# Testing

## Test ladder for every driver

No byte reaches a real device before its driver has passed every rung below it.

| Rung | What runs | Catches |
|---|---|---|
| 1 Golden bytes | The encoder's output against known payloads (`protocols.rs` tests, vendor driver tests) | Wrong offsets, report IDs, lengths, colour order |
| 2 Mock transport | Scripted reads, timeouts, short writes, disconnects | Error handling, restore on exit |
| 3 Dry run | Detection and reads on the real device; writes logged, none sent | Detection mismatches, firmware variants |
| 4 Fake device | A microcontroller with the device's IDs and descriptor, logging what it receives | The Windows HID stack, hot-plug, pacing |
| 5 Real device | The device itself, one step at a time, lights back to how they were after each | Firmware quirks |

A device not yet confirmed on rung 5 carries `tested = false`: it shows a "needs testing" mark and
starts turned off.

## Protocol capture

- Wireshark with USBPcap, with every other lighting app closed. Short captures of one action
  each: start, switch to the custom mode, pure red, green and blue, single keys, back to the
  device's own lighting.
- Raw captures stay in `captures/` (git-ignored, they may hold serial numbers); only sanitized
  payloads become tests.

## Soak tests

Memory leaks show as a slope, not a ceiling.

- Release build, 72 h: once on one effect, once switching effects, devices and inputs.
- `tools/soak.ps1` samples `rgbd`'s private bytes, handles and threads every minute and writes a
  CSV to `target/soak/`; `tools/soak.ps1 -Report <csv>` gives the verdict.
- After a one-hour warm-up the run fails when private bytes grow faster than 1 MB an hour or
  handles keep climbing.
- A user-effect soak runs the leak test effect (`effects/leaky`) for hours: the daemon stays
  flat while the effect is restarted again and again.

## Continuous integration

Every push to `main` and every pull request: formatting, build, tests, a check that
`docs/compatibility/` matches the device data, a render of every page (uploaded as an artifact),
Clippy, and the dependency policy (`deny.toml`). A push to `main` also makes the packages and
tries the installer, beside the tests; a version tag publishes the packages of its commit once
everything has passed (`.github/workflows/release.yml`).
