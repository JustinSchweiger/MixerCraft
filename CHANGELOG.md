# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.4.0] - 2026-12-22

### Added
- Shortcuts can use volume and media keys (`VolumeUp`, `VolumeDown`,
  `VolumeMute`, `MediaPlayPause`, `MediaNext`, `MediaPrevious`,
  `MediaStop`), and so volume knobs and rotary encoders that send them:
  every knob step counts, also when turned fast, and a held volume key keeps
  moving the fader. Bound alone, such a key controls only MixerCraft, not
  the Windows volume or a media player; with Ctrl, Alt or Win both work.
  (#49)
- A shortcut can run up to 16 actions in order, e.g. mute one input and
  unmute another. New kinds of actions: mute, unmute, solo, unsolo (not only
  toggle), set a fader to a level, connect or disconnect an input and an
  output, and switch an input or output to another device. "While held"
  restores everything it changed on release, except volume steps and device
  changes. In the *Hotkeys* tab: **Add another action**; on the command
  line: `mixercraft hotkey add F13 strip-mute 0 on --then "strip-mute 1
  off"`. (#49)
- Configuration schema 6: a shortcut's `action` became the list `actions`.
  Older files are upgraded automatically; older engines cannot read schema 6
  files.

### Changed
- While a volume shortcut is used in quick succession, the confirmation tone
  plays at most four times a second instead of stuttering.
- Removing an input or output removes only the actions that used it from a
  shortcut, and the shortcut once none are left.

### Fixed
- A shortcut pressed again within 15 ms of its release was ignored.
- Turning down a silent (-∞) fader with a shortcut raised it to -60 dB.
- Editing a shortcut in the app changed a volume step the app does not
  offer (set on the command line) to the nearest one it does.

### Security
- Updated `serde_json` to 1.0.157 (RUSTSEC-2026-0649, RUSTSEC-2026-0650:
  stack overflow on nested input, RUSTSEC-2026-0659).

## [0.3.2] - 2026-11-22

0.3.1 was tagged but never published (a release mistake); 0.3.2 has the
same content.

### Fixed
- Windows: virtual devices still stopped working after "Shut down" with
  Fast Startup on. The fix in 0.3.0 (unplugging them at sign-out) did not
  help: usbip-win2 starts with an empty port table while Windows still has
  the previous session's devices plugged in, and those ports stay blocked
  until the virtual USB controller restarts. MixerCraft now does that
  itself: the first time, the app shows a banner with **Repair**, which asks
  once for administrator rights to set up a small helper (a Task Scheduler
  task that only restarts usbip-win2's controller); afterwards the engine
  runs it by itself whenever Windows kept stale copies, and the devices come
  back within seconds with their usual identities (apps keep their device
  assignments). Also `mixercraft repair-helper install` and `mixercraft
  repair`. See ADR 0012.

### Security
- Updated `url` to 2.5.9 (RUSTSEC-2026-0592: stack overflow on nested
  `blob:` URLs; a dependency of the GUI toolkit).

## [0.3.0] - 2026-11-21

### Added
- Global keyboard shortcuts (Windows): a key combination mutes or unmutes an
  input or output, solos an input or moves a fader, also while a game or
  another app has the focus and while the MixerCraft window is closed (the
  engine listens). "While held" mode switches only as long as the keys are
  held: push-to-talk on a muted microphone, push-to-mute on an open one.
  Optional confirmation tone (rising: on, falling: off) on an output you
  choose, heard even when the shortcut just muted that output. New
  *Hotkeys* tab to record a combination and pick the action, and
  `mixercraft hotkey list|add|set|remove|clear|trigger|feedback`.
  Combinations another program already uses are shown as inactive. Letters,
  digits and similar keys need Ctrl, Alt or Win (F13-F24, Pause, ScrollLock
  and numpad keys work alone). Linux and macOS: planned (ADR 0011).
- Configuration schema 5: optional `[hotkeys]` table (`feedback_bus`,
  `feedback_level_db`, `[[hotkeys.bindings]]`). Older files are upgraded
  automatically; older engines cannot read schema 5 files.

### Fixed
- Windows: game and app audio crackled through virtual devices while the
  PC was busy (e.g. playing a game), but not when played straight to the
  speakers. MixerCraft passed the audio on unchanged; the crackle was in the
  application's own stream: Windows' USB-over-IP driver delivered the
  virtual device's timing unevenly under load, so Windows asked
  applications for audio late (up to 32 ms) and skipped turns, and games
  with small buffers ran dry. Virtual devices are now connected in
  usbip-win2's low-latency receive mode (when the installed usbip-win2 has
  it): late requests dropped from 14 to 1-4 a minute under the same game
  load, about as even as a real USB speaker.
- Windows: virtual devices stopped working after "Shut down" with Fast
  Startup on (the Windows default). Fast Startup signs the user out and
  hibernates Windows itself; Windows dropped the virtual devices while the
  engine was still running, the engine reconnected them half a second
  later, and Windows saved copies it had not finished removing. After the
  next start every application got "device invalidated" (no sound into or
  out of MixerCraft) until a real restart, while MixerCraft showed the
  devices as running. The engine now notices sign-out and shutdown (a
  hidden window; it was ended without notice before), unplugs its virtual
  devices itself, waits until Windows has removed them and connects
  nothing any more. It also connects nothing while the system goes to
  sleep (and for 3 s after waking), waits until Windows has removed a
  device's old copy before connecting it again, and checks that Windows
  really detected the device anew; if Windows still holds an old copy, the
  device is reported as failed with a message that says to restart
  Windows.

## [0.2.0] - 2026-11-17

### Added
- Linux tray icon (StatusNotifierItem via `ksni`, no GTK): the same menu as on
  Windows and macOS (open, mute per input, start/stop engine, quit), close to
  tray and `--tray`. Desktops without a tray host (plain GNOME) keep the
  previous behaviour (closing quits). `deny.toml` now allows the Unlicense
  (ksni's public-domain dedication).
- "Open MixerCraft when you sign in" on the Settings tab (and `mixercraft
  autostart enable --app`) now works on Linux (XDG autostart entry) and macOS
  (a second LaunchAgent, `org.mixercraft.app`, used from the next sign-in).
- Linux virtual devices: "New virtual playback device" on an input and "New
  virtual recording device" on an output create PipeWire nodes ("MixerCraft
  <name>", `mixercraft.sink.<name>` / `mixercraft.source.<name>`) that other
  applications play into or record from. They need no driver, edit no
  configuration and disappear with the engine; a PipeWire restart reopens
  them. Tested against PipeWire without audio hardware (WSL2 and a new CI job,
  `scripts/test-pipewire-virtual.sh`), not yet on a desktop with sound
  hardware. Decision: ADR 0009.
- Linux and macOS packages (preview, tested in CI only): a `.deb` and a
  portable `.tar.gz` with a per-user `install.sh` for Linux x86_64 and ARM64
  (`scripts/package-linux.sh`), and a universal, ad-hoc signed `.dmg` for
  macOS 11+ (`scripts/package-macos.sh`). A manually started "Release
  packages" workflow builds, smoke-tests and attaches them to a GitHub
  release. The macOS engine carries its own Info.plist so macOS asks for
  microphone access. On Linux the window uses the app id `mixercraft`, which
  matches the launcher.
- Linux and macOS apps report new versions and link to the release page
  (notify only); for GitHub feeds without a notes page the link is the latest
  release page.
- The window remembers its position, size and maximised state (saved in
  `gui.toml` when it is hidden or the app quits) and reopens there; a
  position that is no longer on any screen (e.g. an unplugged monitor) is
  moved to the primary screen.

### Changed
- Configuration schema 4: per-output `keep_awake.mode` (`"pulse"` or
  `"infrasound"`) and `keep_awake.interval_s`. Schema 3 files are migrated;
  existing keep-awake settings become `mode = "infrasound"`.
- `mixercraft keep-awake <bus> on` takes `--mode pulse|infrasound` and
  `--interval <s>`; `mixercraft keep-awake-test <bus>` plays one pulse. IPC
  protocol v1 gains `test_bus_keep_awake` and the `mode` and `interval_s`
  fields (additive).
- Quitting the desktop app (tray "Quit MixerCraft", the close button when it
  is set to quit, or an update) now also stops the audio engine: app and
  audio start and stop together. Hiding the window to the tray keeps audio
  running as before.

### Fixed
- "Keep awake" did not keep some speakers on: their standby detection ignores
  the inaudible 15 Hz tone. Keep-awake now plays a short (0.3 s), very quiet
  burst of soft noise (150 Hz to 2.5 kHz, -45 dBFS peak by default) after
  every 4 minutes of silence ("Pulse" mode, the default for new outputs).
  The "⋯" button next to "Keep awake" opens its settings: Pulse or
  Infrasound, level (-70 to -20 dBFS), pulse interval (30 s to 15 min) and a
  Test button that plays one pulse right away. Outputs that already used
  keep-awake keep the infrasound tone until you switch them to Pulse.
- The arrow on device pickers was missing (the bundled font has no such
  glyph); it is drawn now.
- CI: the virtual-device test for the explicit-stop handover no longer races
  a 4 ms window with the wall clock (it failed now and then on slow macOS
  runners). The streaming decision is a pure function with its own unit test;
  the protocol test checks the stop flag, which the server sets before it
  replies.
- Linux and macOS CI: Windows-only code (`mixercraft-winaudio`'s role list,
  the tray's "stop engine" command) failed the `-D warnings` builds; two
  virtual-device timing tests assumed exact sleep times and failed on busy
  macOS runners (they now measure elapsed time, and skip the 4 ms handover
  check only when the machine stalls past that window).

## [0.1.0] - 2026-11-16

First release: Windows installer on
[GitHub Releases](https://github.com/JustinSchweiger/MixerCraft/releases/tag/v0.1.0).

### Added
- Linux tray icon (StatusNotifierItem via `ksni`, no GTK): the same menu as on
  Windows and macOS (open, mute per input, start/stop engine, quit), close to
  tray and `--tray`. Desktops without a tray host (plain GNOME) keep the
  previous behaviour (closing quits). `deny.toml` now allows the Unlicense
  (ksni's public-domain dedication).
- "Open MixerCraft when you sign in" on the Settings tab (and `mixercraft
  autostart enable --app`) now works on Linux (XDG autostart entry) and macOS
  (a second LaunchAgent, `org.mixercraft.app`, used from the next sign-in).
- Linux virtual devices: "New virtual playback device" on an input and "New
  virtual recording device" on an output create PipeWire nodes ("MixerCraft
  <name>", `mixercraft.sink.<name>` / `mixercraft.source.<name>`) that other
  applications play into or record from. They need no driver, edit no
  configuration and disappear with the engine; a PipeWire restart reopens
  them. Tested against PipeWire without audio hardware (WSL2 and a new CI job,
  `scripts/test-pipewire-virtual.sh`), not yet on a desktop with sound
  hardware. Decision: ADR 0009.
- Settings tab in the desktop app:
  - Startup (Windows): open MixerCraft hidden in the tray when you sign in
    (a second Task Scheduler task, "MixerCraft", running the app with
    `--tray`; the app starts the engine), or start only the engine at
    sign-in (the existing "MixerCraft Engine" task). Shows the current state.
  - Window: the close button hides to the tray or quits the app (audio keeps
    running either way); peak-hold markers on the meters on or off. Stored in
    `gui.toml` next to the engine configuration.
  - Audio engine: sample rate (44.1 or 48 kHz), latency profile and the clock
    (master) bus. They are saved to the configuration at once and apply when
    the engine restarts; the tab says when a restart is needed and has a
    Restart engine button (stops the engine, waits for it to exit, starts it
    with the same configuration file). Shows the configuration file.
  - Virtual devices: whether they are available, with a link to usbip-win2
    when it is missing.
- IPC (protocol v1, additive): `set_engine_settings` request; status reports
  the configured `settings`, `restart_required` and `config_path`.
- Windows installer: per-user MSI (no administrator rights) built with
  `scripts/build-installer.ps1` (WiX Toolset 5, free). Start-menu entry;
  optional desktop shortcut, start with Windows (the Settings tab's sign-in
  task) and `mixercraft` on the user PATH. Explains when usbip-win2
  (virtual devices) is missing, without installing drivers. Upgrades close the
  app and this installation's engine first and keep the configuration;
  uninstall removes this installation's sign-in tasks. See `docs/development/releasing.md`.
- In-app updates: the app checks a release feed 20 s after start and daily
  (can be turned off on the About tab), shows "Update available" in the title
  bar, and on "Download and install" downloads the MSI, verifies its size and
  SHA-256 and runs it; the app and engine restart afterwards. New crate
  `mixercraft-update`; `mixercraft update [--feed URL] [--download]` checks
  from the command line. Releases come from the GitHub Releases of the
  public repository (ADR 0006); the feed URL can be changed in
  `updates.toml`.
- `mixercraft close-app` closes the app and stops the engine of this
  installation (used by the installer); `mixercraft autostart enable --app`
  and `disable [--app] [--if-under <folder>]`; `autostart status` shows the
  engine and the app.

### Changed
- Minimum supported Rust version is now 1.95 (required by Slint).
- Configuration schema 3 (schema 2 added per-strip `fx`; schema 3 adds
  `fx.noise_suppression` and per-bus `keep_awake`); older files are migrated
  automatically.

### Fixed
- Diagnostics tab: the recovery log lists its events one compact line each
  at the top of the panel (scrolling when long) instead of spreading a few
  events across the whole panel height.
- Windows default devices that the user gave to MixerCraft virtual devices
  (e.g. "Desktop Input" as default output) come back after an engine
  restart: the engine remembers them in `virtual-defaults.txt` next to the
  configuration and restores each once its device reappears; choosing
  another device while the virtual one is present forgets it. The guard
  against Windows' own switch to a brand-new device now lasts 6 s (was 15 s),
  so a deliberate choice right after a device appears is no longer undone.
- The desktop app no longer claims "noise suppression needs 48 kHz" when the
  running engine is simply older than the app (an engine started before an
  update keeps running); it says the engine needs a restart instead.
- Crackling and short hangs during CPU spikes: audio threads now run in the
  operating system's real-time audio class (MMCSS "Audio" on Windows): cpal's
  device callbacks (`realtime` feature), the software clock and the virtual
  devices' USB/IP threads. Virtual devices also move audio per 1 ms packet
  instead of per 10 ms transfer, so the engine's buffers no longer see 10 ms
  jumps or overlapping silence after a late transfer. Under full load on all
  12 cores the app-to-app round trip through two virtual devices stayed at
  86–154 ms (before: up to 420 ms) with at most one engine underrun per run
  (before: up to 13 gaps and 51 xruns).
- The default-device guard only undoes Windows switching to a newly
  appeared virtual device; it no longer overrides a virtual device the user
  chose as default when that device returns after an engine restart.
- Virtual recording devices get their own USB serial numbers (a playback
  and a recording device of the same name no longer collide).
- If the virtual-device server cannot start (USB/IP port in use), the next
  attempt retries instead of the engine remembering the failure.
- `usbip attach` runs with `--once`, so the driver makes no background
  reattach attempts that could race the engine's own recovery.
- A second engine start now reports "already running" instead of a Windows
  "access denied" error.
- FIFO latency now recovers after stalls instead of staying raised forever;
  latency raises and recoveries appear in the engine's recovery log.
- Device streams get a 1 s startup grace: early shortfalls re-prime without
  counting as underruns or raising latency, and startup buffer sizing no
  longer causes a seconds-long pitch correction.

### Added
- Linux tray icon (StatusNotifierItem via `ksni`, no GTK): the same menu as on
  Windows and macOS (open, mute per input, start/stop engine, quit), close to
  tray and `--tray`. Desktops without a tray host (plain GNOME) keep the
  previous behaviour (closing quits). `deny.toml` now allows the Unlicense
  (ksni's public-domain dedication).
- "Open MixerCraft when you sign in" on the Settings tab (and `mixercraft
  autostart enable --app`) now works on Linux (XDG autostart entry) and macOS
  (a second LaunchAgent, `org.mixercraft.app`, used from the next sign-in).
- Linux virtual devices: "New virtual playback device" on an input and "New
  virtual recording device" on an output create PipeWire nodes ("MixerCraft
  <name>", `mixercraft.sink.<name>` / `mixercraft.source.<name>`) that other
  applications play into or record from. They need no driver, edit no
  configuration and disappear with the engine; a PipeWire restart reopens
  them. Tested against PipeWire without audio hardware (WSL2 and a new CI job,
  `scripts/test-pipewire-virtual.sh`), not yet on a desktop with sound
  hardware. Decision: ADR 0009.
- The MixerCraft icon on the Windows executables (`mixercraft-gui.exe`,
  `mixercraftd.exe`, `mixercraft.exe`) for Explorer, the taskbar, Alt-Tab
  and Task Manager, plus version information (product "MixerCraft",
  version from Cargo; Task Manager lists "MixerCraft", "MixerCraft engine"
  and "MixerCraft command-line client"). Building on Windows now needs
  `rc.exe` from the Windows SDK (installed with the MSVC build tools).
  `assets/` also holds a Linux `.desktop` file with hicolor PNG icons and a
  macOS `.icns` for future packages; `assets/generate-icons.py` regenerates
  all of them from the app icon.
- Noise suppression per input strip (RNNoise, "Denoise" in the app,
  `mixercraft fx <strip> --denoise on`): removes steady background noise and
  much of the noise between words while leaving speech untouched. Needs the
  engine at 48 kHz (otherwise reported as unavailable); adds 20 ms of
  latency; about 1 % of the cycle budget per stereo strip in a release
  build. The RNNoise port is vendored as `mixercraft-denoise` (nnnoiseless
  0.5.2, BSD-3-Clause) with pre-planned FFTs, because upstream allocated on
  every new audio thread.
- "Keep awake" per output (`mixercraft keep-awake <bus> on`): after 10 s of
  silence the bus plays an inaudible 15 Hz tone at -45 dBFS (adjustable) so
  speakers with auto-standby stay on; it fades out within 100 ms when audio
  returns and is not shown on the meter.
- The desktop app starts the engine automatically when it opens and no
  engine is running (once; an engine stopped later, e.g. from the tray, is
  not restarted). `mixercraftd` also reads `MIXERCRAFT_CONFIG` and
  `MIXERCRAFT_LOG_DIR`, which an engine started by the app inherits.
- Virtual devices on Windows without a driver of our own: a strip whose
  source is a "new virtual playback device" (`virtual:<name>`) creates a
  playback endpoint "MixerCraft <name>" that applications play into; a bus
  with a virtual sink creates a recording endpoint applications record from.
  They are emulated USB audio devices served over USB/IP (`mixercraft-usbip`)
  and attached through the Microsoft-signed usbip-win2 driver, which the user
  installs. Windows' default devices are restored after it switches to a new
  virtual device (`mixercraft-winaudio`). About 95 ms from one application
  through MixerCraft to another.
- Virtual devices are named after their strip or bus in Windows (e.g.
  "Browser (MixerCraft Input 2)") and follow renames within a second; the
  device identity stays the same, so Windows keeps app assignments and
  default-device choices across engine restarts.
- Inputs and outputs can be added, renamed and removed while audio runs
  (GUI "+" cards and right-click menu; `mixercraft add-strip`, `add-bus`,
  `rename-strip`, `rename-bus`, `remove-strip`, `remove-bus`). The engine
  swaps in the resized mixer and renumbers device FIFOs in one audio-thread
  step (`Command::Reshape`, allocation-free). The master bus cannot be
  removed. Gate/compressor/EQ state of other strips restarts on such a
  change.
- Device selection per strip and bus at runtime (GUI dropdowns,
  `mixercraft source` / `mixercraft sink`, IPC `SetStripSource` /
  `SetBusSink`); only the changed device is reopened.
- GUI redesign: frameless window with a custom title bar (drag, double-click
  to maximise, edge resizing), larger strips, device pickers, About tab
  (licence and Slint attribution instead of a footer), mouse-wheel control
  of faders (2 dB per notch) and knobs, engine refusals shown as a banner.
- The engine logs control requests at debug level.
- Per-strip gate, compressor (one "amount" control) and 3-band EQ in the
  engine, before the fader; bit-exact when off; configurable from the GUI
  (rotary knobs), the CLI (`mixercraft fx`) and the configuration file.
- Desktop mixer window `mixercraft-gui` (Slint): input strips and output
  buses with pill faders, LED meters with peak hold, routing, mute and solo
  buttons; diagnostics tab; starts the engine when it isn't running;
  reconnects automatically.
- Tray icon (Windows, macOS) with per-input mute, engine start/stop and
  quit; closing the window hides it to the tray; a second launch shows the
  running window; `--tray` starts hidden.
- Repeated identical recovery events are merged into one entry with a count.
- `mixercraft autostart enable|disable|status`: Task Scheduler logon task
  (Windows), systemd user unit (Linux), LaunchAgent (macOS).
- Engine logs to a daily rotating file (7 days) in the per-user data
  directory; Windows release builds of `mixercraftd` open no console window.
- `mixercraft local-devices` and `mixercraft default-config`.
- Real-time audio core: planar buffers, click-free gain smoothing, lock-free
  peak/RMS meters, channel mapping, strip/bus mixer with mute, solo and
  routing matrix, NaN containment.
- Band-limited variable-ratio resampler and PI clock-drift controller;
  drift-compensated lock-free FIFOs with adaptive, measured-block-size
  targets and warm-up handling.
- Engine processing cycle driven by a master device or a software clock, with
  lock-free command and garbage queues; allocation-free hot path verified by
  test.
- Versioned TOML configuration with validation, migration framework and
  atomic saves with backup.
- Versioned NDJSON IPC protocol over per-user local sockets/named pipes with
  handshake and size limits.
- Platform capability model; device discovery and capture/playback via cpal
  (WASAPI, Core Audio, ALSA, optional native PipeWire).
- `mixercraftd` engine daemon: single-instance guard, device recovery state
  machine with backoff, stall watchdog, software clock fallback, recovery
  log, diagnostics, debounced config persistence.
- `mixercraft` CLI: status, meters, devices, gain, mute, solo, routing,
  capabilities, shutdown.
- CI on Linux (x86_64, ARM64), Windows, macOS, cross-checks for Windows ARM64
  and macOS x86_64, MSRV check, cargo-deny supply-chain checks, Dependabot.
- Research report, architecture docs, feature matrix, ADRs 0001–0008.

[Unreleased]: https://github.com/JustinSchweiger/MixerCraft/compare/v0.4.0...HEAD
[0.4.0]: https://github.com/JustinSchweiger/MixerCraft/compare/v0.3.2...v0.4.0
[0.3.2]: https://github.com/JustinSchweiger/MixerCraft/compare/v0.3.0...v0.3.2
[0.3.0]: https://github.com/JustinSchweiger/MixerCraft/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/JustinSchweiger/MixerCraft/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/JustinSchweiger/MixerCraft/releases/tag/v0.1.0
