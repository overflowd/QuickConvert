//! Forged Instrument (Obsidian Black + Rust Orange) design tokens, `iced 0.14` theme,
//! and reusable styled widget helpers for QuickConvert's desktop windows.

use iced::font::{Family, Weight};
use iced::overlay::menu;
use iced::widget::{
    button, checkbox, container, pick_list, progress_bar, scrollable, slider, space,
};
use iced::{Background, Border, Color, Element, Font, Length, Shadow, Theme};

/// Helper for creating an opaque `iced::Color` from 8-bit RGB channels.
pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: 1.0,
    }
}

// ---------------------------------------------------------------------------
// Forged Instrument Palette (Dark-only: Obsidian Neutrals + Burnt Rust Orange)
// ---------------------------------------------------------------------------

pub const BG_CANVAS: Color = rgb(13, 14, 16); // #0D0E10 (sidebar + DWM titlebar)
pub const BG_CONTENT: Color = rgb(17, 19, 22); // #111316 (main scroll canvas + progress shell)
pub const BG_SURFACE: Color = rgb(22, 24, 28); // #16181C (setting cards + sticky footer)
pub const BG_SURFACE_NESTED: Color = rgb(18, 20, 24); // #121418 (inline detail strip / error box)
pub const BG_CONTROL: Color = rgb(29, 32, 38); // #1D2026 (inactive controls)
pub const BG_CONTROL_HOVER: Color = rgb(37, 41, 49); // #252931 (hovered controls)
pub const BG_CONTROL_ACTIVE: Color = rgb(45, 50, 60); // #2D323C (pressed controls)
pub const BG_TRACK: Color = rgb(35, 39, 47); // #23272F (slider & progress rail)

pub const BORDER_SUBTLE: Color = rgb(36, 40, 48); // #242830 (1px card/shell hairline)
pub const BORDER_CONTROL: Color = rgb(48, 53, 64); // #303540 (1px control border)
pub const DIVIDER: Color = rgb(31, 35, 42); // #1F232A (1px internal row hairline)

pub const TEXT_PRIMARY: Color = rgb(240, 242, 245); // #F0F2F5
pub const TEXT_SECONDARY: Color = rgb(156, 163, 175); // #9CA3AF
pub const TEXT_MUTED: Color = rgb(125, 133, 148); // #7D8594

pub const ACCENT: Color = rgb(224, 90, 43); // #E05A2B (burnt Rust Orange)
pub const ACCENT_HOVER: Color = rgb(236, 107, 60); // #EC6B3C
pub const ACCENT_PRESSED: Color = rgb(200, 77, 34); // #C84D22
pub const ON_ACCENT: Color = rgb(13, 14, 16); // #0D0E10 (5.24:1 WCAG AA on ACCENT)
pub const ACCENT_TEXT: Color = rgb(240, 116, 68); // #F07444 (6.27:1 WCAG AA on BG_SURFACE)
pub const ACCENT_SOFT: Color = rgb(42, 26, 20); // #2A1A14
pub const ACCENT_SOFT_BORDER: Color = rgb(107, 52, 30); // #6B341E

pub const WARNING: Color = rgb(230, 168, 58); // #E6A83A
pub const WARNING_BG: Color = rgb(38, 30, 17); // #261E11
pub const ERROR: Color = rgb(240, 100, 100); // #F06464
pub const ERROR_BG: Color = rgb(42, 21, 23); // #2A1517
pub const ERROR_BORDER: Color = rgb(94, 40, 44); // #5E282C

// ---------------------------------------------------------------------------
// Fonts (Windows native Segoe UI + Consolas for tabular figures)
// ---------------------------------------------------------------------------

pub const FONT_UI: Font = Font {
    family: Family::Name("Segoe UI"),
    weight: Weight::Normal,
    ..Font::DEFAULT
};

pub const FONT_UI_SEMIBOLD: Font = Font {
    family: Family::Name("Segoe UI"),
    weight: Weight::Semibold,
    ..Font::DEFAULT
};

pub const FONT_MONO: Font = Font {
    family: Family::Name("Consolas"),
    weight: Weight::Normal,
    ..Font::MONOSPACE
};

