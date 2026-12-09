//! Tier 1, Tier 2, and Tier 3 conversion engines for QuickConvert.

pub mod archive_conv;
pub mod data_conv;
pub mod image_conv;
pub mod manifest;
pub mod office_com;

pub use archive_conv::Tier1ArchiveConverter;
pub use data_conv::Tier1DataConverter;
pub use image_conv::Tier1ImageConverter;
pub use manifest::{
    EngineDownloadError, EngineManager, EngineManifest, EngineSpec, EngineStatus,
    DEFAULT_MANIFEST_URL,
};
pub use office_com::{
    InstalledOffice, OfficeApp, OfficeCommandSpec, OfficeDetector, Tier2OfficeConverter,
};

pub fn crate_name() -> &'static str {
    env!("CARGO_PKG_NAME")
}

pub fn core_version() -> &'static str {
    qc_core::core_version()
}
