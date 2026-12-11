---
version: 1
slug: "crates-qc-app-src-ui-settings-rs"
primary_target: "crates/qc-app/src/ui_settings.rs"
related_targets: ["crates/qc-app/src/ui_progress.rs"]
---

# Surface Brief: QuickConvert Settings & Taskbar Progress

- **Scope:** `crates/qc-app/src/ui_settings.rs`, `crates/qc-app/src/ui_progress.rs`, `crates/qc-app/src/theme.rs`
- **Visitor mode:** Operate
- **Audience & job:** Everyday Windows 10/11 users opening Settings occasionally to pick language, theme (`System / Light / Dark`), visibility mode, context-menu targets, quality presets, or Tier 3 engines, and glancing at Taskbar Progress while a batch runs.
- **Constraints:** Preserve Rust `eframe`/`egui` `0.38`, 4 tabs (`General`, `ContextMenu`, `Quality`, `Engines`), EN/TR locale coverage, `assets/icon.png` teal brand anchor, Explorer's 16-item cap, Light + Dark parity, and all layout/behavior regression tests.

## Direction contract

THESIS: QuickConvert owns a calm Nordic Utility Sheet aesthetic — a cool-sage tinted shell holding crisp elevated section sheets and QuickConvert teal strictly for active selection, primary save, and readiness — refusing both stock developer-gray ImGui panels and loud neon dark-only power-tool chrome.

OWN-WORLD: Dual-theme palette derived from `assets/icon.png` teal (`#0D9488` light / `#2DD4BF` dark) on cool-sage tinted grounds (`#F2F5F4` light / `#131918` dark) with crisp flat cards (`#FFFFFF` / `#1B2321`), 1px hairline strokes (`#DCE5E2` / `#2A3633`), `Segoe UI` system sans at locked integer steps (`15px` section heading, `13px` body/controls, `11px` hints), and semantic state dots/pills (teal Ready, hollow ring Not installed, amber Downloading, red Error).

STORY: The user opens Settings, immediately recognizes clear grouped sheets and tabs, sees what is active or installed at a glance via state dots and tabular counters (`12 / 14`, `90%`), adjusts Language/Theme/Visibility or engines in seconds, and clicks Save & Apply with unambiguous feedback.

FIRST VIEWPORT: Top tinted header bar (`Panel::top`) with 4 horizontal tabs carrying a 2px teal bottom accent on the active tab and right-aligned update pill when available; scrollable central canvas with spacious flat section sheets separated by tinted shell ground; sticky bottom footer bar (`Panel::bottom`) with left status banner and right primary teal `Save & Apply` + neutral `Close`. Progress window (`420x200`) mirrors the exact shell/sheet/teal-bar/tabular-status language.

FORM: Nordic Utility Sheet — candidate 5 of 7 grounded directions (raised by integer type scale, geometric state dots, surface-contrast sheets, single-voice labeling, and tabular numeric readouts), seed:e1ebe55473ca5e22.

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance.