/// Builds QuickConvert's custom Obsidian + Rust Orange `iced::Theme`.
pub fn app_theme() -> Theme {
    Theme::custom(
        "QuickConvert Forged Instrument".to_string(),
        iced::theme::Palette {
            background: BG_CONTENT,
            text: TEXT_PRIMARY,
            primary: ACCENT,
            success: ACCENT,
            warning: WARNING,
            danger: ERROR,
        },
    )
}

// ---------------------------------------------------------------------------
// Container Styles
// ---------------------------------------------------------------------------

pub fn sidebar_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_CANVAS)),
        text_color: Some(TEXT_PRIMARY),
        ..Default::default()
    }
}

pub fn content_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_CONTENT)),
        text_color: Some(TEXT_PRIMARY),
        ..Default::default()
    }
}

pub fn card_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SURFACE)),
        text_color: Some(TEXT_PRIMARY),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: 10.0.into(),
        },
        shadow: Shadow::default(),
        ..Default::default()
    }
}

pub fn nested_strip_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SURFACE_NESTED)),
        text_color: Some(TEXT_PRIMARY),
        border: Border {
            color: DIVIDER,
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

pub fn footer_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_SURFACE)),
        text_color: Some(TEXT_PRIMARY),
        ..Default::default()
    }
}

pub fn error_box_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(ERROR_BG)),
        text_color: Some(ERROR),
        border: Border {
            color: ERROR_BORDER,
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

pub fn hairline_horizontal<'a, M: 'a>() -> Element<'a, M> {
    container(space().height(Length::Fixed(1.0)))
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(|_t| container::Style {
            background: Some(Background::Color(DIVIDER)),
            ..Default::default()
        })
        .into()
}

pub fn hairline_vertical<'a, M: 'a>() -> Element<'a, M> {
    container(space().width(Length::Fixed(1.0)))
        .width(Length::Fixed(1.0))
        .height(Length::Fill)
        .style(|_t| container::Style {
            background: Some(Background::Color(BORDER_SUBTLE)),
            ..Default::default()
        })
        .into()
}

// ---------------------------------------------------------------------------
// Status Dot (8px geometric indicator)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusDotKind {
    Ready,
    NotInstalled,
    Busy,
    Error,
}

pub fn status_dot<'a, M: 'a>(kind: StatusDotKind) -> Element<'a, M> {
    let (fill, border_color, border_width) = match kind {
        StatusDotKind::Ready => (Some(Background::Color(ACCENT)), Color::TRANSPARENT, 0.0),
        StatusDotKind::NotInstalled => (None, TEXT_MUTED, 1.5),
        StatusDotKind::Busy => (Some(Background::Color(WARNING_BG)), WARNING, 1.5),
        StatusDotKind::Error => (Some(Background::Color(ERROR)), Color::TRANSPARENT, 0.0),
    };

    container(space().width(Length::Fixed(8.0)).height(Length::Fixed(8.0)))
        .width(Length::Fixed(8.0))
        .height(Length::Fixed(8.0))
        .style(move |_t| container::Style {
            background: fill,
            border: Border {
                color: border_color,
                width: border_width,
                radius: 4.0.into(),
            },
            ..Default::default()
        })
        .into()
}

// ---------------------------------------------------------------------------
// Button Styles
// ---------------------------------------------------------------------------

pub fn primary_button_style(_theme: &Theme, status: button::Status) -> button::Style {
    let (bg, border, text) = match status {
        button::Status::Active => (ACCENT, ACCENT, ON_ACCENT),
        button::Status::Hovered => (ACCENT_HOVER, ACCENT_HOVER, ON_ACCENT),
        button::Status::Pressed => (ACCENT_PRESSED, ACCENT_PRESSED, ON_ACCENT),
        button::Status::Disabled => (BG_CONTROL, BORDER_SUBTLE, TEXT_MUTED),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: text,
        border: Border {
            color: border,
            width: 1.0,
            radius: 6.0.into(),
        },
        shadow: Shadow::default(),
        ..Default::default()
    }
}

pub fn secondary_button_style(_theme: &Theme, status: button::Status) -> button::Style {
    let (bg, border, text) = match status {
        button::Status::Active => (BG_CONTROL, BORDER_CONTROL, TEXT_PRIMARY),
        button::Status::Hovered => (BG_CONTROL_HOVER, BORDER_CONTROL, TEXT_PRIMARY),
        button::Status::Pressed => (BG_CONTROL_ACTIVE, ACCENT_SOFT_BORDER, TEXT_PRIMARY),
        button::Status::Disabled => (BG_SURFACE_NESTED, BORDER_SUBTLE, TEXT_MUTED),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: text,
        border: Border {
            color: border,
            width: 1.0,
            radius: 6.0.into(),
        },
        shadow: Shadow::default(),
        ..Default::default()
    }
}

