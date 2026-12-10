//! Tier 3 external CLI engine wrappers (`FFmpeg`, `LibreOffice`, `Poppler pdftoppm`, `ImageMagick`).

use crate::manifest::{EngineDownloadError, EngineManager};
use crate::registry::RouterEvent;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType as PngCompression, FilterType as PngFilter, PngEncoder};
use image::codecs::webp::WebPEncoder;
use image::{ColorType, DynamicImage, ExtendedColorType, ImageEncoder, ImageReader, Rgb, RgbImage};
use qc_core::config::{QualityPresets, VideoPreset};
use qc_core::converter::{ConversionError, ConversionJob, Converter, EngineId};
use qc_core::format::Format;
use qc_core::output::{AtomicOutputDir, AtomicOutputFile, ConversionOutput};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write as _};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

/// Windows process creation flag suppressing console windows for CLI child processes.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(50);
const MAX_STDERR_LINES: usize = 50;

/// Builds verbatim `OsString` arguments for `ffmpeg.exe`.
pub fn build_ffmpeg_args(
    src: &Path,
    dst: &Path,
    target: Format,
    quality: &QualityPresets,
) -> Vec<OsString> {
    build_ffmpeg_args_with_audio(src, dst, target, quality, AudioStrategy::Default)
}

fn build_ffmpeg_args_with_audio(
    src: &Path,
    dst: &Path,
    target: Format,
    quality: &QualityPresets,
    audio_strategy: AudioStrategy,
) -> Vec<OsString> {
    let mut args = vec![
        OsString::from("-y"),
        OsString::from("-hide_banner"),
        OsString::from("-loglevel"),
        OsString::from("level+info"),
        OsString::from("-nostats"),
        OsString::from("-progress"),
        OsString::from("pipe:2"),
        OsString::from("-i"),
        src.as_os_str().to_os_string(),
    ];

    let audio_kbps = format!("{}k", quality.audio_bitrate_kbps.clamp(32, 512));

    if target == Format::Gif {
        push_strs(
            &mut args,
            &[
                "-an",
                "-vf",
                "fps=15,split[s0][s1];[s0]palettegen[p];[s1][p]paletteuse",
                "-loop",
                "0",
            ],
        );
    } else if is_audio(target) {
        args.push(OsString::from("-vn"));
        match audio_strategy {
            AudioStrategy::MixAll { count } => {
                push_amix_filter(&mut args, count);
                push_strs(&mut args, &["-map", "[aout]"]);
            }
            AudioStrategy::PreserveSeparate => {
                push_strs(&mut args, &["-map", "0:a:0"]);
            }
            AudioStrategy::Default => {}
        }
        match target {
            Format::Mp3 => push_strs(&mut args, &["-c:a", "libmp3lame", "-b:a", &audio_kbps]),
            Format::Aac | Format::M4a => {
                push_strs(&mut args, &["-c:a", "aac", "-b:a", &audio_kbps]);
            }
            Format::Ogg => push_strs(&mut args, &["-c:a", "libvorbis", "-b:a", &audio_kbps]),
            Format::Opus => push_strs(&mut args, &["-c:a", "libopus", "-b:a", &audio_kbps]),
            Format::Wav => push_strs(&mut args, &["-c:a", "pcm_s16le"]),
            Format::Flac => push_strs(&mut args, &["-c:a", "flac"]),
            _ => {}
        }
    } else if is_video(target) {
        match audio_strategy {
            AudioStrategy::MixAll { count } => {
                push_amix_filter(&mut args, count);
                push_strs(&mut args, &["-map", "0:v:0", "-map", "[aout]"]);
            }
            AudioStrategy::PreserveSeparate => {
                push_strs(&mut args, &["-map", "0:v:0", "-map", "0:a?"]);
            }
            AudioStrategy::Default => {}
        }

        let (preset, x264_crf, vp9_crf, vp9_cpu) = match quality.video_preset {
            VideoPreset::Fast => ("veryfast", "26", "34", "5"),
            VideoPreset::Balanced => ("fast", "22", "30", "4"),
            VideoPreset::High => ("medium", "18", "24", "2"),
        };

        match target {
            Format::Mp4 | Format::Mov => {
                push_strs(
                    &mut args,
                    &[
                        "-c:v",
                        "libx264",
                        "-preset",
                        preset,
                        "-crf",
                        x264_crf,
                        "-pix_fmt",
                        "yuv420p",
                        "-vf",
                        "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                        "-c:a",
                        "aac",
                        "-b:a",
                        &audio_kbps,
                        "-movflags",
                        "+faststart",
                    ],
                );
            }
            Format::Mkv => {
                push_strs(
                    &mut args,
                    &[
                        "-c:v",
                        "libx264",
                        "-preset",
                        preset,
                        "-crf",
                        x264_crf,
                        "-pix_fmt",
                        "yuv420p",
                        "-vf",
                        "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                        "-c:a",
                        "aac",
                        "-b:a",
                        &audio_kbps,
                    ],
                );
            }
            Format::Avi => {
                push_strs(
                    &mut args,
                    &[
                        "-c:v",
                        "libx264",
                        "-preset",
                        preset,
                        "-crf",
                        x264_crf,
                        "-pix_fmt",
                        "yuv420p",
                        "-vf",
                        "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                        "-c:a",
                        "libmp3lame",
                        "-b:a",
                        &audio_kbps,
                    ],
                );
            }
            Format::Webm => {
                push_strs(
                    &mut args,
                    &[
                        "-c:v",
                        "libvpx-vp9",
                        "-crf",
                        vp9_crf,
                        "-b:v",
                        "0",
                        "-deadline",
                        "good",
                        "-cpu-used",
                        vp9_cpu,
                        "-row-mt",
                        "1",
                        "-tile-columns",
                        "2",
                        "-c:a",
                        "libopus",
                        "-b:a",
                        &audio_kbps,
                    ],
                );
            }
            _ => {}
        }
    }

    args.push(dst.as_os_str().to_os_string());
    args
}

/// Builds `OsString` arguments for `soffice.exe` with an isolated per-job `UserInstallation` URI.
pub fn build_libreoffice_args(
    src: &Path,
    out_dir: &Path,
    profile_dir: &Path,
    target: Format,
) -> Vec<OsString> {
    let profile_uri = path_to_libreoffice_uri(profile_dir);
    vec![
        OsString::from("--headless"),
        OsString::from("--nologo"),
        OsString::from("--nodefault"),
        OsString::from("--norestore"),
        OsString::from(format!("-env:UserInstallation={profile_uri}")),
        OsString::from("--convert-to"),
        OsString::from(target.extension()),
        OsString::from("--outdir"),
        out_dir.as_os_str().to_os_string(),
        src.as_os_str().to_os_string(),
    ]
}

/// Builds verbatim `OsString` arguments for Poppler's `pdftoppm.exe`.
pub fn build_pdf_renderer_args(src: &Path, output_prefix: &Path, target: Format) -> Vec<OsString> {
    let fmt_flag = match target {
        Format::Jpg => "-jpeg",
        _ => "-png",
    };
    vec![
        OsString::from(fmt_flag),
        OsString::from("-r"),
        OsString::from("150"),
        src.as_os_str().to_os_string(),
        output_prefix.as_os_str().to_os_string(),
    ]
}

