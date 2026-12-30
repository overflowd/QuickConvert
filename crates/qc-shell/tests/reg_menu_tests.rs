use qc_core::config::{AppConfig, LanguageMode};
use qc_core::format::{Category, Format, MAX_SUBMENU_ITEMS};
use qc_core::i18n::LocaleCatalog;
use qc_shell::{
    remove_launch_at_startup_in, set_launch_at_startup_in, RegistryMenuManager, ShellError,
    APP_USER_MODEL_ID, PRODUCTION_AUMID_SUBKEY, PRODUCTION_ROOT_SUBKEY, STARTUP_VALUE_NAME,
    VERB_NAME,
};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use tempfile::TempDir;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
use winreg::RegKey;

static TEST_ROOT_SEQ: AtomicU64 = AtomicU64::new(0);

struct TestRegistryRoot {
    subkey: String,
    _temp_dir: TempDir,
}

impl TestRegistryRoot {
    fn new() -> Self {
        let pid = std::process::id();
        let seq = TEST_ROOT_SEQ.fetch_add(1, Ordering::Relaxed);
        let subkey = format!(r"Software\QuickConvertTest\reg_{pid}_{seq}");
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let _ = hkcu.delete_subkey_all(&subkey);
        let temp_dir = tempfile::tempdir().expect("create tempdir");
        Self {
            subkey,
            _temp_dir: temp_dir,
        }
    }

    fn manager(&self) -> RegistryMenuManager {
        RegistryMenuManager::with_custom_root(
            self.subkey.clone(),
            self._temp_dir.path().join("registered_exts.json"),
        )
    }

    fn tracking_file(&self) -> std::path::PathBuf {
        self._temp_dir.path().join("registered_exts.json")
    }
}

impl Drop for TestRegistryRoot {
    fn drop(&mut self) {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let _ = hkcu.delete_subkey_all(&self.subkey);
    }
}

fn count_quickconvert_keys_under(key: &RegKey) -> usize {
    let mut count = 0;
    for name in key.enum_keys().flatten() {
        if name.eq_ignore_ascii_case(VERB_NAME) {
            count += 1;
        }
        if let Ok(child) = key.open_subkey_with_flags(&name, KEY_READ) {
            count += count_quickconvert_keys_under(&child);
        }
    }
    count
}

