# QuickConvert

Fast, offline-first file conversion directly from the classic Windows right-click context menu.

Right-click one or more files in File Explorer, choose **Convert to ▸ `<format>`**, and QuickConvert writes the converted output beside the original without popping up a console window or cloud-uploading your data.

---

## Classic Windows Context Menu Behavior

QuickConvert registers per-extension cascading verbs under `HKCU\Software\Classes\SystemFileAssociations\.<ext>\shell\QuickConvert` (no administrator privileges and no `explorer.exe` DLL injection):

- **Windows 10:** **Convert to ▸** appears directly in the top-level right-click context menu.
- **Windows 11:** **Convert to ▸** appears inside **Show more options** (or when pressing `Shift+F10` / `Shift` + right-click).
- **Multi-file batches:** Select up to **15** files of the same extension in Explorer and choose a target format to process them together in a single batch (15 files is Windows Explorer's static-verb selection limit). Converting multiple images to `PDF` produces one PDF per image (`1-to-1`).

### Non-Destructive Output Rules

- **Single output:** Written atomically beside the source (`photo.jpg` → `photo.png`). Existing files are never overwritten; collisions increment cleanly (`photo (1).png`, `photo (2).png`, …).
- **Multi-page / multi-frame output:** Conversions such as `PDF → PNG/JPG/WebP` (2+ pages) or multi-frame `TIFF`/`GIF → PNG/JPG` write zero-padded files (`page-001.png`, `frame-001.png`) into a collision-safe sibling folder (`doc\`, `doc (1)\`). Single-page/frame inputs produce a single sibling file.
- **Original files kept by default:** Source files remain untouched unless you opt into **Move original file to Recycle Bin after conversion** in Settings.

---

## Supported Formats (4 Categories)

| Category | Formats | Notes |
| --- | --- | --- |
| **Images** | `JPG`, `PNG`, `WebP`, `AVIF`, `BMP`, `GIF`, `TIFF`, `ICO` (input & output); `HEIC/HEIF`, `SVG`, `PSD` (input-only); `PDF` (output from any image) | `AVIF` encoding/output runs offline via Tier 1, while `AVIF`, `HEIC/HEIF`, and `PSD` inputs route through on-demand ImageMagick (`Tier 3`); all other image conversions and image-to-`PDF` work offline via Tier 1. |
| **Documents & Data** | `DOC` ↔ `DOCX`; `DOC`, `DOCX`, `XLS`, `XLSX`, `PPT`, `PPTX`, `ODT`, `ODS`, `ODP`, `RTF` → `PDF`; `PDF` → `PNG`, `JPG`, `WebP`, `TXT`; `MD` ↔ `HTML` ↔ `TXT`; `JSON` ↔ `YAML` ↔ `CSV` ↔ `XML` | `XLS`, `XLSX`, `PPT`, `PPTX`, `ODT`, `ODS`, `ODP`, and `RTF` are input-only in v1. `PDF → TXT`, `MD/HTML/TXT`, and `JSON/YAML/CSV/XML` work offline via Tier 1. |
| **Audio & Video** | Video: `MP4`, `MKV`, `MOV`, `WebM`, `AVI` (convert between video formats, to `GIF`, or extract to any audio target)<br>Audio: `MP3`, `WAV`, `FLAC`, `OGG`, `M4A`, `AAC`, `OPUS` | Powered by on-demand FFmpeg (`Tier 3`). |
| **Archives** | `ZIP`, `7Z`, `TAR`, `TAR.GZ` (`.tar.gz`, `.tgz`, `.gz`) | See `.gz` handling note below. Powered offline by Tier 1. |

> **Note on `.tar.gz` / `.gz` archives:** Windows `SystemFileAssociations` only matches the final dot-separated extension, so QuickConvert registers `.tgz` and `.gz` in addition to `.zip`, `.7z`, and `.tar`. At runtime, `.tar.gz` / `.tgz` files and gzip-compressed `.tar` streams convert directly between `ZIP`, `7Z`, and `TAR`, while plain single-file `.gz` archives (such as `app.log.gz`) unpack and re-package cleanly into `ZIP`, `7Z`, or `TAR`.

---

## Offline Privacy & 3-Tier Engine Architecture

User files **never leave your computer**. There is no telemetry and no remote file processing. Network access is used only when needed to fetch [`engines.json`](engines.json) and download SHA-256-verified portable tools for Tier 3 formats.

1. **Tier 1 — Built-in (Pure Rust, Offline Immediately):**
   Handles `JPG`, `PNG`, `WebP`, `BMP`, `GIF`, `TIFF`, `ICO`, `AVIF` encoding/output, `SVG` input, raster-to-`PDF`, `PDF → TXT`, `MD/HTML/TXT`, `JSON/YAML/CSV/XML`, and `ZIP/7Z/TAR/TAR.GZ` directly inside `quickconvert.exe`.
2. **Tier 2 — Installed Microsoft Office (Optional, 0 MB Download):**
   Uses installed Microsoft Word, Excel, or PowerPoint via hidden COM automation when enabled in Settings (`Use installed Microsoft Office when available`).
3. **Tier 3 — On-Demand Portable CLI Engines:**
   Downloaded automatically over HTTPS on first use, verified against SHA-256 checksums, cached in `%LocalAppData%\QuickConvert\engines\`, and launched with `CREATE_NO_WINDOW` (no console flash):
   - **FFmpeg** — Audio & video conversions
   - **LibreOffice Portable** — Fallback for Office/ODF/RTF documents when Microsoft Office is not installed or disabled
   - **Poppler PDF Renderer** (`pdftoppm`) — `PDF → PNG / JPG / WebP`
   - **ImageMagick** — `AVIF`, `HEIC/HEIF`, and `PSD` inputs

---

## Visibility Modes & Settings

Open **QuickConvert Settings** from the Start Menu (**QuickConvert Settings**), from the **Settings...** item inside the context submenu, or by launching `quickconvert.exe` / `quickconvert.exe settings`.

Settings are stored in `%AppData%\QuickConvert\config.json` and include:

- **General:**
  - **Language:** `English` (default) or `System Default` (OS locale detection with English fallback).
  - **Conversion Visibility:**
    - **Silent (Default):** No taskbar window; native Windows Toast notifications for downloads, errors, long conversions, and optional short-conversion completion.
    - **Taskbar Progress Window:** Compact window with per-file status, engine download progress, **Cancel**, and **Open Folder**.
    - **System Tray:** Notification-area tray icon during active conversions.
  - **Output & Shell Integration:** Recycle Bin toggle and one-click **Register Context Menu** / **Unregister Context Menu** buttons.
- **Context Menu:** Enable/disable format categories, customize per-format target lists (respecting Explorer's 16-item cascading submenu limit), and toggle the **Settings...** entry.
- **Quality:** Image quality (`1–100`, default `90`), video speed/quality preset (`Fast`, `Balanced`, `High`), and audio bitrate (`kbps`, default `192`).
- **Engines:** Inspect Microsoft Office detection, toggle Tier 2 Office usage, and download or remove Tier 3 engines.

---

## Installation & Portable Usage

### Per-User Windows Installer (Recommended)

Run the Inno Setup installer built from [`installer/quickconvert.iss`](installer/quickconvert.iss):

- **Zero UAC / Admin prompt** (`PrivilegesRequired=lowest`).
- Installs to `%LocalAppData%\QuickConvert\`.
- Creates the **QuickConvert Settings** Start Menu shortcut.
- Runs `quickconvert.exe register` silently to add `HKCU` context menu verbs.
- Uninstalling runs `quickconvert.exe unregister` cleanly and optionally asks whether to remove `%LocalAppData%\QuickConvert\engines` and `%AppData%\QuickConvert`.

### Portable ZIP Usage

Extract `quickconvert.exe` to any folder and register the context menu per user:

```powershell
# Register context menu entries in HKCU
.\quickconvert.exe register

# Or open Settings and click "Register Context Menu"
.\quickconvert.exe settings

# Remove all registered HKCU entries before deleting the portable folder
.\quickconvert.exe unregister
```

### CLI Commands

```text
quickconvert.exe [settings]
quickconvert.exe register
quickconvert.exe unregister
quickconvert.exe convert --to <target_ext> <file_path>
```

---

## Building from Source

QuickConvert targets **Windows 10 (1903+) & Windows 11 (`x86_64`)** and builds cleanly with Rust's lightweight **`stable-x86_64-pc-windows-gnu`** toolchain (no full Visual Studio C++ Build Tools required):

```powershell
# Build release GUI binary (target\release\quickconvert.exe)
cargo build --release -p qc-app

# Run full workspace test suite
cargo test --workspace

# Run Clippy lints across all targets
cargo clippy --workspace --all-targets -- -D warnings
```

To compile the per-user Windows installer (requires [Inno Setup 6](https://jrsoftware.org/isinfo.php)):

```powershell
iscc installer\quickconvert.iss
```

---

## License & Third-Party Attributions

QuickConvert is licensed under the [MIT License](LICENSE).

On-demand Tier 3 conversion engines are separate third-party executables downloaded and invoked out-of-process under their respective licenses:

| Engine | Version | License |
| --- | --- | --- |
| FFmpeg | 7.1 | GPL-3.0 |
| LibreOffice Portable | 24.8.3 | MPL-2.0 |
| Poppler (`pdftoppm`) | 24.08.0 | GPL-2.0 |
| ImageMagick | 7.1.1-41 | ImageMagick License |
