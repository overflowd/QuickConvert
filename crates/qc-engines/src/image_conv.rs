//! Tier 1 pure-Rust image and SVG converters.

use image::codecs::avif::AvifEncoder;
use image::codecs::bmp::BmpEncoder;
use image::codecs::gif::{GifDecoder, GifEncoder};
use image::codecs::ico::IcoEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType as PngCompression, FilterType as PngFilter, PngEncoder};
use image::codecs::tiff::TiffEncoder as ImageTiffEncoder;
use image::codecs::webp::WebPEncoder;
use image::{
    AnimationDecoder, ColorType, Delay, DynamicImage, ExtendedColorType, Frame, ImageDecoder,
    ImageEncoder, ImageFormat, ImageReader, Rgb, RgbImage, RgbaImage,
};
use lopdf::{dictionary, Document, Object, Stream};
use qc_core::converter::{ConversionError, ConversionJob, Converter, EngineId};
use qc_core::format::Format;
use qc_core::output::{AtomicOutputDir, AtomicOutputFile, ConversionOutput};
use resvg::{tiny_skia, usvg};
use std::fs::File;
use std::io::{BufReader, BufWriter, Cursor, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;

static SVG_FONT_RESOLVER: LazyLock<usvg::FontdbResolver> =
    LazyLock::new(usvg::FontdbResolver::system);

/// Pure-Rust converter supporting raster images, SVG input, and raster-to-PDF output.
#[derive(Debug, Default, Clone, Copy)]
pub struct Tier1ImageConverter;

impl Converter for Tier1ImageConverter {
    fn requirement(&self, src: Format, dst: Format) -> Option<EngineId> {
        if src == dst || dst.is_input_only() {
            return None;
        }
        (is_supported_input(src) && is_supported_output(dst)).then_some(EngineId::Builtin)
    }

    fn convert(
        &self,
        job: &ConversionJob,
        cancel: &AtomicBool,
        on_progress: &dyn Fn(f32),
    ) -> Result<ConversionOutput, ConversionError> {
        check_cancelled(cancel)?;
        let src = Format::from_path(&job.source).ok_or_else(|| {
            ConversionError::InvalidInput(format!(
                "unrecognized image format for {}",
                job.source.display()
            ))
        })?;
        if self.requirement(src, job.target).is_none() {
            return Err(ConversionError::UnsupportedConversion {
                src,
                dst: job.target,
            });
        }

        let bytes = std::fs::read(&job.source)?;
        check_cancelled(cancel)?;
        on_progress(f32::NAN);

        let frames = decode_frames(src, &job.source, &bytes, cancel)?;
        if frames.is_empty() {
            return Err(ConversionError::InvalidInput(
                "image contained zero frames".into(),
            ));
        }

        let quality = job.quality.image_quality.clamp(1, 100);
        if job.target == Format::Pdf {
            return write_pdf_output(job, &frames, cancel, on_progress);
        }

        if frames.len() >= 2 {
            return write_multi_frame_output(job, &frames, quality, cancel, on_progress);
        }

        write_single_frame_output(job, &frames[0], quality, cancel, on_progress)
    }
}

fn is_supported_input(fmt: Format) -> bool {
    matches!(
        fmt,
        Format::Jpg
            | Format::Png
            | Format::Webp
            | Format::Bmp
            | Format::Gif
            | Format::Tiff
            | Format::Ico
            | Format::Svg
    )
}

fn is_supported_output(fmt: Format) -> bool {
    matches!(
        fmt,
        Format::Jpg
            | Format::Png
            | Format::Webp
            | Format::Bmp
            | Format::Gif
            | Format::Tiff
            | Format::Ico
            | Format::Avif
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

fn map_image_format(fmt: Format) -> Option<ImageFormat> {
    match fmt {
        Format::Jpg => Some(ImageFormat::Jpeg),
        Format::Png => Some(ImageFormat::Png),
        Format::Webp => Some(ImageFormat::WebP),
        Format::Bmp => Some(ImageFormat::Bmp),
        Format::Gif => Some(ImageFormat::Gif),
        Format::Tiff => Some(ImageFormat::Tiff),
        Format::Ico => Some(ImageFormat::Ico),
        _ => None,
    }
}

fn decode_frames(
    src: Format,
    source_path: &Path,
    bytes: &[u8],
    cancel: &AtomicBool,
) -> Result<Vec<DynamicImage>, ConversionError> {
    match src {
        Format::Svg => Ok(vec![decode_svg(source_path, bytes)?]),
        Format::Gif => decode_gif_frames(bytes, cancel),
        Format::Tiff => decode_tiff_frames(bytes, cancel),
        _ => Ok(vec![decode_single_raster(src, bytes)?]),
    }
}

fn decode_svg(source_path: &Path, bytes: &[u8]) -> Result<DynamicImage, ConversionError> {
    let opts = usvg::Options {
        resources_dir: source_path.parent().map(Path::to_path_buf),
        ..usvg::Options::default()
    };
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver::default(),
        font: &*SVG_FONT_RESOLVER,
    };
    let tree = usvg::Tree::from_data(bytes, &opts, &resolvers)
        .map_err(|e| ConversionError::InvalidInput(format!("invalid SVG: {e}")))?;
    let size = tree.size().to_int_size();
    let width = size.width();
    let height = size.height();
    let mut pixmap = tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| ConversionError::InvalidInput("SVG has invalid dimensions".into()))?;
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());

    // tiny-skia outputs premultiplied RGBA; convert to straight RGBA8 for encoders.
    let mut straight = pixmap.take();
    for px in straight.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            let alpha = u16::from(a);
            px[0] = ((u16::from(px[0]) * 255 + alpha / 2) / alpha).min(255) as u8;
            px[1] = ((u16::from(px[1]) * 255 + alpha / 2) / alpha).min(255) as u8;
            px[2] = ((u16::from(px[2]) * 255 + alpha / 2) / alpha).min(255) as u8;
        }
    }

    let rgba = RgbaImage::from_raw(width, height, straight)
        .ok_or_else(|| ConversionError::InvalidInput("SVG buffer size mismatch".into()))?;
    Ok(DynamicImage::ImageRgba8(rgba))
}

