//! Tier 3 downloadable engine manifest, SHA-256 verification, and local cache management.

use crate::cli_engines::CREATE_NO_WINDOW;
use qc_core::converter::EngineId;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, STILL_ACTIVE};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetExitCodeProcess, OpenProcess, ReleaseMutex, WaitForSingleObject,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use zip::ZipArchive;

/// Default remote manifest URL hosted in the QuickConvert GitHub repository.
pub const DEFAULT_MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/overflowd/QuickConvert/main/engines.json";

const EMBEDDED_MANIFEST_JSON: &str = include_str!("../../../engines.json");
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(5);
const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_CHUNK_SIZE: usize = 256 * 1024;
const WRITE_BUFFER_SIZE: usize = 1024 * 1024;
const PROGRESS_THROTTLE: Duration = Duration::from_millis(100);
const EXTERNAL_PROGRESS_INTERVAL: Duration = Duration::from_millis(150);
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_EXTRACTED_BYTES: u64 = 4 * 1024 * 1024 * 1024;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Versioned catalog of downloadable Tier 3 conversion engines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineManifest {
    pub version: u32,
    pub engines: Vec<EngineSpec>,
}

/// Download metadata and integrity pin for a single Tier 3 engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineSpec {
    pub id: EngineId,
    pub display_name: String,
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub approx_size_mb: u32,
    pub executable_rel_path: String,
    pub license: String,
}

/// Local installation status and disk usage for a catalog engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineStatus {
    pub spec: EngineSpec,
    pub installed: bool,
    pub executable_path: Option<PathBuf>,
    pub disk_bytes: u64,
}

/// Live download progress published by another QuickConvert process (e.g. context menu).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExternalDownloadState {
    pub engine: EngineId,
    pub pid: u32,
    pub fraction: f32,
}

/// Typed errors surfaced while validating, downloading, verifying, or extracting engines.
#[derive(Debug, thiserror::Error)]
pub enum EngineDownloadError {
    #[error("unknown engine: {0:?}")]
    UnknownEngine(EngineId),
    #[error("invalid manifest: {0}")]
    InvalidManifest(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },
    #[error("download cancelled")]
    Cancelled,
    #[error("invalid archive: {0}")]
    InvalidArchive(String),
    #[error("missing executable in archive: {0}")]
    MissingExecutable(String),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

/// Manages remote/embedded `engines.json` loading, SHA-256 verified downloads, and local cache.
#[derive(Debug)]
pub struct EngineManager {
    cache_root: PathBuf,
    manifest_url: String,
    fallback_json: String,
    download_read_timeout: Duration,
    cached_manifest: RwLock<Option<EngineManifest>>,
    install_locks: Mutex<HashMap<EngineId, Arc<Mutex<()>>>>,
}

impl EngineManager {
    /// Creates a manager using `cache_root`, `manifest_url`, and the compiled-in `engines.json` fallback.
    pub fn new(cache_root: PathBuf, manifest_url: String) -> Self {
        Self::with_embedded_manifest(cache_root, manifest_url, EMBEDDED_MANIFEST_JSON.to_string())
    }

    /// Creates a manager with an explicit fallback manifest JSON payload (useful in offline/custom tests).
    pub fn with_embedded_manifest(
        cache_root: PathBuf,
        manifest_url: String,
        fallback_json: String,
    ) -> Self {
        Self {
            cache_root,
            manifest_url,
            fallback_json,
            download_read_timeout: DOWNLOAD_READ_TIMEOUT,
            cached_manifest: RwLock::new(None),
            install_locks: Mutex::new(HashMap::new()),
        }
    }

    /// Sets the per-read idle timeout applied while streaming archive downloads.
    pub fn with_download_read_timeout(mut self, timeout: Duration) -> Self {
        self.download_read_timeout = timeout;
        self
    }

