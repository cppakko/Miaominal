// Integrate as a private child module of ui::application.
use super::ApplicationState;
use crate::ui::contracts::keychain::{
    ManagedKeyCommitOperation, ManagedKeyCommitPort, ManagedKeyCommitter, ManagedKeyQueryPort,
};
use gpui_kit::{App, Entity, WeakEntity};
use miaominal_core::keychain::ManagedKeyRecord;

struct ApplicationManagedKeyCommitter(WeakEntity<ApplicationState>);

impl ManagedKeyCommitter for ApplicationManagedKeyCommitter {
    fn commit(
        &self,
        cx: &mut App,
        operation: ManagedKeyCommitOperation,
    ) -> super::persistence::Commit<Vec<ManagedKeyRecord>> {
        let Some(entity) = self.0.upgrade() else {
            return super::persistence::Commit::ready(Err(anyhow::anyhow!(
                "application unavailable"
            )));
        };
        let app = entity.read(cx);
        let queue = app.persistence.clone();
        let services = app.services.clone();
        let state = self.0.clone();
        queue.submit(
            cx,
            true,
            move || {
                let _guard = miaominal_secrets::lock_sync_data();
                let store = services
                    .keychain_store
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("catalog storage unavailable"))?;
                let before = store.load()?;
                let keys = operation(before.clone())?;
                let removed = before
                    .iter()
                    .filter(|k| !keys.iter().any(|v| v.id == k.id))
                    .collect::<Vec<_>>();
                let cleanup = || -> anyhow::Result<_> {
                    if removed.is_empty() {
                        return Ok(None);
                    }
                    let sessions = services
                        .session_store
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("session store unavailable"))?;
                    let mut profiles = sessions.load(&services.secrets)?;
                    let mut dirty = false;
                    for key in &removed {
                        dirty |=
                            super::clear_managed_key_profile_references(&mut profiles, &key.id);
                    }
                    if dirty {
                        sessions.save(&profiles)?
                    }
                    Ok(Some(profiles))
                };
                // A retry always reloads sessions so it cannot overwrite a concurrent edit.
                let outcome = cleanup().or_else(|_| cleanup());
                Ok((keys, outcome))
            },
            move |result, cx| {
                let (records, cleanup) = result?;
                state.update(cx, |app, cx| {
                    app.publish_managed_keys(records.clone(), cx);
                    match cleanup {
                        Ok(Some(profiles)) => app.publish_profiles(profiles, cx),
                        Ok(None) => (),
                        Err(_) => super::persistence::warning("persistence.key_cleanup", cx),
                    }
                })?;
                Ok(records)
            },
        )
    }
}

impl ApplicationState {
    pub(in crate::ui) fn managed_key_ports(
        entity: &Entity<Self>,
    ) -> (ManagedKeyQueryPort, ManagedKeyCommitPort) {
        let reader = entity.downgrade();
        let writer = ApplicationManagedKeyCommitter(entity.downgrade());
        (
            ManagedKeyQueryPort::new(move |cx| {
                reader
                    .upgrade()
                    .map(|application| application.read(cx).managed_keys.clone())
                    .unwrap_or_default()
            }),
            ManagedKeyCommitPort::new(writer),
        )
    }
}
