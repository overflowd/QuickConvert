use crate::theme::{self, StatusDotKind};
use crate::{
    format_target_menu_label, sync_context_menu_if_registered, sync_context_menu_registry,
    sync_tray_and_startup,
};
use eframe::egui;
use qc_core::config::{AppConfig, LanguageMode, ThemeMode, VideoPreset, VisibilityMode};
use qc_core::converter::EngineId;
use qc_core::format::{
    default_menu_targets, valid_targets, Category, Format, MAX_SUBMENU_ITEMS,
};
use qc_core::i18n::LocaleCatalog;
use qc_engines::{
    check_for_update, download_and_apply_update, EngineManager, EngineRouter, EngineSpec,
    EngineStatus, ExternalDownloadState, InstalledOffice, OfficeDetector, ReleaseUpdate,
    UpdateCheckResult, UpdateLaunchKind, DEFAULT_RELEASES_API_URL,
};
use qc_shell::RegistryMenuManager;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::UI::WindowsAndMessaging::MB_OK;

const EMBEDDED_ICO: &[u8] = include_bytes!("../assets/quickconvert.ico");
const STATUS_INFO_TTL: Duration = Duration::from_secs(4);
const STATUS_ERROR_TTL: Duration = Duration::from_secs(5);
const EXTERNAL_POLL_ACTIVE_INTERVAL: Duration = Duration::from_millis(150);
const EXTERNAL_POLL_IDLE_INTERVAL: Duration = Duration::from_millis(400);
const MODAL_FLASH_STEP_MS: u128 = 70;
const MODAL_FLASH_STEPS: u128 = 4;

/// Returns the maximum number of format target entries allowed in the context submenu
/// while respecting Windows Explorer's 16-item cap.
pub fn max_format_targets_allowed(show_settings_in_menu: bool) -> usize {
    MAX_SUBMENU_ITEMS - if show_settings_in_menu { 2 } else { 1 }
}

/// Validates that `targets` fits within the Explorer 16-item submenu cap.
pub fn validate_menu_selection(
    targets: &[Format],
    show_settings_in_menu: bool,
) -> Result<(), usize> {
    let max_allowed = max_format_targets_allowed(show_settings_in_menu);
    if targets.len() <= max_allowed {
        Ok(())
    } else {
        Err(max_allowed)
    }
}

/// Decodes the embedded 32x32 DIB entry from `assets/quickconvert.ico` for window chrome icons.
pub(crate) fn load_window_icon() -> Option<egui::IconData> {
    if EMBEDDED_ICO.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([EMBEDDED_ICO[4], EMBEDDED_ICO[5]]) as usize;
    if EMBEDDED_ICO.len() < 6 + count * 16 {
        return None;
    }

    for i in 0..count {
        let entry = &EMBEDDED_ICO[6 + i * 16..6 + (i + 1) * 16];
        let w = if entry[0] == 0 { 256usize } else { entry[0] as usize };
        let h = if entry[1] == 0 { 256usize } else { entry[1] as usize };
        let bytes_in_res = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
        let offset = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
        let end = offset.checked_add(bytes_in_res)?;
        let payload = EMBEDDED_ICO.get(offset..end)?;

        // Prefer uncompressed 32-bit BGRA DIB entry (BITMAPINFOHEADER size == 40).
        if payload.len() >= 40
            && u32::from_le_bytes(payload[0..4].try_into().ok()?) == 40
            && u16::from_le_bytes(payload[14..16].try_into().ok()?) == 32
        {
            let pixel_bytes = w * h * 4;
            let pixels = payload.get(40..40 + pixel_bytes)?;
            let mut rgba = Vec::with_capacity(pixel_bytes);
            for y in (0..h).rev() {
                let row = &pixels[y * w * 4..(y + 1) * w * 4];
                for px in row.as_chunks::<4>().0 {
                    rgba.push(px[2]);
                    rgba.push(px[1]);
                    rgba.push(px[0]);
                    rgba.push(px[3]);
                }
            }
            return Some(egui::IconData {
                rgba,
                width: w as u32,
                height: h as u32,
            });
        }
    }
    None
}

