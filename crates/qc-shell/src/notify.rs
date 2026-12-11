//! Windows toast notifications (WinRT `ToastNotificationManager`) with visibility-aware
//! policy gating, in-place data-bound progress updates, embedded app icon support, and an
//! optional `SystemTray` controller (`tray-icon`).

use qc_core::config::VisibilityMode;
use qc_core::i18n::LocaleCatalog;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use windows::core::{h, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::Collections::StringMap;
use windows::UI::Notifications::{
    NotificationData, NotificationUpdateResult, ToastNotification, ToastNotificationManager,
};

/// Minimum elapsed time (ms) before long-job success toasts emit when short notifications are off.
pub const SHORT_JOB_THRESHOLD_MS: u64 = 2_000;

/// Minimum elapsed time (ms) before a live progress bar toast appears.
///
/// Short enough that multi-second conversions appear near 0-10% instead of ~40%,
/// while instantaneous sub-400ms conversions never flicker a progress toast.
pub const PROGRESS_TOAST_THRESHOLD_MS: u64 = 400;

const DISMISS_GRACE_PERIOD: Duration = Duration::from_secs(1);
const DISMISS_STREAK_THRESHOLD: u8 = 3;

/// Application User Model ID registered for QuickConvert toast notifications.
pub const APP_USER_MODEL_ID: &str = "QuickConvert.App";

/// Fallback AUMID used only when QuickConvert's own AUMID is not yet registered.
const POWERSHELL_APP_ID: &str =
    "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\WindowsPowerShell\\v1.0\\powershell.exe";

/// Embedded 256x256 PNG app icon written to disk for AUMID `IconUri` and toast `appLogoOverride`.
const EMBEDDED_ICON_PNG: &[u8] = include_bytes!("../../../assets/icon.png");

const PROGRESS_TOAST_TAG: &str = "qc-progress";
const PROGRESS_TOAST_GROUP: &str = "qc-group";

const TRAY_TOOLTIP_DEFAULT: &str = "QuickConvert";
const MENU_ID_SETTINGS: &str = "qc.tray.settings";
const MENU_ID_QUIT: &str = "qc.tray.quit";

/// Semantic category for a toast notification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ToastKind {
    Info,
    Progress { fraction: f32 },
    Success,
    Error,
}

/// Sink for user-facing notifications, abstracting Windows toast delivery for testing.
pub trait Notifier: Send + Sync {
    fn send(&self, title: &str, body: &str, kind: ToastKind);
}

/// Decides whether a notification should be emitted under the active [`VisibilityMode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotificationPolicy {
    pub visibility: VisibilityMode,
    pub notify_on_short_success: bool,
}

impl NotificationPolicy {
    /// Returns `true` when `kind` at `elapsed_ms` should emit a toast.
    pub fn should_emit(&self, kind: ToastKind, elapsed_ms: u64) -> bool {
        match kind {
            ToastKind::Error => true,
            ToastKind::Info => matches!(
                self.visibility,
                VisibilityMode::Silent | VisibilityMode::SystemTray
            ),
            ToastKind::Progress { .. } => {
                matches!(
                    self.visibility,
                    VisibilityMode::Silent | VisibilityMode::SystemTray
                ) && elapsed_ms >= PROGRESS_TOAST_THRESHOLD_MS
            }
            ToastKind::Success => match self.visibility {
                VisibilityMode::TaskbarProgress => false,
                VisibilityMode::Silent | VisibilityMode::SystemTray => {
                    self.notify_on_short_success || elapsed_ms >= SHORT_JOB_THRESHOLD_MS
                }
            },
        }
    }

    /// Emits via `notifier` if permitted by [`Self::should_emit`], returning whether it sent.
    pub fn notify(
        &self,
        notifier: &dyn Notifier,
        title: &str,
        body: &str,
        kind: ToastKind,
        elapsed_ms: u64,
    ) -> bool {
        if self.should_emit(kind, elapsed_ms) {
            notifier.send(title, body, kind);
            true
        } else {
            false
        }
    }
}

/// Returns the default per-user path for QuickConvert's PNG notification icon
/// (`%LocalAppData%\QuickConvert\icon.png`).
pub fn notification_icon_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|v| !v.is_empty())
                .map(|p| PathBuf::from(p).join("AppData").join("Local"))
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join("QuickConvert").join("icon.png")
}