/// Builds verbatim `OsString` arguments for ImageMagick's `magick.exe`.
pub fn build_imagemagick_args(src: &Path, dst: &Path, quality: &QualityPresets) -> Vec<OsString> {
    let q = quality.image_quality.clamp(1, 100);
    vec![
        src.as_os_str().to_os_string(),
        OsString::from("-quality"),
        OsString::from(q.to_string()),
        dst.as_os_str().to_os_string(),
    ]
}

/// Normalizes rendered PDF page images into either `<stem>.<ext>` (1 page) or `<stem>\page-001.<ext>...` (2+ pages).
pub fn finalize_pdf_rendered_pages(
    source_pdf: &Path,
    rendered_pages: &[PathBuf],
    target: Format,
    image_quality: u8,
) -> Result<ConversionOutput, ConversionError> {
    let idle_cancel = AtomicBool::new(false);
    finalize_pdf_rendered_pages_inner(
        source_pdf,
        rendered_pages,
        target,
        image_quality,
        &idle_cancel,
        &|_| {},
    )
}

fn finalize_pdf_rendered_pages_inner(
    source_pdf: &Path,
    rendered_pages: &[PathBuf],
    target: Format,
    image_quality: u8,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<ConversionOutput, ConversionError> {
    if !matches!(target, Format::Png | Format::Jpg | Format::Webp) {
        return Err(ConversionError::UnsupportedConversion {
            src: Format::Pdf,
            dst: target,
        });
    }

    if rendered_pages.is_empty() {
        return Err(ConversionError::ExternalToolFailed {
            engine: EngineId::PdfRenderer,
            detail: "PDF renderer produced no output pages".into(),
        });
    }

    let mut sorted = rendered_pages.to_vec();
    sorted.sort_by(|a, b| natural_cmp_paths(a, b));

    let quality = image_quality.clamp(1, 100);
    if sorted.len() == 1 {
        check_cancelled(cancel)?;
        let staged = AtomicOutputFile::new_near(source_pdf, target.extension())?;
        write_rendered_page(&sorted[0], staged.temp_path(), target, quality)?;
        check_cancelled(cancel)?;
        let path = staged.commit()?;
        on_progress(1.0);
        return Ok(ConversionOutput::SingleFile(path));
    }

    let staged_dir = AtomicOutputDir::new_near(source_pdf)?;
    let ext = target.extension();
    let total = sorted.len();
    let mut filenames = Vec::with_capacity(total);

    for (idx, src_page) in sorted.iter().enumerate() {
        check_cancelled(cancel)?;
        let filename = format!("page-{:03}.{ext}", idx + 1);
        let dst_page = staged_dir.dir_path().join(&filename);
        write_rendered_page(src_page, &dst_page, target, quality)?;
        filenames.push(filename);
        on_progress((idx + 1) as f32 / total as f32);
    }

    check_cancelled(cancel)?;
    let dir = staged_dir.commit()?;
    let files = filenames.into_iter().map(|name| dir.join(name)).collect();
    Ok(ConversionOutput::Directory { dir, files })
}

/// Converter handling all Tier 3 CLI-backed formats (`FFmpeg`, `LibreOffice`, `PdfRenderer`, `ImageMagick`).
#[derive(Debug, Clone)]
pub struct CliEngineConverter {
    manager: Arc<EngineManager>,
}

impl CliEngineConverter {
    /// Creates a Tier 3 CLI converter backed by `manager` for on-demand engine resolution/download.
    pub fn new(manager: Arc<EngineManager>) -> Self {
        Self { manager }
    }

    /// Returns the Tier 3 CLI engine responsible for `src -> dst`, or `None` if not handled here.
    pub fn requirement(&self, src: Format, dst: Format) -> Option<EngineId> {
        if src == dst || dst.is_input_only() {
            return None;
        }
        if (is_video(src) && (is_video(dst) || is_audio(dst) || dst == Format::Gif))
            || (is_audio(src) && is_audio(dst))
        {
            return Some(EngineId::Ffmpeg);
        }
        if (is_office_doc(src) && dst == Format::Pdf)
            || matches!(
                (src, dst),
                (Format::Doc, Format::Docx) | (Format::Docx, Format::Doc)
            )
        {
            return Some(EngineId::LibreOffice);
        }
        if src == Format::Pdf && matches!(dst, Format::Png | Format::Jpg | Format::Webp) {
            return Some(EngineId::PdfRenderer);
        }
        if is_tier3_image(src) && is_raster_or_pdf_target(dst) {
            return Some(EngineId::ImageMagick);
        }
        None
    }

    /// Executes `job` using the appropriate Tier 3 CLI engine, reporting download and conversion events.
    pub fn convert_with_events(
        &self,
        job: &ConversionJob,
        cancel: &AtomicBool,
        on_event: &dyn Fn(RouterEvent),
    ) -> Result<ConversionOutput, ConversionError> {
        check_cancelled(cancel)?;

        let src = Format::from_path(&job.source).ok_or_else(|| {
            ConversionError::InvalidInput(format!(
                "unrecognized input format for {}",
                job.source.display()
            ))
        })?;
        let engine =
            self.requirement(src, job.target)
                .ok_or(ConversionError::UnsupportedConversion {
                    src,
                    dst: job.target,
                })?;

        let meta = std::fs::metadata(&job.source)?;
        if !meta.is_file() {
            return Err(ConversionError::InvalidInput(format!(
                "source path is not a file: {}",
                job.source.display()
            )));
        }

        let exe = self.ensure_engine_ready(engine, cancel, on_event)?;
        check_cancelled(cancel)?;
        let initial_progress = match engine {
            EngineId::Ffmpeg => 0.0,
            _ => f32::NAN,
        };
        on_event(RouterEvent::ConversionProgress(initial_progress));

        let output = match engine {
            EngineId::Ffmpeg => self.run_ffmpeg(&exe, src, meta.len(), job, cancel, on_event)?,
            EngineId::LibreOffice => self.run_libreoffice(&exe, job, cancel, on_event)?,
            EngineId::PdfRenderer => self.run_pdf_renderer(&exe, job, cancel, on_event)?,
            EngineId::ImageMagick => self.run_imagemagick(&exe, job, cancel, on_event)?,
            _ => {
                return Err(ConversionError::UnsupportedConversion {
                    src,
                    dst: job.target,
                });
            }
        };

        on_event(RouterEvent::ConversionProgress(1.0));
        Ok(output)
    }

    fn ensure_engine_ready(
        &self,
        engine: EngineId,
        cancel: &AtomicBool,
        on_event: &dyn Fn(RouterEvent),
    ) -> Result<PathBuf, ConversionError> {
        if let Some(path) = self.manager.executable_path(engine) {
            return Ok(path);
        }

        check_cancelled(cancel)?;
        on_event(RouterEvent::EngineDownloadStarted { engine });
        self.manager
            .ensure_installed(engine, cancel, &|fraction| {
                on_event(RouterEvent::EngineDownloadProgress { engine, fraction });
            })
            .map_err(|err| map_download_error(engine, err))
    }

    fn run_ffmpeg(
        &self,
        exe: &Path,
        src_fmt: Format,
        src_len: u64,
        job: &ConversionJob,
        cancel: &AtomicBool,
        on_event: &dyn Fn(RouterEvent),
    ) -> Result<ConversionOutput, ConversionError> {
        let staged = AtomicOutputFile::new_near(&job.source, job.target.extension())?;

        // Probe container inputs once so we can both detect multi-track audio and pick lossless remux.
        let probed = if (is_video(src_fmt) || src_fmt == Format::M4a) && job.target != Format::Gif {
            probe_media_streams(exe, &job.source)
        } else {
            None
        };
        let audio_strategy = probed
            .as_ref()
            .map_or(AudioStrategy::Default, |m| {
                decide_audio_strategy(&m.audio_streams)
            });

        if let Some(remux_args) = try_build_ffmpeg_remux_args(
            src_fmt,
            src_len,
            probed.as_ref(),
            audio_strategy,
            &job.source,
            staged.temp_path(),
            job.target,
            &job.quality,
        ) {
            match run_cli_process(EngineId::Ffmpeg, exe, &remux_args, cancel, on_event) {
                Ok(()) if ensure_non_empty_file(EngineId::Ffmpeg, staged.temp_path()).is_ok() => {
                    let final_path = staged.commit()?;
                    return Ok(ConversionOutput::SingleFile(final_path));
                }
                Err(ConversionError::Cancelled) => return Err(ConversionError::Cancelled),
                _ => {
                    let _ = std::fs::remove_file(staged.temp_path());
                }
            }
        }

        let args = build_ffmpeg_args_with_audio(
            &job.source,
            staged.temp_path(),
            job.target,
            &job.quality,
            audio_strategy,
        );
        run_cli_process(EngineId::Ffmpeg, exe, &args, cancel, on_event)?;
        ensure_non_empty_file(EngineId::Ffmpeg, staged.temp_path())?;
        let final_path = staged.commit()?;
        Ok(ConversionOutput::SingleFile(final_path))
    }

    fn run_libreoffice(
        &self,
        exe: &Path,
        job: &ConversionJob,
        cancel: &AtomicBool,
        on_event: &dyn Fn(RouterEvent),
    ) -> Result<ConversionOutput, ConversionError> {
        let profile_dir = tempfile::Builder::new()
            .prefix("qc-lo-profile-")
            .tempdir()?;
        let out_dir = tempfile::Builder::new().prefix("qc-lo-out-").tempdir()?;
        let abs_src = if job.source.is_relative() {
            std::path::absolute(&job.source)?
        } else {
            job.source.clone()
        };

        let args = build_libreoffice_args(&abs_src, out_dir.path(), profile_dir.path(), job.target);
        run_cli_process(EngineId::LibreOffice, exe, &args, cancel, on_event)?;

        let produced = find_libreoffice_output(out_dir.path(), &abs_src, job.target)?;
        ensure_non_empty_file(EngineId::LibreOffice, &produced)?;

        let staged = AtomicOutputFile::new_near(&job.source, job.target.extension())?;
        if std::fs::rename(&produced, staged.temp_path()).is_err() {
            std::fs::copy(&produced, staged.temp_path())?;
        }
        check_cancelled(cancel)?;
        let final_path = staged.commit()?;
        Ok(ConversionOutput::SingleFile(final_path))
    }

    fn run_pdf_renderer(
        &self,
        exe: &Path,
        job: &ConversionJob,
        cancel: &AtomicBool,
        on_event: &dyn Fn(RouterEvent),
    ) -> Result<ConversionOutput, ConversionError> {
        let render_dir = tempfile::Builder::new()
            .prefix("qc-pdf-render-")
            .tempdir()?;
        let prefix = render_dir.path().join("page");
        let args = build_pdf_renderer_args(&job.source, &prefix, job.target);
        run_cli_process(EngineId::PdfRenderer, exe, &args, cancel, on_event)?;
        check_cancelled(cancel)?;

        let rendered_pages = collect_rendered_pages(render_dir.path(), job.target)?;
        on_event(RouterEvent::ConversionProgress(0.6));
        finalize_pdf_rendered_pages_inner(
            &job.source,
            &rendered_pages,
            job.target,
            job.quality.image_quality,
            cancel,
            &|frac| on_event(RouterEvent::ConversionProgress(0.6 + 0.35 * frac)),
        )
    }

    fn run_imagemagick(
        &self,
        exe: &Path,
        job: &ConversionJob,
        cancel: &AtomicBool,
        on_event: &dyn Fn(RouterEvent),
    ) -> Result<ConversionOutput, ConversionError> {
        let staged = AtomicOutputFile::new_near(&job.source, job.target.extension())?;
        let args = build_imagemagick_args(&job.source, staged.temp_path(), &job.quality);
        run_cli_process(EngineId::ImageMagick, exe, &args, cancel, on_event)?;

        // ImageMagick may emit `<stem>-0.<ext>`, `<stem>-1.<ext>` for multi-layer formats like PSD.
        let temp_path = staged.temp_path();
        if std::fs::symlink_metadata(temp_path).is_err() {
            adopt_multilayer_magick_output(temp_path, job.target.extension());
        }

        ensure_non_empty_file(EngineId::ImageMagick, temp_path)?;
        let final_path = staged.commit()?;
        Ok(ConversionOutput::SingleFile(final_path))
    }
}

impl Converter for CliEngineConverter {
    fn requirement(&self, src: Format, dst: Format) -> Option<EngineId> {
        CliEngineConverter::requirement(self, src, dst)
    }

    fn convert(
        &self,
        job: &ConversionJob,
        cancel: &AtomicBool,
        on_progress: &dyn Fn(f32),
    ) -> Result<ConversionOutput, ConversionError> {
        self.convert_with_events(job, cancel, &|ev| {
            if let RouterEvent::ConversionProgress(p) = ev {
                on_progress(p);
            }
        })
    }
}

fn push_strs(args: &mut Vec<OsString>, items: &[&str]) {
    args.extend(items.iter().map(OsString::from));
}

fn is_video(fmt: Format) -> bool {
    matches!(
        fmt,
        Format::Mp4 | Format::Mkv | Format::Mov | Format::Webm | Format::Avi
    )
}

fn is_audio(fmt: Format) -> bool {
    matches!(
        fmt,
        Format::Mp3
            | Format::Wav
            | Format::Flac
            | Format::Ogg
            | Format::M4a
            | Format::Aac
            | Format::Opus
    )
}

fn is_office_doc(fmt: Format) -> bool {
    matches!(
        fmt,
        Format::Doc
            | Format::Docx
            | Format::Xls
            | Format::Xlsx
            | Format::Ppt
            | Format::Pptx
            | Format::Odt
            | Format::Ods
            | Format::Odp
            | Format::Rtf
    )
}

fn is_tier3_image(fmt: Format) -> bool {
    matches!(fmt, Format::Heic | Format::Psd | Format::Avif)
}

fn is_raster_or_pdf_target(fmt: Format) -> bool {
    matches!(
        fmt,
        Format::Jpg
            | Format::Png
            | Format::Webp
            | Format::Avif
            | Format::Bmp
            | Format::Gif
            | Format::Tiff
            | Format::Ico
            | Format::Pdf
    )
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), ConversionError> {
    if cancel.load(Ordering::Relaxed) {
        Err(ConversionError::Cancelled)
    } else {
        Ok(())
    }
}

fn map_download_error(engine: EngineId, err: EngineDownloadError) -> ConversionError {
    match err {
        EngineDownloadError::Cancelled => ConversionError::Cancelled,
        EngineDownloadError::Io(io_err) => ConversionError::Io(io_err),
        other => ConversionError::EngineUnavailable {
            engine,
            reason: other.to_string(),
        },
    }
}

fn path_to_libreoffice_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let (is_unc, stripped) = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        (true, rest)
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        (false, rest)
    } else if let Some(rest) = raw.strip_prefix(r"\\") {
        (true, rest)
    } else {
        (false, raw.as_ref())
    };

    let normalized = stripped.replace('\\', "/");
    let trimmed = normalized.trim_start_matches('/');
    let mut encoded = String::with_capacity(trimmed.len() + 8);
    encoded.push_str(if is_unc { "file://" } else { "file:///" });

    for byte in trimmed.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b':' | b'.' | b'_' | b'-' | b'~' => {
                encoded.push(*byte as char);
            }
            b => {
                let _ = write!(&mut encoded, "%{b:02X}");
            }
        }
    }
    encoded
}

