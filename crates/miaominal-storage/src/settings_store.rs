use anyhow::{Context, Result};
#[cfg(not(target_os = "android"))]
use fs2::FileExt as _;
use miaominal_paths::{self as paths, atomic_write};
use miaominal_settings::{AppSettings, CURRENT_ONBOARDING_VERSION, changed, install};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct SettingsStore {
    settings_file: PathBuf,
    settings: AppSettings,
    publish_changes: bool,
}

impl SettingsStore {
    pub fn load() -> Result<Self> {
        let store = Self::load_unpublished()?;
        install(store.settings.clone());
        Ok(store)
    }

    pub fn load_unpublished() -> Result<Self> {
        let mut store = Self::read_path(paths::config_file("settings.toml")?)?;
        if paths::credential_policy()? == paths::CredentialPolicy::LocalVaultRequired
            && !store.settings.local_vault_enabled
        {
            let mut settings = store.settings.clone();
            settings.local_vault_enabled = true;
            store.replace_unpublished(settings)?;
        }
        Ok(store)
    }

    #[doc(hidden)]
    pub fn load_with_path(settings_file: PathBuf) -> Result<Self> {
        let store = Self::read_path(settings_file)?;
        install(store.settings.clone());
        Ok(store)
    }

    fn read_path(settings_file: PathBuf) -> Result<Self> {
        let settings_file_exists = settings_file.exists();
        let existing_app_data = has_existing_app_data(&settings_file)?;

        let (mut settings, has_onboarding_field, needs_migration) = if settings_file_exists {
            read_settings_file(&settings_file)?
        } else {
            (AppSettings::default_for_system(), false, false)
        };

        let migrated_legacy_onboarding = if settings_file_exists {
            !has_onboarding_field
        } else {
            existing_app_data
        };

        if migrated_legacy_onboarding {
            settings.completed_onboarding_version = CURRENT_ONBOARDING_VERSION;
        }

        settings.sanitize();
        let repaired_invalid_bridge_policy =
            repair_invalid_bridge_policy(&mut settings, &settings_file);

        let store = Self {
            publish_changes: true,
            settings_file,
            settings,
        };

        if repaired_invalid_bridge_policy {
            let repair_result = SettingsFileLock::acquire(&store.settings_file).and_then(|_lock| {
                persist_settings_document_unlocked(&store.settings_file, &store.settings)
            });
            if let Err(error) = repair_result {
                log::warn!("failed to persist repaired SSH Bridge policy: {error:?}");
            }
        } else if (migrated_legacy_onboarding || needs_migration)
            && let Err(error) = store.persist()
        {
            log::warn!("failed to persist settings migration: {error:?}");
        }

        Ok(store)
    }

    pub fn fallback() -> Self {
        let store = Self::fallback_unpublished();
        install(store.settings.clone());
        store
    }

    pub fn fallback_unpublished() -> Self {
        let mut settings = AppSettings::default_for_system();
        if paths::credential_policy().ok() == Some(paths::CredentialPolicy::LocalVaultRequired) {
            settings.local_vault_enabled = true;
        }
        Self {
            publish_changes: true,
            settings_file: std::env::temp_dir().join("miaominal_settings.toml"),
            settings,
        }
    }

