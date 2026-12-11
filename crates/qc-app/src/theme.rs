//! Nordic Utility Sheet design tokens, dual Light/Dark styles, and reusable UI primitives
//! for QuickConvert's `egui` desktop windows.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Sense,
    Shadow, Stroke, TextStyle, Vec2, Visuals,
};
use qc_core::config::ThemeMode;
use std::sync::Arc;

/// Complete color palette for one theme polarity (Light or Dark).
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub shell_bg: Color32,
    pub header_bg: Color32,
    pub card_bg: Color32,
    pub control_fill: Color32,
    pub control_hover: Color32,
    pub control_active: Color32,
    pub border: Color32,
    pub divider: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub primary_fill: Color32,
    pub primary_hover: Color32,
    pub on_primary: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_soft: Color32,
    pub accent_soft_border: Color32,
    pub warning: Color32,
    pub warning_bg: Color32,
    pub error: Color32,
    pub error_bg: Color32,
    pub error_border: Color32,
    pub dot_muted: Color32,
    pub progress_track: Color32,
    pub progress_fill: Color32,
}

impl Palette {
    /// Cool-slate Light palette: monochrome Graphite controls paired with whisper Steel Blue signals
    /// to bridge QuickConvert's Cobalt Blue Windows shell icon without noisy blue buttons.
    pub const LIGHT: Self = Self {
        shell_bg: Color32::from_rgb(244, 246, 249),           // #F4F6F9
        header_bg: Color32::from_rgb(236, 240, 245),          // #ECF0F5
        card_bg: Color32::from_rgb(255, 255, 255),            // #FFFFFF
        control_fill: Color32::from_rgb(248, 250, 252),       // #F8FAFC
        control_hover: Color32::from_rgb(239, 243, 248),      // #EFF3F8
        control_active: Color32::from_rgb(227, 233, 242),     // #E3E9F2
        border: Color32::from_rgb(216, 224, 234),             // #D8E0EA
        divider: Color32::from_rgb(233, 238, 245),            // #E9EEF5
        text_primary: Color32::from_rgb(24, 28, 36),          // #181C24
        text_secondary: Color32::from_rgb(81, 91, 110),       // #515B6E
        primary_fill: Color32::from_rgb(32, 37, 46),          // #20252E (15.1:1 with white)
        primary_hover: Color32::from_rgb(20, 24, 31),         // #14181F
        on_primary: Color32::from_rgb(255, 255, 255),         // #FFFFFF
        accent: Color32::from_rgb(59, 111, 212),              // #3B6FD4 (whisper Steel Blue)
        accent_text: Color32::from_rgb(45, 90, 184),          // #2D5AB8 (6.3:1 on white)
        accent_soft: Color32::from_rgb(235, 241, 252),        // #EBF1FC
        accent_soft_border: Color32::from_rgb(194, 213, 245), // #C2D5F5
        warning: Color32::from_rgb(161, 98, 7),               // #A16207
        warning_bg: Color32::from_rgb(254, 249, 195),         // #FEF9C3
        error: Color32::from_rgb(185, 28, 28),                // #B91C1C
        error_bg: Color32::from_rgb(254, 242, 242),           // #FEF2F2
        error_border: Color32::from_rgb(248, 196, 196),       // #F8C4C4
        dot_muted: Color32::from_rgb(142, 154, 171),          // #8E9AAB
        progress_track: Color32::from_rgb(226, 232, 241),     // #E2E8F1
        progress_fill: Color32::from_rgb(147, 180, 232),      // #93B4E8 (8.1:1 with dark text)
    };

