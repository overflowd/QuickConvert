//! Tier 1, Tier 2, and Tier 3 conversion engines for QuickConvert.

pub mod archive_conv;
pub mod cli_engines;
pub mod data_conv;
pub mod image_conv;
pub mod manifest;
pub mod office_com;
pub mod registry;
pub mod updater;

pub use archive_conv::Tier1ArchiveConverter;
pub use cli_engines::{
    build_ffmpeg_args, build_imagemagick_args, build_libreoffice_args, build_pdf_renderer_args,
    finalize_pdf_rendered_pages, CliEngineConverter, CREATE_NO_WINDOW,
};
pub use data_conv::Tier1DataConverter;
pub use image_conv::Tier1ImageConverter;
pub use manifest::{
    EngineDownloadError, EngineManager, EngineManifest, EngineSpec, EngineStatus,
    ExternalDownloadState, DEFAULT_MANIFEST_URL,
};
pub use office_com::{
    InstalledOffice, OfficeApp, OfficeCommandSpec, OfficeDetector, Tier2OfficeConverter,
};
pub use registry::{engine_short_name, EngineRouter, RouterEvent};
pub use updater::{
    check_for_update, cleanup_stale_update_backup, download_and_apply_update, is_installed_build,
    is_newer_version, parse_semver, ReleaseUpdate, UpdateCheckResult, UpdateError,
    UpdateLaunchKind, DEFAULT_RELEASES_API_URL,
};

pub fn crate_name() -> &'static str {
    env!("CARGO_PKG_NAME")
}

pub fn core_version() -> &'static str {
    qc_core::core_version()
}
