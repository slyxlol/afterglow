<p align="center"><img src="docs/banner.jpg" alt="The quick menu in the corner of a game. Clip your favorite moments."></p>

<h1 align="center">Afterglow</h1>

<p align="center">A tiny clipping tool for Windows. It keeps your last minute ready, and one key saves it.</p>

<p align="center"><b><a href="https://github.com/slyxlol/afterglow/releases/latest/download/Afterglow.exe">Download Afterglow.exe</a></b></p>

<p align="center"><img src="docs/app.png" width="800" alt="The clips page of Afterglow"></p>

## What it does

- Saves your last minute with one key, or anything from 5 seconds to 20 minutes
- Records for as long as you want
- Opens a quick menu with bubbles when you hold a key, or when you push your mouse into the corner of a screen
- Lets you bookmark a moment and find it again while trimming
- Trims clips inside the app
- Takes screenshots
- Keeps your PC sound and your mic, or only the sound of the game
- Makes a small copy of a clip for Discord
- Tells you when your clips take up too much space

It doesn't need an account and doesn't send anything anywhere.

## The quick menu

Hold one key, move to a bubble and let go.

<p align="center"><img src="docs/menu.webp" width="700" alt="The quick menu opening over a game"></p>

## How light is it?

Measured next to OBS on one PC (Ryzen 7 5800X3D, RX 9060 XT). Both recorded the same screen at the same time, with a 60 second replay at 1080p, 60 FPS and 20 Mbps.

| | Afterglow | OBS |
|---|---|---|
| App size | 1.2 MB | 471 MB |
| CPU | 0.31% | 0.65% |
| RAM | 179 MB | 227 MB |

Most of the RAM is the replay itself. This was one test on the desktop, so your PC and your games will give other numbers.

## Keys

You can change every key on the *Keys* page.

| Key | |
|---|---|
| Ctrl+F10 | Save the last minute |
| Ctrl+F9 | Start or stop a recording |
| Ctrl+F8 | Turn Afterglow on or off |
| Ctrl+F7 | Copy the last clip for Discord |
| Ctrl+F6 | Mic on or off |
| Ctrl+F11 | Screenshot |
| Ctrl+` | Quick menu |

<p align="center">
  <img src="docs/video.png" width="32%" alt="The video page">
  <img src="docs/sound.png" width="32%" alt="The sound page">
  <img src="docs/keys.png" width="32%" alt="The keys page">
</p>

## Install

1. [Download Afterglow.exe](https://github.com/slyxlol/afterglow/releases/latest/download/Afterglow.exe) and put it in a folder of its own, not in Program Files. It keeps its settings and clips there.
2. Open it. It's on right away.

Windows may say "Windows protected your PC", because the app is new and not signed. You can read all of the code here first, or [build it yourself](BUILDING.md).

To remove it, turn off *Start with Windows*, quit it and delete the folder.

## Updates

When the code here changes, GitHub builds a new `Afterglow.exe` from it and posts it as a [release](https://github.com/slyxlol/afterglow/releases). The download link above always gives you the newest one.

The app doesn't update itself. To update, quit it and put the new `Afterglow.exe` over the old one. Your settings and clips stay.

## Good to know

- It needs 64-bit Windows 10 (version 2004 or newer) or Windows 11.
- It uses the video encoder of your graphics card.
- The quick menu may not show in games that use exclusive fullscreen. Use borderless there.

## Made by

[slyxlol](https://github.com/slyxlol) and [Claude](https://claude.com/claude-code)

## License

[MIT](LICENSE). See also the [third-party notices](THIRD-PARTY.md).