    /// Deep obsidian-slate Dark palette: crisp silver-white monochrome controls paired with soft
    /// Steel Blue structural signals.
    pub const DARK: Self = Self {
        shell_bg: Color32::from_rgb(19, 22, 27),              // #13161B
        header_bg: Color32::from_rgb(14, 17, 21),             // #0E1115
        card_bg: Color32::from_rgb(26, 30, 38),               // #1A1E26
        control_fill: Color32::from_rgb(34, 40, 51),          // #222833
        control_hover: Color32::from_rgb(42, 49, 63),         // #2A313F
        control_active: Color32::from_rgb(51, 59, 75),        // #333B4B
        border: Color32::from_rgb(44, 52, 66),                // #2C3442
        divider: Color32::from_rgb(36, 43, 55),               // #242B37
        text_primary: Color32::from_rgb(238, 241, 246),       // #EEF1F6
        text_secondary: Color32::from_rgb(154, 165, 184),     // #9AA5B8
        primary_fill: Color32::from_rgb(230, 234, 240),       // #E6EAF0 (14.8:1 with dark ink)
        primary_hover: Color32::from_rgb(255, 255, 255),      // #FFFFFF
        on_primary: Color32::from_rgb(17, 20, 25),            // #111419
        accent: Color32::from_rgb(107, 155, 242),             // #6B9BF2 (whisper Steel Blue)
        accent_text: Color32::from_rgb(138, 179, 248),        // #8AB3F8 (8.7:1 on dark card)
        accent_soft: Color32::from_rgb(27, 37, 54),           // #1B2536
        accent_soft_border: Color32::from_rgb(45, 65, 99),    // #2D4163
        warning: Color32::from_rgb(251, 191, 36),             // #FBBF24
        warning_bg: Color32::from_rgb(51, 37, 11),            // #33250B
        error: Color32::from_rgb(248, 113, 113),              // #F87171
        error_bg: Color32::from_rgb(56, 22, 22),              // #381616
        error_border: Color32::from_rgb(116, 44, 44),         // #742C2C
        dot_muted: Color32::from_rgb(110, 122, 143),          // #6E7A8F
        progress_track: Color32::from_rgb(37, 44, 56),        // #252C38
        progress_fill: Color32::from_rgb(53, 85, 140),        // #35558C (6.8:1 with light text)
    };

    pub fn for_dark_mode(dark_mode: bool) -> Self {
        if dark_mode {
            Self::DARK
        } else {
            Self::LIGHT
        }
    }
}

/// Returns the active Nordic Utility Sheet palette for the current `egui::Ui`.
pub fn palette(ui: &egui::Ui) -> Palette {
    Palette::for_dark_mode(ui.visuals().dark_mode)
}

/// Converts QuickConvert's persisted [`ThemeMode`] into `egui`'s [`egui::ThemePreference`].
pub fn to_theme_preference(mode: ThemeMode) -> egui::ThemePreference {
    match mode {
        ThemeMode::System => egui::ThemePreference::System,
        ThemeMode::Light => egui::ThemePreference::Light,
        ThemeMode::Dark => egui::ThemePreference::Dark,
    }
}

/// Applies the selected [`ThemeMode`] live to an `egui::Context`.
pub fn apply_theme_preference(ctx: &egui::Context, mode: ThemeMode) {
    let pref = to_theme_preference(mode);
    ctx.options_mut(|o| o.theme_preference = pref);
}

/// Installs fonts and registers both Light and Dark Nordic Utility Sheet styles on `ctx`.
pub fn install(ctx: &egui::Context, mode: ThemeMode) {
    install_windows_fonts(ctx);
    ctx.set_style_of(egui::Theme::Light, build_style(false));
    ctx.set_style_of(egui::Theme::Dark, build_style(true));
    apply_theme_preference(ctx, mode);
}

/// Loads Windows `Segoe UI` (and `Consolas` for tabular/mono readouts) when available,
/// falling back gracefully to `egui`'s bundled fonts if not present.
fn install_windows_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut changed = false;

    if let Some(segoe_bytes) = load_windows_font("segoeui.ttf") {
        fonts.font_data.insert(
            "segoe_ui".to_owned(),
            Arc::new(FontData::from_owned(segoe_bytes)),
        );
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe_ui".to_owned());
        changed = true;
    }

    if let Some(consolas_bytes) = load_windows_font("consola.ttf") {
        fonts.font_data.insert(
            "consolas".to_owned(),
            Arc::new(FontData::from_owned(consolas_bytes)),
        );
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "consolas".to_owned());
        changed = true;
    }

    if changed {
        ctx.set_fonts(fonts);
    }
}

