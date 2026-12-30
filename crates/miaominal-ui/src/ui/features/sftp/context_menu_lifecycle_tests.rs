//! Controller-backed pointer coverage; the production remote panel supplies every menu/input.
use super::*;
use crate::ui::contracts::catalog::CatalogReader;
use crate::ui::contracts::session::SessionQuerySource;
use gpui_kit::component::Root;
use gpui_kit::test::{ClickOptions, TestEventExt, TestQueryExt, TestWindowExt};
use gpui_kit::{TestAppContext, VisualTestContext, point};
use miaominal_core::proxy::ProxyProfile;
use miaominal_secrets::SecretStore;
use miaominal_storage::known_hosts_store::KnownHostsStore;
use std::rc::Rc;

const TAB: TabId = TabId::new(1);
const TARGET: &str = "/files/bravo.txt";

struct Sources(SessionProfile);

impl CatalogReader for Sources {
    fn profiles(&self) -> Vec<SessionProfile> {
        vec![self.0.clone()]
    }

    fn profile(&self, id: &str) -> Option<SessionProfile> {
        (id == self.0.id).then(|| self.0.clone())
    }

    fn proxies(&self) -> Vec<ProxyProfile> {
        Vec::new()
    }
}

impl SessionQuerySource for Sources {
    fn active_profile_id(&self) -> Option<String> {
        Some(self.0.id.clone())
    }

    fn resolved_profile_for_session(
        &self,
        tab_id: TabId,
        _: &CatalogQueryPort,
    ) -> Option<SessionProfile> {
        (tab_id == TAB).then(|| self.0.clone())
    }
}

struct SftpPanelHarness {
    split: bool,
    controller: Entity<SftpController>,
    _subscription: Subscription,
}

impl Render for SftpPanelHarness {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.split {
            return self.controller.update(cx, |owner, cx| {
                owner.render_sftp_page_content(
                    cx.entity(),
                    TAB,
                    &[TAB],
                    Some(TAB),
                    SidebarSection::Hosts,
                    window,
                    cx,
                )
            });
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                self.controller
                    .read(cx)
                    .render_remote_browser_panel(self.controller.clone(), TAB)
                    .expect("fixture remote SFTP tab"),
            )
            .into_any_element()
    }
}

struct Fixture<'a> {
    controller: Entity<SftpController>,
    cx: &'a mut VisualTestContext,
    // No connection is started, and no real credentials or known-hosts file is touched.
    _runtime: tokio::runtime::Runtime,
    _directory: tempfile::TempDir,
}

fn fixture(cx: &mut TestAppContext) -> Fixture<'_> {
    panel_fixture(cx, false)
}

fn panel_fixture(cx: &mut TestAppContext, split: bool) -> Fixture<'_> {
    cx.update(gpui_kit::init);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let service = SftpService::new(
        runtime.handle().clone(),
        SecretStore::new_locked_vault(),
        KnownHostsStore::with_path(directory.path().join("known_hosts")),
    );
    let captured = Rc::new(RefCell::new(None));
    let output = captured.clone();
    let (_, cx) = cx.add_window_view(move |window, cx| {
        let profile = SessionProfile::blank("sftp-menu-lifecycle", 1);
        let sources = Rc::new(Sources(profile.clone()));
        let controller = cx.new(|cx| {
            SftpController::new(
                SftpControllerArgs {
                    service,
                    local_hidden_columns: vec![4, 5],
                    remote_hidden_columns: vec![4, 5],
                },
                CatalogQueryPort::new(sources.clone()),
                SessionQueryPort::new(sources),
                window,
                cx,
            )
        });
        controller.update(cx, |owner, cx| {
            let mut tab = SftpTabState::new(&profile);
            tab.connected = true;
            tab.loading_remote = false;
            tab.remote_path = "/files".into();
            tab.remote_entries = ["alpha.txt", "bravo.txt"]
                .map(|filename| SftpEntry {
                    filename: filename.into(),
                    path: format!("/files/{filename}"),
                    kind: miaominal_sftp::SftpEntryKind::File,
                    size: Some(1),
                    modified: None,
                    attributes: None,
                    owner: None,
                })
                .to_vec();
            tab.selected_remote_path = Some("/files/alpha.txt".into());
            tab.selected_remote_paths = vec!["/files/alpha.txt".into()];
            owner.tabs.borrow_mut().insert(TAB, tab);
            owner.sync_tables_for_tab(TAB, cx);
            owner.sync_path_inputs_for_tab(TAB, window, cx);
        });
        output.replace(Some(controller.clone()));
        let view = cx.new(|cx| SftpPanelHarness {
            split,
            _subscription: cx.observe(&controller, |_, _, cx| cx.notify()),
            controller,
        });
        Root::new(view, window, cx)
    });
    let controller = captured.borrow().as_ref().unwrap().clone();
    cx.run_until_parked();
    Fixture {
        controller,
        cx,
        _runtime: runtime,
        _directory: directory,
    }
}

