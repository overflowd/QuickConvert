//! Minimal embedded monochrome SVG line icon set (24x24 viewBox, 1.5px stroke).

use iced::widget::{svg, Svg};
use iced::{Color, Length, Theme};

/// Monochrome line icons used across QuickConvert's `iced` windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Sliders,
    ListTree,
    Gauge,
    Cpu,
    FolderOpen,
    Download,
    Trash,
    Copy,
    ExternalLink,
    ChevronDown,
    ChevronRight,
    Refresh,
    Check,
}

const SVG_SLIDERS: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><line x1="4" y1="6" x2="20" y2="6"/><line x1="4" y1="12" x2="20" y2="12"/><line x1="4" y1="18" x2="20" y2="18"/><circle cx="9" cy="6" r="2" fill="currentColor"/><circle cx="15" cy="12" r="2" fill="currentColor"/><circle cx="10" cy="18" r="2" fill="currentColor"/></svg>"#;
const SVG_LIST_TREE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M21 6H11"/><path d="M21 12H11"/><path d="M21 18H11"/><path d="M3 6h4"/><path d="M5 6v12h3"/><path d="M5 12h3"/></svg>"#;
const SVG_GAUGE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M12 14l4-4"/><path d="M3.34 17A10 10 0 1 1 20.66 17"/><circle cx="12" cy="14" r="1.5"/></svg>"#;
const SVG_CPU: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><rect x="6" y="6" width="12" height="12" rx="2"/><rect x="9.5" y="9.5" width="5" height="5" rx="0.5"/><path d="M9 2v4M15 2v4M9 18v4M15 18v4M2 9h4M2 15h4M18 9h4M18 15h4"/></svg>"#;
const SVG_FOLDER_OPEN: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v1"/><path d="M3 10h18l-1.6 7.5A2 2 0 0 1 17.45 19H6.55a2 2 0 0 1-1.95-1.5L3 10z"/></svg>"#;
const SVG_DOWNLOAD: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4v11"/><path d="M7.5 10.5L12 15l4.5-4.5"/><path d="M4 19h16"/></svg>"#;
const SVG_TRASH: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6h16"/><path d="M9 6V4h6v2"/><path d="M6.5 6l1 13.5A1.5 1.5 0 0 0 9 21h6a1.5 1.5 0 0 0 1.5-1.5L17.5 6"/><path d="M10 10.5v6M14 10.5v6"/></svg>"#;
const SVG_COPY: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/></svg>"#;
const SVG_EXTERNAL_LINK: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M14 4h6v6"/><path d="M10 14L20 4"/><path d="M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/></svg>"#;
const SVG_CHEVRON_DOWN: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6"/></svg>"#;
const SVG_CHEVRON_RIGHT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6l6 6-6 6"/></svg>"#;
const SVG_REFRESH: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M20 11a8 8 0 1 0-2.1 5.4"/><path d="M20 4v7h-7"/></svg>"#;
const SVG_CHECK: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>"#;

impl Icon {
    const fn bytes(self) -> &'static [u8] {
        match self {
            Self::Sliders => SVG_SLIDERS,
            Self::ListTree => SVG_LIST_TREE,
            Self::Gauge => SVG_GAUGE,
            Self::Cpu => SVG_CPU,
            Self::FolderOpen => SVG_FOLDER_OPEN,
            Self::Download => SVG_DOWNLOAD,
            Self::Trash => SVG_TRASH,
            Self::Copy => SVG_COPY,
            Self::ExternalLink => SVG_EXTERNAL_LINK,
            Self::ChevronDown => SVG_CHEVRON_DOWN,
            Self::ChevronRight => SVG_CHEVRON_RIGHT,
            Self::Refresh => SVG_REFRESH,
            Self::Check => SVG_CHECK,
        }
    }
}

/// Renders an embedded monochrome line icon tinted with `color`.
pub fn icon<'a>(kind: Icon, size: f32, color: Color) -> Svg<'a, Theme> {
    svg(svg::Handle::from_memory(kind.bytes()))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_theme, _status| svg::Style { color: Some(color) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_embedded_svgs_are_valid_utf8_svg_documents() {
        let all = [
            Icon::Sliders,
            Icon::ListTree,
            Icon::Gauge,
            Icon::Cpu,
            Icon::FolderOpen,
            Icon::Download,
            Icon::Trash,
            Icon::Copy,
            Icon::ExternalLink,
            Icon::ChevronDown,
            Icon::ChevronRight,
            Icon::Refresh,
            Icon::Check,
        ];
        for kind in all {
            let s = std::str::from_utf8(kind.bytes()).expect("SVG bytes must be valid UTF-8");
            assert!(s.starts_with("<svg ") && s.ends_with("</svg>"));
        }
    }
}