#[test]
fn register_writes_cascading_menu_quotes_unicode_exe_and_enforces_16_item_cap() {
    let root = TestRegistryRoot::new();
    let manager = root.manager();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);

    // Pre-create a sibling third-party verb to verify it is never deleted or modified.
    let other_app_path = format!(r"{}\.jpg\shell\OtherApp", root.subkey);
    let (other_key, _) = hkcu
        .create_subkey(&other_app_path)
        .expect("create sibling OtherApp key");
    other_key
        .set_value("", &"Keep Me Intact")
        .expect("set OtherApp default value");

    let exe_path = Path::new(r"C:\Users\Şükrü\App Data\QuickConvert\quickconvert.exe");
    let config = AppConfig::default();
    let en_catalog = LocaleCatalog::resolve(LanguageMode::English, Some("en-US"));

    let count = manager
        .register(exe_path, &config, &en_catalog)
        .expect("register initial menu");
    assert!(
        count > 10,
        "expected > 10 registered extensions, got {count}"
    );
    assert!(root.tracking_file().exists(), "tracking file must exist");

    // Verify AUMID registration inside the isolated test root.
    let expected_aumid_path = format!(r"{}\_AppUserModelId\{APP_USER_MODEL_ID}", root.subkey);
    assert_eq!(manager.aumid_subkey(), expected_aumid_path);
    let aumid_key = hkcu
        .open_subkey_with_flags(&expected_aumid_path, KEY_READ)
        .expect("open QuickConvert.App AUMID key");
    let display_name: String = aumid_key.get_value("DisplayName").expect("DisplayName");
    let icon_uri: String = aumid_key.get_value("IconUri").expect("IconUri");
    let icon_bg: String = aumid_key
        .get_value("IconBackgroundColor")
        .expect("IconBackgroundColor");
    assert_eq!(display_name, "QuickConvert");
    assert!(
        icon_uri.ends_with("icon.png"),
        "expected AUMID IconUri to point to PNG icon, got {icon_uri}"
    );
    assert!(
        Path::new(&icon_uri).is_file(),
        "extracted PNG icon must exist on disk: {icon_uri}"
    );
    assert_eq!(icon_bg, "FF2563EB");

    // Verify .jpg\shell\QuickConvert metadata and quoting.
    let jpg_verb_path = format!(r"{}\.jpg\shell\{VERB_NAME}", root.subkey);
    let jpg_verb = hkcu
        .open_subkey_with_flags(&jpg_verb_path, KEY_READ)
        .expect("open .jpg QuickConvert verb");
    let mui_verb: String = jpg_verb.get_value("MUIVerb").expect("MUIVerb");
    let subcommands: String = jpg_verb.get_value("SubCommands").expect("SubCommands");
    let icon: String = jpg_verb.get_value("Icon").expect("Icon");

    assert_eq!(mui_verb, "Convert to");
    assert_eq!(subcommands, "");
    assert!(
        !icon.contains('"') && icon.ends_with("quickconvert.ico"),
        "context menu Icon must be an unquoted standalone .ico path, got {icon}"
    );
    let icon_bytes = std::fs::read(&icon).expect("extracted quickconvert.ico must exist on disk");
    assert!(
        icon_bytes.starts_with(&[0, 0, 1, 0]),
        "extracted quickconvert.ico must have valid ICO header"
    );

    // Verify submenu children: <= 16 cap, no self-target, png command, settings separator.
    let jpg_shell = jpg_verb
        .open_subkey_with_flags("shell", KEY_READ)
        .expect("open .jpg QuickConvert\\shell");
    let children: Vec<String> = jpg_shell.enum_keys().map(|k| k.unwrap()).collect();
    assert!(!children.is_empty());
    assert!(
        children.len() <= MAX_SUBMENU_ITEMS,
        "submenu exceeded {MAX_SUBMENU_ITEMS} items: {}",
        children.len()
    );

    let mut found_png = false;
    for child_name in &children {
        let child = jpg_shell
            .open_subkey_with_flags(child_name, KEY_READ)
            .expect("open child subkey");
        let cmd_key = child
            .open_subkey_with_flags("command", KEY_READ)
            .expect("open child command subkey");
        let cmd: String = cmd_key.get_value("").expect("command default value");

        assert!(
            !cmd.contains("convert --to jpg "),
            "self-target jpg must not appear in .jpg submenu: {cmd}"
        );
        if child_name.ends_with("_png") {
            found_png = true;
            assert_eq!(
                cmd,
                r#""C:\Users\Şükrü\App Data\QuickConvert\quickconvert.exe" convert --to png "%1""#
            );
        }
    }
    assert!(found_png, "expected png target in .jpg submenu");

    let settings_key = jpg_shell
        .open_subkey_with_flags("99_settings", KEY_READ)
        .expect("open 99_settings");
    let flags: u32 = settings_key
        .get_value("CommandFlags")
        .expect("CommandFlags");
    assert_eq!(flags, 0x20u32);
    let settings_cmd: String = settings_key
        .open_subkey_with_flags("command", KEY_READ)
        .expect("open 99_settings command")
        .get_value("")
        .expect("settings command default");
    assert_eq!(
        settings_cmd,
        r#""C:\Users\Şükrü\App Data\QuickConvert\quickconvert.exe" settings"#
    );

    // Verify single-extension rule: .tar.gz must NOT exist, .gz and .tgz MUST exist.
    assert!(
        hkcu.open_subkey_with_flags(format!(r"{}\.tar.gz\shell\{VERB_NAME}", root.subkey), KEY_READ)
            .is_err(),
        ".tar.gz must never be registered in SystemFileAssociations"
    );
    assert!(
        hkcu.open_subkey_with_flags(format!(r"{}\.gz\shell\{VERB_NAME}", root.subkey), KEY_READ)
            .is_ok(),
        ".gz must be registered"
    );
    assert!(
        hkcu.open_subkey_with_flags(format!(r"{}\.tgz\shell\{VERB_NAME}", root.subkey), KEY_READ)
            .is_ok(),
        ".tgz must be registered"
    );
    assert!(
        hkcu.open_subkey_with_flags(format!(r"{}\.zip\shell\{VERB_NAME}", root.subkey), KEY_READ)
            .is_ok(),
        ".zip must be registered"
    );

    // Re-register with Archive disabled and Turkish locale: zero drift!
    let mut updated_config = config;
    updated_config
        .enabled_categories
        .retain(|c| *c != Category::Archive);
    updated_config.language = LanguageMode::SystemDefault;
    let tr_catalog = LocaleCatalog::resolve(updated_config.language, Some("tr-TR"));

    let updated_count = manager
        .register(exe_path, &updated_config, &tr_catalog)
        .expect("re-register without archive category");
    assert!(updated_count < count);

    assert!(
        hkcu.open_subkey_with_flags(format!(r"{}\.zip\shell\{VERB_NAME}", root.subkey), KEY_READ)
            .is_err(),
        ".zip QuickConvert verb must be removed when Archive category is disabled"
    );
    assert!(
        hkcu.open_subkey_with_flags(format!(r"{}\.gz\shell\{VERB_NAME}", root.subkey), KEY_READ)
            .is_err(),
        ".gz QuickConvert verb must be removed when Archive category is disabled"
    );

    let jpg_verb_tr = hkcu
        .open_subkey_with_flags(&jpg_verb_path, KEY_READ)
        .expect("reopen .jpg QuickConvert verb");
    let tr_mui: String = jpg_verb_tr.get_value("MUIVerb").expect("Turkish MUIVerb");
    assert_eq!(tr_mui, "Dönüştür");

    let tr_settings_label: String = jpg_verb_tr
        .open_subkey_with_flags(r"shell\99_settings", KEY_READ)
        .expect("open Turkish 99_settings")
        .get_value("MUIVerb")
        .expect("Turkish settings MUIVerb");
    assert_eq!(tr_settings_label, "Ayarlar...");

    // Sibling third-party verb must remain untouched after register().
    let other_val: String = hkcu
        .open_subkey_with_flags(&other_app_path, KEY_READ)
        .expect("OtherApp still exists after register")
        .get_value("")
        .expect("OtherApp default value");
    assert_eq!(other_val, "Keep Me Intact");

    // Unregister removes every QuickConvert key and tracking file, leaving OtherApp intact.
    let removed = manager.unregister().expect("unregister");
    assert_eq!(removed, updated_count);
    assert!(
        !root.tracking_file().exists(),
        "tracking file must be deleted on unregister"
    );
    assert!(
        hkcu.open_subkey_with_flags(&expected_aumid_path, KEY_READ)
            .is_err(),
        "AUMID key must be deleted on unregister"
    );

    let root_key = hkcu
        .open_subkey_with_flags(&root.subkey, KEY_READ)
        .expect("test root remains with OtherApp");
    assert_eq!(
        count_quickconvert_keys_under(&root_key),
        0,
        "zero QuickConvert keys may remain after unregister"
    );

    let other_val_after: String = hkcu
        .open_subkey_with_flags(&other_app_path, KEY_READ)
        .expect("OtherApp still exists after unregister")
        .get_value("")
        .expect("OtherApp default value after unregister");
    assert_eq!(other_val_after, "Keep Me Intact");
}