fn check_failed_opening(cx: &mut TestAppContext, split: bool) {
    const ERROR: &str = "failed to connect to [::1]:22: Connection refused";
    let Fixture {
        controller,
        cx,
        _runtime,
        _directory,
    } = panel_fixture(cx, split);
    controller.update(cx, |owner, cx| {
        cx.set_reduce_motion(split);
        // A retry must fail locally before it can open a network connection.
        let mut profile = owner.session_profiles().remove(0);
        profile.entry_proxy_id = Some("missing-proxy".into());
        owner.catalog_query = CatalogQueryPort::new(Rc::new(Sources(profile.clone())));
        let mut tab = SftpTabState::new(&profile);
        tab.opening = Some(SftpOpening::new(&profile, false, false));
        *owner.tab_mut(TAB).unwrap() = tab;
        assert!(owner.needs_workspace_entry(TAB));
        owner.handle_event(
            TAB,
            SftpEvent::Error {
                context: "sftp".into(),
                path: None,
                message: ERROR.into(),
            },
            cx,
        );
        let end = owner
            .tab(TAB)
            .unwrap()
            .opening
            .as_ref()
            .unwrap()
            .finished
            .unwrap();
        owner.handle_event(TAB, SftpEvent::Closed, cx);
        assert!(owner.needs_workspace_entry(TAB));
        assert!(!owner.opening_interrupted(TAB));
        assert!(owner.can_retry(TAB));
        assert!(owner.can_reuse_for_profile(TAB, &profile.id));
        let mut tab = owner.tab_mut(TAB).unwrap();
        assert!(!tab.loading_remote && tab.commands.is_none());
        assert_eq!(tab.opening.as_ref().unwrap().finished, Some(end));
        assert_eq!(
            tab.last_status,
            i18n::string("session.workspace.connection_failed")
        );
        if !split {
            // Returning to a panel after the entire success animation would have elapsed.
            let opening = tab.opening.as_mut().unwrap();
            opening.started -= Duration::from_secs(5);
            opening.finished = Some(end - Duration::from_secs(5));
        }
    });
    cx.update(|window, cx| {
        window.render_frame(cx);
        if split {
            assert!(!controller.read(cx).needs_workspace_entry(TAB));
        }
        window.click("sftp-copy-error-1", cx);
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some(ERROR)
        );
        window.click("sftp-retry-1", cx);
        let owner = controller.read(cx);
        let tab = owner.tab(TAB).unwrap();
        let opening = tab.opening.as_ref().unwrap();
        assert!(opening.retry);
        assert!(opening.failure.is_none() && opening.finished.is_none());
        assert!(tab.loading_remote && tab.commands.is_some());
    });
}