    /// Returns the default per-user engine cache root `%LocalAppData%\QuickConvert\engines`.
    pub fn default_cache_root() -> PathBuf {
        let base = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .filter(|v| !v.is_empty())
                    .map(|p| PathBuf::from(p).join("AppData").join("Local"))
            })
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("QuickConvert").join("engines")
    }

    /// Creates an `EngineManager` pointing at `%LocalAppData%\QuickConvert\engines` and `DEFAULT_MANIFEST_URL`.
    pub fn default_manager() -> Self {
        Self::new(Self::default_cache_root(), DEFAULT_MANIFEST_URL.to_string())
    }

    /// Fetches `manifest_url` with a short timeout, falling back cleanly to the embedded manifest on error.
    pub fn load_manifest(&self) -> EngineManifest {
        if let Some(remote) = self.fetch_remote_manifest() {
            if let Ok(mut guard) = self.cached_manifest.write() {
                *guard = Some(remote.clone());
            }
            return remote;
        }
        self.fallback_manifest()
    }

    /// Returns the cached executable path for `id` if present on disk, without touching the network.
    pub fn executable_path(&self, id: EngineId) -> Option<PathBuf> {
        let cached = self
            .cached_manifest
            .read()
            .ok()
            .and_then(|guard| guard.clone());
        if let Some(manifest) = cached {
            if let Some(spec) = manifest.engines.iter().find(|spec| spec.id == id) {
                return self.executable_path_for_spec(spec);
            }
        }
        let fallback = self.fallback_manifest();
        fallback
            .engines
            .iter()
            .find(|spec| spec.id == id)
            .and_then(|spec| self.executable_path_for_spec(spec))
    }

    /// Reports installation status, resolved executable path, and recursive disk usage for each catalog engine.
    pub fn status_all(&self) -> Vec<EngineStatus> {
        let manifest = self.current_manifest_for_inspection();
        manifest
            .engines
            .into_iter()
            .map(|spec| {
                let executable_path = self.executable_path_for_spec(&spec);
                let installed = executable_path.is_some();
                let engine_dir = self.cache_root.join(engine_slug(spec.id));
                let disk_bytes = dir_size_bytes(&engine_dir);
                EngineStatus {
                    spec,
                    installed,
                    executable_path,
                    disk_bytes,
                }
            })
            .collect()
    }

    /// Ensures `id` is installed in the local cache, verifying SHA-256 before ZIP extraction.
    pub fn ensure_installed(
        &self,
        id: EngineId,
        cancel: &AtomicBool,
        on_progress: &dyn Fn(f32),
    ) -> Result<PathBuf, EngineDownloadError> {
        if let Some(existing) = self.executable_path(id) {
            on_progress(1.0);
            return Ok(existing);
        }

        check_cancelled(cancel)?;

        let install_lock = self.engine_install_lock(id);
        let _install_guard = install_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let slug = engine_slug(id);
        let _cross_proc_lock = acquire_cross_process_engine_lock(&self.cache_root, slug);

        if let Some(existing) = self.executable_path(id) {
            on_progress(1.0);
            return Ok(existing);
        }

        check_cancelled(cancel)?;

        let manifest = self.load_manifest();
        let spec = manifest
            .engines
            .into_iter()
            .find(|entry| entry.id == id)
            .ok_or(EngineDownloadError::UnknownEngine(id))?;

        let exe_rel_path = validate_spec(&spec)?;
        let pkg_kind = PackageKind::from_url(&spec.url);
        std::fs::create_dir_all(&self.cache_root)?;

        let progress_guard = DownloadProgressGuard::new(&self.cache_root, id, slug);
        progress_guard.publish(0.0);

        let combined_cancel = AtomicBool::new(false);
        let cancel_flag_path = cancel_flag_file(&self.cache_root, slug);
        let check_all_cancel = || -> bool {
            if cancel.load(Ordering::Relaxed)
                || combined_cancel.load(Ordering::Relaxed)
                || cancel_flag_path.exists()
            {
                combined_cancel.store(true, Ordering::Relaxed);
                true
            } else {
                false
            }
        };
        let forward_progress = |frac: f32| {
            progress_guard.publish(frac);
            if check_all_cancel() {
                return;
            }
            on_progress(frac);
        };

        let (dl_guard, dl_file) =
            TempFileGuard::new_in(&self.cache_root, &format!(".dl-{slug}"), pkg_kind.ext())?;
        let actual_sha256 = download_and_hash(
            &spec,
            dl_file,
            self.download_read_timeout,
            cancel,
            &cancel_flag_path,
            &forward_progress,
        )?;

        if check_all_cancel() {
            return Err(EngineDownloadError::Cancelled);
        }

        let expected_sha256 = spec.sha256.to_ascii_lowercase();
        if actual_sha256 != expected_sha256 {
            return Err(EngineDownloadError::ChecksumMismatch {
                expected: expected_sha256,
                actual: actual_sha256,
            });
        }

        if check_all_cancel() {
            return Err(EngineDownloadError::Cancelled);
        }

        let mut staging_guard =
            TempDirGuard::new_in(&self.cache_root, &format!(".extract-{slug}"))?;
        extract_verified_package(
            pkg_kind,
            dl_guard.path(),
            staging_guard.path(),
            cancel,
            &cancel_flag_path,
            &forward_progress,
        )?;
        drop(dl_guard);

        if check_all_cancel() {
            return Err(EngineDownloadError::Cancelled);
        }

        let staged_exe = staging_guard.path().join(&exe_rel_path);
        if !staged_exe.is_file() {
            return Err(EngineDownloadError::MissingExecutable(
                spec.executable_rel_path,
            ));
        }

        let final_dir = self.cache_root.join(slug);
        atomic_replace_dir(staging_guard.path(), &final_dir, &self.cache_root, slug)?;
        staging_guard.disarm();
        drop(progress_guard);

        on_progress(1.0);
        Ok(final_dir.join(exe_rel_path))
    }

    /// Returns Tier 3 engines currently being downloaded by other live QuickConvert processes.
    /// Automatically prunes stale `.progress-*` files left by exited processes.
    pub fn active_external_downloads(&self) -> HashMap<EngineId, ExternalDownloadState> {
        let mut active = HashMap::new();
        let my_pid = std::process::id();
        for id in [
            EngineId::Ffmpeg,
            EngineId::LibreOffice,
            EngineId::PdfRenderer,
            EngineId::ImageMagick,
        ] {
            let slug = engine_slug(id);
            let path = progress_state_file(&self.cache_root, slug);
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(state) = serde_json::from_str::<ExternalDownloadState>(&raw) else {
                continue;
            };
            if state.pid == my_pid {
                continue;
            }
            if is_process_alive(state.pid) {
                active.insert(id, state);
            } else {
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_file(cancel_flag_file(&self.cache_root, slug));
            }
        }
        active
    }

    /// Signals a cross-process cancellation request for an external download of `id`.
    pub fn request_external_cancel(&self, id: EngineId) -> io::Result<()> {
        std::fs::create_dir_all(&self.cache_root)?;
        let path = cancel_flag_file(&self.cache_root, engine_slug(id));
        std::fs::write(path, b"cancel")
    }

    /// Removes the cached installation directory for `id`, succeeding if already absent.
    pub fn remove_engine(&self, id: EngineId) -> io::Result<()> {
        let install_lock = self.engine_install_lock(id);
        let _install_guard = install_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let dir = self.cache_root.join(engine_slug(id));
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn engine_install_lock(&self, id: EngineId) -> Arc<Mutex<()>> {
        let mut locks = self
            .install_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(locks.entry(id).or_insert_with(|| Arc::new(Mutex::new(()))))
    }

    fn fetch_remote_manifest(&self) -> Option<EngineManifest> {
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(MANIFEST_TIMEOUT)
            .timeout(MANIFEST_TIMEOUT)
            .build()
            .ok()?;
        let response = client
            .get(&self.manifest_url)
            .send()
            .ok()?
            .error_for_status()
            .ok()?;
        let mut body = String::new();
        response
            .take(MAX_MANIFEST_BYTES)
            .read_to_string(&mut body)
            .ok()?;
        parse_manifest_json(&body).ok()
    }

    fn fallback_manifest(&self) -> EngineManifest {
        parse_manifest_json(&self.fallback_json)
            .or_else(|_| parse_manifest_json(EMBEDDED_MANIFEST_JSON))
            .unwrap_or(EngineManifest {
                version: 1,
                engines: Vec::new(),
            })
    }

    fn current_manifest_for_inspection(&self) -> EngineManifest {
        if let Ok(guard) = self.cached_manifest.read() {
            if let Some(manifest) = guard.as_ref() {
                return manifest.clone();
            }
        }
        self.fallback_manifest()
    }

    fn executable_path_for_spec(&self, spec: &EngineSpec) -> Option<PathBuf> {
        let rel = sanitize_relative_archive_path(&spec.executable_rel_path).ok()??;
        let candidate = self.cache_root.join(engine_slug(spec.id)).join(rel);
        candidate.is_file().then_some(candidate)
    }
}

