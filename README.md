# Nimbus

An island at the top of the Windows screen that keeps an eye on your coding
agents, your music and your notifications, and stays out of the way while
nothing happens.

Native, small and quiet: Rust and Slint, about 10 MB of memory, next to no
processor time while it rests.

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)

## What it does

- **Coding agents.** Claude Code, Codex and Antigravity CLI report to the
  island through their hooks. The orb shows whether an agent works, waits or
  is done; a permission request or a question opens a card you can answer
  right there. Hooks are set up from the settings window, which shows the
  exact change to each agent's file before anything is written.
- **Music.** Spotify's song with its cover, play/pause, skip and a progress
  bar you can drag to jump. The island widens a little while music plays.
- **Notifications.** Windows notifications from the apps you pick open as a
  short card.
- **Note.** One free text, always a shortcut away (Ctrl+Alt+K).
- **Do not disturb.** For 15 or 30 minutes, an hour or without end
  (Ctrl+Alt+F); no cards, and permission requests go back to the terminal.
- **Search.** Apps, settings, files and a calculator (Alt+Space).
- **Small things.** Microphone and camera in use, battery and energy saver on
  laptops, finished downloads.

With nothing to show the island stays folded, and it holds back while a
game, a full-screen video or a presentation is in front.

## Install

Download `Nimbus_<version>_x64-setup.exe` from the
[releases](../../releases) and run it. It installs for the current user, no
administrator needed, and can start Nimbus with Windows.

Windows 10 (2004) or Windows 11, x64.

Windows notifications need Nimbus' package identity, which Windows grants only
when the certificate `app/identity/Nimbus.cer` is trusted on the PC. Once, as
an administrator:

```powershell
Import-Certificate -FilePath app\identity\Nimbus.cer -CertStoreLocation Cert:\LocalMachine\TrustedPeople
```

Everything else works without it.

## Build

Rust (stable) and, for the installer, NSIS.

```powershell
cargo build --release
cargo test --workspace --locked
```

`target\release\nimbus.exe` runs as it is; `scripts\release.ps1` builds the
installer and publishes a release.

## Licence

Copyright © 2026 Ralima1308. All rights reserved; see [LICENSE](LICENSE).
The code is here to be read, not to be reused.

Built with [Slint](https://slint.dev) under its Royalty-free Licence 2.0. The
typeface Inter (SIL Open Font License 1.1) is embedded. Parts of the code
come from an MIT-licensed project; see [THIRD_PARTY.md](THIRD_PARTY.md).
