<div align="center">

<img src="assets/icon.png" width="112" height="112" alt="QuickConvert Icon" />

# QuickConvert

**Fast, 100% offline file conversion directly from the classic Windows right-click context menu.**

[![Latest Release](https://img.shields.io/github/v/release/overflowd/QuickConvert?color=2563EB&label=Release&style=for-the-badge)](https://github.com/overflowd/QuickConvert/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/overflowd/QuickConvert/ci.yml?branch=main&label=CI&style=for-the-badge)](https://github.com/overflowd/QuickConvert/actions/workflows/ci.yml)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/overflowd/QuickConvert/releases/latest)
[![Built with Rust](https://img.shields.io/badge/Built%20with-Rust-DEA584?style=for-the-badge&logo=rust&logoColor=black)](https://www.rust-lang.org/)
[![License: MIT](https://img.shields.io/badge/License-MIT-10B981?style=for-the-badge)](LICENSE)
[![Offline First](https://img.shields.io/badge/Privacy-100%25%20Offline-7C3AED?style=for-the-badge)](#offline-privacy--3-tier-engine-architecture)
[![Zero Admin](https://img.shields.io/badge/Install-No%20Admin%20Required-F59E0B?style=for-the-badge)](#installation--portable-usage)

Right-click any file in File Explorer, pick **Convert to ▸ `<format>`**, and get the converted file right beside the original — **zero console flash, silent by default, no taskbar clutter, and your files never leave your PC.**

[**⬇ Download Installer (`v0.3.5`)**](https://github.com/overflowd/QuickConvert/releases/latest) · [**📦 Portable ZIP**](https://github.com/overflowd/QuickConvert/releases/latest) · [**⚙️ Supported Formats**](#supported-formats)

</div>

---

## ✨ Why QuickConvert?

```text
photo.jpg (Right-click in File Explorer)
└── Convert to ▸
    ├── PNG
    ├── WebP
    ├── AVIF
    ├── PDF
    ├── ICO
    ├── BMP / GIF / TIFF
    └── Settings...
```

| Highlight | What It Means for You |
| --- | --- |
| ⚡ **Native Rust Core (~14 MB)** | Starts in milliseconds, stays completely silent on the taskbar by default, and never flashes a black `cmd.exe` window. |
| 🔒 **100% Local & Private** | Your files are never uploaded anywhere. No watermarks, no file-size limits, no accounts, no telemetry. |
| 🧩 **Explorer-Safe Per-User Setup** | Registers cleanly in `HKCU` Registry with **zero Administrator prompt** and **zero DLL injection** into `explorer.exe`. |
| 🛡️ **Non-Destructive by Default** | Writes atomically next to the original (`photo (1).png` on collision); never overwrites or deletes source files unless you opt into Recycle Bin cleanup. |
| 📥 **Tiny Install + On-Demand Engines** | Core formats work immediately offline; heavier tools (FFmpeg, LibreOffice, Poppler, ImageMagick) download once on first use with **SHA-256 verification**. |

> [!NOTE]
> **Windows 10 vs. Windows 11 Classic Menu**
> - **Windows 10:** **Convert to ▸** appears directly in the top-level right-click menu.
> - **Windows 11:** **Convert to ▸** appears inside **Show more options** (or via `Shift+F10` / `Shift` + right-click).
> - **Multi-file batches:** Select up to **15 files** of the same extension to convert them together in a single batch (15 is Windows Explorer's static-verb selection cap). Selecting multiple images and choosing `PDF` outputs one PDF per image (`1-to-1`).

---

## 🎯 Supported Formats

| Category | Supported Formats | Engine Tier |
| --- | --- | --- |
| 🖼️ **Images** | `JPG`, `PNG`, `WebP`, `AVIF`, `BMP`, `GIF`, `TIFF`, `ICO` *(in & out)*<br>`HEIC/HEIF`, `SVG`, `PSD` *(input-only)* · `PDF` *(output from any image)* | **Tier 1 Built-in** (`AVIF` input, `HEIC/HEIF`, `PSD` via on-demand ImageMagick) |
| 📄 **Documents & Data** | `DOC` ↔ `DOCX` · `DOC/DOCX/XLS/XLSX/PPT/PPTX/ODT/ODS/ODP/RTF` → `PDF`<br>`PDF` → `PNG`, `JPG`, `WebP`, `TXT` · `MD` ↔ `HTML` ↔ `TXT` · `JSON` ↔ `YAML` ↔ `CSV` ↔ `XML` | **Tier 1** (Text/Data/`PDF→TXT`) · **Tier 2** (Installed MS Office) · **Tier 3** (LibreOffice / Poppler) |
| 🎬 **Audio & Video** | Video: `MP4`, `MKV`, `MOV`, `WebM`, `AVI` *(video ↔ video, → `GIF`, or extract to any audio)*<br>Audio: `MP3`, `WAV`, `FLAC`, `OGG`, `M4A`, `AAC`, `OPUS` | **Tier 3** (On-demand FFmpeg) |
| 📦 **Archives** | `ZIP`, `7Z`, `TAR`, `TAR.GZ` (`.tar.gz`, `.tgz`, `.gz`) | **Tier 1 Built-in** |

> [!TIP]
> **Multi-page / Multi-frame & `.gz` Output Rules**
> - **Multi-page / Multi-frame outputs** (`PDF → PNG/JPG/WebP` with 2+ pages, or animated `GIF`/`TIFF → PNG/JPG`) write zero-padded files (`page-001.png`, `frame-001.png`) into a clean sibling subfolder (`doc\`, `doc (1)\`). Single-page/frame files write directly beside the original.
> - **`.tar.gz` / `.gz` handling:** Because Windows `SystemFileAssociations` matches only the final extension, QuickConvert registers `.tgz` and `.gz` for input, detects `.tar`-wrapped `.gz` streams automatically at runtime, and cleanly repacks plain single-file `.gz` archives (like `app.log.gz`) into `ZIP`, `7Z`, or `TAR`.

---

## 🧠 Offline Privacy & 3-Tier Engine Architecture

Network access is used **only** when checking for app updates or when a Tier 3 format needs an engine that isn't cached yet — downloaded directly from each project's **official upstream release** (pinned in [`engines.json`](engines.json) and verified with **SHA-256** before extraction):

| Tier | Engine | Scope | Official Download Size |
| --- | --- | --- | --- |
| 🟢 **Tier 1 — Built-in** | Pure Rust (`quickconvert.exe`) | Images (`JPG/PNG/WebP/BMP/GIF/TIFF/ICO/SVG/AVIF out/→PDF`), `PDF→TXT`, `MD/HTML/TXT`, `JSON/YAML/CSV/XML`, `ZIP/7Z/TAR/TAR.GZ` | `0 MB` (included) |
| 🔵 **Tier 2 — Host OS** | Installed Microsoft Office (hidden COM) | `DOC ↔ DOCX`, `DOC/DOCX/XLS/XLSX/PPT/PPTX/ODT/ODS/ODP/RTF → PDF` | `0 MB` (uses existing Office) |
| 🟣 **Tier 3 — On-Demand** | **FFmpeg 9.1** *(GyanD/codexffmpeg)* | Audio & video conversions | `~35 MB` (one-time) |
| 🟣 **Tier 3 — On-Demand** | **LibreOffice 26.8.3.1** *(The Document Foundation)* | Office/ODF/RTF fallback when MS Office is absent | `~359 MB` (one-time) |
| 🟣 **Tier 3 — On-Demand** | **Poppler 26.09.0 (`pdftoppm`)** *(poppler-windows)* | `PDF → PNG / JPG / WebP` | `~42 MB` (one-time) |
| 🟣 **Tier 3 — On-Demand** | **ImageMagick 7.1.2-37** *(ImageMagick/ImageMagick)* | `AVIF`, `HEIC/HEIF`, and `PSD` inputs | `~12 MB` (one-time) |

All external CLI processes launch strictly with `CREATE_NO_WINDOW` and live in `%LocalAppData%\QuickConvert\engines\`.

---

## ⚙️ Visibility Modes & Settings

Open **QuickConvert** from the Start Menu, from **Settings...** inside the context menu, or by running `quickconvert.exe` directly. Configuration is stored in `%AppData%\QuickConvert\config.json`:

- **🌐 Language:** `English` *(default)*, `Türkçe`, or `System Default` (auto-detects Windows locale with English fallback).
- **🎨 Appearance:** `System` *(default)*, `Light`, or `Dark` Nordic Utility Sheet theme with live switching across Settings and Progress windows.
- **🔄 In-App Updates:** Automatically checks GitHub Releases on launch (and on demand via **Check for Updates**) with one-click in-app updating for both installed and portable copies.
- **👁️ Visibility Modes:**
  - **Silent *(Default)*:** No taskbar window; native Windows Toast notifications for errors, long jobs, engine downloads, and optional short-job completion.
  - **Taskbar Progress Window:** Compact live progress window with per-file progress, **Cancel**, and **Open Folder**.
  - **System Tray:** Quiet notification-area icon while conversions run.
- **🎛️ Context Menu & Quality:** Toggle categories, customize per-format target lists (enforcing Explorer's 16-item submenu cap), tune image quality (`1–100`), video speed preset (`Fast / Balanced / High`), audio bitrate (`128 / 192 / 320 kbps`), and manage downloaded Tier 3 engines.

---

## 📥 Installation & Portable Usage

### Per-User Windows Installer *(Recommended)*
Download **`QuickConvert-Setup-0.3.5-x64.exe`** from the [**Latest Release**](https://github.com/overflowd/QuickConvert/releases/latest):
- **No UAC / Administrator prompt** (`PrivilegesRequired=lowest`).
- Installs to `%LocalAppData%\QuickConvert\` and registers `HKCU` context menu entries automatically.
- Uninstalling cleans up all `HKCU` Registry entries and optionally asks whether to delete cached engines & settings.

### Portable ZIP & CLI Usage
Extract **`QuickConvert-0.3.5-win64-portable.zip`** anywhere and manage context menu registration per user:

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

## 🛠️ Building from Source

QuickConvert targets **Windows 10 (1903+) & Windows 11 (`x86_64`)** and builds with Rust's lightweight **`stable-x86_64-pc-windows-gnu`** toolchain (no 4–6 GB Visual Studio Build Tools required):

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

## 📜 License & Third-Party Attributions

QuickConvert is open-source software licensed under the [**MIT License**](LICENSE).

On-demand Tier 3 conversion engines are standalone third-party executables downloaded and invoked out-of-process under their respective licenses:

| Engine | Version | License |
| --- | --- | --- |
| **FFmpeg** | `9.1` | GPL-3.0 |
| **LibreOffice Portable** | `26.8.3.1` | MPL-2.0 |
| **Poppler (`pdftoppm`)** | `26.09.0-0` | GPL-2.0 |
| **ImageMagick** | `7.1.2-37` | ImageMagick License |