/// Opens the `egui` Settings window for configuring QuickConvert.
pub fn open_settings_window(config_path: PathBuf) -> Result<(), String> {
    let config = AppConfig::load_from(&config_path);
    let os_locale = LocaleCatalog::detect_windows_locale();
    let catalog = LocaleCatalog::resolve(config.language, os_locale.as_deref());
    let title = catalog.t("settings.title");

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(title.clone())
        .with_inner_size([680.0, 540.0])
        .with_min_inner_size([560.0, 440.0]);
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        persist_window: false,
        ..Default::default()
    };

    eframe::run_native(
        &title,
        options,
        Box::new(move |cc| {
            theme::install(&cc.egui_ctx, config.theme);
            let mut app = SettingsApp::new(config_path, config, os_locale, catalog);
            app.start_update_check(cc.egui_ctx.clone());
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| format!("failed to open settings window: {e}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    ContextMenu,
    Quality,
    Engines,
}

enum DownloadEvent {
    Progress(f32),
    Finished(Result<PathBuf, String>),
}

struct ActiveDownload {
    fraction: f32,
    cancel: Arc<AtomicBool>,
    rx: Receiver<DownloadEvent>,
    handle: Option<std::thread::JoinHandle<()>>,
}

enum UpdateDownloadEvent {
    Progress(f32),
    Finished(Result<UpdateLaunchKind, String>),
}

enum UpdateState {
    Idle,
    Checking {
        rx: Receiver<Result<UpdateCheckResult, String>>,
        handle: Option<std::thread::JoinHandle<()>>,
    },
    UpToDate,
    Available(ReleaseUpdate),
    Downloading {
        update: ReleaseUpdate,
        fraction: f32,
        cancel: Arc<AtomicBool>,
        rx: Receiver<UpdateDownloadEvent>,
        handle: Option<std::thread::JoinHandle<()>>,
    },
    Error(String),
}

struct StatusBanner {
    text: String,
    is_error: bool,
    expires_at: Instant,
}

struct SettingsApp {
    config_path: PathBuf,
    config: AppConfig,
    os_locale: Option<String>,
    catalog: LocaleCatalog,
    active_tab: SettingsTab,
    selected_source_format: Format,
    engine_manager: Arc<EngineManager>,
    engine_statuses: Vec<EngineStatus>,
    installed_office: InstalledOffice,
    downloads: HashMap<EngineId, ActiveDownload>,
    external_downloads: HashMap<EngineId, ExternalDownloadState>,
    last_external_poll: Instant,
    update_state: UpdateState,
    inspected_engine_source: Option<EngineSpec>,
    copied_source_url_until: Option<Instant>,
    source_modal_flash_started: Option<Instant>,
    status_message: Option<StatusBanner>,
}

impl SettingsApp {
    fn new(
        config_path: PathBuf,
        config: AppConfig,
        os_locale: Option<String>,
        catalog: LocaleCatalog,
    ) -> Self {
        let engine_manager = Arc::new(EngineManager::default_manager());
        let engine_statuses = engine_manager.status_all();
        let external_downloads = engine_manager.active_external_downloads();
        let installed_office = OfficeDetector::detect_installed();
        Self {
            config_path,
            config,
            os_locale,
            catalog,
            active_tab: SettingsTab::General,
            selected_source_format: Format::Jpg,
            engine_manager,
            engine_statuses,
            installed_office,
            downloads: HashMap::new(),
            external_downloads,
            last_external_poll: Instant::now(),
            update_state: UpdateState::Idle,
            inspected_engine_source: None,
            copied_source_url_until: None,
            source_modal_flash_started: None,
            status_message: None,
        }
    }

    fn set_status(&mut self, text: impl Into<String>, is_error: bool) {
        let ttl = if is_error {
            STATUS_ERROR_TTL
        } else {
            STATUS_INFO_TTL
        };
        self.status_message = Some(StatusBanner {
            text: text.into(),
            is_error,
            expires_at: Instant::now() + ttl,
        });
    }

    fn clear_expired_status(&mut self, now: Instant, ctx: Option<&egui::Context>) {
        if let Some(banner) = &self.status_message {
            if now >= banner.expires_at {
                self.status_message = None;
            } else if let Some(ctx) = ctx {
                ctx.request_repaint_after(banner.expires_at.saturating_duration_since(now));
            }
        }
    }

    fn poll_downloads(&mut self, ctx: &egui::Context) {
        let mut finished = Vec::new();
        for (&engine_id, job) in &mut self.downloads {
            loop {
                match job.rx.try_recv() {
                    Ok(DownloadEvent::Progress(frac)) => {
                        job.fraction = frac.clamp(0.0, 1.0);
                    }
                    Ok(DownloadEvent::Finished(res)) => {
                        finished.push((engine_id, res));
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        finished.push((
                            engine_id,
                            Err("download worker exited unexpectedly".to_string()),
                        ));
                        break;
                    }
                }
            }
        }

        let mut any_installed_changed = false;
        if !finished.is_empty() {
            for (engine_id, result) in finished {
                if let Some(mut dl) = self.downloads.remove(&engine_id) {
                    if let Some(handle) = dl.handle.take() {
                        let _ = handle.join();
                    }
                }
                match result {
                    Ok(_) => {
                        any_installed_changed = true;
                        let installed = self.catalog.t("settings.engines.installed");
                        self.set_status(
                            format!("{}: {installed}", engine_id_label(engine_id)),
                            false,
                        );
                    }
                    Err(err) => {
                        self.set_status(format!("{}: {err}", engine_id_label(engine_id)), true);
                    }
                }
            }
            self.engine_statuses = self.engine_manager.status_all();
        }

        let poll_interval = if !self.external_downloads.is_empty() {
            EXTERNAL_POLL_ACTIVE_INTERVAL
        } else {
            EXTERNAL_POLL_IDLE_INTERVAL
        };
        let now = Instant::now();
        if now.duration_since(self.last_external_poll) >= poll_interval {
            self.last_external_poll = now;
            let mut latest = self.engine_manager.active_external_downloads();
            // Do not mirror our own in-process downloads as external downloads.
            latest.retain(|id, _| !self.downloads.contains_key(id));
            let some_external_finished = self
                .external_downloads
                .keys()
                .any(|id| !latest.contains_key(id));
            self.external_downloads = latest;
            if some_external_finished {
                self.engine_statuses = self.engine_manager.status_all();
                any_installed_changed = true;
            }
        }

        if any_installed_changed {
            sync_context_menu_if_registered(
                &self.config,
                &self.catalog,
                Arc::clone(&self.engine_manager),
            );
        }

        if !self.downloads.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(60));
        } else if !self.external_downloads.is_empty() {
            ctx.request_repaint_after(EXTERNAL_POLL_ACTIVE_INTERVAL);
        } else if self.active_tab == SettingsTab::Engines {
            ctx.request_repaint_after(EXTERNAL_POLL_IDLE_INTERVAL);
        }
    }

    fn start_download(&mut self, engine_id: EngineId, ctx: egui::Context) {
        if self.downloads.contains_key(&engine_id) {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_clone = Arc::clone(&cancel);
        let manager = Arc::clone(&self.engine_manager);
        let (tx, rx) = mpsc::channel();

        let handle = std::thread::spawn(move || {
            let res = manager
                .ensure_installed(engine_id, &cancel_clone, &|p| {
                    let _ = tx.send(DownloadEvent::Progress(p));
                    ctx.request_repaint();
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(DownloadEvent::Finished(res));
            ctx.request_repaint();
        });

        self.downloads.insert(
            engine_id,
            ActiveDownload {
                fraction: 0.0,
                cancel,
                rx,
                handle: Some(handle),
            },
        );
    }

    fn start_update_check(&mut self, ctx: egui::Context) {
        if matches!(
            self.update_state,
            UpdateState::Checking { .. } | UpdateState::Downloading { .. }
        ) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let current = env!("CARGO_PKG_VERSION").to_string();
        let handle = std::thread::spawn(move || {
            let res = check_for_update(&current, DEFAULT_RELEASES_API_URL)
                .map_err(|e| e.to_string());
            let _ = tx.send(res);
            ctx.request_repaint();
        });
        self.update_state = UpdateState::Checking {
            rx,
            handle: Some(handle),
        };
    }

    fn start_update_download(&mut self, update: ReleaseUpdate, ctx: egui::Context) {
        let exe_path = match std::env::current_exe() {
            Ok(p) => p,
            Err(err) => {
                self.set_status(format!("Failed to locate executable: {err}"), true);
                return;
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_clone = Arc::clone(&cancel);
        let update_clone = update.clone();
        let (tx, rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            let res = download_and_apply_update(&update_clone, &exe_path, &cancel_clone, &|p| {
                let _ = tx.send(UpdateDownloadEvent::Progress(p));
                ctx.request_repaint();
            })
            .map_err(|e| e.to_string());
            let _ = tx.send(UpdateDownloadEvent::Finished(res));
            ctx.request_repaint();
        });
        self.update_state = UpdateState::Downloading {
            update,
            fraction: 0.0,
            cancel,
            rx,
            handle: Some(handle),
        };
    }

    fn poll_updates(&mut self, ctx: &egui::Context) {
        let mut next_state: Option<UpdateState> = None;
        let mut status_err: Option<String> = None;
        let mut should_close = false;

        match &mut self.update_state {
            UpdateState::Checking { rx, handle } => match rx.try_recv() {
                Ok(Ok(UpdateCheckResult::UpToDate { .. })) => {
                    if let Some(h) = handle.take() {
                        let _ = h.join();
                    }
                    next_state = Some(UpdateState::UpToDate);
                }
                Ok(Ok(UpdateCheckResult::Available(update))) => {
                    if let Some(h) = handle.take() {
                        let _ = h.join();
                    }
                    next_state = Some(UpdateState::Available(update));
                }
                Ok(Err(err)) => {
                    if let Some(h) = handle.take() {
                        let _ = h.join();
                    }
                    next_state = Some(UpdateState::Error(err));
                }
                Err(TryRecvError::Disconnected) => {
                    if let Some(h) = handle.take() {
                        let _ = h.join();
                    }
                    next_state = Some(UpdateState::Error("update checker exited unexpectedly".into()));
                }
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(120));
                }
            },
            UpdateState::Downloading {
                update,
                fraction,
                rx,
                handle,
                ..
            } => {
                let mut finished: Option<Result<UpdateLaunchKind, String>> = None;
                loop {
                    match rx.try_recv() {
                        Ok(UpdateDownloadEvent::Progress(p)) => {
                            *fraction = p.clamp(0.0, 1.0);
                        }
                        Ok(UpdateDownloadEvent::Finished(res)) => {
                            finished = Some(res);
                            break;
                        }
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            finished = Some(Err("update download worker exited unexpectedly".into()));
                            break;
                        }
                    }
                }
                if let Some(res) = finished {
                    if let Some(h) = handle.take() {
                        let _ = h.join();
                    }
                    match res {
                        Ok(_) => {
                            should_close = true;
                            next_state = Some(UpdateState::Idle);
                        }
                        Err(err) => {
                            let u = update.clone();
                            status_err = Some(format!("Update: {err}"));
                            next_state = Some(UpdateState::Available(u));
                        }
                    }
                } else {
                    ctx.request_repaint_after(Duration::from_millis(60));
                }
            }
            _ => {}
        }

        if let Some(st) = next_state {
            self.update_state = st;
        }
        if let Some(err) = status_err {
            self.set_status(err, true);
        }
        if should_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn cancel_and_join_downloads(&mut self) {
        for dl in self.downloads.values() {
            dl.cancel.store(true, Ordering::Relaxed);
        }
        for (_, mut dl) in self.downloads.drain() {
            if let Some(handle) = dl.handle.take() {
                let _ = handle.join();
            }
        }
        match &mut self.update_state {
            UpdateState::Downloading { cancel, handle, .. } => {
                cancel.store(true, Ordering::Relaxed);
                if let Some(h) = handle.take() {
                    let _ = h.join();
                }
            }
            UpdateState::Checking { handle, .. } => {
                // Checking uses a short HTTP timeout; detach cleanly on immediate close.
                let _ = handle.take();
            }
            _ => {}
        }
    }

    fn custom_key_for(&self, src: Format) -> Option<String> {
        if self.config.custom_targets.contains_key(src.extension()) {
            return Some(src.extension().to_string());
        }
        self.config
            .custom_targets
            .keys()
            .find(|k| Format::from_extension(k) == Some(src))
            .cloned()
    }

    fn current_targets_for(&self, src: Format) -> Vec<Format> {
        let allowed = valid_targets(src);
        let max_allowed = max_format_targets_allowed(self.config.show_settings_in_menu);
        if let Some(entries) = self
            .custom_key_for(src)
            .and_then(|key| self.config.custom_targets.get(&key))
        {
            let mut out = Vec::new();
            for raw in entries {
                if let Some(fmt) = Format::from_extension(raw) {
                    if allowed.contains(&fmt) && !out.contains(&fmt) {
                        out.push(fmt);
                    }
                }
            }
            out
        } else {
            let mut defaults = default_menu_targets(src);
            defaults.truncate(max_allowed);
            defaults
        }
    }

    fn set_targets_for(&mut self, src: Format, targets: Vec<Format>) {
        if let Some(existing_key) = self.custom_key_for(src) {
            self.config.custom_targets.remove(&existing_key);
        }
        let serialized: Vec<String> = targets
            .into_iter()
            .map(|f| f.extension().to_string())
            .collect();
        self.config
            .custom_targets
            .insert(src.extension().to_string(), serialized);
    }

    fn validate_all_custom_targets(&self) -> Result<(), String> {
        for (ext, raw_list) in &self.config.custom_targets {
            let Some(src) = Format::from_extension(ext) else {
                continue;
            };
            let allowed = valid_targets(src);
            let mut resolved = Vec::new();
            for raw in raw_list {
                if let Some(dst) = Format::from_extension(raw) {
                    if allowed.contains(&dst) && !resolved.contains(&dst) {
                        resolved.push(dst);
                    }
                }
            }
            if let Err(max_allowed) =
                validate_menu_selection(&resolved, self.config.show_settings_in_menu)
            {
                return Err(format!(
                    "{}: {} / {} (max {})",
                    src.display_label(),
                    resolved.len(),
                    max_allowed,
                    max_allowed
                ));
            }
        }
        Ok(())
    }

    fn save_and_apply(&mut self) {
        if let Err(err) = self.validate_all_custom_targets() {
            self.set_status(err, true);
            return;
        }

        if !self.config.show_tray_icon {
            self.config.launch_at_startup = false;
        }

        let new_catalog = LocaleCatalog::resolve(self.config.language, self.os_locale.as_deref());
        if let Err(err) = self.config.save_to(&self.config_path) {
            self.set_status(format!("Save failed: {err}"), true);
            return;
        }

        if let Err(err) = sync_context_menu_registry(
            &self.config,
            &new_catalog,
            Arc::clone(&self.engine_manager),
        ) {
            self.set_status(format!("Saved config, registry update failed: {err}"), true);
            return;
        }

        if let Err(err) = sync_tray_and_startup(&self.config) {
            self.set_status(format!("Saved config, tray/startup update failed: {err}"), true);
            return;
        }

        self.catalog = new_catalog;
        let saved = self.catalog.t("settings.status.saved");
        self.set_status(saved, false);
    }

    fn register_menu_now(&mut self) {
        match sync_context_menu_registry(
            &self.config,
            &self.catalog,
            Arc::clone(&self.engine_manager),
        ) {
            Ok(count) => {
                let registered = self.catalog.t("settings.status.registered");
                self.set_status(format!("{registered} ({count})"), false);
            }
            Err(err) => {
                self.set_status(format!("Register failed: {err}"), true);
            }
        }
    }

    fn unregister_menu_now(&mut self) {
        let mgr = RegistryMenuManager::production(RegistryMenuManager::default_tracking_file());
        match mgr.unregister() {
            Ok(_) => {
                let unregistered = self.catalog.t("settings.status.unregistered");
                self.set_status(unregistered, false);
            }
            Err(err) => {
                self.set_status(format!("Unregister failed: {err}"), true);
            }
        }
    }

    fn render_general_tab(&mut self, ui: &mut egui::Ui) {
        let pal = theme::palette(ui);

        theme::sheet_card(ui, |ui| {
            theme::section_header(ui, &self.catalog.t("settings.general.language"), None);
            ui.add_space(4.0);
            ui.radio_value(
                &mut self.config.language,
                LanguageMode::English,
                self.catalog.t("settings.general.lang.english"),
            );
            ui.radio_value(
                &mut self.config.language,
                LanguageMode::Turkish,
                self.catalog.t("settings.general.lang.turkish"),
            );
            ui.radio_value(
                &mut self.config.language,
                LanguageMode::SystemDefault,
                self.catalog.t("settings.general.lang.system"),
            );

            theme::subtle_divider(ui);

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(self.catalog.t("settings.general.theme"))
                        .size(14.0)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut changed = false;
                    changed |= theme::segmented_choice(
                        ui,
                        &mut self.config.theme,
                        ThemeMode::Dark,
                        &self.catalog.t("settings.general.theme.dark"),
                    );
                    changed |= theme::segmented_choice(
                        ui,
                        &mut self.config.theme,
                        ThemeMode::Light,
                        &self.catalog.t("settings.general.theme.light"),
                    );
                    changed |= theme::segmented_choice(
                        ui,
                        &mut self.config.theme,
                        ThemeMode::System,
                        &self.catalog.t("settings.general.theme.system"),
                    );
                    if changed {
                        theme::apply_theme_preference(ui.ctx(), self.config.theme);
                    }
                });
            });
        });

        ui.add_space(10.0);

        theme::sheet_card(ui, |ui| {
            theme::section_header(ui, &self.catalog.t("settings.general.visibility"), None);
            ui.add_space(4.0);
            ui.radio_value(
                &mut self.config.visibility,
                VisibilityMode::Silent,
                self.catalog.t("settings.general.vis.silent"),
            );
            ui.indent("vis_silent_short_indent", |ui| {
                ui.add_enabled(
                    self.config.visibility == VisibilityMode::Silent,
                    egui::Checkbox::new(
                        &mut self.config.notify_on_short_success,
                        self.catalog.t("settings.general.notify_short"),
                    ),
                );
            });
            ui.add_space(2.0);
            ui.radio_value(
                &mut self.config.visibility,
                VisibilityMode::TaskbarProgress,
                self.catalog.t("settings.general.vis.taskbar"),
            );
            ui.indent("vis_progress_short_indent", |ui| {
                ui.add_enabled(
                    self.config.visibility == VisibilityMode::TaskbarProgress,
                    egui::Checkbox::new(
                        &mut self.config.show_progress_on_short,
                        self.catalog.t("settings.general.progress_short"),
                    ),
                );
            });

            theme::subtle_divider(ui);

            if ui
                .checkbox(
                    &mut self.config.show_tray_icon,
                    self.catalog.t("settings.general.show_tray_icon"),
                )
                .changed()
                && !self.config.show_tray_icon
            {
                self.config.launch_at_startup = false;
            }
            ui.indent("tray_startup_indent", |ui| {
                ui.add_enabled(
                    self.config.show_tray_icon,
                    egui::Checkbox::new(
                        &mut self.config.launch_at_startup,
                        self.catalog.t("settings.general.launch_at_startup"),
                    ),
                );
            });

            theme::subtle_divider(ui);

            ui.checkbox(
                &mut self.config.recycle_original,
                self.catalog.t("settings.general.recycle_original"),
            );
            ui.indent("recycle_note_indent", |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(self.catalog.t("settings.general.recycle_note"))
                            .small()
                            .color(pal.text_secondary),
                    )
                    .wrap(),
                );
            });
        });

        ui.add_space(10.0);

        let ctx = ui.ctx().clone();
        let mut req_check = false;
        let mut req_download: Option<ReleaseUpdate> = None;

        theme::sheet_card(ui, |ui| {
            theme::section_header(
                ui,
                &self.catalog.t("settings.general.shell_integration"),
                None,
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .button(self.catalog.t("settings.general.register"))
                    .clicked()
                {
                    self.register_menu_now();
                }
                if ui
                    .button(self.catalog.t("settings.general.unregister"))
                    .clicked()
                {
                    self.unregister_menu_now();
                }
            });

            theme::subtle_divider(ui);

            let version_badge = format!("v{}", env!("CARGO_PKG_VERSION"));
            theme::section_header(
                ui,
                &self.catalog.t("settings.general.updates_heading"),
                None,
            );
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(format!(
                    "{}: {version_badge}",
                    self.catalog.t("settings.general.current_version")
                ))
                .small()
                .color(pal.text_secondary),
            );
            ui.add_space(6.0);

            match &self.update_state {
                UpdateState::Idle => {
                    if ui
                        .button(self.catalog.t("settings.general.check_updates"))
                        .clicked()
                    {
                        req_check = true;
                    }
                }
                UpdateState::Checking { .. } => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            egui::RichText::new(self.catalog.t("settings.general.checking_updates"))
                                .color(pal.text_secondary),
                        );
                    });
                }
                UpdateState::UpToDate => {
                    ui.horizontal(|ui| {
                        if ui
                            .button(self.catalog.t("settings.general.check_updates"))
                            .clicked()
                        {
                            req_check = true;
                        }
                        theme::status_dot(ui, StatusDotKind::Ready);
                        ui.label(
                            egui::RichText::new(self.catalog.t("settings.general.up_to_date"))
                                .color(pal.text_secondary),
                        );
                    });
                }
                UpdateState::Available(update) => {
                    let update_clone = update.clone();
                    ui.horizontal(|ui| {
                        theme::status_dot(ui, StatusDotKind::Ready);
                        ui.label(
                            egui::RichText::new(format!(
                                "{}: v{}",
                                self.catalog.t("settings.general.update_available"),
                                update_clone.version
                            ))
                            .strong()
                            .color(pal.accent_text),
                        );
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if theme::primary_button(
                            ui,
                            &self.catalog.t("settings.general.update_now"),
                        )
                        .clicked()
                        {
                            req_download = Some(update_clone.clone());
                        }
                        if ui
                            .button(self.catalog.t("settings.general.check_updates"))
                            .clicked()
                        {
                            req_check = true;
                        }
                        ui.hyperlink_to(
                            self.catalog.t("settings.general.view_release"),
                            &update_clone.release_url,
                        );
                    });
                }
                UpdateState::Downloading {
                    fraction, cancel, ..
                } => {
                    ui.horizontal(|ui| {
                        theme::status_dot(ui, StatusDotKind::Busy);
                        ui.label(self.catalog.t("settings.general.updating"));
                        theme::progress_bar(ui, *fraction, Some(180.0), false, true);
                        if ui.button(self.catalog.t("settings.engines.cancel")).clicked() {
                            cancel.store(true, Ordering::Relaxed);
                        }
                    });
                }
                UpdateState::Error(err) => {
                    let err_text = err.clone();
                    ui.horizontal(|ui| {
                        if ui
                            .button(self.catalog.t("settings.general.check_updates"))
                            .clicked()
                        {
                            req_check = true;
                        }
                        theme::status_dot(ui, StatusDotKind::Error);
                        ui.label(
                            egui::RichText::new(format!(
                                "{}: {err_text}",
                                self.catalog.t("settings.general.update_failed")
                            ))
                            .small()
                            .color(pal.error),
                        );
                    });
                }
            }
        });

        if req_check {
            self.start_update_check(ctx.clone());
        }
        if let Some(u) = req_download {
            self.start_update_download(u, ctx);
        }
    }

    fn render_context_menu_tab(&mut self, ui: &mut egui::Ui) {
        let pal = theme::palette(ui);

        theme::sheet_card(ui, |ui| {
            theme::section_header(ui, &self.catalog.t("settings.menu.categories"), None);
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(self.catalog.t("settings.menu.categories_hint"))
                        .small()
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                for (cat, key) in [
                    (Category::Image, "settings.cat.image"),
                    (Category::DocumentData, "settings.cat.document"),
                    (Category::AudioVideo, "settings.cat.audio_video"),
                    (Category::Archive, "settings.cat.archive"),
                ] {
                    let mut enabled = self.config.enabled_categories.contains(&cat);
                    if ui.checkbox(&mut enabled, self.catalog.t(key)).changed() {
                        if enabled {
                            if !self.config.enabled_categories.contains(&cat) {
                                self.config.enabled_categories.push(cat);
                            }
                        } else {
                            self.config.enabled_categories.retain(|&c| c != cat);
                        }
                    }
                    ui.add_space(6.0);
                }
            });

            theme::subtle_divider(ui);

            ui.checkbox(
                &mut self.config.show_settings_in_menu,
                self.catalog.t("settings.menu.show_settings"),
            );
        });

        ui.add_space(10.0);

        let src = self.selected_source_format;
        let max_allowed = max_format_targets_allowed(self.config.show_settings_in_menu);
        let mut current = self.current_targets_for(src);
        let mut modified = false;

        theme::sheet_card(ui, |ui| {
            theme::section_header(
                ui,
                &self.catalog.t("settings.menu.targets_heading"),
                None,
            );
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(self.catalog.t("settings.menu.cap_hint"))
                        .small()
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.label(self.catalog.t("settings.menu.source_format"));
                egui::ComboBox::from_id_salt("source_format_combo")
                    .selected_text(src.display_label())
                    .show_ui(ui, |ui| {
                        for &fmt in Format::all() {
                            ui.selectable_value(
                                &mut self.selected_source_format,
                                fmt,
                                format!("{} (.{})", fmt.display_label(), fmt.extension()),
                            );
                        }
                    });

                if let Some(custom_key) = self.custom_key_for(src) {
                    if ui
                        .button(self.catalog.t("settings.menu.reset_format"))
                        .clicked()
                    {
                        self.config.custom_targets.remove(&custom_key);
                        current = self.current_targets_for(src);
                    }
                }
            });

            if current.len() >= max_allowed {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(self.catalog.t("settings.menu.cap_reached"))
                        .small()
                        .color(pal.warning),
                );
            }

            theme::subtle_divider(ui);

            let allowed = valid_targets(src);
            let active_set: BTreeSet<String> = current
                .iter()
                .map(|f| f.extension().to_string())
                .collect();
            let router = EngineRouter::with_installed_office(
                self.config.use_ms_office,
                self.installed_office,
                Arc::clone(&self.engine_manager),
            );
            let target_labels: Vec<(Format, String)> = allowed
                .iter()
                .map(|&dst| {
                    let missing = self.missing_engine_for_ui(&router, src, dst);
                    (dst, format_target_menu_label(missing, &self.catalog, dst))
                })
                .collect();
            let has_engine_hint = target_labels
                .iter()
                .any(|(dst, label)| label.len() > dst.display_label().len());
            let cols = if has_engine_hint { 2 } else { 4 };

            egui::Grid::new(("target_formats_grid", src, cols))
                .num_columns(cols)
                .spacing([18.0, 7.0])
                .show(ui, |ui| {
                    for (idx, (dst, label)) in target_labels.iter().enumerate() {
                        let dst = *dst;
                        let mut checked = active_set.contains(dst.extension());
                        let can_toggle = checked || current.len() < max_allowed;
                        if ui
                            .add_enabled(can_toggle, egui::Checkbox::new(&mut checked, label))
                            .changed()
                        {
                            if checked {
                                let mut candidate = current.clone();
                                if !candidate.contains(&dst) {
                                    candidate.push(dst);
                                }
                                if validate_menu_selection(
                                    &candidate,
                                    self.config.show_settings_in_menu,
                                )
                                .is_ok()
                                {
                                    current = candidate;
                                    modified = true;
                                }
                            } else {
                                current.retain(|&f| f != dst);
                                modified = true;
                            }
                        }
                        if (idx + 1) % cols == 0 {
                            ui.end_row();
                        }
                    }
                });
        });

        if modified {
            self.set_targets_for(src, current);
        }
    }

    fn missing_engine_for_ui(
        &self,
        router: &EngineRouter,
        src: Format,
        dst: Format,
    ) -> Option<EngineId> {
        let id = router.required_engine(src, dst).ok()?;
        match id {
            EngineId::Builtin | EngineId::MsOffice => None,
            EngineId::Ffmpeg
            | EngineId::LibreOffice
            | EngineId::PdfRenderer
            | EngineId::ImageMagick => {
                let installed = self
                    .engine_statuses
                    .iter()
                    .any(|s| s.spec.id == id && s.installed);
                if installed { None } else { Some(id) }
            }
        }
    }

    fn render_quality_tab(&mut self, ui: &mut egui::Ui) {
        let pal = theme::palette(ui);

        theme::sheet_card(ui, |ui| {
            theme::section_header(ui, &self.catalog.t("settings.quality.image"), None);
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(self.catalog.t("settings.quality.image_hint"))
                        .small()
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            theme::slider(ui, &mut self.config.quality.image_quality, 1..=100, "%");
        });

        ui.add_space(10.0);

        theme::sheet_card(ui, |ui| {
            theme::section_header(ui, &self.catalog.t("settings.quality.video"), None);
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(self.catalog.t("settings.quality.video_hint"))
                        .small()
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                theme::segmented_choice(
                    ui,
                    &mut self.config.quality.video_preset,
                    VideoPreset::Fast,
                    &self.catalog.t("settings.quality.video.fast"),
                );
                theme::segmented_choice(
                    ui,
                    &mut self.config.quality.video_preset,
                    VideoPreset::Balanced,
                    &self.catalog.t("settings.quality.video.balanced"),
                );
                theme::segmented_choice(
                    ui,
                    &mut self.config.quality.video_preset,
                    VideoPreset::High,
                    &self.catalog.t("settings.quality.video.high"),
                );
            });
        });

        ui.add_space(10.0);

        theme::sheet_card(ui, |ui| {
            theme::section_header(ui, &self.catalog.t("settings.quality.audio"), None);
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(self.catalog.t("settings.quality.audio_hint"))
                        .small()
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                for kbps in [128u16, 192u16, 320u16] {
                    theme::segmented_choice(
                        ui,
                        &mut self.config.quality.audio_bitrate_kbps,
                        kbps,
                        &format!("{kbps} kbps"),
                    );
                }
            });
        });
    }

    fn render_engines_tab(&mut self, ui: &mut egui::Ui) {
        let pal = theme::palette(ui);

        theme::compact_card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::status_dot(ui, StatusDotKind::Ready);
                ui.label(
                    egui::RichText::new(self.catalog.t("settings.engines.tier1_heading"))
                        .size(14.5)
                        .strong()
                        .color(pal.text_primary),
                );
            });
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(self.catalog.t("settings.engines.tier1_explain"))
                        .small()
                        .color(pal.text_secondary),
                )
                .wrap(),
            );

            theme::subtle_divider(ui);

            ui.label(
                egui::RichText::new(self.catalog.t("settings.engines.office_heading"))
                    .size(14.5)
                    .strong()
                    .color(pal.text_primary),
            );
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(self.catalog.t("settings.engines.tier2_explain"))
                        .small()
                        .color(pal.text_secondary),
                )
                .wrap(),
            );
            ui.add_space(4.0);
            ui.checkbox(
                &mut self.config.use_ms_office,
                self.catalog.t("settings.engines.use_office"),
            );
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                for (name_key, detected) in [
                    ("settings.engines.office_word", self.installed_office.word),
                    ("settings.engines.office_excel", self.installed_office.excel),
                    ("settings.engines.office_ppt", self.installed_office.powerpoint),
                ] {
                    let status_key = if detected {
                        "settings.engines.available"
                    } else {
                        "settings.engines.not_detected"
                    };
                    theme::status_dot(
                        ui,
                        if detected {
                            StatusDotKind::Ready
                        } else {
                            StatusDotKind::NotInstalled
                        },
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "{}: {}",
                            self.catalog.t(name_key),
                            self.catalog.t(status_key)
                        ))
                        .small()
                        .color(if detected {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        }),
                    );
                    ui.add_space(8.0);
                }
            });
        });

        ui.add_space(10.0);
        theme::section_header(ui, &self.catalog.t("settings.engines.tier3_heading"), None);
        ui.add_space(2.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(self.catalog.t("settings.engines.tier3_explain"))
                    .small()
                    .color(pal.text_secondary),
            )
            .wrap(),
        );
        ui.add_space(6.0);

        let mut download_req: Option<EngineId> = None;
        let mut remove_req: Option<EngineId> = None;
        let mut cancel_external_req: Option<EngineId> = None;
        let mut inspect_source_req: Option<EngineSpec> = None;
        let ctx = ui.ctx().clone();

        for status in &self.engine_statuses {
            let local_dl = self.downloads.get(&status.spec.id);
            let ext_dl = self.external_downloads.get(&status.spec.id);
            let is_downloading = local_dl.is_some() || ext_dl.is_some();

            theme::compact_card(ui, |ui| {
                ui.horizontal_top(|ui| {
                    let controls_w = if is_downloading { 220.0 } else { 104.0 };
                    let text_w = (ui.available_width() - controls_w).max(180.0);

                    let text_resp = ui.allocate_ui_with_layout(
                        egui::vec2(text_w, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_max_width(text_w);
                            let dot_kind = if is_downloading {
                                StatusDotKind::Busy
                            } else if status.installed {
                                StatusDotKind::Ready
                            } else {
                                StatusDotKind::NotInstalled
                            };
                            ui.horizontal(|ui| {
                                theme::status_dot(ui, dot_kind);
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} (v{})",
                                        status.spec.display_name, status.spec.version
                                    ))
                                    .strong()
                                    .color(pal.text_primary),
                                );
                            });
                            if let Some(desc_key) = engine_description_key(status.spec.id) {
                                ui.add_space(2.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(self.catalog.t(desc_key))
                                            .small()
                                            .color(pal.text_secondary),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(2.0);
                            }
                            let state_text = if local_dl.is_none() && ext_dl.is_some() {
                                format!(
                                    "{} | {}",
                                    self.catalog.t("settings.engines.downloading_external"),
                                    status.spec.license
                                )
                            } else if status.installed {
                                format!(
                                    "{} — {} | {}",
                                    self.catalog.t("settings.engines.installed"),
                                    format_bytes(status.disk_bytes),
                                    status.spec.license
                                )
                            } else {
                                format!(
                                    "{} (~{} MB) | {}",
                                    self.catalog.t("settings.engines.not_installed"),
                                    status.spec.approx_size_mb,
                                    status.spec.license
                                )
                            };
                            let state_color = if is_downloading {
                                pal.warning
                            } else if status.installed {
                                pal.accent_text
                            } else {
                                pal.text_secondary
                            };
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new(state_text)
                                        .small()
                                        .color(state_color),
                                );
                                let source_btn = ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new(
                                                self.catalog.t("settings.engines.source"),
                                            )
                                            .small()
                                            .color(pal.accent_text),
                                        )
                                        .fill(pal.accent_soft)
                                        .stroke(egui::Stroke::new(1.0, pal.accent_soft_border))
                                        .corner_radius(egui::CornerRadius::same(4))
                                        .min_size(egui::vec2(0.0, 20.0)),
                                    )
                                    .on_hover_text(&status.spec.url);
                                if source_btn.clicked() {
                                    inspect_source_req = Some(status.spec.clone());
                                }
                            });
                        },
                    );

                    let card_h = text_resp
                        .response
                        .rect
                        .height()
                        .max(ui.spacing().interact_size.y);
                    let right_w = ui.available_width().max(0.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(right_w, card_h),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if let Some(dl) = local_dl {
                                if ui
                                    .button(self.catalog.t("settings.engines.cancel"))
                                    .clicked()
                                {
                                    dl.cancel.store(true, Ordering::Relaxed);
                                }
                                theme::progress_bar(ui, dl.fraction, Some(140.0), false, true);
                            } else if let Some(ext) = ext_dl {
                                if ui
                                    .button(self.catalog.t("settings.engines.cancel"))
                                    .clicked()
                                {
                                    cancel_external_req = Some(status.spec.id);
                                }
                                theme::progress_bar(ui, ext.fraction, Some(140.0), false, true);
                            } else if status.installed {
                                if ui
                                    .button(self.catalog.t("settings.engines.remove"))
                                    .clicked()
                                {
                                    remove_req = Some(status.spec.id);
                                }
                            } else if ui
                                .button(self.catalog.t("settings.engines.download"))
                                .clicked()
                            {
                                download_req = Some(status.spec.id);
                            }
                        },
                    );
                });
            });
            ui.add_space(6.0);
        }

        if let Some(spec) = inspect_source_req {
            self.inspected_engine_source = Some(spec);
            self.copied_source_url_until = None;
            self.source_modal_flash_started = None;
        }
        if let Some(engine_id) = download_req {
            self.start_download(engine_id, ctx);
        }
        if let Some(engine_id) = cancel_external_req {
            if let Err(err) = self.engine_manager.request_external_cancel(engine_id) {
                self.set_status(format!("Cancel failed: {err}"), true);
            }
        }
        if let Some(engine_id) = remove_req {
            match self.engine_manager.remove_engine(engine_id) {
                Ok(()) => {
                    self.engine_statuses = self.engine_manager.status_all();
                    self.status_message = None;
                    sync_context_menu_if_registered(
                        &self.config,
                        &self.catalog,
                        Arc::clone(&self.engine_manager),
                    );
                }
                Err(err) => {
                    self.set_status(format!("Remove failed: {err}"), true);
                }
            }
        }
    }

    fn render_engine_source_modal(&mut self, ctx: &egui::Context) {
        let Some(spec) = self.inspected_engine_source.clone() else {
            return;
        };

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.inspected_engine_source = None;
            self.copied_source_url_until = None;
            self.source_modal_flash_started = None;
            return;
        }

        let now = Instant::now();
        let show_copied = match self.copied_source_url_until {
            Some(until) if now < until => {
                ctx.request_repaint_after(until.saturating_duration_since(now));
                true
            }
            Some(_) => {
                self.copied_source_url_until = None;
                false
            }
            None => false,
        };

        // Full-window modal backdrop on Order::Middle blocks interaction with the main window.
        let screen_rect = ctx.content_rect();
        let dark_mode = ctx.global_style().visuals.dark_mode;
        let pal = theme::Palette::for_dark_mode(dark_mode);
        let scrim = egui::Color32::from_black_alpha(if dark_mode { 115 } else { 60 });
        let mut clicked_outside = false;
        egui::Area::new(egui::Id::unique("engine_source_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen_rect.min)
            .show(ctx, |ui| {
                let resp = ui.allocate_response(screen_rect.size(), egui::Sense::click_and_drag());
                ui.painter().rect_filled(screen_rect, 0.0, scrim);
                if resp.hovered() && ctx.input(|i| i.pointer.any_pressed()) {
                    clicked_outside = true;
                }
            });

        if clicked_outside {
            self.source_modal_flash_started = Some(now);
            play_modal_attention_beep();
        }

        let flash_on = match modal_flash_phase(self.source_modal_flash_started, now) {
            Some(on) => {
                ctx.request_repaint_after(Duration::from_millis(20));
                on
            }
            None => {
                self.source_modal_flash_started = None;
                false
            }
        };

        let base_frame = egui::Frame::window(&ctx.global_style()).inner_margin(0);
        let window_frame = if flash_on {
            base_frame.stroke(egui::Stroke::new(1.5, pal.accent))
        } else {
            base_frame
        };

        let mut close_clicked = false;
        let mut copy_clicked = false;
        let modal_w = (screen_rect.width() - 48.0).clamp(320.0, 480.0);
        let title = format!(
            "{} — {}",
            spec.display_name,
            self.catalog.t("settings.engines.source_title")
        );

        egui::Window::new(&title)
            .order(egui::Order::Foreground)
            .title_bar(false)
            .frame(window_frame)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .min_width(modal_w)
            .default_width(modal_w)
            .max_width(modal_w)
            .show(ctx, |ui| {
                let pal = theme::palette(ui);
                let prev_y_spacing = ui.spacing().item_spacing.y;
                ui.spacing_mut().item_spacing.y = 0.0;

                // Custom modal header bar so the close button has crisp hover feedback and exact alignment.
                let header_fill = if flash_on {
                    pal.control_hover
                } else {
                    pal.header_bg
                };
                egui::Frame::new()
                    .fill(header_fill)
                    .corner_radius(egui::CornerRadius {
                        nw: 8,
                        ne: 8,
                        sw: 0,
                        se: 0,
                    })
                    .inner_margin(egui::Margin::symmetric(14, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(&title)
                                    .size(14.5)
                                    .strong()
                                    .color(pal.text_primary),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let (btn_rect, btn_resp) = ui.allocate_exact_size(
                                        egui::vec2(24.0, 24.0),
                                        egui::Sense::click(),
                                    );
                                    let btn_resp =
                                        btn_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                    let hovered = btn_resp.hovered();
                                    let pressed = btn_resp.is_pointer_button_down_on();
                                    let painter = ui.painter();
                                    if hovered || pressed {
                                        painter.rect(
                                            btn_rect,
                                            egui::CornerRadius::same(5),
                                            pal.error_bg,
                                            egui::Stroke::new(1.0, pal.error_border),
                                            egui::StrokeKind::Inside,
                                        );
                                    }
                                    let x_rect = btn_rect.shrink(7.0);
                                    let x_stroke = if hovered || pressed {
                                        egui::Stroke::new(1.6, pal.error)
                                    } else {
                                        egui::Stroke::new(1.3, pal.text_secondary)
                                    };
                                    painter.line_segment(
                                        [x_rect.left_top(), x_rect.right_bottom()],
                                        x_stroke,
                                    );
                                    painter.line_segment(
                                        [x_rect.right_top(), x_rect.left_bottom()],
                                        x_stroke,
                                    );
                                    if btn_resp.clicked() {
                                        close_clicked = true;
                                    }
                                },
                            );
                        });
                    });

                let (div_rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 1.0),
                    egui::Sense::hover(),
                );
                ui.painter().line_segment(
                    [div_rect.left_center(), div_rect.right_center()],
                    egui::Stroke::new(1.0, if flash_on { pal.accent } else { pal.divider }),
                );

                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = prev_y_spacing;
                        ui.set_width(ui.available_width());

                        ui.label(
                            egui::RichText::new(self.catalog.t("settings.engines.source_url"))
                                .small()
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.add_space(3.0);
                        egui::Frame::new()
                            .fill(pal.shell_bg)
                            .stroke(egui::Stroke::new(1.0, pal.border))
                            .corner_radius(egui::CornerRadius::same(6))
                            .inner_margin(egui::Margin::symmetric(8, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&spec.url)
                                            .monospace()
                                            .size(11.5)
                                            .color(pal.text_primary),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            });

                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(self.catalog.t("settings.engines.source_sha256"))
                                .small()
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.add_space(3.0);
                        egui::Frame::new()
                            .fill(pal.shell_bg)
                            .stroke(egui::Stroke::new(1.0, pal.border))
                            .corner_radius(egui::CornerRadius::same(6))
                            .inner_margin(egui::Margin::symmetric(8, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&spec.sha256)
                                            .monospace()
                                            .size(11.5)
                                            .color(pal.text_secondary),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            });

                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui
                                .button(self.catalog.t("settings.engines.open_in_browser"))
                                .clicked()
                            {
                                ui.ctx().open_url(egui::OpenUrl::new_tab(&spec.url));
                            }
                            if ui
                                .button(self.catalog.t("settings.engines.copy_link"))
                                .clicked()
                            {
                                ui.ctx().copy_text(spec.url.clone());
                                copy_clicked = true;
                            }
                            if show_copied {
                                ui.label(
                                    egui::RichText::new(self.catalog.t("settings.engines.copied"))
                                        .small()
                                        .color(pal.accent_text),
                                );
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button(self.catalog.t("settings.close")).clicked() {
                                        close_clicked = true;
                                    }
                                },
                            );
                        });
                    });
            });

        if copy_clicked {
            self.copied_source_url_until = Some(Instant::now() + Duration::from_secs(2));
        }
        if close_clicked {
            self.inspected_engine_source = None;
            self.copied_source_url_until = None;
            self.source_modal_flash_started = None;
        }
    }

    fn render_bottom_actions(&mut self, ui: &mut egui::Ui) -> (egui::Rect, egui::Rect) {
        let pal = theme::palette(ui);
        let row_h = ui.spacing().interact_size.y.max(28.0);
        let row_w = ui.available_width().max(0.0);
        ui.allocate_ui_with_layout(
            egui::vec2(row_w, row_h),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                let close_resp = ui.add(
                    egui::Button::new(self.catalog.t("settings.close"))
                        .min_size(egui::vec2(0.0, 28.0)),
                );
                if close_resp.clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
                let save_resp =
                    theme::primary_button(ui, &self.catalog.t("settings.save_apply"));
                if save_resp.clicked() {
                    self.save_and_apply();
                }

                if let Some(banner) = &self.status_message {
                    let remaining_w = ui.available_width().max(0.0);
                    if remaining_w > 0.0 {
                        ui.allocate_ui_with_layout(
                            egui::vec2(remaining_w, row_h),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_max_width(remaining_w);
                                let text = egui::RichText::new(&banner.text)
                                    .size(12.0)
                                    .color(if banner.is_error {
                                        pal.error
                                    } else {
                                        pal.accent_text
                                    });
                                ui.add(egui::Label::new(text).truncate());
                            },
                        );
                    }
                }

                (close_resp.rect, save_resp.rect)
            },
        )
        .inner
    }
}

