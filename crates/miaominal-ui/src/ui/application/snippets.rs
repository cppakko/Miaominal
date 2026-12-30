use gpui_kit::{App, WeakEntity};
use miaominal_core::snippet::SnippetRecord;
use std::rc::Rc;

use super::{ApplicationState, application_state};
use crate::ui::contracts::snippets::{SnippetCatalog, SnippetCatalogPort, SnippetCommitOperation};

struct ApplicationSnippetCatalog(WeakEntity<ApplicationState>);

impl SnippetCatalog for ApplicationSnippetCatalog {
    fn snapshot(&self, cx: &App) -> Vec<SnippetRecord> {
        self.0
            .upgrade()
            .map(|application| application.read(cx).snippets.clone())
            .unwrap_or_default()
    }

    fn commit(
        &self,
        cx: &mut App,
        operation: SnippetCommitOperation,
    ) -> super::persistence::Commit<Vec<SnippetRecord>> {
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
            false,
            move || {
                let _guard = miaominal_secrets::lock_sync_data();
                let store = services
                    .snippet_store
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("catalog storage unavailable"))?;
                operation(store.load()?)
            },
            move |result, cx| {
                let records = result?;
                state.update(cx, |app, cx| app.publish_snippets(records.clone(), cx))?;
                Ok(records)
            },
        )
    }
}

pub(super) fn port(cx: &App) -> SnippetCatalogPort {
    SnippetCatalogPort::new(Rc::new(ApplicationSnippetCatalog(
        application_state(cx).downgrade(),
    )))
}
