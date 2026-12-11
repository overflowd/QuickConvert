---
name: QuickConvert
description: Cool-slate Monochrome controls paired with Whisper Steel Blue signals and a native Cobalt Blue Windows shell icon.
colors:
  primary-graphite-light: "#20252E"
  primary-graphite-hover: "#14181F"
  primary-silver-dark: "#E6EAF0"
  signal-steel-light: "#3B6FD4"
  signal-steel-text-light: "#2D5AB8"
  signal-steel-soft-light: "#EBF1FC"
  signal-steel-dark: "#6B9BF2"
  signal-steel-text-dark: "#8AB3F8"
  signal-steel-soft-dark: "#1B2536"
  shell-slate-light: "#F4F6F9"
  header-slate-light: "#ECF0F5"
  sheet-white-light: "#FFFFFF"
  border-slate-light: "#D8E0EA"
  ink-primary-light: "#181C24"
  ink-secondary-light: "#515B6E"
  shell-slate-dark: "#13161B"
  header-slate-dark: "#0E1115"
  sheet-slate-dark: "#1A1E26"
  border-slate-dark: "#2C3442"
  ink-primary-dark: "#EEF1F6"
  ink-secondary-dark: "#9AA5B8"
  progress-fill-light: "#93B4E8"
  progress-fill-dark: "#35558C"
  warning-amber-light: "#A16207"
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
    backgroundColor: "{colors.primary-graphite-light}"
    textColor: "{colors.sheet-white-light}"
    rounded: "{rounded.control}"
    padding: "5px 12px"
    height: "28px"
  button-primary-hover:
    backgroundColor: "{colors.primary-graphite-hover}"
  sheet-card:
    backgroundColor: "{colors.sheet-white-light}"
    rounded: "{rounded.sheet}"
    padding: "12px 14px"
  nav-tab-active:
    backgroundColor: "{colors.signal-steel-soft-light}"
    textColor: "{colors.ink-primary-light}"
    height: "30px"
  segmented-choice-active:
    backgroundColor: "{colors.primary-graphite-light}"
    textColor: "{colors.sheet-white-light}"
    rounded: "{rounded.control}"
    height: "26px"
---

# Design System: QuickConvert

## Overview

**Creative North Star: "Monochrome Chrome, Whisper-Blue Signal"**

QuickConvert bridges two goals without compromise: in Windows File Explorer, its **Cobalt Blue** swap-arrow icon (`assets/icon.png`) reads immediately like a native Windows system tool; inside `Settings` and `Taskbar Progress`, all interactive buttons, segmented choices, checkboxes, and radio controls stay calm **cool-graphite monochrome** (`#20252E` Light / `#E6EAF0` Dark) so the interface never feels like a Bootstrap web form.

Harmony between the blue shell icon and the monochrome window is achieved through **cool-slate neutral grounds** (`#F4F6F9` / `#13161B`) and muted **Whisper Steel Blue** (`#3B6FD4` / `#6B9BF2`) reserved strictly for fine structural signals: the 2px active tab underline, geometric Ready dots, hover focus hairlines, links, and calm progress fill.

**Key Characteristics:**
- Native Cobalt Blue shell/window/tray icon paired with zero-Bootstrap monochrome buttons and toggles.
- Cool-slate tinted canvas separating crisp flat 1px-bordered section sheets — zero nested cards.
- Whisper Steel Blue restricted to thin signals (2px active tab indicator, 8px Ready dots, hover hairlines, links, progress fill).
- Native Windows `Segoe UI` typography at locked integer steps paired with `Consolas` tabular counters (`12 / 14`, `90%`).

## Colors

### Primary (Monochrome Controls)
- **Cool Graphite / Cool Silver** (`primary-graphite-light` `#20252E` with `#FFFFFF` ink, `15.1:1` / `primary-silver-dark` `#E6EAF0` with `#111419` ink, `14.8:1`): Primary action buttons (`Save & Apply`, `Update Now`, `Open Folder`), selected segmented choices, and checked checkboxes/radios.

### Secondary (Whisper Steel Blue Signal)
- **Whisper Steel Blue** (`signal-steel-light` `#3B6FD4` / `signal-steel-dark` `#6B9BF2`): 2px active tab bottom indicator, solid Ready state dots, and control hover/active hairlines.
- **Steel Blue Text & Soft Wash** (`signal-steel-text-light` `#2D5AB8` / `signal-steel-text-dark` `#8AB3F8`, `signal-steel-soft-light` / `signal-steel-soft-dark`): Links, active tab wash, update notification pill, and non-error footer confirmation text.
- **Calm Steel Progress Fill** (`progress-fill-light` `#93B4E8` / `progress-fill-dark` `#35558C`): Calibrated so centered percentage text stays ≥6.8:1 legible across 0%–100% in both modes.