impl Drop for SettingsApp {
    fn drop(&mut self) {
        self.cancel_and_join_downloads();
    }
}

impl eframe::App for SettingsApp {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if ui.ctx().input(|i| i.viewport().close_requested()) {
            self.cancel_and_join_downloads();
        }
        self.poll_downloads(ui.ctx());
        self.poll_updates(ui.ctx());
        self.clear_expired_status(Instant::now(), Some(ui.ctx()));

        let pal = theme::palette(ui);

        egui::Panel::top("settings_tabs")
            .frame(theme::header_frame(&pal))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (tab, key) in [
                        (SettingsTab::General, "settings.tab.general"),
                        (SettingsTab::ContextMenu, "settings.tab.menu"),
                        (SettingsTab::Quality, "settings.tab.quality"),
                        (SettingsTab::Engines, "settings.tab.engines"),
                    ] {
                        if theme::nav_tab(ui, self.active_tab == tab, &self.catalog.t(key))
                            .clicked()
                        {
                            self.active_tab = tab;
                        }
                    }

                    if let UpdateState::Available(update) = &self.update_state {
                        let badge = format!(
                            "{}: v{}",
                            self.catalog.t("settings.general.update_available"),
                            update.version
                        );
                        let row_h = ui.spacing().interact_size.y;
                        let rem_w = ui.available_width().max(0.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(rem_w, row_h),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if theme::accent_pill_button(ui, &badge).clicked() {
                                    self.active_tab = SettingsTab::General;
                                }
                            },
                        );
                    }
                });
            });

        egui::Panel::bottom("settings_actions")
            .frame(theme::footer_frame(&pal))
            .show(ui, |ui| {
                self.render_bottom_actions(ui);
            });

        egui::CentralPanel::default()
            .frame(theme::canvas_frame(&pal))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.active_tab {
                        SettingsTab::General => self.render_general_tab(ui),
                        SettingsTab::ContextMenu => self.render_context_menu_tab(ui),
                        SettingsTab::Quality => self.render_quality_tab(ui),
                        SettingsTab::Engines => self.render_engines_tab(ui),
                    });
            });

        self.render_engine_source_modal(ui.ctx());
    }
}

