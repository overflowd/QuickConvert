//! Versioned application settings with safe defaults and atomic persistence.

use crate::format::{default_menu_targets, valid_targets, Category, Format, MAX_SUBMENU_ITEMS};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static SAVE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Controls how QuickConvert surfaces conversion progress to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisibilityMode {
    #[default]
    #[serde(alias = "system_tray")]
    Silent,
    TaskbarProgress,
}

/// Language preference for UI, context menu labels, and notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageMode {
    #[default]
    English,
    Turkish,
    SystemDefault,
}

/// Visual theme preference for QuickConvert GUI windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

/// Speed/quality tradeoff for video transcoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoPreset {
    Fast,
    #[default]
    Balanced,
    High,
}

/// Quality settings shared across conversion engines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QualityPresets {
    pub image_quality: u8,
    pub video_preset: VideoPreset,
    pub audio_bitrate_kbps: u16,
}

impl Default for QualityPresets {
    fn default() -> Self {
        Self {
            image_quality: 90,
            video_preset: VideoPreset::Balanced,
            audio_bitrate_kbps: 192,
        }
    }
}

/// Persistent user configuration stored in `%AppData%\QuickConvert\config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub version: u32,
    pub language: LanguageMode,
    pub theme: ThemeMode,
    pub visibility: VisibilityMode,
    pub show_tray_icon: bool,
    pub launch_at_startup: bool,
    pub notify_on_short_success: bool,
    pub show_progress_on_short: bool,
    pub recycle_original: bool,
    pub use_ms_office: bool,
    pub show_settings_in_menu: bool,
    pub enabled_categories: Vec<Category>,
    pub custom_targets: BTreeMap<String, Vec<String>>,
    pub quality: QualityPresets,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: 1,
            language: LanguageMode::English,
            theme: ThemeMode::System,
            visibility: VisibilityMode::Silent,
            show_tray_icon: false,
            launch_at_startup: false,
            notify_on_short_success: false,
            show_progress_on_short: false,
            recycle_original: false,
            use_ms_office: true,
            show_settings_in_menu: true,
            enabled_categories: vec![
                Category::Image,
                Category::DocumentData,
                Category::AudioVideo,
                Category::Archive,
            ],
            custom_targets: BTreeMap::new(),
            quality: QualityPresets::default(),
        }
    }
}

