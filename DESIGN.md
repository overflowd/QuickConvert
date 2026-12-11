---
name: QuickConvert
description: Calm Nordic Utility Sheet design system for QuickConvert's native Rust/egui Windows desktop windows.
colors:
  teal-accent: "#0F766E"
  teal-accent-hover: "#0B5E57"
  teal-accent-text: "#0B6B63"
  teal-accent-soft: "#E3F5F2"
  teal-accent-dark: "#14B8A6"
  teal-accent-text-dark: "#5EEAD4"
  shell-sage-light: "#F2F5F4"
  header-sage-light: "#E8EFED"
  sheet-white-light: "#FFFFFF"
  border-sage-light: "#D6E1DE"
  ink-primary-light: "#182220"
  ink-secondary-light: "#4B5D59"
  shell-slate-dark: "#131918"
  header-slate-dark: "#0F1413"
  sheet-slate-dark: "#1B2321"
  border-slate-dark: "#2D3936"
  ink-primary-dark: "#EDF3F1"
  ink-secondary-dark: "#9DB0AB"
  warning-amber-light: "#B45309"
  warning-amber-dark: "#FBBF24"
  error-crimson-light: "#B91C1C"
  error-crimson-dark: "#F87171"
typography:
  heading:
    fontFamily: "Segoe UI, system-ui, sans-serif"
    fontSize: "15px"
    fontWeight: 600
  body:
    fontFamily: "Segoe UI, system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 400
  label:
    fontFamily: "Segoe UI, system-ui, sans-serif"
    fontSize: "11.5px"
    fontWeight: 400
  mono:
    fontFamily: "Consolas, monospace"
    fontSize: "12px"
    fontWeight: 600
rounded:
  bar: "5px"
  control: "6px"
  sheet: "8px"
  pill: "12px"
spacing:
  xs: "4px"
  sm: "6px"
  md: "10px"
  lg: "14px"
  shell: "16px"
components:
  button-primary:
    backgroundColor: "{colors.teal-accent}"
    textColor: "{colors.sheet-white-light}"
    rounded: "{rounded.control}"
    padding: "5px 12px"
    height: "28px"
  button-primary-hover:
    backgroundColor: "{colors.teal-accent-hover}"
  sheet-card:
    backgroundColor: "{colors.sheet-white-light}"
    rounded: "{rounded.sheet}"
    padding: "12px 14px"
  nav-tab-active:
    backgroundColor: "{colors.teal-accent-soft}"
    textColor: "{colors.teal-accent-text}"
    height: "30px"
  segmented-choice-active:
    backgroundColor: "{colors.teal-accent}"
    textColor: "{colors.sheet-white-light}"
    rounded: "{rounded.control}"
    height: "26px"
---

# Design System: QuickConvert

## Overview

**Creative North Star: "The Nordic Utility Sheet"**

QuickConvert's GUI surfaces (`Settings` and `Taskbar Progress`) follow a restrained, high-clarity utility aesthetic designed for occasional everyday Windows users. Rather than looking like a raw developer debug panel or a loud neon power-tool, the interface rests on a cool-sage tinted shell (`shell-sage-light` / `shell-slate-dark`) that lets flat elevated section sheets breathe cleanly without nested boxes or visual noise.

QuickConvert's teal swap-arrow icon (`assets/icon.png`) anchors the single functional accent color across both Windows Light and Dark modes (`System`, `Light`, `Dark`). Color earns its place strictly through state: active tabs, primary `Save & Apply` / `Update Now` / `Open Folder` actions, segmented toggles, progress fills, and geometric engine-readiness dots.

**Key Characteristics:**
- Dual Light and Dark themes (`ThemeMode::System`, `Light`, `Dark`) tuned to ≥4.5:1 text contrast on every surface.
- Cool-sage tinted canvas separating crisp flat 1px-bordered section sheets — zero nested cards.
- Native Windows `Segoe UI` typography at locked integer steps paired with `Consolas` for tabular counters (`12 / 14`, `90%`, `v0.2.2`).
- Geometric state dots (solid teal = Ready, hollow ring = Not installed, amber ring = Active download, solid red = Error).