fn load_windows_font(filename: &str) -> Option<Vec<u8>> {
    let windir = std::env::var_os("WINDIR")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    std::fs::read(windir.join("Fonts").join(filename)).ok()
}

fn build_style(dark_mode: bool) -> egui::Style {
    let pal = Palette::for_dark_mode(dark_mode);
    let mut style = egui::Style::default();

    // Locked integer-step type scale for calm Operate-mode readability.
    style.text_styles = [
        (TextStyle::Heading, FontId::new(15.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(13.0, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(13.0, FontFamily::Proportional)),
        (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(12.0, FontFamily::Monospace)),
    ]
    .into();

    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(12.0, 5.0);
    style.spacing.interact_size = Vec2::new(40.0, 26.0);
    style.spacing.indent = 20.0;
    style.spacing.slider_width = 240.0;
    style.spacing.combo_width = 160.0;
    style.spacing.scroll.bar_width = 6.0;

    let mut visuals = if dark_mode {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.override_text_color = Some(pal.text_primary);
    visuals.weak_text_color = Some(pal.text_secondary);
    visuals.hyperlink_color = pal.accent_text;
    visuals.warn_fg_color = pal.warning;
    visuals.error_fg_color = pal.error;

    visuals.panel_fill = pal.shell_bg;
    visuals.window_fill = pal.card_bg;
    visuals.faint_bg_color = pal.control_fill;
    visuals.extreme_bg_color = pal.progress_track;

    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(6);
    visuals.window_stroke = Stroke::new(1.0, pal.border);
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 12,
        spread: 0,
        color: Color32::from_black_alpha(if dark_mode { 90 } else { 24 }),
    };

    visuals.selection.bg_fill = pal.primary_fill;
    visuals.selection.stroke = Stroke::new(1.5, pal.on_primary);

    // Noninteractive containers & labels
    visuals.widgets.noninteractive.bg_fill = pal.card_bg;
    visuals.widgets.noninteractive.weak_bg_fill = pal.card_bg;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    // Inactive buttons, checkboxes, radios, combo boxes
    visuals.widgets.inactive.bg_fill = pal.control_fill;
    visuals.widgets.inactive.weak_bg_fill = pal.control_fill;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    // Hovered controls
    visuals.widgets.hovered.bg_fill = pal.control_hover;
    visuals.widgets.hovered.weak_bg_fill = pal.control_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
    visuals.widgets.hovered.expansion = 0.0;

    // Active/pressed controls
    visuals.widgets.active.bg_fill = pal.control_active;
    visuals.widgets.active.weak_bg_fill = pal.control_active;
    visuals.widgets.active.bg_stroke = Stroke::new(1.5, pal.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);
    visuals.widgets.active.expansion = 0.0;

    // Open ComboBox / popup trigger
    visuals.widgets.open.bg_fill = pal.accent_soft;
    visuals.widgets.open.weak_bg_fill = pal.accent_soft;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, pal.accent);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, pal.text_primary);
    visuals.widgets.open.corner_radius = CornerRadius::same(6);

    style.visuals = visuals;
    style
}

/// Top navigation bar frame (`header_bg` + subtle bottom hairline).
pub fn header_frame(pal: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(pal.header_bg)
        .inner_margin(Margin {
            left: 16,
            right: 16,
            top: 8,
            bottom: 0,
        })
        .stroke(Stroke::NONE)
}

/// Bottom sticky footer frame (`card_bg` + clean vertical padding).
pub fn footer_frame(pal: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(pal.card_bg)
        .inner_margin(Margin {
            left: 16,
            right: 16,
            top: 10,
            bottom: 10,
        })
        .stroke(Stroke::NONE)
}

