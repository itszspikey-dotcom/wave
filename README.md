# Wave

RGB lighting for Windows, written in Rust with GPUI.

**Use it on its own or as a [RustyFiles](https://github.com/gelenmedya/rustyfiles) add-on.**

- **On its own:** download the zip from the
  [latest release](https://github.com/itszspikey-dotcom/wave/releases/latest),
  unzip it and run `wave.exe`.
- **With RustyFiles:** open Add-ons in its Settings and install Wave there.

**Device not working or not supported?** [Contact me](#contact).

[VirusTotal scan of wave-0.1.4-x64.zip](https://www.virustotal.com/gui/file/1279f7b51adfcfdf328b0fb26544104b06cce84f584b001255f5524e5acf41c5):
no vendor flagged it on 27 December 2026.

![Wave](assets/screenshot.jpg)

**Early work, lightly tested.** It draws effects, lets you make your own in
Studio and lays out devices.

## Supported hardware

- Tried: a Gigabyte motherboard and the Nollie 8 LED controller (USB).
- Should work, not tried: what else
  [frugalRGB](https://github.com/liuwang97/frugalRGB) supports (some ASRock, ASUS,
  MSI and Gigabyte boards and cards, ENE DDR5/DDR4 memory).

## Contact

**Device not working or not supported?** Tell me your motherboard and devices in
[the Wave post on the RustyFiles Discord](https://discord.com/channels/1568794266015244319/1586704576319463475)
([join the server](https://discord.gg/rustyfiles)), or
[open an issue](https://github.com/itszspikey-dotcom/wave/issues).

## Support Wave

Wave is free. If you would like to support me, you can
[buy me a coffee](https://buymeacoffee.com/itspikey).

## More devices through OpenRGB

Click **Missing a device?** on the Devices page, which can also install OpenRGB
for you with winget. Or install [OpenRGB](https://openrgb.org) yourself and switch on **Use OpenRGB for more
devices** in Settings. Wave starts it in the background, lists what it finds on
the Devices page (off until you switch each on) and closes it again if Wave
started it. They talk over a connection that stays on your PC. Devices Wave
supports itself are listed once, under Wave's own support.

## Before you switch devices on

Devices stay off
until you switch them on. Memory and most graphics cards need administrator
rights, and memory also needs [PawnIO](https://pawnio.eu/), a kernel driver you
install yourself. Close other lighting apps first.

Wave writes to the hardware of the motherboards, memory and graphics cards you
switch on. It never starts as administrator by itself: for memory lighting,
quit it from the tray and run it as administrator.

## Using it with RustyFiles

Wave is in the RustyFiles add-on list.

With RustyFiles' `look.json` present, Wave follows its theme, colours, accent,
font, text size, window material and HyperGlass. Wave supports English and Korean for its main interface, and follows the
RustyFiles language setting. Standalone Wave can be started with `--lang ko-KR`.
Unsupported languages fall back to English. First-party error messages and
generic channel labels are localized; raw external diagnostic details and real
device/model names stay intact. Newly created default names use the current
language, while saved effect and layout names are not renamed.

## What it changes on your PC

Settings are in `%LOCALAPPDATA%\WaveOpen`. Starting with Windows is off unless
you turn it on; it is then a `Wave` entry under the `Run` key of your account,
which `--uninstall` removes. It uses the network only when you ask Studio to make
an effect: the text you type is then sent to Gemini, or given to Claude Code if
you choose that.

## Build

    cargo build --release -p wave-ui

## Licence

AGPL-3.0-or-later, see `LICENSE`. The Nollie 8 driver follows the protocol in
[OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB) (GPL-2.0-or-later), and the
OpenRGB bridge connects to it through its SDK. Thanks to CalcProgrammer1 and
the OpenRGB contributors. frugalRGB is AGPL-3.0-or-later and its
PawnIO modules are LGPL-2.1-or-later. The vendored GPUI renderer is Apache-2.0 and
`rf-glass` (from [RustyFiles](https://github.com/gelenmedya/rustyfiles)) is MIT.
The interface takes its cues from [Argus](https://github.com/Ray-lea/Argus).
The licences of everything Wave is built with are in `THIRD-PARTY-NOTICES.txt`.