## Colors

The palette pairs cool-sage tinted neutrals with a single functional brand teal derived from `assets/icon.png`, plus restrained semantic amber and crimson strictly for live states.

### Primary
- **QuickConvert Teal** (`teal-accent` light / `teal-accent-dark` dark): Active tab underline, primary action buttons (`Save & Apply`, `Update Now`, `Open Folder`), selected segmented choices, progress bar fill, and solid Ready dots.
- **Deep Teal Hover & Ink** (`teal-accent-hover`, `teal-accent-text` light / `teal-accent-text-dark` dark): Primary button border/hover state, links, installed-engine status line, and non-error footer confirmation text.
- **Soft Teal Wash** (`teal-accent-soft` light): Active top tab background wash and header update notification pill.

### Neutral
- **Shell Canvas** (`shell-sage-light` / `shell-slate-dark`): Main window canvas behind section sheets so grouping reads through tonal contrast.
- **Header Band** (`header-sage-light` / `header-slate-dark`): Top tab bar surface separated from content by a crisp 1px bottom hairline.
- **Sheet Surface** (`sheet-white-light` / `sheet-slate-dark`): Flat section cards and the sticky bottom footer bar.
- **Hairline Borders & Dividers** (`border-sage-light` / `border-slate-dark`): 1px structural card borders and quieter intra-card row dividers.
- **Primary & Secondary Ink** (`ink-primary-light` / `ink-primary-dark`, `ink-secondary-light` / `ink-secondary-dark`): High-contrast headings/labels and muted explanatory hints tinted from the same sage-neutral hue.

### Semantic States
- **Amber Warning** (`warning-amber-light` / `warning-amber-dark`): Active download indicator ring and Explorer 16-item submenu cap-reached warning.
- **Crimson Error** (`error-crimson-light` / `error-crimson-dark`): Validation/save failures, failed update checks, and progress error log panels.

### Named Rules
**The One-Accent Utility Rule.** QuickConvert teal appears exclusively on active selection, primary commits, progress fill, and Ready state dots — never as decorative backgrounds or inactive chrome.

**The Tinted-Neutral Rule.** Every neutral surface and muted label carries a subtle sage undertone matching the brand icon rather than sterile pure gray.

## Typography

**Body & UI Font:** `Segoe UI` (loaded from Windows `Fonts\segoeui.ttf`, falling back cleanly to `egui` default proportional fonts)
**Tabular / Meta Font:** `Consolas` (loaded from Windows `Fonts\consola.ttf`, falling back to `egui` default monospace)

**Character:** Familiar native Windows legibility with tight, predictable integer steps that preserve Turkish (`ğ ş ı İ ö ü ç`) and English clarity across `680x540` and `420x200` viewports.

### Hierarchy
- **Heading** (`15px`, semibold): Section card titles (`Language`, `Conversion Visibility`, `Target Formats per File Type`, `Downloadable Engines`).
- **Body & Controls** (`13px`, regular/semibold): Radio labels, checkboxes, buttons, top navigation tabs, and primary progress status line.
- **Small / Hint** (`11.5px`, regular): Secondary explanations (`recycle_note`, category hints, engine descriptions, license/size lines).
- **Mono Meta** (`12px`, semibold): Right-aligned tabular counters (`12 / 14`, `90%`, `v0.2.2`).

### Named Rules
**The No-Eyebrow Rule.** Section headings stand on their own weight — never place uppercase kicker labels or decorative numbering (`01 / 02`) above headings.

## Layout

- **Settings Window:** Default `680x540`, minimum `560x440`. Three-region chrome: top navigation bar (`Panel::top`, `16px` horizontal padding), scrollable central canvas (`CentralPanel`, `16px x 14px` outer padding, `10px` gap between section sheets), and sticky bottom footer (`Panel::bottom`, `< 52px` compact height).
- **Progress Window:** Default `420x200`, minimum `360x180`. Single centered sheet card on the tinted shell canvas with a right-aligned bottom action strip (`Open Folder`, `Cancel` / `Close`).
- **Engines List:** Tier 1 and Tier 2 share one compact top sheet with an internal divider; Tier 3 engine rows sit directly on the shell canvas as compact flat cards (`6px` vertical gap) to avoid nested containers and keep vertical height compact.