#[gpui_kit::test]
fn first_listing_before_first_frame_still_enters_the_workspace_once(cx: &mut TestAppContext) {
    let Fixture {
        controller,
        cx,
        _runtime,
        _directory,
    } = panel_fixture(cx, true);
    controller.update(cx, |owner, cx| {
        cx.set_reduce_motion(false);
        let profile = owner.session_profiles().remove(0);
        let mut tab = SftpTabState::new(&profile);
        tab.opening = Some(SftpOpening::new(&profile, false, false));
        *owner.tab_mut(TAB).unwrap() = tab;
        owner.handle_event(
            TAB,
            SftpEvent::DirectoryListing {
                request_id: None,
                path: "/files".into(),
                entries: vec![],
            },
            cx,
        );
        assert!(owner.needs_workspace_entry(TAB));
    });
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.find(("connection-opening", TAB.raw()));
        assert!(!controller.read(cx).needs_workspace_entry(TAB));
        cx.set_reduce_motion(true);
        window.render_frame(cx);
        assert!(window.try_find(("connection-opening", TAB.raw())).is_none());
    });
}

#[gpui_kit::test]
fn failed_sftp_opening_keeps_workspace_error_and_retry(cx: &mut TestAppContext) {
    check_failed_opening(cx, true);
}

#[gpui_kit::test]
fn failed_sftp_opening_keeps_panel_error_and_retry(cx: &mut TestAppContext) {
    check_failed_opening(cx, false);
}

#[gpui_kit::test]
fn sftp_opening_failure_is_limited_to_the_first_listing(cx: &mut TestAppContext) {
    let Fixture {
        controller,
        cx,
        _runtime,
        _directory,
    } = fixture(cx);
    controller.update(cx, |owner, cx| {
        let profile = owner.session_profiles().remove(0);
        let mut tab = SftpTabState::new(&profile);
        tab.opening = Some(SftpOpening::new(&profile, false, false));
        *owner.tab_mut(TAB).unwrap() = tab;
        let denied = || SftpEvent::Error {
            context: "list_directory".into(),
            path: Some(".".into()),
            message: "Permission denied".into(),
        };
        owner.handle_event(TAB, denied(), cx);
        assert!(owner.can_retry(TAB));
        owner.handle_event(
            TAB,
            SftpEvent::DirectoryListing {
                request_id: None,
                path: "/files".into(),
                entries: vec![],
            },
            cx,
        );
        assert!(!owner.can_retry(TAB));
        owner.handle_event(TAB, denied(), cx);
        owner.handle_event(TAB, SftpEvent::Closed, cx);
        assert!(owner.tab(TAB).unwrap().opening.is_none());
    });
}