fn engine_id_label(id: EngineId) -> &'static str {
    match id {
        EngineId::Builtin => "Built-in",
        EngineId::MsOffice => "Microsoft Office",
        EngineId::Ffmpeg => "FFmpeg",
        EngineId::LibreOffice => "LibreOffice",
        EngineId::PdfRenderer => "Poppler PDF",
        EngineId::ImageMagick => "ImageMagick",
    }
}

fn engine_description_key(id: EngineId) -> Option<&'static str> {
    match id {
        EngineId::Ffmpeg => Some("settings.engines.desc.ffmpeg"),
        EngineId::LibreOffice => Some("settings.engines.desc.libreoffice"),
        EngineId::PdfRenderer => Some("settings.engines.desc.pdf_renderer"),
        EngineId::ImageMagick => Some("settings.engines.desc.imagemagick"),
        EngineId::Builtin | EngineId::MsOffice => None,
    }
}

fn modal_flash_phase(started: Option<Instant>, now: Instant) -> Option<bool> {
    let started = started?;
    let elapsed_ms = now.saturating_duration_since(started).as_millis();
    let step = elapsed_ms / MODAL_FLASH_STEP_MS;
    if step >= MODAL_FLASH_STEPS {
        None
    } else {
        Some(step.is_multiple_of(2))
    }
}