pub fn danger_button_style(_theme: &Theme, status: button::Status) -> button::Style {
    let (bg, border, text) = match status {
        button::Status::Active => (BG_CONTROL, BORDER_CONTROL, ERROR),
        button::Status::Hovered => (ERROR_BG, ERROR_BORDER, ERROR),
        button::Status::Pressed => (ERROR_BG, ERROR, ERROR),
        button::Status::Disabled => (BG_SURFACE_NESTED, BORDER_SUBTLE, TEXT_MUTED),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: text,
        border: Border {
            color: border,
            width: 1.0,
            radius: 6.0.into(),
        },
        shadow: Shadow::default(),
        ..Default::default()
    }
}

pub fn accent_pill_button_style(_theme: &Theme, status: button::Status) -> button::Style {
    let (bg, border) = match status {
        button::Status::Active => (ACCENT_SOFT, ACCENT_SOFT_BORDER),
        button::Status::Hovered => (rgb(54, 33, 24), ACCENT),
        button::Status::Pressed => (rgb(34, 21, 16), ACCENT),
        button::Status::Disabled => (BG_CONTROL, BORDER_SUBTLE),
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: ACCENT_TEXT,
        border: Border {
            color: border,
            width: 1.0,
            radius: 4.0.into(),
        },
        shadow: Shadow::default(),
        ..Default::default()
    }
}

pub fn link_button_style(_theme: &Theme, status: button::Status) -> button::Style {
    let text = match status {
        button::Status::Active => ACCENT_TEXT,
        button::Status::Hovered => ACCENT_HOVER,
        button::Status::Pressed => ACCENT,
        button::Status::Disabled => TEXT_MUTED,
    };
    button::Style {
        background: None,
        text_color: text,
        border: Border::default(),
        shadow: Shadow::default(),
        ..Default::default()
    }
}

pub fn nav_row_style(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (bg, border, text) = if selected {
            (ACCENT_SOFT, ACCENT_SOFT_BORDER, TEXT_PRIMARY)
        } else {
            match status {
                button::Status::Active => (Color::TRANSPARENT, Color::TRANSPARENT, TEXT_SECONDARY),
                button::Status::Hovered => (BG_SURFACE, Color::TRANSPARENT, TEXT_PRIMARY),
                button::Status::Pressed => (BG_CONTROL, Color::TRANSPARENT, TEXT_PRIMARY),
                button::Status::Disabled => (Color::TRANSPARENT, Color::TRANSPARENT, TEXT_MUTED),
            }
        };
        button::Style {
            background: if bg == Color::TRANSPARENT {
                None
            } else {
                Some(Background::Color(bg))
            },
            text_color: text,
            border: Border {
                color: border,
                width: if selected { 1.0 } else { 0.0 },
                radius: 6.0.into(),
            },
            shadow: Shadow::default(),
            ..Default::default()
        }
    }
}

pub fn segmented_button_style(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (bg, border, text) = if selected {
            match status {
                button::Status::Hovered => (ACCENT_HOVER, ACCENT_HOVER, ON_ACCENT),
                button::Status::Pressed => (ACCENT_PRESSED, ACCENT_PRESSED, ON_ACCENT),
                _ => (ACCENT, ACCENT, ON_ACCENT),
            }
        } else {
            match status {
                button::Status::Active => (BG_CONTROL, BORDER_CONTROL, TEXT_PRIMARY),
                button::Status::Hovered => (BG_CONTROL_HOVER, BORDER_CONTROL, TEXT_PRIMARY),
                button::Status::Pressed => (BG_CONTROL_ACTIVE, ACCENT_SOFT_BORDER, TEXT_PRIMARY),
                button::Status::Disabled => (BG_SURFACE_NESTED, BORDER_SUBTLE, TEXT_MUTED),
            }
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: text,
            border: Border {
                color: border,
                width: 1.0,
                radius: 6.0.into(),
            },
            shadow: Shadow::default(),
            ..Default::default()
        }
    }
}