fn check_interruption(cx: &mut TestAppContext, split: bool) {
    let Fixture {
        controller,
        cx,
        _runtime,
        _directory,
    } = panel_fixture(cx, split);
    controller.update(cx, |owner, cx| {
        // Queuing transfers opens the progress panel. Finish its layout before
        // pointer hit testing so the error actions stay under the cursor.
        cx.set_reduce_motion(true);
        let mut profile = owner.session_profiles().remove(0);
        profile.entry_proxy_id = Some("missing-proxy".into());
        owner.catalog_query = CatalogQueryPort::new(Rc::new(Sources(profile.clone())));
        for id in 1..=3 {
            owner.handle_event(
                TAB,
                SftpEvent::TransferQueued {
                    transfer_id: TransferId(id),
                    direction: TransferDirection::Upload,
                    source: "local".into(),
                    destination: "/files/remote".into(),
                },
                cx,
            );
        }
        {
            let mut tab = owner.tab_mut(TAB).unwrap();
            tab.transfers[0].status = SftpTransferStatus::Done;
            tab.transfers[1].status = SftpTransferStatus::Paused;
            tab.remote_directory_request_id = Some(SftpDirectoryRequestId(7));
            tab.requested_remote_path = Some("/pending".into());
            tab.loading_remote = true;
        }
        if split {
            owner.handle_event(
                TAB,
                SftpEvent::Error {
                    context: "sftp".into(),
                    path: None,
                    message: "Connection reset".into(),
                },
                cx,
            );
        }
        owner.handle_event(TAB, SftpEvent::Closed, cx);
        assert!(owner.can_reuse_for_profile(TAB, &profile.id));
        assert!(owner.can_retry(TAB));
        let tab = owner.tab(TAB).unwrap();
        assert!(tab.opening.is_none() && !tab.connected && !tab.loading_remote);
        assert!(tab.remote_directory_request_id.is_none() && tab.requested_remote_path.is_none());
        assert!(tab.remote_entries.is_empty() && tab.selected_remote_paths.is_empty());
        assert_eq!(tab.remote_path, "/files");
        assert!(matches!(tab.transfers[0].status, SftpTransferStatus::Done));
        assert!(
            tab.transfers[1..]
                .iter()
                .all(|row| matches!(row.status, SftpTransferStatus::Failed(_)))
        );
    });
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.click("sftp-copy-error-1", cx);
        let expected = if split {
            "Connection reset".to_string()
        } else {
            i18n::string("sftp.messages.session_closed")
        };
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some(expected)
        );
        window.click("sftp-retry-1", cx);
        let owner = controller.read(cx);
        let tab = owner.tab(TAB).unwrap();
        assert!(tab.interruption.is_none());
        assert!(tab.opening.as_ref().unwrap().reconnecting);
        assert_eq!(tab.transfers.len(), 3);
        assert!(!owner.needs_workspace_entry(TAB));
    });
}

#[gpui_kit::test]
fn sftp_interruption_preserves_workspace_and_transfer_history(cx: &mut TestAppContext) {
    check_interruption(cx, true);
}

#[gpui_kit::test]
fn sftp_interruption_without_error_can_reconnect_in_side_panel(cx: &mut TestAppContext) {
    check_interruption(cx, false);
}

fn open_target_menu(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.render_frame(cx);
        let row_height = gpui_kit::component::Size::Small.table_row_height();
        window.click_with_options(
            "table",
            ClickOptions::new()
                .with_button(MouseButton::Right)
                // Header, then alpha, then the initially-unselected bravo row.
                .with_offset(point(px(100.), row_height * 2.5)),
            cx,
        );
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("popup-menu").is_some());
        assert!(
            window
                .try_find_by_label(&i18n::string("sftp.menu.download"))
                .is_some(),
            "the production file menu must contain Download"
        );
        assert!(
            window
                .try_find_by_label(&i18n::string("sftp.menu.rename"))
                .is_some(),
            "a newly-selected single file must offer Rename"
        );
    });
}

fn click_rename(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let target = window
            .find_by_label(&i18n::string("sftp.menu.rename"))
            .bounds()
            .center();
        window.pointer_move(target, None, cx);
        window.pointer_down(target, MouseButton::Left, cx);
        window.pointer_up(target, MouseButton::Left, cx);
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn sftp_controller_right_click_selects_unselected_file_and_runs_rename(cx: &mut TestAppContext) {
    let Fixture {
        controller,
        cx,
        _runtime,
        _directory,
    } = fixture(cx);
    open_target_menu(cx);
    controller.read_with(cx, |owner, _| {
        let tab = owner.tab(TAB).unwrap();
        assert_eq!(tab.selected_remote_paths, vec![TARGET.to_string()]);
        assert_eq!(tab.selected_remote_path.as_deref(), Some(TARGET));
    });

    click_rename(cx);
    controller.read_with(cx, |owner, cx| {
        assert!(
            matches!(owner.inline_rename(TAB), Some(InlineRenameState::Remote { from, .. }) if from == TARGET),
            "the menu command must rename the newly-right-clicked file, not the old selection"
        );
        assert_eq!(owner.inline_rename_input().read(cx).value(), "bravo.txt");
    });
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("popup-menu").is_none());
        let input = controller.read(cx).inline_rename_input();
        assert!(input.focus_handle(cx).is_focused(window));
    });
}

