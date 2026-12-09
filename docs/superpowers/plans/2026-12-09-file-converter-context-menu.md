# QuickConvert (Windows Classic Context Menu File Converter) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build `QuickConvert`, an open-source (MIT) native Rust Windows 10/11 utility that converts images, documents/data, audio/video, and archives directly from the Windows classic (legacy) right-click context menu with tiny core install, GitHub-hosted on-demand heavy engines, and silent-by-default background execution.

**Architecture:** A 4-crate Cargo workspace (`qc-core`, `qc-engines`, `qc-shell`, `qc-app`) compiles into a single console-free Windows GUI binary (`quickconvert.exe`, `#![windows_subsystem = "windows"]`). Context menus register per-user via `HKCU\Software\Classes\SystemFileAssociations\.<ext>\shell\QuickConvert` (zero DLL injection into `explorer.exe`), multi-file selections (up to 15 files) aggregate via a Windows Named Pipe coordinator, and conversions dispatch across a 3-tier hybrid engine (Tier 1 pure Rust, Tier 2 hidden MS Office COM, Tier 3 SHA-256-verified portable CLI engines downloaded via a GitHub-hosted `engines.json` manifest).

**Tech Stack:** Rust (`x86_64-pc-windows-gnu` — lightweight, zero Visual Studio Build Tools; uses Rust's built-in GNU linker + optional portable WinLibs MinGW only if C compilation is needed), Cargo workspace, `image` + `resvg` + `printpdf` + `lopdf` + `pulldown-cmark` + `serde`/`csv`/`quick-xml` + `zip`/`sevenz-rust`/`tar`/`flate2`, `reqwest` (`native-tls`, zero C crypto build) + `sha2`, `windows` (`windows-rs`) + `winreg` + `trash` + `tray-icon`, `eframe`/`egui` (MIT/Apache-2.0), Inno Setup (`PrivilegesRequired=lowest`).

**Spec:** `docs/superpowers/specs/2026-12-09-file-converter-context-menu-design.md`

## Global Constraints

- **Target OS:** Windows 10 (1903+) & Windows 11, `x86_64` only.
- **License & Crate Compliance:** MIT License; core binary, Tier 1 crates, and GUI framework must use permissive licenses (MIT / Apache-2.0 / BSD / MPL-2.0)—never link AGPL/GPL crates (`Slint` GPLv3, `MuPDF` AGPLv3) into the core executable.
- **Zero-Console & Zero-Admin:** Binary must build with `#![windows_subsystem = "windows"]`, every child process must pass `CREATE_NO_WINDOW` (`0x08000000`), and all installs/registrations must stay strictly per-user (`HKCU`, `%LocalAppData%\QuickConvert`, `%AppData%\QuickConvert`).
- **Core Binary Size:** Release `quickconvert.exe` must stay under `25 MB`.
- **Windows Classic Menu Limits:** Hard cap of `16` subcommands per extension submenu (`<= 14` format entries + optional separator + `Settings...`); accept Windows' `15`-file static-verb selection cap for v1; register `.tgz` and `.gz` for tar/gzip input (never `SystemFileAssociations\.tar.gz`).
- **Language & Copy:** Default language is `English` (`en`); Settings supports `English` (default) and `System Default` (OS locale with `en` fallback); all user-facing strings, installer copy, and README default to English.
- **Visibility Default:** Default visibility is `Silent` (no taskbar button, no persistent tray icon, Windows Toast notifications); `Taskbar Progress Window` and `System Tray` are opt-in in Settings.
- **Output Safety:** Never overwrite or delete original files by default; single outputs use `<stem>.<ext>` (collision `<stem> (1).<ext>`); multi-page/frame outputs (2+) use sibling subfolder `<stem>\` (collision `<stem> (1)\`) with zero-padded `page-001.<ext>` / `frame-001.<ext>`; `N` images → `PDF` produces `N` separate PDFs.
- **Offline Privacy:** User files never leave the local machine; network is used only for fetching `engines.json` from GitHub and downloading SHA-256-verified Tier 3 engines.
- **Toolchain Prerequisite:** Rust (`rustup`/`cargo`) targeting `x86_64-pc-windows-gnu` (self-contained GNU linker, zero Visual Studio Build Tools, optional lightweight WinLibs MinGW only if needed) must be installed before Task 1 verification succeeds.

## Review Focus

1. **Unicode, spaces, and shell metacharacters in paths** (e.g., `C:\Users\Şükrü\My Photos & (2026)\fotoğraf #1; calc.jpg`) must convert cleanly without splitting, garbling, or PowerShell/cmd injection → tested in **Task 4** (`office_com`), **Task 6** (`cli_engines`), and **Task 7** (`reg_menu`).
2. **Corrupted, truncated, or outdated `config.json` and Registry drift across version upgrades** must fall back to safe defaults and cleanly remove every previously written Registry key → tested in **Task 2** (`config`) and **Task 7** (`reg_menu`).
3. **Mid-conversion failure/cancellation and existing target collisions** must leave zero temp files or half-written output directories and never overwrite existing sibling files or folders → tested in **Task 2** (`output`) and **Task 3** (`image_conv`, `archive_conv`).
4. **Plain `.gz` (non-tar) vs `.tar.gz` archives and corrupt/truncated media inputs** must be handled cleanly with typed errors instead of panics or opaque tar failures → tested in **Task 3** (`archive_conv`, `image_conv`).
5. **Offline, cancelled, or SHA-256-mismatched Tier 3 engine downloads** must abort before extraction, delete temporary files, leave `%LocalAppData%\QuickConvert\engines\<id>` clean, and surface an actionable error → tested in **Task 5** (`manifest`).

---

## File Structure Map

| Path | Responsibility |
| --- | --- |
| `Cargo.toml`, `LICENSE`, `.gitignore`, `README.md` | Cargo workspace root, MIT license, repo config, English user & build docs |
| `engines.json`, `locales/en.json`, `locales/tr.json` | Tier 3 engine manifest (GitHub-hosted + embedded fallback) and localization catalogs |
| `crates/qc-core/src/format.rs` | `Format`, `Category`, `ConversionMatrix`, 16-item cap enforcement, `.gz`/`.tgz`/`.tar.gz` rules |
| `crates/qc-core/src/config.rs` | `AppConfig`, `VisibilityMode`, `LanguageMode`, `QualityPresets`, `%AppData%` load/save with safe fallback |
| `crates/qc-core/src/i18n.rs` | `LocaleCatalog`, OS locale detection (`System Default`), fallback to `en` |
| `crates/qc-core/src/output.rs` | `ConversionOutput`, collision-safe sibling file/dir allocation, atomic temp commit/rollback, Recycle Bin |
| `crates/qc-core/src/converter.rs` | `Converter` trait, `ConversionJob`, `EngineId`, `EngineRequirement`, `ProgressUpdate`, `ConversionError` |
| `crates/qc-engines/src/image_conv.rs` | Tier 1 pure-Rust image conversion (`JPG/PNG/WebP/BMP/GIF/TIFF/ICO/AVIF/SVG → raster/PDF`, multi-frame subfolder) |
| `crates/qc-engines/src/data_conv.rs` | Tier 1 data/markup (`MD/HTML/TXT/JSON/YAML/CSV/XML`) and `PDF → TXT` |
| `crates/qc-engines/src/archive_conv.rs` | Tier 1 archives (`ZIP/7Z/TAR/TAR.GZ`) + runtime `.gz` tar-vs-plain sniffing |
| `crates/qc-engines/src/office_com.rs` | Tier 2 MS Office ProgID detection + hidden injection-safe COM automation (`CREATE_NO_WINDOW`) |
| `crates/qc-engines/src/manifest.rs` | Tier 3 GitHub manifest fetch + embedded fallback, HTTPS download, SHA-256 verify, cancel, atomic extract, cache cleanup |
| `crates/qc-engines/src/cli_engines.rs` | Tier 3 out-of-process CLI wrappers (`FFmpeg`, `LibreOffice`, `PDF Renderer`, `ImageMagick`) |
| `crates/qc-engines/src/registry.rs` | `EngineRouter` dispatching jobs across Tier 1 → Tier 2 → Tier 3 |
| `crates/qc-shell/src/reg_menu.rs` | `HKCU` cascading classic context menu registration + manifest-tracked `unregister` |
| `crates/qc-shell/src/batch.rs` | Named Pipe single-instance batch aggregator (150 ms debounce / 500 ms cap) + bounded worker pool |
| `crates/qc-shell/src/notify.rs` | `Notifier` trait, native Windows Toast notifications, optional system tray controller |
| `crates/qc-app/src/main.rs` | Single GUI-subsystem entry point (`convert`, `settings`, `register`, `unregister`) |
| `crates/qc-app/src/ui_settings.rs` | `eframe`/`egui` Settings window (General, Context Menu, Quality, Engines) |
| `crates/qc-app/src/ui_progress.rs` | Optional Taskbar Progress window (per-file bar, Cancel, Open Folder) |
| `installer/quickconvert.iss` | Inno Setup per-user Windows installer (`PrivilegesRequired=lowest`) |

---

### Task 1: Toolchain Setup, Git Repository, and Cargo Workspace Scaffold

**Files:**
- Create: `Cargo.toml`
- Create: `LICENSE`
- Create: `.gitignore`
- Create: `engines.json`
- Create: `locales/en.json`
- Create: `locales/tr.json`
- Create: `crates/qc-core/Cargo.toml`, `crates/qc-core/src/lib.rs`
- Create: `crates/qc-engines/Cargo.toml`, `crates/qc-engines/src/lib.rs`
- Create: `crates/qc-shell/Cargo.toml`, `crates/qc-shell/src/lib.rs`
- Create: `crates/qc-app/Cargo.toml`, `crates/qc-app/src/main.rs`

**Interfaces:**
- Consumes: Rust stable toolchain (`x86_64-pc-windows-gnu`) on host.
- Produces: Compilable 4-crate workspace (`qc-core`, `qc-engines`, `qc-shell`, `qc-app`), root `engines.json`, `locales/{en,tr}.json`, MIT `LICENSE`.

- [ ] **Step 1: Verify or install lightweight Rust GNU Windows toolchain (`x86_64-pc-windows-gnu`, zero MSVC)**

Run: `rustc --version; cargo --version`
Expected: If missing, download official `rustup-init.exe` from `https://win.rustup.rs/x86_64` (or `winget install --id Rustlang.Rustup -e`) and run `rustup-init.exe -y --default-host x86_64-pc-windows-gnu --profile default` (NO Visual Studio Build Tools). Re-run `& "$env:USERPROFILE\.cargo\bin\rustc.exe" --version; & "$env:USERPROFILE\.cargo\bin\cargo.exe" --version` and confirm `rustc 1.8x+` targeting `x86_64-pc-windows-gnu`.

- [ ] **Step 2: Initialize git repository and commit design docs**

Run: `git init; git status`
Expected: Clean initialized repo showing untracked `docs/superpowers/...`.

- [ ] **Step 3: Create workspace root files and stub crates**

Create:
- `.gitignore` ignoring `/target`, `*.tmp`, `installer/Output/`, `.DS_Store`.
- `LICENSE` with standard MIT License text.
- `Cargo.toml` defining workspace members `["crates/qc-core", "crates/qc-engines", "crates/qc-shell", "crates/qc-app"]`, `resolver = "2"`, shared `[workspace.package]` (`version = "0.1.0"`, `edition = "2021"`, `license = "MIT"`), and `[profile.release]` (`lto = "thin"`, `codegen-units = 1`, `strip = true`, `opt-level = "s"`).
- Minimal `Cargo.toml` and `src/lib.rs` / `src/main.rs` stubs for each crate with workspace dependency links (`qc-engines` -> `qc-core`, `qc-shell` -> `qc-core`, `qc-app` -> `qc-core`, `qc-engines`, `qc-shell`).
- Initial `engines.json` with schema `version: 1` and entries for `ffmpeg`, `libreoffice`, `pdf_renderer`, `imagemagick` (each with `id`, `display_name`, `version`, `url`, `sha256`, `approx_size_mb`, `executable_rel_path`, `license`).
- Initial `locales/en.json` and `locales/tr.json` with keys for `menu.convert_to`, `menu.settings`, `settings.title`, `notify.done`, `notify.failed`, `notify.downloading`.

- [ ] **Step 4: Write workspace smoke test and verify build**

Add a `#[test] fn workspace_links()` in `crates/qc-core/src/lib.rs` asserting `env!("CARGO_PKG_VERSION") == "0.1.0"`.
Run: `cargo test --workspace`
Expected: PASS across all 4 workspace crates with 0 errors.

- [ ] **Step 5: Commit**

```powershell
git add .gitignore LICENSE Cargo.toml Cargo.lock engines.json locales crates docs
git commit -m "chore: scaffold QuickConvert Rust workspace and spec"
```

---

### Task 2: `qc-core` — Format Matrix, Safe Config, i18n, and Atomic Output Engine

**Files:**
- Create: `crates/qc-core/src/format.rs`
- Create: `crates/qc-core/src/config.rs`
- Create: `crates/qc-core/src/i18n.rs`
- Create: `crates/qc-core/src/output.rs`
- Create: `crates/qc-core/src/converter.rs`
- Modify: `crates/qc-core/Cargo.toml` (`serde`, `serde_json`, `thiserror`, `trash`, `tempfile` dev-dep, `windows-sys` for OS locale)
- Modify: `crates/qc-core/src/lib.rs`

**Interfaces:**
- Consumes: `locales/en.json`, `locales/tr.json` (embedded via `include_str!`).
- Produces:
  - `pub enum Category { Image, DocumentData, AudioVideo, Archive }`
  - `pub enum Format` (all v1 formats from Spec §2) with `from_extension(ext: &str) -> Option<Format>`, `extension(&self) -> &'static str`, `display_label(&self) -> &'static str`, `category(&self) -> Category`, `is_input_only(&self) -> bool`
  - `pub const MAX_SUBMENU_ITEMS: usize = 16;`
  - `pub fn valid_targets(src: Format) -> Vec<Format>` (never includes `src`, never includes input-only formats `Heic/Heif/Svg/Psd`)
  - `pub fn default_menu_targets(src: Format) -> Vec<Format>` (capped at `<= 14`)
  - `pub fn registry_input_extensions() -> Vec<&'static str>` (includes `"tgz"`, `"gz"`, never `"tar.gz"`)
  - `pub enum VisibilityMode { Silent, TaskbarProgress, SystemTray }`
  - `pub enum LanguageMode { English, SystemDefault }`
  - `pub struct QualityPresets { pub image_quality: u8, pub video_preset: VideoPreset, pub audio_bitrate_kbps: u16 }`
  - `pub struct AppConfig` with `load_from(path: &Path) -> AppConfig` (safe defaults on missing/corrupt JSON), `save_to(&self, path: &Path) -> Result<()>`, `default_config_path() -> PathBuf`
  - `pub struct LocaleCatalog` with `resolve(mode: LanguageMode, os_locale: Option<&str>) -> LocaleCatalog`, `t(&self, key: &str) -> String`
  - `pub enum ConversionOutput { SingleFile(PathBuf), Directory { dir: PathBuf, files: Vec<PathBuf> } }`
  - `pub struct AtomicOutputFile` (`new_near(src, target_ext)`, `temp_path()`, `commit() -> io::Result<PathBuf>`) and `pub struct AtomicOutputDir` (`new_near(src)`, `dir_path()`, `commit() -> io::Result<PathBuf>`) — `Drop` deletes staging temp artifact if uncommitted
  - `pub fn move_to_recycle_bin(path: &Path) -> Result<()>`
  - `pub enum EngineId { Builtin, MsOffice, Ffmpeg, LibreOffice, PdfRenderer, ImageMagick }`
  - `pub struct ConversionJob { pub source: PathBuf, pub target: Format, pub quality: QualityPresets, pub recycle_original: bool }`
  - `pub enum ProgressUpdate { Started { total: usize }, ItemProgress { index: usize, fraction: f32, message: String }, EngineDownloading { engine: EngineId, fraction: f32 }, Finished { succeeded: usize, failed: usize } }`
  - `pub trait Converter: Send + Sync { fn requirement(&self, src: Format, dst: Format) -> Option<EngineId>; fn convert(&self, job: &ConversionJob, cancel: &AtomicBool, on_progress: &dyn Fn(f32)) -> Result<ConversionOutput, ConversionError>; }`

- [ ] **Step 1: Write failing tests for format matrix, config fallback, i18n, and atomic outputs**

Write unit tests in `crates/qc-core/src/{format,config,i18n,output}.rs` covering:
```rust
#[test]
fn format_matrix_rules() {
    assert!(!valid_targets(Format::Jpg).contains(&Format::Jpg));
    assert!(!valid_targets(Format::Png).contains(&Format::Heic));
    assert!(!valid_targets(Format::Png).contains(&Format::Svg));
    assert!(!valid_targets(Format::Png).contains(&Format::Psd));
    assert!(valid_targets(Format::Heic).contains(&Format::Png));
    assert!(valid_targets(Format::Pdf).contains(&Format::Png));
    assert!(valid_targets(Format::Pdf).contains(&Format::Txt));
    for ext in registry_input_extensions() {
        assert!(!ext.contains('.'), "Windows SystemFileAssociations forbids multi-dot: {ext}");
        let fmt = Format::from_extension(ext).unwrap();
        assert!(default_menu_targets(fmt).len() <= 14);
    }
    assert!(registry_input_extensions().contains(&"gz"));
    assert!(registry_input_extensions().contains(&"tgz"));
}

#[test]
fn corrupt_or_missing_config_returns_safe_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let missing = AppConfig::load_from(&dir.path().join("missing.json"));
    assert_eq!(missing.language, LanguageMode::English);
    assert_eq!(missing.visibility, VisibilityMode::Silent);
    assert_eq!(missing.quality.image_quality, 90);
    assert!(!missing.recycle_original);
    assert!(missing.use_ms_office);

    let bad = dir.path().join("bad.json");
    std::fs::write(&bad, "{ truncated").unwrap();
    let recovered = AppConfig::load_from(&bad);
    assert_eq!(recovered.language, LanguageMode::English);
    assert_eq!(recovered.visibility, VisibilityMode::Silent);
}

#[test]
fn i18n_defaults_english_and_falls_back_cleanly() {
    let en = LocaleCatalog::resolve(LanguageMode::English, Some("tr-TR"));
    assert_eq!(en.t("menu.convert_to"), "Convert to");
    let tr = LocaleCatalog::resolve(LanguageMode::SystemDefault, Some("tr-TR"));
    assert_eq!(tr.t("menu.convert_to"), "Dönüştür");
    let unknown = LocaleCatalog::resolve(LanguageMode::SystemDefault, Some("ja-JP"));
    assert_eq!(unknown.t("menu.convert_to"), "Convert to");
}

#[test]
fn atomic_file_and_dir_handle_collisions_and_rollback_on_drop() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("photo.jpg");
    std::fs::write(&src, b"orig").unwrap();
    std::fs::write(dir.path().join("photo.png"), b"existing").unwrap();

    // Uncommitted temp file must be cleaned up on drop, existing file untouched
    let temp_copy;
    {
        let staged = AtomicOutputFile::new_near(&src, "png").unwrap();
        temp_copy = staged.temp_path().to_path_buf();
        std::fs::write(&temp_copy, b"partial").unwrap();
    }
    assert!(!temp_copy.exists());
    assert_eq!(std::fs::read(dir.path().join("photo.png")).unwrap(), b"existing");

    // Committed file resolves collision to "photo (1).png"
    let staged = AtomicOutputFile::new_near(&src, "png").unwrap();
    std::fs::write(staged.temp_path(), b"new").unwrap();
    let final_path = staged.commit().unwrap();
    assert_eq!(final_path.file_name().unwrap(), "photo (1).png");

    // Multi-output directory resolves collision and rolls back on drop
    std::fs::create_dir(dir.path().join("photo")).unwrap();
    let staged_dir = AtomicOutputDir::new_near(&src).unwrap();
    std::fs::write(staged_dir.dir_path().join("page-001.png"), b"p1").unwrap();
    let final_dir = staged_dir.commit().unwrap();
    assert_eq!(final_dir.file_name().unwrap(), "photo (1)");
    assert!(final_dir.join("page-001.png").exists());
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p qc-core`
Expected: FAIL (modules/symbols not defined).

- [ ] **Step 3: Implement `format.rs`, `config.rs`, `i18n.rs`, `output.rs`, and `converter.rs` in `crates/qc-core/src/`**

Implement exact interfaces above. Key details:
- `AppConfig` uses `#[serde(default)]` on struct and fields so partial/older configs deserialize cleanly, while invalid JSON falls back to `AppConfig::default()`.
- `AtomicOutputFile` and `AtomicOutputDir` stage in `<source_dir>` with a unique hidden prefix (`.qc-tmp-<pid>-<rand>`) so `std::fs::rename` stays atomic on the same volume, retrying collision counter `(1)`, `(2)`, ... without overwriting existing entries.
- `LocaleCatalog::detect_windows_locale()` queries `GetUserDefaultLocaleName` via `windows-sys`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p qc-core`
Expected: PASS (all unit tests green).

- [ ] **Step 5: Commit**

```powershell
git add crates/qc-core locales
git commit -m "feat(core): add format matrix, config, i18n, and atomic output staging"
```

---

### Task 3: `qc-engines` Tier 1 — Pure-Rust Image, Data/Markup, PDF→TXT, and Archive Converters

**Files:**
- Create: `crates/qc-engines/src/image_conv.rs`
- Create: `crates/qc-engines/src/data_conv.rs`
- Create: `crates/qc-engines/src/archive_conv.rs`
- Modify: `crates/qc-engines/Cargo.toml` (`image`, `resvg`, `tiny-skia`, `printpdf`, `lopdf`, `pulldown-cmark`, `serde_json`, `serde_yml`, `csv`, `quick-xml`, `zip`, `sevenz-rust`, `tar`, `flate2`, `tempfile` dev-dep)
- Modify: `crates/qc-engines/src/lib.rs`

**Interfaces:**
- Consumes: `qc_core::converter::{Converter, ConversionJob, EngineId, ConversionError}`, `qc_core::output::{ConversionOutput, AtomicOutputFile, AtomicOutputDir}`, `qc_core::format::Format`.
- Produces:
  - `pub struct Tier1ImageConverter;` implementing `Converter` (`JPG/PNG/WebP/BMP/GIF/TIFF/ICO/AVIF/SVG → raster/PDF`; multi-frame `GIF`/`TIFF` → `ConversionOutput::Directory` with `frame-001.<ext>`, 1-frame → `ConversionOutput::SingleFile`).
  - `pub struct Tier1DataConverter;` implementing `Converter` (`MD ↔ HTML/TXT`, `JSON ↔ YAML/CSV/XML`, `PDF → TXT`).
  - `pub struct Tier1ArchiveConverter;` implementing `Converter` (`ZIP ↔ 7Z ↔ TAR ↔ TAR.GZ`, plus `.tgz` and runtime-sniffed `.gz` handling both tar-wrapped `.tar.gz` and plain single-file `.log.gz`).

- [ ] **Step 1: Write failing tests for Tier 1 image, data, PDF→TXT, and archive conversions (including Review Focus edge cases)**

Write tests in `crates/qc-engines/tests/tier1_tests.rs`:
```rust
#[test]
fn image_jpg_to_png_and_pdf_and_svg_to_png() { /* generate 4x4 RGB PNG/JPG and minimal <svg>, assert valid output headers & dimensions */ }

#[test]
fn animated_gif_to_png_writes_sibling_subfolder_and_single_frame_writes_file() {
    // 2-frame GIF -> Directory with frame-001.png, frame-002.png
    // 1-frame GIF -> SingleFile "<stem>.png"
}

#[test]
fn corrupt_image_returns_typed_error_and_leaves_no_temp_file() {
    // Write b"not-a-jpg" to broken.jpg -> assert Err(ConversionError::InvalidInput(_))
    // Assert directory still contains only broken.jpg (no .qc-tmp-* or broken.png)
}

#[test]
fn data_conversions_md_json_yaml_csv_xml_and_pdf_to_txt() {
    // MD -> HTML & TXT; JSON array of objects -> YAML, CSV, XML; generated single-page PDF -> TXT containing expected phrase
}

#[test]
fn archive_roundtrip_and_plain_gz_vs_tar_gz_sniffing() {
    // ZIP -> 7Z -> TAR -> TAR.GZ -> ZIP preserving file names & bytes
    // Plain gzipped "server.log.gz" (not tar) -> ZIP containing "server.log" with exact bytes (no tar parse crash)
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p qc-engines --test tier1_tests`
Expected: FAIL (converters not implemented).

- [ ] **Step 3: Implement `image_conv.rs`, `data_conv.rs`, and `archive_conv.rs`**

Implementation notes:
- `Tier1ImageConverter`: uses `image` crate (`ImageReader` with format guessing fallback), `resvg` + `tiny-skia` for SVG rasterization, `printpdf` for embedding raster image onto a page sized to image dimensions, respects `job.quality.image_quality` for JPEG/WebP, checks `cancel` between frames, and cleans up via `AtomicOutputFile`/`AtomicOutputDir` on error. For `AVIF`, support decoding via `image` and encoding either via `image`/`ravif` (if compile-clean on MSVC) or return `None` so `EngineRouter` delegates to Tier 3.
- `Tier1ArchiveConverter`: for `.gz` input, decompresses into a buffered reader / temp file and checks tar header magic (`"ustar"` at byte offset 257 or valid tar entry parse). If valid tar, iterates entries; otherwise treats decompressed payload as a single entry named by stripping `.gz` (e.g. `server.log`). Guards against Zip-Slip (`..` path traversal) by sanitizing archive member paths before writing/re-packing.
- `Tier1DataConverter`: uses `lopdf` to extract text streams for `PDF → TXT`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p qc-engines --test tier1_tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add crates/qc-engines
git commit -m "feat(engines): implement Tier 1 pure-Rust image, data, and archive converters"
```

---

### Task 4: `qc-engines` Tier 2 — Microsoft Office Detection & Silent COM Conversion

**Files:**
- Create: `crates/qc-engines/src/office_com.rs`
- Modify: `crates/qc-engines/Cargo.toml` (`winreg`)
- Modify: `crates/qc-engines/src/lib.rs`

**Interfaces:**
- Consumes: `qc_core::converter::{Converter, ConversionJob, EngineId, ConversionError}`, `qc_core::output::{ConversionOutput, AtomicOutputFile}`, `qc_core::format::Format`.
- Produces:
  - `pub enum OfficeApp { Word, Excel, PowerPoint }`
  - `pub struct OfficeDetector` with `detect_installed() -> InstalledOffice` (checks `HKCR\Word.Application\CLSID`, `Excel.Application\CLSID`, `PowerPoint.Application\CLSID`)
  - `pub struct Tier2OfficeConverter` with `new(installed: InstalledOffice)` implementing `Converter` for `DOC/DOCX/RTF/ODT → PDF`, `DOC ↔ DOCX`, `XLS/XLSX/ODS → PDF`, `PPT/PPTX/ODP → PDF`
  - `pub(crate) fn build_office_command(app: OfficeApp, src: &Path, dst: &Path, target: Format) -> OfficeCommandSpec` (sets `QC_SRC_PATH` and `QC_DST_PATH` environment variables; script reads `$env:QC_SRC_PATH` / `$env:QC_DST_PATH` — zero string interpolation of user paths!)

- [ ] **Step 1: Write failing tests for Office routing, ProgID detection, and injection-safe Unicode path handling**

Write unit tests in `crates/qc-engines/src/office_com.rs`:
```rust
#[test]
fn office_routing_maps_extensions_to_apps() {
    let all = InstalledOffice { word: true, excel: true, powerpoint: true };
    let conv = Tier2OfficeConverter::new(all);
    assert_eq!(conv.requirement(Format::Docx, Format::Pdf), Some(EngineId::MsOffice));
    assert_eq!(conv.requirement(Format::Xlsx, Format::Pdf), Some(EngineId::MsOffice));
    assert_eq!(conv.requirement(Format::Pptx, Format::Pdf), Some(EngineId::MsOffice));
    assert_eq!(conv.requirement(Format::Doc, Format::Docx), Some(EngineId::MsOffice));
    assert_eq!(conv.requirement(Format::Jpg, Format::Pdf), None);

    let none = InstalledOffice::default();
    assert_eq!(Tier2OfficeConverter::new(none).requirement(Format::Docx, Format::Pdf), None);
}

#[test]
fn office_command_passes_unicode_and_metacharacters_via_env_never_script() {
    let evil = PathBuf::from(r"C:\Users\Şükrü\My Docs & (2026)\report'; Start-Process calc; #.docx");
    let dst = PathBuf::from(r"C:\Users\Şükrü\My Docs & (2026)\.qc-tmp.pdf");
    let spec = build_office_command(OfficeApp::Word, &evil, &dst, Format::Pdf);
    assert!(!spec.script.contains("Start-Process"), "user path must never be interpolated into script");
    assert!(!spec.script.contains("Şükrü"));
    assert_eq!(spec.env_src, evil);
    assert_eq!(spec.env_dst, dst);
    assert!(spec.creation_flags & 0x0800_0000 != 0, "must set CREATE_NO_WINDOW");
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p qc-engines office_com`
Expected: FAIL (`office_com` not implemented).

- [ ] **Step 3: Implement `office_com.rs`**

Implementation notes:
- Launch `powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -Command <static_script>` with `std::os::windows::process::CommandExt::creation_flags(0x0800_0000)` (`CREATE_NO_WINDOW`), passing `QC_SRC_PATH`, `QC_DST_PATH`, and numeric format code via `.env(...)`.
- Static PowerShell scripts wrap COM object creation in `try { ... } finally { ... }` so `$doc.Close($false)` and `$app.Quit()` always run on the instance this process created, never touching existing user Office windows (`DisplayAlerts = 0`, `Visible = $false`).
- Convert into an `AtomicOutputFile` temp path (with proper `.pdf`/`.docx` extension so Office doesn't append a duplicate extension) and call `commit()` on zero exit status.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p qc-engines office_com`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add crates/qc-engines
git commit -m "feat(engines): add Tier 2 MS Office detection and hidden COM converter"
```

---

### Task 5: `qc-engines` Tier 3 Manager — GitHub `engines.json` Manifest, Verified Download & Cache

**Files:**
- Create: `crates/qc-engines/src/manifest.rs`
- Modify: `crates/qc-engines/Cargo.toml` (`reqwest` with `blocking`, `native-tls`; `sha2`, `hex`)
- Modify: `crates/qc-engines/src/lib.rs`

**Interfaces:**
- Consumes: root `engines.json` (embedded fallback via `include_str!`), `qc_core::converter::EngineId`.
- Produces:
  - `pub struct EngineManifest { pub version: u32, pub engines: Vec<EngineSpec> }`
  - `pub struct EngineSpec { pub id: EngineId, pub display_name: String, pub version: String, pub url: String, pub sha256: String, pub approx_size_mb: u32, pub executable_rel_path: String, pub license: String }`
  - `pub struct EngineStatus { pub spec: EngineSpec, pub installed: bool, pub executable_path: Option<PathBuf>, pub disk_bytes: u64 }`
  - `pub struct EngineManager` with:
    - `new(cache_root: PathBuf, manifest_url: String) -> Self`
    - `default_cache_root() -> PathBuf` (`%LocalAppData%\QuickConvert\engines`)
    - `load_manifest(&self) -> EngineManifest` (tries HTTPS fetch with short timeout, falls back to embedded `engines.json`)
    - `status_all(&self) -> Vec<EngineStatus>`
    - `ensure_installed(&self, id: EngineId, cancel: &AtomicBool, on_progress: &dyn Fn(f32)) -> Result<PathBuf, EngineDownloadError>`
    - `remove_engine(&self, id: EngineId) -> io::Result<()>`

- [ ] **Step 1: Write failing tests for download, SHA-256 verification, cancellation, offline fallback, and atomic extraction**

Write tests in `crates/qc-engines/tests/manifest_tests.rs` using a local `std::net::TcpListener` serving a real tiny ZIP archive:
```rust
#[test]
fn downloads_verifies_sha256_extracts_atomically_and_removes() {
    // Serve a ZIP containing "bin/ffmpeg.exe" (dummy bytes) + matching SHA-256 in manifest
    // Assert ensure_installed returns <cache>/ffmpeg/bin/ffmpeg.exe
    // Assert second call hits local cache without hitting HTTP server
    // Assert status_all reports installed == true and disk_bytes > 0
    // Assert remove_engine deletes directory cleanly
}

#[test]
fn sha256_mismatch_aborts_before_extraction_and_cleans_temp() {
    // Serve valid ZIP but put wrong sha256 in manifest
    // Assert Err(EngineDownloadError::ChecksumMismatch { .. })
    // Assert <cache>/ffmpeg does NOT exist and no .tmp files remain in <cache>
}

#[test]
fn cancelled_or_offline_download_leaves_cache_clean() {
    // Pre-set cancel = AtomicBool::new(true) -> Err(EngineDownloadError::Cancelled), no partial dirs
    // Point manifest & download URL to closed localhost port -> Err(EngineDownloadError::Network(_)), embedded manifest still loads cleanly
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p qc-engines --test manifest_tests`
Expected: FAIL (`manifest` not implemented).

- [ ] **Step 3: Implement `manifest.rs`**

Implementation notes:
- Stream download in 64 KB chunks into `<cache_root>\.dl-<id>-<rand>.tmp`, updating `Sha256` hasher and `on_progress(downloaded / total)` while polling `cancel.load(Ordering::Relaxed)`.
- Verify lowercase hex SHA-256 matches `spec.sha256` before opening ZIP.
- Extract ZIP (with Zip-Slip path sanitization) into `<cache_root>\.extract-<id>-<rand>\`, verify `executable_rel_path` exists inside it, then atomically rename to `<cache_root>\<id>\`. Delete staging temp file/dir via RAII guard on any error or cancel.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p qc-engines --test manifest_tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add crates/qc-engines engines.json
git commit -m "feat(engines): add GitHub engine manifest manager with SHA-256 verified downloads"
```

---

### Task 6: `qc-engines` Tier 3 CLI Wrappers & Unified `EngineRouter`

**Files:**
- Create: `crates/qc-engines/src/cli_engines.rs`
- Create: `crates/qc-engines/src/registry.rs`
- Modify: `crates/qc-engines/src/lib.rs`

**Interfaces:**
- Consumes: `qc_core::*`, `Tier1ImageConverter`, `Tier1DataConverter`, `Tier1ArchiveConverter`, `Tier2OfficeConverter`, `EngineManager`.
- Produces:
  - `pub struct CliEngineConverter { pub manager: Arc<EngineManager> }` wrapping:
    - `FFmpeg`: audio/video (`MP4, MKV, MOV, WebM, AVI, GIF, MP3, WAV, FLAC, OGG, M4A, AAC, OPUS`), applying `QualityPresets` (`video_preset`, `audio_bitrate_kbps`), parsing `out_time_us` / `progress` stderr lines for progress reporting.
    - `LibreOffice`: `--headless --nologo --nodefault --norestore -env:UserInstallation=file:///<unique_temp_dir> --convert-to <ext> --outdir <temp_out> <src>` (isolated user profile prevents lock failures when user already has LibreOffice open).
    - `PdfRenderer` (`pdftoppm` / PDFium CLI): renders `PDF → PNG/JPG/WebP` into temp dir; if 1 page produced, commits via `AtomicOutputFile` (`SingleFile`); if 2+ pages, renames to zero-padded `page-001.<ext>` inside `AtomicOutputDir` (`Directory`).
    - `ImageMagick`: `HEIC/HEIF/PSD → raster/PDF` (and fallback for formats Tier 1 declines).
  - `pub struct EngineRouter` with:
    - `new(config: &AppConfig, manager: Arc<EngineManager>) -> Self`
    - `required_engine(&self, src: Format, dst: Format) -> Result<EngineId, ConversionError>` (Tier 1 → Tier 2 if `config.use_ms_office` & Office app installed → Tier 3)
    - `convert(&self, job: &ConversionJob, cancel: &AtomicBool, on_event: &dyn Fn(RouterEvent)) -> Result<ConversionOutput, ConversionError>`

- [ ] **Step 1: Write failing tests for CLI argument building (Unicode/spaces/CREATE_NO_WINDOW), PDF 1-page vs multi-page output selection, and `EngineRouter` tier priority**

Write tests in `crates/qc-engines/tests/router_tests.rs`:
```rust
#[test]
fn router_prefers_tier1_then_tier2_when_enabled_then_tier3() {
    // JPG -> PNG => Builtin
    // DOCX -> PDF with use_ms_office=true & word=true => MsOffice
    // DOCX -> PDF with use_ms_office=false (or word=false) => LibreOffice
    // MP4 -> MP3 => Ffmpeg
    // PDF -> PNG => PdfRenderer
    // HEIC -> JPG => ImageMagick
}

#[test]
fn cli_args_preserve_unicode_and_spaces_and_isolate_libreoffice_profile() {
    let src = PathBuf::from(r"C:\Users\Şükrü\My Clips & (2026)\clip #1.mp4");
    let dst = PathBuf::from(r"C:\Users\Şükrü\My Clips & (2026)\.qc-tmp.mp3");
    let ff = build_ffmpeg_args(&src, &dst, Format::Mp3, &QualityPresets::default());
    assert!(ff.iter().any(|a| a == src.as_os_str()));
    assert!(ff.iter().any(|a| a == dst.as_os_str()));

    let lo = build_libreoffice_args(&src, Path::new(r"C:\tmp\out"), Path::new(r"C:\tmp\prof"), Format::Pdf);
    assert!(lo.iter().any(|a| a.to_string_lossy().starts_with("-env:UserInstallation=file:///")));
}

#[test]
fn pdf_render_normalizer_outputs_single_file_for_one_page_and_subfolder_for_many() {
    // 1 rendered PNG -> SingleFile "<stem>.png"
    // 3 rendered PNGs -> Directory "<stem>\" containing page-001.png, page-002.png, page-003.png
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p qc-engines --test router_tests`
Expected: FAIL (`cli_engines` / `registry` not implemented).

- [ ] **Step 3: Implement `cli_engines.rs` and `registry.rs`**

Implementation notes:
- Every `std::process::Command` passes args directly as `OsString` (never through `cmd.exe /C`) and sets `creation_flags(0x0800_0000)` (`CREATE_NO_WINDOW`).
- Poll `cancel` while child process runs; if cancelled, kill child process and let RAII `AtomicOutputFile`/`AtomicOutputDir` delete temp outputs.
- For `EngineRouter::convert`, if the chosen engine is Tier 3 and not installed, emit `RouterEvent::EngineDownloadStarted` / progress updates while calling `manager.ensure_installed(...)`, then immediately execute conversion.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p qc-engines --test router_tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add crates/qc-engines
git commit -m "feat(engines): add Tier 3 CLI wrappers and unified EngineRouter"
```

---

### Task 7: `qc-shell` — `HKCU` Classic Context Menu Registration & Manifest-Tracked Cleanup

**Files:**
- Create: `crates/qc-shell/src/reg_menu.rs`
- Modify: `crates/qc-shell/Cargo.toml` (`winreg`, `serde`, `serde_json`, `thiserror`, `tempfile` dev-dep)
- Modify: `crates/qc-shell/src/lib.rs`

**Interfaces:**
- Consumes: `qc_core::format::{Format, registry_input_extensions, default_menu_targets, MAX_SUBMENU_ITEMS}`, `qc_core::config::AppConfig`, `qc_core::i18n::LocaleCatalog`.
- Produces:
  - `pub struct RegistryMenuManager { root_subkey: String, tracking_file: PathBuf }`
  - `pub fn production(tracking_file: PathBuf) -> Self` (uses `Software\Classes\SystemFileAssociations`)
  - `pub fn with_custom_root(root_subkey: String, tracking_file: PathBuf) -> Self` (enables isolated live-Registry tests under `Software\QuickConvertTest\<uuid>`)
  - `pub fn register(&self, exe_path: &Path, config: &AppConfig, catalog: &LocaleCatalog) -> Result<usize, ShellError>`
  - `pub fn unregister(&self) -> Result<usize, ShellError>`

- [ ] **Step 1: Write failing tests for HKCU registration, 16-item cap, Unicode exe path quoting, language sync, and zero-orphan cleanup**

Write tests in `crates/qc-shell/tests/reg_menu_tests.rs` using `RegistryMenuManager::with_custom_root` (cleaned up on drop):
```rust
#[test]
fn register_writes_cascading_menu_quotes_unicode_exe_and_enforces_16_item_cap() {
    let dir = tempfile::tempdir().unwrap();
    let test_root = format!(r"Software\QuickConvertTest\reg_{}", std::process::id());
    let mgr = RegistryMenuManager::with_custom_root(test_root.clone(), dir.path().join("tracked.json"));
    let exe = PathBuf::from(r"C:\Users\Şükrü\App Data\QuickConvert\quickconvert.exe");
    let cfg = AppConfig::default();
    let en = LocaleCatalog::resolve(LanguageMode::English, None);

    let count = mgr.register(&exe, &cfg, &en).unwrap();
    assert!(count > 10);

    // Inspect .jpg\shell\QuickConvert directly via winreg
    // Verify MUIVerb == "Convert to", SubCommands == "", Icon == "\"<exe>\",0"
    // Verify child subkeys <= 16, no "jpg" self-target, command == "\"<exe>\" convert --to png \"%1\""
    // Verify .tar.gz is NOT registered, .gz and .tgz ARE registered

    // Re-register after disabling Archive category & switching to SystemDefault (tr-TR)
    // Verify old .zip\shell\QuickConvert key is removed (no drift) and MUIVerb == "Dönüştür"

    // Unregister and verify zero QuickConvert subkeys remain under test_root
    mgr.unregister().unwrap();
    // Clean up test_root itself
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p qc-shell --test reg_menu_tests`
Expected: FAIL (`reg_menu` not implemented).

- [ ] **Step 3: Implement `reg_menu.rs`**

Implementation notes:
- Before writing new keys, read previously tracked extensions from `tracking_file` and remove `QuickConvert` verb keys for any extension that is no longer enabled (prevents drift when user disables formats or upgrades).
- For each enabled input extension:
  - Create `<root>\.<ext>\shell\QuickConvert` with `MUIVerb = catalog.t("menu.convert_to")`, `SubCommands = ""`, `Icon = format!("\"{}\",0", exe_path.display())`.
  - Cap target list at `MAX_SUBMENU_ITEMS - 1` (15, or 14 if `Settings...` entry is enabled), write numbered subkeys `shell\01_<ext>`, `02_<ext>`, ... with `MUIVerb = fmt.display_label()` and `command\(Default) = format!("\"{}\" convert --to {} \"%1\"", exe_path.display(), fmt.extension())`.
  - Optionally write `shell\99_settings` with `CommandFlags = 0x20u32` (top separator) and command `format!("\"{}\" settings", exe_path.display())`.
- Persist the newly registered extension list atomically to `tracking_file`.
- `unregister()` reads `tracking_file` unioned with `registry_input_extensions()`, deletes `<root>\.<ext>\shell\QuickConvert` recursively if present, and removes `tracking_file`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p qc-shell --test reg_menu_tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add crates/qc-shell
git commit -m "feat(shell): add HKCU classic context menu registration and tracked cleanup"
```

---

### Task 8: `qc-shell` — Named Pipe Batch Coordinator & Bounded Worker Pool

**Files:**
- Create: `crates/qc-shell/src/batch.rs`
- Modify: `crates/qc-shell/Cargo.toml` (`windows` or `windows-sys` with `Win32_System_Pipes`, `Win32_System_Threading`, `Win32_Storage_FileSystem`)
- Modify: `crates/qc-shell/src/lib.rs`

**Interfaces:**
- Consumes: `qc_core::converter::{ConversionJob, EngineId}`.
- Produces:
  - `pub enum BatchRole { Coordinator(Vec<PathBuf>), DelegatedToCoordinator }`
  - `pub struct BatchConfig { pub pipe_prefix: String, pub debounce_ms: u64, pub max_wait_ms: u64 }` (production defaults: `debounce_ms = 150`, `max_wait_ms = 500`)
  - `pub fn aggregate_invocation(target_ext: &str, file_path: PathBuf, cfg: &BatchConfig) -> io::Result<BatchRole>`
  - `pub fn max_parallelism_for(engine: EngineId) -> usize` (`min(4, cpus)` for `Builtin`, `1` for `MsOffice`, `2` for `Ffmpeg`/`LibreOffice`/`PdfRenderer`/`ImageMagick`)
  - `pub fn run_batch<F, T>(items: Vec<PathBuf>, max_workers: usize, cancel: &AtomicBool, worker: F) -> Vec<(PathBuf, Result<T, ConversionError>)>`

- [ ] **Step 1: Write failing tests for concurrent Named Pipe aggregation and bounded worker pool**

Write tests in `crates/qc-shell/tests/batch_tests.rs`:
```rust
#[test]
fn concurrent_invocations_aggregate_into_single_coordinator_batch() {
    // Spawn 8 threads simultaneously calling aggregate_invocation("png", path_i, unique_test_pipe_cfg)
    // Assert exactly 1 thread returns BatchRole::Coordinator(paths) with all 8 paths collected
    // Assert the other 7 threads return BatchRole::DelegatedToCoordinator
}

#[test]
fn worker_pool_respects_parallelism_bound_and_cancellation() {
    // Run 6 items with max_workers = 2, track AtomicUsize active count -> assert peak <= 2
    // Verify cancel flag stops remaining unstarted items promptly
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p qc-shell --test batch_tests`
Expected: FAIL (`batch` not implemented).

- [ ] **Step 3: Implement `batch.rs`**

Algorithm for `aggregate_invocation`:
1. Acquire a named Windows Mutex `Local\<pipe_prefix>-lock-<target_ext>` briefly to decide role cleanly (or attempt `CreateNamedPipeW` with `FILE_FLAG_FIRST_PIPE_INSTANCE`).
2. If this process created the first pipe instance: accept client connections in a non-blocking/overlapped or dedicated reader thread while timing `debounce_ms` since the last received path (capped at `max_wait_ms` total), reading UTF-8 length-prefixed path payloads, then close the pipe and return `BatchRole::Coordinator(collected_paths)`.
3. Otherwise (ERROR_ACCESS_DENIED / ERROR_PIPE_BUSY): connect via `CreateFileW` (with brief `WaitNamedPipeW` retry up to 200 ms), write length-prefixed UTF-8 path, flush, and return `BatchRole::DelegatedToCoordinator`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p qc-shell --test batch_tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add crates/qc-shell
git commit -m "feat(shell): add Named Pipe multi-file batch aggregator and worker pool"
```

---

### Task 9: `qc-shell` — Windows Toast Notifications & Optional System Tray Controller

**Files:**
- Create: `crates/qc-shell/src/notify.rs`
- Modify: `crates/qc-shell/Cargo.toml` (`tray-icon`, `tauri-winrt-notification`)
- Modify: `crates/qc-shell/src/lib.rs`

**Interfaces:**
- Consumes: `qc_core::config::VisibilityMode`, `qc_core::i18n::LocaleCatalog`, `qc_core::converter::ProgressUpdate`.
- Produces:
  - `pub enum ToastKind { Info, Progress { fraction: f32 }, Success, Error }`
  - `pub trait Notifier: Send + Sync { fn send(&self, title: &str, body: &str, kind: ToastKind); }`
  - `pub struct NotificationPolicy { pub visibility: VisibilityMode, pub notify_on_short_success: bool }` with `should_emit(&self, kind: ToastKind, elapsed_ms: u64) -> bool`
  - `pub struct WindowsToastNotifier` implementing `Notifier` (uses registered AppUserModelID `"QuickConvert.App"`, never panics if Windows notifications are disabled)
  - `pub struct TrayHandle` (creates optional `tray-icon` with tooltip + menu items `Settings...` and `Quit` when `VisibilityMode::SystemTray` is active)

- [ ] **Step 1: Write failing tests for notification suppression policy**

Write unit tests in `crates/qc-shell/src/notify.rs`:
```rust
#[test]
fn silent_mode_suppresses_short_success_when_disabled_but_always_shows_errors_and_long_jobs() {
    let policy = NotificationPolicy { visibility: VisibilityMode::Silent, notify_on_short_success: false };
    assert!(!policy.should_emit(ToastKind::Success, 400));
    assert!(policy.should_emit(ToastKind::Success, 2500));
    assert!(policy.should_emit(ToastKind::Error, 100));
    assert!(policy.should_emit(ToastKind::Progress { fraction: 0.5 }, 2500));

    let verbose = NotificationPolicy { visibility: VisibilityMode::Silent, notify_on_short_success: true };
    assert!(verbose.should_emit(ToastKind::Success, 400));

    // When TaskbarProgress window is active, redundant progress toasts are suppressed
    let win_mode = NotificationPolicy { visibility: VisibilityMode::TaskbarProgress, notify_on_short_success: false };
    assert!(!win_mode.should_emit(ToastKind::Progress { fraction: 0.5 }, 3000));
    assert!(win_mode.should_emit(ToastKind::Error, 100));
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p qc-shell notify`
Expected: FAIL (`notify` not implemented).

- [ ] **Step 3: Implement `notify.rs`**

Implementation notes:
- `WindowsToastNotifier` dispatches via `tauri-winrt-notification` (MIT/Apache-2.0) and logs/swallows non-fatal OS toast errors so conversion never fails because Focus Assist / Do Not Disturb is active.
- `TrayHandle` wraps `tray-icon` cleanly behind `Option<TrayIcon>` so Silent mode allocates zero tray resources.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p qc-shell notify`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add crates/qc-shell
git commit -m "feat(shell): add Windows toast notification policy and optional system tray"
```

---

### Task 10: `qc-app` — Console-Free CLI Entry, `egui` Settings UI & Optional Taskbar Progress Window

**Files:**
- Create: `crates/qc-app/build.rs`
- Create: `crates/qc-app/assets/quickconvert.ico`
- Create: `crates/qc-app/src/cli.rs`
- Create: `crates/qc-app/src/ui_settings.rs`
- Create: `crates/qc-app/src/ui_progress.rs`
- Modify: `crates/qc-app/Cargo.toml` (`eframe`, `egui`, `winresource` build-dep)
- Modify: `crates/qc-app/src/main.rs`

**Interfaces:**
- Consumes: `qc_core::*`, `qc_engines::{EngineManager, EngineRouter}`, `qc_shell::{RegistryMenuManager, aggregate_invocation, run_batch, WindowsToastNotifier, NotificationPolicy, TrayHandle}`.
- Produces:
  - `pub enum CliCommand { Convert { target: Format, path: PathBuf }, Settings, Register, Unregister }`
  - `pub fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<CliCommand, String>`
  - `quickconvert.exe` built unconditionally with `#![windows_subsystem = "windows"]` so neither debug nor release builds ever flash a console window
  - Settings UI (`eframe::NativeOptions`, light/dark aware, 4 tabs: **General**, **Context Menu** with live 16-item cap indicator + instant `RegistryMenuManager::register` on Apply/Save, **Quality**, **Engines** with Download / Remove buttons & MS Office toggle)
  - Optional Taskbar Progress Window (`ui_progress.rs`): shown ONLY when `config.visibility == VisibilityMode::TaskbarProgress`, displaying per-file progress bar, engine download progress, **Cancel** button wired to `Arc<AtomicBool>`, and **Open Folder** button (`explorer.exe /select,<path>`).

- [ ] **Step 1: Write failing tests for CLI argument parsing and Settings 16-item cap validation**

Write unit tests in `crates/qc-app/src/cli.rs` and `crates/qc-app/src/ui_settings.rs`:
```rust
#[test]
fn cli_parses_convert_settings_register_unregister() {
    let cmd = parse_args(["quickconvert.exe", "convert", "--to", "png", r"C:\My Photos\a b.jpg"].map(String::from)).unwrap();
    assert_eq!(cmd, CliCommand::Convert { target: Format::Png, path: PathBuf::from(r"C:\My Photos\a b.jpg") });

    assert_eq!(parse_args(["quickconvert.exe", "settings"].map(String::from)).unwrap(), CliCommand::Settings);
    assert_eq!(parse_args(["quickconvert.exe", "register"].map(String::from)).unwrap(), CliCommand::Register);
    assert_eq!(parse_args(["quickconvert.exe", "unregister"].map(String::from)).unwrap(), CliCommand::Unregister);
    // No args defaults to Settings so double-clicking the exe opens Settings cleanly
    assert_eq!(parse_args(["quickconvert.exe"].map(String::from)).unwrap(), CliCommand::Settings);
}

#[test]
fn settings_menu_selection_enforces_16_item_cap() {
    // Attempting to enable >14 format targets when "Settings..." menu item is enabled returns Err / clamps to max allowed (14, or 15 without Settings entry)
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p qc-app`
Expected: FAIL (`cli` not implemented).

- [ ] **Step 3: Implement `build.rs`, icon asset, `cli.rs`, `ui_settings.rs`, `ui_progress.rs`, and `main.rs`**

Implementation notes:
- Generate a clean 32x32 + 256x256 `.ico` asset in `crates/qc-app/assets/quickconvert.ico` and embed it via `winresource` in `build.rs` so `quickconvert.exe,0` renders cleanly in the Windows right-click context menu.
- In `main.rs` for `CliCommand::Convert`:
  1. Load `AppConfig` and `LocaleCatalog`.
  2. Call `aggregate_invocation(target.extension(), path, &BatchConfig::default())`. If `DelegatedToCoordinator`, exit immediately with code `0`.
  3. If `Coordinator(paths)`:
     - In `VisibilityMode::Silent` or `VisibilityMode::SystemTray`: run `EngineRouter` + `run_batch` on worker threads without creating any window (zero taskbar entry), driving `WindowsToastNotifier` (and optional `TrayHandle`).
     - In `VisibilityMode::TaskbarProgress`: launch `ui_progress` window fed via `std::sync::mpsc::channel`, closing cleanly when complete (or remaining open on error).
  4. If `config.recycle_original` is `true` and a file converted with `Ok(_)`, move original via `move_to_recycle_bin(&src)`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p qc-app`
Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add crates/qc-app
git commit -m "feat(app): add console-free CLI entry, Settings UI, and optional taskbar progress window"
```

---

### Task 11: Per-User Windows Installer, English README, Release Size Check & End-to-End Verification

**Files:**
- Create: `installer/quickconvert.iss`
- Create: `README.md`

**Interfaces:**
- Consumes: `target/release/quickconvert.exe`, `LICENSE`, `engines.json`.
- Produces: Per-user Inno Setup script (`PrivilegesRequired=lowest`, installs to `{localappdata}\QuickConvert`, Start Menu Settings shortcut, `[Run]` `quickconvert.exe register`, `[UninstallRun]` `quickconvert.exe unregister`, optional prompt to remove cached engines & config), English `README.md` (overview, supported formats, privacy/offline model, third-party engine licenses, build & portable ZIP instructions).

- [ ] **Step 1: Author `installer/quickconvert.iss` and English `README.md`**

Key Inno Setup values pinned from spec:
- `PrivilegesRequired=lowest`
- `DefaultDirName={localappdata}\QuickConvert`
- `[Icons]` creates Start Menu shortcut `QuickConvert Settings` targeting `{app}\quickconvert.exe` with `Parameters: "settings"`
- `[Run]` executes `{app}\quickconvert.exe` with `Parameters: "register"; Flags: runhidden`
- `[UninstallRun]` executes `{app}\quickconvert.exe` with `Parameters: "unregister"; Flags: runhidden`
- `[Code]` `CurUninstallStepChanged(usPostUninstall)` optionally asks whether to delete `%LocalAppData%\QuickConvert\engines` and `%AppData%\QuickConvert`.

- [ ] **Step 2: Build release binary and verify global binary size constraint**

Run: `cargo build --release -p qc-app; (Get-Item target\release\quickconvert.exe).Length / 1MB`
Expected: Exit code `0`, binary size `< 25 MB`.

- [ ] **Step 3: Run full workspace test suite and end-to-end Tier 1 conversion smoke test**

Run: `cargo test --workspace`
Expected: All unit & integration tests PASS with 0 failures.

Run a smoke test invoking `target\release\quickconvert.exe convert --to png <temp_jpg>` on a test JPG containing spaces and Unicode characters in its filename, verifying the PNG is created beside it, original is untouched, and exit code is `0`.

- [ ] **Step 4: Compile installer if Inno Setup (`iscc`) is available**

Run: `if (Get-Command iscc -ErrorAction SilentlyContinue) { iscc installer\quickconvert.iss } else { Write-Output "iscc not installed; script validated statically" }`
Expected: Installer builds cleanly if `iscc` is installed (or script ready for GitHub Actions release workflow).

- [ ] **Step 5: Commit**

```powershell
git add installer README.md
git commit -m "chore: add per-user Windows installer script and English README"
```
