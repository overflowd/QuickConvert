# Windows Classic Context Menu File Converter — Design Document

**Date:** 2026-12-09  
**Working Name:** QuickConvert *(placeholder — final brand name TBD by owner)*  
**License:** MIT License *(architect call — open-source on GitHub per owner; confirm if GPL/Apache preferred)*  
**Target Platform:** Windows 10 (1903+) & Windows 11 (x86_64)  
**Primary Language / Stack:** Rust (Native Windows binary)

---

## 1. Intent & Why

Users frequently need to convert files between formats (images, documents, audio, video, archives) without uploading private files to online converters or opening a heavy desktop app. Existing local tools like Filee prove strong demand for broad offline conversion, but rely on drag-and-drop overlays and always-visible app chrome.

This project provides a fast, open-source, publicly distributable, offline-first Windows utility that lives directly inside the **classic (legacy) Windows right-click context menu** (top-level on Windows 10; inside *Show more options* on Windows 11). A user right-clicks a file, selects `Convert to ▸ <format>`, and gets the converted output beside the original—without a taskbar window popping up by default.

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- **Broad format coverage across 4 categories (v1):**
  - **Images:** `JPG, JPEG, PNG, WebP, AVIF, BMP, GIF, TIFF, ICO` (input & output); `HEIC/HEIF, SVG, PSD` (input-only in v1) → raster / PDF.
  - **Documents & Data:** `DOC, DOCX, XLS, XLSX, PPT, PPTX, ODT, ODS, ODP, RTF → PDF` (and `DOC ↔ DOCX`); `PDF → PNG, JPG, WebP, TXT`; `MD ↔ HTML / TXT`; `JSON ↔ YAML / CSV / XML`.
  - **Audio & Video:** `MP4, MKV, MOV, WebM, AVI, GIF, MP3, WAV, FLAC, OGG, M4A, AAC, OPUS`.
  - **Archives:** `ZIP, 7Z, TAR, TAR.GZ` (with `.tgz` and `.gz` registered for input; see Section 5.5).