#[gpui_kit::test]
fn sftp_controller_rename_input_right_click_does_not_cancel_on_blur(cx: &mut TestAppContext) {
    let Fixture {
        controller,
        cx,
        _runtime,
        _directory,
    } = fixture(cx);
    open_target_menu(cx);
    click_rename(cx);
    let input = controller.read_with(cx, |owner, _| owner.inline_rename_input());
    let position = cx.update(|window, cx| {
        window.render_frame(cx);
        input.read(cx).input_bounds().center()
    });

    // Separate down/up: the original table-empty-menu focus bug cancels rename
    // on MouseDown, before the input can request its edit menu on MouseUp.
    cx.update(|window, cx| {
        window.pointer_move(position, None, cx);
        window.pointer_down(position, MouseButton::Right, cx);
    });
    cx.run_until_parked();
    controller.read_with(cx, |owner, _| {
        assert!(
            owner.has_inline_rename(TAB),
            "right down must not cancel rename"
        );
    });
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(input.focus_handle(cx).is_focused(window));
        assert!(
            window.try_find("popup-menu").is_none(),
            "neither the SFTP host nor the table's empty menu may replace the input"
        );
        window.pointer_up(position, MouseButton::Right, cx);
    });
    cx.run_until_parked();
    controller.read_with(cx, |owner, _| {
        assert!(
            owner.has_inline_rename(TAB),
            "right up must preserve rename"
        );
    });
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(input.read(cx).has_selection_focus(window, cx));
        // On Linux, dismiss the drawn native-menu fallback; on Windows/macOS
        // the headless platform has no OS popup handle and this is a harmless key.
        window.press("escape", cx);
        window.input("-draft", cx);
    });
    cx.run_until_parked();
    controller.read_with(cx, |owner, cx| {
        assert!(owner.has_inline_rename(TAB));
        assert!(
            owner
                .inline_rename_input()
                .read(cx)
                .value()
                .contains("-draft")
        );
        assert_eq!(
            owner.tab(TAB).unwrap().selected_remote_paths,
            vec![TARGET.to_string()]
        );
    });
    // NativeMenu uses the OS backend on Windows/macOS; its visible item list and
    // selecting Copy/Paste still require a real-window platform smoke test.
}

