//! `HKCU` classic Windows Explorer cascading context menu registration and
//! manifest-tracked cleanup.

use crate::notify::{
    ensure_notification_icon_at, notification_icon_path, APP_USER_MODEL_ID,
};
use qc_core::config::AppConfig;
use qc_core::format::{registry_input_extensions, Format, MAX_SUBMENU_ITEMS};
use qc_core::i18n::LocaleCatalog;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

/// Registry verb name created under `.<ext>\shell\`.
pub const VERB_NAME: &str = "QuickConvert";

/// Production per-user registry root for Windows Explorer file-association verbs.
pub const PRODUCTION_ROOT_SUBKEY: &str = r"Software\Classes\SystemFileAssociations";

/// Production per-user registry subkey for QuickConvert's Application User Model ID.
pub const PRODUCTION_AUMID_SUBKEY: &str = r"Software\Classes\AppUserModelId\QuickConvert.App";

/// Production per-user Windows Run startup registry subkey.
pub const PRODUCTION_STARTUP_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Value name registered under [`PRODUCTION_STARTUP_SUBKEY`] when startup tray launch is enabled.
pub const STARTUP_VALUE_NAME: &str = "QuickConvert";

const APP_DISPLAY_NAME: &str = "QuickConvert";
const APP_ICON_BG_COLOR: &str = "FF2563EB";

/// Embedded multi-size `.ico` (16/20/24/32/48/256px) extracted for Windows Explorer's
/// context menu `Icon` value so Explorer never suffers from quoted `"exe",0` parsing bugs.
const EMBEDDED_MENU_ICO: &[u8] = include_bytes!("../../qc-app/assets/quickconvert.ico");

/// `CommandFlags` value (`ECF_SEPARATORBEFORE`) that draws a separator above the item.
const COMMAND_FLAG_SEPARATOR_BEFORE: u32 = 0x20;

static MANIFEST_SAVE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Errors returned during context menu registration or cleanup.
#[derive(Debug, thiserror::Error)]
pub enum ShellError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Windows Registry error: {0}")]
    Registry(String),
    #[error("Invalid executable path: {0}")]
    InvalidPath(String),
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct TrackingManifest {
    extensions: Vec<String>,
}

/// Manages `HKCU` cascading context menu registration and drift-free unregistration.
#[derive(Debug, Clone)]
pub struct RegistryMenuManager {
    root_subkey: String,
    aumid_subkey: String,
    tracking_file: PathBuf,
    notification_icon_path: PathBuf,
    menu_icon_path: PathBuf,
}

impl RegistryMenuManager {
    /// Creates a manager targeting the production `HKCU\Software\Classes\SystemFileAssociations` root.
    pub fn production(tracking_file: PathBuf) -> Self {
        let notif_icon = notification_icon_path();
        let menu_icon = notif_icon
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .join("quickconvert.ico");
        Self {
            root_subkey: PRODUCTION_ROOT_SUBKEY.to_string(),
            aumid_subkey: PRODUCTION_AUMID_SUBKEY.to_string(),
            tracking_file,
            notification_icon_path: notif_icon,
            menu_icon_path: menu_icon,
        }
    }