/// Writes the embedded QuickConvert PNG icon to `path` if missing or out of date.
pub fn ensure_notification_icon_at(path: &Path) -> std::io::Result<PathBuf> {
    let needs_write = match std::fs::metadata(path) {
        Ok(meta) => !meta.is_file() || meta.len() != EMBEDDED_ICON_PNG.len() as u64,
        Err(_) => true,
    };
    if needs_write {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, EMBEDDED_ICON_PNG)?;
    }
    Ok(path.to_path_buf())
}

/// Ensures the default notification PNG icon exists at [`notification_icon_path`].
pub fn ensure_notification_icon_file() -> Option<PathBuf> {
    ensure_notification_icon_at(&notification_icon_path()).ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveProgressToast {
    app_id: String,
    seq: u32,
    created_at: Instant,
    not_found_streak: u8,
    dismissed: bool,
    last_payload: (String, String, String),
}

#[derive(Debug, Default)]
struct ProgressSessionState {
    active: Option<ActiveProgressToast>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ProgressDispatch {
    CreateInitial,
    UpdateInPlace { app_id: String, seq: u32 },
    SkipUnchanged,
    SkipDismissed,
}

impl ProgressSessionState {
    fn plan_progress(&mut self, body: &str, value_str: &str, pct_str: &str) -> ProgressDispatch {
        match &mut self.active {
            None => ProgressDispatch::CreateInitial,
            Some(active) if active.dismissed => ProgressDispatch::SkipDismissed,
            Some(active)
                if active.last_payload.0 == body
                    && active.last_payload.1 == value_str
                    && active.last_payload.2 == pct_str =>
            {
                ProgressDispatch::SkipUnchanged
            }
            Some(active) => {
                active.seq = active.seq.saturating_add(1).max(2);
                ProgressDispatch::UpdateInPlace {
                    app_id: active.app_id.clone(),
                    seq: active.seq,
                }
            }
        }
    }

    fn mark_created(
        &mut self,
        app_id: String,
        body: &str,
        value_str: &str,
        pct_str: &str,
        now: Instant,
    ) {
        self.active = Some(ActiveProgressToast {
            app_id,
            seq: 1,
            created_at: now,
            not_found_streak: 0,
            dismissed: false,
            last_payload: (body.to_string(), value_str.to_string(), pct_str.to_string()),
        });
    }

    fn record_update_found(&mut self, body: &str, value_str: &str, pct_str: &str) {
        if let Some(active) = &mut self.active {
            active.not_found_streak = 0;
            active.last_payload = (body.to_string(), value_str.to_string(), pct_str.to_string());
        }
    }

    fn record_update_not_found(&mut self, now: Instant) {
        if let Some(active) = &mut self.active {
            active.not_found_streak = active.not_found_streak.saturating_add(1);
            if now.saturating_duration_since(active.created_at) >= DISMISS_GRACE_PERIOD
                || active.not_found_streak >= DISMISS_STREAK_THRESHOLD
            {
                active.dismissed = true;
            }
        }
    }

    fn clear(&mut self) {
        self.active = None;
    }
}

/// Windows WinRT toast notifier supporting embedded app icon display, smooth in-place
/// progress bar updates (zero popup spam), and fallback to PowerShell's AUMID when unregistered.
#[derive(Debug)]
pub struct WindowsToastNotifier {
    app_id: String,
    icon_path: Option<PathBuf>,
    session: Mutex<ProgressSessionState>,
}

impl WindowsToastNotifier {
    /// Creates a notifier targeting `app_id`, falling back to PowerShell's AUMID if
    /// the OS rejects an unregistered AUMID.
    pub fn new(app_id: impl Into<String>) -> Self {
        Self {
            app_id: app_id.into(),
            icon_path: ensure_notification_icon_file(),
            session: Mutex::new(ProgressSessionState::default()),
        }
    }
}

impl Default for WindowsToastNotifier {
    fn default() -> Self {
        Self::new(APP_USER_MODEL_ID)
    }
}

impl Notifier for WindowsToastNotifier {
    fn send(&self, title: &str, body: &str, kind: ToastKind) {
        let mut session = self
            .session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        match kind {
            ToastKind::Progress { fraction } => {
                let (value_str, pct_str) = format_progress_values(fraction);
                match session.plan_progress(body, &value_str, &pct_str) {
                    ProgressDispatch::SkipDismissed | ProgressDispatch::SkipUnchanged => {}
                    ProgressDispatch::CreateInitial => {
                        if let Some(used_app_id) = self.show_with_fallback(|app_id| {
                            show_progress_toast(
                                app_id,
                                self.icon_path.as_deref(),
                                title,
                                body,
                                &value_str,
                                &pct_str,
                            )
                        }) {
                            session.mark_created(
                                used_app_id,
                                body,
                                &value_str,
                                &pct_str,
                                Instant::now(),
                            );
                        }
                    }
                    ProgressDispatch::UpdateInPlace { app_id, seq } => {
                        match update_progress_toast(&app_id, body, &value_str, &pct_str, seq) {
                            Ok(NotificationUpdateResult::Succeeded) => {
                                session.record_update_found(body, &value_str, &pct_str);
                            }
                            Ok(NotificationUpdateResult::NotificationNotFound) => {
                                session.record_update_not_found(Instant::now());
                            }
                            _ => {}
                        }
                    }
                }
            }
            ToastKind::Info | ToastKind::Success | ToastKind::Error => {
                let replace_progress = session.active.is_some();
                session.clear();
                let _ = self.show_with_fallback(|app_id| {
                    show_standard_toast(
                        app_id,
                        self.icon_path.as_deref(),
                        title,
                        body,
                        kind,
                        replace_progress,
                    )
                });
            }
        }
    }
}

impl WindowsToastNotifier {
    fn show_with_fallback(
        &self,
        mut show_fn: impl FnMut(&str) -> windows::core::Result<()>,
    ) -> Option<String> {
        if show_fn(&self.app_id).is_ok() {
            return Some(self.app_id.clone());
        }
        if self.app_id != POWERSHELL_APP_ID && show_fn(POWERSHELL_APP_ID).is_ok() {
            return Some(POWERSHELL_APP_ID.to_string());
        }
        None
    }
}

fn format_progress_values(fraction: f32) -> (String, String) {
    if fraction.is_finite() {
        let clamped = fraction.clamp(0.0, 1.0);
        let pct = (clamped * 100.0).round() as u32;
        (format!("{clamped:.4}"), format!("{pct}%"))
    } else {
        ("indeterminate".to_string(), String::new())
    }
}

fn split_progress_body(body: &str) -> (&str, &str) {
    match body.split_once('\n') {
        Some((title, status)) => (title.trim(), status.trim()),
        None => ("", body.trim()),
    }
}

fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let mut uri = String::from("file:///");
    for ch in stripped.chars() {
        match ch {
            '\\' => uri.push('/'),
            '%' => uri.push_str("%25"),
            ' ' => uri.push_str("%20"),
            '#' => uri.push_str("%23"),
            '?' => uri.push_str("%3F"),
            other => uri.push(other),
        }
    }
    uri
}

fn append_app_logo(
    xml_doc: &XmlDocument,
    binding: &windows::Data::Xml::Dom::XmlElement,
    icon_path: Option<&Path>,
) -> windows::core::Result<()> {
    let Some(icon_path) = icon_path.filter(|p| p.is_file()) else {
        return Ok(());
    };
    let img = xml_doc.CreateElement(h!("image"))?;
    img.SetAttribute(h!("placement"), h!("appLogoOverride"))?;
    img.SetAttribute(h!("src"), &HSTRING::from(path_to_file_uri(icon_path)))?;
    img.SetAttribute(h!("alt"), h!("QuickConvert"))?;
    binding.AppendChild(&img)?;
    Ok(())
}

fn append_silent_audio(
    xml_doc: &XmlDocument,
    toast_el: &windows::Data::Xml::Dom::XmlElement,
) -> windows::core::Result<()> {
    let audio = xml_doc.CreateElement(h!("audio"))?;
    audio.SetAttribute(h!("silent"), h!("true"))?;
    toast_el.AppendChild(&audio)?;
    Ok(())
}

fn build_progress_data(
    body: &str,
    value_str: &str,
    pct_str: &str,
    seq: u32,
) -> windows::core::Result<NotificationData> {
    let (progress_title, progress_status) = split_progress_body(body);
    let map = StringMap::new()?;
    map.Insert(h!("progressTitle"), &HSTRING::from(progress_title))?;
    map.Insert(h!("progressStatus"), &HSTRING::from(progress_status))?;
    map.Insert(h!("progressValue"), &HSTRING::from(value_str))?;
    map.Insert(h!("progressValueString"), &HSTRING::from(pct_str))?;
    NotificationData::CreateNotificationDataWithValuesAndSequenceNumber(&map, seq)
}

fn show_progress_toast(
    app_id: &str,
    icon_path: Option<&Path>,
    title: &str,
    body: &str,
    value_str: &str,
    pct_str: &str,
) -> windows::core::Result<()> {
    let xml_doc = XmlDocument::new()?;
    let toast_el = xml_doc.CreateElement(h!("toast"))?;
    toast_el.SetAttribute(h!("duration"), h!("long"))?;

    let visual = xml_doc.CreateElement(h!("visual"))?;
    let binding = xml_doc.CreateElement(h!("binding"))?;
    binding.SetAttribute(h!("template"), h!("ToastGeneric"))?;

    append_app_logo(&xml_doc, &binding, icon_path)?;

    let title_el = xml_doc.CreateElement(h!("text"))?;
    title_el.SetInnerText(&HSTRING::from(title))?;
    binding.AppendChild(&title_el)?;

    let progress_el = xml_doc.CreateElement(h!("progress"))?;
    progress_el.SetAttribute(h!("title"), h!("{progressTitle}"))?;
    progress_el.SetAttribute(h!("value"), h!("{progressValue}"))?;
    progress_el.SetAttribute(h!("valueStringOverride"), h!("{progressValueString}"))?;
    progress_el.SetAttribute(h!("status"), h!("{progressStatus}"))?;
    binding.AppendChild(&progress_el)?;

    visual.AppendChild(&binding)?;
    toast_el.AppendChild(&visual)?;
    append_silent_audio(&xml_doc, &toast_el)?;
    xml_doc.AppendChild(&toast_el)?;

    let toast = ToastNotification::CreateToastNotification(&xml_doc)?;
    toast.SetTag(&HSTRING::from(PROGRESS_TOAST_TAG))?;
    toast.SetGroup(&HSTRING::from(PROGRESS_TOAST_GROUP))?;
    let data = build_progress_data(body, value_str, pct_str, 1)?;
    toast.SetData(&data)?;

    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))?;
    notifier.Show(&toast)?;
    Ok(())
}

