#![windows_subsystem = "windows"]

mod cli;
mod dwm;
mod icons;
mod smooth_scroll;
mod theme;
mod ui_progress;
mod ui_settings;

use crate::cli::{parse_args, CliCommand};
use crate::ui_progress::ProgressMessage;
use qc_core::config::{AppConfig, VisibilityMode};
use qc_core::converter::{ConversionJob, EngineId};
use qc_core::format::Format;
use qc_core::i18n::LocaleCatalog;
use qc_core::output::{move_to_recycle_bin, ConversionOutput};
use qc_engines::{engine_short_name, EngineManager, EngineRouter, RouterEvent};
use qc_shell::{
    aggregate_invocation, max_parallelism_for, remove_launch_at_startup, run_batch,
    set_launch_at_startup, stop_tray_host, BatchConfig, BatchRole, NotificationPolicy, Notifier,
    RegistryMenuManager, ToastKind, WindowsToastNotifier, PROGRESS_TOAST_THRESHOLD_MS,
    SHORT_JOB_THRESHOLD_MS,
};
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO,
};

const PROGRESS_TOAST_INTERVAL_MS: u64 = 200;

fn main() -> ExitCode {
    if let Ok(exe) = std::env::current_exe() {
        qc_engines::cleanup_stale_update_backup(&exe);
    }

    let command = match parse_args(std::env::args()) {
        Ok(cmd) => cmd,
        Err(_) => return ExitCode::FAILURE,
    };

    match command {
        CliCommand::Settings => {
            if ui_settings::open_settings_window(AppConfig::default_config_path()).is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        CliCommand::Register => run_register(),
        CliCommand::Unregister => run_unregister(),
        CliCommand::Tray => run_tray_host(),
        CliCommand::Convert { target, path } => run_convert(target, path),
    }
}

fn resolve_catalog(config: &AppConfig) -> LocaleCatalog {
    let os_locale = LocaleCatalog::detect_windows_locale();
    LocaleCatalog::resolve(config.language, os_locale.as_deref())
}

/// Formats a target format label for Explorer's right-click submenu and the Settings UI,
/// appending `(FFmpeg required)` / localized equivalent whenever a downloadable engine is missing.
pub(crate) fn format_target_menu_label(
    missing_engine: Option<EngineId>,
    catalog: &LocaleCatalog,
    dst: Format,
) -> String {
    match missing_engine {
        Some(id) => catalog
            .t("menu.requires_engine")
            .replace("{fmt}", dst.display_label())
            .replace("{engine}", engine_short_name(id)),
        None => dst.display_label().to_string(),
    }
}

/// Registers the production `HKCU` cascading context menu using live engine availability
/// so missing Tier 3 engines are annotated on target entries automatically.
pub(crate) fn sync_context_menu_registry(
    config: &AppConfig,
    catalog: &LocaleCatalog,
    engine_manager: Arc<EngineManager>,
) -> Result<usize, String> {
    let exe_path =
        std::env::current_exe().map_err(|e| format!("Failed to locate executable: {e}"))?;
    let router = EngineRouter::new(config, engine_manager);
    let mgr = RegistryMenuManager::production(RegistryMenuManager::default_tracking_file());
    mgr.register_with_target_labels(&exe_path, config, catalog, |src, dst| {
        format_target_menu_label(router.missing_engine_for(src, dst), catalog, dst)
    })
    .map_err(|e| e.to_string())
}

/// Refreshes context menu labels only if the context menu is currently registered.
pub(crate) fn sync_context_menu_if_registered(
    config: &AppConfig,
    catalog: &LocaleCatalog,
    engine_manager: Arc<EngineManager>,
) {
    if RegistryMenuManager::default_tracking_file().is_file() {
        let _ = sync_context_menu_registry(config, catalog, engine_manager);
    }
}

fn run_register() -> ExitCode {
    let config = AppConfig::load_from(&AppConfig::default_config_path());
    let catalog = resolve_catalog(&config);
    let engine_manager = Arc::new(EngineManager::default_manager());
    match sync_context_menu_registry(&config, &catalog, engine_manager) {
        Ok(_) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn run_unregister() -> ExitCode {
    let _ = stop_tray_host();
    let _ = remove_launch_at_startup();
    let manager = RegistryMenuManager::production(RegistryMenuManager::default_tracking_file());
    match manager.unregister() {
        Ok(_) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn run_tray_host() -> ExitCode {
    let config = AppConfig::load_from(&AppConfig::default_config_path());
    let catalog = resolve_catalog(&config);
    qc_shell::run_tray_host(&catalog, || {
        if let Ok(exe) = std::env::current_exe() {
            let _ = Command::new(exe).arg("settings").spawn();
        }
    });
    ExitCode::SUCCESS
}

/// Synchronizes Windows startup registration and the persistent background tray process
/// to match `config.show_tray_icon` and `config.launch_at_startup`.
pub(crate) fn sync_tray_and_startup(config: &AppConfig) -> Result<(), String> {
    let exe_path =
        std::env::current_exe().map_err(|e| format!("Failed to locate executable: {e}"))?;
    let startup_enabled = config.show_tray_icon && config.launch_at_startup;
    set_launch_at_startup(&exe_path, startup_enabled).map_err(|e| e.to_string())?;

    let _ = stop_tray_host();
    if config.show_tray_icon {
        Command::new(&exe_path)
            .arg("tray")
            .spawn()
            .map_err(|e| format!("Failed to start tray host: {e}"))?;
    }
    Ok(())
}

fn run_convert(target: Format, path: PathBuf) -> ExitCode {
    let config = AppConfig::load_from(&AppConfig::default_config_path());
    let catalog = resolve_catalog(&config);

    let paths = match aggregate_invocation(target.extension(), path.clone(), &BatchConfig::default()) {
        Ok(BatchRole::DelegatedToCoordinator) => return ExitCode::SUCCESS,
        Ok(BatchRole::Coordinator(paths)) => paths,
        Err(_) => vec![path],
    };

    let engine_manager = Arc::new(EngineManager::default_manager());
    let router = Arc::new(EngineRouter::new(&config, Arc::clone(&engine_manager)));

    if !confirm_missing_engines(&paths, target, &router, &catalog) {
        return ExitCode::SUCCESS;
    }

    let max_workers = paths
        .iter()
        .find_map(|p| {
            Format::from_path(p).and_then(|src| router.required_engine(src, target).ok())
        })
        .map_or(1, max_parallelism_for);

    match config.visibility {
        VisibilityMode::TaskbarProgress => {
            run_with_progress_window(paths, target, max_workers, &config, catalog, router)
        }
        VisibilityMode::Silent => {
            run_headless_batch(paths, target, max_workers, &config, &catalog, &router)
        }
    }
}

/// Collects missing Tier 3 engines required for `paths -> target` that are not already downloading.
fn collect_missing_engines_to_confirm(
    paths: &[PathBuf],
    target: Format,
    router: &EngineRouter,
) -> Vec<EngineId> {
    let active_downloads = router.engine_manager().active_external_downloads();
    let mut missing = Vec::new();
    for p in paths {
        let Some(src) = Format::from_path(p) else {
            continue;
        };
        if let Some(id) = router.missing_engine_for(src, target) {
            if !active_downloads.contains_key(&id) && !missing.contains(&id) {
                missing.push(id);
            }
        }
    }
    missing
}

fn format_download_engine_prompt(
    catalog: &LocaleCatalog,
    id: EngineId,
    license: &str,
    approx_mb: u32,
) -> String {
    catalog
        .t("dialog.download_engine.body")
        .replace("{engine}", engine_short_name(id))
        .replace("{license}", license)
        .replace("{size}", &approx_mb.to_string())
}

/// Prompts the user before downloading any missing Tier 3 engine triggered from the context menu.
fn confirm_missing_engines(
    paths: &[PathBuf],
    target: Format,
    router: &EngineRouter,
    catalog: &LocaleCatalog,
) -> bool {
    let missing = collect_missing_engines_to_confirm(paths, target, router);
    if missing.is_empty() {
        return true;
    }

    let statuses = router.engine_manager().status_all();
    let title = catalog.t("dialog.download_engine.title");

    for id in missing {
        let spec = statuses.iter().find(|s| s.spec.id == id).map(|s| &s.spec);
        let approx_mb = spec.map(|s| s.approx_size_mb).unwrap_or(0);
        let license = spec.map(|s| s.license.as_str()).unwrap_or("third-party");
        let body = format_download_engine_prompt(catalog, id, license, approx_mb);
        if !prompt_yes_no_dialog(&title, &body) {
            return false;
        }
    }
    true
}

fn prompt_yes_no_dialog(title: &str, body: &str) -> bool {
    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let body_w: Vec<u16> = body.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: Both strings are valid NUL-terminated UTF-16 slices for the duration of the call.
    let choice = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body_w.as_ptr(),
            title_w.as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND | MB_TOPMOST,
        )
    };
    choice == IDYES
}

#[derive(Debug)]
enum ProgressWindowDecision {
    SkipWindow,
    ShowWindow(Vec<ProgressMessage>),
}

/// Buffers progress messages for up to `delay` before deciding whether to open the progress window.
/// Fast clean completions skip opening the window; errors, engine downloads, and longer jobs open it.
fn wait_before_showing_progress_window(
    rx: &mpsc::Receiver<ProgressMessage>,
    delay: Duration,
) -> ProgressWindowDecision {
    let deadline = Instant::now() + delay;
    let mut buffered = Vec::new();
    loop {
        let now = Instant::now();
        if now >= deadline {
            return ProgressWindowDecision::ShowWindow(buffered);
        }
        match rx.recv_timeout(deadline.saturating_duration_since(now)) {
            Ok(msg) => {
                let decision = match &msg {
                    ProgressMessage::AllDone { failed: 0, .. } => Some(true),
                    ProgressMessage::AllDone { .. }
                    | ProgressMessage::EngineDownloading { .. } => Some(false),
                    _ => None,
                };
                buffered.push(msg);
                match decision {
                    Some(true) => return ProgressWindowDecision::SkipWindow,
                    Some(false) => return ProgressWindowDecision::ShowWindow(buffered),
                    None => {}
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout)
            | Err(mpsc::RecvTimeoutError::Disconnected) => {
                return ProgressWindowDecision::ShowWindow(buffered);
            }
        }
    }
}

fn run_with_progress_window(
    paths: Vec<PathBuf>,
    target: Format,
    max_workers: usize,
    config: &AppConfig,
    catalog: LocaleCatalog,
    router: Arc<EngineRouter>,
) -> ExitCode {
    let total = paths.len();
    let quality = config.quality;
    let recycle_original = config.recycle_original;
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let engine_was_downloaded = Arc::new(AtomicBool::new(false));
    let worker_downloaded = Arc::clone(&engine_was_downloaded);
    let worker_router = Arc::clone(&router);
    let (tx, rx) = mpsc::channel();
    let title = catalog.t("progress.title");

    let worker = std::thread::spawn(move || -> bool {
        let _ = tx.send(ProgressMessage::Total(total));
        let item_counter = AtomicUsize::new(0);

        let results = run_batch(paths, max_workers, &worker_cancel, |src| {
            let idx = item_counter.fetch_add(1, Ordering::Relaxed);
            let name = src
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| src.display().to_string());
            let _ = tx.send(ProgressMessage::ItemStarted { index: idx, name });

            let job = ConversionJob {
                source: src.to_path_buf(),
                target,
                quality,
                recycle_original,
            };

            let res = worker_router.convert(&job, &worker_cancel, &|event| match event {
                RouterEvent::EngineDownloadStarted { engine } => {
                    worker_downloaded.store(true, Ordering::Relaxed);
                    let _ = tx.send(ProgressMessage::EngineDownloading {
                        engine,
                        fraction: 0.0,
                    });
                }
                RouterEvent::EngineDownloadProgress { engine, fraction } => {
                    let _ = tx.send(ProgressMessage::EngineDownloading { engine, fraction });
                }
                RouterEvent::ConversionProgress(fraction) => {
                    let _ = tx.send(ProgressMessage::ItemProgress {
                        index: idx,
                        fraction,
                    });
                }
            });

            if res.is_ok() && recycle_original {
                let _ = move_to_recycle_bin(src);
            }

            let _ = tx.send(ProgressMessage::ItemFinished {
                index: idx,
                output: res.as_ref().map(Clone::clone).map_err(|e| e.to_string()),
            });
            res
        });

        let mut succeeded = 0usize;
        let mut failed = 0usize;
        let mut last_output = None;
        for (_, res) in results {
            match res {
                Ok(out) => {
                    succeeded += 1;
                    last_output = Some(output_target_path(&out));
                }
                Err(_) => failed += 1,
            }
        }

        let _ = tx.send(ProgressMessage::AllDone {
            succeeded,
            failed,
            last_output,
        });
        failed == 0
    });

    let ui_ok = if config.show_progress_on_short {
        ui_progress::run_progress_window(title, Vec::new(), rx, cancel).is_ok()
    } else {
        match wait_before_showing_progress_window(
            &rx,
            Duration::from_millis(SHORT_JOB_THRESHOLD_MS),
        ) {
            ProgressWindowDecision::SkipWindow => true,
            ProgressWindowDecision::ShowWindow(buffered) => {
                ui_progress::run_progress_window(title, buffered, rx, cancel).is_ok()
            }
        }
    };
    let worker_ok = worker.join().unwrap_or(false);

    if engine_was_downloaded.load(Ordering::Relaxed) {
        sync_context_menu_if_registered(config, &catalog, Arc::clone(router.engine_manager()));
    }

    if ui_ok && worker_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn run_headless_batch(
    paths: Vec<PathBuf>,
    target: Format,
    max_workers: usize,
    config: &AppConfig,
    catalog: &LocaleCatalog,
    router: &EngineRouter,
) -> ExitCode {
    let policy = NotificationPolicy {
        visibility: config.visibility,
        notify_on_short_success: config.notify_on_short_success,
    };
    let notifier = WindowsToastNotifier::default();
    let cancel = Arc::new(AtomicBool::new(false));
    let started = Instant::now();
    let total = paths.len().max(1);
    let item_counter = AtomicUsize::new(0);
    let completed = AtomicUsize::new(0);
    let batch_progress = BatchProgressTracker::new(total);
    let engine_was_downloaded = AtomicBool::new(false);
    let progress_toast_shown = AtomicBool::new(false);
    let last_progress_toast_ms = AtomicU64::new(0);

    let results = run_batch(paths, max_workers, &cancel, |src| {
        let idx = item_counter.fetch_add(1, Ordering::Relaxed);
        let file_name = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| src.display().to_string());
        let job = ConversionJob {
            source: src.to_path_buf(),
            target,
            quality: config.quality,
            recycle_original: config.recycle_original,
        };

        let res = router.convert(&job, &cancel, &|event| {
            let elapsed_ms = started.elapsed().as_millis() as u64;
            match event {
                RouterEvent::EngineDownloadStarted { engine } => {
                    engine_was_downloaded.store(true, Ordering::Relaxed);
                    let body = catalog
                        .t("notify.downloading_engine")
                        .replace("{engine}", engine_short_name(engine));
                    if !progress_toast_shown.swap(true, Ordering::Relaxed) {
                        last_progress_toast_ms.store(elapsed_ms, Ordering::Relaxed);
                        policy.notify(
                            &notifier,
                            "QuickConvert",
                            &body,
                            ToastKind::Progress { fraction: 0.0 },
                            elapsed_ms.max(PROGRESS_TOAST_THRESHOLD_MS),
                        );
                    }
                }
                RouterEvent::EngineDownloadProgress { engine, fraction } => {
                    let body = catalog
                        .t("notify.downloading_engine")
                        .replace("{engine}", engine_short_name(engine));
                    maybe_notify_progress(
                        &policy,
                        &notifier,
                        &last_progress_toast_ms,
                        &progress_toast_shown,
                        &body,
                        fraction,
                        elapsed_ms,
                        true,
                    );
                }
                RouterEvent::ConversionProgress(fraction) => {
                    batch_progress.update(idx, fraction);
                    let batch_fraction = batch_progress.aggregate();
                    let force_show = progress_toast_shown.load(Ordering::Relaxed);
                    let body = format_conversion_toast_body(
                        &file_name,
                        completed.load(Ordering::Relaxed),
                        total,
                        &catalog.t("progress.converting"),
                    );
                    maybe_notify_progress(
                        &policy,
                        &notifier,
                        &last_progress_toast_ms,
                        &progress_toast_shown,
                        &body,
                        batch_fraction,
                        elapsed_ms,
                        force_show,
                    );
                }
            }
        });

        batch_progress.mark_done(idx);
        let done_now = completed.fetch_add(1, Ordering::Relaxed) + 1;
        if progress_toast_shown.load(Ordering::Relaxed) {
            let elapsed_ms = started.elapsed().as_millis() as u64;
            let body = format_conversion_toast_body(
                &file_name,
                done_now,
                total,
                &catalog.t("progress.converting"),
            );
            maybe_notify_progress(
                &policy,
                &notifier,
                &last_progress_toast_ms,
                &progress_toast_shown,
                &body,
                batch_progress.aggregate(),
                elapsed_ms,
                true,
            );
        }
        if res.is_ok() && config.recycle_original {
            let _ = move_to_recycle_bin(src);
        }
        res
    });

    if engine_was_downloaded.load(Ordering::Relaxed) {
        sync_context_menu_if_registered(config, catalog, Arc::clone(router.engine_manager()));
    }

    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut first_error = None;
    for (_, res) in results {
        match res {
            Ok(_) => succeeded += 1,
            Err(err) => {
                failed += 1;
                if first_error.is_none() {
                    first_error = Some(err.to_string());
                }
            }
        }
    }

    let mut elapsed_ms = started.elapsed().as_millis() as u64;
    if progress_toast_shown.load(Ordering::Relaxed) {
        elapsed_ms = elapsed_ms.max(SHORT_JOB_THRESHOLD_MS);
    }

    if failed == 0 && succeeded > 0 {
        policy.notify(
            &notifier,
            "QuickConvert",
            &catalog.t("notify.done"),
            ToastKind::Success,
            elapsed_ms,
        );
    } else if failed > 0 {
        let body = match first_error {
            Some(err) => format!("{}: {err}", catalog.t("notify.failed")),
            None => catalog.t("notify.failed"),
        };
        policy.notify(
            &notifier,
            "QuickConvert",
            &body,
            ToastKind::Error,
            elapsed_ms,
        );
    }

    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

struct BatchProgressTracker {
    items: Vec<AtomicU32>,
}

impl BatchProgressTracker {
    fn new(total: usize) -> Self {
        let len = total.max(1);
        let items = (0..len)
            .map(|_| AtomicU32::new(0.0f32.to_bits()))
            .collect();
        Self { items }
    }

    fn update(&self, index: usize, fraction: f32) {
        let Some(slot) = self.items.get(index) else {
            return;
        };
        if !fraction.is_finite() {
            let _ = slot.compare_exchange(
                0.0f32.to_bits(),
                f32::NAN.to_bits(),
                Ordering::Relaxed,
                Ordering::Relaxed,
            );
            return;
        }
        let clamped = fraction.clamp(0.0, 1.0);
        let mut cur_bits = slot.load(Ordering::Relaxed);
        loop {
            let cur = f32::from_bits(cur_bits);
            let next = if cur.is_finite() {
                cur.max(clamped)
            } else {
                clamped
            };
            let next_bits = next.to_bits();
            if next_bits == cur_bits {
                return;
            }
            match slot.compare_exchange_weak(
                cur_bits,
                next_bits,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return,
                Err(actual) => cur_bits = actual,
            }
        }
    }

    fn mark_done(&self, index: usize) {
        if let Some(slot) = self.items.get(index) {
            slot.store(1.0f32.to_bits(), Ordering::Relaxed);
        }
    }

    fn aggregate(&self) -> f32 {
        if self.items.len() == 1 {
            return f32::from_bits(self.items[0].load(Ordering::Relaxed));
        }
        let sum: f32 = self
            .items
            .iter()
            .map(|slot| {
                let v = f32::from_bits(slot.load(Ordering::Relaxed));
                if v.is_finite() {
                    v.clamp(0.0, 1.0)
                } else {
                    0.0
                }
            })
            .sum();
        (sum / self.items.len() as f32).clamp(0.0, 1.0)
    }
}

fn format_conversion_toast_body(
    file_name: &str,
    done: usize,
    total: usize,
    converting_label: &str,
) -> String {
    if total <= 1 {
        format!("{file_name}\n{converting_label}")
    } else {
        let shown = done.min(total);
        format!("{file_name} ({shown}/{total})\n{converting_label}")
    }
}

#[allow(clippy::too_many_arguments)]
fn maybe_notify_progress(
    policy: &NotificationPolicy,
    notifier: &dyn Notifier,
    last_toast_ms: &AtomicU64,
    progress_toast_shown: &AtomicBool,
    body: &str,
    fraction: f32,
    elapsed_ms: u64,
    force_show: bool,
) {
    let effective_elapsed = if force_show {
        elapsed_ms.max(PROGRESS_TOAST_THRESHOLD_MS)
    } else {
        elapsed_ms
    };
    let kind = ToastKind::Progress { fraction };
    if !policy.should_emit(kind, effective_elapsed) {
        return;
    }
    let first_emit = !progress_toast_shown.load(Ordering::Relaxed);
    let is_final = fraction.is_finite() && fraction >= 1.0 && !first_emit;
    if is_final {
        last_toast_ms.store(elapsed_ms, Ordering::Relaxed);
        notifier.send("QuickConvert", body, kind);
        return;
    }
    let prev = last_toast_ms.load(Ordering::Relaxed);
    if (first_emit || elapsed_ms.saturating_sub(prev) >= PROGRESS_TOAST_INTERVAL_MS)
        && last_toast_ms
            .compare_exchange(prev, elapsed_ms, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        progress_toast_shown.store(true, Ordering::Relaxed);
        notifier.send("QuickConvert", body, kind);
    }
}

fn output_target_path(output: &ConversionOutput) -> PathBuf {
    match output {
        ConversionOutput::SingleFile(path) => path.clone(),
        ConversionOutput::Directory { dir, files } => {
            files.first().cloned().unwrap_or_else(|| dir.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qc_core::config::LanguageMode;

    #[test]
    fn headless_batch_converts_files_in_silent_mode_without_ui() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("sample.json");
        std::fs::write(&src, br#"{"name":"QuickConvert","ok":true}"#).unwrap();

        let config = AppConfig {
            visibility: VisibilityMode::Silent,
            language: LanguageMode::English,
            ..Default::default()
        };
        let catalog = LocaleCatalog::resolve(config.language, None);
        let manager = Arc::new(EngineManager::new(
            dir.path().join("engines"),
            "http://127.0.0.1:0/engines.json".to_string(),
        ));
        let router = EngineRouter::new(&config, manager);

        let code = run_headless_batch(
            vec![src],
            Format::Yaml,
            2,
            &config,
            &catalog,
            &router,
        );
        assert_eq!(code, ExitCode::SUCCESS);
        let out_yaml = dir.path().join("sample.yaml");
        assert!(out_yaml.is_file());
        let text = std::fs::read_to_string(out_yaml).unwrap();
        assert!(text.contains("QuickConvert"));
    }

    #[test]
    fn format_download_engine_prompt_includes_engine_license_and_size() {
        let en = LocaleCatalog::resolve(LanguageMode::English, None);
        let tr = LocaleCatalog::resolve(LanguageMode::Turkish, None);

        let en_body = format_download_engine_prompt(&en, EngineId::Ffmpeg, "GPL-3.0", 35);
        assert!(en_body.contains("FFmpeg"));
        assert!(en_body.contains("GPL-3.0"));
        assert!(en_body.contains("35"));
        assert!(!en_body.contains("{license}"));

        let tr_body = format_download_engine_prompt(&tr, EngineId::PdfRenderer, "GPL-2.0-or-later", 42);
        assert!(tr_body.contains("Poppler"));
        assert!(tr_body.contains("GPL-2.0-or-later"));
        assert!(tr_body.contains("42"));
        assert!(!tr_body.contains("{license}"));
    }

    #[test]
    fn format_target_menu_label_annotates_missing_engine_in_en_and_tr() {
        let en = LocaleCatalog::resolve(LanguageMode::English, None);
        let tr = LocaleCatalog::resolve(LanguageMode::Turkish, None);

        assert_eq!(format_target_menu_label(None, &en, Format::Png), "PNG");
        assert_eq!(
            format_target_menu_label(Some(EngineId::Ffmpeg), &en, Format::Mp3),
            "MP3 (FFmpeg required)"
        );
        assert_eq!(
            format_target_menu_label(Some(EngineId::Ffmpeg), &tr, Format::Mp3),
            "MP3 (FFmpeg gerekir)"
        );
    }

    #[test]
    fn collect_missing_engines_detects_uninstalled_tier3_and_skips_tier1() {
        let dir = tempfile::tempdir().unwrap();
        let config = AppConfig::default();
        let manager = Arc::new(EngineManager::new(
            dir.path().join("engines"),
            "http://127.0.0.1:0/engines.json".to_string(),
        ));
        let router = EngineRouter::new(&config, manager);

        let missing_media = collect_missing_engines_to_confirm(
            &[PathBuf::from("clip1.mp4"), PathBuf::from("clip2.mp4")],
            Format::Mp3,
            &router,
        );
        assert_eq!(missing_media, vec![EngineId::Ffmpeg]);

        let missing_builtin = collect_missing_engines_to_confirm(
            &[PathBuf::from("photo.jpg")],
            Format::Png,
            &router,
        );
        assert!(missing_builtin.is_empty());
    }

    #[test]
    fn batch_progress_tracker_is_monotonic_for_parallel_items_and_preserves_single_indeterminate() {
        let single = BatchProgressTracker::new(1);
        single.update(0, f32::NAN);
        assert!(single.aggregate().is_nan());
        // Finite update replaces indeterminate cleanly.
        single.update(0, 0.35);
        assert!((single.aggregate() - 0.35).abs() < 1e-5);
        // Late indeterminate heartbeat must not overwrite finite progress.
        single.update(0, f32::NAN);
        assert!((single.aggregate() - 0.35).abs() < 1e-5);

        let parallel = BatchProgressTracker::new(2);
        parallel.update(0, 0.8);
        assert!((parallel.aggregate() - 0.4).abs() < 1e-5);
        // Second worker starting at 0.1 increases total to 0.45 instead of regressing to 0.05.
        parallel.update(1, 0.1);
        assert!((parallel.aggregate() - 0.45).abs() < 1e-5);
        parallel.mark_done(0);
        parallel.mark_done(1);
        assert!((parallel.aggregate() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn maybe_notify_progress_emits_at_threshold_and_never_drops_final_100_percent() {
        use std::sync::Mutex;

        struct RecordingNotifier(Mutex<Vec<ToastKind>>);
        impl Notifier for RecordingNotifier {
            fn send(&self, _title: &str, _body: &str, kind: ToastKind) {
                self.0.lock().unwrap().push(kind);
            }
        }

        let notifier = RecordingNotifier(Mutex::new(Vec::new()));
        let policy = NotificationPolicy {
            visibility: VisibilityMode::Silent,
            notify_on_short_success: false,
        };
        let last_ms = AtomicU64::new(0);
        let shown = AtomicBool::new(false);

        // Before 400ms threshold: suppressed.
        maybe_notify_progress(&policy, &notifier, &last_ms, &shown, "a.mp4\nConverting", 0.05, 200, false);
        assert!(notifier.0.lock().unwrap().is_empty());

        // At 400ms threshold: emitted immediately.
        maybe_notify_progress(&policy, &notifier, &last_ms, &shown, "a.mp4\nConverting", 0.10, 400, false);
        assert_eq!(notifier.0.lock().unwrap().len(), 1);

        // 50ms later (within throttle window): intermediate update throttled.
        maybe_notify_progress(&policy, &notifier, &last_ms, &shown, "a.mp4\nConverting", 0.25, 450, true);
        assert_eq!(notifier.0.lock().unwrap().len(), 1);

        // 10ms later at 100%: final completion update bypasses throttle so toast reaches 100%.
        maybe_notify_progress(&policy, &notifier, &last_ms, &shown, "a.mp4\nConverting", 1.0, 460, true);
        let recorded = notifier.0.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[1], ToastKind::Progress { fraction: 1.0 });
    }

    #[test]
    fn wait_before_showing_progress_window_skips_fast_success_and_shows_errors_or_slow_jobs() {
        // Fast clean success skips opening the progress window.
        let (tx, rx) = mpsc::channel();
        tx.send(ProgressMessage::Total(1)).unwrap();
        tx.send(ProgressMessage::AllDone {
            succeeded: 1,
            failed: 0,
            last_output: None,
        })
        .unwrap();
        assert!(matches!(
            wait_before_showing_progress_window(&rx, Duration::from_millis(200)),
            ProgressWindowDecision::SkipWindow
        ));

        // Fast failure opens the progress window immediately with buffered messages.
        let (tx, rx) = mpsc::channel();
        tx.send(ProgressMessage::Total(1)).unwrap();
        tx.send(ProgressMessage::AllDone {
            succeeded: 0,
            failed: 1,
            last_output: None,
        })
        .unwrap();
        match wait_before_showing_progress_window(&rx, Duration::from_millis(200)) {
            ProgressWindowDecision::ShowWindow(msgs) => assert_eq!(msgs.len(), 2),
            ProgressWindowDecision::SkipWindow => panic!("fast error must open progress window"),
        }

        // Engine download opens the progress window immediately.
        let (tx, rx) = mpsc::channel();
        tx.send(ProgressMessage::EngineDownloading {
            engine: EngineId::Ffmpeg,
            fraction: 0.0,
        })
        .unwrap();
        match wait_before_showing_progress_window(&rx, Duration::from_millis(200)) {
            ProgressWindowDecision::ShowWindow(msgs) => assert_eq!(msgs.len(), 1),
            ProgressWindowDecision::SkipWindow => {
                panic!("engine download must open progress window")
            }
        }

        // Slow job opens the progress window once the delay elapses.
        let (tx, rx) = mpsc::channel();
        tx.send(ProgressMessage::Total(1)).unwrap();
        let _keep_tx_alive = tx;
        match wait_before_showing_progress_window(&rx, Duration::from_millis(25)) {
            ProgressWindowDecision::ShowWindow(msgs) => assert_eq!(msgs.len(), 1),
            ProgressWindowDecision::SkipWindow => panic!("slow job must open progress window"),
        }
    }
}