    /// The caller publishes this clone through an ordered UI completion.
    pub fn defer_publication(&mut self) {
        self.publish_changes = false;
    }

    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }

    /// Read the latest persisted settings without replacing this store's
    /// in-memory snapshot or publishing them as the process-global settings.
    ///
    /// Background services use this when they need a coherent view of local
    /// data while the UI may be committing through another `SettingsStore`
    /// clone.
    pub fn read_current(&self) -> Result<AppSettings> {
        let _lock = SettingsFileLock::acquire(&self.settings_file)?;
        load_settings_document_unlocked(&self.settings_file)
    }

    pub fn reload_from_disk(&mut self) -> Result<()> {
        self.settings = self.read_current()?;
        Ok(())
    }

    /// Change only this snapshot. The desktop shell publishes the merged preview.
    pub fn preview(&mut self, edit: impl FnOnce(&mut AppSettings)) {
        edit(&mut self.settings);
        self.settings.sanitize();
    }

    pub fn replace_unpublished(&mut self, next: AppSettings) -> Result<bool> {
        self.update_inner(|s| *s = next, false)
    }

    pub fn update<F: FnOnce(&mut AppSettings)>(&mut self, f: F) -> bool {
        self.update_inner(f, true).unwrap_or_else(|error| {
            log::warn!("failed to update settings: {error:?}");
            false
        })
    }

    /// Commit through the normal locks without installing a process-global
    /// theme. A background writer may finish after a newer UI preview.
    pub fn update_unpublished(&mut self, f: impl FnOnce(&mut AppSettings)) -> Result<bool> {
        self.update_inner(f, false)
    }

    fn update_inner(&mut self, f: impl FnOnce(&mut AppSettings), publish: bool) -> Result<bool> {
        let queued = std::time::Instant::now();
        let _sync_guard = miaominal_secrets::lock_sync_data();
        let sync = std::time::Instant::now();
        let _lock = SettingsFileLock::acquire(&self.settings_file)?;
        let locked = std::time::Instant::now();
        let latest = self.latest_settings_unlocked()?;
        log::debug!(
            "settings sync_lock={:?} file_lock={:?} read={:?}",
            sync - queued,
            locked - sync,
            locked.elapsed()
        );
        let mut next = latest.clone();
        f(&mut next);
        self.replace_against_latest_unlocked(next, latest, publish)
    }

    pub fn replace(&mut self, settings: AppSettings) -> Result<bool> {
        let _sync_guard = miaominal_secrets::lock_sync_data();
        let _lock = SettingsFileLock::acquire(&self.settings_file)?;
        let latest = self.latest_settings_unlocked()?;
        self.replace_against_latest_unlocked(settings, latest, true)
    }

    fn latest_settings_unlocked(&self) -> Result<AppSettings> {
        if self.settings_file.exists() {
            load_settings_document_unlocked(&self.settings_file)
        } else {
            Ok(self.settings.clone())
        }
    }

    fn replace_against_latest_unlocked(
        &mut self,
        mut settings: AppSettings,
        latest: AppSettings,
        publish: bool,
    ) -> Result<bool> {
        settings.sanitize();
        validate_settings(&settings)?;
        preserve_newer_bridge_policy(&mut settings, &latest);
        let settings_changed = changed(&latest, &settings);
        if settings_changed {
            persist_settings_document_unlocked(&self.settings_file, &settings)?;
        }
        self.settings = settings;
        if publish && self.publish_changes {
            install(self.settings.clone());
        }
        Ok(settings_changed)
    }

    fn persist(&self) -> Result<()> {
        self.persist_settings(&self.settings)
    }

    fn persist_settings(&self, settings: &AppSettings) -> Result<()> {
        validate_settings(settings)?;
        let _lock = SettingsFileLock::acquire(&self.settings_file)?;
        let mut settings = settings.clone();
        if self.settings_file.exists() {
            let latest = load_settings_document_unlocked(&self.settings_file)?;
            preserve_newer_bridge_policy(&mut settings, &latest);
        }
        persist_settings_document_unlocked(&self.settings_file, &settings)
    }
}

pub(crate) struct SettingsFileLock {
    file: File,
}

impl SettingsFileLock {
    pub(crate) fn acquire(settings_file: &Path) -> Result<Self> {
        if let Some(parent) = settings_file.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        let lock_path = settings_lock_path(settings_file);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)
            .with_context(|| format!("failed to open {}", lock_path.display()))?;
        // Android's libc does not provide `flock`. The embedded mobile runtime
        // owns its business root exclusively (one process, serialized writes),
        // so the in-process guard is sufficient there.
        #[cfg(not(target_os = "android"))]
        file.lock_exclusive()
            .with_context(|| format!("failed to lock {}", lock_path.display()))?;
        Ok(Self { file })
    }
}

