use super::*;
use gpui_kit::TestAppContext;
use std::time::Duration;

#[gpui_kit::test]
fn blocked_writer_does_not_block_ui_and_publication_is_ordered(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let q = PersistenceCoordinator::new(rt.handle().clone());
    let events = Rc::new(RefCell::new(Vec::new()));
    let (tx, rx) = std::sync::mpsc::channel();
    cx.update(|cx| {
        let seen = events.clone();
        q.submit(
            cx,
            false,
            move || {
                rx.recv_timeout(Duration::from_secs(5))?;
                Ok(1)
            },
            move |r, _| {
                seen.borrow_mut().push(r?);
                Ok(())
            },
        );
        let seen = events.clone();
        q.submit(
            cx,
            true,
            || Ok(2),
            move |r, _| {
                assert!(r.is_err());
                seen.borrow_mut().push(2);
                r
            },
        );
        q.invalidate_credentials();
    });
    cx.run_until_parked();
    cx.update(|_| events.borrow_mut().push(0));
    assert_eq!(*events.borrow(), [0]);
    tx.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while q.busy() {
        cx.run_until_parked();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(*events.borrow(), [0, 1, 2]);
    assert_eq!(q.errors(), 1);
}

fn drain(cx: &mut TestAppContext, queue: &PersistenceCoordinator) {
    let deadline = Instant::now() + Duration::from_secs(45);
    while queue.busy() {
        cx.run_until_parked();
        assert!(Instant::now() < deadline, "persistence queue stalled");
        std::thread::sleep(Duration::from_millis(1));
    }
    cx.run_until_parked();
}

#[gpui_kit::test]
fn slow_disk_and_credentials_leave_the_ui_executor_runnable(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let queue = PersistenceCoordinator::new(rt.handle().clone());
    let main = std::thread::current().id();
    for delay in [500, 2000] {
        let (started, entered) = std::sync::mpsc::channel();
        let (tick, processed) = std::sync::mpsc::channel();
        let response = cx.update(|cx| {
            queue.submit(
                cx,
                true,
                move || {
                    assert_ne!(std::thread::current().id(), main);
                    started.send(())?;
                    std::thread::sleep(Duration::from_millis(delay));
                    // The foreground action must have run *before* the simulated I/O ends.
                    processed.try_recv()?;
                    Ok(())
                },
                move |r, _| {
                    assert_eq!(std::thread::current().id(), main);
                    r
                },
            )
        });
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                tick.send(()).unwrap();
            })
            .detach()
        });
        drain(cx, &queue);
        response.immediate_for_test().unwrap();
    }
}

#[gpui_kit::test]
fn writes_wait_for_both_locks_and_drain_before_closing(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let queue = PersistenceCoordinator::new(rt.handle().clone());
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::load_with_path(dir.path().join("settings.toml")).unwrap();
    let lock = std::fs::File::create(dir.path().join("settings.toml.lock")).unwrap();
    lock.lock().unwrap();
    let gate = miaominal_secrets::lock_sync_data();
    for size in [18., 19.] {
        let mut store = store.clone();
        cx.update(|cx| {
            queue.submit(
                cx,
                false,
                move || store.update_unpublished(|s| s.interface_font_size = size),
                |r, _| r,
            );
        });
    }
    queue.set_closing(true);
    let rejected = cx.update(|cx| queue.submit(cx, false, || Ok(()), |r, _| r));
    assert!(rejected.immediate_for_test().is_err());
    cx.run_until_parked();
    assert!(queue.busy());
    drop(gate);
    cx.run_until_parked();
    assert!(queue.busy());
    drop(lock);
    drain(cx, &queue);
    assert_eq!(queue.errors(), 0);
    assert_eq!(store.read_current().unwrap().interface_font_size, 19.);
}

#[gpui_kit::test]
fn reset_invalidates_follow_up_work_and_worker_errors_are_recoverable(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let queue = PersistenceCoordinator::new(rt.handle().clone());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stale");
    let stale_path = path.clone();
    let old = queue.clone();
    let (stale, failed, barrier) = cx.update(|cx| {
        queue.submit(
            cx,
            false,
            || Ok(()),
            move |r, _| {
                old.invalidate_data();
                r
            },
        );
        let stale = queue.follow_up(
            cx,
            false,
            move || Ok(std::fs::write(stale_path, [])?),
            |r, _| r,
        );
        let failed = queue.submit(
            cx,
            false,
            || Err::<(), _>(anyhow!("injected I/O failure")),
            |r, _| r,
        );
        (stale, failed, queue.barrier(cx))
    });
    drain(cx, &queue);
    assert!(stale.immediate_for_test().is_err());
    assert!(!path.exists());
    assert!(failed.immediate_for_test().is_err());
    assert!(barrier.immediate_for_test().is_err());
    let retry = cx.update(|cx| queue.barrier(cx));
    drain(cx, &queue);
    retry.immediate_for_test().unwrap();
}

#[gpui_kit::test]
fn first_preview_persists_and_keeps_later_edits(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = SettingsStore::load_with_path(dir.path().join("settings.toml")).unwrap();
    cx.update(|cx| {
        for color in ["#a75b23", "#24785d"] {
            assert!(preferences::change(&mut store, cx, |s| s.seed_color = color.into()));
        }
        assert!(preferences::change(&mut store, cx, |s| s
            .terminal_font_size =
            19.));
        assert!(!preferences::change(&mut store, cx, |s| s
            .terminal_font_size =
            19.));
    });
    cx.run_until_parked();
    let persisted = store.read_current().unwrap();
    assert_eq!(persisted.seed_color, "#24785d");
    assert_eq!(persisted.terminal_font_size, 19.);
}