impl AppConfig {
    /// Loads config from `path`, falling back to safe defaults if missing or invalid JSON.
    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(mut parsed) = serde_json::from_str::<Self>(&raw) else {
            return Self::default();
        };
        parsed.quality.image_quality = parsed.quality.image_quality.clamp(1, 100);
        parsed
    }

    /// Atomically writes config to `path`, creating parent directories as needed.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        std::fs::create_dir_all(parent)?;

        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

        let pid = std::process::id();
        let seq = SAVE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp_path = parent.join(format!(".config-{pid}-{seq}.tmp"));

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
        write_result
    }

    /// Returns the default per-user configuration path `%AppData%\QuickConvert\config.json`.
    pub fn default_config_path() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .filter(|v| !v.is_empty())
                    .map(|p| PathBuf::from(p).join("AppData").join("Roaming"))
            })
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("QuickConvert").join("config.json")
    }

    /// Computes context menu targets for `src`, honoring category toggles, `custom_targets`,
    /// validity rules, and Windows Explorer's 16-item submenu cap.
    pub fn effective_menu_targets(&self, src: Format) -> Vec<Format> {
        if !self.enabled_categories.contains(&src.category()) {
            return Vec::new();
        }

        let cap = MAX_SUBMENU_ITEMS - if self.show_settings_in_menu { 2 } else { 1 };
        let custom = self.custom_targets.get(src.extension()).or_else(|| {
            self.custom_targets
                .iter()
                .find(|(key, _)| Format::from_extension(key) == Some(src))
                .map(|(_, val)| val)
        });

        let Some(entries) = custom else {
            let mut targets = default_menu_targets(src);
            targets.truncate(cap);
            return targets;
        };

        let allowed = valid_targets(src);
        let mut selected = Vec::new();
        for raw in entries {
            if let Some(fmt) = Format::from_extension(raw) {
                if allowed.contains(&fmt) && !selected.contains(&fmt) {
                    selected.push(fmt);
                    if selected.len() >= cap {
                        break;
                    }
                }
            }
        }
        selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrupt_or_missing_config_returns_safe_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let missing = AppConfig::load_from(&dir.path().join("missing.json"));
        assert_eq!(missing.version, 1);
        assert_eq!(missing.language, LanguageMode::English);
        assert_eq!(missing.theme, ThemeMode::System);
        assert_eq!(missing.visibility, VisibilityMode::Silent);
        assert!(!missing.show_tray_icon);
        assert!(!missing.launch_at_startup);
        assert_eq!(missing.quality.image_quality, 90);
        assert_eq!(missing.quality.video_preset, VideoPreset::Balanced);
        assert_eq!(missing.quality.audio_bitrate_kbps, 192);
        assert!(!missing.notify_on_short_success);
        assert!(!missing.show_progress_on_short);
        assert!(!missing.recycle_original);
        assert!(missing.use_ms_office);
        assert!(missing.show_settings_in_menu);
        assert_eq!(missing.enabled_categories.len(), 4);

        let bad = dir.path().join("bad.json");
        std::fs::write(&bad, "{ truncated").unwrap();
        let recovered = AppConfig::load_from(&bad);
        assert_eq!(recovered, AppConfig::default());

        let partial = dir.path().join("partial.json");
        std::fs::write(
            &partial,
            r#"{"language":"system_default","quality":{"image_quality":255}}"#,
        )
        .unwrap();
        let loaded_partial = AppConfig::load_from(&partial);
        assert_eq!(loaded_partial.language, LanguageMode::SystemDefault);
        assert_eq!(loaded_partial.visibility, VisibilityMode::Silent);
        assert_eq!(loaded_partial.quality.image_quality, 100);
        assert_eq!(loaded_partial.quality.audio_bitrate_kbps, 192);

        let zero_q = dir.path().join("zero_q.json");
        std::fs::write(&zero_q, r#"{"quality":{"image_quality":0}}"#).unwrap();
        assert_eq!(AppConfig::load_from(&zero_q).quality.image_quality, 1);

        let legacy_tray = dir.path().join("legacy_tray.json");
        std::fs::write(
            &legacy_tray,
            r#"{"visibility":"system_tray","recycle_original":true}"#,
        )
        .unwrap();
        let migrated = AppConfig::load_from(&legacy_tray);
        assert_eq!(migrated.visibility, VisibilityMode::Silent);
        assert!(migrated.recycle_original);
    }

    #[test]
    fn save_roundtrip_and_effective_menu_targets_cap() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("sub").join("config.json");
        let mut custom_targets = BTreeMap::new();
        custom_targets.insert(
            "jpg".into(),
            vec![
                "png".into(),
                "jpg".into(),
                "heic".into(),
                "mp3".into(),
                "png".into(),
                "webp".into(),
            ],
        );
        let cfg = AppConfig {
            language: LanguageMode::SystemDefault,
            theme: ThemeMode::Dark,
            custom_targets,
            ..Default::default()
        };
        cfg.save_to(&nested).unwrap();

        let reloaded = AppConfig::load_from(&nested);
        assert_eq!(reloaded, cfg);

        // Overwrite existing config atomically without leaving .tmp files
        let mut updated = reloaded.clone();
        updated.visibility = VisibilityMode::TaskbarProgress;
        updated.save_to(&nested).unwrap();
        assert_eq!(
            AppConfig::load_from(&nested).visibility,
            VisibilityMode::TaskbarProgress
        );
        let leftover_tmps: Vec<_> = std::fs::read_dir(nested.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftover_tmps.is_empty());

        let targets = reloaded.effective_menu_targets(Format::Jpg);
        assert_eq!(targets, vec![Format::Png, Format::Webp]);

        let cap_with_settings = MAX_SUBMENU_ITEMS - 2;
        assert!(reloaded.effective_menu_targets(Format::Mp4).len() <= cap_with_settings);

        let no_settings = AppConfig {
            show_settings_in_menu: false,
            ..Default::default()
        };
        assert!(no_settings.effective_menu_targets(Format::Mp4).len() < MAX_SUBMENU_ITEMS);

        let mut cleared = AppConfig::default();
        cleared.custom_targets.insert("jpg".into(), Vec::new());
        assert!(cleared.effective_menu_targets(Format::Jpg).is_empty());

        let mut disabled = AppConfig::default();
        disabled
            .enabled_categories
            .retain(|c| *c != Category::Archive);
        assert!(disabled.effective_menu_targets(Format::Zip).is_empty());

        let path = AppConfig::default_config_path();
        assert!(path.ends_with(Path::new("QuickConvert").join("config.json")));
    }
}
