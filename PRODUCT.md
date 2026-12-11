# Product

<!-- impeccable:product-schema 1 -->

## Platform

windows

## Users

Everyday Windows 10/11 users who convert files occasionally in File Explorer (images, PDFs, Office documents, audio/video, archives) and want a "set it and forget it" utility. They rarely open Settings; when they do, they want immediate clarity without deciphering technical jargon or crowded controls.

## Product Purpose

QuickConvert provides fast, 100% offline, local file conversion directly from the classic Windows right-click context menu (**Convert to ▸ `<format>`**). The GUI surfaces exist solely to let users configure preferences/context-menu targets/quality/engines (`Settings`) and monitor or cancel active batches (`Taskbar Progress`). Success means effortless scannability, instant trust, and zero friction so the user returns to their files in seconds.

## Positioning

Native Rust (~14 MB), zero-admin per-user `HKCU` Registry shell integration with zero `explorer.exe` DLL injection, non-destructive sibling output by default, and a 3-tier engine architecture (Built-in Rust → installed MS Office COM → on-demand SHA-256-verified FFmpeg, LibreOffice, Poppler, ImageMagick).

## Operating Context

- Runs on Windows 10 and Windows 11 (x64) alongside File Explorer in both Light and Dark Windows system themes.
- Built with Rust `eframe` / `egui` `0.38` (`glow` renderer, `default_fonts`, `system_fonts`); no WebView, Electron, or HTML/CSS runtime.
- Two desktop utility surfaces in Operate mode:
  - **Settings window** (`crates/qc-app/src/ui_settings.rs`, default `680x540`, min `560x440`): 4 tabs (`General`, `ContextMenu`, `Quality`, `Engines`), sticky bottom action bar (`Save & Apply`, `Close`, status banner).
  - **Taskbar Progress window** (`crates/qc-app/src/ui_progress.rs`, default `420x200`, min `360x180`): live conversion/engine-download progress, error scroll area, `Open Folder` / `Cancel` / `Close`, auto-closes `800 ms` after clean completion.
- Full localization in English (`locales/en.json`) and Turkish (`locales/tr.json`), with automated test coverage checking every `.t("...")` key.

## Capabilities and Constraints

- Keep `eframe` / `egui` `0.38` as the UI framework (preserve fast startup and small binary footprint).
- Preserve the 4-tab Settings structure (`General`, `ContextMenu`, `Quality`, `Engines`) and all existing EN/TR localization keys and user-facing copy unless explicitly requested.
- Respect Windows Explorer's 16-item static submenu cap (`14` format targets when `Settings...` is shown, `15` otherwise).
- Respect existing layout regression tests: bottom action bar stays compact (`< 80px` height) with buttons visible even under long error messages; Engine cards remain vertically compact across frames; Settings and Progress windows support both Light and Dark system themes.

## Brand Commitments

- **Product name:** QuickConvert.
- **Icon & brand anchor:** `assets/icon.png` and embedded `crates/qc-app/assets/quickconvert.ico` — a rounded Cobalt Blue square (`#3B82F6` → `#1D4ED8`, `#2563EB` core) with bold white opposing horizontal swap arrows so it feels native in Windows File Explorer. Preserve this icon and brand anchor.

## Evidence on Hand

- App icon: `assets/icon.png`, `crates/qc-app/assets/quickconvert.ico`
- Localization catalogs: `locales/en.json`, `locales/tr.json`
- UI implementation & layout tests: `crates/qc-app/src/ui_settings.rs`, `crates/qc-app/src/ui_progress.rs`
- Shell integration: `crates/qc-shell/src/reg_menu.rs`, `crates/qc-shell/src/notify.rs`
- No marketing testimonials, user metrics, or external design system files exist; do not fabricate any.

## Product Principles

1. **Invisible until needed:** Utility chrome stays calm, restrained, and immediately legible so occasional users finish in seconds.
2. **Earned Windows familiarity:** Respect desktop conventions, clear hierarchy, and both Windows Light and Dark system themes without feeling like a generic developer debug panel.
3. **Trust through clarity:** Communicate engine tiers, Explorer's 16-item limit, and download/conversion states transparently without clutter.
4. **Lightweight discipline:** Visual craft lives in native `egui` primitives, system typography, and disciplined layout tokens — never heavy assets or runtime bloat.