fn parse_manifest_json(raw: &str) -> Result<EngineManifest, EngineDownloadError> {
    let manifest: EngineManifest = serde_json::from_str(raw)
        .map_err(|e| EngineDownloadError::InvalidManifest(format!("invalid JSON: {e}")))?;
    if manifest.version != 1 {
        return Err(EngineDownloadError::InvalidManifest(format!(
            "unsupported manifest version {}",
            manifest.version
        )));
    }
    if manifest.engines.is_empty() {
        return Err(EngineDownloadError::InvalidManifest(
            "manifest contains no engines".into(),
        ));
    }
    Ok(manifest)
}

fn validate_spec(spec: &EngineSpec) -> Result<PathBuf, EngineDownloadError> {
    if spec.sha256.len() != 64 || !spec.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(EngineDownloadError::InvalidManifest(format!(
            "invalid sha256 digest for {:?}",
            spec.id
        )));
    }
    if !(spec.url.starts_with("https://") || spec.url.starts_with("http://")) {
        return Err(EngineDownloadError::InvalidManifest(format!(
            "unsupported download URL for {:?}",
            spec.id
        )));
    }
    match sanitize_relative_archive_path(&spec.executable_rel_path) {
        Ok(Some(rel)) => Ok(rel),
        Ok(None) | Err(_) => Err(EngineDownloadError::InvalidManifest(format!(
            "invalid executable_rel_path for {:?}",
            spec.id
        ))),
    }
}

