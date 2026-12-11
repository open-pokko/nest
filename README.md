# Pokko Nest

The desktop client of [Open-Pokko](https://github.com/open-pokko/open-pokko). It turns your computer into a nest where your Poks can work: run commands, read and write files, open things and take screenshots.

Built with [Tauri](https://tauri.app) (Rust and the system webview, no Electron).

> Early stage. Tested on Arch Linux. The interface is in French.

## Use it

1. Download or build `Pokko-Nest.AppImage`, then `chmod +x Pokko-Nest.AppImage && ./Pokko-Nest.AppImage`.
2. Follow the welcome screens: instance address, sign in, choose a permission mode.
3. The web interface opens in the same window, already signed in. In a Pok's notebook, switch **Ordinateur** on.

To come back to the computer's settings, use the laptop button at the top right, or press `Ctrl + ,`.

## Permissions

The mode is chosen **on the computer**, and the computer enforces it. The server cannot change it.

| Mode | Looking | Changing things |
|---|---|---|
| **Plan** | allowed | refused: the Pok proposes a plan |
| **Demander** (default) | allowed | asks you every time |
| **Auto** | allowed | writes files in your home and runs a few read-only commands alone, asks for the rest |
| **Sans limite** | allowed | never asks |

Except in *Sans limite*, reading keys and passwords (`~/.ssh`, browser profiles, `.env`…) always asks.

Two switches: **Contrôle à distance** lets you type commands from the web interface (off by default), **En pause** stops everything.

## Be careful

A Pok is an AI: it can be wrong, and a web page or a file it reads can try to trick it. Read what you approve, and keep *Sans limite* for a machine you can afford to break. Anyone who can sign in to your instance can use a connected computer, so use a strong password and HTTPS.

## Build

Needs Node, Rust and, on Linux, `webkit2gtk-4.1`.

```bash
npm install
npm run test    # permission rules
npm run dev
npm run build   # AppImage in src-tauri/target/release/bundle/
```

## Not yet

- Moving the mouse and typing on screen
- Letting the Pok see the screenshots (today they are only shown to you)
- Windows and macOS builds

## License

MIT
