use qc_core::converter::EngineId;
use qc_engines::{
    EngineDownloadError, EngineManager, EngineManifest, EngineSpec, DEFAULT_MANIFEST_URL,
};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

#[derive(Clone)]
struct RouteResponse {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
    chunk_delay: Option<(usize, Duration)>,
    stall_after_bytes: Option<(usize, Duration)>,
}

impl RouteResponse {
    fn ok_bytes(content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status: 200,
            content_type,
            body,
            chunk_delay: None,
            stall_after_bytes: None,
        }
    }

    fn ok_json(json: impl Into<String>) -> Self {
        Self::ok_bytes("application/json", json.into().into_bytes())
    }

    fn status_only(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type: "text/plain",
            body: body.into(),
            chunk_delay: None,
            stall_after_bytes: None,
        }
    }
}

struct TestServer {
    addr: SocketAddr,
    requests: Arc<AtomicUsize>,
    route_counts: Arc<Mutex<HashMap<String, usize>>>,
    stop: Arc<AtomicBool>,
    routes: Arc<Mutex<HashMap<String, RouteResponse>>>,
    handle: Option<JoinHandle<()>>,
}

impl TestServer {
    fn start(routes: HashMap<String, RouteResponse>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let route_counts = Arc::new(Mutex::new(HashMap::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let routes = Arc::new(Mutex::new(routes));

        let req_counter = Arc::clone(&requests);
        let counts_ref = Arc::clone(&route_counts);
        let stop_flag = Arc::clone(&stop);
        let routes_ref = Arc::clone(&routes);
        let handle = thread::spawn(move || {
            let mut workers = Vec::new();
            for incoming in listener.incoming() {
                let Ok(mut stream) = incoming else {
                    break;
                };
                if stop_flag.load(Ordering::Acquire) {
                    break;
                }
                let req_counter = Arc::clone(&req_counter);
                let counts_ref = Arc::clone(&counts_ref);
                let stop_flag = Arc::clone(&stop_flag);
                let routes_ref = Arc::clone(&routes_ref);
                workers.push(thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let path = read_request_path(&mut stream);
                    req_counter.fetch_add(1, Ordering::SeqCst);
                    *counts_ref.lock().unwrap().entry(path.clone()).or_insert(0) += 1;

                    let reply = routes_ref.lock().unwrap().get(&path).cloned();
                    match reply {
                        Some(route) => {
                            let reason = match route.status {
                                200 => "OK",
                                404 => "Not Found",
                                500 => "Internal Server Error",
                                _ => "Error",
                            };
                            let header = format!(
                                "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                route.status,
                                route.content_type,
                                route.body.len()
                            );
                            if stream.write_all(header.as_bytes()).is_err() {
                                return;
                            }
                            if let Some((prefix_len, stall_for)) = route.stall_after_bytes {
                                let end = prefix_len.min(route.body.len());
                                let _ = stream.write_all(&route.body[..end]);
                                let _ = stream.flush();
                                let start = Instant::now();
                                while start.elapsed() < stall_for
                                    && !stop_flag.load(Ordering::Acquire)
                                {
                                    thread::sleep(Duration::from_millis(20));
                                }
                            } else if let Some((chunk_size, delay)) = route.chunk_delay {
                                for chunk in route.body.chunks(chunk_size.max(1)) {
                                    if stop_flag.load(Ordering::Acquire)
                                        || stream.write_all(chunk).is_err()
                                        || stream.flush().is_err()
                                    {
                                        break;
                                    }
                                    thread::sleep(delay);
                                }
                            } else {
                                let _ = stream.write_all(&route.body);
                                let _ = stream.flush();
                            }
                        }
                        None => {
                            let body = b"not found";
                            let header = format!(
                                "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all(header.as_bytes());
                            let _ = stream.write_all(body);
                            let _ = stream.flush();
                        }
                    }
                }));
            }
            for worker in workers {
                let _ = worker.join();
            }
        });

        Self {
            addr,
            requests,
            route_counts,
            stop,
            routes,
            handle: Some(handle),
        }
    }

    fn set_route(&self, path: &str, response: RouteResponse) {
        self.routes
            .lock()
            .unwrap()
            .insert(path.to_string(), response);
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    fn request_count(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    fn route_request_count(&self, path: &str) -> usize {
        self.route_counts
            .lock()
            .unwrap()
            .get(path)
            .copied()
            .unwrap_or(0)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request_path(stream: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() >= 16 * 1024 {
                    break;
                }
            }
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let first_line = text.lines().next().unwrap_or("");
    first_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .to_string()
}

fn build_zip_with_method(entries: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(method);
        for (name, data) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    build_zip_with_method(entries, CompressionMethod::Deflated)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn manifest_json_for(id: EngineId, url: String, sha256: String, exe_rel: &str) -> String {
    let manifest = EngineManifest {
        version: 1,
        engines: vec![EngineSpec {
            id,
            display_name: "FFmpeg".into(),
            version: "7.1-test".into(),
            url,
            sha256,
            approx_size_mb: 1,
            executable_rel_path: exe_rel.into(),
            license: "GPL-3.0".into(),
        }],
    };
    serde_json::to_string(&manifest).unwrap()
}

fn assert_no_temp_artifacts(cache_root: &Path) {
    if !cache_root.exists() {
        return;
    }
    for entry in std::fs::read_dir(cache_root).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            !name.starts_with(".dl-")
                && !name.starts_with(".extract-")
                && !name.starts_with(".old-"),
            "leftover temporary artifact in cache root: {name}"
        );
    }
}

#[test]
fn downloads_verifies_sha256_extracts_atomically_and_removes() {
    let fake_exe = b"MZ-fake-ffmpeg-binary-payload";
    let zip_bytes = build_zip(&[
        ("bin/ffmpeg.exe", fake_exe),
        ("README.txt", b"ffmpeg test bundle"),
    ]);
    let digest = sha256_hex(&zip_bytes);

    let mut routes = HashMap::new();
    routes.insert(
        "/ffmpeg.zip".into(),
        RouteResponse::ok_bytes("application/zip", zip_bytes),
    );
    let server = TestServer::start(routes);
    server.set_route(
        "/engines.json",
        RouteResponse::ok_json(manifest_json_for(
            EngineId::Ffmpeg,
            server.url("/ffmpeg.zip"),
            digest,
            "bin/ffmpeg.exe",
        )),
    );

    let tmp = TempDir::new().unwrap();
    let cache_root = tmp.path().join("engines");
    let manager = EngineManager::new(cache_root.clone(), server.url("/engines.json"));
    let cancel = AtomicBool::new(false);
    let progress = Mutex::new(Vec::new());

    let exe_path = manager
        .ensure_installed(EngineId::Ffmpeg, &cancel, &|p| {
            progress.lock().unwrap().push(p);
        })
        .unwrap();

    let expected_path = cache_root.join("ffmpeg").join("bin").join("ffmpeg.exe");
    assert_eq!(exe_path, expected_path);
    assert_eq!(std::fs::read(&exe_path).unwrap(), fake_exe);
    assert_eq!(server.request_count(), 2);
    assert_no_temp_artifacts(&cache_root);
    assert!(progress.lock().unwrap().last().copied().unwrap_or(0.0) >= 1.0);

    // Second call must hit local disk cache without issuing any HTTP request.
    let cached_path = manager
        .ensure_installed(EngineId::Ffmpeg, &cancel, &|_| {})
        .unwrap();
    assert_eq!(cached_path, expected_path);
    assert_eq!(server.request_count(), 2);
    assert_eq!(
        manager.executable_path(EngineId::Ffmpeg),
        Some(expected_path.clone())
    );

    let statuses = manager.status_all();
    let ffmpeg_status = statuses
        .iter()
        .find(|s| s.spec.id == EngineId::Ffmpeg)
        .expect("ffmpeg status entry");
    assert!(ffmpeg_status.installed);
    assert_eq!(ffmpeg_status.executable_path, Some(expected_path));
    assert!(ffmpeg_status.disk_bytes >= fake_exe.len() as u64);

    manager.remove_engine(EngineId::Ffmpeg).unwrap();
    assert!(!cache_root.join("ffmpeg").exists());
    assert_eq!(manager.executable_path(EngineId::Ffmpeg), None);
    let after_remove = manager.status_all();
    let ffmpeg_after = after_remove
        .iter()
        .find(|s| s.spec.id == EngineId::Ffmpeg)
        .unwrap();
    assert!(!ffmpeg_after.installed);
    assert_eq!(ffmpeg_after.executable_path, None);
    assert_eq!(ffmpeg_after.disk_bytes, 0);
    // Removing an already-absent engine succeeds cleanly.
    manager.remove_engine(EngineId::Ffmpeg).unwrap();
}

#[test]
fn sha256_mismatch_aborts_before_extraction_and_cleans_temp() {
    let zip_bytes = build_zip(&[("bin/ffmpeg.exe", b"real-payload")]);
    let actual_sha = sha256_hex(&zip_bytes);
    let wrong_sha = "a".repeat(64);
    assert_ne!(actual_sha, wrong_sha);

    let mut routes = HashMap::new();
    routes.insert(
        "/ffmpeg.zip".into(),
        RouteResponse::ok_bytes("application/zip", zip_bytes),
    );
    let server = TestServer::start(routes);
    server.set_route(
        "/engines.json",
        RouteResponse::ok_json(manifest_json_for(
            EngineId::Ffmpeg,
            server.url("/ffmpeg.zip"),
            wrong_sha.clone(),
            "bin/ffmpeg.exe",
        )),
    );

    let tmp = TempDir::new().unwrap();
    let cache_root = tmp.path().join("engines");
    let manager = EngineManager::new(cache_root.clone(), server.url("/engines.json"));
    let cancel = AtomicBool::new(false);

    let err = manager
        .ensure_installed(EngineId::Ffmpeg, &cancel, &|_| {})
        .unwrap_err();
    match err {
        EngineDownloadError::ChecksumMismatch { expected, actual } => {
            assert_eq!(expected, wrong_sha);
            assert_eq!(actual, actual_sha);
        }
        other => panic!("expected ChecksumMismatch, got {other:?}"),
    }

    assert!(!cache_root.join("ffmpeg").exists());
    assert_no_temp_artifacts(&cache_root);

    // Non-ZIP payload with wrong SHA-256 must fail with ChecksumMismatch (never InvalidArchive),
    // proving verification occurs before opening the archive.
    let garbage = b"not-a-zip-archive-at-all";
    let garbage_sha = sha256_hex(garbage);
    server.set_route(
        "/garbage.bin",
        RouteResponse::ok_bytes("application/octet-stream", garbage.to_vec()),
    );
    server.set_route(
        "/garbage.json",
        RouteResponse::ok_json(manifest_json_for(
            EngineId::Ffmpeg,
            server.url("/garbage.bin"),
            "f".repeat(64),
            "bin/ffmpeg.exe",
        )),
    );
    let garbage_mgr = EngineManager::new(cache_root.clone(), server.url("/garbage.json"));
    let garbage_err = garbage_mgr
        .ensure_installed(EngineId::Ffmpeg, &cancel, &|_| {})
        .unwrap_err();
    match garbage_err {
        EngineDownloadError::ChecksumMismatch { expected, actual } => {
            assert_eq!(expected, "f".repeat(64));
            assert_eq!(actual, garbage_sha);
        }
        other => panic!("expected ChecksumMismatch before archive parse, got {other:?}"),
    }
    assert!(!cache_root.join("ffmpeg").exists());
    assert_no_temp_artifacts(&cache_root);
}

#[test]
fn cancelled_or_offline_download_leaves_cache_clean() {
    let closed_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_addr = closed_listener.local_addr().unwrap();
    drop(closed_listener);

    let closed_manifest_url = format!("http://{closed_addr}/engines.json");
    let closed_zip_url = format!("http://{closed_addr}/ffmpeg.zip");
    let fallback_json = manifest_json_for(
        EngineId::Ffmpeg,
        closed_zip_url,
        "b".repeat(64),
        "bin/ffmpeg.exe",
    );

    let tmp = TempDir::new().unwrap();
    let cache_root = tmp.path().join("engines");
    let manager = EngineManager::with_embedded_manifest(
        cache_root.clone(),
        closed_manifest_url,
        fallback_json,
    );

    // Offline manifest load falls back cleanly to configured/embedded manifest.
    let loaded = manager.load_manifest();
    assert_eq!(loaded.version, 1);
    assert_eq!(loaded.engines.len(), 1);
    assert_eq!(loaded.engines[0].id, EngineId::Ffmpeg);

    // Also verify default embedded manifest parses cleanly when remote is unreachable.
    let default_fallback_mgr = EngineManager::new(
        cache_root.clone(),
        format!("http://{closed_addr}/engines.json"),
    );
    let embedded = default_fallback_mgr.load_manifest();
    assert_eq!(embedded.version, 1);
    assert!(embedded.engines.len() >= 4);
    assert!(DEFAULT_MANIFEST_URL.starts_with("https://"));

    // Pre-set cancellation returns Cancelled without leaving any files.
    let cancel = AtomicBool::new(true);
    let err = manager
        .ensure_installed(EngineId::Ffmpeg, &cancel, &|_| {})
        .unwrap_err();
    assert!(matches!(err, EngineDownloadError::Cancelled));
    assert!(!cache_root.join("ffmpeg").exists());
    assert_no_temp_artifacts(&cache_root);

    // Mid-stream cancellation during chunked HTTP download (Stored ZIP guarantees multi-chunk transfer).
    let large_payload = vec![0x42u8; 256 * 1024];
    let zip_bytes = build_zip_with_method(
        &[("bin/ffmpeg.exe", &large_payload)],
        CompressionMethod::Stored,
    );
    assert!(
        zip_bytes.len() > 256 * 1024,
        "expected uncompressed ZIP > 256 KiB, got {}",
        zip_bytes.len()
    );
    let digest = sha256_hex(&zip_bytes);
    let mut routes = HashMap::new();
    routes.insert(
        "/slow.zip".into(),
        RouteResponse {
            status: 200,
            content_type: "application/zip",
            body: zip_bytes,
            chunk_delay: Some((32 * 1024, Duration::from_millis(20))),
            stall_after_bytes: None,
        },
    );
    let slow_server = TestServer::start(routes);
    slow_server.set_route(
        "/engines.json",
        RouteResponse::ok_json(manifest_json_for(
            EngineId::Ffmpeg,
            slow_server.url("/slow.zip"),
            digest,
            "bin/ffmpeg.exe",
        )),
    );
    let slow_mgr = EngineManager::new(cache_root.clone(), slow_server.url("/engines.json"));
    let mid_cancel = AtomicBool::new(false);
    let seen_progress = Mutex::new(Vec::new());
    let mid_err = slow_mgr
        .ensure_installed(EngineId::Ffmpeg, &mid_cancel, &|p| {
            seen_progress.lock().unwrap().push(p);
            if p > 0.0 {
                mid_cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap_err();
    assert!(matches!(mid_err, EngineDownloadError::Cancelled));
    let recorded = seen_progress.lock().unwrap();
    assert!(
        !recorded.is_empty() && recorded.iter().copied().fold(0.0f32, f32::max) < 0.85,
        "expected partial download progress before mid-stream cancel, got {recorded:?}"
    );
    assert!(!cache_root.join("ffmpeg").exists());
    assert_no_temp_artifacts(&cache_root);

    // Closed localhost port returns Network error and leaves cache clean.
    let active_cancel = AtomicBool::new(false);
    let net_err = manager
        .ensure_installed(EngineId::Ffmpeg, &active_cancel, &|_| {})
        .unwrap_err();
    assert!(
        matches!(net_err, EngineDownloadError::Network(_)),
        "expected Network error, got {net_err:?}"
    );
    assert!(!cache_root.join("ffmpeg").exists());
    assert_no_temp_artifacts(&cache_root);
}

#[test]
fn zip_slip_archive_is_rejected_and_cleans_staging() {
    let tmp = TempDir::new().unwrap();
    let cache_root = tmp.path().join("engines");
    let cancel = AtomicBool::new(false);

    for (idx, evil_entry) in [
        "../escape.exe",
        "/abs_escape.exe",
        r"C:\drive_escape.exe",
        "bin/ffmpeg.exe:Zone.Identifier",
    ]
    .iter()
    .enumerate()
    {
        let malicious_zip = build_zip(&[
            ("bin/ffmpeg.exe", b"legit"),
            (evil_entry, b"escaped-payload"),
        ]);
        let digest = sha256_hex(&malicious_zip);
        let zip_route = format!("/evil-{idx}.zip");
        let json_route = format!("/evil-{idx}.json");

        let mut routes = HashMap::new();
        routes.insert(
            zip_route.clone(),
            RouteResponse::ok_bytes("application/zip", malicious_zip),
        );
        let server = TestServer::start(routes);
        server.set_route(
            &json_route,
            RouteResponse::ok_json(manifest_json_for(
                EngineId::Ffmpeg,
                server.url(&zip_route),
                digest,
                "bin/ffmpeg.exe",
            )),
        );

        let manager = EngineManager::new(cache_root.clone(), server.url(&json_route));
        let err = manager
            .ensure_installed(EngineId::Ffmpeg, &cancel, &|_| {})
            .unwrap_err();
        assert!(
            matches!(err, EngineDownloadError::InvalidArchive(_)),
            "expected InvalidArchive for {evil_entry:?}, got {err:?}"
        );
        assert!(!tmp.path().join("escape.exe").exists());
        assert!(!cache_root.join("escape.exe").exists());
        assert!(!cache_root.join("ffmpeg").exists());
        assert_no_temp_artifacts(&cache_root);
    }
}

#[test]
fn invalid_manifest_missing_exe_and_unknown_engine_return_typed_errors() {
    let zip_bytes = build_zip(&[("bin/wrong.exe", b"not-ffmpeg")]);
    let digest = sha256_hex(&zip_bytes);

    let mut routes = HashMap::new();
    routes.insert(
        "/missing-exe.zip".into(),
        RouteResponse::ok_bytes("application/zip", zip_bytes),
    );
    let server = TestServer::start(routes);
    server.set_route(
        "/missing-exe.json",
        RouteResponse::ok_json(manifest_json_for(
            EngineId::Ffmpeg,
            server.url("/missing-exe.zip"),
            digest,
            "bin/ffmpeg.exe",
        )),
    );
    server.set_route(
        "/bad-sha.json",
        RouteResponse::ok_json(manifest_json_for(
            EngineId::Ffmpeg,
            server.url("/missing-exe.zip"),
            "not-a-valid-sha256".into(),
            "bin/ffmpeg.exe",
        )),
    );
    server.set_route(
        "/bad-manifest.json",
        RouteResponse::status_only(500, "boom"),
    );

    let tmp = TempDir::new().unwrap();
    let cache_root = tmp.path().join("engines");
    let cancel = AtomicBool::new(false);

    // Missing executable inside verified ZIP
    let missing_mgr = EngineManager::new(cache_root.clone(), server.url("/missing-exe.json"));
    let err = missing_mgr
        .ensure_installed(EngineId::Ffmpeg, &cancel, &|_| {})
        .unwrap_err();
    assert!(matches!(err, EngineDownloadError::MissingExecutable(_)));
    assert!(!cache_root.join("ffmpeg").exists());
    assert_no_temp_artifacts(&cache_root);

    // Invalid SHA-256 format in manifest
    let bad_sha_mgr = EngineManager::new(cache_root.clone(), server.url("/bad-sha.json"));
    let err = bad_sha_mgr
        .ensure_installed(EngineId::Ffmpeg, &cancel, &|_| {})
        .unwrap_err();
    assert!(matches!(err, EngineDownloadError::InvalidManifest(_)));

    // Unknown engine (Builtin is not downloadable)
    let err = missing_mgr
        .ensure_installed(EngineId::Builtin, &cancel, &|_| {})
        .unwrap_err();
    assert!(matches!(
        err,
        EngineDownloadError::UnknownEngine(EngineId::Builtin)
    ));

    // HTTP 500, malformed JSON, and unsupported manifest version fall back cleanly to embedded manifest
    server.set_route(
        "/malformed.json",
        RouteResponse::ok_json("{ not valid json"),
    );
    server.set_route(
        "/v2.json",
        RouteResponse::ok_json(r#"{"version":2,"engines":[]}"#),
    );
    for route in ["/bad-manifest.json", "/malformed.json", "/v2.json"] {
        let fallback_mgr = EngineManager::new(cache_root.clone(), server.url(route));
        let loaded = fallback_mgr.load_manifest();
        assert_eq!(loaded.version, 1);
        assert!(loaded.engines.len() >= 4);
    }
}

#[test]
fn concurrent_ensure_installed_shares_single_download_and_replaces_stale_dir() {
    let payload = b"MZ-concurrent-fresh-ffmpeg";
    let zip_bytes =
        build_zip_with_method(&[("bin/ffmpeg.exe", payload)], CompressionMethod::Stored);
    let digest = sha256_hex(&zip_bytes);

    let mut routes = HashMap::new();
    routes.insert(
        "/ffmpeg.zip".into(),
        RouteResponse {
            status: 200,
            content_type: "application/zip",
            body: zip_bytes,
            chunk_delay: Some((128, Duration::from_millis(30))),
            stall_after_bytes: None,
        },
    );
    let server = TestServer::start(routes);
    server.set_route(
        "/engines.json",
        RouteResponse::ok_json(manifest_json_for(
            EngineId::Ffmpeg,
            server.url("/ffmpeg.zip"),
            digest,
            "bin/ffmpeg.exe",
        )),
    );

    let tmp = TempDir::new().unwrap();
    let cache_root = tmp.path().join("engines");
    // Pre-populate a stale/incomplete engine directory to verify atomic_replace_dir's existing-dir swap branch.
    let stale_dir = cache_root.join("ffmpeg").join("stale");
    std::fs::create_dir_all(&stale_dir).unwrap();
    std::fs::write(stale_dir.join("old_leftover.txt"), b"stale").unwrap();

    let manager = Arc::new(EngineManager::new(
        cache_root.clone(),
        server.url("/engines.json"),
    ));
    let barrier = Arc::new(Barrier::new(2));

    let handles: Vec<_> = (0..2)
        .map(|_| {
            let mgr = Arc::clone(&manager);
            let bar = Arc::clone(&barrier);
            thread::spawn(move || {
                let cancel = AtomicBool::new(false);
                bar.wait();
                mgr.ensure_installed(EngineId::Ffmpeg, &cancel, &|_| {})
            })
        })
        .collect();

    let results: Vec<_> = handles
        .into_iter()
        .map(|h| h.join().unwrap().unwrap())
        .collect();

    let expected_exe = cache_root.join("ffmpeg").join("bin").join("ffmpeg.exe");
    assert_eq!(results[0], expected_exe);
    assert_eq!(results[1], expected_exe);
    assert_eq!(std::fs::read(&expected_exe).unwrap(), payload);
    assert!(
        !stale_dir.exists(),
        "stale directory should have been replaced"
    );
    assert_eq!(server.route_request_count("/ffmpeg.zip"), 1);
    assert_eq!(server.route_request_count("/engines.json"), 1);
    assert_eq!(server.request_count(), 2);
    assert_no_temp_artifacts(&cache_root);
}

#[test]
fn stalled_download_respects_read_timeout_and_allows_steady_multi_chunk_stream() {
    let payload = vec![0x5Au8; 64 * 1024];
    let zip_bytes =
        build_zip_with_method(&[("bin/ffmpeg.exe", &payload)], CompressionMethod::Stored);
    let digest = sha256_hex(&zip_bytes);

    let mut routes = HashMap::new();
    routes.insert(
        "/stalled.zip".into(),
        RouteResponse {
            status: 200,
            content_type: "application/zip",
            body: zip_bytes.clone(),
            chunk_delay: None,
            stall_after_bytes: Some((128, Duration::from_secs(3))),
        },
    );
    routes.insert(
        "/steady.zip".into(),
        RouteResponse {
            status: 200,
            content_type: "application/zip",
            body: zip_bytes,
            chunk_delay: Some((12 * 1024, Duration::from_millis(50))),
            stall_after_bytes: None,
        },
    );
    let server = TestServer::start(routes);
    server.set_route(
        "/stalled.json",
        RouteResponse::ok_json(manifest_json_for(
            EngineId::Ffmpeg,
            server.url("/stalled.zip"),
            digest.clone(),
            "bin/ffmpeg.exe",
        )),
    );
    server.set_route(
        "/steady.json",
        RouteResponse::ok_json(manifest_json_for(
            EngineId::Ffmpeg,
            server.url("/steady.zip"),
            digest,
            "bin/ffmpeg.exe",
        )),
    );

    let tmp = TempDir::new().unwrap();
    let cache_root = tmp.path().join("engines");
    let cancel = AtomicBool::new(false);

    // 1) Stalled TCP stream must fail cleanly with Network error around the 200ms read timeout.
    let stalled_mgr = EngineManager::new(cache_root.clone(), server.url("/stalled.json"))
        .with_download_read_timeout(Duration::from_millis(200));
    let started = Instant::now();
    let err = stalled_mgr
        .ensure_installed(EngineId::Ffmpeg, &cancel, &|_| {})
        .unwrap_err();
    let elapsed = started.elapsed();
    assert!(
        matches!(err, EngineDownloadError::Network(_)),
        "expected Network timeout error, got {err:?}"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "stalled download hung too long: {elapsed:?}"
    );
    assert!(!cache_root.join("ffmpeg").exists());
    assert_no_temp_artifacts(&cache_root);

    // 2) Steady chunked stream whose total duration (>300ms) exceeds the 200ms per-read timeout succeeds.
    let steady_mgr = EngineManager::new(cache_root.clone(), server.url("/steady.json"))
        .with_download_read_timeout(Duration::from_millis(200));
    let exe_path = steady_mgr
        .ensure_installed(EngineId::Ffmpeg, &cancel, &|_| {})
        .unwrap();
    assert_eq!(std::fs::read(&exe_path).unwrap(), payload);
    assert_no_temp_artifacts(&cache_root);
}