## Elevation & Depth

This system is **flat by default** and communicates hierarchy through **tonal surface layering + 1px hairline borders** (`header_bg` → `shell_bg` → `card_bg`). Drop shadows are disabled on windows and cards (`Shadow::NONE`) and reserved strictly for transient overlays such as `ComboBox` popups (`0 4px 12px`).

### Named Rules
**The Zero-Nesting Rule.** Never place a bordered card inside another card. Separate related groups inside a single sheet with a 1px `subtle_divider` instead.

## Shapes

- **Sheet Cards:** Gently rounded (`8px` radius) with 1px hairline border.
- **Controls (Buttons, Segmented Choices, Inputs, Error Box):** Crisp utility rounding (`6px` radius).
- **Top Navigation Tabs:** Top-rounded (`6px 6px 0 0`) anchored to the header bottom hairline with a `2px` teal active underline.
- **Progress Bars & Header Update Pill:** Compact rounding (`5px` bar, `12px` pill).

## Components

### Buttons
- **Shape:** `6px` corner radius, `28px` height (`12px` horizontal padding).
- **Primary (`theme::primary_button`):** Solid QuickConvert teal fill (`teal-accent` / `teal-accent-dark`) with high-contrast inverted text (`#FFFFFF` light / `#081C1A` dark). Used strictly for `Save & Apply`, `Update Now`, and completed `Open Folder`.
- **Secondary (default `egui::Button`):** Soft tinted control fill with 1px hairline border; border shifts to teal on hover with zero layout expansion (`expansion = 0.0`).

### Segmented Choices (`theme::segmented_choice`)
- **Style:** `26px` height pill-segments (`6px` radius) for small mutually exclusive sets (`System / Light / Dark`, `Fast / Balanced / High`, `128 / 192 / 320 kbps`). Selected choice takes solid teal fill; unselected uses neutral control fill.

### Sheet Cards (`theme::sheet_card`, `theme::compact_card`)
- **Style:** Flat `card_bg` surface, `8px` radius, 1px hairline border, zero shadow, `14px x 12px` padding (`12px x 9px` compact variant for engine rows).

### Navigation (`theme::nav_tab`)
- **Style:** Four horizontal tabs (`General`, `Context Menu`, `Quality`, `Engines`) inside the tinted top header band. Active tab receives soft teal wash, `accent_text` bold label, and a `2px` teal bottom indicator.

### Geometric State Dots (`theme::status_dot`)
- **Signature Component:** Crisp `8px` inline geometry communicating live status without wordy prefixes: solid teal circle (`Ready` / `Installed` / `Detected`), hollow muted ring (`Not installed` / `Not detected`), amber ringed dot (`Downloading` / `Converting`), and solid crimson circle (`Error`).

## Do's and Don'ts

### Do:
- **Do** read active colors via `theme::palette(ui)` so every widget adapts automatically across `System`, `Light`, and `Dark` modes.
- **Do** use `theme::primary_button` for at most one primary commit action per viewport (`Save & Apply` in Settings, `Open Folder` when Progress completes).
- **Do** keep tabular numbers (`12 / 14`, `90%`, `v0.2.2`) right-aligned in `section_header` metadata using `Consolas` monospace.
- **Do** preserve `1px` borders and `expansion = 0.0` on hover so desktop controls never jitter.

### Don't:
- **Don't** nest `sheet_card` or `compact_card` containers inside each other.
- **Don't** add thick colored left borders (`>1px`), glowing shadows, or gradient fills to utility cards.
- **Don't** use Unicode emojis as status icons inside the desktop GUI; use `theme::status_dot` instead.
- **Don't** hardcode Light-only or Dark-only `Color32` literals in `ui_settings.rs` or `ui_progress.rs` — add tokens to `theme::Palette`.