    /// Returns the default per-user manifest path `%AppData%\QuickConvert\registered_exts.json`.
    pub fn default_tracking_file() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .filter(|v| !v.is_empty())
                    .map(|p| PathBuf::from(p).join("AppData").join("Roaming"))
            })
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("QuickConvert").join("registered_exts.json")
    }

    /// Creates a manager targeting a custom `HKCU` root subkey (used by isolated tests).
    pub fn with_custom_root(root_subkey: String, tracking_file: PathBuf) -> Self {
        let trimmed = root_subkey.trim_matches('\\').to_string();
        let aumid_subkey = if trimmed.is_empty() {
            format!(r"_AppUserModelId\{APP_USER_MODEL_ID}")
        } else {
            format!(r"{trimmed}\_AppUserModelId\{APP_USER_MODEL_ID}")
        };
        let icon_dir = tracking_file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let notification_icon_path = icon_dir.join("icon.png");
        let menu_icon_path = icon_dir.join("quickconvert.ico");
        Self {
            root_subkey: trimmed,
            aumid_subkey,
            tracking_file,
            notification_icon_path,
            menu_icon_path,
        }
    }

    /// Returns the `HKCU` subkey where `QuickConvert.App` AUMID metadata is registered.
    pub fn aumid_subkey(&self) -> &str {
        &self.aumid_subkey
    }

    /// Registers cascading `QuickConvert` verbs for all currently enabled extensions and
    /// deletes any previously tracked verbs that are no longer active.
    pub fn register(
        &self,
        exe_path: &Path,
        config: &AppConfig,
        catalog: &LocaleCatalog,
    ) -> Result<usize, ShellError> {
        self.register_with_target_labels(exe_path, config, catalog, |_, target| {
            target.display_label().to_string()
        })
    }

    /// Registers cascading `QuickConvert` verbs with custom per-(source, target) submenu labels
    /// (for example appending `(FFmpeg required)` when a Tier 3 engine is not installed).
    pub fn register_with_target_labels<F>(
        &self,
        exe_path: &Path,
        config: &AppConfig,
        catalog: &LocaleCatalog,
        label_for: F,
    ) -> Result<usize, ShellError>
    where
        F: Fn(Format, Format) -> String,
    {
        let exe_str = validate_exe_path(exe_path)?;
        let prev_tracked = load_tracked_extensions(&self.tracking_file);

        let max_targets =
            MAX_SUBMENU_ITEMS.saturating_sub(usize::from(config.show_settings_in_menu));
        let mut active_entries: Vec<(String, Format, Vec<Format>)> = Vec::new();
        let mut active_set: BTreeSet<String> = BTreeSet::new();

        for ext in registry_input_extensions() {
            let Some(fmt) = Format::from_extension(ext) else {
                continue;
            };
            if !config.enabled_categories.contains(&fmt.category()) {
                continue;
            }
            let mut targets = config.effective_menu_targets(fmt);
            targets.truncate(max_targets);
            if targets.is_empty() {
                continue;
            }
            let normalized = normalize_ext(ext);
            if active_set.insert(normalized.clone()) {
                active_entries.push((normalized, fmt, targets));
            }
        }

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);

        let icon_uri_value = ensure_notification_icon_at(&self.notification_icon_path)
            .ok()
            .and_then(|p| p.to_str().map(str::to_owned))
            .unwrap_or_else(|| exe_str.to_string());

        let (aumid_key, _) = create_reg_key(&hkcu, &self.aumid_subkey)?;
        set_reg_value(&aumid_key, "DisplayName", &APP_DISPLAY_NAME, &self.aumid_subkey)?;
        set_reg_value(&aumid_key, "IconUri", &icon_uri_value, &self.aumid_subkey)?;
        set_reg_value(
            &aumid_key,
            "IconBackgroundColor",
            &APP_ICON_BG_COLOR,
            &self.aumid_subkey,
        )?;

        // Remove stale verb keys for any previously tracked or known extension now disabled.
        let mut candidates = prev_tracked;
        for ext in registry_input_extensions() {
            candidates.insert(normalize_ext(ext));
        }
        for ext in candidates {
            if !active_set.contains(&ext) {
                delete_verb_key(&hkcu, &self.root_subkey, &ext)?;
            }
        }

        // Write active extension menus, clearing any prior submenu children first.
        let convert_to_label = catalog.t("menu.convert_to");
        let settings_label = catalog.t("menu.settings");
        // Write an unquoted standalone multi-size `.ico` path (falling back to unquoted `exe,0`)
        // because Windows Explorer's shell verb icon loader frequently fails on quoted `"exe",0`
        // values when paths contain spaces or on Windows 11/10 builds.
        let icon_value = ensure_menu_ico_at(&self.menu_icon_path)
            .ok()
            .and_then(|p| p.to_str().map(str::to_owned))
            .unwrap_or_else(|| format!("{exe_str},0"));
        let settings_cmd = format!("\"{exe_str}\" settings");

        for (ext, src_fmt, targets) in &active_entries {
            let verb_path = verb_subkey_path(&self.root_subkey, ext);
            let submenu_root_path = format!(r"{verb_path}\shell");

            delete_subkey_tree_if_exists(&hkcu, &submenu_root_path)?;

            let (verb_key, _) = create_reg_key(&hkcu, &verb_path)?;
            set_reg_value(&verb_key, "MUIVerb", &convert_to_label, &verb_path)?;
            set_reg_value(&verb_key, "SubCommands", &"", &verb_path)?;
            set_reg_value(&verb_key, "Icon", &icon_value, &verb_path)?;

            for (idx, target) in targets.iter().enumerate() {
                let slug = target.extension().replace('.', "_");
                let item_name = format!("{:02}_{slug}", idx + 1);
                let item_path = format!(r"{submenu_root_path}\{item_name}");
                let cmd_path = format!(r"{item_path}\command");
                let cmd_value = format!(
                    "\"{exe_str}\" convert --to {} \"%1\"",
                    target.extension()
                );
                let item_label = label_for(*src_fmt, *target);

                let (item_key, _) = create_reg_key(&hkcu, &item_path)?;
                set_reg_value(&item_key, "MUIVerb", &item_label, &item_path)?;

                let (cmd_key, _) = create_reg_key(&hkcu, &cmd_path)?;
                set_reg_value(&cmd_key, "", &cmd_value, &cmd_path)?;
            }

            if config.show_settings_in_menu {
                let settings_path = format!(r"{submenu_root_path}\99_settings");
                let settings_cmd_path = format!(r"{settings_path}\command");

                let (settings_key, _) = create_reg_key(&hkcu, &settings_path)?;
                set_reg_value(&settings_key, "MUIVerb", &settings_label, &settings_path)?;
                set_reg_value(
                    &settings_key,
                    "CommandFlags",
                    &COMMAND_FLAG_SEPARATOR_BEFORE,
                    &settings_path,
                )?;

                let (cmd_key, _) = create_reg_key(&hkcu, &settings_cmd_path)?;
                set_reg_value(&cmd_key, "", &settings_cmd, &settings_cmd_path)?;
            }
        }

        save_tracked_extensions(&self.tracking_file, &active_set)?;
        self.notify_shell_if_production();
        Ok(active_entries.len())
    }

    /// Removes all tracked and known `QuickConvert` verb keys under this root and deletes
    /// the tracking manifest, leaving sibling third-party shell verbs untouched.
    pub fn unregister(&self) -> Result<usize, ShellError> {
        let mut candidates = load_tracked_extensions(&self.tracking_file);
        for ext in registry_input_extensions() {
            candidates.insert(normalize_ext(ext));
        }

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let mut removed = 0usize;
        for ext in candidates {
            if delete_verb_key(&hkcu, &self.root_subkey, &ext)? {
                removed += 1;
            }
        }
        delete_subkey_tree_if_exists(&hkcu, &self.aumid_subkey)?;

        match std::fs::remove_file(&self.tracking_file) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(ShellError::Io(err)),
        }

        self.notify_shell_if_production();
        Ok(removed)
    }

    fn notify_shell_if_production(&self) {
        if self.root_subkey == PRODUCTION_ROOT_SUBKEY {
            // SAFETY: Standard Win32 notification with null item lists tells Windows Explorer
            // to refresh file association verbs and context-menu icons immediately.
            unsafe {
                SHChangeNotify(
                    SHCNE_ASSOCCHANGED as i32,
                    SHCNF_IDLIST,
                    std::ptr::null(),
                    std::ptr::null(),
                );
            }
        }
    }
}