fn download_and_hash(
    spec: &EngineSpec,
    file: File,
    read_timeout: Duration,
    cancel: &AtomicBool,
    cancel_flag_path: &Path,
    on_progress: &dyn Fn(f32),
) -> Result<String, EngineDownloadError> {
    check_cancelled_or_flag(cancel, cancel_flag_path)?;

    // `reqwest::blocking::ClientBuilder::timeout` applies per operation (response header wait and
    // each `Response::read` chunk), preventing stalled sockets without capping steady multi-chunk
    // transfers of large archives.
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .timeout(read_timeout)
        .build()
        .map_err(|e| EngineDownloadError::Network(e.to_string()))?;

    let mut response = client
        .get(&spec.url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| EngineDownloadError::Network(e.to_string()))?;

    let expected_total = response
        .content_length()
        .filter(|&n| n > 0)
        .unwrap_or_else(|| u64::from(spec.approx_size_mb).saturating_mul(1024 * 1024));

    let mut writer = BufWriter::with_capacity(WRITE_BUFFER_SIZE, file);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; DOWNLOAD_CHUNK_SIZE];
    let mut downloaded: u64 = 0;
    let mut last_report = Instant::now();
    let mut last_fraction: f32 = -1.0;

    loop {
        check_cancelled(cancel)?;
        let n = response
            .read(&mut buf)
            .map_err(|e| EngineDownloadError::Network(e.to_string()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        writer.write_all(&buf[..n])?;
        downloaded = downloaded.saturating_add(n as u64);

        let fraction = if expected_total > 0 {
            (downloaded as f64 / expected_total as f64).clamp(0.0, 1.0) as f32 * 0.85
        } else {
            0.1
        };
        let now = Instant::now();
        if last_fraction < 0.0
            || now.duration_since(last_report) >= PROGRESS_THROTTLE
            || (fraction - last_fraction).abs() >= 0.01
        {
            check_cancelled_or_flag(cancel, cancel_flag_path)?;
            on_progress(fraction);
            last_report = now;
            last_fraction = fraction;
        }
    }

    check_cancelled_or_flag(cancel, cancel_flag_path)?;
    on_progress(0.85);
    writer.flush()?;
    Ok(hex::encode(hasher.finalize()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PackageKind {
    Zip,
    SevenZ,
    Msi,
}

impl PackageKind {
    fn from_url(url: &str) -> Self {
        let base = url.split(['?', '#']).next().unwrap_or(url);
        let lower = base.to_ascii_lowercase();
        if lower.ends_with(".7z") {
            Self::SevenZ
        } else if lower.ends_with(".msi") {
            Self::Msi
        } else {
            Self::Zip
        }
    }

    fn ext(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZ => "7z",
            Self::Msi => "msi",
        }
    }
}

fn system32_exe(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join(name)
}

fn run_hidden_with_cancel(
    mut cmd: Command,
    cancel: &AtomicBool,
    cancel_flag_path: &Path,
    label: &str,
) -> Result<(), EngineDownloadError> {
    let mut child = cmd
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| EngineDownloadError::InvalidArchive(format!("failed to start {label}: {e}")))?;

    loop {
        if cancel.load(Ordering::Relaxed) || cancel_flag_path.exists() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(EngineDownloadError::Cancelled);
        }
        match child.try_wait()? {
            Some(status) => {
                if status.success() {
                    return Ok(());
                }
                let mut err_msg = String::new();
                if let Some(stderr) = child.stderr.take() {
                    let _ = stderr.take(4096).read_to_string(&mut err_msg);
                }
                let detail = err_msg.trim();
                return Err(EngineDownloadError::InvalidArchive(if detail.is_empty() {
                    format!("{label} exited with {status}")
                } else {
                    format!("{label} failed ({status}): {detail}")
                }));
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn extract_verified_package(
    kind: PackageKind,
    archive_path: &Path,
    staging_dir: &Path,
    cancel: &AtomicBool,
    cancel_flag_path: &Path,
    on_progress: &dyn Fn(f32),
) -> Result<(), EngineDownloadError> {
    match kind {
        PackageKind::Zip => {
            extract_verified_zip(archive_path, staging_dir, cancel, cancel_flag_path, on_progress)
        }
        PackageKind::SevenZ => {
            extract_verified_7z(archive_path, staging_dir, cancel, cancel_flag_path, on_progress)
        }
        PackageKind::Msi => {
            extract_verified_msi(archive_path, staging_dir, cancel, cancel_flag_path, on_progress)
        }
    }
}

fn extract_verified_7z(
    archive_path: &Path,
    staging_dir: &Path,
    cancel: &AtomicBool,
    cancel_flag_path: &Path,
    on_progress: &dyn Fn(f32),
) -> Result<(), EngineDownloadError> {
    check_cancelled_or_flag(cancel, cancel_flag_path)?;
    let tar_exe = system32_exe("tar.exe");

    // Pre-validate every member path via `tar -tf` before extracting to block traversal/ADS vectors.
    let list_out = Command::new(&tar_exe)
        .arg("-tf")
        .arg(archive_path)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| {
            EngineDownloadError::InvalidArchive(format!("failed to inspect 7z archive: {e}"))
        })?;
    if !list_out.status.success() {
        let stderr = String::from_utf8_lossy(&list_out.stderr);
        return Err(EngineDownloadError::InvalidArchive(format!(
            "corrupt 7z archive: {}",
            stderr.trim()
        )));
    }
    let listing = String::from_utf8_lossy(&list_out.stdout);
    for line in listing.lines() {
        let entry = line.trim_end_matches('\r');
        sanitize_relative_archive_path(entry).map_err(EngineDownloadError::InvalidArchive)?;
    }

    on_progress(0.88);
    let mut extract = Command::new(&tar_exe);
    extract
        .arg("-xf")
        .arg(archive_path)
        .arg("-C")
        .arg(staging_dir);
    run_hidden_with_cancel(extract, cancel, cancel_flag_path, "tar.exe")?;
    on_progress(0.98);
    Ok(())
}

fn extract_verified_msi(
    msi_path: &Path,
    staging_dir: &Path,
    cancel: &AtomicBool,
    cancel_flag_path: &Path,
    on_progress: &dyn Fn(f32),
) -> Result<(), EngineDownloadError> {
    check_cancelled_or_flag(cancel, cancel_flag_path)?;
    let abs_msi = std::path::absolute(msi_path)?;
    let abs_staging = std::path::absolute(staging_dir)?;
    let msiexec = system32_exe("msiexec.exe");

    on_progress(0.88);
    let mut target_arg = std::ffi::OsString::from("TARGETDIR=");
    target_arg.push(abs_staging.as_os_str());
    let mut cmd = Command::new(&msiexec);
    cmd.arg("/a").arg(&abs_msi).arg("/qn").arg(target_arg);
    run_hidden_with_cancel(cmd, cancel, cancel_flag_path, "msiexec.exe")?;

    // Remove the redundant MSI copy that `msiexec /a` places at the root of TARGETDIR.
    if let Ok(entries) = std::fs::read_dir(&abs_staging) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("msi"))
            {
                let _ = std::fs::remove_file(p);
            }
        }
    }

    on_progress(0.98);
    Ok(())
}

fn extract_verified_zip(
    zip_path: &Path,
    staging_dir: &Path,
    cancel: &AtomicBool,
    cancel_flag_path: &Path,
    on_progress: &dyn Fn(f32),
) -> Result<(), EngineDownloadError> {
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(BufReader::new(file))
        .map_err(|e| EngineDownloadError::InvalidArchive(format!("corrupt ZIP archive: {e}")))?;

    let total_entries = archive.len();
    let mut total_extracted_bytes: u64 = 0;
    let mut buf = vec![0u8; DOWNLOAD_CHUNK_SIZE];
    let mut last_report = Instant::now();

    for idx in 0..total_entries {
        check_cancelled_or_flag(cancel, cancel_flag_path)?;
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| EngineDownloadError::InvalidArchive(format!("invalid ZIP entry: {e}")))?;

        if entry
            .unix_mode()
            .is_some_and(|mode| (mode & 0o170000) == 0o120000)
        {
            return Err(EngineDownloadError::InvalidArchive(
                "symlink entries are not allowed in engine archives".into(),
            ));
        }

        let raw_name = entry
            .name()
            .map_err(|e| {
                EngineDownloadError::InvalidArchive(format!("invalid ZIP entry name: {e}"))
            })?
            .into_owned();
        let Some(rel_path) = sanitize_relative_archive_path(&raw_name)
            .map_err(EngineDownloadError::InvalidArchive)?
        else {
            continue;
        };

        let target_path = staging_dir.join(rel_path);
        if entry.is_dir() {
            std::fs::create_dir_all(&target_path)?;
        } else {
            if let Some(parent) = target_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let out_file = File::create(&target_path)?;
            let mut writer = BufWriter::new(out_file);
            loop {
                check_cancelled(cancel)?;
                let n = entry.read(&mut buf).map_err(|e| {
                    EngineDownloadError::InvalidArchive(format!(
                        "corrupt ZIP entry stream for {raw_name}: {e}"
                    ))
                })?;
                if n == 0 {
                    break;
                }
                total_extracted_bytes = total_extracted_bytes.saturating_add(n as u64);
                if total_extracted_bytes > MAX_EXTRACTED_BYTES {
                    return Err(EngineDownloadError::InvalidArchive(
                        "archive exceeds maximum permitted extracted size".into(),
                    ));
                }
                writer.write_all(&buf[..n])?;
            }
            writer.flush()?;
        }

        if total_entries > 0
            && (idx + 1 == total_entries || last_report.elapsed() >= PROGRESS_THROTTLE)
        {
            let frac = 0.85 + 0.13 * ((idx + 1) as f32 / total_entries as f32);
            on_progress(frac);
            last_report = Instant::now();
        }
    }

    Ok(())
}