#[test]
fn reregister_prunes_stale_submenu_targets_and_tolerates_corrupt_manifest() {
    let root = TestRegistryRoot::new();
    let manager = root.manager();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let exe_path = Path::new(r"C:\QuickConvert\quickconvert.exe");
    let catalog = LocaleCatalog::resolve(LanguageMode::English, Some("en-US"));

    let mut custom = BTreeMap::new();
    custom.insert(
        "jpg".to_string(),
        vec!["png".into(), "webp".into(), "avif".into()],
    );
    let mut config = AppConfig {
        enabled_categories: vec![Category::Image],
        custom_targets: custom,
        ..Default::default()
    };

    manager
        .register(exe_path, &config, &catalog)
        .expect("initial custom register");

    // Corrupt the tracking manifest on disk before re-registering with fewer targets.
    std::fs::write(root.tracking_file(), "{ corrupt json").expect("write corrupt manifest");

    config.custom_targets.insert("jpg".to_string(), vec!["png".into()]);
    config.show_settings_in_menu = false;

    manager
        .register(exe_path, &config, &catalog)
        .expect("re-register with single target and no settings");

    let jpg_shell = hkcu
        .open_subkey_with_flags(format!(r"{}\.jpg\shell\{VERB_NAME}\shell", root.subkey), KEY_READ)
        .expect("open .jpg submenu shell");
    let children: Vec<String> = jpg_shell.enum_keys().map(|k| k.unwrap()).collect();
    assert_eq!(children, vec!["01_png"]);
}