fn update_progress_toast(
    app_id: &str,
    body: &str,
    value_str: &str,
    pct_str: &str,
    seq: u32,
) -> windows::core::Result<NotificationUpdateResult> {
    let data = build_progress_data(body, value_str, pct_str, seq)?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))?;
    notifier.UpdateWithTagAndGroup(
        &data,
        &HSTRING::from(PROGRESS_TOAST_TAG),
        &HSTRING::from(PROGRESS_TOAST_GROUP),
    )
}

fn show_standard_toast(
    app_id: &str,
    icon_path: Option<&Path>,
    title: &str,
    body: &str,
    kind: ToastKind,
    replace_progress: bool,
) -> windows::core::Result<()> {
    let xml_doc = XmlDocument::new()?;
    let toast_el = xml_doc.CreateElement(h!("toast"))?;
    let duration = match kind {
        ToastKind::Error => h!("long"),
        _ => h!("short"),
    };
    toast_el.SetAttribute(h!("duration"), duration)?;

    let visual = xml_doc.CreateElement(h!("visual"))?;
    let binding = xml_doc.CreateElement(h!("binding"))?;
    binding.SetAttribute(h!("template"), h!("ToastGeneric"))?;

    append_app_logo(&xml_doc, &binding, icon_path)?;

    let title_el = xml_doc.CreateElement(h!("text"))?;
    title_el.SetInnerText(&HSTRING::from(title))?;
    binding.AppendChild(&title_el)?;

    let body_el = xml_doc.CreateElement(h!("text"))?;
    body_el.SetInnerText(&HSTRING::from(body))?;
    binding.AppendChild(&body_el)?;

    visual.AppendChild(&binding)?;
    toast_el.AppendChild(&visual)?;

    if !matches!(kind, ToastKind::Error) {
        append_silent_audio(&xml_doc, &toast_el)?;
    }
    xml_doc.AppendChild(&toast_el)?;

    let toast = ToastNotification::CreateToastNotification(&xml_doc)?;
    if replace_progress {
        toast.SetTag(&HSTRING::from(PROGRESS_TOAST_TAG))?;
        toast.SetGroup(&HSTRING::from(PROGRESS_TOAST_GROUP))?;
    }

    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))?;
    notifier.Show(&toast)?;
    Ok(())
}