#[derive(Debug, Default)]
struct FfmpegProgressState {
    duration_us: Option<u64>,
    latest_out_time_us: Option<u64>,
    last_emitted: Option<f32>,
}

impl FfmpegProgressState {
    fn feed_line(&mut self, line: &str) -> Option<f32> {
        if let Some(val) = line.strip_prefix("out_time_us=") {
            if let Some(us) = parse_ffmpeg_time_us(val) {
                self.latest_out_time_us = Some(us);
            }
            return None;
        }
        if let Some(val) = line.strip_prefix("out_time=") {
            if self.latest_out_time_us.is_none() {
                if let Some(us) = parse_hms_to_us(val.trim()) {
                    self.latest_out_time_us = Some(us);
                }
            }
            return None;
        }
        if line == "progress=continue" {
            if let (Some(dur), Some(out)) = (self.duration_us.filter(|&d| d > 0), self.latest_out_time_us) {
                let raw = (out as f64 / dur as f64).clamp(0.0, 0.99) as f32;
                let mono = self.last_emitted.map_or(raw, |prev| prev.max(raw));
                self.last_emitted = Some(mono);
                return Some(mono);
            }
            return Some(f32::NAN);
        }
        if line == "progress=end" {
            if self.duration_us.is_some() || self.last_emitted.is_some() {
                let frac = self.last_emitted.map_or(0.99, |prev| prev.max(0.99));
                self.last_emitted = Some(frac);
                return Some(frac);
            }
            return None;
        }
        if let Some(dur) = parse_ffmpeg_duration_us(line) {
            self.duration_us = Some(self.duration_us.map_or(dur, |prev| prev.max(dur)));
        }
        None
    }
}