#[gpui_kit::test]
fn sftp_controller_path_input_right_click_keeps_input_commands_reachable(cx: &mut TestAppContext) {
    let Fixture {
        controller,
        cx,
        _runtime,
        _directory,
    } = fixture(cx);
    // Initial editing state is fixture setup; the gesture is dispatched to the
    // real path Input in the production panel, outside the table menu host.
    controller.update(cx, |owner, cx| {
        owner.set_remote_path_editing(true);
        cx.notify();
    });
    cx.run_until_parked();
    let input = controller.read_with(cx, |owner, _| owner.remote_path_input());
    cx.update(|window, cx| {
        window.render_frame(cx);
        let target = input.read(cx).input_bounds().center();
        window.pointer_move(target, None, cx);
        window.pointer_down(target, MouseButton::Right, cx);
        window.pointer_up(target, MouseButton::Right, cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(input.read(cx).has_selection_focus(window, cx));
        assert!(
            window
                .try_find_by_label(&i18n::string("sftp.menu.download"))
                .is_none(),
            "path input must not be replaced by the SFTP file menu"
        );
        // Only the drawn fallback opens a menu in a headless test window.
        // On macOS and Windows Escape now cancels the address edit itself.
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        window.press("escape", cx);
        window.input("-draft", cx);
    });
    cx.run_until_parked();
    controller.read_with(cx, |owner, cx| {
        assert!(owner.remote_path_editing());
        assert!(
            owner
                .remote_path_input()
                .read(cx)
                .value()
                .contains("-draft")
        );
        assert_eq!(owner.tab(TAB).unwrap().remote_path, "/files");
    });
}

fn click_label(cx: &mut VisualTestContext, label: &str) {
    cx.update(|window, cx| {
        window.render_frame(cx);
        let target = window.find_by_label(label).bounds().center();
        window.pointer_move(target, None, cx);
        window.pointer_down(target, MouseButton::Left, cx);
        window.pointer_up(target, MouseButton::Left, cx);
    });
    cx.run_until_parked();
}

fn click_address_blank(cx: &mut VisualTestContext, path: &str) {
    cx.update(|window, cx| {
        window.render_frame(cx);
        // The center of a long address can be a clickable parent directory.
        let bounds = window.find_by_label(path).bounds();
        let target = point(bounds.right() - px(5.0), bounds.center().y);
        window.pointer_move(target, None, cx);
        window.pointer_down(target, MouseButton::Left, cx);
        window.pointer_up(target, MouseButton::Left, cx);
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn sftp_address_click_selects_full_path_and_escape_discards_the_draft(cx: &mut TestAppContext) {
    let Fixture {
        controller,
        cx,
        _runtime,
        _directory,
    } = fixture(cx);
    let input = controller.read_with(cx, |owner, _| owner.remote_path_input());
    click_address_blank(cx, "/files");
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(input.focus_handle(cx).is_focused(window));
        assert_eq!(input.read(cx).selected_text().to_string(), "/files");
        window.input("/draft", cx);
        assert_eq!(input.read(cx).value(), "/draft");
        window.press("escape", cx);
    });
    cx.run_until_parked();
    controller.read_with(cx, |owner, _| {
        assert!(!owner.remote_path_editing());
        assert_eq!(owner.tab(TAB).unwrap().remote_path, "/files");
    });
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.press("ctrl-l", cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(input.focus_handle(cx).is_focused(window));
        assert_eq!(input.read(cx).selected_text().to_string(), "/files");
        window.input("/draft2", cx);
        window.click("table", cx);
    });
    cx.run_until_parked();
    controller.read_with(cx, |owner, _| {
        assert!(!owner.remote_path_editing());
        assert_eq!(owner.tab(TAB).unwrap().remote_path, "/files");
    });
}

#[gpui_kit::test]
fn sftp_address_parent_click_navigates_without_editing(cx: &mut TestAppContext) {
    let Fixture {
        controller,
        cx,
        _runtime,
        _directory,
    } = fixture(cx);
    click_label(cx, "/");
    controller.read_with(cx, |owner, _| {
        assert!(owner.tab(TAB).unwrap().loading_remote);
        assert!(!owner.remote_path_editing());
    });
}

#[gpui_kit::test]
fn sftp_address_enter_waits_for_the_remote_listing(cx: &mut TestAppContext) {
    let Fixture {
        controller,
        cx,
        _runtime,
        _directory,
    } = fixture(cx);
    click_label(cx, "files");
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.input("/new", cx);
        window.press("enter", cx);
    });
    cx.run_until_parked();
    controller.update(cx, |owner, cx| {
        assert!(owner.remote_path_submit_pending());
        assert!(owner.remote_path_editing());
        assert_eq!(owner.tab(TAB).unwrap().remote_path, "/files");
        owner.handle_event(
            TAB,
            SftpEvent::DirectoryListing {
                request_id: None,
                path: "/new".into(),
                entries: vec![],
            },
            cx,
        );
        assert!(!owner.remote_path_editing());
        assert_eq!(owner.tab(TAB).unwrap().remote_path, "/new");
    });
}

