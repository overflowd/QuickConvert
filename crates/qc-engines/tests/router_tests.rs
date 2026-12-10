use image::{ImageFormat, ImageReader, Rgb, RgbImage};
use qc_core::config::{AppConfig, QualityPresets, VideoPreset};
use qc_core::converter::{ConversionError, ConversionJob, EngineId};
use qc_core::format::{valid_targets, Format};
use qc_core::output::ConversionOutput;
use qc_engines::{
    build_ffmpeg_args, build_imagemagick_args, build_libreoffice_args, build_pdf_renderer_args,
    finalize_pdf_rendered_pages, EngineManager, EngineRouter, InstalledOffice, RouterEvent,
    CREATE_NO_WINDOW,
};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn make_test_png(path: &Path, color: [u8; 3]) {
    let mut img = RgbImage::new(4, 4);
    for px in img.pixels_mut() {
        *px = Rgb(color);
    }
    img.save_with_format(path, ImageFormat::Png).unwrap();
}

fn read_rgb_pixel(path: &Path) -> [u8; 3] {
    let img = ImageReader::open(path)
        .unwrap()
        .with_guessed_format()
        .unwrap()
        .decode()
        .unwrap()
        .to_rgb8();
    img.get_pixel(0, 0).0
}

fn build_zip_with_entry(entry_name: &str, payload: &[u8]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer.start_file(entry_name, opts).unwrap();
        writer.write_all(payload).unwrap();
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

#[test]
fn router_prefers_tier1_then_tier2_when_enabled_then_tier3() {
    let temp = TempDir::new().unwrap();
    let manager = Arc::new(EngineManager::new(
        temp.path().join("engines"),
        "http://127.0.0.1:9/unused.json".into(),
    ));

    let office_word_enabled = EngineRouter::with_installed_office(
        true,
        InstalledOffice {
            word: true,
            excel: false,
            powerpoint: false,
        },
        Arc::clone(&manager),
    );
    assert_eq!(
        office_word_enabled
            .required_engine(Format::Jpg, Format::Png)
            .unwrap(),
        EngineId::Builtin
    );
    assert_eq!(
        office_word_enabled
            .required_engine(Format::Docx, Format::Pdf)
            .unwrap(),
        EngineId::MsOffice
    );
    assert_eq!(
        office_word_enabled
            .required_engine(Format::Doc, Format::Docx)
            .unwrap(),
        EngineId::MsOffice
    );
    assert_eq!(
        office_word_enabled
            .required_engine(Format::Docx, Format::Doc)
            .unwrap(),
        EngineId::MsOffice
    );
    assert_eq!(
        office_word_enabled
            .required_engine(Format::Xlsx, Format::Pdf)
            .unwrap(),
        EngineId::LibreOffice
    );
    assert_eq!(
        office_word_enabled
            .required_engine(Format::Pptx, Format::Pdf)
            .unwrap(),
        EngineId::LibreOffice
    );

    let office_disabled = EngineRouter::with_installed_office(
        false,
        InstalledOffice {
            word: true,
            excel: true,
            powerpoint: true,
        },
        Arc::clone(&manager),
    );
    assert_eq!(
        office_disabled
            .required_engine(Format::Docx, Format::Pdf)
            .unwrap(),
        EngineId::LibreOffice
    );
    assert_eq!(
        office_disabled
            .required_engine(Format::Docx, Format::Doc)
            .unwrap(),
        EngineId::LibreOffice
    );

    let no_office =
        EngineRouter::with_installed_office(true, InstalledOffice::default(), Arc::clone(&manager));
    assert_eq!(
        no_office
            .required_engine(Format::Docx, Format::Pdf)
            .unwrap(),
        EngineId::LibreOffice
    );
    assert_eq!(
        no_office
            .required_engine(Format::Docx, Format::Doc)
            .unwrap(),
        EngineId::LibreOffice
    );
    assert_eq!(
        no_office.required_engine(Format::Mp4, Format::Mp3).unwrap(),
        EngineId::Ffmpeg
    );
    assert_eq!(
        no_office
            .required_engine(Format::Mp4, Format::Webm)
            .unwrap(),
        EngineId::Ffmpeg
    );
    assert_eq!(
        no_office.required_engine(Format::Mp4, Format::Gif).unwrap(),
        EngineId::Ffmpeg
    );
    assert_eq!(
        no_office.required_engine(Format::Mp3, Format::Wav).unwrap(),
        EngineId::Ffmpeg
    );
    assert_eq!(
        no_office.required_engine(Format::Pdf, Format::Png).unwrap(),
        EngineId::PdfRenderer
    );
    assert_eq!(
        no_office.required_engine(Format::Pdf, Format::Txt).unwrap(),
        EngineId::Builtin
    );
    assert_eq!(
        no_office
            .required_engine(Format::Heic, Format::Jpg)
            .unwrap(),
        EngineId::ImageMagick
    );
    assert_eq!(
        no_office.required_engine(Format::Psd, Format::Png).unwrap(),
        EngineId::ImageMagick
    );
    assert_eq!(
        no_office
            .required_engine(Format::Avif, Format::Png)
            .unwrap(),
        EngineId::ImageMagick
    );

    for (src, dst) in [
        (Format::Jpg, Format::Jpg),
        (Format::Mp3, Format::Mp4),
        (Format::Png, Format::Heic),
        (Format::Xlsx, Format::Doc),
        (Format::Pdf, Format::Docx),
    ] {
        assert!(matches!(
            office_word_enabled.required_engine(src, dst),
            Err(ConversionError::UnsupportedConversion { src: s, dst: d }) if s == src && d == dst
        ));
    }

    // Every pair in the shared format matrix must resolve to a valid engine.
    for &src in Format::all() {
        for dst in valid_targets(src) {
            assert!(
                no_office.required_engine(src, dst).is_ok(),
                "expected router to support {src:?} -> {dst:?}"
            );
        }
    }
}

#[test]
fn cli_args_preserve_unicode_and_spaces_and_isolate_libreoffice_profile() {
    assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);

    let unicode_src = Path::new(r"C:\Users\Şükrü\My Clips & (2026)\clip #1.mp4");
    let unicode_dst = Path::new(r"C:\Users\Şükrü\My Clips & (2026)\.qc-tmp-10-0.mp3");
    let quality = QualityPresets {
        image_quality: 85,
        video_preset: VideoPreset::High,
        audio_bitrate_kbps: 320,
    };

    let ff_audio_args = build_ffmpeg_args(unicode_src, unicode_dst, Format::Mp3, &quality);
    assert!(ff_audio_args.contains(&OsString::from("-y")));
    assert!(
        (ff_audio_args.contains(&OsString::from("-progress"))
            && ff_audio_args.contains(&OsString::from("pipe:2"))
            && ff_audio_args.contains(&OsString::from("-nostats")))
            || (ff_audio_args.contains(&OsString::from("-v"))
                && ff_audio_args.contains(&OsString::from("error")))
    );
    assert!(ff_audio_args.contains(&OsString::from(unicode_src.as_os_str())));
    assert!(ff_audio_args.contains(&OsString::from(unicode_dst.as_os_str())));
    assert!(ff_audio_args.contains(&OsString::from("-b:a")));
    assert!(ff_audio_args.contains(&OsString::from("320k")));

    let video_dst = Path::new(r"C:\Users\Şükrü\My Clips & (2026)\.qc-tmp-10-1.mp4");
    for (preset, expected_name) in [
        (VideoPreset::Fast, "veryfast"),
        (VideoPreset::Balanced, "fast"),
        (VideoPreset::High, "medium"),
    ] {
        let q = QualityPresets {
            video_preset: preset,
            ..quality
        };
        let args = build_ffmpeg_args(unicode_src, video_dst, Format::Mp4, &q);
        let pos = args
            .iter()
            .position(|a| a == "-preset")
            .expect("missing -preset flag");
        assert_eq!(args[pos + 1], OsString::from(expected_name));
        assert!(args.contains(&OsString::from("-crf")));
    }

    let webm_dst = Path::new(r"C:\Users\Şükrü\My Clips & (2026)\.qc-tmp-10-1.webm");
    let webm_args = build_ffmpeg_args(unicode_src, webm_dst, Format::Webm, &quality);
    assert!(webm_args.contains(&OsString::from("-row-mt")));
    assert!(webm_args.contains(&OsString::from("1")));

    let doc_src = Path::new(r"C:\Users\Şükrü\My Docs & (2026)\report #1.docx");
    let out_dir = Path::new(r"C:\Temp\qc out dir");
    let profile_dir = Path::new(r"C:\Temp\lo profile\job 1");
    let lo_args = build_libreoffice_args(doc_src, out_dir, profile_dir, Format::Pdf);
    assert!(lo_args.contains(&OsString::from("--headless")));
    assert!(lo_args.contains(&OsString::from("--nologo")));
    assert!(lo_args.contains(&OsString::from("--nodefault")));
    assert!(lo_args.contains(&OsString::from("--norestore")));
    assert!(lo_args.contains(&OsString::from("--convert-to")));
    assert!(lo_args.contains(&OsString::from("pdf")));
    assert!(lo_args.contains(&OsString::from("--outdir")));
    assert!(lo_args.contains(&OsString::from(out_dir.as_os_str())));
    assert!(lo_args.contains(&OsString::from(doc_src.as_os_str())));

    let user_install = lo_args
        .iter()
        .find_map(|a| {
            a.to_str()
                .filter(|s| s.starts_with("-env:UserInstallation="))
        })
        .expect("missing -env:UserInstallation URI");
    assert!(user_install.starts_with("-env:UserInstallation=file:///"));
    assert!(!user_install.contains('\\'));
    assert!(!user_install.contains(' '));
    assert!(user_install.contains("lo%20profile/job%201"));

    let pdf_src = Path::new(r"C:\Users\Şükrü\My Docs & (2026)\slides #1.pdf");
    let pdf_prefix = Path::new(r"C:\Temp\render out\page");
    let pdf_png_args = build_pdf_renderer_args(pdf_src, pdf_prefix, Format::Png);
    assert!(pdf_png_args.contains(&OsString::from("-png")));
    assert!(pdf_png_args.contains(&OsString::from("-r")));
    assert!(pdf_png_args.contains(&OsString::from("150")));
    assert!(pdf_png_args.contains(&OsString::from(pdf_src.as_os_str())));
    assert!(pdf_png_args.contains(&OsString::from(pdf_prefix.as_os_str())));

    let pdf_jpg_args = build_pdf_renderer_args(pdf_src, pdf_prefix, Format::Jpg);
    assert!(pdf_jpg_args.contains(&OsString::from("-jpeg")));

    let pdf_webp_args = build_pdf_renderer_args(pdf_src, pdf_prefix, Format::Webp);
    assert!(pdf_webp_args.contains(&OsString::from("-png")));

    let magick_src = Path::new(r"C:\Users\Şükrü\My Pics & (2026)\photo #1.heic");
    let magick_dst = Path::new(r"C:\Users\Şükrü\My Pics & (2026)\.qc-tmp-10-2.jpg");
    let magick_args = build_imagemagick_args(magick_src, magick_dst, &quality);
    assert_eq!(
        magick_args,
        vec![
            OsString::from(magick_src.as_os_str()),
            OsString::from("-quality"),
            OsString::from("85"),
            OsString::from(magick_dst.as_os_str()),
        ]
    );
}