/// Minimum source size (bytes) before using `MKV -> MP4/MOV` video stream-copy.
const MKV_PROBE_MIN_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AudioStrategy {
    Default,
    MixAll { count: usize },
    PreserveSeparate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AudioStreamInfo {
    codec: String,
    language: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct MediaStreams {
    video_codec: Option<String>,
    audio_streams: Vec<AudioStreamInfo>,
}

fn decide_audio_strategy(streams: &[AudioStreamInfo]) -> AudioStrategy {
    if streams.len() < 2 {
        return AudioStrategy::Default;
    }
    let mut distinct_langs = std::collections::HashSet::new();
    for s in streams {
        if let Some(lang) = &s.language {
            distinct_langs.insert(lang.as_str());
        }
    }
    if distinct_langs.len() >= 2 {
        AudioStrategy::PreserveSeparate
    } else {
        AudioStrategy::MixAll {
            count: streams.len(),
        }
    }
}

fn push_amix_filter(args: &mut Vec<OsString>, count: usize) {
    let mut expr = String::new();
    for idx in 0..count {
        let _ = write!(&mut expr, "[0:a:{idx}]");
    }
    let _ = write!(
        &mut expr,
        "amix=inputs={count}:duration=longest:dropout_transition=0:normalize=0,alimiter=limit=0.98:attack=5:release=50[aout]"
    );
    args.push(OsString::from("-filter_complex"));
    args.push(OsString::from(expr));
}

#[allow(clippy::too_many_arguments)]
fn try_build_ffmpeg_remux_args(
    src_fmt: Format,
    src_len: u64,
    probed: Option<&MediaStreams>,
    audio_strategy: AudioStrategy,
    src: &Path,
    dst: &Path,
    target: Format,
    quality: &QualityPresets,
) -> Option<Vec<OsString>> {
    if !is_video(src_fmt) || !is_video(target) {
        return None;
    }

    // Any video -> MKV and MP4 <-> MOV can safely copy video losslessly.
    let direct_remux = target == Format::Mkv
        || matches!((src_fmt, target), (Format::Mp4, Format::Mov) | (Format::Mov, Format::Mp4));
    if direct_remux {
        return Some(build_remux_args(
            src,
            dst,
            target,
            None,
            true,
            audio_strategy,
            quality,
        ));
    }

    // For MKV -> MP4/MOV on non-trivial files, copy H.264/HEVC video losslessly while
    // transcoding incompatible codecs (VP9/AV1) for universal playback.
    if src_fmt == Format::Mkv
        && matches!(target, Format::Mp4 | Format::Mov)
        && src_len >= MKV_PROBE_MIN_BYTES
    {
        let streams = probed?;
        let video_codec = streams.video_codec.as_deref()?;
        if !matches!(video_codec, "h264" | "hevc") {
            return None;
        }
        let copy_audio = streams
            .audio_streams
            .iter()
            .all(|a| matches!(a.codec.as_str(), "aac" | "mp3"));
        let hevc_tag = (video_codec == "hevc").then_some("hvc1");
        return Some(build_remux_args(
            src,
            dst,
            target,
            hevc_tag,
            copy_audio,
            audio_strategy,
            quality,
        ));
    }

    None
}

fn build_remux_args(
    src: &Path,
    dst: &Path,
    target: Format,
    video_tag: Option<&str>,
    copy_audio: bool,
    audio_strategy: AudioStrategy,
    quality: &QualityPresets,
) -> Vec<OsString> {
    let mut args = vec![
        OsString::from("-y"),
        OsString::from("-hide_banner"),
        OsString::from("-loglevel"),
        OsString::from("level+info"),
        OsString::from("-nostats"),
        OsString::from("-progress"),
        OsString::from("pipe:2"),
        OsString::from("-i"),
        src.as_os_str().to_os_string(),
    ];

    match audio_strategy {
        AudioStrategy::MixAll { count } => {
            push_amix_filter(&mut args, count);
            push_strs(&mut args, &["-map", "0:v:0", "-map", "[aout]", "-c:v", "copy"]);
            if let Some(tag) = video_tag {
                push_strs(&mut args, &["-tag:v", tag]);
            }
            let audio_kbps = format!("{}k", quality.audio_bitrate_kbps.clamp(32, 512));
            push_strs(&mut args, &["-c:a", "aac", "-b:a", &audio_kbps]);
        }
        AudioStrategy::Default | AudioStrategy::PreserveSeparate => {
            push_strs(&mut args, &["-map", "0:v:0", "-map", "0:a?", "-c:v", "copy"]);
            if let Some(tag) = video_tag {
                push_strs(&mut args, &["-tag:v", tag]);
            }
            if copy_audio {
                push_strs(&mut args, &["-c:a", "copy"]);
            } else {
                let audio_kbps = format!("{}k", quality.audio_bitrate_kbps.clamp(32, 512));
                push_strs(&mut args, &["-c:a", "aac", "-b:a", &audio_kbps]);
            }
        }
    }

    if matches!(target, Format::Mp4 | Format::Mov) {
        push_strs(&mut args, &["-movflags", "+faststart"]);
    }
    args.push(dst.as_os_str().to_os_string());
    args
}

fn probe_media_streams(ffmpeg_exe: &Path, src: &Path) -> Option<MediaStreams> {
    let ffprobe_exe = ffmpeg_exe.with_file_name("ffprobe.exe");
    if !ffprobe_exe.is_file() {
        return None;
    }
    let output = Command::new(ffprobe_exe)
        .args([
            OsString::from("-v"),
            OsString::from("error"),
            OsString::from("-show_entries"),
            OsString::from("stream=codec_type,codec_name:stream_tags=language"),
            OsString::from("-of"),
            OsString::from("default=noprint_wrappers=0"),
            src.as_os_str().to_os_string(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(parse_ffprobe_streams(&String::from_utf8_lossy(&output.stdout)))
}

fn normalize_language_tag(raw: &str) -> Option<String> {
    let norm = raw.trim().to_ascii_lowercase();
    if norm.is_empty() || matches!(norm.as_str(), "und" | "unk" | "unknown" | "mul") {
        None
    } else {
        Some(norm)
    }
}

fn parse_ffprobe_streams(stdout: &str) -> MediaStreams {
    let mut streams = MediaStreams::default();
    let mut cur_type: Option<String> = None;
    let mut cur_name: Option<String> = None;
    let mut cur_lang: Option<String> = None;

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line == "[STREAM]" {
            cur_type = None;
            cur_name = None;
            cur_lang = None;
        } else if line == "[/STREAM]" {
            match (cur_type.as_deref(), cur_name.take()) {
                (Some("video"), Some(name)) if streams.video_codec.is_none() => {
                    streams.video_codec = Some(name);
                }
                (Some("audio"), Some(name)) => {
                    streams.audio_streams.push(AudioStreamInfo {
                        codec: name,
                        language: cur_lang.take(),
                    });
                }
                _ => {}
            }
            cur_type = None;
            cur_lang = None;
        } else if let Some(v) = line.strip_prefix("codec_type=") {
            cur_type = Some(v.trim().to_ascii_lowercase());
        } else if let Some(v) = line.strip_prefix("codec_name=") {
            cur_name = Some(v.trim().to_ascii_lowercase());
        } else if let Some(v) = line.strip_prefix("TAG:language=") {
            cur_lang = normalize_language_tag(v);
        }
    }
    streams
}

fn run_cli_process(
    engine: EngineId,
    exe: &Path,
    args: &[OsString],
    cancel: &AtomicBool,
    on_event: &dyn Fn(RouterEvent),
) -> Result<(), ConversionError> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| ConversionError::ExternalToolFailed {
            engine,
            detail: format!("failed to launch {}: {e}", exe.display()),
        })?;

    let (tx, rx) = mpsc::channel::<String>();
    let stderr_handle = child.stderr.take().map(|stderr| {
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf)
                            .trim_end_matches(['\r', '\n'])
                            .to_string();
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                }
            }
        })
    });

    let mut ff_progress = FfmpegProgressState::default();
    let mut error_lines: VecDeque<String> = VecDeque::new();
    let mut fallback_lines: VecDeque<String> = VecDeque::new();
    let mut poll_ticks: u32 = 0;

    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            // Detach stderr reader: descendant processes (e.g. soffice.bin) may still hold the pipe.
            drop(rx);
            drop(stderr_handle);
            return Err(ConversionError::Cancelled);
        }

        drain_stderr_lines(
            engine,
            &rx,
            &mut ff_progress,
            &mut error_lines,
            &mut fallback_lines,
            on_event,
        );

        match child.try_wait()? {
            Some(status) => break status,
            None => {
                poll_ticks = poll_ticks.saturating_add(1);
                if engine != EngineId::Ffmpeg && poll_ticks.is_multiple_of(5) {
                    on_event(RouterEvent::ConversionProgress(f32::NAN));
                }
                std::thread::sleep(CANCEL_POLL_INTERVAL);
            }
        }
    };

    if let Some(handle) = stderr_handle {
        let _ = handle.join();
    }
    drain_stderr_lines(
        engine,
        &rx,
        &mut ff_progress,
        &mut error_lines,
        &mut fallback_lines,
        on_event,
    );

    if !status.success() {
        let chosen = if error_lines.is_empty() {
            fallback_lines
        } else {
            error_lines
        };
        let joined: Vec<String> = chosen.into_iter().collect();
        let detail = if joined.is_empty() {
            format!("{} exited with status {status}", exe.display())
        } else {
            joined.join("\n")
        };
        return Err(ConversionError::ExternalToolFailed { engine, detail });
    }

    Ok(())
}