fn check_cancelled_or_flag(
    cancel: &AtomicBool,
    cancel_flag_path: &Path,
) -> Result<(), EngineDownloadError> {
    check_cancelled(cancel)?;
    if cancel_flag_path.exists() {
        return Err(EngineDownloadError::Cancelled);
    }
    Ok(())
}

fn progress_state_file(cache_root: &Path, slug: &str) -> PathBuf {
    cache_root.join(format!(".progress-{slug}.json"))
}

fn cancel_flag_file(cache_root: &Path, slug: &str) -> PathBuf {
    cache_root.join(format!(".cancel-{slug}.flag"))
}

struct DownloadProgressGuard {
    progress_path: PathBuf,
    cancel_path: PathBuf,
    engine: EngineId,
    last_write: Mutex<Option<Instant>>,
}

impl DownloadProgressGuard {
    fn new(cache_root: &Path, engine: EngineId, slug: &str) -> Self {
        let progress_path = progress_state_file(cache_root, slug);
        let cancel_path = cancel_flag_file(cache_root, slug);
        let _ = std::fs::remove_file(&cancel_path);
        Self {
            progress_path,
            cancel_path,
            engine,
            last_write: Mutex::new(None),
        }
    }

    fn publish(&self, fraction: f32) {
        let mut last = self
            .last_write
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = Instant::now();
        if let Some(prev) = *last {
            if fraction < 0.99 && now.duration_since(prev) < EXTERNAL_PROGRESS_INTERVAL {
                return;
            }
        }
        *last = Some(now);
        drop(last);

        let state = ExternalDownloadState {
            engine: self.engine,
            pid: std::process::id(),
            fraction: fraction.clamp(0.0, 1.0),
        };
        if let Ok(json) = serde_json::to_vec(&state) {
            let _ = std::fs::write(&self.progress_path, json);
        }
    }
}

