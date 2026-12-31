//! Desktop provider operations. Mutations run on the settings persistence queue.
pub use miaominal_agent::{catalog::resolver::resolve_model, model::discovery::*};
use miaominal_secrets::{SecretKind, SecretStore};
use miaominal_settings::AiProviderConfig;
use miaominal_storage::SettingsStore;

pub fn save_provider(
    store: &mut SettingsStore,
    secrets: &SecretStore,
    provider: &mut AiProviderConfig,
    key: Option<&str>,
) -> anyhow::Result<bool> {
    crate::SettingsService::persist_ai_provider(store, secrets, provider, key)
}

pub fn delete_provider(
    store: &mut SettingsStore,
    secrets: &SecretStore,
    id: String,
) -> anyhow::Result<bool> {
    let _guard = miaominal_secrets::lock_sync_data();
    store.reload_from_disk()?;
    let kind = SecretKind::AiProviderApiKey;
    let previous = secrets.get(&id, kind)?.map(zeroize::Zeroizing::new);
    if previous.is_some() {
        secrets.delete(&id, kind)?;
    }
    match store.update_unpublished(|settings| {
        settings.ai_providers.retain(|item| item.id != id);
        if settings
            .last_model_selection
            .as_ref()
            .is_some_and(|selection| selection.provider_id == id)
        {
            settings.last_model_selection = None;
        }
    }) {
        Ok(changed) => Ok(changed),
        Err(error) => {
            if let Some(key) = previous
                && let Err(rollback_error) = secrets.set(&id, kind, &key)
            {
                return Err(crate::rollback_failure(anyhow::anyhow!(
                    "failed to delete AI provider: {error:#}; restoring the previous API key also failed: {rollback_error:#}"
                )));
            }
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use miaominal_secrets::{CredentialStore, credential_backend::CredentialBackend};
    use std::path::PathBuf;
    use std::sync::Mutex;

    // Simulate a failure between the secret mutation and the settings write.
    struct FailingDisk {
        lock_path: PathBuf,
        value: Mutex<Option<String>>,
    }
    impl FailingDisk {
        fn block_next_commit(&self) -> Result<()> {
            std::fs::remove_file(&self.lock_path)?;
            std::fs::create_dir(&self.lock_path)?;
            Ok(())
        }
    }
    impl CredentialBackend for FailingDisk {
        fn name(&self) -> &'static str {
            "provider-rollback-test"
        }
        fn get(&self, _: &str, _: &str) -> Result<Option<String>> {
            Ok(self.value.lock().unwrap().clone())
        }
        fn set(&self, _: &str, _: &str, value: &str) -> Result<()> {
            *self.value.lock().unwrap() = Some(value.into());
            if value == "replacement" {
                self.block_next_commit()?;
            }
            Ok(())
        }
        fn delete(&self, _: &str, _: &str) -> Result<()> {
            *self.value.lock().unwrap() = None;
            self.block_next_commit()
        }
    }
    #[test]
    fn failed_provider_save_and_delete_restore_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let lock_path = dir.path().join("settings.toml.lock");
        let mut store = SettingsStore::load_with_path(path.clone()).unwrap();
        let mut provider = AiProviderConfig::custom(miaominal_settings::AiProtocol::OpenAiChat);
        provider.model = "local".into();
        provider.base_url = "http://localhost/v1".into();
        let backend = FailingDisk {
            lock_path: lock_path.clone(),
            value: Mutex::default(),
        };
        let secrets = SecretStore::with_credentials(CredentialStore::with_backend("test", backend));
        save_provider(&mut store, &secrets, &mut provider, Some("original")).unwrap();
        let original = std::fs::read_to_string(&path).unwrap();
        assert!(!original.contains("original"));
        provider.name = "edited".into();
        for delete in [false, true] {
            let result = if delete {
                delete_provider(&mut store, &secrets, provider.id.clone())
            } else {
                save_provider(&mut store, &secrets, &mut provider, Some("replacement"))
            };
            assert!(result.is_err());
            assert_eq!(
                secrets
                    .get(&provider.id, SecretKind::AiProviderApiKey)
                    .unwrap()
                    .as_deref(),
                Some("original")
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
            std::fs::remove_dir(&lock_path).unwrap();
        }
    }

    #[test]
    fn delete_provider_marks_credential_rollback_failure() {
        struct AlwaysFailSet {
            lock_path: PathBuf,
            value: Mutex<Option<String>>,
            fail_set: Mutex<bool>,
        }
        impl CredentialBackend for AlwaysFailSet {
            fn name(&self) -> &'static str {
                "always-fail-set"
            }
            fn get(&self, _: &str, _: &str) -> Result<Option<String>> {
                Ok(self.value.lock().unwrap().clone())
            }
            fn set(&self, _: &str, _: &str, value: &str) -> Result<()> {
                if *self.fail_set.lock().unwrap() {
                    anyhow::bail!("keychain locked");
                }
                *self.value.lock().unwrap() = Some(value.into());
                Ok(())
            }
            fn delete(&self, _: &str, _: &str) -> Result<()> {
                *self.value.lock().unwrap() = None;
                std::fs::remove_file(&self.lock_path)?;
                std::fs::create_dir(&self.lock_path)?;
                *self.fail_set.lock().unwrap() = true;
                Ok(())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let lock_path = dir.path().join("settings.toml.lock");
        let mut store = SettingsStore::load_with_path(path).unwrap();
        let mut provider = AiProviderConfig::custom(miaominal_settings::AiProtocol::OpenAiChat);
        provider.model = "local".into();
        provider.base_url = "http://localhost/v1".into();
        let secrets = SecretStore::with_credentials(CredentialStore::with_backend(
            "test",
            AlwaysFailSet {
                lock_path: lock_path.clone(),
                value: Mutex::default(),
                fail_set: Mutex::new(false),
            },
        ));
        save_provider(&mut store, &secrets, &mut provider, Some("original")).unwrap();
        let error = delete_provider(&mut store, &secrets, provider.id.clone()).unwrap_err();
        assert!(error.is::<crate::CredentialRollbackFailed>());
        assert!(format!("{error:#}").contains("keychain locked"));
        std::fs::remove_dir(&lock_path).unwrap();
    }
}
