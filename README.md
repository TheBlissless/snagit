# snagit

[![Platform](https://img.shields.io/badge/platform-Windows%2010%2B-0078D6)](https://github.com/TheBlissless/snagit)
[![Language](https://img.shields.io/badge/language-Rust-dea584)](https://github.com/TheBlissless/snagit)
[![Version](https://img.shields.io/badge/version-0.2.0-blue)](https://github.com/TheBlissless/snagit)

A lightweight, single-executable screen capture tool for Windows, written in Rust on top of raw Win32/GDI — no GUI framework, no Electron, no runtime dependencies.

Press the hotkey (default **Ctrl+Alt+S**): your displays *freeze* into a still frame, a floating toolbar appears, and you pick what to grab — a rectangle, a freehand shape, a monitor, the whole desktop, a color, or text via built-in OCR. The shot is saved to your Screenshots folder **and** copied to the clipboard in one step.

## Features

- **Frozen-screen workflow** — the moment you trigger a capture, every display is snapshotted into a dimmed still frame, so nothing shifts under your cursor while you select.
- **Six capture modes**
  - **Rectangle** — drag a box, with a live brightened preview of what you're grabbing.
  - **Freehand** — draw any shape; the area inside your stroke is cropped.
  - **One Display** — hover a monitor (it highlights), click to capture it.
  - **All Displays** — one click captures the entire multi-monitor desktop.
  - **Color picker** — pick a pixel, get `#RRGGBB` on your clipboard; the toast shows a swatch of the picked color and the session ends.
  - **Copy Text** — drag a box around text; Windows OCR runs and the result opens in an editable text panel.
- **Save + copy in one action** — every screenshot lands in your Windows *Screenshots* folder and on the clipboard simultaneously. A toast with a thumbnail confirms it; click the toast to open the file.
- **Multi-monitor aware** — enumerates the full virtual desktop (positions and sizes of every monitor) and is per-monitor DPI aware, so captures come out at native resolution.
- **Live/frozen color picking** — in Color mode the pill shrinks to *Back / Freeze / Exit*. Unfreeze samples the live desktop; re-freeze recaptures a fresh frame. The toggle is debounced (500 ms) so rapid clicking can't corrupt the session state.
- **Icon toolbar** — the floating pill's mode buttons are dedicated `.ico` glyphs from `assets\` (square, freehand, single display, multi display, color picker, OCR, close), loaded at 28×28 with short text fallback when the assets folder is missing.
- **Zero dependencies at runtime** — one static `snagit.exe`; all UI (layered windows, anti-aliased rounded corners, the toolbar) is drawn pixel-by-pixel in Rust.

## Capture modes

| Mode | How you use it | Result |
| --- | --- | --- |
| Rectangle | Drag a box | PNG of the selection |
| Freehand | Draw around an area | PNG cropped to your stroke |
| One Display | Hover a monitor, click | PNG of that monitor |
| All Displays | Click anywhere | PNG of the whole virtual desktop |
| Color | Hover, then click a pixel | `#RRGGBB` (plus RGB values) on the clipboard, with a color swatch on the toast |
| Copy Text | Drag a box around text | OCR text in an editable panel, ready to copy |

## Keyboard & mouse reference

| Input | Action |
| --- | --- |
| `Ctrl+Alt+S` (default, configurable) | Start a capture session |
| `Esc` | Cancel — from the color picker, first Esc returns to the selection screen |
| Drag on the frozen screen | Make a selection (Rectangle / Freehand / Copy Text) |
| Drag the pill by its top/bottom edge | Move the toolbar out of your way |
| Click the toast | Open the saved screenshot in your default viewer |

## Configuration

Right-click the tray icon for:

- **Run on Startup** — toggle autostart (per-user registry).
- **Set Hotkey** — press any modifier + key combination to rebind the capture hotkey.
- **Exit**

## Install

Grab the latest build from the [Releases](../../releases) page:

- **`snagit-setup-win64.exe`** — Inno Setup installer: Start menu shortcut, optional launch after install, clean uninstaller.
- **`snagit-portable-win64.zip`** — portable build: unzip anywhere and run `snagit.exe`.

Or build it yourself (next section).

> **OCR note:** Copy Text uses the Windows OCR engine. If it reports no text, add the OCR component for your language under *Settings → Time & language → Language* (choose the language and enable its optical character recognition / basic typing extras).

## Build from source

Prerequisites:

- Windows 10 (1809+) or 11, x64
- [Rust](https://rustup.rs/) (stable; 1.85+ for edition 2024) with the MSVC toolchain

```console
git clone https://github.com/TheBlissless/snagit.git
cd snagit
cargo build --release
```

The executable lands in `target\release\snagit.exe` — a single self-contained binary with the icon embedded at build time.

To produce the installer, install [Inno Setup 6](https://jrsoftware.org/isinfo.php) and compile `installer\snagit.iss` (e.g. `iscc installer\snagit.iss`); the setup exe is written to `dist\snagit-setup-win64.exe`.

## How it works

1. The global hotkey fires on the hidden tray window's message loop.
2. Every display is captured via GDI into one virtual-desktop bitmap; a dimmed copy becomes a topmost overlay, freezing the screen visually.
3. The floating pill (a `WS_EX_LAYERED` window) offers the modes; each mode reads its selection from the frozen pixels — no re-capture needed while you choose.
4. On commit, the cropped image is saved as a timestamped PNG to the Screenshots known folder (created if missing), placed on the clipboard as a DIB, and confirmed by a bottom-right toast with a preview thumbnail.
5. In Color mode a low-level mouse hook tracks the cursor: a hint window follows it showing the hex code, and the next click copies the color, shows it as a swatch on the toast, and ends the session.

## Project structure

| Path | Responsibility |
| --- | --- |
| `src/main.rs` | Process entry: DPI awareness, tray window, message loop, hotkey dispatch |
| `src/session.rs` | The capture session: frozen overlay, floating pill, all modes, color picker, text result panel, toasts |
| `src/capture.rs` | GDI screen capture, monitor enumeration, clipboard (image / text), Screenshots folder, pixel sampling |
| `src/ocr.rs` | Windows.Media.Ocr wrapper: image in, recognized text out |
| `src/systray.rs` | Tray icon and menu, hotkey configuration, run-on-startup (registry) |
| `assets/` | App icon plus the per-button toolbar `.ico` glyphs (square, freehand, singledisplay, multidisplay, colorpicker, ocr, x) loaded by the pill at runtime |
| `installer/` | Inno Setup script for the setup exe |
