//! Forged Instrument Settings window built on `iced 0.14` (`tiny-skia`, `svg`, `smol`).

use crate::dwm;
use crate::icons::{self, Icon};
use crate::theme::{self, StatusDotKind};
use crate::{
    format_target_menu_label, sync_context_menu_if_registered, sync_context_menu_registry,
    sync_tray_and_startup,
};
use iced::futures::channel::mpsc as futures_mpsc;
use iced::keyboard::{self, key::Named, Key, Modifiers};
use iced::widget::{
    button, checkbox, column, container, pick_list, progress_bar, row, scrollable, slider, space,
    text,
};
use iced::{clipboard, window, Alignment, Background, Border, Color, Element, Length, Size, Subscription, Task};
use qc_core::config::{AppConfig, LanguageMode, VideoPreset, VisibilityMode};
use qc_core::converter::EngineId;
use qc_core::format::{
    default_menu_targets, valid_targets, Category, Format, MAX_SUBMENU_ITEMS,
};
use qc_core::i18n::LocaleCatalog;
use qc_engines::{
    check_for_update, download_and_apply_update, EngineManager, EngineRouter, EngineStatus,
    ExternalDownloadState, InstalledOffice, OfficeDetector, ReleaseUpdate, UpdateCheckResult,
    UpdateLaunchKind, CREATE_NO_WINDOW, DEFAULT_RELEASES_API_URL,
};
use qc_shell::RegistryMenuManager;
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const EMBEDDED_ICO: &[u8] = include_bytes!("../assets/quickconvert.ico");
const SETTINGS_WINDOW_WIDTH: f32 = 760.0;
const SETTINGS_WINDOW_HEIGHT: f32 = 560.0;
const SIDEBAR_WIDTH: f32 = 192.0;
const STATUS_INFO_TTL: Duration = Duration::from_secs(4);
const STATUS_ERROR_TTL: Duration = Duration::from_secs(5);
const COPIED_FEEDBACK_TTL: Duration = Duration::from_secs(2);
const EXTERNAL_POLL_ACTIVE_INTERVAL: Duration = Duration::from_millis(200);
const EXTERNAL_POLL_IDLE_INTERVAL: Duration = Duration::from_millis(500);
const TIMER_TICK_INTERVAL: Duration = Duration::from_millis(250);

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

/// Decodes the embedded 32x32 DIB entry from `assets/quickconvert.ico` into `(rgba, width, height)`.
pub(crate) fn load_window_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    if EMBEDDED_ICO.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([EMBEDDED_ICO[4], EMBEDDED_ICO[5]]) as usize;
    if EMBEDDED_ICO.len() < 6 + count * 16 {
        return None;
    }

    for i in 0..count {
        let entry = &EMBEDDED_ICO[6 + i * 16..6 + (i + 1) * 16];
        let w = if entry[0] == 0 {
            256usize
        } else {
            entry[0] as usize
        };
        let h = if entry[1] == 0 {
            256usize
        } else {
            entry[1] as usize
        };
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
            return Some((rgba, w as u32, h as u32));
        }
    }
    None
}

/// Decodes the embedded ICO into an `iced::window::Icon`.
pub(crate) fn load_window_icon() -> Option<window::Icon> {
    let (rgba, width, height) = load_window_icon_rgba()?;
    window::icon::from_rgba(rgba, width, height).ok()
}

