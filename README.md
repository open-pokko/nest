<p align="center">
  <img src="docs/banner.png" alt="Pokko Nest: let your Poks work on your computer, with the limits you choose" width="100%">
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-ff7a59?style=flat-square" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/Tauri-2-ffc05c?style=flat-square" alt="Tauri 2">
  <img src="https://img.shields.io/badge/Linux-AppImage-8aa4ff?style=flat-square" alt="Linux AppImage">
  <img src="https://img.shields.io/badge/status-early-5fd6a0?style=flat-square" alt="Early stage">
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#you-set-the-limits">Permissions</a> ·
  <a href="#be-careful">Safety</a> ·
  <a href="#build">Build</a>
</p>

---

The desktop app of [Open-Pokko](https://github.com/open-pokko/open-pokko). It is your Poks' interface in one window, and it turns your computer into a nest where they can work: run commands, read and write files, open things.

No Electron: [Tauri](https://tauri.app), Rust and your system's webview. The program weighs 10 MB (about 110 MB as an AppImage, which carries its libraries with it).

<p align="center">
  <img src="docs/welcome.png" alt="The welcome screen" width="100%">
</p>

> [!NOTE]
> Early days. Tested on Arch Linux. The interface is in French.

## Quick start

```bash
chmod +x Pokko-Nest.AppImage
./Pokko-Nest.AppImage
```

1. Enter the address of your Open-Pokko, sign in, choose a permission mode.
2. The interface opens in the same window, already signed in.
3. In a Pok's notebook, switch **Ordinateur** on.
4. Ask: *« Qu'est-ce qu'il y a dans mon dossier Téléchargements ? »*

To come back to the app's settings, use the laptop button at the top right, or press `Ctrl + ,`.

## You set the limits

<p align="center">
  <img src="docs/modes.png" alt="Choosing between Plan, Ask, Auto and No limit" width="100%">
</p>

The mode is chosen **on the computer**, and the computer enforces it. Neither the server nor a web page can change it.

| Mode | Looking | Changing things |
|---|---|---|
| **Plan** | allowed | refused: the Pok proposes a plan |
| **Demander** (default) | allowed | asks you every time |
| **Auto** | allowed | writes files in your home and runs a few read-only commands alone, asks for the rest |
| **Sans limite** | allowed | never asks |

Except in *Sans limite*, reading keys and passwords (`~/.ssh`, browser profiles, `.env`…) always asks.

Two switches: **Contrôle à distance** lets you type commands from the web interface (off by default), **En pause** stops everything.

<p align="center">
  <img src="docs/settings.png" alt="The settings: modes, remote control, pause and activity log" width="80%">
</p>

## Be careful

A Pok is an AI: it can be wrong, and a web page or a file it reads can try to trick it. Read what you approve, and keep *Sans limite* for a machine you can afford to break. Anyone who can sign in to your instance can use a connected computer, so use a strong password and HTTPS.

Would rather keep your machine out of it? Give your Poks [their own computer](https://github.com/open-pokko/pokko-burrow).

## Build

Needs Node, Rust and, on Linux, `webkit2gtk-4.1`.

```bash
npm install
npm run test    # permission rules
npm run dev
npm run build   # AppImage in src-tauri/target/release/bundle/
```

## Not yet

- Moving the mouse and typing on your screen
- Letting the Pok see your screen (screenshots are only shown to you)
- Windows and macOS builds

## License

[MIT](LICENSE)