#[gpui_kit::test]
fn sftp_address_collapsed_parents_open_a_navigation_menu(cx: &mut TestAppContext) {
    let Fixture {
        controller,
        cx,
        _runtime,
        _directory,
    } = fixture(cx);
    controller.update(cx, |owner, cx| {
        owner.tab_mut(TAB).unwrap().remote_path =
            format!("/first-hidden/{}/last", "deep-directory/".repeat(15));
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.click("sftp-parents", cx);
    });
    cx.run_until_parked();
    click_label(cx, "first-hidden");
    controller.read_with(cx, |owner, _| {
        assert!(owner.tab(TAB).unwrap().loading_remote);
        assert!(!owner.remote_path_editing());
    });
}

#[gpui_kit::test]
fn sftp_address_split_panels_switch_focus_and_commit_a_relative_local_path(
    cx: &mut TestAppContext,
) {
    let Fixture {
        controller,
        cx,
        _runtime,
        _directory,
    } = panel_fixture(cx, true);
    let base = _directory.path().canonicalize().unwrap();
    let target = base.join("new folder");
    std::fs::create_dir(&target).unwrap();
    controller.update(cx, |owner, cx| {
        owner.tab_mut(TAB).unwrap().local_path = base.clone();
        cx.notify();
    });
    cx.run_until_parked();
    let path = SftpController::display_local_path(&base);
    click_address_blank(cx, "/files");
    click_address_blank(cx, &path);
    cx.update(|window, cx| {
        window.render_frame(cx);
        let owner = controller.read(cx);
        assert!(!owner.remote_path_editing());
        assert!(owner.local_path_editing());
        let input = owner.local_path_input();
        assert_eq!(input.read(cx).selected_text().to_string(), path.as_ref());
        window.input("new folder", cx);
        window.press("enter", cx);
    });
    cx.run_until_parked();
    controller.read_with(cx, |owner, _| {
        assert!(!owner.local_path_editing());
        assert_eq!(owner.tab(TAB).unwrap().local_path, target);
        assert_eq!(owner.tab(TAB).unwrap().remote_path, "/files");
    });
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.press("alt-up", cx);
    });
    cx.run_until_parked();
    controller.read_with(cx, |owner, _| {
        assert_eq!(owner.tab(TAB).unwrap().local_path, base);
    });
}

#[gpui_kit::test]
fn sftp_address_refresh_keeps_unsubmitted_input(cx: &mut TestAppContext) {
    let Fixture {
        controller,
        cx,
        _runtime,
        _directory,
    } = fixture(cx);
    click_address_blank(cx, "/files");
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.input("/draft", cx);
    });
    controller.update(cx, |owner, cx| {
        owner.handle_event(
            TAB,
            SftpEvent::DirectoryListing {
                request_id: None,
                path: "/files".into(),
                entries: vec![],
            },
            cx,
        );
        assert!(owner.remote_path_editing());
        assert_eq!(owner.remote_path_input().read(cx).value(), "/draft");
    });
}

#[gpui_kit::test]
fn sftp_address_controls_share_a_center_line(cx: &mut TestAppContext) {
    let Fixture {
        controller,
        cx,
        _runtime,
        _directory,
    } = fixture(cx);
    let bar = cx.update(|window, cx| {
        window.render_frame(cx);
        let bar = window.find_by_label("/files").bounds();
        let root = window.find_by_label("/").bounds();
        let current = window.find_by_label("files").bounds();
        let refresh = window
            .find_by_label(&i18n::string("sftp.tooltips.refresh_remote"))
            .bounds();
        for bounds in [root, current, refresh] {
            assert!((bounds.center().y - bar.center().y).abs() <= px(1.0));
        }
        bar
    });
    click_address_blank(cx, "/files");
    cx.update(|window, cx| {
        window.render_frame(cx);
        let input = controller.read(cx).remote_path_input();
        let editor = input.read(cx).input_bounds();
        let inset = crate::ui::components::shell_tokens::space(12.0).to_pixels(window.rem_size());
        assert!((editor.left() - bar.left() - inset).abs() <= px(1.0));
        assert!((editor.center().y - bar.center().y).abs() <= px(1.0));
    });
}