/// Opens the Forged Instrument `iced` Settings window for configuring QuickConvert.
pub fn open_settings_window(config_path: PathBuf) -> Result<(), String> {
    let config = AppConfig::load_from(&config_path);
    let os_locale = LocaleCatalog::detect_windows_locale();
    let catalog = LocaleCatalog::resolve(config.language, os_locale.as_deref());

    let boot_cell = Arc::new(Mutex::new(Some((config_path, config, os_locale, catalog))));

    let window_settings = window::Settings {
        size: Size::new(SETTINGS_WINDOW_WIDTH, SETTINGS_WINDOW_HEIGHT),
        min_size: Some(Size::new(640.0, 480.0)),
        position: window::Position::Centered,
        resizable: true,
        decorations: true,
        exit_on_close_request: false,
        icon: load_window_icon(),
        ..Default::default()
    };

    let boot_cell_clone = Arc::clone(&boot_cell);
    iced::application(
        move || {
            let (config_path, config, os_locale, catalog) = boot_cell_clone
                .lock()
                .ok()
                .and_then(|mut guard| guard.take())
                .expect("settings boot payload consumed once");
            (SettingsApp::new(config_path, config, os_locale, catalog), Task::none())
        },
        SettingsApp::update,
        SettingsApp::view,
    )
    .title(SettingsApp::title)
    .theme(|_: &SettingsApp| theme::app_theme())
    .subscription(SettingsApp::subscription)
    .window(window_settings)
    .default_font(theme::FONT_UI)
    .run()
    .map_err(|e| format!("failed to open settings window: {e}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    ContextMenu,
    Quality,
    Engines,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LanguageOption {
    mode: LanguageMode,
    label: String,
}

impl fmt::Display for LanguageOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FormatOption(Format);

impl fmt::Display for FormatOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (.{})", self.0.display_label(), self.0.extension())
    }
}

#[derive(Debug, Clone)]
enum DownloadEvent {
    Progress(EngineId, f32),
    Finished(EngineId, Result<PathBuf, String>),
}

struct ActiveDownload {
    fraction: f32,
    cancel: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

#[derive(Debug, Clone)]
enum UpdateEvent {
    CheckFinished(Result<UpdateCheckResult, String>),
    DownloadProgress(f32),
    DownloadFinished(Result<UpdateLaunchKind, String>),
}

enum UpdateState {
    Idle,
    Checking {
        handle: Option<std::thread::JoinHandle<()>>,
    },
    UpToDate,
    Available(ReleaseUpdate),
    Downloading {
        update: ReleaseUpdate,
        fraction: f32,
        cancel: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    },
    Error(String),
}

struct StatusBanner {
    text: String,
    is_error: bool,
    expires_at: Instant,
}

#[derive(Debug, Clone)]
enum SettingsMsg {
    WindowOpened(window::Id),
    CloseRequested(window::Id),
    SelectTab(SettingsTab),
    LanguageSelected(LanguageOption),
    VisibilityChanged(VisibilityMode),
    ToggleNotifyShort(bool),
    ToggleProgressShort(bool),
    ToggleTrayIcon(bool),
    ToggleLaunchAtStartup(bool),
    ToggleRecycleOriginal(bool),
    RegisterMenuNow,
    UnregisterMenuNow,
    CheckUpdates,
    DownloadUpdate(ReleaseUpdate),
    CancelUpdateDownload,
    OpenUrl(String),
    UpdateWorker(UpdateEvent),
    ToggleCategory(Category, bool),
    ToggleShowSettingsInMenu(bool),
    SourceFormatSelected(FormatOption),
    ToggleTargetFormat(Format, bool),
    ResetSourceFormatDefaults,
    ImageQualityChanged(u8),
    VideoPresetChanged(VideoPreset),
    AudioBitrateChanged(u16),
    ToggleUseMsOffice(bool),
    StartEngineDownload(EngineId),
    CancelEngineDownload(EngineId),
    CancelExternalDownload(EngineId),
    RemoveEngine(EngineId),
    DownloadWorker(DownloadEvent),
    ToggleEngineSource(EngineId),
    CopySourceUrl(String),
    PollExternalDownloads,
    ClearExpiredTimers,
    SaveAndApply,
    CloseClicked,
    EscapePressed,
}

struct SettingsApp {
    config_path: PathBuf,
    saved_config: AppConfig,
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
    update_state: UpdateState,
    expanded_engine_source: Option<EngineId>,
    copied_source_url_until: Option<Instant>,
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
            saved_config: config.clone(),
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
            update_state: UpdateState::Idle,
            expanded_engine_source: None,
            copied_source_url_until: None,
            status_message: None,
        }
    }

    fn title(&self) -> String {
        self.catalog.t("settings.title")
    }

    fn is_dirty(&self) -> bool {
        self.config != self.saved_config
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

    fn clear_expired_timers(&mut self, now: Instant) {
        if let Some(banner) = &self.status_message {
            if now >= banner.expires_at {
                self.status_message = None;
            }
        }
        if let Some(until) = self.copied_source_url_until {
            if now >= until {
                self.copied_source_url_until = None;
            }
        }
    }

    fn refresh_external_downloads(&mut self) {
        let mut latest = self.engine_manager.active_external_downloads();
        latest.retain(|id, _| !self.downloads.contains_key(id));
        let some_external_finished = self
            .external_downloads
            .keys()
            .any(|id| !latest.contains_key(id));
        self.external_downloads = latest;
        if some_external_finished {
            self.engine_statuses = self.engine_manager.status_all();
            sync_context_menu_if_registered(
                &self.config,
                &self.catalog,
                Arc::clone(&self.engine_manager),
            );
        }
    }

    fn start_download(&mut self, engine_id: EngineId) -> Task<SettingsMsg> {
        if self.downloads.contains_key(&engine_id) {
            return Task::none();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_clone = Arc::clone(&cancel);
        let manager = Arc::clone(&self.engine_manager);
        let (tx, rx) = futures_mpsc::unbounded();

        let handle = std::thread::spawn(move || {
            let res = manager
                .ensure_installed(engine_id, &cancel_clone, &|p| {
                    let _ = tx.unbounded_send(DownloadEvent::Progress(engine_id, p));
                })
                .map_err(|e| e.to_string());
            let _ = tx.unbounded_send(DownloadEvent::Finished(engine_id, res));
        });

        self.downloads.insert(
            engine_id,
            ActiveDownload {
                fraction: 0.0,
                cancel,
                handle: Some(handle),
            },
        );

        Task::run(rx, SettingsMsg::DownloadWorker)
    }

    fn start_update_check(&mut self) -> Task<SettingsMsg> {
        if matches!(
            self.update_state,
            UpdateState::Checking { .. } | UpdateState::Downloading { .. }
        ) {
            return Task::none();
        }
        let (tx, rx) = futures_mpsc::unbounded();
        let current = env!("CARGO_PKG_VERSION").to_string();
        let handle = std::thread::spawn(move || {
            let res = check_for_update(&current, DEFAULT_RELEASES_API_URL)
                .map_err(|e| e.to_string());
            let _ = tx.unbounded_send(UpdateEvent::CheckFinished(res));
        });
        self.update_state = UpdateState::Checking {
            handle: Some(handle),
        };
        Task::run(rx, SettingsMsg::UpdateWorker)
    }

    fn start_update_download(&mut self, update: ReleaseUpdate) -> Task<SettingsMsg> {
        let exe_path = match std::env::current_exe() {
            Ok(p) => p,
            Err(err) => {
                self.set_status(format!("Failed to locate executable: {err}"), true);
                return Task::none();
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_clone = Arc::clone(&cancel);
        let update_clone = update.clone();
        let (tx, rx) = futures_mpsc::unbounded();
        let handle = std::thread::spawn(move || {
            let res = download_and_apply_update(&update_clone, &exe_path, &cancel_clone, &|p| {
                let _ = tx.unbounded_send(UpdateEvent::DownloadProgress(p));
            })
            .map_err(|e| e.to_string());
            let _ = tx.unbounded_send(UpdateEvent::DownloadFinished(res));
        });
        self.update_state = UpdateState::Downloading {
            update,
            fraction: 0.0,
            cancel,
            handle: Some(handle),
        };
        Task::run(rx, SettingsMsg::UpdateWorker)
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
            UpdateState::Checking { handle } => {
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
            self.set_status(
                format!("Saved config, tray/startup update failed: {err}"),
                true,
            );
            return;
        }

        self.catalog = new_catalog;
        self.saved_config = self.config.clone();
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

    fn update(&mut self, message: SettingsMsg) -> Task<SettingsMsg> {
        match message {
            SettingsMsg::WindowOpened(id) => dwm::apply_dark_titlebar(id),
            SettingsMsg::CloseRequested(id) => {
                self.cancel_and_join_downloads();
                window::close(id)
            }
            SettingsMsg::SelectTab(tab) => {
                self.active_tab = tab;
                if tab == SettingsTab::Engines {
                    self.refresh_external_downloads();
                }
                Task::none()
            }
            SettingsMsg::LanguageSelected(opt) => {
                self.config.language = opt.mode;
                Task::none()
            }
            SettingsMsg::VisibilityChanged(mode) => {
                self.config.visibility = mode;
                Task::none()
            }
            SettingsMsg::ToggleNotifyShort(v) => {
                self.config.notify_on_short_success = v;
                Task::none()
            }
            SettingsMsg::ToggleProgressShort(v) => {
                self.config.show_progress_on_short = v;
                Task::none()
            }
            SettingsMsg::ToggleTrayIcon(v) => {
                self.config.show_tray_icon = v;
                if !v {
                    self.config.launch_at_startup = false;
                }
                Task::none()
            }
            SettingsMsg::ToggleLaunchAtStartup(v) => {
                if self.config.show_tray_icon {
                    self.config.launch_at_startup = v;
                }
                Task::none()
            }
            SettingsMsg::ToggleRecycleOriginal(v) => {
                self.config.recycle_original = v;
                Task::none()
            }
            SettingsMsg::RegisterMenuNow => {
                self.register_menu_now();
                Task::none()
            }
            SettingsMsg::UnregisterMenuNow => {
                self.unregister_menu_now();
                Task::none()
            }
            SettingsMsg::CheckUpdates => self.start_update_check(),
            SettingsMsg::DownloadUpdate(update) => self.start_update_download(update),
            SettingsMsg::CancelUpdateDownload => {
                if let UpdateState::Downloading { cancel, .. } = &self.update_state {
                    cancel.store(true, Ordering::Relaxed);
                }
                Task::none()
            }
            SettingsMsg::OpenUrl(url) => {
                if let Err(err) = open_url_in_browser(&url) {
                    self.set_status(format!("Failed to open browser: {err}"), true);
                }
                Task::none()
            }
            SettingsMsg::UpdateWorker(ev) => match ev {
                UpdateEvent::CheckFinished(res) => {
                    if let UpdateState::Checking { handle } = &mut self.update_state {
                        if let Some(h) = handle.take() {
                            let _ = h.join();
                        }
                    }
                    self.update_state = match res {
                        Ok(UpdateCheckResult::UpToDate { .. }) => UpdateState::UpToDate,
                        Ok(UpdateCheckResult::Available(update)) => UpdateState::Available(update),
                        Err(err) => UpdateState::Error(err),
                    };
                    Task::none()
                }
                UpdateEvent::DownloadProgress(p) => {
                    if let UpdateState::Downloading { fraction, .. } = &mut self.update_state {
                        *fraction = p.clamp(0.0, 1.0);
                    }
                    Task::none()
                }
                UpdateEvent::DownloadFinished(res) => {
                    let prev_update = match &mut self.update_state {
                        UpdateState::Downloading { update, handle, .. } => {
                            if let Some(h) = handle.take() {
                                let _ = h.join();
                            }
                            Some(update.clone())
                        }
                        _ => None,
                    };
                    match res {
                        Ok(_) => {
                            self.update_state = UpdateState::Idle;
                            window::latest().and_then(window::close)
                        }
                        Err(err) => {
                            self.set_status(format!("Update: {err}"), true);
                            self.update_state = match prev_update {
                                Some(u) => UpdateState::Available(u),
                                None => UpdateState::Idle,
                            };
                            Task::none()
                        }
                    }
                }
            },
            SettingsMsg::ToggleCategory(cat, enabled) => {
                if enabled {
                    if !self.config.enabled_categories.contains(&cat) {
                        self.config.enabled_categories.push(cat);
                    }
                } else {
                    self.config.enabled_categories.retain(|&c| c != cat);
                }
                Task::none()
            }
            SettingsMsg::ToggleShowSettingsInMenu(v) => {
                self.config.show_settings_in_menu = v;
                Task::none()
            }
            SettingsMsg::SourceFormatSelected(opt) => {
                self.selected_source_format = opt.0;
                Task::none()
            }
            SettingsMsg::ToggleTargetFormat(dst, checked) => {
                let src = self.selected_source_format;
                let mut current = self.current_targets_for(src);
                if checked {
                    if !current.contains(&dst) {
                        let mut candidate = current.clone();
                        candidate.push(dst);
                        if validate_menu_selection(&candidate, self.config.show_settings_in_menu)
                            .is_ok()
                        {
                            self.set_targets_for(src, candidate);
                        }
                    }
                } else {
                    current.retain(|&f| f != dst);
                    self.set_targets_for(src, current);
                }
                Task::none()
            }
            SettingsMsg::ResetSourceFormatDefaults => {
                let src = self.selected_source_format;
                if let Some(custom_key) = self.custom_key_for(src) {
                    self.config.custom_targets.remove(&custom_key);
                }
                Task::none()
            }
            SettingsMsg::ImageQualityChanged(q) => {
                self.config.quality.image_quality = q.clamp(1, 100);
                Task::none()
            }
            SettingsMsg::VideoPresetChanged(preset) => {
                self.config.quality.video_preset = preset;
                Task::none()
            }
            SettingsMsg::AudioBitrateChanged(kbps) => {
                self.config.quality.audio_bitrate_kbps = kbps;
                Task::none()
            }
            SettingsMsg::ToggleUseMsOffice(v) => {
                self.config.use_ms_office = v;
                Task::none()
            }
            SettingsMsg::StartEngineDownload(id) => self.start_download(id),
            SettingsMsg::CancelEngineDownload(id) => {
                if let Some(dl) = self.downloads.get(&id) {
                    dl.cancel.store(true, Ordering::Relaxed);
                }
                Task::none()
            }
            SettingsMsg::CancelExternalDownload(id) => {
                if let Err(err) = self.engine_manager.request_external_cancel(id) {
                    self.set_status(format!("Cancel failed: {err}"), true);
                }
                Task::none()
            }
            SettingsMsg::RemoveEngine(id) => {
                match self.engine_manager.remove_engine(id) {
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
                Task::none()
            }
            SettingsMsg::DownloadWorker(ev) => match ev {
                DownloadEvent::Progress(id, frac) => {
                    if let Some(dl) = self.downloads.get_mut(&id) {
                        dl.fraction = frac.clamp(0.0, 1.0);
                    }
                    Task::none()
                }
                DownloadEvent::Finished(id, result) => {
                    if let Some(mut dl) = self.downloads.remove(&id) {
                        if let Some(handle) = dl.handle.take() {
                            let _ = handle.join();
                        }
                    }
                    self.engine_statuses = self.engine_manager.status_all();
                    match result {
                        Ok(_) => {
                            let installed = self.catalog.t("settings.engines.installed");
                            self.set_status(format!("{}: {installed}", engine_id_label(id)), false);
                            sync_context_menu_if_registered(
                                &self.config,
                                &self.catalog,
                                Arc::clone(&self.engine_manager),
                            );
                        }
                        Err(err) => {
                            self.set_status(format!("{}: {err}", engine_id_label(id)), true);
                        }
                    }
                    Task::none()
                }
            },
            SettingsMsg::ToggleEngineSource(id) => {
                if self.expanded_engine_source == Some(id) {
                    self.expanded_engine_source = None;
                    self.copied_source_url_until = None;
                } else {
                    self.expanded_engine_source = Some(id);
                    self.copied_source_url_until = None;
                }
                Task::none()
            }
            SettingsMsg::CopySourceUrl(url) => {
                self.copied_source_url_until = Some(Instant::now() + COPIED_FEEDBACK_TTL);
                clipboard::write(url)
            }
            SettingsMsg::PollExternalDownloads => {
                self.refresh_external_downloads();
                Task::none()
            }
            SettingsMsg::ClearExpiredTimers => {
                self.clear_expired_timers(Instant::now());
                Task::none()
            }
            SettingsMsg::SaveAndApply => {
                self.save_and_apply();
                Task::none()
            }
            SettingsMsg::CloseClicked => {
                self.cancel_and_join_downloads();
                window::latest().and_then(window::close)
            }
            SettingsMsg::EscapePressed => {
                if self.expanded_engine_source.is_some() {
                    self.expanded_engine_source = None;
                    self.copied_source_url_until = None;
                    Task::none()
                } else {
                    self.cancel_and_join_downloads();
                    window::latest().and_then(window::close)
                }
            }
        }
    }

    fn subscription(&self) -> Subscription<SettingsMsg> {
        let mut subs = vec![
            window::open_events().map(SettingsMsg::WindowOpened),
            window::close_requests().map(SettingsMsg::CloseRequested),
            keyboard::listen().filter_map(|event| match event {
                keyboard::Event::KeyPressed { key, modifiers, .. } => {
                    if modifiers.contains(Modifiers::CTRL) {
                        if let Key::Character(c) = &key {
                            if c.eq_ignore_ascii_case("s") {
                                return Some(SettingsMsg::SaveAndApply);
                            }
                        }
                    }
                    if matches!(key, Key::Named(Named::Escape)) {
                        return Some(SettingsMsg::EscapePressed);
                    }
                    None
                }
                _ => None,
            }),
        ];

        if self.status_message.is_some() || self.copied_source_url_until.is_some() {
            subs.push(
                iced::time::every(TIMER_TICK_INTERVAL).map(|_| SettingsMsg::ClearExpiredTimers),
            );
        }

        if !self.external_downloads.is_empty() {
            subs.push(
                iced::time::every(EXTERNAL_POLL_ACTIVE_INTERVAL)
                    .map(|_| SettingsMsg::PollExternalDownloads),
            );
        } else if self.active_tab == SettingsTab::Engines {
            subs.push(
                iced::time::every(EXTERNAL_POLL_IDLE_INTERVAL)
                    .map(|_| SettingsMsg::PollExternalDownloads),
            );
        }

        Subscription::batch(subs)
    }

    fn view(&self) -> Element<'_, SettingsMsg> {
        let sidebar = self.view_sidebar();
        let page_content = match self.active_tab {
            SettingsTab::General => self.view_general_tab(),
            SettingsTab::ContextMenu => self.view_context_menu_tab(),
            SettingsTab::Quality => self.view_quality_tab(),
            SettingsTab::Engines => self.view_engines_tab(),
        };

        let main_scroll = scrollable(
            container(page_content)
                .padding([20, 24])
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .width(Length::Fill)
        .style(theme::scrollable_style);

        let right_pane = container(column![
            main_scroll,
            theme::hairline_horizontal(),
            self.view_footer(),
        ])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::content_style);

        row![sidebar, theme::hairline_vertical(), right_pane]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn view_sidebar(&self) -> Element<'_, SettingsMsg> {
        let nav_items = [
            (SettingsTab::General, Icon::Sliders, "settings.tab.general"),
            (
                SettingsTab::ContextMenu,
                Icon::ListTree,
                "settings.tab.menu",
            ),
            (SettingsTab::Quality, Icon::Gauge, "settings.tab.quality"),
            (SettingsTab::Engines, Icon::Cpu, "settings.tab.engines"),
        ];

        let mut nav_col = column![]
            .spacing(4)
            .padding(iced::padding::top(16).left(10).right(10));
        for (tab, icon_kind, key) in nav_items {
            let selected = self.active_tab == tab;
            let icon_color = if selected {
                theme::ACCENT_TEXT
            } else {
                theme::TEXT_MUTED
            };

            let indicator = container(space().width(Length::Fixed(2.0)).height(Length::Fixed(16.0)))
                .width(Length::Fixed(2.0))
                .height(Length::Fixed(16.0))
                .style(move |_t| container::Style {
                    background: if selected {
                        Some(Background::Color(theme::ACCENT))
                    } else {
                        None
                    },
                    border: Border {
                        radius: 1.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                });

            let row_body = row![
                indicator,
                icons::icon(icon_kind, 15.0, icon_color),
                text(self.catalog.t(key))
                    .font(if selected {
                        theme::FONT_UI_SEMIBOLD
                    } else {
                        theme::FONT_UI
                    })
                    .size(13.0),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            let nav_btn = button(row_body)
                .width(Length::Fill)
                .padding([8, 10])
                .style(theme::nav_row_style(selected))
                .on_press(SettingsMsg::SelectTab(tab));

            nav_col = nav_col.push(nav_btn);
        }

        let mut bottom_row = row![
            text(format!("v{}", env!("CARGO_PKG_VERSION")))
                .font(theme::FONT_MONO)
                .size(11.5)
                .color(theme::TEXT_MUTED),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if let UpdateState::Available(update) = &self.update_state {
            let pill = button(
                row![
                    theme::status_dot(StatusDotKind::Ready),
                    text(format!("v{}", update.version))
                        .font(theme::FONT_MONO)
                        .size(11.5)
                        .color(theme::ACCENT_TEXT),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([3, 8])
            .style(theme::accent_pill_button_style)
            .on_press(SettingsMsg::SelectTab(SettingsTab::General));

            bottom_row = bottom_row.push(space().width(Length::Fill)).push(pill);
        }

        let bottom_bar = container(bottom_row)
            .padding([0, 16])
            .width(Length::Fill)
            .height(Length::Fixed(52.0))
            .align_y(Alignment::Center);

        container(column![
            nav_col,
            space().height(Length::Fill),
            theme::hairline_horizontal(),
            bottom_bar
        ])
        .width(Length::Fixed(SIDEBAR_WIDTH))
        .height(Length::Fill)
        .style(theme::sidebar_style)
        .into()
    }

    fn view_footer(&self) -> Element<'_, SettingsMsg> {
        let left: Element<'_, SettingsMsg> = if let Some(banner) = &self.status_message {
            row![
                theme::status_dot(if banner.is_error {
                    StatusDotKind::Error
                } else {
                    StatusDotKind::Ready
                }),
                text(&banner.text)
                    .size(12.0)
                    .color(if banner.is_error {
                        theme::ERROR
                    } else {
                        theme::ACCENT_TEXT
                    })
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        } else if self.is_dirty() {
            row![
                theme::status_dot(StatusDotKind::Busy),
                text(self.catalog.t("settings.unsaved_changes"))
                    .size(12.0)
                    .color(theme::WARNING),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        } else {
            space().width(Length::Shrink).into()
        };

        let close_btn = button(text(self.catalog.t("settings.close")).size(13.0))
            .padding([6, 14])
            .style(theme::secondary_button_style)
            .on_press(SettingsMsg::CloseClicked);

        let save_btn = button(
            row![
                text(self.catalog.t("settings.save_apply"))
                    .font(theme::FONT_UI_SEMIBOLD)
                    .size(13.0),
                text("Ctrl+S")
                    .font(theme::FONT_MONO)
                    .size(10.5)
                    .color(Color {
                        r: theme::ON_ACCENT.r,
                        g: theme::ON_ACCENT.g,
                        b: theme::ON_ACCENT.b,
                        a: 0.72,
                    }),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([6, 14])
        .style(theme::primary_button_style)
        .on_press(SettingsMsg::SaveAndApply);

        let bar = row![
            container(left)
                .width(Length::Fill)
                .clip(true)
                .align_y(Alignment::Center),
            close_btn,
            save_btn,
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        container(bar)
            .padding([10, 20])
            .width(Length::Fill)
            .height(Length::Fixed(52.0))
            .align_y(Alignment::Center)
            .style(theme::footer_style)
            .into()
    }

    fn view_page_title<'a>(&self, title: String) -> Element<'a, SettingsMsg> {
        text(title)
            .font(theme::FONT_UI_SEMIBOLD)
            .size(18.0)
            .color(theme::TEXT_PRIMARY)
            .into()
    }

    fn view_general_tab(&self) -> Element<'_, SettingsMsg> {
        // Card 1: Language
        let lang_options = vec![
            LanguageOption {
                mode: LanguageMode::English,
                label: self.catalog.t("settings.general.lang.english"),
            },
            LanguageOption {
                mode: LanguageMode::Turkish,
                label: self.catalog.t("settings.general.lang.turkish"),
            },
            LanguageOption {
                mode: LanguageMode::SystemDefault,
                label: self.catalog.t("settings.general.lang.system"),
            },
        ];
        let selected_lang = lang_options
            .iter()
            .find(|o| o.mode == self.config.language)
            .cloned();

        let lang_card = container(
            row![
                text(self.catalog.t("settings.general.language"))
                    .font(theme::FONT_UI_SEMIBOLD)
                    .size(14.0)
                    .color(theme::TEXT_PRIMARY)
                    .width(Length::Fill),
                pick_list(lang_options, selected_lang, SettingsMsg::LanguageSelected)
                    .width(Length::Fixed(280.0))
                    .padding([6, 10])
                    .text_size(13.0)
                    .style(theme::pick_list_style)
                    .menu_style(theme::pick_list_menu_style),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .padding([14, 16])
        .width(Length::Fill)
        .style(theme::card_style);

        // Card 2: Visibility, Tray, Recycle
        let is_silent = self.config.visibility == VisibilityMode::Silent;
        let vis_silent_btn = button(
            text(self.catalog.t("settings.general.vis.silent"))
                .font(if is_silent {
                    theme::FONT_UI_SEMIBOLD
                } else {
                    theme::FONT_UI
                })
                .size(12.5),
        )
        .padding([6, 12])
        .style(theme::segmented_button_style(is_silent))
        .on_press(SettingsMsg::VisibilityChanged(VisibilityMode::Silent));

        let vis_taskbar_btn = button(
            text(self.catalog.t("settings.general.vis.taskbar"))
                .font(if !is_silent {
                    theme::FONT_UI_SEMIBOLD
                } else {
                    theme::FONT_UI
                })
                .size(12.5),
        )
        .padding([6, 12])
        .style(theme::segmented_button_style(!is_silent))
        .on_press(SettingsMsg::VisibilityChanged(
            VisibilityMode::TaskbarProgress,
        ));

        let short_checkbox: Element<'_, SettingsMsg> = if is_silent {
            checkbox(self.config.notify_on_short_success)
                .label(self.catalog.t("settings.general.notify_short"))
                .text_size(13.0)
                .size(16.0)
                .style(theme::checkbox_style)
                .on_toggle(SettingsMsg::ToggleNotifyShort)
                .into()
        } else {
            checkbox(self.config.show_progress_on_short)
                .label(self.catalog.t("settings.general.progress_short"))
                .text_size(13.0)
                .size(16.0)
                .style(theme::checkbox_style)
                .on_toggle(SettingsMsg::ToggleProgressShort)
                .into()
        };

        let tray_cb = checkbox(self.config.show_tray_icon)
            .label(self.catalog.t("settings.general.show_tray_icon"))
            .text_size(13.0)
            .size(16.0)
            .style(theme::checkbox_style)
            .on_toggle(SettingsMsg::ToggleTrayIcon);

        let mut startup_cb = checkbox(self.config.launch_at_startup)
            .label(self.catalog.t("settings.general.launch_at_startup"))
            .text_size(13.0)
            .size(16.0)
            .style(theme::checkbox_style);
        if self.config.show_tray_icon {
            startup_cb = startup_cb.on_toggle(SettingsMsg::ToggleLaunchAtStartup);
        }

        let recycle_cb = checkbox(self.config.recycle_original)
            .label(self.catalog.t("settings.general.recycle_original"))
            .text_size(13.0)
            .size(16.0)
            .style(theme::checkbox_style)
            .on_toggle(SettingsMsg::ToggleRecycleOriginal);

        let behavior_card = container(
            column![
                text(self.catalog.t("settings.general.visibility"))
                    .font(theme::FONT_UI_SEMIBOLD)
                    .size(14.0)
                    .color(theme::TEXT_PRIMARY),
                row![vis_silent_btn, vis_taskbar_btn].spacing(8),
                container(short_checkbox).padding(iced::padding::top(2).left(4)),
                theme::hairline_horizontal(),
                tray_cb,
                container(startup_cb).padding(iced::padding::left(24)),
                theme::hairline_horizontal(),
                recycle_cb,
                container(
                    text(self.catalog.t("settings.general.recycle_note"))
                        .size(12.0)
                        .color(theme::TEXT_SECONDARY)
                )
                .padding(iced::padding::left(24)),
            ]
            .spacing(10),
        )
        .padding([14, 16])
        .width(Length::Fill)
        .style(theme::card_style);

        // Card 3: Shell integration + Updates
        let shell_row = row![
            button(text(self.catalog.t("settings.general.register")).size(13.0))
                .padding([6, 12])
                .style(theme::secondary_button_style)
                .on_press(SettingsMsg::RegisterMenuNow),
            button(text(self.catalog.t("settings.general.unregister")).size(13.0))
                .padding([6, 12])
                .style(theme::secondary_button_style)
                .on_press(SettingsMsg::UnregisterMenuNow),
        ]
        .spacing(8);

        let update_body: Element<'_, SettingsMsg> = match &self.update_state {
            UpdateState::Idle => button(
                row![
                    icons::icon(Icon::Refresh, 14.0, theme::TEXT_SECONDARY),
                    text(self.catalog.t("settings.general.check_updates")).size(13.0),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([6, 12])
            .style(theme::secondary_button_style)
            .on_press(SettingsMsg::CheckUpdates)
            .into(),
            UpdateState::Checking { .. } => row![
                theme::status_dot(StatusDotKind::Busy),
                text(self.catalog.t("settings.general.checking_updates"))
                    .size(13.0)
                    .color(theme::TEXT_SECONDARY),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into(),
            UpdateState::UpToDate => row![
                button(text(self.catalog.t("settings.general.check_updates")).size(13.0))
                    .padding([6, 12])
                    .style(theme::secondary_button_style)
                    .on_press(SettingsMsg::CheckUpdates),
                theme::status_dot(StatusDotKind::Ready),
                text(self.catalog.t("settings.general.up_to_date"))
                    .size(13.0)
                    .color(theme::TEXT_SECONDARY),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .into(),
            UpdateState::Available(update) => {
                let u = update.clone();
                column![
                    row![
                        theme::status_dot(StatusDotKind::Ready),
                        text(format!(
                            "{}: v{}",
                            self.catalog.t("settings.general.update_available"),
                            u.version
                        ))
                        .font(theme::FONT_UI_SEMIBOLD)
                        .size(13.0)
                        .color(theme::ACCENT_TEXT),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    row![
                        button(
                            row![
                                icons::icon(Icon::Download, 14.0, theme::ON_ACCENT),
                                text(self.catalog.t("settings.general.update_now"))
                                    .font(theme::FONT_UI_SEMIBOLD)
                                    .size(13.0),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                        )
                        .padding([6, 14])
                        .style(theme::primary_button_style)
                        .on_press(SettingsMsg::DownloadUpdate(u.clone())),
                        button(text(self.catalog.t("settings.general.check_updates")).size(13.0))
                            .padding([6, 12])
                            .style(theme::secondary_button_style)
                            .on_press(SettingsMsg::CheckUpdates),
                        button(
                            row![
                                text(self.catalog.t("settings.general.view_release")).size(12.5),
                                icons::icon(Icon::ExternalLink, 13.0, theme::ACCENT_TEXT),
                            ]
                            .spacing(4)
                            .align_y(Alignment::Center),
                        )
                        .padding([6, 8])
                        .style(theme::link_button_style)
                        .on_press(SettingsMsg::OpenUrl(u.release_url)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                ]
                .spacing(8)
                .into()
            }
            UpdateState::Downloading { fraction, .. } => row![
                theme::status_dot(StatusDotKind::Busy),
                text(self.catalog.t("settings.general.updating"))
                    .size(13.0)
                    .color(theme::TEXT_PRIMARY),
                progress_bar(0.0..=1.0, *fraction)
                    .length(Length::Fixed(160.0))
                    .girth(Length::Fixed(7.0))
                    .style(theme::progress_bar_style),
                text(format!("{:.0}%", fraction * 100.0))
                    .font(theme::FONT_MONO)
                    .size(12.0)
                    .color(theme::ACCENT_TEXT),
                button(text(self.catalog.t("settings.engines.cancel")).size(12.5))
                    .padding([4, 10])
                    .style(theme::secondary_button_style)
                    .on_press(SettingsMsg::CancelUpdateDownload),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .into(),
            UpdateState::Error(err) => row![
                button(text(self.catalog.t("settings.general.check_updates")).size(13.0))
                    .padding([6, 12])
                    .style(theme::secondary_button_style)
                    .on_press(SettingsMsg::CheckUpdates),
                theme::status_dot(StatusDotKind::Error),
                text(format!(
                    "{}: {err}",
                    self.catalog.t("settings.general.update_failed")
                ))
                .size(12.0)
                .color(theme::ERROR),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into(),
        };

        let system_card = container(
            column![
                text(self.catalog.t("settings.general.shell_integration"))
                    .font(theme::FONT_UI_SEMIBOLD)
                    .size(14.0)
                    .color(theme::TEXT_PRIMARY),
                shell_row,
                theme::hairline_horizontal(),
                row![
                    text(self.catalog.t("settings.general.updates_heading"))
                        .font(theme::FONT_UI_SEMIBOLD)
                        .size(14.0)
                        .color(theme::TEXT_PRIMARY)
                        .width(Length::Fill),
                    text(format!(
                        "{}: v{}",
                        self.catalog.t("settings.general.current_version"),
                        env!("CARGO_PKG_VERSION")
                    ))
                    .font(theme::FONT_MONO)
                    .size(12.0)
                    .color(theme::TEXT_MUTED),
                ]
                .align_y(Alignment::Center),
                update_body,
            ]
            .spacing(10),
        )
        .padding([14, 16])
        .width(Length::Fill)
        .style(theme::card_style);

        column![
            self.view_page_title(self.catalog.t("settings.tab.general")),
            lang_card,
            behavior_card,
            system_card,
        ]
        .spacing(14)
        .width(Length::Fill)
        .into()
    }

    fn view_context_menu_tab(&self) -> Element<'_, SettingsMsg> {
        let cat_pair = |left: (Category, &str), right: (Category, &str)| {
            let mk = |(cat, key): (Category, &str)| -> Element<'_, SettingsMsg> {
                let checked = self.config.enabled_categories.contains(&cat);
                checkbox(checked)
                    .label(self.catalog.t(key))
                    .text_size(13.0)
                    .size(16.0)
                    .width(Length::Fill)
                    .style(theme::checkbox_style)
                    .on_toggle(move |v| SettingsMsg::ToggleCategory(cat, v))
                    .into()
            };
            row![mk(left), mk(right)].spacing(16).width(Length::Fill)
        };

        let categories_card = container(
            column![
                text(self.catalog.t("settings.menu.categories"))
                    .font(theme::FONT_UI_SEMIBOLD)
                    .size(14.0)
                    .color(theme::TEXT_PRIMARY),
                text(self.catalog.t("settings.menu.categories_hint"))
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
                column![
                    cat_pair(
                        (Category::Image, "settings.cat.image"),
                        (Category::DocumentData, "settings.cat.document")
                    ),
                    cat_pair(
                        (Category::AudioVideo, "settings.cat.audio_video"),
                        (Category::Archive, "settings.cat.archive")
                    ),
                ]
                .spacing(8),
                theme::hairline_horizontal(),
                checkbox(self.config.show_settings_in_menu)
                    .label(self.catalog.t("settings.menu.show_settings"))
                    .text_size(13.0)
                    .size(16.0)
                    .style(theme::checkbox_style)
                    .on_toggle(SettingsMsg::ToggleShowSettingsInMenu),
            ]
            .spacing(10),
        )
        .padding([14, 16])
        .width(Length::Fill)
        .style(theme::card_style);

        // Card 2: Per-format target matrix
        let src = self.selected_source_format;
        let max_allowed = max_format_targets_allowed(self.config.show_settings_in_menu);
        let current = self.current_targets_for(src);
        let at_cap = current.len() >= max_allowed;

        let all_formats: Vec<FormatOption> = Format::all().iter().copied().map(FormatOption).collect();

        let mut picker_row = row![
            text(self.catalog.t("settings.menu.source_format"))
                .size(13.0)
                .color(theme::TEXT_SECONDARY),
            pick_list(
                all_formats,
                Some(FormatOption(src)),
                SettingsMsg::SourceFormatSelected
            )
            .width(Length::Fixed(180.0))
            .padding([5, 10])
            .text_size(13.0)
            .style(theme::pick_list_style)
            .menu_style(theme::pick_list_menu_style),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        if self.custom_key_for(src).is_some() {
            picker_row = picker_row.push(
                button(text(self.catalog.t("settings.menu.reset_format")).size(12.5))
                    .padding([5, 10])
                    .style(theme::secondary_button_style)
                    .on_press(SettingsMsg::ResetSourceFormatDefaults),
            );
        }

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
        let cols = if has_engine_hint { 2 } else { 3 };

        let mut grid_col = column![].spacing(8).width(Length::Fill);
        for chunk in target_labels.chunks(cols) {
            let mut r = row![].spacing(12).width(Length::Fill);
            for (dst, label) in chunk {
                let dst = *dst;
                let checked = active_set.contains(dst.extension());
                let can_toggle = checked || !at_cap;
                let mut cb = checkbox(checked)
                    .label(label.clone())
                    .text_size(12.5)
                    .size(15.0)
                    .width(Length::Fill)
                    .style(theme::checkbox_style);
                if can_toggle {
                    cb = cb.on_toggle(move |v| SettingsMsg::ToggleTargetFormat(dst, v));
                }
                r = r.push(cb);
            }
            for _ in chunk.len()..cols {
                r = r.push(space().width(Length::Fill));
            }
            grid_col = grid_col.push(r);
        }

        let mut targets_col = column![
            text(self.catalog.t("settings.menu.targets_heading"))
                .font(theme::FONT_UI_SEMIBOLD)
                .size(14.0)
                .color(theme::TEXT_PRIMARY),
            text(self.catalog.t("settings.menu.cap_hint"))
                .size(12.0)
                .color(theme::TEXT_SECONDARY),
            picker_row,
        ]
        .spacing(10);

        if at_cap {
            targets_col = targets_col.push(
                text(self.catalog.t("settings.menu.cap_reached"))
                    .size(12.0)
                    .color(theme::WARNING),
            );
        }

        targets_col = targets_col
            .push(theme::hairline_horizontal())
            .push(grid_col);

        let targets_card = container(targets_col)
            .padding([14, 16])
            .width(Length::Fill)
            .style(theme::card_style);

        column![
            self.view_page_title(self.catalog.t("settings.tab.menu")),
            categories_card,
            targets_card,
        ]
        .spacing(14)
        .width(Length::Fill)
        .into()
    }

    fn view_quality_tab(&self) -> Element<'_, SettingsMsg> {
        let image_card = container(
            column![
                row![
                    text(self.catalog.t("settings.quality.image"))
                        .font(theme::FONT_UI_SEMIBOLD)
                        .size(14.0)
                        .color(theme::TEXT_PRIMARY)
                        .width(Length::Fill),
                    text(format!("{}%", self.config.quality.image_quality))
                        .font(theme::FONT_MONO)
                        .size(13.0)
                        .color(theme::ACCENT_TEXT),
                ]
                .align_y(Alignment::Center),
                text(self.catalog.t("settings.quality.image_hint"))
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
                slider(
                    1..=100,
                    self.config.quality.image_quality,
                    SettingsMsg::ImageQualityChanged,
                )
                .style(theme::slider_style)
                .width(Length::Fill),
            ]
            .spacing(10),
        )
        .padding([14, 16])
        .width(Length::Fill)
        .style(theme::card_style);

        let video_choices = [
            (VideoPreset::Fast, "settings.quality.video.fast"),
            (VideoPreset::Balanced, "settings.quality.video.balanced"),
            (VideoPreset::High, "settings.quality.video.high"),
        ];
        let mut video_row = row![].spacing(8);
        for (preset, key) in video_choices {
            let selected = self.config.quality.video_preset == preset;
            video_row = video_row.push(
                button(
                    text(self.catalog.t(key))
                        .font(if selected {
                            theme::FONT_UI_SEMIBOLD
                        } else {
                            theme::FONT_UI
                        })
                        .size(13.0),
                )
                .padding([6, 16])
                .style(theme::segmented_button_style(selected))
                .on_press(SettingsMsg::VideoPresetChanged(preset)),
            );
        }

        let video_card = container(
            column![
                text(self.catalog.t("settings.quality.video"))
                    .font(theme::FONT_UI_SEMIBOLD)
                    .size(14.0)
                    .color(theme::TEXT_PRIMARY),
                text(self.catalog.t("settings.quality.video_hint"))
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
                video_row,
            ]
            .spacing(10),
        )
        .padding([14, 16])
        .width(Length::Fill)
        .style(theme::card_style);

        let mut audio_row = row![].spacing(8);
        for kbps in [128u16, 192u16, 320u16] {
            let selected = self.config.quality.audio_bitrate_kbps == kbps;
            audio_row = audio_row.push(
                button(
                    text(format!("{kbps} kbps"))
                        .font(theme::FONT_MONO)
                        .size(12.5),
                )
                .padding([6, 14])
                .style(theme::segmented_button_style(selected))
                .on_press(SettingsMsg::AudioBitrateChanged(kbps)),
            );
        }

        let audio_card = container(
            column![
                text(self.catalog.t("settings.quality.audio"))
                    .font(theme::FONT_UI_SEMIBOLD)
                    .size(14.0)
                    .color(theme::TEXT_PRIMARY),
                text(self.catalog.t("settings.quality.audio_hint"))
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
                audio_row,
            ]
            .spacing(10),
        )
        .padding([14, 16])
        .width(Length::Fill)
        .style(theme::card_style);

        column![
            self.view_page_title(self.catalog.t("settings.tab.quality")),
            image_card,
            video_card,
            audio_card,
        ]
        .spacing(14)
        .width(Length::Fill)
        .into()
    }

    fn view_engines_tab(&self) -> Element<'_, SettingsMsg> {
        let mut office_row = row![].spacing(16).align_y(Alignment::Center);
        for (name_key, detected) in [
            ("settings.engines.office_word", self.installed_office.word),
            ("settings.engines.office_excel", self.installed_office.excel),
            (
                "settings.engines.office_ppt",
                self.installed_office.powerpoint,
            ),
        ] {
            let status_key = if detected {
                "settings.engines.available"
            } else {
                "settings.engines.not_detected"
            };
            office_row = office_row.push(
                row![
                    theme::status_dot(if detected {
                        StatusDotKind::Ready
                    } else {
                        StatusDotKind::NotInstalled
                    }),
                    text(format!(
                        "{}: {}",
                        self.catalog.t(name_key),
                        self.catalog.t(status_key)
                    ))
                    .size(12.0)
                    .color(if detected {
                        theme::TEXT_PRIMARY
                    } else {
                        theme::TEXT_MUTED
                    }),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }

        let builtin_office_card = container(
            column![
                row![
                    theme::status_dot(StatusDotKind::Ready),
                    text(self.catalog.t("settings.engines.tier1_heading"))
                        .font(theme::FONT_UI_SEMIBOLD)
                        .size(14.0)
                        .color(theme::TEXT_PRIMARY),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                text(self.catalog.t("settings.engines.tier1_explain"))
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
                theme::hairline_horizontal(),
                text(self.catalog.t("settings.engines.office_heading"))
                    .font(theme::FONT_UI_SEMIBOLD)
                    .size(14.0)
                    .color(theme::TEXT_PRIMARY),
                text(self.catalog.t("settings.engines.tier2_explain"))
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
                checkbox(self.config.use_ms_office)
                    .label(self.catalog.t("settings.engines.use_office"))
                    .text_size(13.0)
                    .size(16.0)
                    .style(theme::checkbox_style)
                    .on_toggle(SettingsMsg::ToggleUseMsOffice),
                office_row,
            ]
            .spacing(8),
        )
        .padding([14, 16])
        .width(Length::Fill)
        .style(theme::card_style);

        let mut list = column![
            self.view_page_title(self.catalog.t("settings.tab.engines")),
            builtin_office_card,
            column![
                text(self.catalog.t("settings.engines.tier3_heading"))
                    .font(theme::FONT_UI_SEMIBOLD)
                    .size(14.0)
                    .color(theme::TEXT_PRIMARY),
                text(self.catalog.t("settings.engines.tier3_explain"))
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            ]
            .spacing(4),
        ]
        .spacing(12)
        .width(Length::Fill);

        let show_copied = self
            .copied_source_url_until
            .is_some_and(|until| Instant::now() < until);

        for status in &self.engine_statuses {
            let id = status.spec.id;
            let local_dl = self.downloads.get(&id);
            let ext_dl = self.external_downloads.get(&id);
            let is_downloading = local_dl.is_some() || ext_dl.is_some();
            let expanded = self.expanded_engine_source == Some(id);

            let dot_kind = if is_downloading {
                StatusDotKind::Busy
            } else if status.installed {
                StatusDotKind::Ready
            } else {
                StatusDotKind::NotInstalled
            };

            let action_control: Element<'_, SettingsMsg> = if let Some(dl) = local_dl {
                row![
                    progress_bar(0.0..=1.0, dl.fraction)
                        .length(Length::Fixed(110.0))
                        .girth(Length::Fixed(7.0))
                        .style(theme::progress_bar_style),
                    text(format!("{:.0}%", dl.fraction * 100.0))
                        .font(theme::FONT_MONO)
                        .size(11.5)
                        .color(theme::ACCENT_TEXT),
                    button(text(self.catalog.t("settings.engines.cancel")).size(12.0))
                        .padding([4, 10])
                        .style(theme::secondary_button_style)
                        .on_press(SettingsMsg::CancelEngineDownload(id)),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .into()
            } else if let Some(ext) = ext_dl {
                row![
                    progress_bar(0.0..=1.0, ext.fraction)
                        .length(Length::Fixed(110.0))
                        .girth(Length::Fixed(7.0))
                        .style(theme::progress_bar_style),
                    text(format!("{:.0}%", ext.fraction * 100.0))
                        .font(theme::FONT_MONO)
                        .size(11.5)
                        .color(theme::WARNING),
                    button(text(self.catalog.t("settings.engines.cancel")).size(12.0))
                        .padding([4, 10])
                        .style(theme::secondary_button_style)
                        .on_press(SettingsMsg::CancelExternalDownload(id)),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .into()
            } else if status.installed {
                button(
                    row![
                        icons::icon(Icon::Trash, 13.0, theme::ERROR),
                        text(self.catalog.t("settings.engines.remove")).size(12.5),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([5, 10])
                .style(theme::danger_button_style)
                .on_press(SettingsMsg::RemoveEngine(id))
                .into()
            } else {
                button(
                    row![
                        icons::icon(Icon::Download, 13.0, theme::TEXT_PRIMARY),
                        text(self.catalog.t("settings.engines.download")).size(12.5),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([5, 12])
                .style(theme::secondary_button_style)
                .on_press(SettingsMsg::StartEngineDownload(id))
                .into()
            };

            let state_text = if local_dl.is_none() && ext_dl.is_some() {
                format!(
                    "{} | {}",
                    self.catalog.t("settings.engines.downloading_external"),
                    status.spec.license
                )
            } else if local_dl.is_some() {
                format!(
                    "{} | {}",
                    self.catalog.t("settings.engines.downloading"),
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
                theme::WARNING
            } else if status.installed {
                theme::ACCENT_TEXT
            } else {
                theme::TEXT_MUTED
            };

            let header_row = row![
                row![
                    theme::status_dot(dot_kind),
                    text(&status.spec.display_name)
                        .font(theme::FONT_UI_SEMIBOLD)
                        .size(13.5)
                        .color(theme::TEXT_PRIMARY),
                    text(format!("v{}", status.spec.version))
                        .font(theme::FONT_MONO)
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .width(Length::Fill),
                action_control,
            ]
            .spacing(10)
            .align_y(Alignment::Center);

            let source_toggle = button(
                row![
                    icons::icon(
                        if expanded {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronRight
                        },
                        13.0,
                        theme::ACCENT_TEXT,
                    ),
                    text(self.catalog.t("settings.engines.source"))
                        .size(12.0)
                        .color(theme::ACCENT_TEXT),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([3, 8])
            .style(theme::accent_pill_button_style)
            .on_press(SettingsMsg::ToggleEngineSource(id));

            let mut card_col = column![header_row].spacing(6).width(Length::Fill);

            if let Some(desc_key) = engine_description_key(id) {
                card_col = card_col.push(
                    text(self.catalog.t(desc_key))
                        .size(12.0)
                        .color(theme::TEXT_SECONDARY),
                );
            }

            card_col = card_col.push(
                row![
                    text(state_text)
                        .font(theme::FONT_MONO)
                        .size(11.5)
                        .color(state_color)
                        .width(Length::Fill),
                    source_toggle,
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );

            // Inline accordion detail panel (no fake modal overlay).
            if expanded {
                let copy_label = if show_copied {
                    self.catalog.t("settings.engines.copied")
                } else {
                    self.catalog.t("settings.engines.copy_link")
                };
                let copy_icon = if show_copied { Icon::Check } else { Icon::Copy };
                let copy_color = if show_copied {
                    theme::ACCENT_TEXT
                } else {
                    theme::TEXT_SECONDARY
                };

                let source_drawer = container(
                    column![
                        text(self.catalog.t("settings.engines.source_url"))
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                        text(&status.spec.url)
                            .font(theme::FONT_MONO)
                            .size(11.5)
                            .color(theme::TEXT_PRIMARY),
                        text(self.catalog.t("settings.engines.source_sha256"))
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                        text(&status.spec.sha256)
                            .font(theme::FONT_MONO)
                            .size(11.5)
                            .color(theme::TEXT_SECONDARY),
                        row![
                            button(
                                row![
                                    icons::icon(copy_icon, 13.0, copy_color),
                                    text(copy_label).size(12.0),
                                ]
                                .spacing(6)
                                .align_y(Alignment::Center),
                            )
                            .padding([4, 10])
                            .style(theme::secondary_button_style)
                            .on_press(SettingsMsg::CopySourceUrl(status.spec.url.clone())),
                            button(
                                row![
                                    icons::icon(Icon::ExternalLink, 13.0, theme::ACCENT_TEXT),
                                    text(self.catalog.t("settings.engines.open_in_browser"))
                                        .size(12.0),
                                ]
                                .spacing(6)
                                .align_y(Alignment::Center),
                            )
                            .padding([4, 10])
                            .style(theme::link_button_style)
                            .on_press(SettingsMsg::OpenUrl(status.spec.url.clone())),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(6),
                )
                .padding([10, 12])
                .width(Length::Fill)
                .style(theme::nested_strip_style);

                card_col = card_col
                    .push(theme::hairline_horizontal())
                    .push(source_drawer);
            }

            let engine_card = container(card_col)
                .padding([12, 14])
                .width(Length::Fill)
                .style(theme::card_style);

            list = list.push(engine_card);
        }

        list.into()
    }
}

impl Drop for SettingsApp {
    fn drop(&mut self) {
        self.cancel_and_join_downloads();
    }
}

fn open_url_in_browser(url: &str) -> std::io::Result<()> {
    if !url.starts_with("https://") || url.contains(['"', '\0', '\r', '\n']) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "only valid https:// URLs can be opened",
        ));
    }
    let system_root = std::env::var_os("SystemRoot")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let rundll32 = system_root.join("System32").join("rundll32.exe");
    Command::new(rundll32)
        .args(["url.dll,FileProtocolHandler", url])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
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

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn test_app(dir: &std::path::Path) -> SettingsApp {
        let manager = Arc::new(EngineManager::new(
            dir.join("engines"),
            "http://127.0.0.1:9/unused.json".into(),
        ));
        let engine_statuses = manager.status_all();
        let config = AppConfig::default();
        SettingsApp {
            config_path: dir.join("config.json"),
            saved_config: config.clone(),
            config,
            os_locale: None,
            catalog: LocaleCatalog::resolve(LanguageMode::English, None),
            active_tab: SettingsTab::General,
            selected_source_format: Format::Jpg,
            engine_manager: manager,
            engine_statuses,
            installed_office: InstalledOffice::default(),
            downloads: HashMap::new(),
            external_downloads: HashMap::new(),
            update_state: UpdateState::Idle,
            expanded_engine_source: None,
            copied_source_url_until: None,
            status_message: None,
        }
    }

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
    }

    #[test]
    fn embedded_window_icon_decodes_to_rgba() {
        let (rgba, w, h) =
            load_window_icon_rgba().expect("embedded quickconvert.ico should decode 32x32 DIB");
        assert_eq!(w, 32);
        assert_eq!(h, 32);
        assert_eq!(rgba.len(), 32 * 32 * 4);
        assert!(load_window_icon().is_some());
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
        let mut app = test_app(dir.path());
        app.active_tab = SettingsTab::Engines;

        let temp_part = dir.path().join(".dl-ffmpeg-test.tmp");
        std::fs::write(&temp_part, b"partial").unwrap();

        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let worker_done = Arc::new(AtomicBool::new(false));
        let worker_done_clone = Arc::clone(&worker_done);
        let (started_tx, started_rx) = mpsc::channel();
        let worker_part = temp_part.clone();

        let handle = std::thread::spawn(move || {
            let _guard = TempPartGuard(worker_part);
            let _ = started_tx.send(());
            while !worker_cancel.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            worker_done_clone.store(true, Ordering::Release);
        });
        started_rx.recv().unwrap();

        app.downloads.insert(
            EngineId::Ffmpeg,
            ActiveDownload {
                fraction: 0.25,
                cancel: Arc::clone(&cancel),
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
        let mut app = test_app(dir.path());

        app.set_status("FFmpeg: download cancelled", true);
        assert!(app.status_message.is_some());
        let expires_at = app.status_message.as_ref().unwrap().expires_at;

        app.clear_expired_timers(expires_at - Duration::from_millis(50));
        assert!(app.status_message.is_some());

        app.clear_expired_timers(expires_at + Duration::from_millis(1));
        assert!(app.status_message.is_none());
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
    fn dirty_state_and_accordion_behavior_work_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = test_app(dir.path());

        assert!(!app.is_dirty());
        let _ = app.update(SettingsMsg::ImageQualityChanged(82));
        assert!(app.is_dirty());

        let _ = app.update(SettingsMsg::ToggleEngineSource(EngineId::Ffmpeg));
        assert_eq!(app.expanded_engine_source, Some(EngineId::Ffmpeg));

        let _ = app.update(SettingsMsg::EscapePressed);
        assert_eq!(app.expanded_engine_source, None);
    }

    #[test]
    fn all_tabs_build_views_cleanly_in_en_and_tr() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = test_app(dir.path());
        app.installed_office = InstalledOffice {
            word: true,
            excel: false,
            powerpoint: true,
        };
        app.expanded_engine_source = Some(EngineId::Ffmpeg);

        for lang in [LanguageMode::English, LanguageMode::Turkish] {
            app.catalog = LocaleCatalog::resolve(lang, None);
            for tab in [
                SettingsTab::General,
                SettingsTab::ContextMenu,
                SettingsTab::Quality,
                SettingsTab::Engines,
            ] {
                app.active_tab = tab;
                let _ = app.view();
            }
        }
    }

    #[test]
    fn open_url_in_browser_rejects_non_https_urls() {
        assert!(open_url_in_browser("http://example.com").is_err());
        assert!(open_url_in_browser("file:///C:/Windows/calc.exe").is_err());
        assert!(open_url_in_browser("https://example.com/\"bad").is_err());
    }
}
