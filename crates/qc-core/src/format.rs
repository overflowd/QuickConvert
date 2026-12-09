//! Supported file formats, categories, and Windows context menu target rules.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Windows Explorer enforces a hard limit of 16 subcommands in a cascading Registry menu.
pub const MAX_SUBMENU_ITEMS: usize = 16;

/// High-level format groupings configurable in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Image,
    DocumentData,
    AudioVideo,
    Archive,
}

/// All v1 input and output formats supported across QuickConvert's conversion tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    // Images
    Jpg,
    Png,
    Webp,
    Avif,
    Bmp,
    Gif,
    Tiff,
    Ico,
    Heic,
    Svg,
    Psd,
    // Documents & Data
    Doc,
    Docx,
    Xls,
    Xlsx,
    Ppt,
    Pptx,
    Odt,
    Ods,
    Odp,
    Rtf,
    Pdf,
    Md,
    Html,
    Txt,
    Json,
    Yaml,
    Csv,
    Xml,
    // Audio & Video
    Mp4,
    Mkv,
    Mov,
    Webm,
    Avi,
    Mp3,
    Wav,
    Flac,
    Ogg,
    M4a,
    Aac,
    Opus,
    // Archives
    Zip,
    SevenZ,
    Tar,
    TarGz,
}

const ALL_FORMATS: &[Format] = &[
    Format::Jpg,
    Format::Png,
    Format::Webp,
    Format::Avif,
    Format::Bmp,
    Format::Gif,
    Format::Tiff,
    Format::Ico,
    Format::Heic,
    Format::Svg,
    Format::Psd,
    Format::Doc,
    Format::Docx,
    Format::Xls,
    Format::Xlsx,
    Format::Ppt,
    Format::Pptx,
    Format::Odt,
    Format::Ods,
    Format::Odp,
    Format::Rtf,
    Format::Pdf,
    Format::Md,
    Format::Html,
    Format::Txt,
    Format::Json,
    Format::Yaml,
    Format::Csv,
    Format::Xml,
    Format::Mp4,
    Format::Mkv,
    Format::Mov,
    Format::Webm,
    Format::Avi,
    Format::Mp3,
    Format::Wav,
    Format::Flac,
    Format::Ogg,
    Format::M4a,
    Format::Aac,
    Format::Opus,
    Format::Zip,
    Format::SevenZ,
    Format::Tar,
    Format::TarGz,
];

const RASTER_TARGETS: &[Format] = &[
    Format::Png,
    Format::Jpg,
    Format::Webp,
    Format::Pdf,
    Format::Avif,
    Format::Gif,
    Format::Bmp,
    Format::Tiff,
    Format::Ico,
];

const MARKUP_TARGETS: &[Format] = &[Format::Md, Format::Html, Format::Txt];
const DATA_TARGETS: &[Format] = &[Format::Json, Format::Yaml, Format::Csv, Format::Xml];
const VIDEO_TARGETS: &[Format] = &[
    Format::Mp4,
    Format::Mkv,
    Format::Mov,
    Format::Webm,
    Format::Avi,
];
const AUDIO_TARGETS: &[Format] = &[
    Format::Mp3,
    Format::Wav,
    Format::Flac,
    Format::Ogg,
    Format::M4a,
    Format::Aac,
    Format::Opus,
];
const ARCHIVE_TARGETS: &[Format] = &[Format::Zip, Format::SevenZ, Format::Tar, Format::TarGz];

/// All single-segment lowercase extensions registered under `SystemFileAssociations`.
const REGISTRY_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "avif", "bmp", "gif", "tif", "tiff", "ico", "heic", "heif",
    "svg", "psd", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "pdf",
    "md", "markdown", "htm", "html", "txt", "json", "yml", "yaml", "csv", "xml", "mp4", "mkv",
    "mov", "webm", "avi", "mp3", "wav", "flac", "ogg", "m4a", "aac", "opus", "zip", "7z", "tar",
    "tgz", "gz",
];