// ---------------------------------------------------------------------------
// Form Control Styles (Checkbox, Radio, Slider, PickList, ProgressBar, Scrollable)
// ---------------------------------------------------------------------------

pub fn checkbox_style(_theme: &Theme, status: checkbox::Status) -> checkbox::Style {
    match status {
        checkbox::Status::Active { is_checked } => checkbox::Style {
            background: Background::Color(if is_checked { ACCENT } else { BG_CONTROL }),
            icon_color: ON_ACCENT,
            border: Border {
                radius: 4.0.into(),
                width: 1.0,
                color: if is_checked { ACCENT } else { BORDER_CONTROL },
            },
            text_color: Some(TEXT_PRIMARY),
        },
        checkbox::Status::Hovered { is_checked } => checkbox::Style {
            background: Background::Color(if is_checked {
                ACCENT_HOVER
            } else {
                BG_CONTROL_HOVER
            }),
            icon_color: ON_ACCENT,
            border: Border {
                radius: 4.0.into(),
                width: 1.0,
                color: if is_checked {
                    ACCENT_HOVER
                } else {
                    ACCENT_SOFT_BORDER
                },
            },
            text_color: Some(TEXT_PRIMARY),
        },
        checkbox::Status::Disabled { is_checked } => checkbox::Style {
            background: Background::Color(if is_checked {
                BORDER_CONTROL
            } else {
                BG_SURFACE_NESTED
            }),
            icon_color: TEXT_MUTED,
            border: Border {
                radius: 4.0.into(),
                width: 1.0,
                color: BORDER_SUBTLE,
            },
            text_color: Some(TEXT_MUTED),
        },
    }
}

pub fn slider_style(_theme: &Theme, status: slider::Status) -> slider::Style {
    let (handle_bg, handle_border) = match status {
        slider::Status::Active => (TEXT_PRIMARY, ACCENT),
        slider::Status::Hovered => (TEXT_PRIMARY, ACCENT_HOVER),
        slider::Status::Dragged => (ACCENT, TEXT_PRIMARY),
    };
    slider::Style {
        rail: slider::Rail {
            backgrounds: (Background::Color(ACCENT), Background::Color(BG_TRACK)),
            width: 6.0,
            border: Border {
                radius: 3.0.into(),
                width: 0.0,
                color: Color::TRANSPARENT,
            },
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius: 7.5 },
            background: Background::Color(handle_bg),
            border_width: 2.0,
            border_color: handle_border,
        },
    }
}

pub fn pick_list_style(_theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let (bg, border) = match status {
        pick_list::Status::Active => (BG_CONTROL, BORDER_CONTROL),
        pick_list::Status::Hovered => (BG_CONTROL_HOVER, ACCENT_SOFT_BORDER),
        pick_list::Status::Opened { .. } => (BG_CONTROL_HOVER, ACCENT),
    };
    pick_list::Style {
        text_color: TEXT_PRIMARY,
        placeholder_color: TEXT_MUTED,
        handle_color: TEXT_SECONDARY,
        background: Background::Color(bg),
        border: Border {
            color: border,
            width: 1.0,
            radius: 6.0.into(),
        },
    }
}

pub fn pick_list_menu_style(_theme: &Theme) -> menu::Style {
    menu::Style {
        background: Background::Color(BG_SURFACE),
        border: Border {
            color: BORDER_CONTROL,
            width: 1.0,
            radius: 6.0.into(),
        },
        text_color: TEXT_PRIMARY,
        selected_text_color: ON_ACCENT,
        selected_background: Background::Color(ACCENT),
        shadow: Shadow {
            color: Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.45,
            },
            offset: iced::Vector::new(0.0, 4.0),
            blur_radius: 12.0,
        },
    }
}

pub fn progress_bar_style(_theme: &Theme) -> progress_bar::Style {
    progress_bar::Style {
        background: Background::Color(BG_TRACK),
        bar: Background::Color(ACCENT),
        border: Border {
            radius: 4.0.into(),
            width: 0.0,
            color: Color::TRANSPARENT,
        },
    }
}

