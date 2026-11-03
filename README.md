# Nimbus

A native prototype for the owner's own island app, the successor of a private
Coucou build. Nothing in this repository comes from Coucou: no code, no
names, no character, no icons, no sounds.

The prototype answers one question before the big rebuild: how much memory
and processor time does a native island cost, compared with the WebView2
island of today (about 235 MB)?

## Stack

- Rust and [Slint](https://slint.dev) 1.18, UI written in Slint's markup.
- Win32 calls through `windows-sys`.

**Licence note.** Slint is offered under GPLv3, under its Royalty-free
Licence 2.0 (desktop apps) or under a paid licence. This project uses the
Royalty-free Licence. It costs nothing, but a build that is handed to anyone
else must show the Slint attribution (for example "Made with Slint" in an
About dialog). Private builds need nothing. The other crates are MIT or
Apache-2.0.

Nimbus's own code has no licence yet: private, all rights reserved.

## Findings so far

Step 1: a frameless, always-on-top window with a see-through background,
drawn by each Slint renderer on Windows 11 (the PC, 2560×1440). The window
shows the compact island and a still orb.

| Renderer (`SLINT_BACKEND`) | See-through | Private working set | CPU, still |
|---|---|---|---|
| `winit-skia-software` | yes | ≈ 4 MB | 0 % |
| `winit-software` | yes, but the round orb comes out squarish | ≈ 4 MB | 0 % |
| `winit-femtovg` (OpenGL) | yes | ≈ 53 MB | 0 % |
| `winit-skia` (OpenGL) | no: a black box | – | – |

## Running

```
cargo build --release
set SLINT_BACKEND=winit-skia-software
target\release\nimbus-proto.exe
```
