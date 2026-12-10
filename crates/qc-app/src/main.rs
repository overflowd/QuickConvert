#![windows_subsystem = "windows"]

mod cli;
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
    aggregate_invocation, max_parallelism_for, run_batch, BatchConfig, BatchRole,
    NotificationPolicy, Notifier, RegistryMenuManager, ToastKind, TrayAction, TrayHandle,
    WindowsToastNotifier, SHORT_JOB_THRESHOLD_MS,
};
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MessageBoxW, PeekMessageW, TranslateMessage, IDYES, MB_ICONQUESTION,
    MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MSG, PM_REMOVE,
};

const PROGRESS_TOAST_INTERVAL_MS: u64 = 300;

fn main() -> ExitCode {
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
    let manager = RegistryMenuManager::production(RegistryMenuManager::default_tracking_file());
    match manager.unregister() {
        Ok(_) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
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
        VisibilityMode::Silent | VisibilityMode::SystemTray => {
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
        let approx_mb = statuses
            .iter()
            .find(|s| s.spec.id == id)
            .map(|s| s.spec.approx_size_mb)
            .unwrap_or(0);
        let body = catalog
            .t("dialog.download_engine.body")
            .replace("{engine}", engine_short_name(id))
            .replace("{size}", &approx_mb.to_string());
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
                RouterEvent::ConversionProgress(_) => {}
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

    let ui_ok = ui_progress::run_progress_window(title, rx, cancel).is_ok();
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
    let tray = TrayHandle::create_if_enabled(config.visibility, catalog);
    let policy = NotificationPolicy {
        visibility: config.visibility,
        notify_on_short_success: config.notify_on_short_success,
    };
    let notifier = WindowsToastNotifier::default();
    let cancel = Arc::new(AtomicBool::new(false));
    let started = Instant::now();
    let total = paths.len().max(1);
    let completed = AtomicUsize::new(0);
    let engine_was_downloaded = AtomicBool::new(false);
    let progress_toast_shown = AtomicBool::new(false);
    let last_progress_toast_ms = AtomicU64::new(0);

    let execute = || {
        run_batch(paths, max_workers, &cancel, |src| {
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
                                elapsed_ms.max(SHORT_JOB_THRESHOLD_MS),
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
                        let done = completed.load(Ordering::Relaxed);
                        let batch_fraction =
                            ((done as f32) + fraction.clamp(0.0, 1.0)) / total as f32;
                        let force_show = progress_toast_shown.load(Ordering::Relaxed);
                        maybe_notify_progress(
                            &policy,
                            &notifier,
                            &last_progress_toast_ms,
                            &progress_toast_shown,
                            &catalog.t("progress.converting"),
                            batch_fraction,
                            elapsed_ms,
                            force_show,
                        );
                    }
                }
            });

            completed.fetch_add(1, Ordering::Relaxed);
            if res.is_ok() && config.recycle_original {
                let _ = move_to_recycle_bin(src);
            }
            res
        })
    };

    let results = if tray.is_active() {
        match run_with_pump(execute, || {
            pump_win32_messages();
            poll_tray_actions(&tray, &cancel);
            let done_count = completed.load(Ordering::Relaxed);
            tray.set_tooltip(&format!("QuickConvert ({done_count}/{total})"));
        }) {
            Ok(results) => results,
            Err(()) => {
                let elapsed_ms = started.elapsed().as_millis() as u64;
                policy.notify(
                    &notifier,
                    "QuickConvert",
                    &catalog.t("notify.failed"),
                    ToastKind::Error,
                    elapsed_ms,
                );
                return ExitCode::FAILURE;
            }
        }
    } else {
        execute()
    };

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

struct DoneGuard<'a>(&'a AtomicBool);

impl Drop for DoneGuard<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn run_with_pump<T: Send>(
    work: impl FnOnce() -> T + Send,
    mut on_tick: impl FnMut(),
) -> Result<T, ()> {
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            let _guard = DoneGuard(&done);
            work()
        });
        while !done.load(Ordering::Acquire) {
            on_tick();
            std::thread::sleep(Duration::from_millis(25));
        }
        handle.join().map_err(|_| ())
    })
}

fn pump_win32_messages() {
    // SAFETY: `msg` is stack-allocated and `PeekMessageW` processes queued thread messages
    // so `tray-icon` receives mouse and menu events while converting in `SystemTray` mode.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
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
        elapsed_ms.max(SHORT_JOB_THRESHOLD_MS)
    } else {
        elapsed_ms
    };
    let kind = ToastKind::Progress { fraction };
    if !policy.should_emit(kind, effective_elapsed) {
        return;
    }
    let prev = last_toast_ms.load(Ordering::Relaxed);
    let first_emit = !progress_toast_shown.load(Ordering::Relaxed);
    if (first_emit || elapsed_ms.saturating_sub(prev) >= PROGRESS_TOAST_INTERVAL_MS)
        && last_toast_ms
            .compare_exchange(prev, elapsed_ms, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        progress_toast_shown.store(true, Ordering::Relaxed);
        notifier.send("QuickConvert", body, kind);
    }
}

fn poll_tray_actions(tray: &TrayHandle, cancel: &AtomicBool) {
    while let Some(action) = tray.try_recv_action() {
        match action {
            TrayAction::Quit => {
                cancel.store(true, Ordering::Relaxed);
            }
            TrayAction::OpenSettings => {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = Command::new(exe).arg("settings").spawn();
                }
            }
        }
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
    fn done_guard_and_pump_exit_cleanly_when_worker_panics() {
        let done = AtomicBool::new(false);
        let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = DoneGuard(&done);
            panic!("simulated parser panic");
        }));
        assert!(unwind.is_err());
        assert!(
            done.load(Ordering::Acquire),
            "DoneGuard must set flag even when worker unwinds"
        );

        let result: Result<(), ()> = run_with_pump(
            || -> () { panic!("simulated scoped worker panic") },
            || {},
        );
        assert_eq!(result, Err(()));
    }
}