/// User actions triggered from the optional system tray menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenSettings,
    Quit,
}

struct TrayInner {
    tray: TrayIcon,
    settings_id: MenuId,
    quit_id: MenuId,
}

/// Optional system tray handle. Allocates zero OS resources outside [`VisibilityMode::SystemTray`].
pub struct TrayHandle {
    inner: Option<TrayInner>,
}

impl TrayHandle {
    /// Creates a tray icon only when `visibility == VisibilityMode::SystemTray`.
    ///
    /// In [`VisibilityMode::Silent`] and [`VisibilityMode::TaskbarProgress`], no OS tray icon or
    /// menu is allocated. In [`VisibilityMode::SystemTray`], any OS creation failure degrades
    /// safely to an inactive handle.
    pub fn create_if_enabled(visibility: VisibilityMode, catalog: &LocaleCatalog) -> Self {
        if visibility != VisibilityMode::SystemTray {
            return Self { inner: None };
        }
        Self {
            inner: build_tray_inner(catalog),
        }
    }

    /// Returns `true` if an OS tray icon was created and is currently active.
    pub fn is_active(&self) -> bool {
        self.inner.is_some()
    }

    /// Updates the tray icon tooltip when active.
    pub fn set_tooltip(&self, text: &str) {
        if let Some(inner) = &self.inner {
            let _ = inner.tray.set_tooltip(Some(text));
        }
    }

