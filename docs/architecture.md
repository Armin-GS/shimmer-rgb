# Architecture

## Processes

| Process | Runs as | Owns | Lifetime |
|---|---|---|---|
| `rgbd` (daemon and tray) | The signed-in user; elevated when "Start at login" starts it | Every device (HID, USB, SMBus through PawnIO, network), the canvas, effects, scenes, inputs, the pipes and the memory watchdog | Always on |
| `shimmer-ui` (window) | The user, never elevated | Pages for devices, layout, effects, scenes and settings | Opened on demand, exits when closed |
| Effect sandbox | Inside `rgbd` | Your own effects as WebAssembly, pooled | Each instance recycled on a failure or when its memory fills |

- The window talks to the daemon through two one-way named pipes (commands in, events out), one
  JSON line per message (`shimmer-api`). A third pipe, `shimmer-rgb-control`, takes `shimmerctl` lines
  (scene, effect, brightness, hotkey actions).
- The pipes admit only SYSTEM, administrators and the signed-in user, and accept only typed
  lighting commands of at most 1 MiB: no command names a file the daemon opens, carries raw device
  bytes or starts a process.
- The window exits when closed instead of hiding, so it holds no memory while lighting runs.
- Every device controller has its own worker thread and command queue. A command never waits on
  or ends what another device is doing; on one device, a newer command takes over at once.

## Startup

- `rgbd` holds everything that lights the devices, so lighting runs from sign-in without the
  window. "Start at login" adds a per-user Task Scheduler logon task, which Windows does not hold
  back the way it delays startup apps.
- At start it applies the last scene to the devices it knows, then looks for new ones.
- Device memory is never assumed: "Save to device" appears only where the device data says the
  device can store lighting and a test confirmed it. Before sign-in, devices show their own
  default.
- On shutdown, sleep, exit or a crash every device goes to its exit state (off by default), with
  volatile commands only.

## Schedule and priority

- What a device shows comes from a stack: a manual change, then rules, then the schedule, then the
  default scene. The top entry that applies wins.
- The schedule is a function of the clock, checked every minute and on start, wake, unlock and
  clock changes, so a period that began while the PC slept is on at wake.
- Rules name a condition (a program in front, no input for some minutes, the session locked), a
  lighting, a brightness and a fade. The first rule that holds wins over the schedule.
- A manual change holds until its period ends, or until "Back to schedule".

## Frame loop

1. Effects draw into one preallocated 320 by 200 canvas. The daemon draws only the pixels its
   devices read; the window's previews draw the whole canvas.
2. Each device has a place, size and rotation on the canvas and LED positions in millimetres.
   When these change, a sampling table is rebuilt; each frame, sampling is a table lookup.
3. The samples fill preallocated LED buffers per device.
4. The output stage applies the brightness cap, the addressable-LED current limit and the flash
   limit (`safety.md`, rules 9 and 10). No effect can bypass it.
5. Each device sends only changed frames, at its own frame-rate cap, one transfer at a time.

Scenes stack layers (devices, blend mode, opacity). A layer's opacity can follow an input: sound
level, bass, treble, processor load or graphics load.

## Effects

| Kind | Runs as | Memory |
|---|---|---|
| Built-in | Native Rust | Fixed buffers |
| Your own (`effects-sdk.md`) | WebAssembly in Wasmtime with a pooling allocator | 16 MB per effect, 100 million instructions a frame; restarted past three quarters of its memory or on a failure |

Each built-in effect lists its settings (speed, size, colours, numbers, choices and parts); the
window builds its settings panel from that list. A game effect's parts (health, mana, cooldowns,
status) can be turned on and off and share the canvas. Choosing an effect brings back the settings
it last ran with (`effect-settings.toml` in the settings folder); a scene layer keeps settings of
its own.

The effects folder (`%APPDATA%\Shimmer RGB\effects`) is read again every 2 s. A failing effect is
named once in a problem message and started again with its settings.

## Inputs

Every input runs only while an effect or binding uses it.

| Input | How |
|---|---|
| Sound | WASAPI loopback of the default output or one chosen on the Inputs page; level and three bands against their recent peak |
| Screen | Desktop Duplication of the chosen display, downscaled on the graphics card; a few KB read back |
| Picture sent over the network | Hyperion's flatbuffer protocol on TCP 19400, whether it is HDR on TCP 8090; only local network addresses are answered |
| Keys (Typing effect) | Raw Input to a hidden window, registered only while the effect runs. Only the moment a key goes down is used; which key is never read, kept or logged |
| Graphics load and temperature | Performance counters twice a second; temperature from the display driver |
| Counter-Strike 2, Dota 2 | Valve's Game State Integration: the game posts its state to `127.0.0.1:29470` with a token made for this PC. "Set up" writes the config file into the game's folder |
| League of Legends | The game's own live data on `127.0.0.1:2999`, four times a second during a match |
| Forza Motorsport, Forza Horizon | Data Out UDP packets to `127.0.0.1:29471`, set in the game |
| Rocket League | The game's Stats API on `127.0.0.1:49123`; "Set up" turns it on in the game's config |
| Microsoft Flight Simulator (2020, 2024) | SimConnect, the simulator's interface for other programs, every simulated frame. Its client library comes with the simulator's free SDK and is loaded from the SDK's folder while the effect runs; nothing of it ships with this app. "Set up" checks that the simulator and the SDK are installed |

Game memory is never read and nothing is injected into a game. Ports are open only while an
effect follows their input; a post without the token, too large or not JSON is ignored.

Windows Dynamic Lighting devices are lit through Windows' LampArray API. Background control needs
package identity; without it Windows keeps them on their own lighting, and the Devices page shows
it.

## Memory watchdog

The daemon reads its own private bytes every 10 s, keeps one sample a minute and reports the
growth over the last hour to the window (Settings, Performance), by the same rule as the soak test
(`testing.md`).
