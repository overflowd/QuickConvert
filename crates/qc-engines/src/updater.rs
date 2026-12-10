//! GitHub Releases update checker and in-app self-updater (installer & portable).

use crate::cli_engines::CREATE_NO_WINDOW;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use zip::ZipArchive;

/// Default GitHub Releases API endpoint for QuickConvert.
pub const DEFAULT_RELEASES_API_URL: &str =
    "https://api.github.com/repos/overflowd/QuickConvert/releases";

const CHECK_TIMEOUT: Duration = Duration::from_secs(6);
const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_CHUNK_SIZE: usize = 64 * 1024;
const MAX_API_BYTES: u64 = 2 * 1024 * 1024;
const MAX_UPDATE_BYTES: u64 = 128 * 1024 * 1024;

static UPDATE_SEQ: AtomicU64 = AtomicU64::new(0);

const PORTABLE_SWAP_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$targetPid = [int]$env:QC_PID
$oldExe = $env:QC_OLD_EXE
$newExe = $env:QC_NEW_EXE
for ($i = 0; $i -lt 120; $i++) {
    if (-not (Get-Process -Id $targetPid -ErrorAction SilentlyContinue)) { break }
    Start-Sleep -Milliseconds 250
}
for ($i = 0; $i -lt 20; $i++) {
    try {
        Move-Item -LiteralPath $newExe -Destination $oldExe -Force
        break
    } catch {
        Start-Sleep -Milliseconds 250
    }
}
if (Test-Path -LiteralPath $oldExe) {
    Start-Process -FilePath $oldExe -ArgumentList @('register') -WindowStyle Hidden -Wait
    Start-Process -FilePath $oldExe -ArgumentList @('settings')
}
"#;

/// Metadata for a newer QuickConvert release found on GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseUpdate {
    pub version: String,
    pub tag: String,
    pub release_url: String,
    pub installer_url: Option<String>,
    pub installer_name: Option<String>,
    pub portable_url: Option<String>,
    pub portable_name: Option<String>,
    pub sha256sums_url: Option<String>,
}

/// Outcome of checking GitHub Releases against the running version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckResult {
    UpToDate { current: String },
    Available(ReleaseUpdate),
}

/// How the downloaded update was handed off to finish installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateLaunchKind {
    InstallerStarted,
    PortableHelperStarted,
}

/// Typed errors surfaced during update checks, downloads, or handoff.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("network error: {0}")]
    Network(String),
    #[error("invalid GitHub release response: {0}")]
    InvalidResponse(String),
    #[error("disallowed download URL: {0}")]
    UntrustedUrl(String),
    #[error("release has no compatible Windows x64 update asset")]
    NoCompatibleAsset,
    #[error("SHA-256 mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },
    #[error("update cancelled")]
    Cancelled,
    #[error("failed to launch updater: {0}")]
    LaunchFailed(String),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

