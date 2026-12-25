# Wave

RGB lighting for Windows, written in Rust with GPUI.

**Early work, lightly tested.** It draws effects, lets you make your own in
Studio and lays out devices.

Hardware: what [frugalRGB](https://github.com/liuwang97/frugalRGB) supports
(some ASRock, ASUS, MSI and Gigabyte boards and cards, ENE DDR5/DDR4 memory), and the Nollie 8
LED controller over USB. Devices stay off
until you switch them on. Memory and most graphics cards need administrator
rights, and memory also needs [PawnIO](https://pawnio.eu/). Close other
lighting apps first.

## As a RustyFiles add-on

Wave follows RustyFiles' theme, colours, font and HyperGlass from `look.json`.
It does not follow its text size or language (English only). Its settings are in
`%LOCALAPPDATA%\WaveOpen`. Starting with Windows is off unless you turn it on,
and `--uninstall` removes that startup task. It uses the network only when you ask
Studio to make an effect, to reach the AI service you set up.

## Build

    cargo build --release -p wave-ui

## Licence

AGPL-3.0-or-later, see `LICENSE`. The Nollie 8 driver follows the protocol in
[OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB) (GPL-2.0-or-later); thanks to
its authors. frugalRGB is AGPL-3.0-or-later and its
PawnIO modules are LGPL-2.1-or-later. The vendored GPUI renderer is Apache-2.0 and
`rf-glass` (from [RustyFiles](https://github.com/gelenmedya/rustyfiles)) is MIT.
The interface takes its cues from [Argus](https://github.com/Ray-lea/Argus).