impl Drop for DownloadProgressGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.progress_path);
        let _ = std::fs::remove_file(&self.cancel_path);
    }
}

fn is_process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    // SAFETY: Win32 `OpenProcess` + `GetExitCodeProcess` + `CloseHandle` with owned handle.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut exit_code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut exit_code);
        CloseHandle(handle);
        ok != 0 && exit_code == STILL_ACTIVE as u32
    }
}

struct CrossProcessMutexGuard {
    handle: HANDLE,
}

impl Drop for CrossProcessMutexGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: handle was acquired by this thread via `CreateMutexW` + `WaitForSingleObject`.
            unsafe {
                ReleaseMutex(self.handle);
                CloseHandle(self.handle);
            }
        }
    }
}

fn acquire_cross_process_engine_lock(
    cache_root: &Path,
    slug: &str,
) -> Option<CrossProcessMutexGuard> {
    let mut hasher = Sha256::new();
    hasher.update(cache_root.to_string_lossy().as_bytes());
    let root_tag = &hex::encode(hasher.finalize())[..12];
    let name = format!("Local\\QuickConvert-engine-{root_tag}-{slug}\0");
    let wide: Vec<u16> = name.encode_utf16().collect();

    // SAFETY: `wide` is NUL-terminated UTF-16; handle is released/closed in `Drop`.
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, wide.as_ptr());
        if handle.is_null() {
            return None;
        }
        let wait = WaitForSingleObject(handle, 120_000);
        if wait == 0 || wait == 0x80 {
            Some(CrossProcessMutexGuard { handle })
        } else {
            CloseHandle(handle);
            None
        }
    }
}