pub fn scrollable_style(_theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let scroller_color = match status {
        scrollable::Status::Active { .. } => BORDER_CONTROL,
        scrollable::Status::Hovered {
            is_vertical_scrollbar_hovered: true,
            ..
        }
        | scrollable::Status::Dragged {
            is_vertical_scrollbar_dragged: true,
            ..
        } => TEXT_MUTED,
        _ => BORDER_SUBTLE,
    };

    let rail = scrollable::Rail {
        background: None,
        border: Border::default(),
        scroller: scrollable::Scroller {
            background: Background::Color(scroller_color),
            border: Border {
                radius: 3.0.into(),
                width: 0.0,
                color: Color::TRANSPARENT,
            },
        },
    };

    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::AutoScroll {
            background: Background::Color(BG_SURFACE),
            border: Border {
                radius: 6.0.into(),
                width: 1.0,
                color: BORDER_CONTROL,
            },
            shadow: Shadow::default(),
            icon: TEXT_SECONDARY,
        },
    }
}

/// Renders an indeterminate horizontal progress bar with a smooth sweeping Rust Orange segment.
/// `phase` cycles in `[0.0, 1.0)`.
pub fn indeterminate_progress_bar<'a, M: 'a>(phase: f32) -> Element<'a, M> {
    let p = phase.rem_euclid(1.0);
    // Ping-pong easing across [0, 1] for calm hardware sweep.
    let t = if p < 0.5 { p * 2.0 } else { (1.0 - p) * 2.0 };
    let eased = t * t * (3.0 - 2.0 * t);

    let left_units = (eased * 700.0).round() as u16;
    let bar_units: u16 = 300;
    let right_units = 700u16.saturating_sub(left_units);

    let mut row = iced::widget::Row::new().height(Length::Fixed(8.0)).width(Length::Fill);
    if left_units > 0 {
        row = row.push(space().width(Length::FillPortion(left_units)));
    }
    row = row.push(
        container(space().height(Length::Fixed(8.0)))
            .width(Length::FillPortion(bar_units))
            .height(Length::Fixed(8.0))
            .style(|_t| container::Style {
                background: Some(Background::Color(ACCENT)),
                border: Border {
                    radius: 4.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }),
    );
    if right_units > 0 {
        row = row.push(space().width(Length::FillPortion(right_units)));
    }

    container(row)
        .width(Length::Fill)
        .height(Length::Fixed(8.0))
        .style(|_t| container::Style {
            background: Some(Background::Color(BG_TRACK)),
            border: Border {
                radius: 4.0.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relative_luminance(c: Color) -> f64 {
        let lin = |v: f32| {
            let s = v as f64;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    }

    fn contrast_ratio(a: Color, b: Color) -> f64 {
        let la = relative_luminance(a);
        let lb = relative_luminance(b);
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn forged_instrument_text_pairs_meet_wcag_aa() {
        for (name, fg, bg) in [
            ("text_primary on bg_surface", TEXT_PRIMARY, BG_SURFACE),
            ("text_primary on bg_canvas", TEXT_PRIMARY, BG_CANVAS),
            ("text_primary on bg_control", TEXT_PRIMARY, BG_CONTROL),
            ("text_secondary on bg_surface", TEXT_SECONDARY, BG_SURFACE),
            ("text_secondary on bg_canvas", TEXT_SECONDARY, BG_CANVAS),
            ("text_muted on bg_surface", TEXT_MUTED, BG_SURFACE),
            ("on_accent on accent", ON_ACCENT, ACCENT),
            ("on_accent on accent_hover", ON_ACCENT, ACCENT_HOVER),
            ("accent_text on bg_surface", ACCENT_TEXT, BG_SURFACE),
            ("accent_text on accent_soft", ACCENT_TEXT, ACCENT_SOFT),
            ("warning on warning_bg", WARNING, WARNING_BG),
            ("error on error_bg", ERROR, ERROR_BG),
        ] {
            let ratio = contrast_ratio(fg, bg);
            assert!(
                ratio >= 4.5,
                "{name} contrast ratio {ratio:.2}:1 is below WCAG AA 4.5:1"
            );
        }
    }

    #[test]
    fn surface_ramp_maintains_distinct_elevation_steps() {
        assert_ne!(BG_CANVAS, BG_CONTENT);
        assert_ne!(BG_CONTENT, BG_SURFACE);
        assert_ne!(BG_SURFACE, BG_CONTROL);
        assert_ne!(BG_SURFACE, BG_TRACK);
    }
}
