<h1 align="center">Hookshot</h1>

<p align="center">
  <b>Upload, edit, read or translate a snip</b> from a small popup, right after you take it with Snipping Tool.
</p>

<p align="center">
  <a href="https://github.com/Sirye8/hookshot/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/Sirye8/hookshot?label=release"></a>
  <a href="LICENSE"><img alt="License: GPL-3.0" src="https://img.shields.io/badge/license-GPL--3.0-blue"></a>
  <a href="https://github.com/Sirye8/hookshot/releases"><img alt="Downloads" src="https://img.shields.io/github/downloads/Sirye8/hookshot/total"></a>
  <img alt="Windows 11" src="https://img.shields.io/badge/platform-Windows%2011-lightgrey">
</p>

<p align="center">
  <a href="#why">Why</a> ·
  <a href="#highlights">Highlights</a> ·
  <a href="#install">Install</a> ·
  <a href="#usage">Usage</a> ·
  <a href="docs/user-guide.md">User guide</a>
</p>

<p align="center">
  <img alt="The Hookshot popup after an upload, with the link copied" src="docs/images/popup-done.png" width="392">
</p>

## Why

To share a screenshot you normally open a website, find the file, upload it and copy the link. Hookshot turns that into one click, and you keep using Snipping Tool as before. If you ignore the popup, it goes away and your snip is still on the clipboard.

Nothing is uploaded until you press **Upload**, unless you tell Hookshot to do it by itself.

## Highlights

- **One click to a link.** The snip stays on your clipboard while it uploads. The link replaces it once the upload has finished.
- **Six places to upload to.** kappalol, Litterbox, tmpfiles.org, Catbox, ImgBB or your own server. A second service can step in when the first one fails.
- **Uploads that delete themselves.** Set a time for all uploads or for a single one.
- **An editor that opens fast.** Crop, draw, highlight, add arrows, text and numbered steps, or hide things. Your original file isn't touched unless you ask for that.
- **Text you can select.** See the text Windows finds in a picture, select it on the picture itself and copy it.
- **Translation on the picture.** The translated text is drawn where the original was. Google, MyMemory or DeepL.
- **Pastes as a picture and as a file.** Paste a snip into a chat or straight into a folder.
- **Themes.** Eight of them, including OLED black, or it follows Windows. You can change the blur, transparency, accent colour and popup layout too.
- **A glass look, if you want it.** The smooth look has blurred glass, round shapes and springy motion, in the style of the taskbar replacement [smooth](https://github.com/fursonek/smooth). If you use smooth, Hookshot can match your settings. It's off until you turn it on, and then every open window changes over while you watch.
- **A popup that snaps into place.** It can slide in, fade in, or shoot out of the edge of the screen as a small drop that grows to its full size.
- **Small.** It's a single 1.5 MB program that waits in the tray. Hookshot itself has no account, ads or tracking.

<p align="center">
  <img alt="The editor with numbered steps, a highlight and an arrow" src="docs/images/editor.png" width="49%">
  <img alt="The text preview showing the snip translated into Portuguese" src="docs/images/translated.png" width="49%">
</p>

<p align="center">
  <img alt="The popup in the smooth look, dark and light" src="docs/images/popup-smooth.png" width="80%">
</p>

## Install

1. Download `Hookshot-1.2-setup.exe` from the [latest release](https://github.com/Sirye8/hookshot/releases/latest) and run it. It installs for your account only and needs no administrator rights.
2. Windows may say it doesn't know the program, because it isn't signed. Choose **More info**, then **Run anyway**.
3. Take a snip with **PrtSc** or **Win + Shift + S**. The popup shows up in the corner.

**No installation wanted?** Download `Hookshot-1.2-portable.zip`, unpack it and start `Hookshot.exe`. Its settings stay in that folder.

**Updating?** Run the new setup file. Your settings and list of uploads stay.

**Removing it?** Use Windows' list of installed apps. This also brings back Snipping Tool's own notification if Hookshot turned it off.

Hookshot needs 64-bit Windows 11. It may work on Windows 10, but that hasn't been tested.

## Usage

Take a snip with **PrtSc**, **Win + Shift + S** or the Snipping Tool app, or press **Win + PrtSc** for the whole screen. Then use the popup:

| Button | What it does |
| --- | --- |
| **Upload** | Uploads the snip and copies the link. The arrow next to it lets you pick another service or a deletion time for this upload. |
| **Edit** | Opens the editor. Press **Ctrl + Enter** when you're done. |
| **Copy text** | Shows the text in the picture so you can select, copy or translate it. |
| **Pin on top** | Keeps the snip floating above your other windows. |

You can also drag the picture out of the popup into a folder or a chat. If you'd rather swipe the popup away by its picture, change **Dragging the picture** under **Popup**.

Click the tray icon to see your uploads and change settings. There's a search box at the top if you can't find something. If you hide the tray icon, open Hookshot again to get back to the window.

## Documentation

| Guide | Contents |
| --- | --- |
| [User guide](docs/user-guide.md) | The popup, upload services, the editor, text and translation, files, shortcuts, privacy and common problems |
| [Build from source](docs/build.md) | What you need, tests and making the release files |

## License

[GNU General Public License v3.0](LICENSE).

<details>
<summary>Third-party notices</summary>

Hookshot is built with serde, serde_json, itoa, zmij, memchr and windows-rs, all used under the MIT License. The smooth look is based on code from [smooth](https://github.com/fursonek/smooth), also under the MIT License. See [NOTICE](NOTICE) and the [licenses](licenses) folder.

kappalol, Litterbox, Catbox, tmpfiles.org, ImgBB, Google Translate, MyMemory and DeepL are services run by others. They didn't make Hookshot and don't endorse it. The same goes for the people behind smooth.

</details>