/// Parses strict `major.minor.patch` semver tags (with optional leading `v`/`V`).
/// Non-semver tags such as `"engines-v1"` or prereleases return `None`.
pub fn parse_semver(tag: &str) -> Option<(u64, u64, u64)> {
    let trimmed = tag.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let mut parts = stripped.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Returns `true` when `candidate` is strictly newer than `current`.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

/// Queries GitHub Releases for the highest stable `vX.Y.Z` release newer than `current_version`.
pub fn check_for_update(
    current_version: &str,
    api_url: &str,
) -> Result<UpdateCheckResult, UpdateError> {
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(CHECK_TIMEOUT)
        .timeout(CHECK_TIMEOUT)
        .user_agent(format!("QuickConvert/{current_version}"))
        .build()
        .map_err(|e| UpdateError::Network(e.to_string()))?;

    let response = client
        .get(api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|e| UpdateError::Network(e.to_string()))?;

    let status = response.status();
    if !status.is_success() {
        return Err(UpdateError::Network(format!("HTTP {status}")));
    }

    let mut body = Vec::new();
    response
        .take(MAX_API_BYTES + 1)
        .read_to_end(&mut body)
        .map_err(|e| UpdateError::Network(e.to_string()))?;
    if body.len() as u64 > MAX_API_BYTES {
        return Err(UpdateError::InvalidResponse("response too large".into()));
    }

    let releases: Vec<GhRelease> = serde_json::from_slice(&body)
        .map_err(|e| UpdateError::InvalidResponse(e.to_string()))?;

    let mut best: Option<((u64, u64, u64), ReleaseUpdate)> = None;
    for rel in releases {
        if rel.draft || rel.prerelease {
            continue;
        }
        let Some(ver_tuple) = parse_semver(&rel.tag_name) else {
            continue;
        };
        if !is_newer_version(current_version, &rel.tag_name) {
            continue;
        }
        if best.as_ref().is_some_and(|(b, _)| ver_tuple <= *b) {
            continue;
        }

        let mut installer_url = None;
        let mut installer_name = None;
        let mut portable_url = None;
        let mut portable_name = None;
        let mut sha256sums_url = None;

        for asset in rel.assets {
            let lower = asset.name.to_ascii_lowercase();
            if lower.starts_with("quickconvert-setup-") && lower.ends_with(".exe") {
                installer_name = Some(asset.name);
                installer_url = Some(asset.browser_download_url);
            } else if lower.starts_with("quickconvert-") && lower.ends_with("-portable.zip") {
                portable_name = Some(asset.name);
                portable_url = Some(asset.browser_download_url);
            } else if lower == "sha256sums.txt" {
                sha256sums_url = Some(asset.browser_download_url);
            }
        }

        let version = format!("{}.{}.{}", ver_tuple.0, ver_tuple.1, ver_tuple.2);
        best = Some((
            ver_tuple,
            ReleaseUpdate {
                version,
                tag: rel.tag_name,
                release_url: rel.html_url,
                installer_url,
                installer_name,
                portable_url,
                portable_name,
                sha256sums_url,
            },
        ));
    }

    match best {
        Some((_, update)) => Ok(UpdateCheckResult::Available(update)),
        None => Ok(UpdateCheckResult::UpToDate {
            current: current_version.to_string(),
        }),
    }
}

/// Detects whether `current_exe` is an Inno Setup per-user installation vs portable copy.
pub fn is_installed_build(current_exe: &Path) -> bool {
    if let Some(dir) = current_exe.parent() {
        if dir.join("unins000.exe").is_file() {
            return true;
        }
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let expected = PathBuf::from(local_app_data).join("QuickConvert");
            if dir
                .to_string_lossy()
                .eq_ignore_ascii_case(&expected.to_string_lossy())
            {
                return true;
            }
        }
    }
    false
}

