<p align="center">
  <img src="docs/banner.png" alt="Pokko Nest: let your Poks work on your computer, with the limits you choose" width="100%">
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MITNC--1.0-18181c?style=flat-square&labelColor=35353b" alt="MITNC-1.0 license"></a>
  <img src="https://img.shields.io/badge/Tauri-2-18181c?style=flat-square&labelColor=35353b" alt="Tauri 2">
  <img src="https://img.shields.io/badge/Linux%20·%20Windows%20·%20macOS-18181c?style=flat-square" alt="Linux, Windows and macOS">
  <img src="https://img.shields.io/badge/status-early-18181c?style=flat-square&labelColor=35353b" alt="Early stage">
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#you-set-the-limits">Permissions</a> ·
  <a href="#be-careful">Safety</a> ·
  <a href="#build">Build</a>
</p>

---

The desktop app of [Open-Pokko](https://github.com/open-pokko/open-pokko). It is your Poks' interface in one window, and it turns your computer into a nest where they can work: run commands, read and write files, open things, and, if you allow it, see your screen and use the mouse and keyboard.

No Electron: [Tauri](https://tauri.app), Rust and your system's webview. The program weighs 10 MB (about 110 MB as an AppImage, which carries its libraries with it).

<p align="center">
  <img src="docs/welcome.png" alt="The welcome screen" width="100%">
</p>

> [!NOTE]
> Early days. Tested on Arch Linux; the Windows and macOS apps are built and tested automatically, but nobody has lived with them yet.

## Quick start

Download the file for your system from the [latest release](https://github.com/open-pokko/nest/releases/latest):

| System | File |
|---|---|
| Linux | `Pokko-Nest-Linux-x86_64.AppImage` (or `arm64`), or the `.deb` |
| Windows | `Pokko-Nest-Windows-x86_64.exe` (or `arm64`) |
| macOS, Intel and Apple Silicon | `Pokko-Nest-macOS-universal.dmg` |

On Linux, make it executable: `chmod +x Pokko-Nest-*.AppImage`.

The apps are not signed yet, so your system warns you the first time. On Windows: **More info**, then **Run anyway**. On macOS: try to open it once, then **System Settings → Privacy & Security → Open Anyway**.

### What works where

| | Linux | macOS | Windows |
|---|:-:|:-:|:-:|
| The interface, commands and files | ✅ | ✅ | ✅ |
| Files between your computer and the conversation | ✅ | ✅ | ✅ |
| The Poks' browser, filling forms and attaching files in one go | ✅ | ✅ | not yet |
| Opening an application by its name | ✅ | ✅ | not yet |
| Screenshots, mouse and keyboard | ✅ | not yet | not yet |
| The screen read as text, clicking on a word (with [Tesseract](https://github.com/tesseract-ocr/tesseract)) | ✅ | not yet | not yet |
| Icon near the clock, notifications, start with the computer | ✅ | ✅ | ✅ |

On GNOME, the icon near the clock needs the *AppIndicator* extension; without it, start Pokko Nest again from your menu to bring its window back.

### First steps

1. Enter the address of your Open-Pokko, sign in, choose a permission mode.
   Over the internet the address must be in https. At home and on [Tailscale](https://tailscale.com) http is fine (Tailscale encrypts everything between your machines): write just the name of the machine, like `work`, and Nest finds Open-Pokko on it (add the port if it isn't the usual one: `work:7531`). The machines of your Tailscale are suggested under the field.
2. The interface opens in the same window, already signed in.
3. In a Pok's notebook, switch **Computer** on.
4. Ask: *“What's in my Downloads folder?”*

To change what your Poks may do here, use the laptop button at the bottom left, or press `Ctrl + ,`. The settings open in a small window above the conversation; `Esc` closes it.

### Several Open-Pokkos

Yours at home, a friend's, one for work: in the settings, **Add an Open-Pokko**. They all stay connected at the same time, and **each one has its own permissions**: giving *No limits* to one changes nothing for the others. Pick one in the list to see its settings or open it in the window. Each can be paused on its own, say the one from work in the evening; **Pause all** stops everything.

Your server moved? **Change the address** keeps the connection and the settings, as long as it is the same Open-Pokko.

They share the Poks' browser: the accounts you sign in to there are available to every Open-Pokko you lend it to.

## You set the limits

<p align="center">
  <img src="docs/modes.png" alt="Choosing between Plan, Ask, Auto and No limits" width="100%">
</p>

The mode is chosen **on the computer**, and the computer enforces it. Neither the server nor a web page can change it.

| Mode | Looking | Changing things |
|---|---|---|
| **Plan** | allowed | refused: the Pok proposes a plan |
| **Ask** (default) | allowed | asks you every time |
| **Auto** | allowed | writes files in your home and runs a few read-only commands alone, asks for the rest |
| **No limits** | allowed | never asks |

Except in *No limits*, reading keys and passwords (`~/.ssh`, browser profiles, `.env`…) always asks.

Three switches, all off by default:

- **Browser**: your Poks browse the web in a window you can watch (see below).
- **Mouse and keyboard**: your Poks see your screen and drive it (see below).
- **Remote control**: you type commands from the web interface.

And a button, **Pause**: nothing runs at all until you resume.

### A safety net

Who can tell what `find … -exec` is about to do? So on Linux, when a command would ask you, Nest first **tries it away from your files**: nothing is really touched, and the card says what would change (“Deletes 12 files”, “Moves 7 items”). You decide on consequences, not on a command.

And what a Pok deletes, moves, rewrites or creates is **kept aside for 7 days**. Regret it? Press *Undo*, under the answer, in the Journal of Open-Pokko or in the activity log of Nest, or just say “undo that”. What you changed yourself since then is left alone, and named.

- **It is not a promise.** A command can behave differently for real: it finds the Internet, other files a minute later, or notices that it is being tried. The modes above decide, the trial only informs.
- The trial has no Internet, no keys nor passwords, and can't reach your open programs or the services of the computer. A command that needs them stops early, and the card says so. It lasts at most 6 seconds.
- Undoing covers the files the trial saw change, and those a Pok writes itself: up to 2 GB for one action, 5 GB in all. Not an email that left, nor an installed package.
- What is kept is readable by you only, and takes room until it is forgotten. Turn off **Safety net** in the settings to get it back at once.
- Trying needs [bubblewrap](https://github.com/containers/bubblewrap) 0.11 or later. Without it, or on macOS and Windows, the card is the same as before, and only the files a Pok writes itself can be undone.

<p align="center">
  <img src="docs/settings.png" alt="The settings: modes, what you lend to your Poks, pause and activity log" width="60%">
</p>

## Browser

Switch on **Browser** and ask a Pok to look something up: a browser window opens and you watch it work. It uses the Chrome, Chromium, Brave or Edge you already have.

The Pok doesn't need to see the screen. It reads the page as text, with every button, link and field numbered, so **any model that can use tools** works, and it never misses a click.

The window has **its own empty profile**: not your accounts, cookies or passwords. Click **Sign in to my accounts** and sign in to the sites you want to trust it with, and it stays signed in. Your Poks can't use it to open your Open-Pokko instance.

A captcha, a password or a code sent to your phone? The Pok pauses and asks you: do it in the window, click **Done**, and it carries on. When it has finished answering, the window closes, unless you asked it to leave the page up.

| Mode | What it can do |
|---|---|
| **Plan** | read the page that is already open |
| **Ask** | asks before opening, clicking or typing |
| **Auto** | browses alone, asks before sending, paying, deleting or signing in |
| **No limits** | never asks |

*Auto* recognises risky buttons by their label and their form. It is a good guard, not a perfect one.

A Pok can also fill a whole form in one go, by the names of its fields, and attach a file of your computer to it. Attaching a file always asks, except in *No limits*.

## Files

A Pok can hand you a file of your computer in the conversation (the last download, or a file you name), and put a file of the conversation in your `Documents` folder, without ever replacing one of yours. Both follow the mode like reading and writing files; keys and passwords always ask, except in *No limits*.

## Mouse and keyboard

Switch on **Mouse and keyboard** and your system asks you to share a screen and allow remote control. From then on a Pok can take screenshots, click, type and scroll: ask it to look something up and watch it do it.

It goes through the desktop's official remote control portal, so your system shows when it is active and you can stop it from there, or with the switch.

> [!WARNING]
> **Your screenshots are sent to your AI provider**, with everything visible on them. And a Pok holding the mouse can do whatever you can, including clicking on permission buttons. Close what is private, stay in front of the screen, and turn the switch off when you're done.

Clicking follows the mode like any other change: *Ask* and *Auto* ask before each one, which gets tedious fast, and approving moves the focus to your browser. In practice this is for *No limits*, while you watch.

With several monitors, mouse control does not work yet.

**Models that don't read images** work too, on Linux: install [Tesseract](https://github.com/tesseract-ocr/tesseract) (`tesseract` and `tesseract-data-eng` on Arch, `tesseract-ocr` on Debian and Ubuntu, plus your language) and a Pok reads your screen as text, then clicks on a word (“click on Next”) instead of a position. A Pok can also open an application by its name, or bring it forward: this one doesn't need the switch, and follows the mode like opening a page.

## In the background

Closing the window doesn't stop Pokko Nest: it stays near the clock, so your Poks keep their access. From the icon: open the window, pause or resume, see the mode, and **Quit**, the only thing that stops it. In the settings, **Start with the computer** (off by default) starts it hidden at login.

When a Pok needs your permission, or waits for you in its browser (a captcha, a code), and the window isn't in front, your system shows a notification: click it to come back to the request. Nothing is notified for what is done without asking.

## Be careful

A Pok is an AI: it can be wrong, and a web page or a file it reads can try to trick it. Read what you approve, and keep *No limits* for a machine you can afford to break. Anyone who can sign in to your instance can use a connected computer, so use a strong password and HTTPS.

Would rather keep your machine out of it? Give your Poks [their own computer](https://github.com/open-pokko/burrow).

## Build

Needs Node, Rust and, on Linux, `webkit2gtk-4.1`.

```bash
npm install
npm run test    # permission rules
npm run dev
npm run build   # AppImage in src-tauri/target/release/bundle/
```

On Windows and macOS, build with `npx tauri build`.

Publishing a GitHub release tagged `v1.2.3` builds every system with that version and attaches the files.

## Contributing

Issues and pull requests are welcome: start with the [guide](https://github.com/open-pokko/.github/blob/main/CONTRIBUTING.md). Found a security problem? [Report it privately](https://github.com/open-pokko/.github/blob/main/SECURITY.md).

## Not yet

- Mouse control with several monitors
- The browser on Windows, screenshots and mouse on Windows and macOS
- The screen as text on macOS and Windows, and the list of open windows on Wayland (X11 needs `wmctrl`)
- Opening an application by its name on Windows
- Signed apps

## License

[MITNC-1.0](LICENSE): MIT-style terms for everyone except Anthropic, PBC. It is source-available, not an OSI-approved open source license. Third-party code keeps its own license, and versions published before this change stay under MIT.
