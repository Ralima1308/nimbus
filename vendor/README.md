# vendor

`i-slint-renderer-skia/` is Slint's Skia renderer 1.18.1 from crates.io. The
workspace's `[patch.crates-io]` builds it in place of the published one. Slint
is used under its Royalty-free Licence 2.0, which allows modifying it as part
of an application (`LICENSES/` in the crate).

The one change: text can have ClearType-like edges instead of grey ones. Slint
draws text with grey edges only, which looks soft next to Windows' ClearType
text (the owner, 2026-11-07: "als würde man sie runterskalieren"). Every
change is marked `Nimbus`:

- `lib.rs`: the module `lcd_text`, where the app sets the subpixel order
  (`lcd_text::set`); grey until it does. And the system's text contrast and
  gamma (`lcd_text::set_tone`); Skia's own (0.5, sRGB's curve) until it does.
- `software_surface.rs`: the surface tells Skia that order and tone
  (`SurfaceProps`).
- `itemrenderer.rs`: glyphs ask for subpixel edges (`Font::set_edging`).

On a Slint update: copy the new version of the crate here (without
`.cargo-ok`, `.cargo_vcs_info.json`, `Cargo.toml.orig` and `Cargo.lock`), make
these three changes again, and raise the version pinned in `app/Cargo.toml`
(`i-slint-renderer-skia = "=…"`) to match Slint's.