/// Downloads the appropriate update asset (installer for installed builds, portable ZIP otherwise),
/// verifies SHA-256 if `SHA256SUMS.txt` is published on the release, and launches the updater.
pub fn download_and_apply_update(
    update: &ReleaseUpdate,
    current_exe: &Path,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<UpdateLaunchKind, UpdateError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(UpdateError::Cancelled);
    }

    let prefer_installer = is_installed_build(current_exe);
    if prefer_installer {
        if let (Some(url), Some(name)) = (&update.installer_url, &update.installer_name) {
            let expected = fetch_optional_checksum(update.sha256sums_url.as_deref(), name)?;
            let dest = std::env::temp_dir().join(format!(
                "QuickConvert-Update-{}-{}.exe",
                update.version,
                std::process::id()
            ));
            download_verified_file(url, &dest, expected.as_deref(), cancel, on_progress)?;
            launch_installer(&dest)?;
            return Ok(UpdateLaunchKind::InstallerStarted);
        }
    }

    if let (Some(url), Some(name)) = (&update.portable_url, &update.portable_name) {
        let expected = fetch_optional_checksum(update.sha256sums_url.as_deref(), name)?;
        let zip_tmp = std::env::temp_dir().join(format!(
            "QuickConvert-Portable-{}-{}.zip",
            update.version,
            std::process::id()
        ));
        let _zip_guard = TempFileCleanup::new(zip_tmp.clone());
        download_verified_file(url, &zip_tmp, expected.as_deref(), cancel, on_progress)?;

        let exe_dir = current_exe
            .parent()
            .ok_or_else(|| UpdateError::LaunchFailed("cannot resolve executable directory".into()))?;
        let staged_exe = exe_dir.join(format!(".quickconvert-update-{}.exe", std::process::id()));
        extract_portable_exe(&zip_tmp, &staged_exe)?;
        launch_portable_swap_helper(current_exe, &staged_exe)?;
        return Ok(UpdateLaunchKind::PortableHelperStarted);
    }

    // Fallback: if portable run has only an installer asset, launch the installer.
    if let (Some(url), Some(name)) = (&update.installer_url, &update.installer_name) {
        let expected = fetch_optional_checksum(update.sha256sums_url.as_deref(), name)?;
        let dest = std::env::temp_dir().join(format!(
            "QuickConvert-Update-{}-{}.exe",
            update.version,
            std::process::id()
        ));
        download_verified_file(url, &dest, expected.as_deref(), cancel, on_progress)?;
        launch_installer(&dest)?;
        return Ok(UpdateLaunchKind::InstallerStarted);
    }

    Err(UpdateError::NoCompatibleAsset)
}

fn validate_download_url(url: &str) -> Result<(), UpdateError> {
    let lower = url.to_ascii_lowercase();
    let allowed = lower.starts_with("https://github.com/overflowd/quickconvert/")
        || lower.starts_with("https://objects.githubusercontent.com/")
        || lower.starts_with("https://release-assets.githubusercontent.com/")
        || lower.starts_with("http://127.0.0.1:")
        || lower.starts_with("http://localhost:");
    if allowed {
        Ok(())
    } else {
        Err(UpdateError::UntrustedUrl(url.to_string()))
    }
}

fn fetch_optional_checksum(
    sums_url: Option<&str>,
    asset_name: &str,
) -> Result<Option<String>, UpdateError> {
    let Some(url) = sums_url else {
        return Ok(None);
    };
    validate_download_url(url)?;

    let client = reqwest::blocking::Client::builder()
        .connect_timeout(CHECK_TIMEOUT)
        .timeout(CHECK_TIMEOUT)
        .user_agent(format!("QuickConvert/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| UpdateError::Network(e.to_string()))?;

    let resp = client
        .get(url)
        .send()
        .map_err(|e| UpdateError::Network(e.to_string()))?;
    if !resp.status().is_success() {
        return Ok(None);
    }
    let mut text = String::new();
    resp.take(64 * 1024)
        .read_to_string(&mut text)
        .map_err(|e| UpdateError::Network(e.to_string()))?;

    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(file) = parts.next() else {
            continue;
        };
        let file = file.trim_start_matches('*');
        if file.eq_ignore_ascii_case(asset_name) && hash.len() == 64 {
            return Ok(Some(hash.to_ascii_lowercase()));
        }
    }
    Ok(None)
}

/// Downloads `url` to `dest` via a staging temp file with cancellation and optional SHA-256 check.
pub fn download_verified_file(
    url: &str,
    dest: &Path,
    expected_sha256: Option<&str>,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<(), UpdateError> {
    validate_download_url(url)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(UpdateError::Cancelled);
    }

    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let seq = UPDATE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".qc-upd-{}-{seq}.tmp", std::process::id()));
    let mut guard = TempFileCleanup::new(tmp.clone());

    let client = reqwest::blocking::Client::builder()
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .timeout(DOWNLOAD_READ_TIMEOUT)
        .user_agent(format!("QuickConvert/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| UpdateError::Network(e.to_string()))?;

    let mut response = client
        .get(url)
        .send()
        .map_err(|e| UpdateError::Network(e.to_string()))?;

    let status = response.status();
    if !status.is_success() {
        return Err(UpdateError::Network(format!("HTTP {status}")));
    }

    let total = response.content_length();
    let file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let mut writer = BufWriter::new(file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; DOWNLOAD_CHUNK_SIZE];
    let mut downloaded: u64 = 0;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(UpdateError::Cancelled);
        }
        let n = response
            .read(&mut buf)
            .map_err(|e| UpdateError::Network(e.to_string()))?;
        if n == 0 {
            break;
        }
        downloaded = downloaded.saturating_add(n as u64);
        if downloaded > MAX_UPDATE_BYTES {
            return Err(UpdateError::InvalidResponse(
                "update asset exceeds safety size cap".into(),
            ));
        }
        writer.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
        if let Some(tot) = total {
            if tot > 0 {
                on_progress((downloaded as f32 / tot as f32).clamp(0.0, 0.98));
            }
        }
    }

    writer.flush()?;
    drop(writer);

    let actual_hash = hex::encode(hasher.finalize());
    if let Some(expected) = expected_sha256 {
        let expected_lower = expected.to_ascii_lowercase();
        if actual_hash != expected_lower {
            return Err(UpdateError::ChecksumMismatch {
                expected: expected_lower,
                actual: actual_hash,
            });
        }
    }

    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    std::fs::rename(&tmp, dest)?;
    guard.disarm();
    on_progress(1.0);
    Ok(())
}