- **Tiny core install + on-demand heavy engines:** Core binary stays lightweight (~10–20 MB) and handles common images, data/markup, and archives immediately offline. Heavy external engines (FFmpeg, LibreOffice Portable, PDF renderer, ImageMagick Portable for niche image formats) download automatically on first use via a GitHub-hosted manifest, SHA-256 verified and cached locally.
- **Zero-privilege per-user installation:** Installs under `%LocalAppData%` and registers context menu entries under `HKCU` with no Administrator prompt required.
- **Non-intrusive execution with optional visibility:** Runs invisibly (no taskbar button, no console flash) by default with native Windows Toast notifications. Users can optionally enable a taskbar progress window or system tray icon in Settings.
- **Safe, non-destructive output:**
  - Single-output conversions write beside the source file (`photo.jpg` → `photo.png`, collision-safe `photo (1).png`).
  - Multi-output conversions (`PDF → PNG/JPG/WebP` with 2+ pages, multi-frame `TIFF`/`GIF → PNG/JPG`) write into a sibling subfolder (`doc\page-001.png`, collision-safe `doc (1)\`). Single-page/frame outputs write a single sibling file directly.
  - Original files are never overwritten or deleted by default.
- **Same-type multi-file conversion (up to 15 files in v1):** Selecting up to 15 files of the same extension and converting them processes them as a single cohesive batch. Selecting *N* images and choosing `Convert to ▸ PDF` produces *N* individual PDFs (1-to-1).
- **English-first with System Default localization:** All UI, context menu labels, installer text, and descriptions default to **English**, with a **System Default** option in Settings and file-based localization ready for adding more languages later.

### Non-Goals (v1)
- Modern Windows 11 top-level MSIX / `IExplorerCommand` context menu integration (explicitly scoped to the classic/legacy context menu).
- Multi-file selections larger than 15 files (Windows Explorer's static-verb cap is explicitly accepted for v1; out-of-process COM `DelegateExecute` is a clean v2 path).
- Mixed-extension multi-file context menu intersection (e.g., selecting `.jpg` and `.docx` simultaneously).
- Camera RAW formats (`.dng`, `.cr2`, `.cr3`, `.nef`, `.arw`, etc.) and `HEIC/HEIF` encoding *(architect call: deferred to v1.1)*.
- Drag-and-drop donut/floating window UI, watch folders, cloud/online conversion services, PDF merging, or media editing tools (crop, rotate, trim).
- macOS or Linux builds.

### Anti-Goals (Failure Conditions)
- Flashing a black console window (`cmd.exe`) or showing a taskbar button when silent mode is active.
- Injecting a DLL into `explorer.exe` (risk of Explorer crashes, file locks during update/uninstall, antivirus false positives).
- Requiring Administrator elevation to install, run, or customize context menu entries.
- Overwriting or deleting a user's original file silently.
- Bundling 200–400 MB of unused conversion engines into the initial installer.
- Leaving orphaned Registry keys after uninstall.

---

## 3. Constraints

- **Operating System:** Windows 10 (1903+) & Windows 11, 64-bit (`x86_64`).
- **Implementation Language:** Rust (decided by owner).
- **Open-Source Licensing (GitHub):** Core Rust binary, Tier 1 crates, and GUI framework must use permissive open-source licenses compatible with MIT (MIT / Apache-2.0 / BSD / MPL-2.0). Avoid linking AGPL/GPL libraries directly into the core executable (e.g., avoid `Slint` GPLv3 or statically linked `MuPDF` AGPLv3; prefer `egui`/`eframe` or native Win32 for UI, and Apache-2.0 `PDFium` or out-of-process downloaded CLI tools with full license notices for Tier 3).
- **Development Environment Note:** As of design time, the current workstation has `.NET 9 SDK`, `node`, `python`, `git`, and `winget`, but does **not** yet have `rustup`/`cargo`, Visual Studio C++ Build Tools (MSVC), or Inno Setup installed. Installing the Rust Windows toolchain is a prerequisite before implementation begins.
- **Windows Classic Menu Limits:**
  - **16-subcommand cap:** Windows Explorer enforces a hard cap of 16 subcommands in a Registry-based cascading context menu. Each extension's default menu stays within ≤14 format entries (plus optional separator + `Settings...`), with Settings enforcing this cap during customization.
  - **15-file static-verb cap:** Windows Explorer hides static Registry `command` verbs when >15 files are selected (explicitly accepted for v1).
  - **Single final extension matching:** `SystemFileAssociations\.<ext>` only matches the final dot-separated extension (cannot register `.tar.gz` directly).
- **Offline Privacy:** User files never leave the local machine. Network access is used exclusively for fetching the GitHub-hosted engine manifest and downloading SHA-256-verified conversion engines on demand.

---

## 4. Approaches Considered

### Approach 1: C# / .NET 9 + Registry-Based Classic Context Menu
- Uses .NET 9 (already installed), Magick.NET for 100+ image formats, native COM for Microsoft Office, WPF for Settings/Progress, and `HKCU` Registry cascading menus.
- **Trade-offs:** Fastest path to rich Windows API / Office COM / image format coverage; however, a self-contained single-file distribution is larger (~35–50 MB) and has higher cold-start latency than native Rust.

### Approach 2: C# / .NET 9 + Classic COM Shell Extension (`IContextMenu` DLL)
- Replaces Registry entries with a compiled COM DLL loaded directly into `explorer.exe`.
- **Trade-offs:** Computes dynamic target intersections even for mixed-extension multi-selections and receives all selected paths in one call; however, `explorer.exe` locks the DLL (requiring Explorer restarts on update/uninstall), crashes take down Explorer, and AV heuristics flag shell extension DLLs more frequently.

### Approach 3: Rust (Native) + Registry-Based Classic Context Menu *(Selected)*
- Native Rust binary (`windows_subsystem = "windows"`) with `HKCU` Registry cascading menus, pure-Rust built-in engines for common formats, silent Office COM integration when installed, and on-demand verified portable downloads via GitHub manifest for heavy engines.
- **Why selected:** Owner explicitly chose Rust to achieve the smallest possible core footprint, near-instant cold start (~10 ms on right-click), zero runtime dependencies for end users, and clean Explorer-safe Registry integration.
- **Accepted trade-offs:** Requires installing Rust + Windows build toolchain first; v1 accepts Windows' 15-file static-verb limit and same-extension multi-select; niche image formats (`HEIC/HEIF`, `PSD`) and `PDF → image` rely on lightweight on-demand engines rather than bloating the Rust binary.

---

## 5. System Architecture & Behavior

### 5.1 Executable Modes *(Architect Call)*
A single native Windows GUI-subsystem binary (`quickconvert.exe`, built with `#![windows_subsystem = "windows"]` so no console window ever opens) handles all modes via CLI arguments:
- `quickconvert.exe convert --to <target_ext> <file_path>` — Triggered by the context menu.
- `quickconvert.exe settings` — Opens the Settings UI (via Start Menu or optional context menu entry).
- `quickconvert.exe register` / `unregister` — Idempotently writes or cleanly removes all `HKCU` Registry context menu entries.

### 5.2 Classic Context Menu Integration (`HKCU` Registry)
- Registers per-extension cascading menus under:
  `HKCU\Software\Classes\SystemFileAssociations\.<ext>\shell\QuickConvert`
  - `MUIVerb` = localized `"Convert to"`
  - `Icon` = `"<install_dir>\quickconvert.exe,0"`
  - `SubCommands` = `""` (empty string activates nested `shell\` subkeys)
  - Nested target entries under `...\shell\QuickConvert\shell\01_<fmt>`, `02_<fmt>`, ... (numbered prefixes ensure deterministic display order) with command:
    `"<install_dir>\quickconvert.exe" convert --to <fmt> "%1"`
- Each extension only displays valid target formats (never its own source format, e.g., `.jpg` does not offer `JPG`).
- **`.tar.gz` handling *(Architect Call)*:** Because Windows only matches the final extension, Registry registers `.tgz` and `.gz`. At runtime, when a `.gz` file is converted, the app inspects whether the decompressed stream is a `.tar` archive (or filename ends in `.tar.gz`): tar-wrapped `.gz` files convert directly between `ZIP / 7Z / TAR`; plain single-file `.gz` archives (e.g., `app.log.gz`) unpack and re-package cleanly into the target archive format (`ZIP / 7Z / TAR`). `.tar.gz` remains a direct output target for `ZIP`, `7Z`, and `TAR`.
- When the user changes enabled formats or language in Settings, the app immediately re-runs `register` to sync the Registry in milliseconds—no Explorer restart required.
- Uninstaller runs `unregister`, removing all keys under the `QuickConvert` verb namespace across every previously registered extension (tracked in a local manifest so no orphan keys remain across version updates).

### 5.3 Multi-File Batch Aggregation (Up to 15 Files) *(Architect Call)*
When a user selects *N* files (1–15) of the same extension and clicks `Convert to ▸ PNG`, Windows launches *N* processes in rapid succession:
1. Each invocation computes a deterministic Named Pipe / Mutex key scoped to the target format (e.g., `\\.\pipe\QuickConvert-batch-png`).
2. The first process becomes the **batch coordinator**, listens on the pipe, and waits for a short debounce window (150 ms after the last received path, capped at 500 ms max wait) to gather all paths from the selection.
3. Subsequent processes connect to the pipe, send their `<file_path>`, and exit immediately.
4. Once the debounce closes, the coordinator executes all items as a single batch job (1-to-1 per input file, including `N × image → N × PDF`) with bounded parallelism (`min(4, num_cpus)` for Tier 1; sequential or max 2 for FFmpeg/LibreOffice).

### 5.4 Visibility & Feedback Modes
Taskbar visibility is **optional** (hidden by default):

| Mode | Taskbar Button | System Tray | Feedback Mechanism |
| --- | --- | --- | --- |
| **Silent (Default)** | No | No | Native Windows Toast notifications. Short conversions (<2s) complete silently or with a brief toggleable toast; long conversions, batches, engine downloads, and errors show Windows Toast notifications (with native progress bar for long tasks). |
| **Taskbar Progress Window** | Yes (while active) | Optional | Compact progress window appears on taskbar during conversions/downloads with per-file progress, cancel button, and "Open folder" action; closes automatically (or stays open on error) when done. |
| **System Tray** | No | Yes | Quiet icon in notification area (during active jobs, or persistently if enabled) providing access to active queue, recent conversions, and Settings. |

*Architect call:* Keep default as **Silent (Default)** with a clear 3-way selector in Settings so users get invisible behavior out of the box and can opt into taskbar or tray visibility anytime.

### 5.5 Conversion Engine Architecture (3-Tier Hybrid)

All converters implement a uniform internal `Converter` trait:
```rust
enum ConversionOutput {
    SingleFile(PathBuf),
    Directory { dir: PathBuf, files: Vec<PathBuf> },
}
// can_convert(src, dst) -> EngineRequirement
// convert(job, progress_tx) -> Result<ConversionOutput>
```

| Tier | Engine | Formats Covered | License / Size Notes |
| --- | --- | --- | --- |
| **Tier 1: Built-in (Pure Rust)** | `image` + `resvg` + PDF writer + `pulldown-cmark` + `serde`/`csv`/`quick-xml` + `zip`/`sevenz-rust`/`tar`/`flate2` + pure-Rust PDF text extractor | `JPG, PNG, WebP, BMP, GIF, TIFF, ICO, SVG (in), AVIF` → raster/PDF; `MD/HTML/TXT/JSON/YAML/CSV/XML`; `ZIP/7Z/TAR/TAR.GZ`; `PDF → TXT` | MIT/Apache-2.0 crates; bundled in core binary (~10–20 MB total). Works immediately offline. |
| **Tier 2: Installed Host Apps** | Installed Microsoft Office (Word, Excel, PowerPoint via hidden COM automation) | `DOC, DOCX, XLS, XLSX, PPT, PPTX, RTF, ODT → PDF` (and `DOC ↔ DOCX`) | 0 MB download if user already has MS Office. Invoked completely hidden; strictly cleans up only the Office instance it creates. |
| **Tier 3: On-Demand Portable Engines** | Cached in `%LocalAppData%\QuickConvert\engines\` | • **FFmpeg** (~80–100 MB): Audio & Video (`MP4, MKV, MOV, WebM, AVI, GIF, MP3, WAV, FLAC, OGG, M4A, AAC, OPUS`)<br>• **LibreOffice** (~250–300 MB): Fallback for Office docs when MS Office is absent<br>• **PDF Renderer (`PDFium` or `Poppler`)** (~5–15 MB): `PDF → PNG / JPG / WebP`<br>• **ImageMagick Portable** (~30–50 MB): `HEIC/HEIF (in)`, `PSD (in)` | Standalone CLI tools downloaded on demand via GitHub-hosted manifest; invoked out-of-process with `CREATE_NO_WINDOW`; license attributions included. |

#### GitHub-Hosted Engine Manifest & Download Lifecycle
- The project's GitHub repository/releases hosts a versioned **`engines.json` manifest** (with an embedded fallback copy inside the binary) listing each Tier 3 engine's version, download URL (curated GitHub Releases mirrors for engines whose upstream URLs expire or lack official portable ZIPs, such as ImageMagick and pre-extracted LibreOffice portable packages), approximate size, and **SHA-256 checksum**.
- On first invocation needing an uninstalled Tier 3 engine:
  1. Fetches the latest `engines.json` from GitHub (falling back to the bundled manifest if manifest fetch fails, and verifying manifest integrity/schema).
  2. Displays a progress notification (or taskbar window if enabled) showing engine name, size, and a **Cancel** action.
  3. Downloads over HTTPS to a staging temp file, verifies SHA-256 checksum, atomically extracts into `%LocalAppData%\QuickConvert\engines\<engine_id>\`, and immediately proceeds with the conversion.
- If the machine is offline or download fails/cancels, cleans up partial files and notifies the user cleanly without corrupting state.
- All spawned child processes (`ffmpeg`, `soffice`, PDF renderer, `magick`, Office COM helper) are launched with `CREATE_NO_WINDOW` (`0x08000000`) so no console window ever flashes.

### 5.6 Output File Rules & Safety
- **Single-output conversions:** Write atomically to a temp file in `<source_dir>` and rename to `<source_dir>\<source_stem>.<target_ext>`. On collision, increment to `<source_stem> (1).<target_ext>`, `(2)`, etc.
- **Multi-output conversions (`PDF → PNG/JPG/WebP`, multi-page `TIFF`, animated `GIF → PNG/JPG`):**
  - If output has **1 page/frame:** follow the single-output rule (`<source_stem>.<target_ext>`).
  - If output has **2+ pages/frames:** stage outputs in a hidden temp directory inside `<source_dir>`, then atomically rename to `<source_dir>\<source_stem>\` (collision-safe `<source_stem> (1)\`) containing zero-padded files (`page-001.png`, `page-002.png`, ... or `frame-001.png`, ...). On error/cancellation, delete the staging temp directory cleanly.
- **Many-to-one rule:** Selecting *N* images and converting to `PDF` produces *N* independent PDFs (`img1.pdf`, `img2.pdf`, ...), never merging them.
- **Original file protection:** Original files are preserved by default. An opt-in Settings toggle *"Move original to Recycle Bin after successful conversion"* (off by default, using the Windows Recycle Bin rather than permanent delete) may be included safely.

### 5.7 Localization & Settings UI
- **Default language:** `English` (`en`).
- **Settings language options (v1):** `English` (default) and `System Default` (detects Windows OS locale via Win32 API; falls back to `en` when no matching translation exists).
- **Translation format:** File-based string catalogs (`en.json`, plus `tr.json` to verify System Default switching and provide a template for future community languages) covering Settings UI, context menu labels, notifications, and error messages. Changing language updates context menu `MUIVerb` labels immediately.
- **Settings storage:** `%AppData%\QuickConvert\config.json` (versioned schema with safe defaults on corruption).
- **Settings sections:**
  1. **General:** Language (`English` / `System Default`), Visibility mode (`Silent` / `Taskbar Progress Window` / `System Tray`), Output behavior (keep original vs Recycle Bin), Notification preferences.
  2. **Context Menu:** Enable/disable categories and customize which target formats appear per file type (enforcing Windows' 16-item submenu limit).
  3. **Quality Presets:** Image quality slider (default 90), Video speed/quality preset, Audio bitrate (default 192 kbps).
  4. **Engines:** Status, disk usage, Download / Remove buttons for FFmpeg, LibreOffice, PDF Renderer, ImageMagick; toggle for "Use installed Microsoft Office when available" (default ON).

### 5.8 Packaging & Distribution
- **Primary installer:** Per-user Windows installer (Inno Setup with `PrivilegesRequired=lowest` or equivalent) installing to `%LocalAppData%\QuickConvert\`, creating Start Menu shortcut (`QuickConvert Settings`), and running `quickconvert.exe register`. Uninstaller runs `quickconvert.exe unregister` and optionally prompts to remove cached engines/settings.
- **Portable archive (secondary GitHub Release artifact):** ZIP with `quickconvert.exe` + Settings button to Register / Unregister context menu.

---

## 6. Decisions Left to the Builder

The builder has full discretion on the following implementation details within the constraints above:
- Exact MIT/Apache-2.0 Rust GUI framework for Settings & optional Progress Window (e.g., `eframe`/`egui` or native `windows-rs` UI), provided it compiles into the lightweight core binary (<25 MB) with fast startup and clean Windows light/dark aesthetics.
- Exact pure-Rust crates for Tier 1 image, archive, PDF, and data format conversions, and whether `AVIF` encoding uses pure Rust or delegates to Tier 3 ImageMagick/FFmpeg if compile size or speed warrants it.
- Exact Tier 3 PDF renderer (`PDFium` vs `Poppler` CLI) and LibreOffice portable packaging pipeline for GitHub Releases, respecting open-source license compliance.
- Exact implementation of Tier 2 Microsoft Office COM invocation (direct `windows-rs` `IDispatch` vs hardened hidden host script with environment-variable path passing—never shell string interpolation).
- Manifest signing / verification details (e.g., Ed25519 signature check on `engines.json` in addition to per-archive SHA-256) and internal Cargo workspace layout (`core`, `engines`, `shell`, `ui`).
- Installer tooling choice (Inno Setup vs WiX) provided it supports per-user non-admin install/uninstall and clean Registry cleanup.
