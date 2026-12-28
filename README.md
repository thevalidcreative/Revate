# Revate

Record your screen and get a polished video: smooth zooms, a clean cursor, click effects, backgrounds and captions. Everything runs on your own computer, on Windows, macOS and Linux.

**[Guides and help](https://revate.thevalidcreative.com)** · **[Download](https://github.com/thevalidcreative/Revate/releases/latest)**

## What it does

**Record**
- A whole screen, a window's area, or any part of the screen, at 30 or 60 frames per second
- Microphone, computer audio and webcam, each kept as a separate track
- Pause, resume, mark a moment, and stop from any app with a shortcut
- Screenshots that open in the same editor, and videos or pictures you already have
- Start and stop from the tray or with your own shortcuts, without opening a window
- A teleprompter that scrolls while you record
- Draw on the screen while recording: `Ctrl+Shift+5` takes the pen out, Shift draws an arrow, Ctrl a box, 1 to 4 pick a colour, and it all fades by itself
- A recording cut short by a crash is repaired the next time you open Projects

**Polish**
- Automatic zooms planned from your clicks and typing, or placed by hand
- Smart zooms that frame the whole button, form or menu you clicked, not just the pointer
- A redrawn cursor in five styles, with smoothing, motion blur, a press animation and a spotlight
- Ring, pulse and burst click effects, keyboard shortcut badges, click and typing sounds
- Gradients, colours or your own picture behind the recording, with padding, rounded corners, shadow and border
- A Mac, Windows or browser window drawn around the recording, with your own title or address
- A webcam bubble you can drag, which can shrink while the video zooms, with the room behind you blurred or removed
- Scenes that glide between layouts: webcam only, side by side, no webcam, or the recording turned in 3D
- Seven looks between clips: cut, fade, black, white, push, wipe and zoom
- Colour looks and correction for the recording and the webcam
- Text that fades, pops, slides or types itself, plus pictures, arrows, boxes, spotlights, blur and solid covers
- Music that repeats to fit, fades out, and gets quieter while someone speaks

**Save time**
- *Tighten the pace* speeds through waiting, long typing and dead air
- *Copy the text in this picture* reads the words out of any screenshot or moment of a video, for pasting elsewhere
- *Hide private details* reads the screen and covers keys, email addresses and card numbers. It can miss things, so check the result
- Captions written from speech, with translation to English
- A voiceover from typed text in 31 languages, made on your computer. It can also read your captions in place of your own voice
- Copies of a recording in 13 languages: speech, captions and callouts are translated and spoken on your computer, in time with the picture
- One recording to landscape, vertical, square, GIF, an illustrated step-by-step guide, a clickable web demo, one tall screenshot of a page you scroll through, and an SRT file

**Export** MP4, WebM, ProRes or GIF, up to 4K. The preview and the export are drawn by the same code, so they match.

## From the command line

Scripts and AI assistants can use recordings without opening a window:

```bash
revate list
```

```bash
revate export <recording> --format gif --size 540 --output demo.gif
```

`revate mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server, so an assistant such as Claude can edit your recordings, look at the result and export it. Add it to an assistant as a local server with the command `revate` and the argument `mcp`. Revate itself sends nothing, but the assistant sees the edits and pictures it asks for, and may send them to its own provider.

`revate help` lists everything. `<recording>` is an ID from `revate list`, or `latest`.

## Privacy

Recordings never leave your computer. Revate goes online only to download a caption, voice or text-reading model the first time you use that feature. It records *when* you typed, for zooms and pacing, but not which letters; only shortcuts such as Ctrl+C are kept by name.

## Known limits

- On Linux both X11 and Wayland work. On Wayland the desktop asks what to share each time, and:
  - Windows are recorded on their own, even when covered. To keep part of a screen, crop it in the editor.
  - Clicks are hidden from apps, so zooms follow where the pointer rests. To record clicks and shortcuts too, add your user to the `input` group (`sudo usermod -aG input $USER`) and log in again. Every app you run can then read the mouse and keyboard.
  - Stop from the recording bar or the desktop's screen sharing menu; shortcuts do not reach Revate there. In the desktop's keyboard settings, add ones that run `revate record`, `revate screenshot`, `revate pause` or `revate mark`.
  - Desktops that can only draw the pointer into the picture, such as Sway, record without pointer effects.
- "Window" records the place where the window is when you start, so keep it still and in front.
- Closing the window leaves Revate in the tray, ready to record. Turn that off in the settings, or quit from the tray menu. On a desktop without a tray, such as GNOME without an extension for it, Revate closes with its window.
- Drawing on the screen needs X11 with a compositor on Linux, which most desktops have on. The pencil is missing where it cannot work.
- On Linux the control bar cannot be hidden from the video, so when you record the whole screen it starts minimised. The teleprompter shows up too if it is over the part you record.
- The cursor only changes shape over links and text on Windows and Linux.

## Download

Get the installer for Windows, Linux, or a Mac with an Apple or Intel chip from the [latest release](https://github.com/thevalidcreative/Revate/releases/latest), and see [INSTALL.md](./INSTALL.md) for the first start.

## Build it yourself

You need [Node.js](https://nodejs.org) 22, [pnpm](https://pnpm.io), [Rust](https://rustup.rs), CMake and Clang, plus [Tauri's system packages](https://v2.tauri.app/start/prerequisites/). On Linux also install `ffmpeg`, `libasound2-dev`, `libpulse-dev` and `libpipewire-0.3-dev`.

```bash
pnpm install
```

```bash
pnpm tauri dev
```

To make an installer:

```bash
pnpm tauri build
```

Every push that passes all tests becomes a release. Start commit messages with `feat:` for a new feature (0.2.0 → 0.3.0) or `fix:` for a fix (0.2.0 → 0.2.1); the messages are also the release notes. Changes marked `docs:`, `ci:` or `test:` wait for the next release.

## Tests

```bash
cd src-tauri && cargo test
```

`scripts/test-linux-desktop.sh` starts a virtual desktop and records it for real. GitHub Actions does the same on Windows, macOS and Linux for every push.

## How it fits together

| Part | Job |
|------|-----|
| `src/` | The interface (React, TypeScript) |
| `src-tauri/src/capture`, `audio`, `input` | Recording the screen, sound and pointer |
| `src-tauri/src/edit.rs` | The edit: one JSON file next to each recording |
| `src-tauri/src/plan.rs`, `motion.rs`, `timeline.rs` | Working out zooms, movement and cuts |
| `src-tauri/src/target.rs` | Finding the button, field or panel under a click |
| `src-tauri/src/render`, `export.rs` | Drawing frames and writing files |
| `src-tauri/src/scroll.rs` | Joining a scrolled page into one picture |
| `src-tauri/src/ai` | Captions, voiceover, reading text and finding private details, on the device |
| `website/` | The documentation at [revate.thevalidcreative.com](https://revate.thevalidcreative.com): `npm install`, then `npm run dev` |

## License

MIT, see [LICENSE](./LICENSE). Parts made by others are listed in [THIRD_PARTY.md](./THIRD_PARTY.md).
