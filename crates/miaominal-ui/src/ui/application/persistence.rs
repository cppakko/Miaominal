//! The queue and completion callbacks live on GPUI. Only owned operations travel to Tokio.
//! Publication is part of the queue item: a later write cannot publish before an earlier one.
use super::*;
use anyhow::{Result, anyhow};
use futures::{FutureExt, future::LocalBoxFuture};
use gpui_kit::Window;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::{Semaphore, oneshot};

type CommitId = u64;
type PersistenceEpoch = u64;
type PersistenceCommand = Box<dyn FnOnce(&mut App)>;

#[derive(Clone)]
pub(crate) struct PersistenceCoordinator(Rc<Queue>);
struct Queue {
    runtime: TokioHandle,
    reads: Arc<Semaphore>,
    pending: RefCell<VecDeque<PersistenceCommand>>,
    running: Cell<bool>,
    exclusive: Cell<bool>,
    serial: Cell<CommitId>,
    epoch: Arc<AtomicU64>,
    generation: Cell<u64>,
    pub(super) closing: Cell<bool>,
    errors: Cell<u64>,
}

pub(crate) struct Commit<T>(LocalBoxFuture<'static, Result<T>>);

impl<T: 'static> Commit<T> {
    pub fn ready(result: Result<T>) -> Self {
        Self(std::future::ready(result).boxed_local())
    }
    pub fn map<U: 'static>(self, f: impl FnOnce(T) -> Result<U> + 'static) -> Commit<U> {
        Commit(async move { self.0.await.and_then(f) }.boxed_local())
    }
    #[cfg(test)]
    pub fn immediate_for_test(self) -> Result<T> {
        self.0.now_or_never().expect("fixture is synchronous")
    }
    pub async fn result(self) -> Result<T> {
        self.0.await
    }
    pub fn on<C: 'static>(
        mut self,
        owner: &C,
        cx: &mut Context<C>,
        f: impl FnOnce(&C, Result<T>, &mut Context<C>) + 'static,
    ) {
        if let Some(r) = self.0.as_mut().now_or_never() {
            f(owner, r, cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            let r = self.result().await;
            let _ = this.update(cx, |owner, cx| f(owner, r, cx));
        })
        .detach();
    }
    pub fn on_mut<C: 'static>(
        mut self,
        owner: &mut C,
        cx: &mut Context<C>,
        f: impl FnOnce(&mut C, Result<T>, &mut Context<C>) + 'static,
    ) {
        if let Some(r) = self.0.as_mut().now_or_never() {
            f(owner, r, cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            let r = self.result().await;
            let _ = this.update(cx, |owner, cx| f(owner, r, cx));
        })
        .detach();
    }
    pub fn in_window<C: 'static>(
        mut self,
        owner: &mut C,
        window: &mut Window,
        cx: &mut Context<C>,
        f: impl FnOnce(&mut C, Result<T>, &mut Window, &mut Context<C>) + 'static,
    ) {
        if let Some(r) = self.0.as_mut().now_or_never() {
            f(owner, r, window, cx);
            return;
        }
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let r = self.result().await;
            let _ = handle.update(cx, |_, window, cx| {
                this.update(cx, |owner, cx| f(owner, r, window, cx))
            });
        })
        .detach();
    }
    pub fn with_window<C: 'static>(
        mut self,
        owner: &C,
        window: &mut Window,
        cx: &mut Context<C>,
        f: impl FnOnce(&C, Result<T>, &mut Window, &mut Context<C>) + 'static,
    ) {
        if let Some(r) = self.0.as_mut().now_or_never() {
            f(owner, r, window, cx);
            return;
        }
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let r = self.result().await;
            let _ = handle.update(cx, |_, window, cx| {
                this.update(cx, |owner, cx| f(owner, r, window, cx))
            });
        })
        .detach();
    }
}