#[test]
fn rejects_invalid_exe_paths_and_exposes_production_constants() {
    assert_eq!(
        PRODUCTION_ROOT_SUBKEY,
        r"Software\Classes\SystemFileAssociations"
    );
    assert_eq!(
        PRODUCTION_AUMID_SUBKEY,
        r"Software\Classes\AppUserModelId\QuickConvert.App"
    );

    let root = TestRegistryRoot::new();
    let manager = root.manager();
    assert_eq!(
        manager.aumid_subkey(),
        format!(r"{}\_AppUserModelId\{APP_USER_MODEL_ID}", root.subkey)
    );
    assert_eq!(
        RegistryMenuManager::production(root.tracking_file()).aumid_subkey(),
        PRODUCTION_AUMID_SUBKEY
    );
    let config = AppConfig::default();
    let catalog = LocaleCatalog::resolve(LanguageMode::English, Some("en-US"));

    let empty_err = manager
        .register(Path::new(""), &config, &catalog)
        .unwrap_err();
    assert!(matches!(empty_err, ShellError::InvalidPath(_)));

    let quote_err = manager
        .register(Path::new(r#"C:\bad"path\qc.exe"#), &config, &catalog)
        .unwrap_err();
    assert!(matches!(quote_err, ShellError::InvalidPath(_)));

    let default_tracking = RegistryMenuManager::default_tracking_file();
    assert!(default_tracking.ends_with(Path::new("QuickConvert").join("registered_exts.json")));
}

#[test]
fn register_with_target_labels_writes_missing_engine_hints_and_clears_on_reregister() {
    let root = TestRegistryRoot::new();
    let manager = root.manager();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let exe_path = Path::new(r"C:\QuickConvert\quickconvert.exe");
    let catalog = LocaleCatalog::resolve(LanguageMode::English, Some("en-US"));

    let mut custom = BTreeMap::new();
    custom.insert("mp4".to_string(), vec!["mp3".into()]);
    let config = AppConfig {
        enabled_categories: vec![Category::AudioVideo],
        custom_targets: custom,
        ..Default::default()
    };

    manager
        .register_with_target_labels(exe_path, &config, &catalog, |src, dst| {
            if src == Format::Mp4 && dst == Format::Mp3 {
                "MP3 (FFmpeg required)".to_string()
            } else {
                dst.display_label().to_string()
            }
        })
        .expect("register with missing engine label");

    let item_path = format!(r"{}\.mp4\shell\{VERB_NAME}\shell\01_mp3", root.subkey);
    let label_before: String = hkcu
        .open_subkey_with_flags(&item_path, KEY_READ)
        .expect("open 01_mp3")
        .get_value("MUIVerb")
        .expect("MUIVerb");
    assert_eq!(label_before, "MP3 (FFmpeg required)");

    // Simulate engine installed: re-registering removes the suffix cleanly.
    manager
        .register(exe_path, &config, &catalog)
        .expect("re-register with default labels");
    let label_after: String = hkcu
        .open_subkey_with_flags(&item_path, KEY_READ)
        .expect("reopen 01_mp3")
        .get_value("MUIVerb")
        .expect("MUIVerb");
    assert_eq!(label_after, "MP3");
}

#[test]
fn launch_at_startup_writes_quoted_tray_command_and_cleans_up() {
    let root = TestRegistryRoot::new();
    let run_subkey = format!(r"{}\Run", root.subkey);
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let exe_path = Path::new(r"C:\Users\Şükrü\QuickConvert\quickconvert.exe");

    // Removing when absent is a clean no-op.
    remove_launch_at_startup_in(&run_subkey).expect("remove absent startup entry");

    set_launch_at_startup_in(&run_subkey, exe_path, true).expect("enable startup");
    let key = hkcu
        .open_subkey_with_flags(&run_subkey, KEY_READ)
        .expect("open test Run key");
    let cmd: String = key
        .get_value(STARTUP_VALUE_NAME)
        .expect("read startup value");
    assert_eq!(
        cmd,
        r#""C:\Users\Şükrü\QuickConvert\quickconvert.exe" tray"#
    );

    set_launch_at_startup_in(&run_subkey, exe_path, false).expect("disable startup");
    assert!(
        key.get_value::<String, _>(STARTUP_VALUE_NAME).is_err(),
        "startup value must be deleted when disabled"
    );

    assert!(matches!(
        set_launch_at_startup_in(&run_subkey, Path::new(r#"C:\bad"path\qc.exe"#), true),
        Err(ShellError::InvalidPath(_))
    ));
}
