# Nimbus

A native prototype for the owner's own island app, the successor of a private
Coucou build. Only some of Coucou's MIT-licensed code comes from it (see
`THIRD_PARTY.md`): no names, no character, no icons, no sounds.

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

Step 2: the full prototype (orb states, spring, pointer check), measured on
the PC with `scripts\measure.ps1`. All rows: `measurements\ELIAS-PC.md`.

| | Memory | Processor, still | Processor, animating |
|---|---|---|---|
| skia-software | ≈ 6 MB (7 MB open) | ≈ 0.1 % of a core | ≈ 2.3–2.7 % of a core |
| software | ≈ 5 MB | ≈ 0.3 % | ≈ 2–5 % |
| femtovg (OpenGL) | ≈ 105–114 MB | ≈ 0.2 % | ≈ 12 % |
| Coucou today | ≈ 161 MB (9 processes) | ≈ 0.1 % | ≈ 10 % while Mochi dances |

The 30-per-second pointer check costs next to nothing (0.08 % against 0 %).
Drawing on the processor beats drawing through OpenGL here: the OpenGL path
takes 20 times the memory and five times the processor time for the same
island. skia-software also draws the round shapes correctly, so it is the
default. The laptop's numbers are still to come.

## Running

```
cargo build --release
target\release\nimbus.exe [--state still|idle|working|waiting] [--open] [--no-poll]
```

- **Renderer:** skia-software unless `SLINT_BACKEND` names another one (for example `winit-femtovg`).
- **Opening:** the island opens while the pointer is over it. `--open` keeps it open.
- **Clicks:** outside the island they go through to the window below, and the island never takes the keyboard.
- **`--no-poll`:** turns off the 30-per-second pointer check, to measure what that check costs.

## Measuring

```
powershell -ExecutionPolicy Bypass -File scripts\measure.ps1
```

Each renderer runs each state for 20 s, and a running Coucou is measured the same way. The table is written to `measurements\<computer>.md`. Run it on the PC and on the laptop, with nothing heavy running, since the windows show up at the top of the screen while it runs.