impl PersistenceCoordinator {
    pub(super) fn new(runtime: TokioHandle) -> Self {
        Self(Rc::new(Queue {
            runtime,
            reads: Arc::new(Semaphore::new(4)),
            pending: RefCell::default(),
            running: Cell::new(false),
            exclusive: Cell::new(false),
            serial: Cell::new(0),
            epoch: Arc::default(),
            generation: Cell::new(0),
            closing: Cell::new(false),
            errors: Cell::new(0),
        }))
    }
    pub fn current(cx: &App) -> Option<Self> {
        cx.try_global::<GlobalApplicationState>()
            .map(|a| a.0.read(cx).persistence.clone())
    }
    pub fn busy(&self) -> bool {
        self.0.running.get()
    }
    pub fn closing(&self) -> bool {
        self.0.closing.get()
    }
    pub fn suspended(&self) -> bool {
        self.closing() || self.0.exclusive.get()
    }
    pub fn set_closing(&self, value: bool) {
        self.0.closing.set(value)
    }
    pub fn errors(&self) -> u64 {
        self.0.errors.get()
    }
    pub fn epoch(&self) -> PersistenceEpoch {
        self.0.epoch.load(Ordering::Acquire)
    }
    pub fn invalidate_data(&self) {
        self.invalidate_credentials();
        self.0
            .generation
            .set(self.0.generation.get().wrapping_add(1));
    }
    pub fn invalidate_credentials(&self) {
        self.0.epoch.fetch_add(1, Ordering::AcqRel);
    }
    fn advance(&self, cx: &mut App) {
        let next = self.0.pending.borrow_mut().pop_front();
        if let Some(run) = next {
            run(cx)
        } else {
            self.0.running.set(false)
        }
    }

    pub fn submit<T: Send + 'static, U: 'static>(
        &self,
        cx: &mut App,
        sensitive: bool,
        operation: impl FnOnce() -> Result<T> + Send + 'static,
        publish: impl FnOnce(Result<T>, &mut App) -> Result<U> + 'static,
    ) -> Commit<U> {
        if self.suspended() {
            return Commit::ready(Err(anyhow!("persistence suspended")));
        }
        self.follow_up(cx, sensitive, operation, publish)
    }

    /// Work belonging to an already accepted transaction must drain even during quit.
    pub(super) fn follow_up<T: Send + 'static, U: 'static>(
        &self,
        cx: &mut App,
        sensitive: bool,
        operation: impl FnOnce() -> Result<T> + Send + 'static,
        publish: impl FnOnce(Result<T>, &mut App) -> Result<U> + 'static,
    ) -> Commit<U> {
        let epoch = self.epoch();
        let generation = self.0.generation.get();
        let id = self.0.serial.get().wrapping_add(1);
        self.0.serial.set(id);
        let queue = self.clone();
        let (send, receive) = oneshot::channel();
        let queued = Instant::now();
        self.0.pending.borrow_mut().push_back(Box::new(move |cx| {
            let stale = generation != queue.0.generation.get();
            let active = queue.0.epoch.clone();
            let worker = queue.0.runtime.spawn_blocking(move || {
                // Tokio may queue the closure after the foreground has dispatched it.
                if stale || sensitive && epoch != active.load(Ordering::Acquire) {
                    anyhow::bail!("credential context changed")
                }
                let start = Instant::now();
                let result = operation();
                log::debug!(
                    "persistence id={id} wait={:?} work={:?}",
                    start - queued,
                    start.elapsed()
                );
                result
            });
            cx.spawn(async move |cx| {
                let result = worker
                    .await
                    .map_err(|_| anyhow!("persistence worker stopped"))
                    .and_then(|x| x);
                cx.update(move |cx| {
                    let start = Instant::now();
                    if result.as_ref().is_err_and(|error| {
                        error.is::<miaominal_services::CredentialRollbackFailed>()
                    }) {
                        warning("persistence.rollback_failed", cx);
                        if let Some(state) = cx
                            .try_global::<GlobalApplicationState>()
                            .map(|a| a.0.clone())
                        {
                            state.update(cx, |app, cx| app.schedule_catalog_read(None, false, cx));
                        }
                    }
                    let result = if generation != queue.0.generation.get()
                        || sensitive && queue.epoch() != epoch
                    {
                        Err(anyhow!("credential context changed"))
                    } else {
                        result
                    };
                    let result = publish(result, cx);
                    if result.is_err() {
                        queue.0.errors.set(queue.errors().wrapping_add(1));
                    }
                    let _ = send.send(result);
                    log::debug!("persistence id={id} publish={:?}", start.elapsed());
                    queue.advance(cx);
                });
            })
            .detach();
        }));
        if !self.0.running.replace(true) {
            self.advance(cx)
        }
        Commit(
            async move {
                receive
                    .await
                    .map_err(|_| anyhow!("persistence cancelled"))?
            }
            .boxed_local(),
        )
    }

