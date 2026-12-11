//! Shared format matrix, safe configuration, localization, atomic output staging,
//! and converter interfaces for QuickConvert.

pub mod config;
pub mod converter;
pub mod format;
pub mod i18n;
pub mod output;

pub use config::{AppConfig, LanguageMode, QualityPresets, VideoPreset, VisibilityMode};
pub use converter::{ConversionError, ConversionJob, Converter, EngineId, ProgressUpdate};
pub use format::{
    default_menu_targets, registry_input_extensions, valid_targets, Category, Format,
    MAX_SUBMENU_ITEMS,
};
pub use i18n::LocaleCatalog;
pub use output::{move_to_recycle_bin, AtomicOutputDir, AtomicOutputFile, ConversionOutput};

/// Returns the crate version string for `qc-core`.
pub fn core_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn workspace_links() {
        assert_eq!(env!("CARGO_PKG_VERSION"), "0.3.3");
    }
}
