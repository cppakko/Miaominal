use crate::ui::application::persistence::Commit;
use std::rc::Rc;

use miaominal_core::{profile::SessionProfile, proxy::ProxyProfile};

pub(crate) type ProfileCommitOperation =
    Box<dyn FnOnce(Vec<SessionProfile>) -> anyhow::Result<Vec<SessionProfile>> + Send>;

/// Serializes profile commands against the application catalog. The feature
/// operation must durably persist its candidate before returning success.
pub(crate) trait ProfileCommitter {
    fn commit(
        &self,
        cx: &mut gpui_kit::App,
        operation: ProfileCommitOperation,
    ) -> Commit<Vec<SessionProfile>>;
}

#[derive(Clone)]
pub(crate) struct ProfileCommitPort(Rc<dyn ProfileCommitter>);

impl ProfileCommitPort {
    pub(crate) fn new(writer: Rc<dyn ProfileCommitter>) -> Self {
        Self(writer)
    }

    /// Read and persist under the same gate. Publication survives a dropped receiver.
    pub(crate) fn commit(
        &self,
        cx: &mut gpui_kit::App,
        operation: impl FnOnce(Vec<SessionProfile>) -> anyhow::Result<Vec<SessionProfile>>
        + Send
        + 'static,
    ) -> Commit<Vec<SessionProfile>> {
        self.0.commit(cx, Box::new(operation))
    }

    pub(crate) fn mutate<T: Send + 'static>(
        &self,
        cx: &mut gpui_kit::App,
        operation: impl FnOnce(&mut Vec<SessionProfile>) -> anyhow::Result<T> + Send + 'static,
    ) -> Commit<(Vec<SessionProfile>, T)> {
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        self.commit(cx, move |mut profiles| {
            let value = operation(&mut profiles)?;
            let _ = tx.send(value);
            Ok(profiles)
        })
        .map(move |profiles| Ok((profiles, rx.try_recv()?)))
    }
}

/// Read access to committed connection data, independent of any window or session.
pub(crate) trait CatalogReader {
    fn profiles(&self) -> Vec<SessionProfile>;
    fn profile(&self, id: &str) -> Option<SessionProfile>;
    fn proxies(&self) -> Vec<ProxyProfile>;
}

/// An application-owned catalog reader. Clones retain the same source across reloads.
#[derive(Clone)]
pub(crate) struct CatalogQueryPort(Rc<dyn CatalogReader>);

impl CatalogQueryPort {
    pub(crate) fn new(reader: Rc<dyn CatalogReader>) -> Self {
        Self(reader)
    }

    pub(crate) fn profiles(&self) -> Vec<SessionProfile> {
        self.0.profiles()
    }

    pub(crate) fn profile(&self, id: &str) -> Option<SessionProfile> {
        self.0.profile(id)
    }

    pub(crate) fn proxies(&self) -> Vec<ProxyProfile> {
        self.0.proxies()
    }
}
