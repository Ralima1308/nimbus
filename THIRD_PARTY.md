# Third-party code

Nimbus takes some code from coucou-windows (github.com/Ralima1308/coucou-windows),
the Windows build of Coucou by Louis Raillé, under the MIT licence below. Only
code comes in: none of Coucou's names, its character, its icon or its sounds.
Each file taken over says so in its first line.

| Nimbus | Taken from coucou-windows | What changed |
|---|---|---|
| `hook/src/main.rs` | `hook/src/main.rs` | Claude Code, Codex and Antigravity CLI only; no status line, no terminal context, no ancestors |
| `hook/src/reply.rs` | `hook/src/reply.rs` | Claude Code, Codex and Antigravity CLI only |
| `hook/src/normalize.rs` | `hook/src/normalize.rs` | Antigravity CLI's events, tool, session and folder only |
| `hook/src/win.rs` | `hook/src/win.rs` | rewritten with `windows-sys`; no ancestors |
| `app/src/pipe.rs` | `src-tauri/src/pipe.rs` | a callback instead of Tauri's events; no session window, no recap; its own SID lookup with `windows-sys` |
| `app/src/log.rs` | `src-tauri/src/log.rs` | its own folder; the local time read here |
| `app/src/middle.rs` | `src/views/songtitle.ts`, `src/views/clock.ts`, `src/core/spotify.ts` (stepSong) | the keyframes as functions of time for a timer instead of the browser's animations; a song known by its title and artist, an ad by its missing artist; content leaving starts from where it stood |
| `app/src/config_file.rs` | `src-tauri/src/config_file.rs` | JSON edits of one file only; the messages in German |
| `app/src/agents.rs` | `src-tauri/src/hooks.rs`, `src-tauri/src/agents.rs` | Claude Code, Codex and Antigravity CLI only; no status line; `nimbus` as Antigravity's group; "Nicht gefunden" from the agent's folder |
| `app/src/note.rs` | `src-tauri/src/note.rs` | its own folder; the write beside the file and the rename done here (Coucou's `config_file::replace`, without its link handling) |
| `app/identity/package/AppxManifest.xml`, `app/nimbus.exe.manifest` | `src-tauri/identity/package/AppxManifest.xml`, `src-tauri/coucou.exe.manifest` | Nimbus's names and publisher (CN=Nimbus), its own logo; the exe manifest has no Common Controls, a Windows 10 compatibility entry instead |
| `app/src/notifications.rs` | `src-tauri/src/notifications.rs`, `src/core/notifications.ts` (appRows) | one thread taking commands (listen, ask, a new notification) instead of a generation counter; a callback instead of Tauri's events; the logos decoded into pixels with `image` (96 px) instead of data URLs; no colour wash |
| `app/src/music.rs` | `src-tauri/src/spotify.rs` | the title, the artist, the cover and three buttons only (no position, shuffle, repeat or "open"); always on; a callback instead of Tauri's events; the cover decoded with `image` |
| `app/src/motion.rs` (`Tracked`, `Shape`, `bezier`) | `src/core/anim.ts` (`Spring`, `Tracked`, `cubicBezier`, `closeCurve`), `src/island/island.ts` (`animateGeometry`) | in Rust; six values at once; growing and shrinking told apart per value instead of by the island's mode; the orb's spring as Mochi's |

## Inter

The typeface Inter 4.1 (github.com/rsms/inter, © 2016 The Inter Project Authors) is embedded in nimbus.exe: `app/ui/fonts/Inter-Regular.ttf`, `Inter-Medium.ttf`, `Inter-SemiBold.ttf`. It is under the SIL Open Font License 1.1, whose full text is `app/ui/fonts/Inter-LICENSE.txt`.

## MIT licence

```
MIT License

Copyright (c) 2026 Louis Raillé

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
