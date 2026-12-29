use crate::ui::contracts::CatalogQueryPort;
use crate::ui::contracts::commands::{AppCommand, TabOpenRequest};
use crate::ui::contracts::navigation::PageEditorSidebarKind;
use crate::ui::contracts::overlay::{OverlayRevisionState, OverlaySnapshot};
use crate::ui::i18n;
#[cfg(test)]
use gpui_kit::Subscription;
#[cfg(test)]
use gpui_kit::div;
#[cfg(test)]
use gpui_kit::prelude::*;
use gpui_kit::{ClipboardItem, EventEmitter, FocusHandle};
use gpui_kit::{Context, Entity, Window};
use miaominal_core::known_host::KnownHostEntry;
#[cfg(test)]
use miaominal_core::profile::SessionProfile;
use miaominal_storage::known_hosts_store::KnownHostsStore;
use std::cell::{Cell, Ref, RefCell};
use std::rc::Rc;

#[path = "trusted_hosts/view/mod.rs"]
mod view;

#[derive(Debug, Clone)]
pub(in crate::ui) struct PendingKnownHostDeleteState {
    pub(in crate::ui) host: String,
    pub(in crate::ui) port: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::ui) enum TrustedHostFilter {
    #[default]
    All,
    Linked,
    Orphaned,
    DefaultPort,
    CustomPort,
    Duplicate,
}

pub(in crate::ui) struct TrustedHostsController {
    store: KnownHostsStore,
    on_removed: Rc<dyn Fn(&mut gpui_kit::App)>,
    catalog: CatalogQueryPort,
    known_hosts_entries: RefCell<Vec<KnownHostEntry>>,
    filter: TrustedHostFilter,
    view_mode: crate::ui::contracts::navigation::ProfileViewMode,
    selected: RefCell<Option<(String, u16, String)>>,
    details_focus: FocusHandle,
    deleting: Cell<bool>,
    pending_delete: RefCell<Option<PendingKnownHostDeleteState>>,
    overlay_revisions: RefCell<OverlayRevisionState>,
}

impl EventEmitter<AppCommand> for TrustedHostsController {}

impl TrustedHostsController {
    pub(in crate::ui) fn new(
        store: KnownHostsStore,
        entries: Vec<KnownHostEntry>,
        catalog: CatalogQueryPort,
        on_removed: impl Fn(&mut gpui_kit::App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            store,
            on_removed: Rc::new(on_removed),
            catalog,
            known_hosts_entries: RefCell::new(entries),
            filter: TrustedHostFilter::All,
            view_mode: crate::ui::contracts::navigation::ProfileViewMode::Grid,
            selected: RefCell::new(None),
            details_focus: cx.focus_handle(),
            deleting: Cell::new(false),
            pending_delete: RefCell::new(None),
            overlay_revisions: RefCell::default(),
        }
    }

    pub(in crate::ui) fn search_snapshot(&self) -> Vec<KnownHostEntry> {
        self.known_hosts_entries.borrow().clone()
    }

    pub(in crate::ui) fn focus_details(&self, window: &mut Window, cx: &mut gpui_kit::App) {
        window.focus(&self.details_focus, cx);
    }

