//! Windows toast notifications (`tauri-winrt-notification`) with visibility-aware
//! policy gating and an optional `SystemTray` controller (`tray-icon`).

use qc_core::config::VisibilityMode;
use qc_core::i18n::LocaleCatalog;
use tauri_winrt_notification::{Duration, Progress, Toast};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// Minimum elapsed time (ms) before long-job progress or success toasts emit by default.
pub const SHORT_JOB_THRESHOLD_MS: u64 = 2_000;

/// Application User Model ID registered for QuickConvert toast notifications.
pub const APP_USER_MODEL_ID: &str = "QuickConvert.App";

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
                ) && elapsed_ms >= SHORT_JOB_THRESHOLD_MS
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

/// Windows WinRT toast notifier with clean fallback to the PowerShell AUMID when unregistered.
#[derive(Debug, Clone)]
pub struct WindowsToastNotifier {
    app_id: String,
}

impl WindowsToastNotifier {
    /// Creates a notifier targeting `app_id`, falling back to [`Toast::POWERSHELL_APP_ID`] if
    /// the OS rejects an unregistered AUMID.
    pub fn new(app_id: impl Into<String>) -> Self {
        Self {
            app_id: app_id.into(),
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
        if show_toast_with_app_id(&self.app_id, title, body, kind).is_err()
            && self.app_id != Toast::POWERSHELL_APP_ID
        {
            // Swallow non-fatal OS errors (e.g., Focus Assist, headless session) so conversions never fail.
            let _ = show_toast_with_app_id(Toast::POWERSHELL_APP_ID, title, body, kind);
        }
    }
}

fn show_toast_with_app_id(
    app_id: &str,
    title: &str,
    body: &str,
    kind: ToastKind,
) -> tauri_winrt_notification::Result<()> {
    let mut toast = Toast::new(app_id).title(title).text1(body);
    let progress_data;
    match kind {
        ToastKind::Info | ToastKind::Success => {
            toast = toast.duration(Duration::Short).sound(None);
        }
        ToastKind::Progress { fraction } => {
            let clamped = if fraction.is_finite() {
                fraction.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let pct = (clamped * 100.0).round() as u32;
            progress_data = Progress {
                tag: "quickconvert-progress".to_string(),
                title: title.to_string(),
                status: body.to_string(),
                value: clamped,
                value_string: format!("{pct}%"),
            };
            toast = toast
                .progress(&progress_data)
                .duration(Duration::Short)
                .sound(None);
        }
        ToastKind::Error => {
            toast = toast.duration(Duration::Long);
        }
    }
    toast.show()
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

/// Generates a crisp 16x16 RGBA QuickConvert tray icon (teal rounded badge with white arrow).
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
                rgba.extend_from_slice(&[15, 118, 110, 255]);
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
        assert!(silent_default.should_emit(ToastKind::Progress { fraction: 0.5 }, 2_500));
        assert!(!silent_default.should_emit(ToastKind::Progress { fraction: 0.5 }, 500));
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
