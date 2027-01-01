<div align="center">

<img src="assets/icon.png" width="96" height="96" alt="QuickConvert Icon" />

# QuickConvert

**Offline file conversion directly from the classic Windows right-click menu**

[![Latest Release](https://img.shields.io/github/v/release/overflowd/QuickConvert?style=flat-square&label=Release&labelColor=0D0E10&color=E05A2B)](https://github.com/overflowd/QuickConvert/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/overflowd/QuickConvert/ci.yml?branch=main&style=flat-square&label=CI&labelColor=0D0E10)](https://github.com/overflowd/QuickConvert/actions/workflows/ci.yml)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-1D2026?style=flat-square&labelColor=0D0E10)](https://github.com/overflowd/QuickConvert/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-1D2026?style=flat-square&labelColor=0D0E10)](LICENSE)

Right-click any file in File Explorer, choose **Convert to ▸ `<format>`**, and the output appears next to the original — no console flash, no background clutter, no uploads.

[**Download Installer (`v0.4.2`)**](https://github.com/overflowd/QuickConvert/releases/latest) · [Portable ZIP](https://github.com/overflowd/QuickConvert/releases/latest)

<br />

<img src="assets/demo.gif" width="720" alt="QuickConvert right-click conversion demo in Windows File Explorer" />

</div>

---

## Overview

| Area | Behavior |
| --- | --- |
| **Native Rust core (single executable)** | Starts fast on `iced 0.14` (`wgpu` + `tiny-skia` fallback), stays silent on the taskbar by default, and never flashes a `cmd.exe` window. |
| **Local and private** | Files never leave your PC. No uploads, no watermarks, no size limits, no accounts, no telemetry. |
| **Explorer-safe per-user setup** | Registers in `HKCU` Registry with no Administrator prompt and no DLL injection into `explorer.exe`. |
| **Non-destructive by default** | Writes atomically beside the original (`photo (1).png` on name collision) and leaves source files intact unless Recycle Bin cleanup is enabled. |
| **Small install + on-demand engines** | Core formats work offline out of the box; heavier tools (FFmpeg, LibreOffice, Poppler, ImageMagick) download once on first use with SHA-256 verification. |

> [!NOTE]
> **Windows 10 vs. Windows 11 classic menu**
> - **Windows 10:** **Convert to ▸** appears directly in the top-level right-click menu.
> - **Windows 11:** **Convert to ▸** appears under **Show more options** (or via <kbd>Shift</kbd>+<kbd>F10</kbd> / <kbd>Shift</kbd> + right-click).
> - **Multi-file batches:** Select up to 15 files of the same extension to convert them in one batch (15 is Windows Explorer's static-verb selection cap). Selecting multiple images and choosing `PDF` outputs one PDF per image (`1-to-1`).

---

## Supported Formats

| Category | Formats | Engine Tier |
| --- | --- | --- |
| **Images** | `JPG`, `PNG`, `WebP`, `AVIF`, `BMP`, `GIF`, `TIFF`, `ICO` (in & out)<br>`HEIC/HEIF`, `SVG`, `PSD` (input-only) · `PDF` (output from any image) | Tier 1 built-in (`AVIF` input, `HEIC/HEIF`, `PSD` via on-demand ImageMagick) |
| **Documents & Data** | `DOC` ↔ `DOCX` · `DOC/DOCX/XLS/XLSX/PPT/PPTX/ODT/ODS/ODP/RTF` → `PDF`<br>`PDF` → `PNG`, `JPG`, `WebP`, `TXT` · `MD` ↔ `HTML` ↔ `TXT` · `JSON` ↔ `YAML` ↔ `CSV` ↔ `XML` | Tier 1 (Text/Data/`PDF→TXT`) · Tier 2 (Installed MS Office) · Tier 3 (LibreOffice / Poppler) |
| **Audio & Video** | Video: `MP4`, `MKV`, `MOV`, `WebM`, `AVI` (video ↔ video, → `GIF`, or extract to any audio)<br>Audio: `MP3`, `WAV`, `FLAC`, `OGG`, `M4A`, `AAC`, `OPUS` | Tier 3 (On-demand FFmpeg) |
| **Archives** | `ZIP`, `7Z`, `TAR`, `TAR.GZ` (`.tar.gz`, `.tgz`, `.gz`) | Tier 1 built-in |

> [!TIP]
> **Multi-page, multi-frame, and `.gz` output rules**
> - **Multi-page / multi-frame outputs** (`PDF → PNG/JPG/WebP` with 2+ pages, or animated `GIF`/`TIFF → PNG/JPG`) write zero-padded files (`page-001.png`, `frame-001.png`) into a sibling subfolder (`doc\`, `doc (1)\`). Single-page and single-frame outputs write directly beside the original.
> - **`.tar.gz` / `.gz` handling:** Because Windows `SystemFileAssociations` matches only the final extension, QuickConvert registers `.tgz` and `.gz` for input, detects `.tar`-wrapped `.gz` streams at runtime, and repacks plain single-file `.gz` archives (such as `app.log.gz`) into `ZIP`, `7Z`, or `TAR`.

---

## Offline Privacy & Engine Architecture

Network access is used only when checking for app updates or downloading a missing Tier 3 engine. Each external tool is fetched directly from its official upstream release, pinned in [`engines.json`](engines.json), and verified with SHA-256 before extraction:

| Tier | Engine | Scope | Download Size |
| --- | --- | --- | --- |
| **Tier 1 — Built-in** | Pure Rust (`quickconvert.exe`) | Images (`JPG/PNG/WebP/BMP/GIF/TIFF/ICO/SVG/AVIF out/→PDF`), `PDF→TXT`, `MD/HTML/TXT`, `JSON/YAML/CSV/XML`, `ZIP/7Z/TAR/TAR.GZ` | `0 MB` (included) |
| **Tier 2 — Host OS** | Installed Microsoft Office (hidden COM) | `DOC ↔ DOCX`, `DOC/DOCX/XLS/XLSX/PPT/PPTX/ODT/ODS/ODP/RTF → PDF` | `0 MB` (uses existing Office) |
| **Tier 3 — On-Demand** | FFmpeg `9.1` (GyanD/codexffmpeg) | Audio and video conversions | `~35 MB` (one-time) |
| **Tier 3 — On-Demand** | LibreOffice `26.8.3.1` (The Document Foundation) | Office/ODF/RTF fallback when MS Office is absent | `~359 MB` (one-time) |
| **Tier 3 — On-Demand** | Poppler `26.09.0-0` (`pdftoppm`, poppler-windows) | `PDF → PNG / JPG / WebP` | `~42 MB` (one-time) |
| **Tier 3 — On-Demand** | ImageMagick `7.1.2-37` (ImageMagick/ImageMagick) | `AVIF`, `HEIC/HEIF`, and `PSD` inputs | `~12 MB` (one-time) |

All external CLI processes launch strictly with `CREATE_NO_WINDOW` and live in `%LocalAppData%\QuickConvert\engines\`.

---

## Visibility Modes & Settings

Open **QuickConvert** from the Start Menu, from **Settings...** inside the context menu, or by running `quickconvert.exe`. Configuration is stored in `%AppData%\QuickConvert\config.json`:

- **Language:** `English` (default), `Türkçe`, or `System Default` (auto-detects Windows locale with English fallback).
- **Forged Instrument Dark UI (`iced 0.14`):** Rebuilt on `iced 0.14` (`tiny-skia` software 2D renderer, zero GPU/RDP quirks) with an Obsidian Black and Rust Orange palette, native Windows DWM dark titlebar, sidebar navigation, keyboard shortcuts (`Ctrl+S` to save, `Esc` to dismiss), and unsaved-changes tracking.
- **In-App Updates:** Checks GitHub Releases on launch and on demand via **Check for Updates**, with one-click updating for both installed and portable copies.
- **Visibility Modes:**
  - **Silent (default):** No taskbar window; native Windows Toast notifications for errors, long jobs, engine downloads, and optional short-job (`< 2s`) notifications.
  - **Progress Window:** Compact event-driven progress window with per-file progress, **Cancel**, **Open Folder**, and **Close** (stays open after completion until you close it, with an optional toggle for short `< 2s` conversions).
- **Persistent System Tray & Startup:** Optional always-visible system tray icon (left-click opens Settings, right-click opens Settings / Quit) with a separate Windows startup toggle.
- **Context Menu, Quality & Engines:** Toggle categories, customize per-format target lists (enforcing Explorer's 16-item submenu cap), tune image quality (`1–100`), video encoding preset (`Fast / Balanced / High`), audio bitrate (`128 / 192 / 320 kbps`), and manage downloadable Tier 3 engines with inline expandable download URL and SHA-256 checksum inspection.

<p align="center">
  <img src="assets/screenshots/settings-general.png" width="760" alt="QuickConvert Settings — General tab" />
</p>

<details>
<summary>More screenshots: Context Menu, Settings Tabs, and Engines</summary>

<br />

<p align="center">
  <img src="assets/screenshots/context-menu.png" width="520" alt="QuickConvert right-click context menu in Windows File Explorer" />
</p>

<p align="center">
  <img src="assets/screenshots/settings-context-menu.png" width="760" alt="QuickConvert Settings — Context Menu tab" />
</p>

<p align="center">
  <img src="assets/screenshots/settings-quality.png" width="760" alt="QuickConvert Settings — Quality tab" />
</p>

<p align="center">
  <img src="assets/screenshots/settings-engines.png" width="760" alt="QuickConvert Settings — Engines tab" />
</p>

</details>

---

## Installation & Portable Usage

### Per-User Windows Installer (Recommended)
Download **`QuickConvert-Setup-0.4.2-x64.exe`** from the [Latest Release](https://github.com/overflowd/QuickConvert/releases/latest):
- No UAC / Administrator prompt (`PrivilegesRequired=lowest`).
- Installs to `%LocalAppData%\QuickConvert\` and registers `HKCU` context menu entries automatically.
- Uninstalling removes all `HKCU` Registry entries and optionally asks whether to delete cached engines and settings.

### Scoop
Install via the built-in Scoop bucket (registers the context menu automatically and unregisters cleanly on uninstall):

```powershell
scoop bucket add quickconvert https://github.com/overflowd/QuickConvert
scoop install quickconvert
```

### Portable ZIP & CLI Usage
Extract **`QuickConvert-0.4.2-win64-portable.zip`** anywhere and manage context menu registration per user:

```powershell
# Register classic context menu entries under HKCU
.\quickconvert.exe register

# Open Settings GUI (also lets you Register / Unregister with one click)
.\quickconvert.exe settings

# Convert directly from the command line
.\quickconvert.exe convert --to png "C:\Path\To\photo.jpg"

# Cleanly remove all HKCU context menu entries before deleting
.\quickconvert.exe unregister
```

---

## Building from Source

QuickConvert targets Windows 10 (1903+) & Windows 11 (`x86_64`) and builds with Rust's lightweight `stable-x86_64-pc-windows-gnu` toolchain (no 4–6 GB Visual Studio Build Tools required):

```powershell
# Build console-free release binary (target\release\quickconvert.exe)
cargo build --release -p qc-app

# Run full workspace test suite
cargo test --workspace

# Run Clippy lints across all targets
cargo clippy --workspace --all-targets -- -D warnings

# Optional: compile per-user Windows installer (requires Inno Setup 6)
iscc installer\quickconvert.iss
```

---

## License & Third-Party Attributions

QuickConvert is open-source software licensed under the [MIT License](LICENSE). License texts and copyright notices for all compiled Rust dependencies are bundled in [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).

On-demand Tier 3 conversion engines are standalone third-party executables (not bundled in QuickConvert installers or portable archives) downloaded directly from their official upstream releases on user confirmation and invoked out-of-process under their respective licenses:

| Engine | Version | License |
| --- | --- | --- |
| **FFmpeg** | `9.1` | GPL-3.0 |
| **LibreOffice** | `26.8.3.1` | MPL-2.0 |
| **Poppler (`pdftoppm`)** | `26.09.0-0` | GPL-2.0-or-later |
| **ImageMagick** | `7.1.2-37` | ImageMagick License (bundles LGPL/GPL codec delegates) |
