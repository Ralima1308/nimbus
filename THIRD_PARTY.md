# Third-party code

Parts of Nimbus are derived from coucou-windows by Louis Raillé, under the
MIT licence below. The Rust files among them say so in their first line:

- `hook/src/main.rs`, `hook/src/reply.rs`, `hook/src/normalize.rs`, `hook/src/win.rs`
- `app/src/pipe.rs`, `app/src/log.rs`, `app/src/middle.rs`, `app/src/config_file.rs`,
  `app/src/agents.rs`, `app/src/note.rs`, `app/src/notifications.rs`, `app/src/music.rs`,
  `app/src/motion.rs`
- `app/identity/package/AppxManifest.xml`, `app/nimbus.exe.manifest`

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