    pub fn barrier(&self, cx: &mut App) -> Commit<()> {
        let before = self.errors();
        let queue = self.clone();
        self.submit(
            cx,
            false,
            || Ok(()),
            move |r, _| {
                r?;
                anyhow::ensure!(
                    queue.errors() == before,
                    "pending changes could not be saved"
                );
                Ok(())
            },
        )
    }
}

pub(crate) fn read<T: Send + 'static>(
    cx: &mut App,
    operation: impl FnOnce() -> Result<T> + Send + 'static,
) -> Commit<T> {
    let Some(queue) = PersistenceCoordinator::current(cx) else {
        let task = cx.background_executor().spawn(async move { operation() });
        return Commit(task.boxed_local());
    };
    queue.read(operation)
}

impl PersistenceCoordinator {
    fn read<T: Send + 'static>(
        &self,
        operation: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Commit<T> {
        let queue = self.clone();
        let epoch = queue.epoch();
        Commit(
            async move {
                let permit = queue.0.reads.clone().acquire_owned().await?;
                anyhow::ensure!(!queue.0.exclusive.get(), "credential context changing");
                let active = queue.0.epoch.clone();
                let r = queue
                    .0
                    .runtime
                    .spawn_blocking(move || {
                        // Cancelling the window's receiver cannot cancel a running blocking job.
                        let _permit = permit;
                        anyhow::ensure!(
                            epoch == active.load(Ordering::Acquire),
                            "credential context changed"
                        );
                        operation()
                    })
                    .await
                    .map_err(|_| anyhow!("read worker stopped"))?;
                anyhow::ensure!(
                    epoch == queue.epoch() && !queue.0.exclusive.get(),
                    "credential context changed"
                );
                r
            }
            .boxed_local(),
        )
    }
}

pub(crate) fn warning(key: &str, cx: &mut App) {
    use crate::ui::components::notifications::*;
    publish_app_notification(
        AppNotification::new(
            AppNotificationTone::Warning,
            AppNotificationPriority::High,
            i18n::string(key),
            String::new(),
        )
        .stable_id(key.to_string()),
        cx,
    );
}

#[cfg(test)]
mod tests;

/// Standalone controller harnesses have no ApplicationState.
pub(crate) fn write<T: Send + 'static>(
    cx: &mut App,
    sensitive: bool,
    operation: impl FnOnce() -> Result<T> + Send + 'static,
    publish: impl FnOnce(&T, &mut App) + 'static,
) -> Commit<T> {
    match PersistenceCoordinator::current(cx) {
        Some(q) => q.submit(cx, sensitive, operation, move |result, cx| {
            let value = result?;
            publish(&value, cx);
            Ok(value)
        }),
        None => {
            let task = cx.background_executor().spawn(async move { operation() });
            let (tx, rx) = oneshot::channel();
            cx.spawn(async move |cx| {
                let result = task.await;
                if let Ok(v) = &result {
                    cx.update(|cx| publish(v, cx));
                }
                let _ = tx.send(result);
            })
            .detach();
            Commit(async move { rx.await? }.boxed_local())
        }
    }
}
pub(crate) fn publish_store(store: &SettingsStore, cx: &mut App) {
    if let Some(entity) = cx
        .try_global::<GlobalApplicationState>()
        .map(|a| a.0.clone())
    {
        entity.update(cx, |app, cx| {
            app.publish_settings(
                store.clone(),
                app.catalog.proxies(),
                app.sync_engine.clone(),
                cx,
            );
            miaominal_settings::install(
                app.preferences
                    .effective(&app.settings_store)
                    .settings()
                    .clone(),
            );
        })
    }
}