fn push_bounded_line(lines: &mut VecDeque<String>, line: String) {
    if lines.len() >= MAX_STDERR_LINES {
        lines.pop_front();
    }
    lines.push_back(line);
}

fn drain_stderr_lines(
    engine: EngineId,
    rx: &mpsc::Receiver<String>,
    ff_progress: &mut FfmpegProgressState,
    error_lines: &mut VecDeque<String>,
    fallback_lines: &mut VecDeque<String>,
    on_event: &dyn Fn(RouterEvent),
) {
    while let Ok(line) = rx.try_recv() {
        if engine == EngineId::Ffmpeg {
            if let Some(frac) = ff_progress.feed_line(&line) {
                on_event(RouterEvent::ConversionProgress(frac));
            }
            if is_ffmpeg_progress_kv(&line) || line.trim().is_empty() {
                continue;
            }
            if is_ffmpeg_error_line(&line) {
                push_bounded_line(error_lines, line);
            } else if !is_ffmpeg_non_error_tagged_line(&line) {
                push_bounded_line(fallback_lines, line);
            }
        } else if !line.trim().is_empty() {
            push_bounded_line(error_lines, line);
        }
    }
}

fn is_ffmpeg_error_line(line: &str) -> bool {
    line.contains("[error]") || line.contains("[fatal]") || line.contains("[panic]")
}