/// Main canvas frame (`shell_bg` tinted ground with airy margins).
pub fn canvas_frame(pal: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(pal.shell_bg)
        .inner_margin(Margin {
            left: 16,
            right: 16,
            top: 14,
            bottom: 14,
        })
        .stroke(Stroke::NONE)
}

/// Elevated flat Nordic sheet card on `card_bg` with a 1px hairline border.
pub fn sheet_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    let pal = palette(ui);
    egui::Frame::new()
        .fill(pal.card_bg)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

/// Compact variant of [`sheet_card`] for repeated rows (e.g. downloadable engine cards).
pub fn compact_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    let pal = palette(ui);
    egui::Frame::new()
        .fill(pal.card_bg)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

/// Section title with optional right-aligned tabular metadata (e.g. `v0.2.2`, `12 / 14`).
pub fn section_header(ui: &mut egui::Ui, title: &str, right_meta: Option<(&str, bool)>) {
    let pal = palette(ui);
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(title)
                .size(15.0)
                .strong()
                .color(pal.text_primary),
        );
        if let Some((meta, is_error)) = right_meta {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let color = if is_error {
                    pal.error
                } else {
                    pal.text_secondary
                };
                ui.label(
                    egui::RichText::new(meta)
                        .family(FontFamily::Monospace)
                        .size(12.0)
                        .strong()
                        .color(color),
                );
            });
        }
    });
}

/// Quiet 1px horizontal divider inside a sheet card.
pub fn subtle_divider(ui: &mut egui::Ui) {
    let pal = palette(ui);
    ui.add_space(6.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [rect.left_center(), rect.right_center()],
        Stroke::new(1.0, pal.divider),
    );
    ui.add_space(6.0);
}

/// Top navigation tab with quiet wash and crisp 2px whisper Steel Blue bottom indicator when active.
pub fn nav_tab(ui: &mut egui::Ui, selected: bool, label: &str) -> egui::Response {
    let pal = palette(ui);
    let text = if selected {
        egui::RichText::new(label)
            .size(13.0)
            .strong()
            .color(pal.text_primary)
    } else {
        egui::RichText::new(label)
            .size(13.0)
            .color(pal.text_secondary)
    };

    let fill = if selected {
        pal.accent_soft
    } else {
        Color32::TRANSPARENT
    };

    let resp = ui.add(
        egui::Button::new(text)
            .fill(fill)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius {
                nw: 6,
                ne: 6,
                sw: 0,
                se: 0,
            })
            .min_size(Vec2::new(0.0, 30.0)),
    );

    if selected {
        let r = resp.rect;
        ui.painter().line_segment(
            [
                egui::pos2(r.left() + 6.0, r.bottom() - 1.0),
                egui::pos2(r.right() - 6.0, r.bottom() - 1.0),
            ],
            Stroke::new(2.0, pal.accent),
        );
    }

    resp
}

/// Segmented option button — highlighted in high-contrast monochrome Graphite when selected.
pub fn segmented_choice<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    current: &mut T,
    value: T,
    label: &str,
) -> bool {
    let pal = palette(ui);
    let selected = *current == value;
    let text = if selected {
        egui::RichText::new(label)
            .size(12.5)
            .strong()
            .color(pal.on_primary)
    } else {
        egui::RichText::new(label)
            .size(12.5)
            .color(pal.text_primary)
    };

    let fill = if selected {
        pal.primary_fill
    } else {
        pal.control_fill
    };
    let stroke = if selected {
        Stroke::new(1.0, pal.primary_fill)
    } else {
        Stroke::new(1.0, pal.border)
    };

    let resp = ui.add(
        egui::Button::new(text)
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::new(0.0, 26.0)),
    );
    if resp.clicked() && !selected {
        *current = value;
        true
    } else {
        false
    }
}