/// Validates and normalizes an archive-relative member path, rejecting all Zip-Slip and Windows escape vectors.
fn sanitize_relative_archive_path(raw: &str) -> Result<Option<PathBuf>, String> {
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(format!("absolute archive path not permitted: {raw}"));
    }
    if raw
        .chars()
        .any(|c| c.is_control() || matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err(format!("unsafe characters in archive path: {raw}"));
    }

    let normalized = raw.replace('\\', "/");
    let mut rel = PathBuf::new();
    let mut count = 0usize;

    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(format!("path traversal in archive path: {raw}"));
        }
        if seg.ends_with(['.', ' ']) {
            return Err(format!(
                "trailing dot or space in archive path segment: {raw}"
            ));
        }
        rel.push(seg);
        count += 1;
    }

    if count == 0 {
        Ok(None)
    } else {
        Ok(Some(rel))
    }
}

fn atomic_replace_dir(
    staging_dir: &Path,
    final_dir: &Path,
    cache_root: &Path,
    slug: &str,
) -> io::Result<()> {
    match std::fs::symlink_metadata(final_dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => std::fs::rename(staging_dir, final_dir),
        Ok(_) => {
            let pid = std::process::id();
            let backup_path = loop {
                let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
                let candidate = cache_root.join(format!(".old-{slug}-{pid}-{seq}"));
                match std::fs::symlink_metadata(&candidate) {
                    Ok(_) => continue,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => break candidate,
                    Err(e) => return Err(e),
                }
            };

            std::fs::rename(final_dir, &backup_path)?;
            match std::fs::rename(staging_dir, final_dir) {
                Ok(()) => {
                    remove_path_best_effort(&backup_path);
                    Ok(())
                }
                Err(err) => {
                    let _ = std::fs::rename(&backup_path, final_dir);
                    Err(err)
                }
            }
        }
        Err(e) => Err(e),
    }
}

fn remove_path_best_effort(path: &Path) {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.is_dir() {
            let _ = std::fs::remove_dir_all(path);
        } else {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn dir_size_bytes(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total: u64 = 0;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_file() {
            total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
        } else if file_type.is_dir() {
            total = total.saturating_add(dir_size_bytes(&entry.path()));
        }
    }
    total
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), EngineDownloadError> {
    if cancel.load(Ordering::Relaxed) {
        Err(EngineDownloadError::Cancelled)
    } else {
        Ok(())
    }
}

fn engine_slug(id: EngineId) -> &'static str {
    match id {
        EngineId::Builtin => "builtin",
        EngineId::MsOffice => "ms_office",
        EngineId::Ffmpeg => "ffmpeg",
        EngineId::LibreOffice => "libreoffice",
        EngineId::PdfRenderer => "pdf_renderer",
        EngineId::ImageMagick => "imagemagick",
    }
}

struct TempFileGuard {
    path: PathBuf,
}

