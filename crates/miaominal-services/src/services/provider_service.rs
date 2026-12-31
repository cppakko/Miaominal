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
    let result = store.update_unpublished(|settings| {
        settings.ai_providers.retain(|item| item.id != id);
        if settings.selected_ai_provider_id.as_deref() == Some(id.as_str()) {
            settings.selected_ai_provider_id = None;
        }
    });
    if result.is_err()
        && let Some(key) = previous
    {
        secrets.set(&id, kind, &key).map_err(|e| {
            anyhow::anyhow!("AI provider deletion and credential rollback failed: {e}")
        })?;
    }
    result
}
