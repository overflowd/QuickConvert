//! Windows shell integration for QuickConvert (`HKCU` classic context menu registration
//! and Named Pipe multi-file batch coordination).

pub mod batch;
pub mod notify;
pub mod reg_menu;

pub use batch::{aggregate_invocation, max_parallelism_for, run_batch, BatchConfig, BatchRole};
pub use notify::{
    ensure_notification_icon_at, ensure_notification_icon_file, notification_icon_path,
    run_tray_host, stop_tray_host, NotificationPolicy, Notifier, ToastKind, TrayAction, TrayHandle,
    WindowsToastNotifier, APP_USER_MODEL_ID, PROGRESS_TOAST_THRESHOLD_MS, SHORT_JOB_THRESHOLD_MS,
};
pub use reg_menu::{
    remove_launch_at_startup, remove_launch_at_startup_in, set_launch_at_startup,
    set_launch_at_startup_in, RegistryMenuManager, ShellError, PRODUCTION_AUMID_SUBKEY,
    PRODUCTION_ROOT_SUBKEY, PRODUCTION_STARTUP_SUBKEY, STARTUP_VALUE_NAME, VERB_NAME,
};

pub fn crate_name() -> &'static str {
    env!("CARGO_PKG_NAME")
}

pub fn core_version() -> &'static str {
    qc_core::core_version()
}