impl Drop for SettingsFileLock {
    fn drop(&mut self) {
        #[cfg(not(target_os = "android"))]
        let _ = fs2::FileExt::unlock(&self.file);
        #[cfg(target_os = "android")]
        let _ = &self.file;
    }
}

pub(crate) fn load_settings_document_unlocked(settings_file: &Path) -> Result<AppSettings> {
    let mut settings = if settings_file.exists() {
        read_settings_file(settings_file)?.0
    } else {
        AppSettings::default_for_system()
    };
    settings.sanitize();
    validate_settings(&settings)?;
    Ok(settings)
}

pub(crate) fn persist_settings_document_unlocked(
    settings_file: &Path,
    settings: &AppSettings,
) -> Result<()> {
    validate_settings(settings)?;
    if let Some(parent) = settings_file.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let start = std::time::Instant::now();
    let serialized = toml::to_string_pretty(settings).context("failed to serialize settings")?;
    let serialized_at = std::time::Instant::now();
    let result = atomic_write(settings_file, serialized);
    log::debug!(
        "settings serialize={:?} write={:?}",
        serialized_at - start,
        serialized_at.elapsed()
    );
    result
}

fn validate_settings(settings: &AppSettings) -> Result<()> {
    settings
        .ssh_bridge
        .validate()
        .map_err(anyhow::Error::msg)
        .context("invalid SSH Bridge settings")
}

fn repair_invalid_bridge_policy(settings: &mut AppSettings, settings_file: &Path) -> bool {
    let Err(error) = settings.ssh_bridge.validate() else {
        return false;
    };
    log::warn!(
        "invalid SSH Bridge policy in {}; using the default policy: {error}",
        settings_file.display()
    );
    settings.ssh_bridge.security_policy = Default::default();
    true
}

fn preserve_newer_bridge_policy(settings: &mut AppSettings, latest: &AppSettings) {
    let latest_policy = &latest.ssh_bridge.security_policy;
    let requested_policy = &settings.ssh_bridge.security_policy;
    if latest_policy.generation > requested_policy.generation
        || (latest_policy.generation == requested_policy.generation
            && latest_policy != requested_policy)
    {
        settings.ssh_bridge.security_policy = latest_policy.clone();
    }
}

fn settings_lock_path(settings_file: &Path) -> PathBuf {
    let mut path = settings_file.as_os_str().to_os_string();
    path.push(".lock");
    path.into()
}

fn read_settings_file(settings_file: &Path) -> Result<(AppSettings, bool, bool)> {
    let content = fs::read_to_string(settings_file)
        .with_context(|| format!("failed to read {}", settings_file.display()))?;

    if content.trim().is_empty() {
        return Ok((AppSettings::default_for_system(), false, false));
    }

    let mut raw: toml::Value = toml::from_str(&content)
        .with_context(|| format!("failed to parse {}", settings_file.display()))?;
    let table = raw.as_table();
    let legacy_ai = raw.get("selected_ai_provider_id").is_some()
        || raw
            .get("ai_providers")
            .and_then(|v| v.as_array())
            .is_some_and(|providers| {
                providers
                    .iter()
                    .any(|p| p.get("protocol").is_none() || p.get("model").is_some())
            });
    let has_onboarding_field =
        table.is_some_and(|table| table.contains_key("completed_onboarding_version"));
    let has_legacy_font = table
        .and_then(|t| t.get("font_family"))
        .and_then(toml::Value::as_str)
        .is_some_and(|font| !font.trim().is_empty());
    let has_terminal_font_family =
        table.is_some_and(|table| table.contains_key("terminal_font_family"));
    let has_open_ssh_integration_mode =
        table.is_some_and(|table| table.contains_key("open_ssh_integration_mode"));
    let has_interface_font_size =
        table.is_some_and(|table| table.contains_key("interface_font_size"));
    let has_terminal_font_size =
        table.is_some_and(|table| table.contains_key("terminal_font_size"));
    let legacy_font_size = raw
        .as_table_mut()
        .and_then(|table| table.remove("font_size"));
    let migrated_font_sizes = legacy_font_size.is_some();
    if let Some(legacy_font_size) = legacy_font_size
        && let Some(table) = raw.as_table_mut()
    {
        if !has_interface_font_size {
            table.insert("interface_font_size".into(), legacy_font_size.clone());
        }
        if !has_terminal_font_size {
            table.insert("terminal_font_size".into(), legacy_font_size);
        }
    }
    let mut settings: AppSettings = raw
        .try_into()
        .with_context(|| format!("failed to parse {}", settings_file.display()))?;
    if legacy_ai {
        let backup = settings_file.with_extension("toml.pre-providers.bak");
        if !backup.try_exists()? {
            paths::atomic_write_user_only(&backup, content.as_bytes())?;
        }
    }
    let migrated_terminal_font_family = !has_terminal_font_family;
    if migrated_terminal_font_family && has_legacy_font {
        settings.terminal_font_family = settings.font_family.clone();
    }
    let migrated_open_ssh_integration =
        !has_open_ssh_integration_mode && settings.managed_open_ssh_integration_enabled;
    if migrated_open_ssh_integration {
        settings.open_ssh_integration_mode = miaominal_settings::OpenSshIntegrationMode::Direct;
    }
    settings.managed_open_ssh_integration_enabled = false;

    Ok((
        settings,
        has_onboarding_field,
        migrated_font_sizes
            || migrated_terminal_font_family
            || migrated_open_ssh_integration
            || legacy_ai,
    ))
}