fn ensure_menu_ico_at(path: &Path) -> std::io::Result<PathBuf> {
    let up_to_date = std::fs::read(path)
        .map(|existing| existing == EMBEDDED_MENU_ICO)
        .unwrap_or(false);
    if !up_to_date {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, EMBEDDED_MENU_ICO)?;
    }
    Ok(path.to_path_buf())
}

fn validate_exe_path(exe_path: &Path) -> Result<&str, ShellError> {
    if exe_path.as_os_str().is_empty() {
        return Err(ShellError::InvalidPath(
            "executable path must not be empty".to_string(),
        ));
    }
    let exe_str = exe_path.to_str().ok_or_else(|| {
        ShellError::InvalidPath("executable path contains non-UTF-8 characters".to_string())
    })?;
    if exe_str.trim().is_empty() || exe_str.contains('\0') || exe_str.contains('"') {
        return Err(ShellError::InvalidPath(format!(
            "executable path contains invalid characters: '{exe_str}'"
        )));
    }
    Ok(exe_str)
}

fn normalize_ext(ext: &str) -> String {
    ext.trim().trim_start_matches('.').to_ascii_lowercase()
}

fn verb_subkey_path(root_subkey: &str, ext: &str) -> String {
    if root_subkey.is_empty() {
        format!(r".{ext}\shell\{VERB_NAME}")
    } else {
        format!(r"{root_subkey}\.{ext}\shell\{VERB_NAME}")
    }
}