fn decode_gif_frames(
    bytes: &[u8],
    cancel: &AtomicBool,
) -> Result<Vec<DynamicImage>, ConversionError> {
    let decoder = GifDecoder::new(BufReader::new(Cursor::new(bytes)))
        .map_err(|e| ConversionError::InvalidInput(format!("invalid GIF: {e}")))?;
    let mut frames = Vec::new();
    for frame_res in decoder.into_frames() {
        check_cancelled(cancel)?;
        let frame =
            frame_res.map_err(|e| ConversionError::InvalidInput(format!("invalid GIF: {e}")))?;
        let rgba = frame.into_buffer();
        if rgba.width() == 0 || rgba.height() == 0 {
            return Err(ConversionError::InvalidInput(
                "GIF frame has zero dimensions".into(),
            ));
        }
        frames.push(DynamicImage::ImageRgba8(rgba));
    }
    if frames.is_empty() {
        return Err(ConversionError::InvalidInput(
            "GIF contains no frames".into(),
        ));
    }
    Ok(frames)
}

fn decode_tiff_frames(
    bytes: &[u8],
    cancel: &AtomicBool,
) -> Result<Vec<DynamicImage>, ConversionError> {
    let mut decoder = tiff::decoder::Decoder::new(Cursor::new(bytes))
        .map_err(|e| ConversionError::InvalidInput(format!("invalid TIFF: {e}")))?;

    let mut pages = Vec::new();
    loop {
        check_cancelled(cancel)?;
        let (width, height) = decoder
            .dimensions()
            .map_err(|e| ConversionError::InvalidInput(format!("invalid TIFF: {e}")))?;
        if width == 0 || height == 0 {
            return Err(ConversionError::InvalidInput(
                "TIFF page has zero dimensions".into(),
            ));
        }
        let color = decoder
            .colortype()
            .map_err(|e| ConversionError::InvalidInput(format!("invalid TIFF: {e}")))?;
        let data = decoder
            .read_image()
            .map_err(|e| ConversionError::InvalidInput(format!("invalid TIFF: {e}")))?;
        let img = tiff_result_to_dynamic(width, height, color, data).or_else(|err| {
            if pages.is_empty() && !decoder.more_images() {
                decode_single_raster(Format::Tiff, bytes)
            } else {
                Err(err)
            }
        })?;
        pages.push(img);

        if !decoder.more_images() {
            break;
        }
        decoder
            .next_image()
            .map_err(|e| ConversionError::InvalidInput(format!("invalid TIFF page: {e}")))?;
    }

    Ok(pages)
}

