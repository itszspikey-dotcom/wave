# OpenRGB bridge

## Why

Wave supports little hardware. Someone's device was not detected, and they
already use OpenRGB. The bridge lets Wave light what OpenRGB can detect.

## Goals

- A switch in Settings, "Use OpenRGB for more devices", off by default.
- OpenRGB's devices appear on the Devices page and follow Wave's effects.
- OpenRGB runs in the background; the user does not have to open it.

Not goals: downloading, bundling or updating OpenRGB; OpenRGB's own effects,
profiles or plugins; a server on another PC.

## Approaches

- **The user's own OpenRGB (chosen).** Small, and OpenRGB stays theirs to
  update. People without it have to install it.
- Wave downloads it. Easier for new users, but Wave must fetch, verify and
  update another program.
- Bundle it in the zip. Much bigger download and GPL duties each release.

## Behaviour

- Switching on: connect to the OpenRGB server on this PC (127.0.0.1:6742). If
  none answers, start OpenRGB with `--server --startminimized`.
- Finding OpenRGB: the usual install folders, else the user picks
  `OpenRGB.exe` (the portable zip can be anywhere). If there is none, say so
  and link to openrgb.org.
- Devices are opt-in: off until the user switches them on.
- A device Wave drives itself (Nollie 8, and motherboard, memory or graphics
  card found by Wave) is left out, so two writers never share hardware.
- Switching off, or quitting Wave: release the devices and close OpenRGB only
  if Wave started it.
- OpenRGB missing, closed or crashed: the page says so; native devices keep
  working.
- Some devices need OpenRGB to run as administrator. Wave never elevates on
  its own; the page says so.

## Left to the builder

- A small blocking client for the SDK protocol in `wave-io`, following
  OpenRGB's `Documentation/OpenRGBSDK.md`, as a new driver kind.
- Frame pacing, so the bridge costs little CPU.
- README: mention the bridge, the local connection and OpenRGB credit.

## Done

Tests for the protocol bytes and the rules above pass, `cargo test
--workspace` and the release build succeed, and OpenRGB devices respond on
real hardware (or it is stated that this was not tried).