fn create_reg_key(
    hkcu: &RegKey,
    path: &str,
) -> Result<(RegKey, winreg::enums::RegDisposition), ShellError> {
    hkcu.create_subkey(path)
        .map_err(|e| ShellError::Registry(format!("failed to create registry key '{path}': {e}")))
}

fn set_reg_value<T: winreg::types::ToRegValue>(
    key: &RegKey,
    name: &str,
    value: &T,
    key_path: &str,
) -> Result<(), ShellError> {
    key.set_value(name, value).map_err(|e| {
        let label = if name.is_empty() { "(Default)" } else { name };
        ShellError::Registry(format!(
            "failed to set registry value '{label}' on '{key_path}': {e}"
        ))
    })
}

fn delete_verb_key(hkcu: &RegKey, root_subkey: &str, ext: &str) -> Result<bool, ShellError> {
    let verb_path = verb_subkey_path(root_subkey, ext);
    delete_subkey_tree_if_exists(hkcu, &verb_path)
}

fn delete_subkey_tree_if_exists(hkcu: &RegKey, path: &str) -> Result<bool, ShellError> {
    match hkcu.delete_subkey_all(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(ShellError::Registry(format!(
            "failed to delete registry key '{path}': {err}"
        ))),
    }
}

fn load_tracked_extensions(path: &Path) -> BTreeSet<String> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return BTreeSet::new();
    };
    let Ok(manifest) = serde_json::from_str::<TrackingManifest>(&raw) else {
        return BTreeSet::new();
    };
    manifest
        .extensions
        .into_iter()
        .map(|ext| normalize_ext(&ext))
        .filter(|ext| !ext.is_empty())
        .collect()
}

fn save_tracked_extensions(path: &Path, extensions: &BTreeSet<String>) -> Result<(), ShellError> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(parent)?;

    let manifest = TrackingManifest {
        extensions: extensions.iter().cloned().collect(),
    };
    let json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| std::io::Error::new(ErrorKind::InvalidData, e))?;

    let pid = std::process::id();
    let seq = MANIFEST_SAVE_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_path = parent.join(format!(".registered_exts-{pid}-{seq}.tmp"));

    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)?;
        file.write_all(json.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp_path, path)
    })();

    if write_result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
    write_result?;
    Ok(())
}

/// Enables or disables starting QuickConvert in the system tray at Windows sign-in.
pub fn set_launch_at_startup(exe_path: &Path, enabled: bool) -> Result<(), ShellError> {
    set_launch_at_startup_in(PRODUCTION_STARTUP_SUBKEY, exe_path, enabled)
}

/// Removes QuickConvert from Windows sign-in startup if registered.
pub fn remove_launch_at_startup() -> Result<(), ShellError> {
    remove_launch_at_startup_in(PRODUCTION_STARTUP_SUBKEY)
}

/// Enables or disables the startup Run value under a custom `HKCU` subkey (testable).
pub fn set_launch_at_startup_in(
    subkey: &str,
    exe_path: &Path,
    enabled: bool,
) -> Result<(), ShellError> {
    if !enabled {
        return remove_launch_at_startup_in(subkey);
    }
    let exe_str = exe_path.to_str().ok_or_else(|| {
        ShellError::InvalidPath("executable path contains non-UTF-8 characters".into())
    })?;
    if exe_str.is_empty() || exe_str.contains('"') || exe_str.contains('\0') {
        return Err(ShellError::InvalidPath(
            "executable path is empty or contains invalid characters".into(),
        ));
    }
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu.create_subkey(subkey).map_err(|e| {
        ShellError::Registry(format!("failed to open/create '{subkey}': {e}"))
    })?;
    let cmd = format!("\"{exe_str}\" tray");
    set_reg_value(&key, STARTUP_VALUE_NAME, &cmd, subkey)
}

/// Removes the QuickConvert startup Run value from a custom `HKCU` subkey (testable).
pub fn remove_launch_at_startup_in(subkey: &str) -> Result<(), ShellError> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = match hkcu.open_subkey_with_flags(subkey, winreg::enums::KEY_SET_VALUE) {
        Ok(k) => k,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(ShellError::Registry(format!(
                "failed to open '{subkey}': {err}"
            )))
        }
    };
    match key.delete_value(STARTUP_VALUE_NAME) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(ShellError::Registry(format!(
            "failed to delete '{STARTUP_VALUE_NAME}' from '{subkey}': {err}"
        ))),
    }
}