fn tiff_result_to_dynamic(
    width: u32,
    height: u32,
    color: tiff::ColorType,
    data: tiff::decoder::DecodingResult,
) -> Result<DynamicImage, ConversionError> {
    use tiff::decoder::DecodingResult;
    use tiff::ColorType as TC;

    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| ConversionError::InvalidInput("TIFF dimensions overflow".into()))?;

    match (color, data) {
        (TC::Gray(8), DecodingResult::U8(buf)) => image::GrayImage::from_raw(width, height, buf)
            .map(DynamicImage::ImageLuma8)
            .ok_or_else(|| ConversionError::InvalidInput("TIFF L8 buffer mismatch".into())),
        (TC::Gray(16), DecodingResult::U16(buf)) => {
            image::ImageBuffer::<image::Luma<u16>, Vec<u16>>::from_raw(width, height, buf)
                .map(DynamicImage::ImageLuma16)
                .ok_or_else(|| ConversionError::InvalidInput("TIFF L16 buffer mismatch".into()))
        }
        (TC::GrayA(8), DecodingResult::U8(buf)) => {
            image::GrayAlphaImage::from_raw(width, height, buf)
                .map(DynamicImage::ImageLumaA8)
                .ok_or_else(|| ConversionError::InvalidInput("TIFF LA8 buffer mismatch".into()))
        }
        (TC::RGB(8), DecodingResult::U8(buf)) => RgbImage::from_raw(width, height, buf)
            .map(DynamicImage::ImageRgb8)
            .ok_or_else(|| ConversionError::InvalidInput("TIFF RGB8 buffer mismatch".into())),
        (TC::RGB(16), DecodingResult::U16(buf)) => {
            image::ImageBuffer::<Rgb<u16>, Vec<u16>>::from_raw(width, height, buf)
                .map(DynamicImage::ImageRgb16)
                .ok_or_else(|| ConversionError::InvalidInput("TIFF RGB16 buffer mismatch".into()))
        }
        (TC::RGBA(8), DecodingResult::U8(buf)) => RgbaImage::from_raw(width, height, buf)
            .map(DynamicImage::ImageRgba8)
            .ok_or_else(|| ConversionError::InvalidInput("TIFF RGBA8 buffer mismatch".into())),
        (TC::RGBA(16), DecodingResult::U16(buf)) => {
            image::ImageBuffer::<image::Rgba<u16>, Vec<u16>>::from_raw(width, height, buf)
                .map(DynamicImage::ImageRgba16)
                .ok_or_else(|| ConversionError::InvalidInput("TIFF RGBA16 buffer mismatch".into()))
        }
        (TC::CMYK(8), DecodingResult::U8(buf)) if buf.len() == pixels * 4 => {
            let mut rgb = Vec::with_capacity(pixels * 3);
            for cmyk in buf.as_chunks::<4>().0 {
                let kf = 1.0 - f32::from(cmyk[3]) / 255.0;
                rgb.push(((255.0 - f32::from(cmyk[0])) * kf) as u8);
                rgb.push(((255.0 - f32::from(cmyk[1])) * kf) as u8);
                rgb.push(((255.0 - f32::from(cmyk[2])) * kf) as u8);
            }
            RgbImage::from_raw(width, height, rgb)
                .map(DynamicImage::ImageRgb8)
                .ok_or_else(|| ConversionError::InvalidInput("TIFF CMYK buffer mismatch".into()))
        }
        (other, _) => Err(ConversionError::InvalidInput(format!(
            "unsupported TIFF color type: {other:?}"
        ))),
    }
}

fn decode_single_raster(src: Format, bytes: &[u8]) -> Result<DynamicImage, ConversionError> {
    if let Some(hint) = map_image_format(src) {
        if let Ok(img) = decode_with_format(bytes, hint) {
            return validate_dimensions(img);
        }
    }

    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| ConversionError::InvalidInput(format!("invalid image: {e}")))?;
    let Some(guessed) = reader.format() else {
        return Err(ConversionError::InvalidInput(
            "unrecognized or corrupt image stream".into(),
        ));
    };
    let img = decode_with_format(bytes, guessed)
        .map_err(|e| ConversionError::InvalidInput(format!("corrupt image: {e}")))?;
    validate_dimensions(img)
}