/// Run with MIAOMINAL_PERSISTENCE_BENCH=1 cargo test --release -p miaominal-ui
/// --lib persistence_latency -- --nocapture. Isolated files, no user credentials.
#[gpui_kit::test]
fn persistence_latency(cx: &mut TestAppContext) {
    if std::env::var_os("MIAOMINAL_PERSISTENCE_BENCH").is_none() {
        return;
    }
    use miaominal_storage::config_store::store::SessionStore;
    fn p95(mut samples: Vec<Duration>) -> Duration {
        samples.sort();
        samples[(samples.len() * 95).div_ceil(100) - 1]
    }
    cx.executor().allow_parking();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let queue = PersistenceCoordinator::new(rt.handle().clone());
    for count in [1, 100, 500, 1000] {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::with_path(dir.path().join("sessions.toml"));
        let prefs = SettingsStore::load_with_path(dir.path().join("settings.toml")).unwrap();
        let mut profiles = Vec::new();
        for i in 0..count {
            let mut host = SessionProfile::blank(format!("test-{i}"), 1);
            host.host = "example.invalid".into();
            host.ensure_auth_method();
            profiles.push(host);
        }
        store.save(&profiles).unwrap();
        let catalog = Rc::new(ConnectionCatalog::new(profiles, vec![]));
        for mode in ["normal", "slow", "lock"] {
            let mut settings = Vec::new();
            let mut profile = Vec::new();
            let publication = Rc::new(RefCell::new(Vec::new()));
            let gate = (mode == "lock").then(miaominal_secrets::lock_sync_data);
            if mode == "slow" {
                cx.update(|cx| {
                    queue.submit(
                        cx,
                        false,
                        || {
                            std::thread::sleep(Duration::from_millis(500));
                            Ok(())
                        },
                        |r, _| r,
                    );
                });
            }
            for i in 0..20 {
                cx.update(|cx| {
                    let start = Instant::now();
                    let mut writer = prefs.clone();
                    let mut preview = writer.clone();
                    let size = 18. + (i % 2) as f32;
                    preview.preview(|s| s.interface_font_size = size);
                    miaominal_settings::install(preview.settings().clone());
                    queue.submit(
                        cx,
                        false,
                        move || writer.update_unpublished(|s| s.interface_font_size = size),
                        |r, _| r,
                    );
                    settings.push(start.elapsed());
                    let start = Instant::now();
                    let reader = store.clone();
                    let catalog = catalog.clone();
                    let samples = publication.clone();
                    let change = ProfileMutation::Favorite(i % 2 == 0);
                    let mut preview = catalog.profiles();
                    change.apply("test-0", &mut preview).unwrap();
                    queue.submit(
                        cx,
                        false,
                        move || {
                            let _guard = miaominal_secrets::lock_sync_data();
                            let mut next = reader.load(&SecretStore::new_locked_vault())?;
                            change.apply("test-0", &mut next)?;
                            reader.save(&next)?;
                            Ok(next)
                        },
                        move |r, _| {
                            let start = Instant::now();
                            let next = r?;
                            assert_eq!(
                                Refresh::between(catalog.profiles(), &next),
                                Refresh::default()
                            );
                            catalog.set_profiles(next);
                            std::hint::black_box(catalog.profiles());
                            samples.borrow_mut().push(start.elapsed());
                            Ok(())
                        },
                    );
                    drop(preview);
                    profile.push(start.elapsed());
                });
                if mode == "normal" {
                    drain(cx, &queue);
                }
            }
            drop(gate);
            drain(cx, &queue);
            assert_eq!(queue.errors(), 0);
            assert_eq!(publication.borrow().len(), 20);
            println!(
                "profiles={count} mode={mode} p95 settings={:?} favorite={:?} publication={:?}",
                p95(settings),
                p95(profile),
                p95(publication.take())
            );
        }
    }
}

#[test]
fn abandoned_reads_hold_their_slots_and_queued_reads_check_revocation() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let queue = PersistenceCoordinator::new(rt.handle().clone());
    let (started, entered) = std::sync::mpsc::channel();
    let mut release = Vec::new();
    for _ in 0..4 {
        let (tx, rx) = std::sync::mpsc::channel();
        release.push(tx);
        let started = started.clone();
        let request = queue.read(move || {
            started.send(())?;
            rx.recv_timeout(Duration::from_secs(10))?;
            Ok(())
        });
        // Poll once and drop the receiver as if its window closed.
        assert!(request.0.now_or_never().is_none());
    }
    for _ in 0..4 {
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
    }
    assert_eq!(queue.0.reads.available_permits(), 0);
    let mut next = queue.read(move || {
        started.send(())?;
        Ok(())
    });
    assert!(next.0.as_mut().now_or_never().is_none());
    queue.invalidate_credentials();
    for tx in release {
        tx.send(()).unwrap();
    }
    assert!(rt.block_on(next.result()).is_err());
    assert!(entered.try_recv().is_err());
}

#[gpui_kit::test]
fn revocation_between_dispatch_and_blocking_worker_start_cancels_write(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .max_blocking_threads(1)
        .build()
        .unwrap();
    let queue = PersistenceCoordinator::new(rt.handle().clone());
    let (tx, rx) = std::sync::mpsc::channel();
    let busy = rt.spawn_blocking(move || rx.recv_timeout(Duration::from_secs(10)));
    let (wrote, writes) = std::sync::mpsc::channel();
    let result = cx.update(|cx| queue.submit(cx, true, move || Ok(wrote.send(())?), |r, _| r));
    queue.invalidate_credentials();
    tx.send(()).unwrap();
    rt.block_on(busy).unwrap().unwrap();
    drain(cx, &queue);
    assert!(result.immediate_for_test().is_err());
    assert!(writes.try_recv().is_err());
}