fn is_ffmpeg_non_error_tagged_line(line: &str) -> bool {
    line.contains("[info]")
        || line.contains("[verbose]")
        || line.contains("[debug]")
        || line.contains("[trace]")
        || line.contains("[warning]")
}

fn parse_ffmpeg_duration_us(line: &str) -> Option<u64> {
    let idx = line.find("Duration: ")?;
    let rest = &line[idx + "Duration: ".len()..];
    let token = rest.split(',').next()?.trim();
    if token.eq_ignore_ascii_case("N/A") {
        return None;
    }
    parse_hms_to_us(token)
}

fn parse_ffmpeg_time_us(raw: &str) -> Option<u64> {
    let v = raw.trim().parse::<i64>().ok()?;
    (v >= 0).then_some(v as u64)
}

fn parse_hms_to_us(raw: &str) -> Option<u64> {
    let mut parts = raw.split(':');
    let hours: u64 = parts.next()?.trim().parse().ok()?;
    let mins: u64 = parts.next()?.trim().parse().ok()?;
    let sec_part = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    let (secs_str, frac_str) = match sec_part.split_once('.') {
        Some((s, f)) => (s, f),
        None => (sec_part, ""),
    };
    let secs: u64 = secs_str.parse().ok()?;
    let mut frac_us: u64 = 0;
    let mut scale: u64 = 100_000;
    for b in frac_str.bytes().take(6) {
        if !b.is_ascii_digit() {
            return None;
        }
        frac_us += u64::from(b - b'0') * scale;
        scale /= 10;
    }
    hours
        .checked_mul(3600)?
        .checked_add(mins.checked_mul(60)?)?
        .checked_add(secs)?
        .checked_mul(1_000_000)?
        .checked_add(frac_us)
}

fn is_ffmpeg_progress_kv(line: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "frame=",
        "fps=",
        "stream_",
        "bitrate=",
        "total_size=",
        "out_time_us=",
        "out_time_ms=",
        "out_time=",
        "dup_frames=",
        "drop_frames=",
        "speed=",
        "progress=",
    ];
    PREFIXES.iter().any(|p| line.starts_with(p))
}

fn ensure_non_empty_file(engine: EngineId, path: &Path) -> Result<(), ConversionError> {
    let meta = std::fs::metadata(path).map_err(|_| ConversionError::ExternalToolFailed {
        engine,
        detail: format!("{engine:?} exited cleanly but produced no output file"),
    })?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(ConversionError::ExternalToolFailed {
            engine,
            detail: format!("{engine:?} produced an empty output file"),
        });
    }
    Ok(())
}

fn find_libreoffice_output(
    out_dir: &Path,
    src: &Path,
    target: Format,
) -> Result<PathBuf, ConversionError> {
    let target_ext = target.extension();
    if let Some(stem) = src.file_stem().and_then(|s| s.to_str()) {
        let exact = out_dir.join(format!("{stem}.{target_ext}"));
        if exact.is_file() {
            return Ok(exact);
        }
    }

    for entry in std::fs::read_dir(out_dir)?.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(target_ext))
        {
            return Ok(path);
        }
    }

    Err(ConversionError::ExternalToolFailed {
        engine: EngineId::LibreOffice,
        detail: "LibreOffice exited cleanly but produced no output file".into(),
    })
}

fn collect_rendered_pages(
    render_dir: &Path,
    target: Format,
) -> Result<Vec<PathBuf>, ConversionError> {
    let expected_exts: &[&str] = match target {
        Format::Jpg => &["jpg", "jpeg"],
        _ => &["png"],
    };

    let mut pages = Vec::new();
    for entry in std::fs::read_dir(render_dir)?.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| expected_exts.iter().any(|x| e.eq_ignore_ascii_case(x)))
        {
            pages.push(path);
        }
    }
    Ok(pages)
}

fn adopt_multilayer_magick_output(temp_path: &Path, ext: &str) {
    let Some(parent) = temp_path.parent() else {
        return;
    };
    let Some(stem) = temp_path.file_stem().and_then(|s| s.to_str()) else {
        return;
    };

    let first_layer = parent.join(format!("{stem}-0.{ext}"));
    if first_layer.is_file() {
        let _ = std::fs::rename(&first_layer, temp_path);
    }

    let prefix = format!("{stem}-");
    if let Ok(entries) = std::fs::read_dir(parent) {
        for entry in entries.flatten() {
            let candidate = entry.path();
            let Some(name) = candidate.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with(&prefix)
                && candidate
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case(ext))
            {
                let _ = std::fs::remove_file(candidate);
            }
        }
    }
}

fn write_rendered_page(
    src_page: &Path,
    dst_page: &Path,
    target: Format,
    image_quality: u8,
) -> Result<(), ConversionError> {
    let src_ext = src_page
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    let matches_target = match target {
        Format::Png => src_ext == "png",
        Format::Jpg => src_ext == "jpg" || src_ext == "jpeg",
        Format::Webp => src_ext == "webp",
        _ => false,
    };

    if matches_target {
        let meta = std::fs::metadata(src_page)?;
        if !meta.is_file() || meta.len() == 0 {
            return Err(ConversionError::InvalidInput(format!(
                "rendered page is missing or empty: {}",
                src_page.display()
            )));
        }
        std::fs::copy(src_page, dst_page)?;
        return Ok(());
    }

    let reader = ImageReader::open(src_page)?
        .with_guessed_format()
        .map_err(|e| ConversionError::InvalidInput(format!("invalid rendered page: {e}")))?;
    let img = reader
        .decode()
        .map_err(|e| ConversionError::InvalidInput(format!("corrupt rendered page: {e}")))?;
    encode_rendered_image(&img, dst_page, target, image_quality)
}

fn encode_rendered_image(
    img: &DynamicImage,
    dst_page: &Path,
    target: Format,
    image_quality: u8,
) -> Result<(), ConversionError> {
    let file = File::create(dst_page)?;
    let mut writer = BufWriter::new(file);

    match target {
        Format::Webp => write_rgb_or_rgba(img, |buf, w, h, ct| {
            WebPEncoder::new_lossless(&mut writer).write_image(buf, w, h, ct)
        })?,
        Format::Png => write_rgb_or_rgba(img, |buf, w, h, ct| {
            PngEncoder::new_with_quality(&mut writer, PngCompression::Fast, PngFilter::Sub)
                .write_image(buf, w, h, ct)
        })?,
        Format::Jpg => {
            if let Some(rgb) = img.as_rgb8() {
                let (w, h) = rgb.dimensions();
                JpegEncoder::new_with_quality(&mut writer, image_quality)
                    .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                    .map_err(image_encode_err)?;
            } else {
                let rgb = flatten_alpha_on_white(img);
                let (w, h) = rgb.dimensions();
                JpegEncoder::new_with_quality(&mut writer, image_quality)
                    .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                    .map_err(image_encode_err)?;
            }
        }
        other => {
            return Err(ConversionError::UnsupportedConversion {
                src: Format::Pdf,
                dst: other,
            });
        }
    }

    writer.flush()?;
    Ok(())
}