### Neutral
- **Shell Canvas** (`shell-slate-light` / `shell-slate-dark`), **Header Band** (`header-slate-light` / `header-slate-dark`), **Sheet Surface** (`sheet-white-light` / `sheet-slate-dark`), **Hairline Borders & Dividers**, and **Primary/Secondary Ink** — all tinted slightly cool-slate so the Cobalt Blue icon belongs naturally to the window.

### Semantic States
- **Amber Warning** (`warning-amber-light` / `warning-amber-dark`): Active download indicator ring and Explorer 16-item submenu cap warning.
- **Crimson Error** (`error-crimson-light` / `error-crimson-dark`): Save/validation errors and progress error panels.

### Named Rules
**The No-Blue-Buttons Rule.** Never paint primary buttons, segmented toggles, or checkboxes in solid saturated blue; keep filled controls monochrome graphite/silver and let Whisper Steel Blue speak only through thin lines, dots, links, and progress bars.

## Typography

**Body & UI Font:** `Segoe UI` (loaded from Windows `Fonts\segoeui.ttf`, falling back to `egui` defaults)
**Tabular / Meta Font:** `Consolas` (loaded from Windows `Fonts\consola.ttf`, falling back to `egui` defaults)

### Hierarchy
- **Heading** (`15px`, semibold): Section card titles.
- **Body & Controls** (`13px`, regular/semibold): Radio labels, checkboxes, buttons, top navigation tabs, and primary progress status line.
- **Small / Hint** (`11.5px`, regular): Secondary explanations and engine metadata lines.
- **Mono Meta** (`12px`, semibold): Right-aligned tabular counters (`12 / 14`, `90%`).

## Layout

- **Settings Window:** Default `680x540`, minimum `560x440`. Top navigation bar (`Panel::top`), scrollable central canvas (`CentralPanel`), sticky bottom footer (`Panel::bottom`, `< 52px` height).
- **Progress Window:** Default `420x200`, minimum `360x180`. Single sheet card on tinted shell canvas with right-aligned action strip.

## Elevation & Depth

Flat by default (`Shadow::NONE`), using cool-slate tonal layering and 1px hairline borders. Transient popups (`ComboBox`) carry a soft `0 4px 12px` shadow.

### Named Rules
**The Zero-Nesting Rule.** Never place a bordered card inside another card. Separate related groups inside a single sheet with a 1px `subtle_divider`.

## Shapes

- **Sheet Cards:** `8px` radius, 1px hairline border.
- **Controls (Buttons, Segmented Choices, Error Box):** `6px` radius.
- **Top Navigation Tabs:** `6px 6px 0 0` top corners with `2px` Whisper Steel Blue bottom bar.
- **Progress Bars & Header Update Pill:** `5px` bar, `12px` pill.

## Components

### Buttons (`theme::primary_button`)
- Monochrome Graphite (`#20252E` + white) in Light mode; Cool Silver (`#E6EAF0` + `#111419`) in Dark mode. `28px` height, `6px` radius.

### Segmented Choices (`theme::segmented_choice`)
- Monochrome inverted active state matching `primary_button`, `26px` height, `6px` radius.

### Navigation (`theme::nav_tab`)
- Quiet Steel Blue soft wash, bold primary-ink label, and crisp `2px` Whisper Steel Blue bottom underline.

### Geometric State Dots (`theme::status_dot`)
- Solid Whisper Steel Blue (`Ready`), hollow muted ring (`Not installed`), amber ringed dot (`Busy`), solid crimson (`Error`).

## Do's and Don'ts

### Do:
- **Do** keep `primary_fill` / `on_primary` monochrome and `accent` Whisper Steel Blue separated in `theme::Palette`.
- **Do** read active colors via `theme::palette(ui)` across `System`, `Light`, and `Dark` modes.
- **Do** use `pal.progress_fill` for `ProgressBar` fill so percentage readouts stay legible in both modes.

### Don't:
- **Don't** fill buttons or segmented controls with saturated web blue.
- **Don't** nest `sheet_card` or `compact_card` containers inside each other.
- **Don't** use Unicode emojis as status icons inside the desktop GUI; use `theme::status_dot`.