#[test]
fn pdf_render_normalizer_outputs_single_file_for_one_page_and_subfolder_for_many() {
    let dir = TempDir::new().unwrap();

    // 1 page -> SingleFile("<stem>.png")
    let single_pdf = dir.path().join("invoice.pdf");
    std::fs::write(&single_pdf, b"%PDF-1.4").unwrap();
    let render_single = dir.path().join("render-single");
    std::fs::create_dir(&render_single).unwrap();
    let p1_only = render_single.join("page-1.png");
    make_test_png(&p1_only, [10, 20, 30]);

    let out_single =
        finalize_pdf_rendered_pages(&single_pdf, std::slice::from_ref(&p1_only), Format::Png, 90)
            .unwrap();
    match out_single {
        ConversionOutput::SingleFile(path) => {
            assert_eq!(path, dir.path().join("invoice.png"));
            assert_eq!(read_rgb_pixel(&path), [10, 20, 30]);
        }
        other => panic!("expected SingleFile, got {other:?}"),
    }

    // Collision check on 1-page output -> invoice (1).png
    let out_collision =
        finalize_pdf_rendered_pages(&single_pdf, &[p1_only], Format::Png, 90).unwrap();
    assert_eq!(
        out_collision,
        ConversionOutput::SingleFile(dir.path().join("invoice (1).png"))
    );

    // 3 unsorted pages -> Directory <stem>\ with page-001.png, page-002.png, page-003.png in natural order
    let multi_pdf = dir.path().join("manual.pdf");
    std::fs::write(&multi_pdf, b"%PDF-1.4").unwrap();
    let render_multi = dir.path().join("render-multi");
    std::fs::create_dir(&render_multi).unwrap();
    let p1 = render_multi.join("p-1.png");
    let p2 = render_multi.join("p-2.png");
    let p10 = render_multi.join("p-10.png");
    make_test_png(&p1, [200, 10, 10]);
    make_test_png(&p2, [10, 200, 10]);
    make_test_png(&p10, [10, 10, 200]);

    let out_multi = finalize_pdf_rendered_pages(
        &multi_pdf,
        &[p10.clone(), p2.clone(), p1.clone()],
        Format::Png,
        90,
    )
    .unwrap();
    match out_multi {
        ConversionOutput::Directory {
            dir: out_dir,
            files,
        } => {
            assert_eq!(out_dir, dir.path().join("manual"));
            assert_eq!(
                files,
                vec![
                    out_dir.join("page-001.png"),
                    out_dir.join("page-002.png"),
                    out_dir.join("page-003.png"),
                ]
            );
            assert_eq!(read_rgb_pixel(&files[0]), [200, 10, 10]);
            assert_eq!(read_rgb_pixel(&files[1]), [10, 200, 10]);
            assert_eq!(read_rgb_pixel(&files[2]), [10, 10, 200]);
        }
        other => panic!("expected Directory, got {other:?}"),
    }

    // 2 rendered PNGs with target == Format::Webp -> valid WebP files page-001.webp, page-002.webp
    let webp_pdf = dir.path().join("brochure.pdf");
    std::fs::write(&webp_pdf, b"%PDF-1.4").unwrap();
    let out_webp = finalize_pdf_rendered_pages(&webp_pdf, &[p2, p1], Format::Webp, 90).unwrap();
    match out_webp {
        ConversionOutput::Directory {
            dir: out_dir,
            files,
        } => {
            assert_eq!(out_dir, dir.path().join("brochure"));
            assert_eq!(
                files,
                vec![out_dir.join("page-001.webp"), out_dir.join("page-002.webp"),]
            );
            for (file, expected_rgb) in files.iter().zip([[200, 10, 10], [10, 200, 10]]) {
                let bytes = std::fs::read(file).unwrap();
                assert_eq!(&bytes[0..4], b"RIFF");
                assert_eq!(&bytes[8..12], b"WEBP");
                assert_eq!(read_rgb_pixel(file), expected_rgb);
            }
        }
        other => panic!("expected Directory, got {other:?}"),
    }
}