pub(crate) fn effective_store(cx: &App, fallback: SettingsStore) -> SettingsStore {
    cx.try_global::<GlobalApplicationState>()
        .map(|state| {
            let app = state.0.read(cx);
            app.preferences.effective(&app.settings_store)
        })
        .unwrap_or(fallback)
}

pub(crate) fn sync_source(
    cx: &App,
    epoch: Option<u64>,
    engine: SyncEngine,
    settings: SettingsStore,
) -> Result<(SyncEngine, SettingsStore)> {
    let Some(state) = cx.try_global::<GlobalApplicationState>() else {
        return Ok((engine, settings));
    };
    let app = state.0.read(cx);
    anyhow::ensure!(
        Some(app.persistence.epoch()) == epoch && !app.persistence.suspended(),
        "sync cancelled"
    );
    anyhow::ensure!(
        !app.preferences_failed(),
        "{}",
        i18n::string("persistence.failed")
    );
    Ok((app.sync_engine.clone(), app.settings_store.clone()))
}

pub(crate) fn finish_sync(cx: &mut App, epoch: Option<u64>, result: &SyncTaskResult) -> Result<()> {
    if let Some(entity) = cx
        .try_global::<GlobalApplicationState>()
        .map(|a| a.0.clone())
    {
        anyhow::ensure!(
            Some(entity.read(cx).persistence.epoch()) == epoch,
            "sync cancelled"
        );
        entity.update(cx, |app, cx| {
            app.apply_manual_sync_result(result.clone(), cx)
        });
    }
    Ok(())
}

pub(crate) fn lock_transition(mut engine: SyncEngine) -> LocalVaultTransition {
    let secrets = SecretStore::new_locked_vault();
    engine
        .config_store
        .replace_credentials(secrets.credentials());
    LocalVaultTransition {
        secrets,
        sync_engine: engine,
        mode: LocalVaultMode::Locked,
        session_passphrase: None,
    }
}

pub(crate) fn exclusive<T: Send + 'static>(
    cx: &mut App,
    work: impl FnOnce(Option<AppServices>) -> Result<T> + Send + 'static,
    publish: impl FnOnce(&mut T, &mut App) + 'static,
) -> Commit<T> {
    preferences::flush(cx);
    let Some(q) = PersistenceCoordinator::current(cx) else {
        return Commit::ready(Err(anyhow!("application unavailable")));
    };
    if q.closing() || q.0.exclusive.replace(true) {
        return Commit::ready(Err(anyhow!("persistence suspended")));
    }
    let entity = application_state(cx);
    let state = entity.read(cx);
    let services = state.services.clone();
    let scheduler = state.auto_sync.clone();
    if let Some(sync) = &state.auto_sync {
        sync.set_vault_locked(true);
    }
    if let Some(executor) = &state.sync_executor {
        executor.suspend(true);
    }
    let queue = q.clone();
    q.follow_up(
        cx,
        true,
        move || {
            let _paused = scheduler
                .map(|service| service.pause_for_storage_change())
                .transpose()?;
            SyncService::with_sync_paused(|| {
                let _guard = miaominal_secrets::lock_sync_data();
                work(Some(services))
            })
        },
        move |mut r, cx| {
            queue.0.exclusive.set(false);
            if let Ok(value) = &mut r {
                publish(value, cx)
            }
            let state = entity.read(cx);
            if let Some(executor) = &state.sync_executor {
                executor.suspend(false);
            }
            if let Some(sync) = &state.auto_sync {
                sync.set_vault_locked(state.vault_status == ApplicationVaultStatus::Locked);
            }
            r
        },
    )
}

pub(crate) fn publish_transition(
    transition: &LocalVaultTransition,
    store: &SettingsStore,
    cx: &mut App,
) {
    if let Some(entity) = cx
        .try_global::<GlobalApplicationState>()
        .map(|a| a.0.clone())
    {
        publish_store(store, cx);
        entity.update(cx, |app, cx| {
            app.commit_local_vault_transition(transition.clone(), cx)
        });
    }
}

pub(crate) fn revoke(runtime: &TokioHandle, passphrase: ProtectedPassphrase) {
    if passphrase.begin_revocation() {
        runtime.spawn_blocking(move || passphrase.revoke());
    }
}