fn has_existing_app_data(settings_file: &Path) -> Result<bool> {
    let Some(config_dir) = settings_file.parent() else {
        return Ok(false);
    };
    if !config_dir.exists() {
        return Ok(false);
    }

    let settings_lock_file = settings_lock_path(settings_file);
    let app_instance_lock_file = config_dir.join(paths::APP_INSTANCE_LOCK_FILE);
    for entry in fs::read_dir(config_dir)
        .with_context(|| format!("failed to read {}", config_dir.display()))?
    {
        let entry = entry.with_context(|| format!("failed to read {}", config_dir.display()))?;
        if entry.path() == settings_file
            || entry.path() == settings_lock_file
            || entry.path() == app_instance_lock_file
        {
            continue;
        }
        return Ok(true);
    }

    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BridgeSecuritySettingsStore;
    use miaominal_core::ssh_bridge_security::BridgeSecurityLevel;
    use uuid::Uuid;

    struct TestSettingsPath {
        root: PathBuf,
        settings_file: PathBuf,
    }

    impl TestSettingsPath {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("miaominal-settings-test-{}", Uuid::new_v4()));
            let settings_file = root.join("settings.toml");
            Self {
                root,
                settings_file,
            }
        }

        fn create_dir(&self) {
            fs::create_dir_all(&self.root).expect("test config dir should be created");
        }
    }

    impl Drop for TestSettingsPath {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn fresh_install_keeps_onboarding_incomplete() {
        let paths = TestSettingsPath::new();

        let store = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("fresh install settings should load");

        assert!(store.settings().should_show_onboarding());
        assert_eq!(store.settings().completed_onboarding_version, 0);
        assert!(!paths.settings_file.exists());
    }

    #[test]
    fn settings_lock_file_does_not_count_as_existing_app_data() {
        let paths = TestSettingsPath::new();
        let policy_store = BridgeSecuritySettingsStore::open(&paths.settings_file)
            .expect("policy store should open");
        assert_eq!(
            policy_store.policy().unwrap(),
            miaominal_core::ssh_bridge_security::BridgeSecurityPolicy::default()
        );

        let store = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("fresh settings should load");

        assert!(store.settings().should_show_onboarding());
        assert!(!paths.settings_file.exists());
    }

    #[test]
    fn app_instance_lock_file_does_not_count_as_existing_app_data() {
        let paths = TestSettingsPath::new();
        paths.create_dir();
        fs::write(
            paths.root.join(miaominal_paths::APP_INSTANCE_LOCK_FILE),
            b"",
        )
        .expect("app instance lock file should be written");

        let store = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("fresh settings should load");

        assert!(store.settings().should_show_onboarding());
        assert_eq!(store.settings().completed_onboarding_version, 0);
        assert!(!paths.settings_file.exists());
    }

    #[test]
    fn legacy_settings_without_onboarding_field_are_migrated() {
        let paths = TestSettingsPath::new();
        paths.create_dir();
        fs::write(&paths.settings_file, "font_size = 14.0\n")
            .expect("legacy settings file should be written");

        let store = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("legacy settings should load");

        assert!(!store.settings().should_show_onboarding());
        assert_eq!(
            store.settings().completed_onboarding_version,
            CURRENT_ONBOARDING_VERSION
        );

        let persisted = fs::read_to_string(&paths.settings_file)
            .expect("migrated settings file should be readable");
        assert!(persisted.contains("completed_onboarding_version = 1"));
        assert!(persisted.contains("interface_font_size = 14.0"));
        assert!(persisted.contains("terminal_font_size = 14.0"));
        assert!(
            !persisted
                .lines()
                .any(|line| line.starts_with("font_size ="))
        );
    }

    #[test]
    fn explicit_new_font_sizes_take_precedence_over_legacy_font_size() {
        let paths = TestSettingsPath::new();
        paths.create_dir();
        fs::write(
            &paths.settings_file,
            concat!(
                "completed_onboarding_version = 1\n",
                "font_size = 13.0\n",
                "interface_font_size = 16.0\n",
                "terminal_font_size = 18.0\n",
            ),
        )
        .expect("settings file should be written");

        let store = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("mixed font size settings should load");

        assert_eq!(store.settings().interface_font_size, 16.0);
        assert_eq!(store.settings().terminal_font_size, 18.0);

        let persisted = fs::read_to_string(&paths.settings_file)
            .expect("migrated settings file should be readable");
        assert!(persisted.contains("interface_font_size = 16.0"));
        assert!(persisted.contains("terminal_font_size = 18.0"));
        assert!(
            !persisted
                .lines()
                .any(|line| line.starts_with("font_size ="))
        );
    }

    #[test]
    fn missing_both_fonts_uses_independent_interface_and_terminal_defaults() {
        let paths = TestSettingsPath::new();
        paths.create_dir();
        fs::write(&paths.settings_file, "completed_onboarding_version = 1\n").unwrap();
        let store = SettingsStore::load_with_path(paths.settings_file.clone()).unwrap();
        let defaults = AppSettings::default();
        assert_eq!(store.settings().font_family, defaults.font_family);
        assert_eq!(
            store.settings().terminal_font_family,
            defaults.terminal_font_family
        );
    }

    #[test]
    fn model_selection_alone_is_a_durable_local_change() {
        let files = TestSettingsPath::new();
        let mut store = SettingsStore::read_path(files.settings_file.clone()).unwrap();
        let selection = miaominal_settings::ModelSelection {
            provider_id: "a".into(),
            model_id: "B".into(),
            reasoning_effort: Some(miaominal_settings::ReasoningLevel::Max),
        };
        assert!(
            store
                .update_unpublished(|s| s.last_model_selection = Some(selection.clone()))
                .unwrap()
        );
        let reopened = SettingsStore::read_path(files.settings_file.clone()).unwrap();
        assert_eq!(
            reopened.settings.last_model_selection.as_ref(),
            Some(&selection)
        );
        assert!(
            !toml::to_string(&reopened.settings.synced_settings())
                .unwrap()
                .contains("last_model_selection")
        );
    }

    #[test]
    fn invalid_provider_migration_keeps_original_bytes() {
        let files = TestSettingsPath::new();
        files.create_dir();
        let source = "[[ai_providers]]\nid='a'\nname='custom'\nprotocol='unknown'\nmodel='old'\n";
        fs::write(&files.settings_file, source).unwrap();
        assert!(SettingsStore::read_path(files.settings_file.clone()).is_err());
        assert_eq!(fs::read_to_string(&files.settings_file).unwrap(), source);
    }

    #[test]
    fn legacy_font_family_is_migrated_to_terminal_font_family() {
        let paths = TestSettingsPath::new();
        paths.create_dir();
        fs::write(
            &paths.settings_file,
            "completed_onboarding_version = 1\nfont_family = \"Fira Code\"\n",
        )
        .expect("legacy settings file should be written");

        let store = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("legacy settings should load");

        assert_eq!(store.settings().font_family, "Fira Code");
        assert_eq!(store.settings().terminal_font_family, "Fira Code");

        let persisted = fs::read_to_string(&paths.settings_file)
            .expect("migrated settings file should be readable");
        assert!(persisted.contains("terminal_font_family = \"Fira Code\""));
    }

    #[test]
    fn explicit_terminal_font_family_is_preserved() {
        let paths = TestSettingsPath::new();
        paths.create_dir();
        fs::write(
            &paths.settings_file,
            concat!(
                "completed_onboarding_version = 1\n",
                "font_family = \"Segoe UI\"\n",
                "terminal_font_family = \"JetBrains Mono\"\n",
            ),
        )
        .expect("settings file should be written");

        let store = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("settings should load");

        assert_eq!(store.settings().font_family, "Segoe UI");
        assert_eq!(store.settings().terminal_font_family, "JetBrains Mono");
    }

    #[test]
    fn legacy_managed_openssh_boolean_migrates_once_to_direct_mode() {
        let paths = TestSettingsPath::new();
        paths.create_dir();
        fs::write(
            &paths.settings_file,
            concat!(
                "completed_onboarding_version = 1\n",
                "managed_open_ssh_integration_enabled = true\n",
            ),
        )
        .expect("legacy settings file should be written");

        let store = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("legacy OpenSSH settings should load");

        assert_eq!(
            store.settings().open_ssh_integration_mode,
            miaominal_settings::OpenSshIntegrationMode::Direct
        );
        assert!(!store.settings().managed_open_ssh_integration_enabled);
        let persisted = fs::read_to_string(&paths.settings_file)
            .expect("migrated settings file should be readable");
        assert!(persisted.contains("open_ssh_integration_mode = \"direct\""));
        assert!(!persisted.contains("managed_open_ssh_integration_enabled"));
    }

    #[test]
    fn explicit_openssh_mode_takes_precedence_over_legacy_boolean() {
        let paths = TestSettingsPath::new();
        paths.create_dir();
        fs::write(
            &paths.settings_file,
            concat!(
                "completed_onboarding_version = 1\n",
                "open_ssh_integration_mode = \"disabled\"\n",
                "managed_open_ssh_integration_enabled = true\n",
            ),
        )
        .expect("settings file should be written");

        let store = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("OpenSSH settings should load");

        assert_eq!(
            store.settings().open_ssh_integration_mode,
            miaominal_settings::OpenSshIntegrationMode::Disabled
        );
        assert!(!store.settings().managed_open_ssh_integration_enabled);
    }

    #[test]
    fn existing_app_data_without_settings_skips_initial_onboarding() {
        let paths = TestSettingsPath::new();
        paths.create_dir();
        fs::write(paths.root.join("sessions.toml"), "sessions = []\n")
            .expect("legacy session data should be written");

        let store = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("legacy app data should load settings");

        assert!(!store.settings().should_show_onboarding());
        assert_eq!(
            store.settings().completed_onboarding_version,
            CURRENT_ONBOARDING_VERSION
        );
        assert!(paths.settings_file.exists());
    }

    #[test]
    fn explicit_incomplete_onboarding_version_is_preserved() {
        let paths = TestSettingsPath::new();
        paths.create_dir();
        fs::write(
            &paths.settings_file,
            "completed_onboarding_version = 0\nfont_size = 14.0\n",
        )
        .expect("settings file should be written");

        let store = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("settings should load");

        assert!(store.settings().should_show_onboarding());
        assert_eq!(store.settings().completed_onboarding_version, 0);
    }

    #[test]
    fn ordinary_settings_updates_preserve_newer_bridge_policy() {
        let paths = TestSettingsPath::new();
        let mut settings_store = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("settings should load");
        let policy_store = BridgeSecuritySettingsStore::open(&paths.settings_file)
            .expect("policy store should open");
        let policy = policy_store
            .set_policy(
                BridgeSecurityLevel::RequireApproval { timeout_secs: 30 },
                42,
            )
            .expect("policy should persist");

        assert!(settings_store.update(|settings| settings.interface_font_size = 18.0));

        assert_eq!(policy_store.policy().unwrap(), policy);
        assert_eq!(settings_store.settings().ssh_bridge.security_policy, policy);
    }

    #[test]
    fn stale_store_can_update_latest_disk_value_back_to_its_old_value() {
        let paths = TestSettingsPath::new();
        let mut initial = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("initial settings should load");
        assert!(initial.update(|settings| settings.interface_font_size = 15.0));

        let mut stale = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("stale settings copy should load");
        let mut current = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("current settings copy should load");
        assert!(current.update(|settings| settings.interface_font_size = 17.0));
        assert_eq!(stale.settings().interface_font_size, 15.0);

        assert!(stale.update(|settings| settings.interface_font_size = 15.0));

        let persisted = load_settings_document_unlocked(&paths.settings_file)
            .expect("updated settings should remain readable");
        assert_eq!(persisted.interface_font_size, 15.0);
        assert_eq!(stale.settings().interface_font_size, 15.0);
    }

    #[test]
    fn invalid_bridge_policy_is_repaired_without_discarding_other_settings() {
        let paths = TestSettingsPath::new();
        paths.create_dir();
        fs::write(
            &paths.settings_file,
            concat!(
                "completed_onboarding_version = 1\n",
                "font_size = 18.0\n",
                "[ssh_bridge.security_policy]\n",
                "updated_at = 1\n",
                "generation = 1\n",
                "[ssh_bridge.security_policy.level]\n",
                "kind = \"require_approval\"\n",
                "timeout_secs = 4\n",
            ),
        )
        .expect("invalid settings should be written");

        let mut store = SettingsStore::load_with_path(paths.settings_file.clone())
            .expect("invalid bridge policy should not discard all settings");
        assert_eq!(store.settings().interface_font_size, 18.0);
        assert_eq!(store.settings().terminal_font_size, 18.0);
        assert_eq!(
            store.settings().ssh_bridge.security_policy,
            miaominal_core::ssh_bridge_security::BridgeSecurityPolicy::default()
        );

        let policy_store = BridgeSecuritySettingsStore::open(&paths.settings_file)
            .expect("policy store should open");
        assert_eq!(
            policy_store
                .policy()
                .expect("repaired policy should be valid on disk"),
            miaominal_core::ssh_bridge_security::BridgeSecurityPolicy::default()
        );

        assert!(store.update(|settings| settings.interface_font_size = 19.0));
        let repaired = load_settings_document_unlocked(&paths.settings_file)
            .expect("repaired settings should remain valid on disk");
        assert_eq!(repaired.interface_font_size, 19.0);
        assert_eq!(
            repaired.ssh_bridge.security_policy,
            miaominal_core::ssh_bridge_security::BridgeSecurityPolicy::default()
        );
    }
}

#[test]
fn backs_up_provider_settings_before_migration() {
    let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&path).unwrap();
    let file = path.join("settings.toml");
    let legacy = "[[ai_providers]]\nid='a'\nname='A'\nkind='custom'\nmodel='local'\n";
    fs::write(&file, legacy).unwrap();
    for _ in 0..2 {
        let store = SettingsStore::read_path(file.clone()).unwrap();
        assert_eq!(store.settings.ai_providers[0].models[0].id, "local");
    }
    assert_eq!(
        fs::read_to_string(file.with_extension("toml.pre-providers.bak")).unwrap(),
        legacy
    );
    assert!(fs::read_to_string(file).unwrap().contains("protocol"));
    fs::remove_dir_all(path).unwrap();
}