#[test]
fn router_convert_runs_tier1_and_emits_tier3_download_events() {
    let dir = TempDir::new().unwrap();
    let src_jpg = dir.path().join("photo.jpg");
    let mut img = RgbImage::new(8, 8);
    for px in img.pixels_mut() {
        *px = Rgb([42, 128, 220]);
    }
    img.save_with_format(&src_jpg, ImageFormat::Jpeg).unwrap();

    // Test Tier 1 execution through EngineRouter::convert
    let cache_root = dir.path().join("engines");
    let offline_manager = Arc::new(EngineManager::new(
        cache_root.clone(),
        "http://127.0.0.1:9/unused.json".into(),
    ));
    let router = EngineRouter::new(&AppConfig::default(), offline_manager);
    let cancel = AtomicBool::new(false);
    let events: Mutex<Vec<RouterEvent>> = Mutex::new(Vec::new());

    let out = router
        .convert(
            &ConversionJob {
                source: src_jpg.clone(),
                target: Format::Png,
                quality: QualityPresets::default(),
                recycle_original: false,
            },
            &cancel,
            &|ev| events.lock().unwrap().push(ev),
        )
        .unwrap();
    assert_eq!(
        out,
        ConversionOutput::SingleFile(dir.path().join("photo.png"))
    );
    assert!(events.lock().unwrap().iter().any(
        |e| matches!(e, RouterEvent::ConversionProgress(p) if (*p - 1.0).abs() < f32::EPSILON)
    ));

    // Pre-cancelled job stops immediately
    let cancelled = AtomicBool::new(true);
    let cancel_err = router
        .convert(
            &ConversionJob {
                source: src_jpg,
                target: Format::Png,
                quality: QualityPresets::default(),
                recycle_original: false,
            },
            &cancelled,
            &|_| {},
        )
        .unwrap_err();
    assert!(matches!(cancel_err, ConversionError::Cancelled));

    // Tier 3 uncached engine triggers EngineDownloadStarted + EngineDownloadProgress
    let dummy_exe_bytes = b"not-a-real-pe-executable";
    let zip_bytes = build_zip_with_entry("bin/ffmpeg.exe", dummy_exe_bytes);
    let sha = hex::encode(Sha256::digest(&zip_bytes));

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let manifest_json = serde_json::json!({
        "version": 1,
        "engines": [
            {
                "id": "ffmpeg",
                "display_name": "FFmpeg",
                "version": "7.1",
                "url": format!("http://{addr}/ffmpeg.zip"),
                "sha256": sha,
                "approx_size_mb": 1,
                "executable_rel_path": "bin/ffmpeg.exe",
                "license": "GPL-3.0"
            }
        ]
    })
    .to_string();

    let mut routes: HashMap<String, Vec<u8>> = HashMap::new();
    routes.insert("/engines.json".into(), manifest_json.into_bytes());
    routes.insert("/ffmpeg.zip".into(), zip_bytes);

    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let srv_handle = thread::spawn(move || {
        let _ = listener.set_nonblocking(true);
        while !stop_srv.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    if let Some(body) = routes.get(path) {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(body);
                    } else {
                        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                    let _ = stream.flush();
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let dl_manager = Arc::new(EngineManager::with_embedded_manifest(
        cache_root.clone(),
        format!("http://{addr}/engines.json"),
        "{}".into(),
    ));
    let dl_router = EngineRouter::with_installed_office(
        false,
        InstalledOffice::default(),
        Arc::clone(&dl_manager),
    );
    let clip = dir.path().join("clip.mp4");
    std::fs::write(&clip, b"dummy").unwrap();

    let dl_events: Mutex<Vec<RouterEvent>> = Mutex::new(Vec::new());
    let err = dl_router
        .convert(
            &ConversionJob {
                source: clip.clone(),
                target: Format::Mp3,
                quality: QualityPresets::default(),
                recycle_original: false,
            },
            &cancel,
            &|ev| dl_events.lock().unwrap().push(ev),
        )
        .unwrap_err();
    stop.store(true, Ordering::Release);
    let _ = srv_handle.join();

    assert!(matches!(
        err,
        ConversionError::ExternalToolFailed {
            engine: EngineId::Ffmpeg,
            ..
        }
    ));
    let recorded = dl_events.lock().unwrap();
    assert!(recorded.iter().any(|e| matches!(
        e,
        RouterEvent::EngineDownloadStarted {
            engine: EngineId::Ffmpeg
        }
    )));
    assert!(recorded.iter().any(|e| matches!(
        e,
        RouterEvent::EngineDownloadProgress {
            engine: EngineId::Ffmpeg,
            fraction
        } if (*fraction - 1.0).abs() < f32::EPSILON
    )));

    // Once cached, a second call must NOT emit EngineDownloadStarted
    let cached_events: Mutex<Vec<RouterEvent>> = Mutex::new(Vec::new());
    let _ = dl_router.convert(
        &ConversionJob {
            source: clip,
            target: Format::Mp3,
            quality: QualityPresets::default(),
            recycle_original: false,
        },
        &cancel,
        &|ev| cached_events.lock().unwrap().push(ev),
    );
    assert!(!cached_events
        .lock()
        .unwrap()
        .iter()
        .any(|e| matches!(e, RouterEvent::EngineDownloadStarted { .. })));

    // Missing source file for an uncached engine fails with Io(NotFound) without triggering download
    let missing_events: Mutex<Vec<RouterEvent>> = Mutex::new(Vec::new());
    let missing_err = router
        .convert(
            &ConversionJob {
                source: dir.path().join("missing.psd"),
                target: Format::Png,
                quality: QualityPresets::default(),
                recycle_original: false,
            },
            &cancel,
            &|ev| missing_events.lock().unwrap().push(ev),
        )
        .unwrap_err();
    assert!(matches!(missing_err, ConversionError::Io(_)));
    assert!(missing_events.lock().unwrap().is_empty());

    // Unrecognized extension fails with InvalidInput
    let weird = dir.path().join("unknown.xyz");
    std::fs::write(&weird, b"abc").unwrap();
    let invalid_err = router
        .convert(
            &ConversionJob {
                source: weird,
                target: Format::Png,
                quality: QualityPresets::default(),
                recycle_original: false,
            },
            &cancel,
            &|_| {},
        )
        .unwrap_err();
    assert!(matches!(invalid_err, ConversionError::InvalidInput(_)));

    // Empty rendered page slice and invalid target in finalize_pdf_rendered_pages
    let dummy_pdf = dir.path().join("empty.pdf");
    std::fs::write(&dummy_pdf, b"%PDF").unwrap();
    assert!(matches!(
        finalize_pdf_rendered_pages(&dummy_pdf, &[], Format::Png, 90),
        Err(ConversionError::ExternalToolFailed {
            engine: EngineId::PdfRenderer,
            ..
        })
    ));
    assert!(matches!(
        finalize_pdf_rendered_pages(&dummy_pdf, &[], Format::Txt, 90),
        Err(ConversionError::UnsupportedConversion {
            src: Format::Pdf,
            dst: Format::Txt,
        })
    ));
}
