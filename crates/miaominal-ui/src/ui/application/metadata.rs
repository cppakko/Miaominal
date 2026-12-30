use super::*;
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// Desired values, never relative toggles. The committed catalog stays untouched on failure.
#[derive(Clone)]
pub(crate) enum ProfileMutation {
    Favorite(bool),
    Shortcut(bool),
    Paths(Vec<String>),
}
type MetadataKey = (String, std::mem::Discriminant<ProfileMutation>);
type PendingValue = (u64, ProfileMutation, Arc<AtomicBool>);
#[derive(Default)]
pub(super) struct PendingMetadata {
    values: HashMap<MetadataKey, PendingValue>,
    version: u64,
}
impl ProfileMutation {
    pub(crate) fn apply(&self, id: &str, profiles: &mut [SessionProfile]) -> anyhow::Result<()> {
        let p = profiles
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| anyhow::anyhow!("host removed"))?;
        match self {
            Self::Favorite(value) => p.is_favorite = *value,
            Self::Shortcut(value) if p.is_ssh() => p.edit_shortcut = *value,
            Self::Paths(paths) if p.is_ssh() => p.remote_path_favorites.clone_from(paths),
            _ => anyhow::bail!("host protocol changed"),
        }
        Ok(())
    }
    pub(crate) fn submit(&self, id: String, cx: &mut App) -> Option<Vec<SessionProfile>> {
        let entity = cx.try_global::<GlobalApplicationState>()?.0.clone();
        Some(entity.update(cx, |app, cx| {
            if app.persistence.suspended() {
                return app.preview_profiles();
            }
            let key = (id.clone(), std::mem::discriminant(self));
            app.metadata.version = app.metadata.version.wrapping_add(1);
            let version = app.metadata.version;
            let superseded = Arc::new(AtomicBool::new(false));
            if let Some((_, _, previous)) = app
                .metadata
                .values
                .insert(key.clone(), (version, self.clone(), superseded.clone()))
            {
                previous.store(true, Ordering::Release);
            }
            app.generations.catalogs = next_generation(app.generations.catalogs);
            cx.notify();
            let state = cx.entity().downgrade();
            let change = self.clone();
            let store = app.services.session_store.clone();
            let secrets = app.services.secrets.clone();
            app.persistence.submit(
                cx,
                false,
                move || {
                    let _guard = miaominal_secrets::lock_sync_data();
                    if superseded.load(Ordering::Acquire) {
                        return Ok(None);
                    }
                    let store =
                        store.ok_or_else(|| anyhow::anyhow!("session storage unavailable"))?;
                    let mut profiles = store.load(&secrets)?;
                    change.apply(&id, &mut profiles)?;
                    store.save(&profiles)?;
                    Ok(Some(profiles))
                },
                move |result, cx| {
                    state.update(cx, move |app, cx| {
                        let latest = app
                            .metadata
                            .values
                            .get(&key)
                            .is_some_and(|(v, _, _)| *v == version);
                        if latest {
                            app.metadata.values.remove(&key);
                        }
                        match result {
                            Ok(None) => Ok(()),
                            Ok(Some(profiles)) => {
                                app.publish_profiles(profiles, cx);
                                Ok(())
                            }
                            Err(e) => {
                                if latest {
                                    app.generations.catalogs =
                                        next_generation(app.generations.catalogs);
                                    cx.notify();
                                    persistence::warning("persistence.failed", cx);
                                }
                                Err(e)
                            }
                        }
                    })?
                },
            );
            app.preview_profiles()
        }))
    }
}
impl ApplicationState {
    pub(super) fn preview_profiles(&self) -> Vec<SessionProfile> {
        let mut profiles = self.catalog.profiles();
        for ((id, _), (_, mutation, _)) in &self.metadata.values {
            let _ = mutation.apply(id, &mut profiles);
        }
        profiles
    }
}