fn decode_with_format(bytes: &[u8], fmt: ImageFormat) -> image::ImageResult<DynamicImage> {
    let mut decoder = ImageReader::with_format(Cursor::new(bytes), fmt).into_decoder()?;
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder)?;
    if let Some(orient) = orientation {
        img.apply_orientation(orient);
    }
    Ok(img)
}

fn validate_dimensions(img: DynamicImage) -> Result<DynamicImage, ConversionError> {
    if img.width() == 0 || img.height() == 0 {
        Err(ConversionError::InvalidInput(
            "image has zero dimensions".into(),
        ))
    } else {
        Ok(img)
    }
}

fn has_alpha(color: ColorType) -> bool {
    matches!(
        color,
        ColorType::La8
            | ColorType::Rgba8
            | ColorType::La16
            | ColorType::Rgba16
            | ColorType::Rgba32F
    )
}

fn flatten_alpha_on_white(img: &DynamicImage) -> RgbImage {
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut out = RgbImage::new(width, height);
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

fn encode_image_to_file(
    img: &DynamicImage,
    target: Format,
    quality: u8,
    dest_path: &Path,
) -> Result<(), ConversionError> {
    let file = File::create(dest_path)?;
    let mut writer = BufWriter::new(file);

    match target {
        Format::Jpg => {
            if !has_alpha(img.color()) {
                if let Some(rgb) = img.as_rgb8() {
                    let (w, h) = rgb.dimensions();
                    JpegEncoder::new_with_quality(&mut writer, quality)
                        .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                        .map_err(encode_err)?;
                } else {
                    let rgb = img.to_rgb8();
                    let (w, h) = rgb.dimensions();
                    JpegEncoder::new_with_quality(&mut writer, quality)
                        .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                        .map_err(encode_err)?;
                }
            } else {
                let rgb = flatten_alpha_on_white(img);
                let (w, h) = rgb.dimensions();
                JpegEncoder::new_with_quality(&mut writer, quality)
                    .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                    .map_err(encode_err)?;
            }
        }
        Format::Bmp => {
            if !has_alpha(img.color()) {
                if let Some(rgb) = img.as_rgb8() {
                    let (w, h) = rgb.dimensions();
                    BmpEncoder::new(&mut writer)
                        .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                        .map_err(encode_err)?;
                } else {
                    let rgb = img.to_rgb8();
                    let (w, h) = rgb.dimensions();
                    BmpEncoder::new(&mut writer)
                        .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                        .map_err(encode_err)?;
                }
            } else {
                let rgb = flatten_alpha_on_white(img);
                let (w, h) = rgb.dimensions();
                BmpEncoder::new(&mut writer)
                    .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                    .map_err(encode_err)?;
            }
        }
        Format::Png => write_rgb_or_rgba(img, |buf, w, h, ct| {
            PngEncoder::new_with_quality(&mut writer, PngCompression::Fast, PngFilter::Sub)
                .write_image(buf, w, h, ct)
        })?,
        Format::Webp => write_rgb_or_rgba(img, |buf, w, h, ct| {
            WebPEncoder::new_lossless(&mut writer).write_image(buf, w, h, ct)
        })?,
        Format::Gif => {
            let rgba = img.to_rgba8();
            let mut enc = GifEncoder::new(&mut writer);
            enc.encode_frame(Frame::new(rgba)).map_err(encode_err)?;
        }
        Format::Tiff => {
            drop(writer);
            let mut seek_file = File::create(dest_path)?;
            write_rgb_or_rgba(img, |buf, w, h, ct| {
                ImageTiffEncoder::new(&mut seek_file).write_image(buf, w, h, ct)
            })?;
            seek_file.flush()?;
            return Ok(());
        }
        Format::Ico => {
            let scaled = if img.width() > 256 || img.height() > 256 {
                img.resize(256, 256, image::imageops::FilterType::Lanczos3)
            } else {
                img.clone()
            };
            let rgba = scaled.to_rgba8();
            let (w, h) = rgba.dimensions();
            IcoEncoder::new(&mut writer)
                .write_image(rgba.as_raw(), w, h, ExtendedColorType::Rgba8)
                .map_err(encode_err)?;
        }
        Format::Avif => write_rgb_or_rgba(img, |buf, w, h, ct| {
            AvifEncoder::new_with_speed_quality(&mut writer, 8, quality).write_image(buf, w, h, ct)
        })?,
        other => {
            return Err(ConversionError::UnsupportedConversion {
                src: Format::Png,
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
    if has_alpha(img.color()) {
        if let Some(rgba) = img.as_rgba8() {
            let (w, h) = rgba.dimensions();
            encode(rgba.as_raw(), w, h, ExtendedColorType::Rgba8).map_err(encode_err)
        } else {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            encode(rgba.as_raw(), w, h, ExtendedColorType::Rgba8).map_err(encode_err)
        }
    } else if let Some(rgb) = img.as_rgb8() {
        let (w, h) = rgb.dimensions();
        encode(rgb.as_raw(), w, h, ExtendedColorType::Rgb8).map_err(encode_err)
    } else {
        let rgb = img.to_rgb8();
        let (w, h) = rgb.dimensions();
        encode(rgb.as_raw(), w, h, ExtendedColorType::Rgb8).map_err(encode_err)
    }
}

fn encode_err(err: image::ImageError) -> ConversionError {
    ConversionError::InvalidInput(format!("failed to encode image: {err}"))
}

fn write_single_frame_output(
    job: &ConversionJob,
    img: &DynamicImage,
    quality: u8,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<ConversionOutput, ConversionError> {
    check_cancelled(cancel)?;
    let staged = AtomicOutputFile::new_near(&job.source, job.target.extension())?;
    encode_image_to_file(img, job.target, quality, staged.temp_path())?;
    check_cancelled(cancel)?;
    let path = staged.commit()?;
    on_progress(1.0);
    Ok(ConversionOutput::SingleFile(path))
}

fn write_multi_frame_output(
    job: &ConversionJob,
    frames: &[DynamicImage],
    quality: u8,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<ConversionOutput, ConversionError> {
    if job.target == Format::Gif {
        let staged = AtomicOutputFile::new_near(&job.source, "gif")?;
        {
            let file = File::create(staged.temp_path())?;
            let mut enc = GifEncoder::new(BufWriter::new(file));
            let delay = Delay::from_numer_denom_ms(100, 1);
            for (idx, img) in frames.iter().enumerate() {
                check_cancelled(cancel)?;
                let frame = Frame::from_parts(img.to_rgba8(), 0, 0, delay);
                enc.encode_frame(frame).map_err(encode_err)?;
                on_progress(0.1 + 0.85 * ((idx + 1) as f32 / frames.len() as f32));
            }
        }
        check_cancelled(cancel)?;
        let path = staged.commit()?;
        on_progress(1.0);
        return Ok(ConversionOutput::SingleFile(path));
    }

    if job.target == Format::Tiff {
        let staged = AtomicOutputFile::new_near(&job.source, "tiff")?;
        {
            let mut file = File::create(staged.temp_path())?;
            let mut enc = tiff::encoder::TiffEncoder::new(&mut file)
                .map_err(|e| ConversionError::InvalidInput(format!("TIFF encoder error: {e}")))?;
            for (idx, img) in frames.iter().enumerate() {
                check_cancelled(cancel)?;
                if has_alpha(img.color()) {
                    let rgba = img.to_rgba8();
                    let (w, h) = rgba.dimensions();
                    enc.write_image::<tiff::encoder::colortype::RGBA8>(w, h, rgba.as_raw())
                        .map_err(|e| {
                            ConversionError::InvalidInput(format!("TIFF encode error: {e}"))
                        })?;
                } else {
                    let rgb = img.to_rgb8();
                    let (w, h) = rgb.dimensions();
                    enc.write_image::<tiff::encoder::colortype::RGB8>(w, h, rgb.as_raw())
                        .map_err(|e| {
                            ConversionError::InvalidInput(format!("TIFF encode error: {e}"))
                        })?;
                }
                on_progress(0.1 + 0.85 * ((idx + 1) as f32 / frames.len() as f32));
            }
            file.flush()?;
        }
        check_cancelled(cancel)?;
        let path = staged.commit()?;
        on_progress(1.0);
        return Ok(ConversionOutput::SingleFile(path));
    }

    let staged_dir = AtomicOutputDir::new_near(&job.source)?;
    let ext = job.target.extension();
    let mut filenames = Vec::with_capacity(frames.len());

    for (idx, img) in frames.iter().enumerate() {
        check_cancelled(cancel)?;
        let filename = format!("frame-{:03}.{ext}", idx + 1);
        let out_path = staged_dir.dir_path().join(&filename);
        encode_image_to_file(img, job.target, quality, &out_path)?;
        filenames.push(filename);
        on_progress(0.1 + 0.85 * ((idx + 1) as f32 / frames.len() as f32));
    }

    check_cancelled(cancel)?;
    let dir = staged_dir.commit()?;
    let files = filenames.into_iter().map(|name| dir.join(name)).collect();
    on_progress(1.0);
    Ok(ConversionOutput::Directory { dir, files })
}

fn write_pdf_output(
    job: &ConversionJob,
    frames: &[DynamicImage],
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<ConversionOutput, ConversionError> {
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let mut page_ids = Vec::with_capacity(frames.len());

    for (idx, img) in frames.iter().enumerate() {
        check_cancelled(cancel)?;
        let (w, h, rgb_bytes, alpha_bytes, needs_smask) = if !has_alpha(img.color()) {
            let rgb = img.to_rgb8();
            let (w, h) = rgb.dimensions();
            (w, h, rgb.into_raw(), Vec::new(), false)
        } else {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let pixel_count = (w as usize) * (h as usize);
            let mut rgb_bytes = Vec::with_capacity(pixel_count * 3);
            let mut alpha_bytes = Vec::with_capacity(pixel_count);
            let mut needs_smask = false;

            for px in rgba.pixels() {
                rgb_bytes.push(px[0]);
                rgb_bytes.push(px[1]);
                rgb_bytes.push(px[2]);
                alpha_bytes.push(px[3]);
                if px[3] < 255 {
                    needs_smask = true;
                }
            }
            (w, h, rgb_bytes, alpha_bytes, needs_smask)
        };

        let mut img_dict = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => i64::from(w),
            "Height" => i64::from(h),
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8_i64,
        };
        if needs_smask {
            let mut smask = Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Image",
                    "Width" => i64::from(w),
                    "Height" => i64::from(h),
                    "ColorSpace" => "DeviceGray",
                    "BitsPerComponent" => 8_i64,
                },
                alpha_bytes,
            );
            let _ = smask.compress();
            let smask_id = doc.add_object(smask);
            img_dict.set("SMask", smask_id);
        }

        let mut img_stream = Stream::new(img_dict, rgb_bytes);
        let _ = img_stream.compress();
        let img_id = doc.add_object(img_stream);

        let w_pt = (w as f32 * 72.0 / 96.0).max(1.0);
        let h_pt = (h as f32 * 72.0 / 96.0).max(1.0);
        let content_bytes = format!("q {w_pt:.3} 0 0 {h_pt:.3} 0 0 cm /Im1 Do Q\n").into_bytes();
        let mut content_stream = Stream::new(dictionary! {}, content_bytes);
        let _ = content_stream.compress();
        let content_id = doc.add_object(content_stream);

        let resources_id = doc.add_object(dictionary! {
            "XObject" => dictionary! {
                "Im1" => img_id,
            },
        });
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![
                0.into(),
                0.into(),
                Object::Real(f64::from(w_pt)),
                Object::Real(f64::from(h_pt)),
            ],
            "Resources" => resources_id,
            "Contents" => content_id,
        });
        page_ids.push(Object::Reference(page_id));
        on_progress(0.1 + 0.8 * ((idx + 1) as f32 / frames.len() as f32));
    }

    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => page_ids,
        "Count" => i64::try_from(frames.len()).unwrap_or(i64::MAX),
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    check_cancelled(cancel)?;
    let staged = AtomicOutputFile::new_near(&job.source, "pdf")?;
    {
        let file = File::create(staged.temp_path())?;
        let mut writer = BufWriter::new(file);
        doc.save_to(&mut writer)?;
        writer.flush()?;
    }
    check_cancelled(cancel)?;
    let path = staged.commit()?;
    on_progress(1.0);
    Ok(ConversionOutput::SingleFile(path))
}