impl Format {
    /// Parses a file extension (case-insensitive, optional leading dot) into a `Format`.
    pub fn from_extension(ext: &str) -> Option<Self> {
        let normalized = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        match normalized.as_str() {
            "jpg" | "jpeg" => Some(Self::Jpg),
            "png" => Some(Self::Png),
            "webp" => Some(Self::Webp),
            "avif" => Some(Self::Avif),
            "bmp" => Some(Self::Bmp),
            "gif" => Some(Self::Gif),
            "tif" | "tiff" => Some(Self::Tiff),
            "ico" => Some(Self::Ico),
            "heic" | "heif" => Some(Self::Heic),
            "svg" => Some(Self::Svg),
            "psd" => Some(Self::Psd),
            "doc" => Some(Self::Doc),
            "docx" => Some(Self::Docx),
            "xls" => Some(Self::Xls),
            "xlsx" => Some(Self::Xlsx),
            "ppt" => Some(Self::Ppt),
            "pptx" => Some(Self::Pptx),
            "odt" => Some(Self::Odt),
            "ods" => Some(Self::Ods),
            "odp" => Some(Self::Odp),
            "rtf" => Some(Self::Rtf),
            "pdf" => Some(Self::Pdf),
            "md" | "markdown" => Some(Self::Md),
            "html" | "htm" => Some(Self::Html),
            "txt" => Some(Self::Txt),
            "json" => Some(Self::Json),
            "yaml" | "yml" => Some(Self::Yaml),
            "csv" => Some(Self::Csv),
            "xml" => Some(Self::Xml),
            "mp4" => Some(Self::Mp4),
            "mkv" => Some(Self::Mkv),
            "mov" => Some(Self::Mov),
            "webm" => Some(Self::Webm),
            "avi" => Some(Self::Avi),
            "mp3" => Some(Self::Mp3),
            "wav" => Some(Self::Wav),
            "flac" => Some(Self::Flac),
            "ogg" => Some(Self::Ogg),
            "m4a" => Some(Self::M4a),
            "aac" => Some(Self::Aac),
            "opus" => Some(Self::Opus),
            "zip" => Some(Self::Zip),
            "7z" => Some(Self::SevenZ),
            "tar" => Some(Self::Tar),
            "tar.gz" | "tgz" | "gz" => Some(Self::TarGz),
            _ => None,
        }
    }

    /// Detects the format from a file path, including double-extension `.tar.gz` files.
    pub fn from_path(path: &Path) -> Option<Self> {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".tar.gz") && lower.len() > ".tar.gz".len() {
                return Some(Self::TarGz);
            }
        }
        path.extension()
            .and_then(|e| e.to_str())
            .and_then(Self::from_extension)
    }

    /// Canonical lowercase extension used for output filenames and CLI arguments.
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Jpg => "jpg",
            Self::Png => "png",
            Self::Webp => "webp",
            Self::Avif => "avif",
            Self::Bmp => "bmp",
            Self::Gif => "gif",
            Self::Tiff => "tiff",
            Self::Ico => "ico",
            Self::Heic => "heic",
            Self::Svg => "svg",
            Self::Psd => "psd",
            Self::Doc => "doc",
            Self::Docx => "docx",
            Self::Xls => "xls",
            Self::Xlsx => "xlsx",
            Self::Ppt => "ppt",
            Self::Pptx => "pptx",
            Self::Odt => "odt",
            Self::Ods => "ods",
            Self::Odp => "odp",
            Self::Rtf => "rtf",
            Self::Pdf => "pdf",
            Self::Md => "md",
            Self::Html => "html",
            Self::Txt => "txt",
            Self::Json => "json",
            Self::Yaml => "yaml",
            Self::Csv => "csv",
            Self::Xml => "xml",
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
            Self::Mov => "mov",
            Self::Webm => "webm",
            Self::Avi => "avi",
            Self::Mp3 => "mp3",
            Self::Wav => "wav",
            Self::Flac => "flac",
            Self::Ogg => "ogg",
            Self::M4a => "m4a",
            Self::Aac => "aac",
            Self::Opus => "opus",
            Self::Zip => "zip",
            Self::SevenZ => "7z",
            Self::Tar => "tar",
            Self::TarGz => "tar.gz",
        }
    }

    /// Human-readable label shown in context menus and the Settings UI.
    pub fn display_label(&self) -> &'static str {
        match self {
            Self::Jpg => "JPG",
            Self::Png => "PNG",
            Self::Webp => "WebP",
            Self::Avif => "AVIF",
            Self::Bmp => "BMP",
            Self::Gif => "GIF",
            Self::Tiff => "TIFF",
            Self::Ico => "ICO",
            Self::Heic => "HEIC",
            Self::Svg => "SVG",
            Self::Psd => "PSD",
            Self::Doc => "DOC",
            Self::Docx => "DOCX",
            Self::Xls => "XLS",
            Self::Xlsx => "XLSX",
            Self::Ppt => "PPT",
            Self::Pptx => "PPTX",
            Self::Odt => "ODT",
            Self::Ods => "ODS",
            Self::Odp => "ODP",
            Self::Rtf => "RTF",
            Self::Pdf => "PDF",
            Self::Md => "MD",
            Self::Html => "HTML",
            Self::Txt => "TXT",
            Self::Json => "JSON",
            Self::Yaml => "YAML",
            Self::Csv => "CSV",
            Self::Xml => "XML",
            Self::Mp4 => "MP4",
            Self::Mkv => "MKV",
            Self::Mov => "MOV",
            Self::Webm => "WebM",
            Self::Avi => "AVI",
            Self::Mp3 => "MP3",
            Self::Wav => "WAV",
            Self::Flac => "FLAC",
            Self::Ogg => "OGG",
            Self::M4a => "M4A",
            Self::Aac => "AAC",
            Self::Opus => "OPUS",
            Self::Zip => "ZIP",
            Self::SevenZ => "7Z",
            Self::Tar => "TAR",
            Self::TarGz => "TAR.GZ",
        }
    }

    /// Returns the category this format belongs to.
    pub fn category(&self) -> Category {
        match self {
            Self::Jpg
            | Self::Png
            | Self::Webp
            | Self::Avif
            | Self::Bmp
            | Self::Gif
            | Self::Tiff
            | Self::Ico
            | Self::Heic
            | Self::Svg
            | Self::Psd => Category::Image,
            Self::Doc
            | Self::Docx
            | Self::Xls
            | Self::Xlsx
            | Self::Ppt
            | Self::Pptx
            | Self::Odt
            | Self::Ods
            | Self::Odp
            | Self::Rtf
            | Self::Pdf
            | Self::Md
            | Self::Html
            | Self::Txt
            | Self::Json
            | Self::Yaml
            | Self::Csv
            | Self::Xml => Category::DocumentData,
            Self::Mp4
            | Self::Mkv
            | Self::Mov
            | Self::Webm
            | Self::Avi
            | Self::Mp3
            | Self::Wav
            | Self::Flac
            | Self::Ogg
            | Self::M4a
            | Self::Aac
            | Self::Opus => Category::AudioVideo,
            Self::Zip | Self::SevenZ | Self::Tar | Self::TarGz => Category::Archive,
        }
    }

    /// Returns `true` for formats that are supported as inputs only in v1.
    pub fn is_input_only(&self) -> bool {
        matches!(
            self,
            Self::Heic
                | Self::Svg
                | Self::Psd
                | Self::Xls
                | Self::Xlsx
                | Self::Ppt
                | Self::Pptx
                | Self::Odt
                | Self::Ods
                | Self::Odp
                | Self::Rtf
        )
    }

    /// Returns all supported formats in canonical display order.
    pub fn all() -> &'static [Format] {
        ALL_FORMATS
    }
}