    /// Non-blocking poll for tray menu actions.
    pub fn try_recv_action(&self) -> Option<TrayAction> {
        let inner = self.inner.as_ref()?;
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id() == &inner.settings_id {
                return Some(TrayAction::OpenSettings);
            }
            if event.id() == &inner.quit_id {
                return Some(TrayAction::Quit);
            }
        }
        None
    }
}

fn build_tray_inner(catalog: &LocaleCatalog) -> Option<TrayInner> {
    let (settings_label, quit_label) = tray_menu_labels(catalog);
    let settings_item = MenuItem::with_id(MENU_ID_SETTINGS, settings_label, true, None);
    let quit_item = MenuItem::with_id(MENU_ID_QUIT, quit_label, true, None);
    let settings_id = settings_item.id().clone();
    let quit_id = quit_item.id().clone();

    let menu = Menu::new();
    menu.append_items(&[&settings_item, &quit_item]).ok()?;

    let (rgba, width, height) = embedded_tray_icon_rgba();
    let icon = Icon::from_rgba(rgba, width, height).ok()?;

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(TRAY_TOOLTIP_DEFAULT)
        .with_icon(icon)
        .build()
        .ok()?;

    Some(TrayInner {
        tray,
        settings_id,
        quit_id,
    })
}

fn tray_menu_labels(catalog: &LocaleCatalog) -> (String, String) {
    let settings_label = catalog.t("menu.settings");
    let quit_raw = catalog.t("menu.quit");
    let quit_label = if quit_raw == "menu.quit" {
        "Quit".to_string()
    } else {
        quit_raw
    };
    (settings_label, quit_label)
}

