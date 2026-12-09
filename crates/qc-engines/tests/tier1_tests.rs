use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, Stream};
use qc_core::config::QualityPresets;
use qc_core::converter::{ConversionError, ConversionJob, Converter, EngineId};
use qc_core::format::Format;
use qc_core::output::ConversionOutput;
use qc_engines::{Tier1ArchiveConverter, Tier1DataConverter, Tier1ImageConverter};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;

fn make_job(source: PathBuf, target: Format) -> ConversionJob {
    ConversionJob {
        source,
        target,
        quality: QualityPresets::default(),
        recycle_original: false,
    }
}

fn dir_entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn create_minimal_pdf(path: &Path, text: &str) {
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! {
            "F1" => font_id,
        },
    });
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![72.into(), 720.into()]),
            Operation::new("Tj", vec![Object::string_literal(text)]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Resources" => resources_id,
        "Contents" => content_id,
    });
    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => vec![page_id.into()],
        "Count" => 1,
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).unwrap();
}

#[test]
fn image_jpg_to_png_and_pdf_and_svg_to_png() {
    let conv = Tier1ImageConverter;
    assert_eq!(
        conv.requirement(Format::Jpg, Format::Png),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Png, Format::Jpg),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Png, Format::Pdf),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Svg, Format::Png),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Png, Format::Webp),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Png, Format::Bmp),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Png, Format::Tiff),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Png, Format::Ico),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Png, Format::Gif),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Png, Format::Avif),
        Some(EngineId::Builtin)
    );
    assert_eq!(conv.requirement(Format::Heic, Format::Png), None);
    assert_eq!(conv.requirement(Format::Psd, Format::Png), None);
    assert_eq!(conv.requirement(Format::Pdf, Format::Png), None);
    assert_eq!(conv.requirement(Format::Avif, Format::Png), None);
    assert_eq!(conv.requirement(Format::Jpg, Format::Jpg), None);
    assert_eq!(conv.requirement(Format::Png, Format::Svg), None);

    let tmp = TempDir::new().unwrap();
    let work = tmp.path().join("My Photos & (Şükrü)");
    std::fs::create_dir_all(&work).unwrap();

    // 4x4 RGB JPG
    let jpg_path = work.join("photo.jpg");
    let rgb = image::RgbImage::from_pixel(4, 4, image::Rgb([40, 120, 220]));
    rgb.save_with_format(&jpg_path, image::ImageFormat::Jpeg)
        .unwrap();

    // 4x4 RGBA PNG with ~50% alpha for white-background flattening checks
    let rgba_path = work.join("alpha.png");
    let rgba = image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 100, 50, 128]));
    rgba.save_with_format(&rgba_path, image::ImageFormat::Png)
        .unwrap();

    // Minimal 12x8 SVG
    let svg_path = work.join("icon.svg");
    std::fs::write(
        &svg_path,
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="8"><rect width="12" height="8" fill="#123456"/></svg>"##,
    )
    .unwrap();

    let cancel = AtomicBool::new(false);

    // JPG -> PNG
    let out_png = match conv
        .convert(&make_job(jpg_path.clone(), Format::Png), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let png_bytes = std::fs::read(&out_png).unwrap();
    assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    let decoded_png = image::open(&out_png).unwrap();
    assert_eq!((decoded_png.width(), decoded_png.height()), (4, 4));

    // RGBA PNG -> JPG (alpha flattened onto white, not black!)
    let out_jpg = match conv
        .convert(&make_job(rgba_path.clone(), Format::Jpg), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let jpg_bytes = std::fs::read(&out_jpg).unwrap();
    assert!(jpg_bytes.starts_with(&[0xFF, 0xD8]));
    let decoded_jpg = image::open(&out_jpg).unwrap().to_rgb8();
    assert_eq!(decoded_jpg.dimensions(), (4, 4));
    let px = decoded_jpg.get_pixel(0, 0).0;
    assert!(
        px[0] > 200 && px[1] > 150 && px[2] > 120,
        "expected white-blended pixel, got {px:?}"
    );

    // RGBA PNG -> BMP (alpha flattened onto white)
    let out_bmp = match conv
        .convert(&make_job(rgba_path.clone(), Format::Bmp), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    assert!(std::fs::read(&out_bmp).unwrap().starts_with(b"BM"));
    let decoded_bmp = image::open(&out_bmp).unwrap().to_rgb8();
    assert_eq!(decoded_bmp.dimensions(), (4, 4));
    let bmp_px = decoded_bmp.get_pixel(0, 0).0;
    assert!(
        bmp_px[0] > 200 && bmp_px[1] > 150 && bmp_px[2] > 120,
        "expected white-blended BMP pixel, got {bmp_px:?}"
    );

    // JPG -> PDF
    let out_pdf = match conv
        .convert(&make_job(jpg_path.clone(), Format::Pdf), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let pdf_bytes = std::fs::read(&out_pdf).unwrap();
    assert!(pdf_bytes.starts_with(b"%PDF-"));
    let doc = Document::load(&out_pdf).unwrap();
    assert_eq!(doc.get_pages().len(), 1);

    // SVG -> PNG
    let out_svg_png = match conv
        .convert(&make_job(svg_path, Format::Png), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let decoded_svg = image::open(&out_svg_png).unwrap().to_rgba8();
    assert_eq!(decoded_svg.dimensions(), (12, 8));
    assert_eq!(decoded_svg.get_pixel(6, 4).0, [0x12, 0x34, 0x56, 0xFF]);

    // PNG -> WebP / ICO / AVIF
    for target in [Format::Webp, Format::Ico, Format::Avif] {
        let out = match conv
            .convert(&make_job(rgba_path.clone(), target), &cancel, &|_| {})
            .unwrap()
        {
            ConversionOutput::SingleFile(p) => p,
            other => panic!("expected SingleFile for {target:?}, got {other:?}"),
        };
        assert!(std::fs::metadata(&out).unwrap().len() > 0);
    }
}

#[test]
fn animated_gif_to_png_writes_sibling_subfolder_and_single_frame_writes_file() {
    let conv = Tier1ImageConverter;
    let tmp = TempDir::new().unwrap();

    // 2-frame animated GIF
    let anim_path = tmp.path().join("anim.gif");
    {
        let file = File::create(&anim_path).unwrap();
        let mut enc = image::codecs::gif::GifEncoder::new(file);
        let f1 = image::Frame::new(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([255, 0, 0, 255]),
        ));
        let f2 = image::Frame::new(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([0, 0, 255, 255]),
        ));
        enc.encode_frames([f1, f2]).unwrap();
    }

    let cancel = AtomicBool::new(false);
    let out = conv
        .convert(&make_job(anim_path.clone(), Format::Png), &cancel, &|_| {})
        .unwrap();
    match out {
        ConversionOutput::Directory { dir, files } => {
            assert_eq!(dir.file_name().unwrap(), "anim");
            assert_eq!(files.len(), 2);
            assert_eq!(files[0].file_name().unwrap(), "frame-001.png");
            assert_eq!(files[1].file_name().unwrap(), "frame-002.png");
            let img1 = image::open(&files[0]).unwrap().to_rgba8();
            let img2 = image::open(&files[1]).unwrap().to_rgba8();
            assert_eq!(img1.get_pixel(0, 0).0, [255, 0, 0, 255]);
            assert_eq!(img2.get_pixel(0, 0).0, [0, 0, 255, 255]);
        }
        other => panic!("expected Directory, got {other:?}"),
    }

    // 1-frame GIF
    let single_path = tmp.path().join("single.gif");
    {
        let file = File::create(&single_path).unwrap();
        let mut enc = image::codecs::gif::GifEncoder::new(file);
        let f1 = image::Frame::new(image::RgbaImage::from_pixel(
            4,
            4,
            image::Rgba([0, 255, 0, 255]),
        ));
        enc.encode_frame(f1).unwrap();
    }

    let single_out = conv
        .convert(&make_job(single_path, Format::Png), &cancel, &|_| {})
        .unwrap();
    match single_out {
        ConversionOutput::SingleFile(path) => {
            assert_eq!(path.file_name().unwrap(), "single.png");
            let img = image::open(&path).unwrap().to_rgba8();
            assert_eq!(img.get_pixel(0, 0).0, [0, 255, 0, 255]);
        }
        other => panic!("expected SingleFile, got {other:?}"),
    }

    // 2-page TIFF -> JPG writes sibling subfolder
    let tiff_path = tmp.path().join("pages.tiff");
    {
        let mut file = File::create(&tiff_path).unwrap();
        let mut enc = tiff::encoder::TiffEncoder::new(&mut file).unwrap();
        let red = [255u8, 0, 0].repeat(16);
        let blue = [0u8, 0, 255].repeat(16);
        enc.write_image::<tiff::encoder::colortype::RGB8>(4, 4, &red)
            .unwrap();
        enc.write_image::<tiff::encoder::colortype::RGB8>(4, 4, &blue)
            .unwrap();
    }
    let tiff_out = conv
        .convert(&make_job(tiff_path, Format::Jpg), &cancel, &|_| {})
        .unwrap();
    match tiff_out {
        ConversionOutput::Directory { dir, files } => {
            assert_eq!(dir.file_name().unwrap(), "pages");
            assert_eq!(files.len(), 2);
            assert_eq!(files[0].file_name().unwrap(), "frame-001.jpg");
            assert_eq!(files[1].file_name().unwrap(), "frame-002.jpg");
        }
        other => panic!("expected Directory for 2-page TIFF, got {other:?}"),
    }

    // Cancellation leaves zero temp artifacts
    let cancel_dir = TempDir::new().unwrap();
    let cancel_src = cancel_dir.path().join("anim.gif");
    std::fs::copy(&anim_path, &cancel_src).unwrap();
    let cancelled = AtomicBool::new(true);
    let err = conv
        .convert(&make_job(cancel_src, Format::Png), &cancelled, &|_| {})
        .unwrap_err();
    assert!(matches!(err, ConversionError::Cancelled));
    assert_eq!(dir_entries(cancel_dir.path()), vec!["anim.gif"]);
}

#[test]
fn corrupt_image_returns_typed_error_and_leaves_no_temp_file() {
    let conv = Tier1ImageConverter;
    let tmp = TempDir::new().unwrap();
    let broken = tmp.path().join("broken.jpg");
    std::fs::write(&broken, b"not-a-jpg").unwrap();

    let cancel = AtomicBool::new(false);
    let err = conv
        .convert(&make_job(broken, Format::Png), &cancel, &|_| {})
        .unwrap_err();
    assert!(
        matches!(err, ConversionError::InvalidInput(_)),
        "got {err:?}"
    );
    assert_eq!(dir_entries(tmp.path()), vec!["broken.jpg"]);

    let svg_tmp = TempDir::new().unwrap();
    let broken_svg = svg_tmp.path().join("broken.svg");
    std::fs::write(&broken_svg, b"<svg><unclosed").unwrap();
    let svg_err = conv
        .convert(&make_job(broken_svg, Format::Png), &cancel, &|_| {})
        .unwrap_err();
    assert!(
        matches!(svg_err, ConversionError::InvalidInput(_)),
        "got {svg_err:?}"
    );
    assert_eq!(dir_entries(svg_tmp.path()), vec!["broken.svg"]);

    let data_conv = Tier1DataConverter;
    let pdf_tmp = TempDir::new().unwrap();
    let broken_pdf = pdf_tmp.path().join("broken.pdf");
    std::fs::write(&broken_pdf, b"not-a-pdf").unwrap();
    let pdf_err = data_conv
        .convert(&make_job(broken_pdf, Format::Txt), &cancel, &|_| {})
        .unwrap_err();
    assert!(
        matches!(pdf_err, ConversionError::InvalidInput(_)),
        "got {pdf_err:?}"
    );
    assert_eq!(dir_entries(pdf_tmp.path()), vec!["broken.pdf"]);

    let arch_conv = Tier1ArchiveConverter;
    let gz_tmp = TempDir::new().unwrap();
    let broken_gz = gz_tmp.path().join("broken.gz");
    std::fs::write(&broken_gz, b"not-gzip").unwrap();
    let gz_err = arch_conv
        .convert(&make_job(broken_gz, Format::Zip), &cancel, &|_| {})
        .unwrap_err();
    assert!(
        matches!(gz_err, ConversionError::InvalidInput(_)),
        "got {gz_err:?}"
    );
    assert_eq!(dir_entries(gz_tmp.path()), vec!["broken.gz"]);
}

#[test]
fn data_conversions_md_json_yaml_csv_xml_and_pdf_to_txt() {
    let conv = Tier1DataConverter;
    assert_eq!(
        conv.requirement(Format::Md, Format::Html),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Md, Format::Txt),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Html, Format::Txt),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Html, Format::Md),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Txt, Format::Html),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Txt, Format::Md),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Json, Format::Yaml),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Json, Format::Csv),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Json, Format::Xml),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Pdf, Format::Txt),
        Some(EngineId::Builtin)
    );
    assert_eq!(conv.requirement(Format::Pdf, Format::Png), None);
    assert_eq!(conv.requirement(Format::Docx, Format::Pdf), None);
    assert_eq!(conv.requirement(Format::Md, Format::Md), None);
    assert_eq!(conv.requirement(Format::Json, Format::Txt), None);

    let tmp = TempDir::new().unwrap();
    let cancel = AtomicBool::new(false);

    // MD -> HTML & TXT
    let md_path = tmp.path().join("notes.md");
    std::fs::write(&md_path, "# QuickConvert\n\nFast **local** tool.\n").unwrap();
    let html_out = match conv
        .convert(&make_job(md_path.clone(), Format::Html), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let html_body = std::fs::read_to_string(&html_out).unwrap();
    assert!(html_body.contains("<h1>QuickConvert</h1>"));
    assert!(html_body.contains("<strong>local</strong>"));

    let md_txt_out = match conv
        .convert(&make_job(md_path, Format::Txt), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let md_txt = std::fs::read_to_string(&md_txt_out).unwrap();
    assert!(md_txt.contains("QuickConvert"));
    assert!(md_txt.contains("Fast local tool."));
    assert!(!md_txt.contains("**"));

    // HTML -> TXT and HTML -> MD, plus TXT -> HTML / MD
    let html_txt_out = match conv
        .convert(&make_job(html_out.clone(), Format::Txt), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let html_txt = std::fs::read_to_string(&html_txt_out).unwrap();
    assert!(html_txt.contains("QuickConvert"));
    assert!(html_txt.contains("Fast local tool."));
    assert!(!html_txt.contains("<h1>"));

    let html_md_out = match conv
        .convert(&make_job(html_out, Format::Md), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let html_md = std::fs::read_to_string(&html_md_out).unwrap();
    assert!(html_md.contains("# QuickConvert"));
    assert!(html_md.contains("**local**"));

    let txt_html_out = match conv
        .convert(&make_job(html_txt_out, Format::Html), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    assert!(std::fs::read_to_string(&txt_html_out)
        .unwrap()
        .contains("<p>QuickConvert</p>"));

    // JSON -> YAML / CSV / XML + roundtrip back to JSON
    let json_path = tmp.path().join("people.json");
    std::fs::write(
        &json_path,
        r#"[{"name":"Alice","age":30},{"name":"Bob","age":25}]"#,
    )
    .unwrap();

    let yaml_out = match conv
        .convert(&make_job(json_path.clone(), Format::Yaml), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let yaml_val: serde_json::Value =
        serde_yaml_ng::from_str(&std::fs::read_to_string(&yaml_out).unwrap()).unwrap();
    assert_eq!(yaml_val[0]["name"], "Alice");
    assert_eq!(yaml_val[1]["age"], 25);

    let csv_out = match conv
        .convert(&make_job(json_path.clone(), Format::Csv), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let csv_text = std::fs::read_to_string(&csv_out).unwrap();
    assert!(csv_text.contains("name,age"));
    assert!(csv_text.contains("Alice,30"));
    assert!(csv_text.contains("Bob,25"));

    let xml_out = match conv
        .convert(&make_job(json_path, Format::Xml), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let xml_text = std::fs::read_to_string(&xml_out).unwrap();
    assert!(xml_text.contains("<name>Alice</name>"));
    assert!(xml_text.contains("<age>25</age>"));

    // CSV -> JSON & XML -> JSON
    let csv_json_out = match conv
        .convert(&make_job(csv_out, Format::Json), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let csv_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&csv_json_out).unwrap()).unwrap();
    assert_eq!(csv_json[0]["name"], "Alice");

    let xml_json_out = match conv
        .convert(&make_job(xml_out.clone(), Format::Json), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let xml_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&xml_json_out).unwrap()).unwrap();
    assert!(xml_json.to_string().contains("Alice"));

    // XML -> CSV unwraps wrapper element cleanly
    let xml_csv_out = match conv
        .convert(&make_job(xml_out, Format::Csv), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let xml_csv = std::fs::read_to_string(&xml_csv_out).unwrap();
    assert!(xml_csv.contains("name,age"));
    assert!(xml_csv.contains("Alice,30"));

    // PDF -> TXT
    let pdf_path = tmp.path().join("sample.pdf");
    create_minimal_pdf(&pdf_path, "Hello QuickConvert PDF");
    let pdf_txt_out = match conv
        .convert(&make_job(pdf_path, Format::Txt), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let pdf_txt = std::fs::read_to_string(&pdf_txt_out).unwrap();
    assert!(
        pdf_txt.contains("Hello QuickConvert PDF"),
        "got: {pdf_txt:?}"
    );
}

#[test]
fn archive_roundtrip_and_plain_gz_vs_tar_gz_sniffing() {
    let conv = Tier1ArchiveConverter;
    assert_eq!(
        conv.requirement(Format::Zip, Format::SevenZ),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::SevenZ, Format::Tar),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::Tar, Format::TarGz),
        Some(EngineId::Builtin)
    );
    assert_eq!(
        conv.requirement(Format::TarGz, Format::Zip),
        Some(EngineId::Builtin)
    );
    assert_eq!(conv.requirement(Format::Zip, Format::Zip), None);
    assert_eq!(conv.requirement(Format::Zip, Format::Txt), None);

    let tmp = TempDir::new().unwrap();
    let cancel = AtomicBool::new(false);

    let mut expected: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    expected.insert("hello.txt".into(), b"hello world\n".to_vec());
    expected.insert("sub/nested.bin".into(), vec![0, 1, 2, 127, 255, 42]);
    expected.insert(
        "dosya/şükrü.txt".into(),
        "merhaba dünya".as_bytes().to_vec(),
    );

    // Build initial ZIP
    let zip_path = tmp.path().join("bundle.zip");
    {
        let file = File::create(&zip_path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in &expected {
            writer.start_file(name, opts).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    // ZIP -> 7Z -> TAR -> TAR.GZ -> ZIP
    let sz_path = match conv
        .convert(&make_job(zip_path, Format::SevenZ), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let tar_path = match conv
        .convert(&make_job(sz_path, Format::Tar), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let tgz_path = match conv
        .convert(&make_job(tar_path, Format::TarGz), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    assert!(tgz_path.to_string_lossy().ends_with(".tar.gz"));

    let final_zip = match conv
        .convert(&make_job(tgz_path, Format::Zip), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };

    let mut roundtrip = BTreeMap::new();
    let mut archive = zip::ZipArchive::new(File::open(&final_zip).unwrap()).unwrap();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        if entry.is_dir() {
            continue;
        }
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).unwrap();
        roundtrip.insert(entry.name().unwrap().into_owned(), buf);
    }
    assert_eq!(roundtrip, expected);

    // Plain single-file .gz > 512 bytes (not a tar!) -> ZIP & 7Z
    let log_bytes =
        b"2026-12-09 INFO server started cleanly and handling requests normally\n".repeat(16);
    assert!(log_bytes.len() > 512);
    let plain_gz = tmp.path().join("server.log.gz");
    {
        let file = File::create(&plain_gz).unwrap();
        let mut enc = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        enc.write_all(&log_bytes).unwrap();
        enc.finish().unwrap();
    }

    let gz_zip = match conv
        .convert(&make_job(plain_gz.clone(), Format::Zip), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let mut gz_archive = zip::ZipArchive::new(File::open(&gz_zip).unwrap()).unwrap();
    assert_eq!(gz_archive.len(), 1);
    let mut log_entry = gz_archive.by_index(0).unwrap();
    assert_eq!(log_entry.name().unwrap().as_ref(), "server.log");
    let mut extracted = Vec::new();
    log_entry.read_to_end(&mut extracted).unwrap();
    assert_eq!(extracted, log_bytes);

    let gz_7z = match conv
        .convert(&make_job(plain_gz, Format::SevenZ), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    assert!(std::fs::metadata(&gz_7z).unwrap().len() > 0);

    // Leading `/` and `C:\` prefixes are sanitized safely, while `..` traversal is rejected
    let prefix_zip = tmp.path().join("prefixed.zip");
    {
        let file = File::create(&prefix_zip).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        writer.start_file("/leading/ok.txt", opts).unwrap();
        writer.write_all(b"lead").unwrap();
        writer.start_file(r"C:\win\ok.txt", opts).unwrap();
        writer.write_all(b"win").unwrap();
        writer.finish().unwrap();
    }
    let clean_tar = match conv
        .convert(&make_job(prefix_zip, Format::Tar), &cancel, &|_| {})
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let mut tar_reader = tar::Archive::new(File::open(&clean_tar).unwrap());
    let tar_names: Vec<String> = tar_reader
        .entries()
        .unwrap()
        .map(|e| e.unwrap().path().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(tar_names, vec!["leading/ok.txt", "win/ok.txt"]);

    // Zip-Slip path traversal must be rejected cleanly with zero temp leftovers
    let evil_dir = TempDir::new().unwrap();
    let evil_zip = evil_dir.path().join("evil.zip");
    {
        let file = File::create(&evil_zip).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        writer.start_file("../../etc/passwd", opts).unwrap();
        writer.write_all(b"pwn").unwrap();
        writer.finish().unwrap();
    }
    let err = conv
        .convert(&make_job(evil_zip, Format::Tar), &cancel, &|_| {})
        .unwrap_err();
    assert!(
        matches!(err, ConversionError::InvalidInput(_)),
        "got {err:?}"
    );
    assert_eq!(dir_entries(evil_dir.path()), vec!["evil.zip"]);

    // NTFS ADS (`file.txt:ads`) and nested drive prefixes (`C:/D:/evil.txt`) must be rejected
    for (zip_name, member_name) in [
        ("ads.zip", "file.txt:ads"),
        ("nested_drive.zip", "C:/D:/evil.txt"),
    ] {
        let case_dir = TempDir::new().unwrap();
        let bad_zip = case_dir.path().join(zip_name);
        {
            let file = File::create(&bad_zip).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            writer.start_file(member_name, opts).unwrap();
            writer.write_all(b"x").unwrap();
            writer.finish().unwrap();
        }
        let err = conv
            .convert(&make_job(bad_zip, Format::Tar), &cancel, &|_| {})
            .unwrap_err();
        assert!(
            matches!(err, ConversionError::InvalidInput(_)),
            "expected InvalidInput for {member_name}, got {err:?}"
        );
        assert_eq!(dir_entries(case_dir.path()), vec![zip_name]);
    }
}

#[test]
fn truncated_html_with_unclosed_angle_bracket_terminates_cleanly() {
    let conv = Tier1DataConverter;
    let tmp = TempDir::new().unwrap();
    let cancel = AtomicBool::new(false);

    for (idx, (html, expected_txt)) in [
        ("<div>hello <", "hello <"),
        ("a < b", "a < b"),
        ("<p>a < b</p>", "a < b"),
        ("<", "<"),
    ]
    .into_iter()
    .enumerate()
    {
        let path = tmp.path().join(format!("unclosed_{idx}.html"));
        std::fs::write(&path, html).unwrap();

        let txt_out = match conv
            .convert(&make_job(path.clone(), Format::Txt), &cancel, &|_| {})
            .unwrap()
        {
            ConversionOutput::SingleFile(p) => p,
            other => panic!("expected SingleFile, got {other:?}"),
        };
        assert_eq!(
            std::fs::read_to_string(&txt_out).unwrap().trim(),
            expected_txt
        );

        let md_out = match conv
            .convert(&make_job(path, Format::Md), &cancel, &|_| {})
            .unwrap()
        {
            ConversionOutput::SingleFile(p) => p,
            other => panic!("expected SingleFile, got {other:?}"),
        };
        assert_eq!(
            std::fs::read_to_string(&md_out).unwrap().trim(),
            expected_txt
        );
    }
}

#[test]
fn corrupt_archive_streams_return_invalid_input_and_leave_no_temp_file() {
    let conv = Tier1ArchiveConverter;
    let cancel = AtomicBool::new(false);
    let payload: Vec<u8> = (0..1024).map(|i| (i * 31 % 251) as u8).collect();

    // 1. Truncated TAR mid-entry stream (valid 512-byte header, truncated data)
    let tar_dir = TempDir::new().unwrap();
    let corrupt_tar = tar_dir.path().join("truncated.tar");
    {
        let mut raw = Vec::new();
        let mut builder = tar::Builder::new(&mut raw);
        let mut header = tar::Header::new_gnu();
        header.set_size(payload.len() as u64);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, "data.bin", payload.as_slice())
            .unwrap();
        builder.finish().unwrap();
        drop(builder);
        raw.truncate(512 + 128);
        std::fs::write(&corrupt_tar, raw).unwrap();
    }
    let tar_err = conv
        .convert(&make_job(corrupt_tar, Format::Zip), &cancel, &|_| {})
        .unwrap_err();
    assert!(
        matches!(tar_err, ConversionError::InvalidInput(_)),
        "expected InvalidInput for truncated tar, got {tar_err:?}"
    );
    assert_eq!(dir_entries(tar_dir.path()), vec!["truncated.tar"]);

    // 2. Corrupt 7Z packed LZMA2 entry stream (valid start/end headers, flipped payload bytes)
    let sz_dir = TempDir::new().unwrap();
    let seed_zip = sz_dir.path().join("seed.zip");
    {
        let file = File::create(&seed_zip).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        writer.start_file("data.bin", opts).unwrap();
        writer.write_all(&payload).unwrap();
        writer.finish().unwrap();
    }
    let valid_7z = match conv
        .convert(
            &make_job(seed_zip.clone(), Format::SevenZ),
            &cancel,
            &|_| {},
        )
        .unwrap()
    {
        ConversionOutput::SingleFile(p) => p,
        other => panic!("expected SingleFile, got {other:?}"),
    };
    let mut sz_bytes = std::fs::read(&valid_7z).unwrap();
    for b in &mut sz_bytes[34..46] {
        *b ^= 0xFF;
    }
    let corrupt_7z_dir = TempDir::new().unwrap();
    let corrupt_7z = corrupt_7z_dir.path().join("corrupt.7z");
    std::fs::write(&corrupt_7z, &sz_bytes).unwrap();
    let sz_err = conv
        .convert(&make_job(corrupt_7z, Format::Tar), &cancel, &|_| {})
        .unwrap_err();
    assert!(
        matches!(sz_err, ConversionError::InvalidInput(_)),
        "expected InvalidInput for corrupt 7z stream, got {sz_err:?}"
    );
    assert_eq!(dir_entries(corrupt_7z_dir.path()), vec!["corrupt.7z"]);

    // 3. Corrupt ZIP deflate stream (valid central directory, corrupted deflate payload)
    let mut zip_bytes = std::fs::read(&seed_zip).unwrap();
    for b in &mut zip_bytes[42..54] {
        *b ^= 0xFF;
    }
    let corrupt_zip_dir = TempDir::new().unwrap();
    let corrupt_zip = corrupt_zip_dir.path().join("corrupt.zip");
    std::fs::write(&corrupt_zip, &zip_bytes).unwrap();
    let zip_err = conv
        .convert(&make_job(corrupt_zip, Format::Tar), &cancel, &|_| {})
        .unwrap_err();
    assert!(
        matches!(zip_err, ConversionError::InvalidInput(_)),
        "expected InvalidInput for corrupt zip stream, got {zip_err:?}"
    );
    assert_eq!(dir_entries(corrupt_zip_dir.path()), vec!["corrupt.zip"]);
}
