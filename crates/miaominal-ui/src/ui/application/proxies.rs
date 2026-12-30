// Integrate as a private child module of ui::application.
use super::ApplicationState;
use crate::ui::contracts::proxies::{ProxyCommitOperation, ProxyCommitPort, ProxyCommitter};
use gpui_kit::{App, Entity, WeakEntity};
use miaominal_core::proxy::ProxyProfile;

struct ApplicationProxyCommitter(WeakEntity<ApplicationState>);

impl ProxyCommitter for ApplicationProxyCommitter {
    fn commit(
        &self,
        cx: &mut App,
        operation: ProxyCommitOperation,
    ) -> super::persistence::Commit<Vec<ProxyProfile>> {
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
                    .proxy_store
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("catalog storage unavailable"))?;
                operation(
                    store.load(&services.secrets)?,
                    services
                        .session_store
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("session store unavailable"))?
                        .load(&services.secrets)?,
                )
            },
            move |result, cx| {
                let records = result?;
                state.update(cx, |app, cx| app.publish_proxies(records.clone(), cx))?;
                Ok(records)
            },
        )
    }
}

impl ApplicationState {
    pub(in crate::ui) fn proxy_commit_port(entity: &Entity<Self>) -> ProxyCommitPort {
        ProxyCommitPort::new(ApplicationProxyCommitter(entity.downgrade()))
    }
}