    fn known_hosts_entries(&self) -> Ref<'_, Vec<KnownHostEntry>> {
        self.known_hosts_entries.borrow()
    }

    pub(in crate::ui) fn replace_known_hosts_entries(&self, entries: Vec<KnownHostEntry>) {
        *self.known_hosts_entries.borrow_mut() = entries;
    }

    pub(in crate::ui) fn refresh_known_hosts_with_feedback(&self, cx: &mut Context<Self>) {
        cx.emit(AppCommand::RefreshKnownHosts);
    }

    pub(in crate::ui) fn select_trusted_known_host(
        &self,
        host: String,
        port: u16,
        fingerprint: String,
        cx: &mut Context<Self>,
    ) {
        self.set_selected_known_host(Some((host, port, fingerprint)));
        cx.emit(AppCommand::SidebarEditorStateChanged(Some(
            PageEditorSidebarKind::KnownHosts,
        )));
        cx.notify();
    }

    pub(in crate::ui) fn close_trusted_known_host_sidebar(&self, cx: &mut Context<Self>) {
        if self.take_selected_known_host().is_some() {
            cx.emit(AppCommand::SidebarEditorStateChanged(None));
            cx.notify();
        }
    }

    pub(in crate::ui) fn copy_known_host_fingerprint(
        &self,
        fingerprint: String,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(ClipboardItem::new_string(fingerprint));
        cx.emit(AppCommand::Feedback(i18n::string(
            "trusted.messages.copied_fingerprint",
        )));
    }

    pub(in crate::ui) fn copy_known_host_address(
        &self,
        host: String,
        port: u16,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(ClipboardItem::new_string(format!("{host}:{port}")));
        cx.emit(AppCommand::Feedback(i18n::string(
            "trusted.messages.copied_address",
        )));
    }

    pub(in crate::ui) fn open_linked_profile_from_known_host(
        &self,
        profile_id: String,
        cx: &mut Context<Self>,
    ) {
        cx.emit(AppCommand::OpenTab(TabOpenRequest::ProfileEditor {
            profile_id,
            open_hosts_tab: false,
        }));
    }

    pub(in crate::ui) fn request_trusted_known_host_removal(
        &self,
        host: String,
        port: u16,
        cx: &mut Context<Self>,
    ) {
        if self.deleting.get() {
            return;
        }
        if !self
            .known_hosts_entries
            .borrow()
            .iter()
            .any(|entry| entry.host == host && entry.port == port)
        {
            let port_text = port.to_string();
            cx.emit(AppCommand::Feedback(i18n::string_args(
                "session.messages.no_host_key_entry",
                &[("host", &host), ("port", &port_text)],
            )));
            return;
        }

        self.set_pending_known_host_delete(Some(PendingKnownHostDeleteState { host, port }));
        cx.notify();
    }

    pub(in crate::ui) fn confirm_trusted_known_host_removal(&self, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_known_host_delete() else {
            return;
        };
        if self.deleting.replace(true) {
            return;
        }
        let store = self.store.clone();
        let on_removed = self.on_removed.clone();
        let remove = cx.background_executor().spawn(async move {
            let result = store.remove(&pending.host, pending.port);
            (pending, result)
        });
        cx.spawn(async move |this, cx| {
            let (pending, result) = remove.await;
            // The originating window may have closed while the write was in flight.
            if result.is_ok() {
                cx.update(|cx| on_removed(cx));
            }
            let _ = this.update(cx, |controller, cx| {
                controller.finish_known_host_removal(pending, result, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_known_host_removal(
        &self,
        pending: PendingKnownHostDeleteState,
        result: anyhow::Result<bool>,
        cx: &mut Context<Self>,
    ) {
        self.deleting.set(false);
        let snapshot = self.known_host_delete_overlay(cx.entity());
        let message = match result {
            Ok(removed) => {
                self.take_pending_known_host_delete();
                if let Some(snapshot) = snapshot {
                    cx.emit(AppCommand::OverlayDismissed(snapshot));
                }
                if self
                    .selected_known_host()
                    .as_ref()
                    .is_some_and(|(host, port, _)| host == &pending.host && *port == pending.port)
                {
                    self.set_selected_known_host(None);
                    cx.emit(AppCommand::SidebarEditorStateChanged(None));
                }
                // Apply only the deletion locally. The application reloads the shared
                // list once for all windows, including concurrent additions.
                self.known_hosts_entries
                    .borrow_mut()
                    .retain(|entry| entry.host != pending.host || entry.port != pending.port);
                let port = pending.port.to_string();
                i18n::string_args(
                    if removed {
                        "session.messages.removed_host_key"
                    } else {
                        "session.messages.no_host_key_entry"
                    },
                    &[("host", &pending.host), ("port", &port)],
                )
            }
            Err(error) => i18n::string_args(
                "session.messages.remove_host_key_failed",
                &[("error", &error.to_string())],
            ),
        };
        cx.emit(AppCommand::Feedback(message));
        cx.notify();
    }

    pub(in crate::ui) fn cancel_trusted_known_host_removal(&self, cx: &mut Context<Self>) {
        if self.deleting.get() {
            return;
        }
        let snapshot = self.known_host_delete_overlay(cx.entity());
        if self.take_pending_known_host_delete().is_some()
            && let Some(snapshot) = snapshot
        {
            cx.emit(AppCommand::OverlayDismissed(snapshot));
        }
    }

    pub(in crate::ui) fn selected_known_host(&self) -> Option<(String, u16, String)> {
        self.selected.borrow().clone()
    }

    pub(in crate::ui) fn set_selected_known_host(&self, selected: Option<(String, u16, String)>) {
        *self.selected.borrow_mut() = selected;
    }

    pub(in crate::ui) fn take_selected_known_host(&self) -> Option<(String, u16, String)> {
        self.selected.take()
    }

    pub(in crate::ui) fn pending_known_host_delete(&self) -> Option<PendingKnownHostDeleteState> {
        self.pending_delete.borrow().clone()
    }

    pub(in crate::ui) fn set_pending_known_host_delete(
        &self,
        pending: Option<PendingKnownHostDeleteState>,
    ) {
        self.overlay_revisions
            .borrow_mut()
            .begin("known-host-delete");
        *self.pending_delete.borrow_mut() = pending;
    }

    pub(in crate::ui) fn take_pending_known_host_delete(
        &self,
    ) -> Option<PendingKnownHostDeleteState> {
        self.pending_delete.take()
    }

    pub(in crate::ui) fn set_trusted_host_filter(
        &mut self,
        filter: TrustedHostFilter,
        cx: &mut Context<Self>,
    ) {
        self.filter = filter;
        cx.notify();
    }
}

impl TrustedHostsController {
    pub(in crate::ui) fn current_overlay(
        &self,
        controller: Entity<Self>,
    ) -> Option<OverlaySnapshot> {
        self.known_host_delete_overlay(controller)
    }

    fn known_host_delete_overlay(&self, controller: Entity<Self>) -> Option<OverlaySnapshot> {
        let prompt = self.pending_known_host_delete()?;
        let revision = self.overlay_revisions.borrow().current("known-host-delete");
        let render_controller = controller.clone();
        let dismiss_controller = controller.clone();
        Some(
            OverlaySnapshot::new(
                format!("trusted-hosts:delete:{}:{}", prompt.host, prompt.port),
                revision,
                move |progress, _, cx| {
                    Self::render_trusted_known_host_delete_prompt(
                        render_controller.clone(),
                        &prompt,
                        render_controller.read(cx).deleting.get(),
                        revision,
                        progress,
                    )
                },
                move |_, cx| {
                    dismiss_controller.update(cx, |this, cx| {
                        if this.overlay_revisions.borrow().current("known-host-delete") == revision
                        {
                            this.cancel_trusted_known_host_removal(cx);
                        }
                    });
                },
            )
            .with_submit(move |_, cx| {
                controller.update(cx, |this, cx| {
                    if this.overlay_revisions.borrow().current("known-host-delete") == revision {
                        this.confirm_trusted_known_host_removal(cx);
                    }
                });
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::contracts::CatalogReader;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        Bounds, Render, TestAppContext, TestSupportExt as _, WindowBounds, WindowOptions, px, size,
    };

    struct EmptyCatalog;
    impl CatalogReader for EmptyCatalog {
        fn profiles(&self) -> Vec<SessionProfile> {
            vec![]
        }
        fn profile(&self, _: &str) -> Option<SessionProfile> {
            None
        }
        fn proxies(&self) -> Vec<miaominal_core::proxy::ProxyProfile> {
            vec![]
        }
    }

    struct Harness {
        controller: Entity<TrustedHostsController>,
        refresh_requests: usize,
        _subscription: Subscription,
    }
    impl Render for Harness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    struct EmptyPageGeometryHarness {
        controller: Entity<TrustedHostsController>,
    }

    impl Render for EmptyPageGeometryHarness {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("trusted-page-viewport")
                .test_support()
                .size_full()
                .overflow_hidden()
                .child(
                    self.controller.read(cx).render_trusted_page(
                        self.controller.clone(),
                        crate::ui::components::CatalogLayout::new(
                            window.viewport_size().width.as_f32(),
                            0.0,
                            0.0,
                        )
                        .with_viewport_height(window.viewport_size().height.as_f32()),
                        cx,
                    ),
                )
        }
    }

    fn assert_trusted_empty_page_geometry(
        cx: &mut TestAppContext,
        entries: Vec<KnownHostEntry>,
        filter: TrustedHostFilter,
        region_id: &'static str,
        short_height: f32,
    ) {
        cx.update(gpui_kit::init);
        let directory = tempfile::tempdir().unwrap();
        let store = KnownHostsStore::with_path(directory.path().join("known_hosts"));
        let (handle, _view) = crate::ui::windowing::open_test_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(900.0), px(720.0)),
                ))),
                ..Default::default()
            },
            cx,
            move |_, cx| {
                cx.new(|cx| EmptyPageGeometryHarness {
                    controller: cx.new(|cx| {
                        let mut controller = TrustedHostsController::new(
                            store,
                            entries,
                            CatalogQueryPort::new(Rc::new(EmptyCatalog)),
                            |_| {},
                            cx,
                        );
                        controller.set_trusted_host_filter(filter, cx);
                        controller
                    }),
                })
            },
        );

        for scale in [1.0, 2.0] {
            cx.simulate_window_scale_factor_change(handle, scale);
            for height in [720.0, short_height, 720.0] {
                cx.simulate_window_resize(handle, size(px(900.0), px(height)));
                cx.update_window(handle, |_, window, cx| {
                    window.render_frame(cx);
                    let viewport = window.find("trusted-page-viewport").bounds();
                    let region = window.find(region_id);
                    let content = window.find("empty-state-content");
                    let region_bounds = region.bounds();
                    let content_bounds = content.bounds();
                    let actual = content_bounds.center();
                    let expected = region_bounds.center();
                    let tolerance = px(1.0 / window.scale_factor());

                    assert!(region.visible() && content.visible());
                    assert!(region_bounds.size.height > px(0.0));
                    assert!(content_bounds.size.height > px(0.0));
                    assert!(
                        (actual.x - expected.x).as_f32().abs() <= tolerance.as_f32()
                            && (actual.y - expected.y).as_f32().abs() <= tolerance.as_f32(),
                        "trusted-hosts empty content must center in its actual region: \
                         content={content_bounds:?}, region={region_bounds:?}"
                    );
                    assert!(
                        region_bounds.left() >= viewport.left() - tolerance
                            && region_bounds.right() <= viewport.right() + tolerance
                            && region_bounds.top() >= viewport.top() - tolerance
                            && region_bounds.bottom() <= viewport.bottom() + tolerance,
                        "the empty region must remain within the page viewport"
                    );
                    assert!(
                        content_bounds.left() >= region_bounds.left() - tolerance
                            && content_bounds.right() <= region_bounds.right() + tolerance
                            && content_bounds.top() >= region_bounds.top() - tolerance
                            && content_bounds.bottom() <= region_bounds.bottom() + tolerance,
                        "the complete empty-state group must fit without clipping"
                    );
                    if region_id == "trusted-hosts-results" {
                        assert_eq!(
                            window.try_find("empty-state-dots").is_some(),
                            height == 720.0
                        );
                        assert!(window.find("trusted-clear-filter").visible());
                        assert!(
                            region_bounds.top() > viewport.top(),
                            "statistics and filters must keep their space above the empty results"
                        );
                    }
                    if height == short_height {
                        assert!(
                            region_bounds.size.height < px(420.0),
                            "the short region must exercise the former fixed minimum"
                        );
                    }
                })
                .expect("measure trusted-hosts empty-page geometry");
            }
        }
    }

    #[gpui_kit::test]
    fn empty_trusted_hosts_page_stays_centered_when_window_shrinks(cx: &mut TestAppContext) {
        assert_trusted_empty_page_geometry(
            cx,
            Vec::new(),
            TrustedHostFilter::All,
            "trusted-page-viewport",
            360.0,
        );
    }

    #[gpui_kit::test]
    fn trusted_hosts_no_filter_matches_center_in_remaining_results_region(cx: &mut TestAppContext) {
        assert_trusted_empty_page_geometry(
            cx,
            vec![KnownHostEntry {
                host: "example.test".into(),
                port: 22,
                algorithm: "ssh-ed25519".into(),
                fingerprint: "SHA256:empty-results-geometry".into(),
            }],
            TrustedHostFilter::Linked,
            "trusted-hosts-results",
            440.0,
        );
    }

    #[gpui_kit::test]
    fn confirmed_removal_refreshes_shared_hosts_after_window_controller_drops(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("known_hosts");
        std::fs::write(&path, "example.test ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n").unwrap();
        let store = KnownHostsStore::with_path(path);
        let refreshed = Rc::new(Cell::new(false));
        let observed = refreshed.clone();
        cx.update(|cx| {
            let controller = cx.new(|cx| {
                TrustedHostsController::new(
                    store.clone(),
                    store.list().unwrap(),
                    CatalogQueryPort::new(Rc::new(EmptyCatalog)),
                    move |_| observed.set(true),
                    cx,
                )
            });
            controller.update(cx, |controller, cx| {
                controller.request_trusted_known_host_removal("example.test".into(), 22, cx);
                controller.confirm_trusted_known_host_removal(cx);
            });
        });
        cx.run_until_parked();
        assert!(refreshed.get());
        assert!(store.list().unwrap().is_empty());
    }

    #[gpui_kit::test]
    fn deletion_failure_retains_target_and_snapshot_adoption_does_not_publish(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let path = std::env::temp_dir().join(format!(
            "miaominal-trusted-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, "example.test ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\nother.test ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n").unwrap();
        let store = KnownHostsStore::with_path(path.clone());
        let entries = store.list().unwrap();
        assert_eq!(entries.len(), 2);
        let removals = Rc::new(Cell::new(0));
        let observed = removals.clone();
        let (view, cx) = cx.add_window_view(|_, cx| {
            let controller = cx.new(|cx| {
                TrustedHostsController::new(
                    KnownHostsStore::with_path(std::env::temp_dir()),
                    entries.clone(),
                    CatalogQueryPort::new(Rc::new(EmptyCatalog)),
                    move |_| observed.set(observed.get() + 1),
                    cx,
                )
            });
            let subscription = cx.subscribe(
                &controller,
                |this: &mut Harness, _, event: &AppCommand, _| {
                    if let AppCommand::RefreshKnownHosts = event {
                        this.refresh_requests += 1;
                    }
                },
            );
            Harness {
                controller,
                refresh_requests: 0,
                _subscription: subscription,
            }
        });
        let controller = view.read_with(cx, |view, _| view.controller.clone());
        cx.update(|_, cx| {
            controller.update(cx, |controller, cx| {
                controller.select_trusted_known_host(
                    entries[0].host.clone(),
                    entries[0].port,
                    entries[0].fingerprint.clone(),
                    cx,
                );
                controller.request_trusted_known_host_removal(
                    entries[0].host.clone(),
                    entries[0].port,
                    cx,
                );
                controller.confirm_trusted_known_host_removal(cx);
                assert!(controller.deleting.get());
            });
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            controller.update(cx, |controller, cx| {
                assert!(!controller.deleting.get());
                assert!(controller.pending_known_host_delete().is_some());
                assert!(controller.selected_known_host().is_some());
                assert_eq!(*controller.known_hosts_entries.borrow(), entries);
                controller.refresh_known_hosts_with_feedback(cx);
                assert_eq!(*controller.known_hosts_entries.borrow(), entries);
                let mut reordered = entries.clone();
                reordered.reverse();
                controller.replace_known_hosts_entries(reordered);
                cx.notify();
            })
        });
        assert_eq!(removals.get(), 0);
        assert_eq!(view.read_with(cx, |view, _| view.refresh_requests), 1);
        cx.update(|_, cx| {
            controller.update(cx, |controller, cx| {
                controller.store = store.clone();
                controller.confirm_trusted_known_host_removal(cx);
                controller.confirm_trusted_known_host_removal(cx);
                controller.cancel_trusted_known_host_removal(cx);
                assert!(controller.pending_known_host_delete().is_some());
                assert_eq!(controller.known_hosts_entries.borrow().len(), 2);
            });
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            controller.update(cx, |controller, _| {
                assert!(!controller.deleting.get());
                assert!(controller.pending_known_host_delete().is_none());
                assert!(controller.selected_known_host().is_none());
                assert_eq!(
                    controller.known_hosts_entries.borrow().as_slice(),
                    &entries[1..]
                );
            })
        });
        assert_eq!(removals.get(), 1);
        assert_eq!(store.list().unwrap(), entries[1..]);
        cx.update(|_, cx| {
            controller.update(cx, |controller, cx| {
                controller.replace_known_hosts_entries(entries[1..].to_vec());
                controller.refresh_known_hosts_with_feedback(cx);
                cx.notify();
            })
        });
        assert_eq!(view.read_with(cx, |view, _| view.refresh_requests), 2);
        assert_eq!(removals.get(), 1);
        std::fs::remove_file(path).unwrap();
    }
}