fn without(candidates: &[Format], excluded: Format) -> Vec<Format> {
    candidates
        .iter()
        .copied()
        .filter(|&fmt| fmt != excluded && !fmt.is_input_only())
        .collect()
}

/// Returns all valid conversion target formats for `src`.
pub fn valid_targets(src: Format) -> Vec<Format> {
    match src {
        Format::Jpg
        | Format::Png
        | Format::Webp
        | Format::Avif
        | Format::Bmp
        | Format::Gif
        | Format::Tiff
        | Format::Ico
        | Format::Heic
        | Format::Svg
        | Format::Psd => without(RASTER_TARGETS, src),
        Format::Doc => vec![Format::Pdf, Format::Docx],
        Format::Docx => vec![Format::Pdf, Format::Doc],
        Format::Xls
        | Format::Xlsx
        | Format::Ppt
        | Format::Pptx
        | Format::Odt
        | Format::Ods
        | Format::Odp
        | Format::Rtf => vec![Format::Pdf],
        Format::Pdf => vec![Format::Png, Format::Jpg, Format::Webp, Format::Txt],
        Format::Md | Format::Html | Format::Txt => without(MARKUP_TARGETS, src),
        Format::Json | Format::Yaml | Format::Csv | Format::Xml => without(DATA_TARGETS, src),
        Format::Mp4 | Format::Mkv | Format::Mov | Format::Webm | Format::Avi => {
            let mut targets = without(VIDEO_TARGETS, src);
            targets.push(Format::Gif);
            targets.extend_from_slice(AUDIO_TARGETS);
            targets
        }
        Format::Mp3
        | Format::Wav
        | Format::Flac
        | Format::Ogg
        | Format::M4a
        | Format::Aac
        | Format::Opus => without(AUDIO_TARGETS, src),
        Format::Zip | Format::SevenZ | Format::Tar | Format::TarGz => without(ARCHIVE_TARGETS, src),
    }
}

/// Returns default context menu target formats for `src`, capped to at most 14 entries
/// so a submenu with an optional separator + Settings entry never exceeds Explorer's 16-item cap.
pub fn default_menu_targets(src: Format) -> Vec<Format> {
    let mut targets = valid_targets(src);
    targets.truncate(MAX_SUBMENU_ITEMS - 2);
    targets
}