fn extract_portable_exe(zip_path: &Path, dest_exe: &Path) -> Result<(), UpdateError> {
    let file = File::open(zip_path)?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| UpdateError::InvalidResponse(e.to_string()))?;

    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| UpdateError::InvalidResponse(e.to_string()))?;
        let name = entry
            .name()
            .map_err(|e| UpdateError::InvalidResponse(e.to_string()))?
            .replace('\\', "/");
        if name.eq_ignore_ascii_case("quickconvert.exe")
            || name.to_ascii_lowercase().ends_with("/quickconvert.exe")
        {
            let mut out = File::create(dest_exe)?;
            io::copy(&mut entry, &mut out)?;
            out.flush()?;
            return Ok(());
        }
    }

    Err(UpdateError::InvalidResponse(
        "portable archive does not contain quickconvert.exe".into(),
    ))
}

fn launch_installer(installer_path: &Path) -> Result<(), UpdateError> {
    Command::new(installer_path)
        .args(["/SILENT", "/CLOSEAPPLICATIONS", "/RESTARTAPPLICATIONS"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| UpdateError::LaunchFailed(e.to_string()))?;
    Ok(())
}

fn resolve_powershell_path() -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

fn launch_portable_swap_helper(current_exe: &Path, staged_exe: &Path) -> Result<(), UpdateError> {
    let abs_old = std::path::absolute(current_exe)?;
    let abs_new = std::path::absolute(staged_exe)?;
    let ps = resolve_powershell_path();

    Command::new(ps)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            PORTABLE_SWAP_SCRIPT,
        ])
        .env("QC_PID", std::process::id().to_string())
        .env("QC_OLD_EXE", &abs_old)
        .env("QC_NEW_EXE", &abs_new)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| UpdateError::LaunchFailed(e.to_string()))?;
    Ok(())
}

struct TempFileCleanup {
    path: PathBuf,
    armed: bool,
}

