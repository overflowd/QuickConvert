//! Shared converter trait, engine identifiers, job payloads, and error types.

use crate::config::QualityPresets;
use crate::format::Format;
use crate::output::ConversionOutput;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

/// Conversion backend identifier used for routing and Tier 3 downloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineId {
    Builtin,
    MsOffice,
    Ffmpeg,
    #[serde(rename = "libreoffice", alias = "libre_office")]
    LibreOffice,
    PdfRenderer,
    #[serde(rename = "imagemagick", alias = "image_magick")]
    ImageMagick,
}

/// Parameters for converting a single input file to a target format.
#[derive(Debug, Clone)]
pub struct ConversionJob {
    pub source: PathBuf,
    pub target: Format,
    pub quality: QualityPresets,
    pub recycle_original: bool,
}

/// Progress events emitted during single or batch conversions.
#[derive(Debug, Clone)]
pub enum ProgressUpdate {
    Started {
        total: usize,
    },
    ItemProgress {
        index: usize,
        fraction: f32,
        message: String,
    },
    EngineDownloading {
        engine: EngineId,
        fraction: f32,
    },
    Finished {
        succeeded: usize,
        failed: usize,
    },
}

/// Typed conversion errors surfaced across all converter tiers.
#[derive(Debug, thiserror::Error)]
pub enum ConversionError {
    #[error("unsupported conversion from {} to {}", .src.display_label(), .dst.display_label())]
    UnsupportedConversion { src: Format, dst: Format },
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("engine {engine:?} unavailable: {reason}")]
    EngineUnavailable { engine: EngineId, reason: String },
    #[error("conversion cancelled")]
    Cancelled,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("external tool {engine:?} failed: {detail}")]
    ExternalToolFailed { engine: EngineId, detail: String },
}

/// Uniform interface implemented by Tier 1, Tier 2, and Tier 3 conversion backends.
pub trait Converter: Send + Sync {
    /// Returns the required engine if this converter handles `src -> dst`.
    fn requirement(&self, src: Format, dst: Format) -> Option<EngineId>;

    /// Executes `job`, polling `cancel` and reporting `0.0..=1.0` progress via `on_progress`.
    fn convert(
        &self,
        job: &ConversionJob,
        cancel: &AtomicBool,
        on_progress: &dyn Fn(f32),
    ) -> Result<ConversionOutput, ConversionError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_id_serde_matches_manifest_ids() {
        let cases = [
            (EngineId::Builtin, "\"builtin\""),
            (EngineId::MsOffice, "\"ms_office\""),
            (EngineId::Ffmpeg, "\"ffmpeg\""),
            (EngineId::LibreOffice, "\"libreoffice\""),
            (EngineId::PdfRenderer, "\"pdf_renderer\""),
            (EngineId::ImageMagick, "\"imagemagick\""),
        ];
        for (id, expected) in cases {
            let json = serde_json::to_string(&id).unwrap();
            assert_eq!(json, expected);
            let parsed: EngineId = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, id);
        }

        let manifest: serde_json::Value =
            serde_json::from_str(include_str!("../../../engines.json")).unwrap();
        for entry in manifest["engines"].as_array().unwrap() {
            let parsed: EngineId = serde_json::from_value(entry["id"].clone()).unwrap();
            assert!(matches!(
                parsed,
                EngineId::Ffmpeg
                    | EngineId::LibreOffice
                    | EngineId::PdfRenderer
                    | EngineId::ImageMagick
            ));
        }
    }

    struct DummyConverter;

    impl Converter for DummyConverter {
        fn requirement(&self, src: Format, dst: Format) -> Option<EngineId> {
            (src == Format::Jpg && dst == Format::Png).then_some(EngineId::Builtin)
        }

        fn convert(
            &self,
            job: &ConversionJob,
            cancel: &AtomicBool,
            on_progress: &dyn Fn(f32),
        ) -> Result<ConversionOutput, ConversionError> {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(ConversionError::Cancelled);
            }
            on_progress(1.0);
            Ok(ConversionOutput::SingleFile(job.source.clone()))
        }
    }

    #[test]
    fn converter_trait_is_object_safe_and_errors_format_cleanly() {
        let conv: Box<dyn Converter> = Box::new(DummyConverter);
        assert_eq!(
            conv.requirement(Format::Jpg, Format::Png),
            Some(EngineId::Builtin)
        );
        assert_eq!(conv.requirement(Format::Mp4, Format::Mp3), None);

        let job = ConversionJob {
            source: PathBuf::from("photo.jpg"),
            target: Format::Png,
            quality: QualityPresets::default(),
            recycle_original: false,
        };
        let cancel = AtomicBool::new(false);
        let seen = std::cell::Cell::new(0.0f32);
        let out = conv
            .convert(&job, &cancel, &|p| {
                seen.set(p);
            })
            .unwrap();
        assert_eq!(seen.get(), 1.0);
        assert_eq!(
            out,
            ConversionOutput::SingleFile(PathBuf::from("photo.jpg"))
        );

        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(matches!(
            conv.convert(&job, &cancel, &|_| {}),
            Err(ConversionError::Cancelled)
        ));

        let err = ConversionError::UnsupportedConversion {
            src: Format::Mp3,
            dst: Format::Mp4,
        };
        assert_eq!(err.to_string(), "unsupported conversion from MP3 to MP4");
    }
}