/// Primary CTA button filled in high-contrast Graphite (`Save & Apply`, `Update Now`, `Open Folder`).
pub fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let pal = palette(ui);
    let text = egui::RichText::new(label)
        .size(13.0)
        .strong()
        .color(pal.on_primary);
    ui.add(
        egui::Button::new(text)
            .fill(pal.primary_fill)
            .stroke(Stroke::new(1.0, pal.primary_hover))
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::new(0.0, 28.0)),
    )
}

/// Subtle neutral pill button for header notifications (e.g. `Update: v0.3.1`).
pub fn accent_pill_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let pal = palette(ui);
    let text = egui::RichText::new(label)
        .size(11.5)
        .strong()
        .color(pal.accent_text);
    ui.add(
        egui::Button::new(text)
            .fill(pal.accent_soft)
            .stroke(Stroke::new(1.0, pal.accent_soft_border))
            .corner_radius(CornerRadius::same(12))
            .min_size(Vec2::new(0.0, 22.0)),
    )
}

/// Geometric state dot kinds (solid monochrome = ready, hollow ring = missing, amber ring = busy, red = error).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusDotKind {
    Ready,
    NotInstalled,
    Busy,
    Error,
}

/// Paints a crisp 8px geometric state dot inline.
pub fn status_dot(ui: &mut egui::Ui, kind: StatusDotKind) {
    let pal = palette(ui);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(10.0, 14.0), Sense::hover());
    let center = rect.center();
    let painter = ui.painter();
    match kind {
        StatusDotKind::Ready => {
            painter.circle_filled(center, 4.0, pal.accent);
        }
        StatusDotKind::NotInstalled => {
            painter.circle_stroke(center, 3.6, Stroke::new(1.4, pal.dot_muted));
        }
        StatusDotKind::Busy => {
            painter.circle_filled(center, 3.8, pal.warning_bg);
            painter.circle_stroke(center, 3.8, Stroke::new(1.6, pal.warning));
        }
        StatusDotKind::Error => {
            painter.circle_filled(center, 4.0, pal.error);
        }
    }
}

/// Styled monochrome progress bar aligned to the Nordic Utility Sheet track & radius.
pub fn progress_bar(
    ui: &mut egui::Ui,
    fraction: f32,
    desired_width: Option<f32>,
    animate: bool,
    show_percentage: bool,
) {
    let pal = palette(ui);
    let mut bar = egui::ProgressBar::new(fraction)
        .fill(pal.progress_fill)
        .corner_radius(CornerRadius::same(5));
    if let Some(w) = desired_width {
        bar = bar.desired_width(w);
    }
    if animate {
        bar = bar.animate(true);
    }
    if show_percentage {
        bar = bar.show_percentage();
    }
    ui.add(bar);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_mode_maps_to_egui_preference() {
        assert_eq!(
            to_theme_preference(ThemeMode::System),
            egui::ThemePreference::System
        );
        assert_eq!(
            to_theme_preference(ThemeMode::Light),
            egui::ThemePreference::Light
        );
        assert_eq!(
            to_theme_preference(ThemeMode::Dark),
            egui::ThemePreference::Dark
        );
    }

    #[test]
    fn light_and_dark_palettes_have_distinct_surfaces() {
        let light = Palette::for_dark_mode(false);
        let dark = Palette::for_dark_mode(true);
        assert_ne!(light.shell_bg, dark.shell_bg);
        assert_ne!(light.card_bg, dark.card_bg);
        assert_ne!(light.text_primary, dark.text_primary);
        assert_ne!(light.shell_bg, light.card_bg);
        assert_ne!(dark.shell_bg, dark.card_bg);
    }

    #[test]
    fn install_registers_both_theme_styles_without_panic() {
        let ctx = egui::Context::default();
        install(&ctx, ThemeMode::Dark);
        assert_eq!(
            ctx.options(|o| o.theme_preference),
            egui::ThemePreference::Dark
        );
        apply_theme_preference(&ctx, ThemeMode::Light);
        assert_eq!(
            ctx.options(|o| o.theme_preference),
            egui::ThemePreference::Light
        );
    }
}