fn write_rgb_or_rgba(
    img: &DynamicImage,
    encode: impl FnOnce(&[u8], u32, u32, ExtendedColorType) -> image::ImageResult<()>,
) -> Result<(), ConversionError> {
    let has_alpha = matches!(
        img.color(),
        ColorType::La8
            | ColorType::Rgba8
            | ColorType::La16
            | ColorType::Rgba16
            | ColorType::Rgba32F
    );
    if has_alpha {
        if let Some(rgba) = img.as_rgba8() {
            let (w, h) = rgba.dimensions();
            encode(rgba.as_raw(), w, h, ExtendedColorType::Rgba8).map_err(image_encode_err)
        } else {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            encode(rgba.as_raw(), w, h, ExtendedColorType::Rgba8).map_err(image_encode_err)
        }
    } else if let Some(rgb) = img.as_rgb8() {
        let (w, h) = rgb.dimensions();
        encode(rgb.as_raw(), w, h, ExtendedColorType::Rgb8).map_err(image_encode_err)
    } else {
        let rgb = img.to_rgb8();
        let (w, h) = rgb.dimensions();
        encode(rgb.as_raw(), w, h, ExtendedColorType::Rgb8).map_err(image_encode_err)
    }
}

fn flatten_alpha_on_white(img: &DynamicImage) -> RgbImage {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut out = RgbImage::new(w, h);
    for (dst, src) in out.pixels_mut().zip(rgba.pixels()) {
        let [r, g, b, a] = src.0;
        if a == 255 {
            *dst = Rgb([r, g, b]);
        } else if a == 0 {
            *dst = Rgb([255, 255, 255]);
        } else {
            let alpha = u16::from(a);
            let inv = 255 - alpha;
            let blend = |c: u8| ((u16::from(c) * alpha + 255 * inv + 127) / 255) as u8;
            *dst = Rgb([blend(r), blend(g), blend(b)]);
        }
    }
    out
}

fn image_encode_err(err: image::ImageError) -> ConversionError {
    ConversionError::InvalidInput(format!("failed to encode rendered PDF page: {err}"))
}

fn natural_cmp_paths(a: &Path, b: &Path) -> std::cmp::Ordering {
    let name_a = a
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let name_b = b
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    natural_cmp_str(&name_a, &name_b).then_with(|| a.as_os_str().cmp(b.as_os_str()))
}

fn natural_cmp_str(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ia = 0usize;
    let mut ib = 0usize;
    let ba = a.as_bytes();
    let bb = b.as_bytes();

    while ia < ba.len() && ib < bb.len() {
        if ba[ia].is_ascii_digit() && bb[ib].is_ascii_digit() {
            let start_a = ia;
            while ia < ba.len() && ba[ia].is_ascii_digit() {
                ia += 1;
            }
            let start_b = ib;
            while ib < bb.len() && bb[ib].is_ascii_digit() {
                ib += 1;
            }
            let ord = compare_digit_runs(&a[start_a..ia], &b[start_b..ib]);
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        } else {
            let ca = a[ia..].chars().next().unwrap();
            let cb = b[ib..].chars().next().unwrap();
            let ord = ca
                .to_ascii_lowercase()
                .cmp(&cb.to_ascii_lowercase())
                .then_with(|| ca.cmp(&cb));
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
            ia += ca.len_utf8();
            ib += cb.len_utf8();
        }
    }

    ba.len().cmp(&bb.len())
}

