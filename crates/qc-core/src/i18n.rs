//! File-based localization catalog with English default and OS locale fallback.

use crate::config::LanguageMode;
use std::collections::HashMap;

const EN_JSON: &str = include_str!("../../../locales/en.json");
const TR_JSON: &str = include_str!("../../../locales/tr.json");

/// Localized string lookup table with English fallback.
#[derive(Debug, Clone)]
pub struct LocaleCatalog {
    en_strings: HashMap<String, String>,
    active_strings: HashMap<String, String>,
}

impl LocaleCatalog {
    /// Resolves the active string catalog for `mode` and an optional BCP-47 OS locale tag.
    pub fn resolve(mode: LanguageMode, os_locale: Option<&str>) -> Self {
        let en_strings = parse_catalog(EN_JSON);
        let primary = match mode {
            LanguageMode::English => "en".to_string(),
            LanguageMode::Turkish => "tr".to_string(),
            LanguageMode::SystemDefault => os_locale
                .and_then(|tag| tag.split(['-', '_']).next())
                .map(|lang| lang.trim().to_ascii_lowercase())
                .unwrap_or_else(|| "en".to_string()),
        };

        let active_strings = match primary.as_str() {
            "tr" => parse_catalog(TR_JSON),
            _ => en_strings.clone(),
        };

        Self {
            en_strings,
            active_strings,
        }
    }

    /// Queries the current Windows user locale name (e.g., `"en-US"` or `"tr-TR"`).
    pub fn detect_windows_locale() -> Option<String> {
        // LOCALE_NAME_MAX_LENGTH is 85 UTF-16 code units including the trailing NUL.
        let mut buf = [0u16; 85];
        // SAFETY: `buf` points to writable memory of `buf.len()` `u16` elements.
        let len = unsafe {
            windows_sys::Win32::Globalization::GetUserDefaultLocaleName(
                buf.as_mut_ptr(),
                buf.len() as i32,
            )
        };
        if len <= 1 {
            return None;
        }
        let end = (len as usize).saturating_sub(1).min(buf.len());
        let locale = String::from_utf16_lossy(&buf[..end]);
        let trimmed = locale.trim_end_matches('\0').trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }

    /// Translates `key`, falling back to English and finally returning `key` verbatim.
    pub fn t(&self, key: &str) -> String {
        self.active_strings
            .get(key)
            .or_else(|| self.en_strings.get(key))
            .cloned()
            .unwrap_or_else(|| key.to_string())
    }
}

fn parse_catalog(raw: &str) -> HashMap<String, String> {
    serde_json::from_str(raw).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i18n_defaults_english_and_falls_back_cleanly() {
        let en = LocaleCatalog::resolve(LanguageMode::English, Some("tr-TR"));
        assert_eq!(en.t("menu.convert_to"), "Convert to");

        let explicit_tr = LocaleCatalog::resolve(LanguageMode::Turkish, Some("en-US"));
        assert_eq!(explicit_tr.t("menu.convert_to"), "Dönüştür");
        assert_eq!(explicit_tr.t("menu.settings"), "Ayarlar...");

        let tr = LocaleCatalog::resolve(LanguageMode::SystemDefault, Some("tr-TR"));
        assert_eq!(tr.t("menu.convert_to"), "Dönüştür");
        assert_eq!(tr.t("menu.settings"), "Ayarlar...");

        let tr_short = LocaleCatalog::resolve(LanguageMode::SystemDefault, Some("TR"));
        assert_eq!(tr_short.t("menu.convert_to"), "Dönüştür");

        let unknown = LocaleCatalog::resolve(LanguageMode::SystemDefault, Some("ja-JP"));
        assert_eq!(unknown.t("menu.convert_to"), "Convert to");

        let none = LocaleCatalog::resolve(LanguageMode::SystemDefault, None);
        assert_eq!(none.t("menu.convert_to"), "Convert to");

        assert_eq!(tr.t("missing.key.name"), "missing.key.name");

        // Partial active catalog falls back to English for missing keys
        let mut partial_active = HashMap::new();
        partial_active.insert("menu.convert_to".to_string(), "Dönüştür".to_string());
        let partial_catalog = LocaleCatalog {
            en_strings: parse_catalog(EN_JSON),
            active_strings: partial_active,
        };
        assert_eq!(partial_catalog.t("menu.convert_to"), "Dönüştür");
        assert_eq!(partial_catalog.t("menu.settings"), "Settings...");

        if let Some(os_loc) = LocaleCatalog::detect_windows_locale() {
            assert!(!os_loc.is_empty());
        }
    }
}