impl TempFileGuard {
    fn new_in(dir: &Path, prefix: &str, ext: &str) -> io::Result<(Self, File)> {
        let pid = std::process::id();
        loop {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = dir.join(format!("{prefix}-{pid}-{seq}.{ext}"));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(file) => return Ok((Self { path: candidate }, file)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

struct TempDirGuard {
    path: PathBuf,
    active: bool,
}

impl TempDirGuard {
    fn new_in(dir: &Path, prefix: &str) -> io::Result<Self> {
        let pid = std::process::id();
        loop {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = dir.join(format!("{prefix}-{pid}-{seq}"));
            match std::fs::create_dir(&candidate) {
                Ok(()) => {
                    return Ok(Self {
                        path: candidate,
                        active: true,
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_manifest_parses_all_expected_engines() {
        let manifest = parse_manifest_json(EMBEDDED_MANIFEST_JSON).unwrap();
        assert_eq!(manifest.version, 1);
        assert_eq!(manifest.engines.len(), 4);
        assert!(manifest.engines.iter().any(|e| e.id == EngineId::Ffmpeg));
        assert!(manifest
            .engines
            .iter()
            .any(|e| e.id == EngineId::LibreOffice));
        assert!(manifest
            .engines
            .iter()
            .any(|e| e.id == EngineId::PdfRenderer));
        assert!(manifest
            .engines
            .iter()
            .any(|e| e.id == EngineId::ImageMagick));
    }

    #[test]
    fn sanitize_relative_archive_path_blocks_traversal_drive_ads_and_control_bytes() {
        assert_eq!(
            sanitize_relative_archive_path("bin/ffmpeg.exe").unwrap(),
            Some(PathBuf::from("bin").join("ffmpeg.exe"))
        );
        assert_eq!(
            sanitize_relative_archive_path("./bin/ffmpeg.exe").unwrap(),
            Some(PathBuf::from("bin").join("ffmpeg.exe"))
        );
        assert_eq!(sanitize_relative_archive_path(".").unwrap(), None);

        for evil in [
            "../escape.exe",
            "bin/../../escape.exe",
            r"..\escape.exe",
            "/abs/escape.exe",
            r"\abs\escape.exe",
            r"\\server\share\evil.exe",
            r"C:\Windows\evil.exe",
            "C:/evil.exe",
            "C:relative.exe",
            "bin/ffmpeg.exe:Zone.Identifier",
            "bad\0name.exe",
            "bad\nname.exe",
            "bad<name>|?*.exe",
            "trailing.",
            "trailing ",
        ] {
            assert!(
                sanitize_relative_archive_path(evil).is_err(),
                "expected rejection for {evil:?}"
            );
        }
    }

    #[test]
    fn default_cache_root_points_to_quickconvert_engines() {
        let root = EngineManager::default_cache_root();
        assert!(root.ends_with(Path::new("QuickConvert").join("engines")));
    }

    #[test]
    fn package_kind_and_7z_extraction_work_cleanly() {
        assert_eq!(
            PackageKind::from_url("https://example.com/a.7z?download=1"),
            PackageKind::SevenZ
        );
        assert_eq!(
            PackageKind::from_url("https://example.com/LibreOffice.MSI"),
            PackageKind::Msi
        );
        assert_eq!(
            PackageKind::from_url("https://example.com/poppler.zip"),
            PackageKind::Zip
        );

        let dir = tempfile::tempdir().unwrap();
        let src_dir = dir.path().join("src");
        std::fs::create_dir_all(src_dir.join("bin")).unwrap();
        std::fs::write(src_dir.join("bin").join("tool.exe"), b"fake-7z-exe").unwrap();

        let archive_7z = dir.path().join("pkg.7z");
        let status = Command::new(system32_exe("tar.exe"))
            .args(["-a", "-cf"])
            .arg(&archive_7z)
            .arg("-C")
            .arg(&src_dir)
            .arg(".")
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .unwrap();
        assert!(status.success(), "tar.exe should create test 7z archive");

        let out_dir = dir.path().join("out");
        std::fs::create_dir_all(&out_dir).unwrap();
        let cancel = AtomicBool::new(false);
        let no_flag = dir.path().join("no_cancel.flag");
        extract_verified_7z(&archive_7z, &out_dir, &cancel, &no_flag, &|_| {}).unwrap();
        assert_eq!(
            std::fs::read(out_dir.join("bin").join("tool.exe")).unwrap(),
            b"fake-7z-exe"
        );

        // Corrupt 7z archive must return InvalidArchive cleanly.
        let corrupt = dir.path().join("bad.7z");
        std::fs::write(&corrupt, b"not-a-7z-archive").unwrap();
        let err = extract_verified_7z(&corrupt, &out_dir, &cancel, &no_flag, &|_| {});
        assert!(matches!(err, Err(EngineDownloadError::InvalidArchive(_))));
    }

    #[test]
    fn active_external_downloads_prunes_dead_pids_and_writes_cancel_flag() {
        let dir = tempfile::tempdir().unwrap();
        let mgr = EngineManager::new(
            dir.path().to_path_buf(),
            "http://127.0.0.1:9/unused.json".into(),
        );
        let stale = ExternalDownloadState {
            engine: EngineId::Ffmpeg,
            pid: 999_999,
            fraction: 0.42,
        };
        std::fs::write(
            progress_state_file(dir.path(), "ffmpeg"),
            serde_json::to_vec(&stale).unwrap(),
        )
        .unwrap();
        let active = mgr.active_external_downloads();
        assert!(active.is_empty());
        assert!(!progress_state_file(dir.path(), "ffmpeg").exists());

        mgr.request_external_cancel(EngineId::Ffmpeg).unwrap();
        assert!(cancel_flag_file(dir.path(), "ffmpeg").exists());
    }
}