fn compare_digit_runs(a: &str, b: &str) -> std::cmp::Ordering {
    let ta = a.trim_start_matches('0');
    let tb = b.trim_start_matches('0');
    ta.len()
        .cmp(&tb.len())
        .then_with(|| ta.cmp(tb))
        .then_with(|| a.len().cmp(&b.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_cmp_handles_mixed_padding_and_prefixes() {
        let mut paths = vec![
            PathBuf::from("p-10.png"),
            PathBuf::from("p-2.png"),
            PathBuf::from("p-01.png"),
            PathBuf::from("p-1.png"),
            PathBuf::from("p-100.png"),
        ];
        paths.sort_by(|a, b| natural_cmp_paths(a, b));
        assert_eq!(
            paths,
            vec![
                PathBuf::from("p-1.png"),
                PathBuf::from("p-01.png"),
                PathBuf::from("p-2.png"),
                PathBuf::from("p-10.png"),
                PathBuf::from("p-100.png"),
            ]
        );
    }

    #[test]
    fn libreoffice_uri_handles_unc_and_extended_length_paths() {
        assert_eq!(
            path_to_libreoffice_uri(Path::new(r"\\?\C:\Temp\my profile\job 1")),
            "file:///C:/Temp/my%20profile/job%201"
        );
        assert_eq!(
            path_to_libreoffice_uri(Path::new(r"\\server\share\my profile")),
            "file://server/share/my%20profile"
        );
    }

    #[test]
    fn ffmpeg_progress_kv_filters_only_telemetry_lines() {
        assert!(is_ffmpeg_progress_kv("out_time_us=120000"));
        assert!(is_ffmpeg_progress_kv("progress=continue"));
        assert!(is_ffmpeg_progress_kv("frame=42"));
        assert!(!is_ffmpeg_progress_kv(
            "Invalid data found when processing input"
        ));
    }

    #[test]
    fn ffmpeg_progress_state_computes_real_duration_fraction_and_indeterminate_fallback() {
        let mut state = FfmpegProgressState::default();
        assert_eq!(
            state.feed_line("[info]   Duration: 00:00:10.00, start: 0.000000, bitrate: 1500 kb/s"),
            None
        );
        assert_eq!(state.duration_us, Some(10_000_000));

        assert_eq!(state.feed_line("out_time_us=2500000"), None);
        let f1 = state.feed_line("progress=continue").unwrap();
        assert!((f1 - 0.25).abs() < 1e-4, "expected 0.25, got {f1}");

        // Out-of-order lower timestamp must never regress progress.
        assert_eq!(state.feed_line("out_time_us=2000000"), None);
        let f2 = state.feed_line("progress=continue").unwrap();
        assert!((f2 - 0.25).abs() < 1e-4, "expected monotonic 0.25, got {f2}");

        assert_eq!(state.feed_line("out_time_us=10500000"), None);
        let f3 = state.feed_line("progress=continue").unwrap();
        assert!((f3 - 0.99).abs() < 1e-4, "expected capped 0.99, got {f3}");

        let f_end = state.feed_line("progress=end").unwrap();
        assert!((f_end - 0.99).abs() < 1e-4);

        // Unknown duration produces indeterminate (NaN) instead of fake percentages.
        let mut unknown = FfmpegProgressState::default();
        unknown.feed_line("[info]   Duration: N/A, start: 0.000000");
        unknown.feed_line("out_time_us=500000");
        assert!(unknown.feed_line("progress=continue").unwrap().is_nan());
    }

    #[test]
    fn ffprobe_stream_parser_and_direct_remux_selection_work() {
        let replay = parse_ffprobe_streams(
            "[STREAM]\ncodec_name=av1\ncodec_type=video\nTAG:language=und\n[/STREAM]\n[STREAM]\ncodec_name=aac\ncodec_type=audio\nTAG:language=und\n[/STREAM]\n[STREAM]\ncodec_name=mp3\ncodec_type=audio\nTAG:language=und\n[/STREAM]\n",
        );
        assert_eq!(replay.video_codec.as_deref(), Some("av1"));
        assert_eq!(replay.audio_streams.len(), 2);
        assert_eq!(
            decide_audio_strategy(&replay.audio_streams),
            AudioStrategy::MixAll { count: 2 }
        );

        let dual_lang = parse_ffprobe_streams(
            "[STREAM]\ncodec_name=h264\ncodec_type=video\n[/STREAM]\n[STREAM]\ncodec_name=aac\ncodec_type=audio\nTAG:language=eng\n[/STREAM]\n[STREAM]\ncodec_name=aac\ncodec_type=audio\nTAG:language=tur\n[/STREAM]\n",
        );
        assert_eq!(
            decide_audio_strategy(&dual_lang.audio_streams),
            AudioStrategy::PreserveSeparate
        );

        let quality = QualityPresets::default();

        // Untyped multi-track MP4 -> MKV keeps lossless video copy AND mixes both audio tracks.
        let remux_mkv_mix = try_build_ffmpeg_remux_args(
            Format::Mp4,
            1024,
            Some(&replay),
            AudioStrategy::MixAll { count: 2 },
            Path::new("clip.mp4"),
            Path::new("clip.mkv"),
            Format::Mkv,
            &quality,
        )
        .expect("MP4 -> MKV should use video stream-copy remux");
        assert!(remux_mkv_mix.contains(&OsString::from("-c:v")));
        assert!(remux_mkv_mix.contains(&OsString::from("copy")));
        assert!(remux_mkv_mix.contains(&OsString::from("-filter_complex")));
        assert!(remux_mkv_mix.contains(&OsString::from("[aout]")));
        assert!(remux_mkv_mix.contains(&OsString::from("aac")));

        // Dual-language MP4 -> MKV preserves separate tracks with full copy.
        let remux_mkv_sep = try_build_ffmpeg_remux_args(
            Format::Mp4,
            1024,
            Some(&dual_lang),
            AudioStrategy::PreserveSeparate,
            Path::new("movie.mp4"),
            Path::new("movie.mkv"),
            Format::Mkv,
            &quality,
        )
        .expect("MP4 -> MKV dual-lang should use direct remux");
        assert!(remux_mkv_sep.contains(&OsString::from("0:a?")));
        assert!(!remux_mkv_sep.contains(&OsString::from("-filter_complex")));

        let remux_mov = try_build_ffmpeg_remux_args(
            Format::Mov,
            1024,
            None,
            AudioStrategy::Default,
            Path::new("clip.mov"),
            Path::new("clip.mp4"),
            Format::Mp4,
            &quality,
        )
        .expect("MOV -> MP4 should use direct remux");
        assert!(remux_mov.contains(&OsString::from("+faststart")));

        // WebM -> MP4 must transcode for universal playback, never blind copy.
        assert!(try_build_ffmpeg_remux_args(
            Format::Webm,
            50 * 1024 * 1024,
            None,
            AudioStrategy::Default,
            Path::new("clip.webm"),
            Path::new("clip.mp4"),
            Format::Mp4,
            &quality,
        )
        .is_none());

        // Transcode args (MP3, M4A, AVI) apply amix for untyped multi-track and preserve/default for dual-lang.
        for audio_target in [Format::Mp3, Format::M4a] {
            let mixed = build_ffmpeg_args_with_audio(
                Path::new("clip.mp4"),
                Path::new("clip.out"),
                audio_target,
                &quality,
                AudioStrategy::MixAll { count: 2 },
            );
            assert!(mixed.contains(&OsString::from("-filter_complex")));
            assert!(mixed.contains(&OsString::from("[aout]")));

            let sep = build_ffmpeg_args_with_audio(
                Path::new("movie.mp4"),
                Path::new("movie.out"),
                audio_target,
                &quality,
                AudioStrategy::PreserveSeparate,
            );
            assert!(!sep.contains(&OsString::from("-filter_complex")));
            assert!(sep.contains(&OsString::from("0:a:0")));
        }

        let avi_mixed = build_ffmpeg_args_with_audio(
            Path::new("clip.mp4"),
            Path::new("clip.avi"),
            Format::Avi,
            &quality,
            AudioStrategy::MixAll { count: 2 },
        );
        assert!(avi_mixed.contains(&OsString::from("-filter_complex")));
        assert!(avi_mixed.contains(&OsString::from("0:v:0")));
        assert!(avi_mixed.contains(&OsString::from("[aout]")));

        let avi_sep = build_ffmpeg_args_with_audio(
            Path::new("movie.mp4"),
            Path::new("movie.avi"),
            Format::Avi,
            &quality,
            AudioStrategy::PreserveSeparate,
        );
        assert!(!avi_sep.contains(&OsString::from("-filter_complex")));
        assert!(avi_sep.contains(&OsString::from("0:a?")));
    }

    #[test]
    fn run_cli_process_returns_cancelled_promptly_even_if_descendant_holds_stderr() {
        use std::sync::Mutex;
        use std::time::Instant;

        let args = vec![
            OsString::from("-NoProfile"),
            OsString::from("-NonInteractive"),
            OsString::from("-Command"),
            OsString::from(
                "Start-Process -NoNewWindow -FilePath powershell.exe -ArgumentList '-NoProfile','-NonInteractive','-Command','Start-Sleep -Seconds 2'; [Console]::Error.WriteLine('progress=continue'); Start-Sleep -Seconds 30",
            ),
        ];

        let cancel = AtomicBool::new(false);
        let cancelled_at: Mutex<Option<Instant>> = Mutex::new(None);
        let res = run_cli_process(
            EngineId::Ffmpeg,
            Path::new("powershell.exe"),
            &args,
            &cancel,
            &|ev| {
                if matches!(ev, RouterEvent::ConversionProgress(_)) {
                    let mut guard = cancelled_at.lock().unwrap();
                    if guard.is_none() {
                        *guard = Some(Instant::now());
                        cancel.store(true, Ordering::Relaxed);
                    }
                }
            },
        );

        assert!(matches!(res, Err(ConversionError::Cancelled)));
        let triggered = cancelled_at
            .lock()
            .unwrap()
            .expect("expected progress event to trigger cancellation");
        assert!(
            triggered.elapsed() < Duration::from_millis(1200),
            "cancellation blocked for {:?}, expected prompt return without waiting on descendant stderr",
            triggered.elapsed()
        );
    }
}
