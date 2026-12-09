//! Tier 3 external CLI engine wrappers (`FFmpeg`, `LibreOffice`, `Poppler pdftoppm`, `ImageMagick`).

use crate::manifest::{EngineDownloadError, EngineManager};
use crate::registry::RouterEvent;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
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
    let mut args = vec![
        OsString::from("-y"),
        OsString::from("-v"),
        OsString::from("error"),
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
        let (preset, x264_crf, vp9_crf, vp9_cpu) = match quality.video_preset {
            VideoPreset::Fast => ("fast", "26", "34", "4"),
            VideoPreset::Balanced => ("medium", "22", "30", "2"),
            VideoPreset::High => ("slow", "18", "24", "1"),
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
        on_event(RouterEvent::ConversionProgress(0.1));

        let output = match engine {
            EngineId::Ffmpeg => self.run_ffmpeg(&exe, job, cancel, on_event)?,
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
        job: &ConversionJob,
        cancel: &AtomicBool,
        on_event: &dyn Fn(RouterEvent),
    ) -> Result<ConversionOutput, ConversionError> {
        let staged = AtomicOutputFile::new_near(&job.source, job.target.extension())?;
        let args = build_ffmpeg_args(&job.source, staged.temp_path(), job.target, &job.quality);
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

    let mut progress_ticks: u32 = 0;
    let mut error_lines: VecDeque<String> = VecDeque::new();

    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            // Detach stderr reader: descendant processes (e.g. soffice.bin) may still hold the pipe.
            drop(rx);
            drop(stderr_handle);
            return Err(ConversionError::Cancelled);
        }

        drain_stderr_lines(engine, &rx, &mut progress_ticks, &mut error_lines, on_event);

        match child.try_wait()? {
            Some(status) => break status,
            None => std::thread::sleep(CANCEL_POLL_INTERVAL),
        }
    };

    if let Some(handle) = stderr_handle {
        let _ = handle.join();
    }
    drain_stderr_lines(engine, &rx, &mut progress_ticks, &mut error_lines, on_event);

    if !status.success() {
        let joined: Vec<String> = error_lines.into_iter().collect();
        let detail = if joined.is_empty() {
            format!("{} exited with status {status}", exe.display())
        } else {
            joined.join("\n")
        };
        return Err(ConversionError::ExternalToolFailed { engine, detail });
    }

    Ok(())
}

fn drain_stderr_lines(
    engine: EngineId,
    rx: &mpsc::Receiver<String>,
    progress_ticks: &mut u32,
    error_lines: &mut VecDeque<String>,
    on_event: &dyn Fn(RouterEvent),
) {
    while let Ok(line) = rx.try_recv() {
        if engine == EngineId::Ffmpeg && is_ffmpeg_progress_kv(&line) {
            if line == "progress=continue" {
                *progress_ticks = progress_ticks.saturating_add(1);
                let frac = 0.15 + 0.75 * (1.0 - 1.0 / (1.0 + *progress_ticks as f32 * 0.15));
                on_event(RouterEvent::ConversionProgress(frac.min(0.92)));
            }
        } else if !line.trim().is_empty() {
            if error_lines.len() >= MAX_STDERR_LINES {
                error_lines.pop_front();
            }
            error_lines.push_back(line);
        }
    }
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
            PngEncoder::new(&mut writer).write_image(buf, w, h, ct)
        })?,
        Format::Jpg => {
            let rgb = flatten_alpha_on_white(img);
            let (w, h) = rgb.dimensions();
            JpegEncoder::new_with_quality(&mut writer, image_quality)
                .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                .map_err(image_encode_err)?;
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
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        encode(rgba.as_raw(), w, h, ExtendedColorType::Rgba8).map_err(image_encode_err)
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