/// Returns all single-segment lowercase extensions safe to register under `SystemFileAssociations`.
pub fn registry_input_extensions() -> Vec<&'static str> {
    REGISTRY_EXTENSIONS.to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::path::Path;

    #[test]
    fn format_matrix_rules() {
        assert!(!valid_targets(Format::Jpg).contains(&Format::Jpg));
        assert!(!valid_targets(Format::Png).contains(&Format::Heic));
        assert!(!valid_targets(Format::Png).contains(&Format::Svg));
        assert!(!valid_targets(Format::Png).contains(&Format::Psd));
        assert!(valid_targets(Format::Heic).contains(&Format::Png));
        assert!(valid_targets(Format::Heic).contains(&Format::Pdf));
        assert!(valid_targets(Format::Pdf).contains(&Format::Png));
        assert!(valid_targets(Format::Pdf).contains(&Format::Txt));
        assert!(valid_targets(Format::Doc).contains(&Format::Docx));
        assert!(valid_targets(Format::Doc).contains(&Format::Pdf));
        assert_eq!(valid_targets(Format::Docx), vec![Format::Pdf, Format::Doc]);
        assert!(!Format::Doc.is_input_only());
        assert!(!Format::Docx.is_input_only());
        assert!(Format::Xls.is_input_only());
        assert!(valid_targets(Format::Mp4).contains(&Format::Gif));
        assert!(valid_targets(Format::Mp4).contains(&Format::Mp3));

        let unique_formats: HashSet<Format> = Format::all().iter().copied().collect();
        assert_eq!(unique_formats.len(), Format::all().len());

        for src in Format::all() {
            let targets = valid_targets(*src);
            assert!(
                !targets.is_empty(),
                "format {src:?} must have valid targets"
            );
            assert!(
                !targets.contains(src),
                "format {src:?} must not target itself"
            );
            for dst in &targets {
                assert!(
                    !dst.is_input_only(),
                    "input-only format {dst:?} must not be a target"
                );
            }
            assert!(default_menu_targets(*src).len() <= 14);
        }

        let exts = registry_input_extensions();
        let unique: HashSet<&str> = exts.iter().copied().collect();
        assert_eq!(exts.len(), unique.len());
        for ext in &exts {
            assert!(
                !ext.contains('.'),
                "Windows SystemFileAssociations forbids multi-dot: {ext}"
            );
            assert_eq!(*ext, ext.to_ascii_lowercase());
            let fmt = Format::from_extension(ext).unwrap();
            assert!(default_menu_targets(fmt).len() <= 14);
        }
        assert!(exts.contains(&"gz"));
        assert!(exts.contains(&"tgz"));
        assert!(!exts.contains(&"tar.gz"));

        assert_eq!(
            Format::from_path(Path::new(r"C:\tmp\archive.tar.gz")),
            Some(Format::TarGz)
        );
        assert_eq!(
            Format::from_path(Path::new(r"C:\tmp\archive.TAR.GZ")),
            Some(Format::TarGz)
        );
        assert_eq!(
            Format::from_path(Path::new(r"C:\dir.tar.gz\note.txt")),
            Some(Format::Txt)
        );
        assert_eq!(Format::from_path(Path::new("noext")), None);
        assert_eq!(Format::from_extension(".JPEG"), Some(Format::Jpg));
        assert_eq!(Format::from_extension("heif"), Some(Format::Heic));
        assert_eq!(Format::from_extension("htm"), Some(Format::Html));
        assert_eq!(Format::from_extension("yml"), Some(Format::Yaml));
        assert_eq!(Format::from_extension("markdown"), Some(Format::Md));
        assert_eq!(Format::TarGz.extension(), "tar.gz");
        assert_eq!(Format::SevenZ.extension(), "7z");
        assert_eq!(Format::TarGz.category(), Category::Archive);
        assert_eq!(Format::Webp.display_label(), "WebP");
    }

    #[test]
    fn document_audio_archive_matrix_expectations() {
        assert_eq!(valid_targets(Format::Md), vec![Format::Html, Format::Txt]);
        assert_eq!(
            valid_targets(Format::Json),
            vec![Format::Yaml, Format::Csv, Format::Xml]
        );
        assert_eq!(
            valid_targets(Format::Zip),
            vec![Format::SevenZ, Format::Tar, Format::TarGz]
        );
        assert_eq!(valid_targets(Format::Xlsx), vec![Format::Pdf]);
        assert!(!valid_targets(Format::Mp3).contains(&Format::Mp4));
        assert!(!valid_targets(Format::Mp3).contains(&Format::Mp3));
        assert!(valid_targets(Format::Mp3).contains(&Format::Wav));
    }
}