impl TempFileCleanup {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileCleanup {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    #[test]
    fn semver_parsing_skips_non_semver_tags_and_compares_numerically() {
        assert_eq!(parse_semver("v0.1.0"), Some((0, 1, 0)));
        assert_eq!(parse_semver("0.10.2"), Some((0, 10, 2)));
        assert_eq!(parse_semver("engines-v1"), None);
        assert_eq!(parse_semver("v0.2.0-beta.1"), None);

        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.2.0", "v0.10.0"));
        assert!(!is_newer_version("0.1.0", "v0.1.0"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
        assert!(!is_newer_version("0.1.0", "engines-v1"));
    }

    #[test]
    fn check_for_update_picks_highest_stable_semver_and_ignores_engines_and_drafts() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let body = r#"[
            {"tag_name":"engines-v1","html_url":"https://github.com/overflowd/QuickConvert/releases/tag/engines-v1","draft":false,"prerelease":false,"assets":[]},
            {"tag_name":"v9.0.0","html_url":"https://github.com/overflowd/QuickConvert/releases/tag/v9.0.0","draft":true,"prerelease":false,"assets":[]},
            {"tag_name":"v0.2.0","html_url":"https://github.com/overflowd/QuickConvert/releases/tag/v0.2.0","draft":false,"prerelease":false,"assets":[
                {"name":"QuickConvert-Setup-0.2.0-x64.exe","browser_download_url":"https://github.com/overflowd/QuickConvert/releases/download/v0.2.0/QuickConvert-Setup-0.2.0-x64.exe"},
                {"name":"QuickConvert-0.2.0-win64-portable.zip","browser_download_url":"https://github.com/overflowd/QuickConvert/releases/download/v0.2.0/QuickConvert-0.2.0-win64-portable.zip"}
            ]},
            {"tag_name":"v0.1.0","html_url":"https://github.com/overflowd/QuickConvert/releases/tag/v0.1.0","draft":false,"prerelease":false,"assets":[]}
        ]"#;

        let handle = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 0 {
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    line.clear();
                }
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).unwrap();
            }
        });

        let url = format!("http://{addr}/releases");
        let avail = check_for_update("0.1.0", &url).unwrap();
        match avail {
            UpdateCheckResult::Available(u) => {
                assert_eq!(u.version, "0.2.0");
                assert_eq!(u.tag, "v0.2.0");
                assert!(u.installer_url.is_some());
                assert!(u.portable_url.is_some());
            }
            other => panic!("expected Available, got {other:?}"),
        }

        let up_to_date = check_for_update("0.2.0", &url).unwrap();
        assert_eq!(
            up_to_date,
            UpdateCheckResult::UpToDate {
                current: "0.2.0".into()
            }
        );
        handle.join().unwrap();
    }

    #[test]
    fn download_verified_file_checks_sha256_and_rejects_untrusted_host() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);

        let untrusted = download_verified_file(
            "https://evil.example.com/setup.exe",
            &dir.path().join("setup.exe"),
            None,
            &cancel,
            &|_| {},
        );
        assert!(matches!(untrusted, Err(UpdateError::UntrustedUrl(_))));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let payload = b"quickconvert-installer-bytes";
        let expected_hash = hex::encode(Sha256::digest(payload));

        let handle = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 0 {
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    line.clear();
                }
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                stream.write_all(header.as_bytes()).unwrap();
                stream.write_all(payload).unwrap();
            }
        });

        let url = format!("http://{addr}/setup.exe");
        let bad = download_verified_file(
            &url,
            &dir.path().join("bad.exe"),
            Some(&"0".repeat(64)),
            &cancel,
            &|_| {},
        );
        assert!(matches!(bad, Err(UpdateError::ChecksumMismatch { .. })));
        assert!(!dir.path().join("bad.exe").exists());

        let ok_path = dir.path().join("ok.exe");
        download_verified_file(&url, &ok_path, Some(&expected_hash), &cancel, &|_| {}).unwrap();
        assert_eq!(std::fs::read(&ok_path).unwrap(), payload);
        handle.join().unwrap();
    }

    #[test]
    fn portable_swap_script_parses_cleanly_in_powershell() {
        let ps = resolve_powershell_path();
        assert!(ps.is_absolute());
        let check = Command::new(&ps)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$e=$null; [void][System.Management.Automation.Language.Parser]::ParseInput($env:QC_SCRIPT, [ref]$null, [ref]$e); if ($e.Count -gt 0) { exit 1 }",
            ])
            .env("QC_SCRIPT", PORTABLE_SWAP_SCRIPT)
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .unwrap();
        assert!(check.success());
    }
}
