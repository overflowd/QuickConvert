//! Unified engine routing across Tier 1 (pure Rust), Tier 2 (MS Office COM), and Tier 3 (CLI).

use crate::archive_conv::Tier1ArchiveConverter;
use crate::cli_engines::CliEngineConverter;
use crate::data_conv::Tier1DataConverter;
use crate::image_conv::Tier1ImageConverter;
use crate::manifest::EngineManager;
use crate::office_com::{InstalledOffice, OfficeDetector, Tier2OfficeConverter};
use qc_core::config::AppConfig;
use qc_core::converter::{ConversionError, ConversionJob, Converter, EngineId};
use qc_core::format::Format;
use qc_core::output::ConversionOutput;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Unified progress and on-demand engine download events emitted by [`EngineRouter`].
#[derive(Debug, Clone)]
pub enum RouterEvent {
    EngineDownloadStarted { engine: EngineId },
    EngineDownloadProgress { engine: EngineId, fraction: f32 },
    ConversionProgress(f32),
}

/// Human-readable short display name for an engine (used in context menu & UI badges).
pub fn engine_short_name(id: EngineId) -> &'static str {
    match id {
        EngineId::Builtin => "Built-in",
        EngineId::MsOffice => "Microsoft Office",
        EngineId::Ffmpeg => "FFmpeg",
        EngineId::LibreOffice => "LibreOffice",
        EngineId::PdfRenderer => "Poppler",
        EngineId::ImageMagick => "ImageMagick",
    }
}

/// Routes conversions across Tier 1, Tier 2, and Tier 3 engines using user settings and host capabilities.
#[derive(Debug, Clone)]
pub struct EngineRouter {
    tier1_image: Tier1ImageConverter,
    tier1_data: Tier1DataConverter,
    tier1_archive: Tier1ArchiveConverter,
    tier2_office: Tier2OfficeConverter,
    tier3_cli: CliEngineConverter,
    manager: Arc<EngineManager>,
    use_ms_office: bool,
}

impl EngineRouter {
    /// Constructs a router using `config.use_ms_office` and live MS Office registry detection.
    pub fn new(config: &AppConfig, manager: Arc<EngineManager>) -> Self {
        Self::with_installed_office(
            config.use_ms_office,
            OfficeDetector::detect_installed(),
            manager,
        )
    }

    /// Constructs a router with an explicit `InstalledOffice` snapshot for deterministic testing.
    pub fn with_installed_office(
        use_ms_office: bool,
        installed_office: InstalledOffice,
        manager: Arc<EngineManager>,
    ) -> Self {
        Self {
            tier1_image: Tier1ImageConverter,
            tier1_data: Tier1DataConverter,
            tier1_archive: Tier1ArchiveConverter,
            tier2_office: Tier2OfficeConverter::new(installed_office),
            tier3_cli: CliEngineConverter::new(Arc::clone(&manager)),
            manager,
            use_ms_office,
        }
    }

    /// Returns the missing downloadable Tier 3 engine for `src -> dst`, or `None` if ready offline.
    pub fn missing_engine_for(&self, src: Format, dst: Format) -> Option<EngineId> {
        let engine = self.required_engine(src, dst).ok()?;
        match engine {
            EngineId::Builtin | EngineId::MsOffice => None,
            EngineId::Ffmpeg
            | EngineId::LibreOffice
            | EngineId::PdfRenderer
            | EngineId::ImageMagick => {
                if self.manager.executable_path(engine).is_some() {
                    None
                } else {
                    Some(engine)
                }
            }
        }
    }

    /// Returns a reference to the underlying Tier 3 engine manager.
    pub fn engine_manager(&self) -> &Arc<EngineManager> {
        &self.manager
    }

    /// Resolves the highest-priority engine for `src -> dst` (Tier 1 -> Tier 2 -> Tier 3).
    pub fn required_engine(&self, src: Format, dst: Format) -> Result<EngineId, ConversionError> {
        if src == dst || dst.is_input_only() {
            return Err(ConversionError::UnsupportedConversion { src, dst });
        }

        if let Some(id) = self.tier1_requirement(src, dst) {
            return Ok(id);
        }
        if self.use_ms_office {
            if let Some(id) = self.tier2_office.requirement(src, dst) {
                return Ok(id);
            }
        }
        if let Some(id) = self.tier3_cli.requirement(src, dst) {
            return Ok(id);
        }

        Err(ConversionError::UnsupportedConversion { src, dst })
    }

    /// Executes `job` on the selected engine, emitting download and conversion progress via `on_event`.
    pub fn convert(
        &self,
        job: &ConversionJob,
        cancel: &AtomicBool,
        on_event: &dyn Fn(RouterEvent),
    ) -> Result<ConversionOutput, ConversionError> {
        if cancel.load(Ordering::Relaxed) {
            return Err(ConversionError::Cancelled);
        }

        let src = Format::from_path(&job.source).ok_or_else(|| {
            ConversionError::InvalidInput(format!(
                "unrecognized input format for {}",
                job.source.display()
            ))
        })?;

        if src == job.target || job.target.is_input_only() {
            return Err(ConversionError::UnsupportedConversion {
                src,
                dst: job.target,
            });
        }

        let forward_progress = &|fraction: f32| on_event(RouterEvent::ConversionProgress(fraction));

        if self.tier1_image.requirement(src, job.target).is_some() {
            return self.tier1_image.convert(job, cancel, forward_progress);
        }
        if self.tier1_data.requirement(src, job.target).is_some() {
            return self.tier1_data.convert(job, cancel, forward_progress);
        }
        if self.tier1_archive.requirement(src, job.target).is_some() {
            return self.tier1_archive.convert(job, cancel, forward_progress);
        }
        if self.use_ms_office && self.tier2_office.requirement(src, job.target).is_some() {
            return self.tier2_office.convert(job, cancel, forward_progress);
        }
        if self.tier3_cli.requirement(src, job.target).is_some() {
            return self.tier3_cli.convert_with_events(job, cancel, on_event);
        }

        Err(ConversionError::UnsupportedConversion {
            src,
            dst: job.target,
        })
    }

    fn tier1_requirement(&self, src: Format, dst: Format) -> Option<EngineId> {
        self.tier1_image
            .requirement(src, dst)
            .or_else(|| self.tier1_data.requirement(src, dst))
            .or_else(|| self.tier1_archive.requirement(src, dst))
    }
}