/// Generates a crisp 16x16 RGBA QuickConvert tray icon (cobalt blue rounded badge with white arrow).
fn embedded_tray_icon_rgba() -> (Vec<u8>, u32, u32) {
    const SIZE: u32 = 16;
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);

    for y in 0..SIZE {
        for x in 0..SIZE {
            let in_corner_cut = (x == 0 || x == SIZE - 1) && (y == 0 || y == SIZE - 1);
            if in_corner_cut {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }

            // Simple right-pointing conversion chevron centered inside the badge.
            let is_arrow_shaft = (6..=9).contains(&y) && (3..=9).contains(&x);
            let is_arrow_head = matches!(
                (x, y),
                (9, 4..=11) | (10, 5..=10) | (11, 6..=9) | (12, 7..=8)
            );
            if is_arrow_shaft || is_arrow_head {
                rgba.extend_from_slice(&[255, 255, 255, 255]);
            } else {
                rgba.extend_from_slice(&[37, 99, 235, 255]);
            }
        }
    }

    (rgba, SIZE, SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use qc_core::config::LanguageMode;
    use std::sync::Mutex;

    struct MockNotifier {
        sent: Mutex<Vec<(String, String, ToastKind)>>,
    }

    impl MockNotifier {
        fn new() -> Self {
            Self {
                sent: Mutex::new(Vec::new()),
            }
        }

        fn take(&self) -> Vec<(String, String, ToastKind)> {
            std::mem::take(&mut *self.sent.lock().unwrap())
        }
    }

    impl Notifier for MockNotifier {
        fn send(&self, title: &str, body: &str, kind: ToastKind) {
            self.sent
                .lock()
                .unwrap()
                .push((title.to_string(), body.to_string(), kind));
        }
    }

    #[test]
    fn silent_mode_suppresses_short_success_when_disabled_but_always_shows_errors_and_long_jobs() {
        let silent_default = NotificationPolicy {
            visibility: VisibilityMode::Silent,
            notify_on_short_success: false,
        };
        assert!(!silent_default.should_emit(ToastKind::Success, 400));
        assert!(silent_default.should_emit(ToastKind::Success, 2_500));
        assert!(silent_default.should_emit(ToastKind::Error, 100));
        assert!(silent_default.should_emit(ToastKind::Progress { fraction: 0.5 }, 400));
        assert!(!silent_default.should_emit(ToastKind::Progress { fraction: 0.5 }, 300));
        assert!(silent_default.should_emit(ToastKind::Info, 0));

        let silent_notify_short = NotificationPolicy {
            visibility: VisibilityMode::Silent,
            notify_on_short_success: true,
        };
        assert!(silent_notify_short.should_emit(ToastKind::Success, 400));

        let taskbar = NotificationPolicy {
            visibility: VisibilityMode::TaskbarProgress,
            notify_on_short_success: false,
        };
        assert!(!taskbar.should_emit(ToastKind::Progress { fraction: 0.5 }, 3_000));
        assert!(!taskbar.should_emit(ToastKind::Success, 3_000));
        assert!(!taskbar.should_emit(ToastKind::Info, 3_000));
        assert!(taskbar.should_emit(ToastKind::Error, 100));

        let tray = NotificationPolicy {
            visibility: VisibilityMode::SystemTray,
            notify_on_short_success: false,
        };
        assert!(!tray.should_emit(ToastKind::Success, 400));
        assert!(tray.should_emit(ToastKind::Success, 2_000));
        assert!(tray.should_emit(ToastKind::Info, 0));
        assert!(tray.should_emit(ToastKind::Error, 0));
    }

    #[test]
    fn tray_handle_is_inactive_in_silent_and_taskbar_modes() {
        let en = LocaleCatalog::resolve(LanguageMode::English, None);
        let silent = TrayHandle::create_if_enabled(VisibilityMode::Silent, &en);
        assert!(!silent.is_active());
        assert_eq!(silent.try_recv_action(), None);
        silent.set_tooltip("ignored");

        let taskbar = TrayHandle::create_if_enabled(VisibilityMode::TaskbarProgress, &en);
        assert!(!taskbar.is_active());
        assert_eq!(taskbar.try_recv_action(), None);
        taskbar.set_tooltip("ignored");
    }

    #[test]
    fn mock_notifier_receives_policy_gated_messages() {
        let notifier = MockNotifier::new();
        let policy = NotificationPolicy {
            visibility: VisibilityMode::Silent,
            notify_on_short_success: false,
        };

        assert!(!policy.notify(&notifier, "QuickConvert", "Done", ToastKind::Success, 350));
        assert!(policy.notify(
            &notifier,
            "QuickConvert",
            "Downloading engine...",
            ToastKind::Progress { fraction: 0.4 },
            2_000
        ));
        assert!(policy.notify(&notifier, "QuickConvert", "Done", ToastKind::Success, 2_400));
        assert!(policy.notify(&notifier, "QuickConvert", "Failed", ToastKind::Error, 50));

        let messages = notifier.take();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0].2, ToastKind::Progress { fraction: 0.4 });
        assert_eq!(messages[1].2, ToastKind::Success);
        assert_eq!(messages[2].2, ToastKind::Error);
    }

    #[test]
    fn progress_session_updates_in_place_without_recreating_and_respects_dismissal() {
        let t0 = Instant::now();
        let mut session = ProgressSessionState::default();
        assert_eq!(
            session.plan_progress("Converting", "0.1000", "10%"),
            ProgressDispatch::CreateInitial
        );

        session.mark_created(
            APP_USER_MODEL_ID.to_string(),
            "Converting",
            "0.1000",
            "10%",
            t0,
        );
        // Identical payload skips redundant OS IPC update.
        assert_eq!(
            session.plan_progress("Converting", "0.1000", "10%"),
            ProgressDispatch::SkipUnchanged
        );
        assert_eq!(
            session.plan_progress("Converting", "0.2500", "25%"),
            ProgressDispatch::UpdateInPlace {
                app_id: APP_USER_MODEL_ID.to_string(),
                seq: 2,
            }
        );

        // Single early NotificationNotFound during OS toast indexing must not kill updates.
        session.record_update_not_found(t0 + Duration::from_millis(200));
        assert_eq!(
            session.plan_progress("Converting", "0.4000", "40%"),
            ProgressDispatch::UpdateInPlace {
                app_id: APP_USER_MODEL_ID.to_string(),
                seq: 3,
            }
        );

        // NotificationNotFound after grace period marks dismissed and suppresses further updates.
        session.record_update_not_found(t0 + DISMISS_GRACE_PERIOD);
        assert_eq!(
            session.plan_progress("Converting", "0.6000", "60%"),
            ProgressDispatch::SkipDismissed
        );

        session.clear();
        assert_eq!(
            session.plan_progress("Converting", "0.0000", "0%"),
            ProgressDispatch::CreateInitial
        );
    }

    #[test]
    fn format_progress_values_and_body_split_handle_indeterminate_and_avoid_duplication() {
        assert_eq!(
            format_progress_values(0.425),
            ("0.4250".to_string(), "43%".to_string())
        );
        assert_eq!(
            format_progress_values(1.5),
            ("1.0000".to_string(), "100%".to_string())
        );
        assert_eq!(
            format_progress_values(f32::NAN),
            ("indeterminate".to_string(), String::new())
        );

        assert_eq!(split_progress_body("Converting"), ("", "Converting"));
        assert_eq!(
            split_progress_body("clip.mp4\nConverting"),
            ("clip.mp4", "Converting")
        );
    }

    #[test]
    fn ensure_notification_icon_writes_valid_png_and_formats_file_uri() {
        let dir = tempfile::tempdir().unwrap();
        let icon_path = dir.path().join("sub").join("icon.png");
        let written = ensure_notification_icon_at(&icon_path).unwrap();
        assert_eq!(written, icon_path);
        let bytes = std::fs::read(&icon_path).unwrap();
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(bytes.len(), EMBEDDED_ICON_PNG.len());

        let uri = path_to_file_uri(Path::new(r"C:\Users\My User\App #1\icon.png"));
        assert_eq!(uri, "file:///C:/Users/My%20User/App%20%231/icon.png");
    }

    #[test]
    fn embedded_icon_and_tray_labels_are_valid() {
        let (rgba, width, height) = embedded_tray_icon_rgba();
        assert_eq!(width, 16);
        assert_eq!(height, 16);
        assert_eq!(rgba.len(), 16 * 16 * 4);
        assert!(Icon::from_rgba(rgba, width, height).is_ok());

        let en = LocaleCatalog::resolve(LanguageMode::English, None);
        assert_eq!(
            tray_menu_labels(&en),
            ("Settings...".to_string(), "Quit".to_string())
        );

        let tr = LocaleCatalog::resolve(LanguageMode::SystemDefault, Some("tr-TR"));
        assert_eq!(
            tray_menu_labels(&tr),
            ("Ayarlar...".to_string(), "Çıkış".to_string())
        );

        assert_eq!(WindowsToastNotifier::default().app_id, APP_USER_MODEL_ID);
    }
}