fn play_modal_attention_beep() {
    // SAFETY: `MessageBeep` takes a Win32 alert sound constant and requires no pointers.
    unsafe {
        MessageBeep(MB_OK);
    }
}

fn format_bytes(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const KB: f64 = 1024.0;
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / MB)
    } else {
        format!("{:.0} KB", bytes as f64 / KB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_menu_selection_enforces_16_item_cap() {
        assert_eq!(max_format_targets_allowed(true), 14);
        assert_eq!(max_format_targets_allowed(false), 15);

        let all_outputs: Vec<Format> = Format::all()
            .iter()
            .copied()
            .filter(|f| !f.is_input_only())
            .collect();
        assert!(all_outputs.len() >= 16);

        let exact_14 = &all_outputs[..14];
        let exact_15 = &all_outputs[..15];
        let over_16 = &all_outputs[..16];

        assert_eq!(validate_menu_selection(exact_14, true), Ok(()));
        assert_eq!(validate_menu_selection(exact_15, true), Err(14));

        assert_eq!(validate_menu_selection(exact_15, false), Ok(()));
        assert_eq!(validate_menu_selection(over_16, false), Err(15));

        let mut cfg = AppConfig::default();
        cfg.custom_targets.insert(
            "jpg".to_string(),
            all_outputs.iter().map(|f| f.extension().to_string()).collect(),
        );
        cfg.show_settings_in_menu = true;
        assert!(
            cfg.effective_menu_targets(Format::Jpg).len() <= max_format_targets_allowed(true)
        );
        cfg.show_settings_in_menu = false;
        assert!(
            cfg.effective_menu_targets(Format::Jpg).len() <= max_format_targets_allowed(false)
        );
    }

    #[test]
    fn embedded_window_icon_decodes_to_rgba() {
        let icon = load_window_icon().expect("embedded quickconvert.ico should decode 32x32 DIB");
        assert_eq!(icon.width, 32);
        assert_eq!(icon.height, 32);
        assert_eq!(icon.rgba.len(), 32 * 32 * 4);
    }

    #[test]
    fn drop_cancels_and_joins_active_download_workers() {
        struct TempPartGuard(PathBuf);
        impl Drop for TempPartGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.json");
        let manager = Arc::new(EngineManager::new(
            dir.path().join("engines"),
            "http://127.0.0.1:9/unused.json".into(),
        ));
        let catalog = LocaleCatalog::resolve(LanguageMode::English, None);

        let mut app = SettingsApp {
            config_path,
            config: AppConfig::default(),
            os_locale: None,
            catalog,
            active_tab: SettingsTab::Engines,
            selected_source_format: Format::Jpg,
            engine_manager: manager,
            engine_statuses: Vec::new(),
            installed_office: InstalledOffice::default(),
            downloads: HashMap::new(),
            external_downloads: HashMap::new(),
            last_external_poll: Instant::now(),
            update_state: UpdateState::Idle,
            inspected_engine_source: None,
            copied_source_url_until: None,
            source_modal_flash_started: None,
            status_message: None,
        };

        let temp_part = dir.path().join(".dl-ffmpeg-test.tmp");
        std::fs::write(&temp_part, b"partial").unwrap();

        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let worker_done = Arc::new(AtomicBool::new(false));
        let worker_done_clone = Arc::clone(&worker_done);
        let (tx, rx) = mpsc::channel();
        let (started_tx, started_rx) = mpsc::channel();
        let worker_part = temp_part.clone();

        let handle = std::thread::spawn(move || {
            let _guard = TempPartGuard(worker_part);
            let _ = started_tx.send(());
            while !worker_cancel.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            let _ = tx.send(DownloadEvent::Finished(Err("download cancelled".into())));
            worker_done_clone.store(true, Ordering::Release);
        });
        started_rx.recv().unwrap();

        app.downloads.insert(
            EngineId::Ffmpeg,
            ActiveDownload {
                fraction: 0.25,
                cancel: Arc::clone(&cancel),
                rx,
                handle: Some(handle),
            },
        );

        drop(app);

        assert!(cancel.load(Ordering::Relaxed));
        assert!(worker_done.load(Ordering::Acquire));
        assert!(
            !temp_part.exists(),
            "worker must exit and drop its temp file guard before SettingsApp::drop returns"
        );
    }

    #[test]
    fn bottom_actions_keep_buttons_visible_with_long_error_message() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Arc::new(EngineManager::new(
            dir.path().join("engines"),
            "http://127.0.0.1:9/unused.json".into(),
        ));
        let mut app = SettingsApp {
            config_path: dir.path().join("config.json"),
            config: AppConfig::default(),
            os_locale: None,
            catalog: LocaleCatalog::resolve(LanguageMode::English, None),
            active_tab: SettingsTab::Engines,
            selected_source_format: Format::Jpg,
            engine_manager: manager,
            engine_statuses: Vec::new(),
            installed_office: InstalledOffice::default(),
            downloads: HashMap::new(),
            external_downloads: HashMap::new(),
            last_external_poll: Instant::now(),
            update_state: UpdateState::Idle,
            inspected_engine_source: None,
            copied_source_url_until: None,
            source_modal_flash_started: None,
            status_message: Some(StatusBanner {
                text: "FFmpeg: checksum mismatch: expected 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef, got fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210".to_string(),
                is_error: true,
                expires_at: Instant::now() + STATUS_ERROR_TTL,
            }),
        };

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(560.0, 440.0),
            )),
            ..Default::default()
        };

        let mut rects = None;
        let mut full_output = ctx.run_ui(raw_input, |ui| {
            egui::Panel::bottom("settings_actions").show(ui, |ui| {
                rects = Some(app.render_bottom_actions(ui));
            });
        });
        full_output.textures_delta.clear();

        let (close_rect, save_rect) = rects.expect("bottom actions must render");
        assert!(
            close_rect.right() <= 560.0,
            "Close button clipped past right edge: {close_rect:?}"
        );
        assert!(
            save_rect.right() <= close_rect.left(),
            "Save & Apply must appear left of Close: save={save_rect:?}, close={close_rect:?}"
        );
        assert!(
            save_rect.left() >= 0.0,
            "Save & Apply clipped past left edge: {save_rect:?}"
        );
    }

    #[test]
    fn bottom_panel_does_not_collapse_central_panel_across_frames() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Arc::new(EngineManager::new(
            dir.path().join("engines"),
            "http://127.0.0.1:9/unused.json".into(),
        ));
        let mut app = SettingsApp {
            config_path: dir.path().join("config.json"),
            config: AppConfig::default(),
            catalog: LocaleCatalog::resolve(LanguageMode::English, None),
            os_locale: None,
            active_tab: SettingsTab::Quality,
            selected_source_format: Format::Jpg,
            engine_manager: manager,
            engine_statuses: Vec::new(),
            installed_office: InstalledOffice::default(),
            downloads: HashMap::new(),
            external_downloads: HashMap::new(),
            last_external_poll: Instant::now(),
            update_state: UpdateState::Idle,
            inspected_engine_source: None,
            copied_source_url_until: None,
            source_modal_flash_started: None,
            status_message: None,
        };

        let ctx = egui::Context::default();
        let mut bottom_rect = egui::Rect::NOTHING;
        let mut central_rect = egui::Rect::NOTHING;
        let mut close_rect = egui::Rect::NOTHING;

        for _ in 0..100 {
            let raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(680.0, 540.0),
                )),
                ..Default::default()
            };
            let mut full_output = ctx.run_ui(raw_input, |ui| {
                egui::Panel::top("settings_tabs").show(ui, |ui| {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut app.active_tab, SettingsTab::General, "General");
                        ui.selectable_value(&mut app.active_tab, SettingsTab::Quality, "Quality");
                    });
                    ui.add_space(4.0);
                });
                let bottom_resp = egui::Panel::bottom("settings_actions").show(ui, |ui| {
                    ui.add_space(4.0);
                    let (c_rect, _) = app.render_bottom_actions(ui);
                    close_rect = c_rect;
                    ui.add_space(4.0);
                });
                bottom_rect = bottom_resp.response.rect;
                let central_resp = egui::CentralPanel::default().show(ui, |ui| {
                    app.render_quality_tab(ui);
                });
                central_rect = central_resp.response.rect;
            });
            full_output.textures_delta.clear();
        }

        assert!(
            bottom_rect.height() < 80.0,
            "bottom action panel expanded and swallowed window: {bottom_rect:?}"
        );
        assert!(
            central_rect.height() > 380.0,
            "central panel collapsed: {central_rect:?}"
        );
        assert!(
            close_rect.bottom() > 490.0,
            "Close button drifted away from bottom edge: {close_rect:?}"
        );
    }

    #[test]
    fn tier3_engines_have_localized_descriptions_in_en_and_tr() {
        let en = LocaleCatalog::resolve(LanguageMode::English, None);
        let tr = LocaleCatalog::resolve(LanguageMode::SystemDefault, Some("tr-TR"));
        for id in [
            EngineId::Ffmpeg,
            EngineId::LibreOffice,
            EngineId::PdfRenderer,
            EngineId::ImageMagick,
        ] {
            let key = engine_description_key(id).expect("Tier 3 engine must have description key");
            let en_text = en.t(key);
            let tr_text = tr.t(key);
            assert_ne!(en_text, key, "missing EN translation for {key}");
            assert_ne!(tr_text, key, "missing TR translation for {key}");
            assert_ne!(en_text, tr_text, "TR translation should differ from EN for {key}");
        }
    }

    #[test]
    fn status_banner_auto_clears_after_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Arc::new(EngineManager::new(
            dir.path().join("engines"),
            "http://127.0.0.1:9/unused.json".into(),
        ));
        let mut app = SettingsApp {
            config_path: dir.path().join("config.json"),
            config: AppConfig::default(),
            os_locale: None,
            catalog: LocaleCatalog::resolve(LanguageMode::English, None),
            active_tab: SettingsTab::Engines,
            selected_source_format: Format::Jpg,
            engine_manager: manager,
            engine_statuses: Vec::new(),
            installed_office: InstalledOffice::default(),
            downloads: HashMap::new(),
            external_downloads: HashMap::new(),
            last_external_poll: Instant::now(),
            update_state: UpdateState::Idle,
            inspected_engine_source: None,
            copied_source_url_until: None,
            source_modal_flash_started: None,
            status_message: None,
        };

        app.set_status("FFmpeg: download cancelled", true);
        assert!(app.status_message.is_some());
        let expires_at = app.status_message.as_ref().unwrap().expires_at;

        app.clear_expired_status(expires_at - Duration::from_millis(50), None);
        assert!(app.status_message.is_some(), "banner should remain before expiry");

        app.clear_expired_status(expires_at + Duration::from_millis(1), None);
        assert!(app.status_message.is_none(), "banner must auto-clear once expired");
    }

    #[test]
    fn engine_cards_stay_compact_across_frames() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Arc::new(EngineManager::new(
            dir.path().join("engines"),
            "http://127.0.0.1:9/unused.json".into(),
        ));
        let statuses = manager.status_all();
        assert_eq!(statuses.len(), 4);
        let mut app = SettingsApp {
            config_path: dir.path().join("config.json"),
            config: AppConfig::default(),
            os_locale: None,
            catalog: LocaleCatalog::resolve(LanguageMode::English, None),
            active_tab: SettingsTab::Engines,
            selected_source_format: Format::Jpg,
            engine_manager: manager,
            engine_statuses: statuses,
            installed_office: InstalledOffice::default(),
            downloads: HashMap::new(),
            external_downloads: HashMap::new(),
            last_external_poll: Instant::now(),
            update_state: UpdateState::Idle,
            inspected_engine_source: None,
            copied_source_url_until: None,
            source_modal_flash_started: None,
            status_message: None,
        };

        let ctx = egui::Context::default();
        let mut content_h_5 = 0.0;
        let mut content_h_10 = 0.0;
        for frame in 0..10 {
            let raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(680.0, 540.0),
                )),
                ..Default::default()
            };
            let mut full_output = ctx.run_ui(raw_input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let resp = ui.vertical(|ui| {
                        app.render_engines_tab(ui);
                    });
                    if frame == 4 {
                        content_h_5 = resp.response.rect.height();
                    }
                    if frame == 9 {
                        content_h_10 = resp.response.rect.height();
                    }
                });
            });
            full_output.textures_delta.clear();
        }
        assert!(
            (content_h_10 - content_h_5).abs() < 1.0 && content_h_10 < 820.0,
            "engines tab cards unexpectedly expanded vertically: frame5={content_h_5}, frame10={content_h_10}"
        );
    }

    #[test]
    fn all_referenced_ui_locale_keys_exist_in_en_and_tr() {
        let en = LocaleCatalog::resolve(LanguageMode::English, None);
        let tr = LocaleCatalog::resolve(LanguageMode::Turkish, None);
        let sources = [
            include_str!("main.rs"),
            include_str!("ui_settings.rs"),
            include_str!("ui_progress.rs"),
        ];
        for src in sources {
            let mut rest = src;
            while let Some(pos) = rest.find(".t(\"") {
                rest = &rest[pos + 4..];
                if let Some(end) = rest.find('"') {
                    let key = &rest[..end];
                    if key.contains('.') {
                        assert_ne!(en.t(key), key, "missing EN locale key: {key}");
                        assert_ne!(tr.t(key), key, "missing TR locale key: {key}");
                    }
                    rest = &rest[end + 1..];
                }
            }
        }
    }

    #[test]
    fn context_menu_target_labels_and_external_download_render_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Arc::new(EngineManager::new(
            dir.path().join("engines"),
            "http://127.0.0.1:9/unused.json".into(),
        ));
        let statuses = manager.status_all();
        let mut external_downloads = HashMap::new();
        external_downloads.insert(
            EngineId::Ffmpeg,
            ExternalDownloadState {
                engine: EngineId::Ffmpeg,
                pid: std::process::id(),
                fraction: 0.42,
            },
        );
        let mut app = SettingsApp {
            config_path: dir.path().join("config.json"),
            config: AppConfig::default(),
            os_locale: None,
            catalog: LocaleCatalog::resolve(LanguageMode::English, None),
            active_tab: SettingsTab::ContextMenu,
            selected_source_format: Format::Mp4,
            engine_manager: Arc::clone(&manager),
            engine_statuses: statuses,
            installed_office: InstalledOffice::default(),
            downloads: HashMap::new(),
            external_downloads,
            last_external_poll: Instant::now(),
            update_state: UpdateState::Idle,
            inspected_engine_source: None,
            copied_source_url_until: None,
            source_modal_flash_started: None,
            status_message: None,
        };

        let router = EngineRouter::with_installed_office(
            app.config.use_ms_office,
            app.installed_office,
            Arc::clone(&manager),
        );
        assert_eq!(
            app.missing_engine_for_ui(&router, Format::Mp4, Format::Mp3),
            Some(EngineId::Ffmpeg)
        );
        assert_eq!(
            app.missing_engine_for_ui(&router, Format::Jpg, Format::Png),
            None
        );

        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(560.0, 440.0),
            )),
            ..Default::default()
        };
        let mut full_output = ctx.run_ui(raw_input.clone(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                app.render_context_menu_tab(ui);
            });
        });
        full_output.textures_delta.clear();

        let mut full_output_engines = ctx.run_ui(raw_input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                app.render_engines_tab(ui);
            });
        });
        full_output_engines.textures_delta.clear();
    }

    #[test]
    fn all_tabs_render_cleanly_in_light_and_dark_themes() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Arc::new(EngineManager::new(
            dir.path().join("engines"),
            "http://127.0.0.1:9/unused.json".into(),
        ));
        let statuses = manager.status_all();

        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let ctx = egui::Context::default();
            theme::install(&ctx, mode);
            let mut app = SettingsApp {
                config_path: dir.path().join("config.json"),
                config: AppConfig {
                    theme: mode,
                    ..Default::default()
                },
                os_locale: None,
                catalog: LocaleCatalog::resolve(LanguageMode::Turkish, None),
                active_tab: SettingsTab::General,
                selected_source_format: Format::Jpg,
                engine_manager: Arc::clone(&manager),
                engine_statuses: statuses.clone(),
                installed_office: InstalledOffice {
                    word: true,
                    excel: false,
                    powerpoint: true,
                },
                downloads: HashMap::new(),
                external_downloads: HashMap::new(),
                last_external_poll: Instant::now(),
                update_state: UpdateState::UpToDate,
                inspected_engine_source: None,
                copied_source_url_until: None,
                source_modal_flash_started: None,
                status_message: None,
            };

            for tab in [
                SettingsTab::General,
                SettingsTab::ContextMenu,
                SettingsTab::Quality,
                SettingsTab::Engines,
            ] {
                app.active_tab = tab;
                let raw_input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(680.0, 540.0),
                    )),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(raw_input, |ui| {
                    let pal = theme::palette(ui);
                    egui::Panel::bottom("settings_actions")
                        .frame(theme::footer_frame(&pal))
                        .show(ui, |ui| {
                            app.render_bottom_actions(ui);
                        });
                    egui::CentralPanel::default()
                        .frame(theme::canvas_frame(&pal))
                        .show(ui, |ui| match app.active_tab {
                            SettingsTab::General => app.render_general_tab(ui),
                            SettingsTab::ContextMenu => app.render_context_menu_tab(ui),
                            SettingsTab::Quality => app.render_quality_tab(ui),
                            SettingsTab::Engines => app.render_engines_tab(ui),
                        });
                    app.inspected_engine_source = statuses.first().map(|s| s.spec.clone());
                    app.render_engine_source_modal(ui.ctx());
                });
                out.textures_delta.clear();
            }
        }
    }

    #[test]
    fn modal_flash_phase_blinks_twice_then_stops() {
        let t0 = Instant::now();
        assert_eq!(modal_flash_phase(None, t0), None);
        assert_eq!(modal_flash_phase(Some(t0), t0), Some(true));
        assert_eq!(
            modal_flash_phase(Some(t0), t0 + Duration::from_millis(70)),
            Some(false)
        );
        assert_eq!(
            modal_flash_phase(Some(t0), t0 + Duration::from_millis(140)),
            Some(true)
        );
        assert_eq!(
            modal_flash_phase(Some(t0), t0 + Duration::from_millis(210)),
            Some(false)
        );
        assert_eq!(
            modal_flash_phase(Some(t0), t0 + Duration::from_millis(280)),
            None
        );
    }
}
