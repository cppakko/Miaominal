use super::*;
use crate::ui::application::application_state;
use crate::ui::components::editor_drawer;
use crate::ui::shell::{
    PageEditorSidebarKind, SettingsDestination, remember_page_editor_sidebar,
    remember_sidebar_section, restored_page_editor_sidebar, restored_sidebar_section,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SidebarSectionTransition {
    Navigation,
    TabRestore,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SidebarEditorRetention {
    host_profile: bool,
    port_forwarding: bool,
    snippets: bool,
    keychain: bool,
    known_hosts: bool,
}

impl SidebarEditorRetention {
    const ALL: Self = Self {
        host_profile: true,
        port_forwarding: true,
        snippets: true,
        keychain: true,
        known_hosts: true,
    };
}

fn sidebar_editor_retention(
    transition: SidebarSectionTransition,
    visible_section: Option<SidebarSection>,
) -> SidebarEditorRetention {
    if transition == SidebarSectionTransition::TabRestore {
        return SidebarEditorRetention::ALL;
    }

    let section = visible_section.expect("explicit sidebar navigation has a visible destination");
    SidebarEditorRetention {
        host_profile: section == SidebarSection::Hosts,
        port_forwarding: section == SidebarSection::PortForwarding,
        snippets: section == SidebarSection::Snippets,
        keychain: section == SidebarSection::Keychain,
        known_hosts: section == SidebarSection::KnownHosts,
    }
}

impl AppView {
    pub(in crate::ui::shell) fn remember_active_page_editor_sidebar(
        &mut self,
        sidebar: Option<PageEditorSidebarKind>,
    ) {
        remember_page_editor_sidebar(
            &mut self.workspace.tabs,
            self.workspace.active_topbar_tab,
            sidebar,
        );
    }

    fn set_sidebar_section_state(&mut self, section: SidebarSection) {
        self.shell.shell_state.sidebar_section = section;
        remember_sidebar_section(
            &mut self.workspace.tabs,
            self.workspace.active_topbar_tab,
            section,
        );
    }

    fn apply_sidebar_section_effects(
        &mut self,
        transition: SidebarSectionTransition,
        visible_section: Option<SidebarSection>,
        cx: &mut Context<Self>,
    ) {
        let retention = sidebar_editor_retention(transition, visible_section);
        if !retention.host_profile {
            self.controllers
                .hosts
                .read(cx)
                .set_host_editor_state(false, false);
        }
        if !retention.port_forwarding {
            self.controllers
                .forwarding
                .read(cx)
                .clear_port_forward_editor();
        }
        if !retention.snippets {
            self.controllers.snippets.read(cx).dismiss_editor();
        }
        if !retention.keychain {
            self.controllers
                .keychain
                .update(cx, |controller, cx| controller.dismiss_editor(cx));
        }
        if !retention.known_hosts {
            self.controllers
                .trusted_hosts
                .read(cx)
                .set_selected_known_host(None);
        }

        match visible_section {
            Some(SidebarSection::Keychain) => {
                self.controllers
                    .keychain
                    .update(cx, |controller, cx| controller.refresh_keychain_data(cx));
            }
            Some(section) => {
                let title = section.title();
                self.shell.status_message = i18n::string_args(
                    "navigation.messages.viewing_section",
                    &[("section", &title)],
                );
                cx.notify();
            }
            None => {}
        }
    }

    pub(in crate::ui::shell) fn restore_active_topbar_sidebar_section(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        let active_topbar_tab = self.workspace.active_topbar_tab;
        let visible_section = active_topbar_tab
            .and_then(|tab_id| self.workspace.tabs.get(tab_id))
            .is_none_or(|tab| tab.is_hosts());
        let Some(section) = restored_sidebar_section(&self.workspace.tabs, active_topbar_tab)
        else {
            return;
        };
        self.set_sidebar_section_state(section);
        if visible_section {
            self.shell.shell_state.visible_page_editor_sidebar =
                restored_page_editor_sidebar(&self.workspace.tabs, active_topbar_tab);
            self.shell.shell_state.page_editor_sidebar_transition = None;
        }
        self.apply_sidebar_section_effects(
            SidebarSectionTransition::TabRestore,
            visible_section.then_some(section),
            cx,
        );
    }

    pub(in crate::ui::shell) fn navigate_to_settings_destination(
        &mut self,
        destination: SettingsDestination,
        cx: &mut Context<Self>,
    ) {
        self.controllers
            .settings
            .read(cx)
            .request_settings_destination(destination);
        self.set_sidebar_section(SidebarSection::Settings, cx);
        // `set_sidebar_section` intentionally returns early when Settings is already active.
        // The destination generation still changed, so force a render in that case as well.
        cx.notify();
    }

    fn profile_for_session_tab_id(
        &self,
        session_tab_id: TabId,
        cx: &App,
    ) -> Option<SessionProfile> {
        self.session_tab(session_tab_id, cx).and_then(|session| {
            self.controllers
                .session
                .read(cx)
                .profiles()
                .iter()
                .find(|profile| profile.id == session.profile_id())
                .cloned()
                .or_else(|| session.pending_profile().cloned())
                .filter(SessionProfile::is_ssh)
        })
    }

    fn reusable_sftp_tab_id_for_session(
        &self,
        session_tab_id: TabId,
        profile_id: &str,
        cx: &App,
    ) -> Option<TabId> {
        let sftp = self.controllers.sftp.read(cx);
        let mut failed = None;
        for tab in self.workspace.tabs.iter() {
            if !tab.is_top_level() && tab.owner() != Some(session_tab_id) {
                continue;
            }
            if !sftp.can_reuse_for_profile(tab.id, profile_id) {
                continue;
            }
            // Prefer a live session, keeping a failed opening reachable for retry.
            if !sftp.can_retry(tab.id) {
                return Some(tab.id);
            }
            failed = Some(tab.id);
        }
        failed
    }

    pub(in crate::ui::shell) fn session_side_panel_sftp_tab_id(&self, cx: &App) -> Option<TabId> {
        let (session_tab_id, profile_id) = self
            .active_terminal_session_index(cx)
            .and_then(|index| self.workspace.tabs.id_at(index))
            .and_then(|tab_id| {
                self.session_tab(tab_id, cx)
                    .map(|session| (tab_id, session.profile_id().to_string()))
            })?;

        self.reusable_sftp_tab_id_for_session(session_tab_id, &profile_id, cx)
    }

    pub(in crate::ui::shell) fn ensure_session_side_panel_sftp_tab(
        &mut self,
        session_tab_id: TabId,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let Some(profile) = self.profile_for_session_tab_id(session_tab_id, cx) else {
            self.shell.status_message =
                i18n::string("session.messages.open_sftp_requires_active_ssh");
            cx.notify();
            return None;
        };

        if let Some(tab_id) = self.reusable_sftp_tab_id_for_session(session_tab_id, &profile.id, cx)
        {
            self.sync_sftp_path_inputs_for_tab(tab_id, cx);
            self.sync_sftp_tables_for_tab(tab_id, cx);
            return Some(tab_id);
        }

        if self.profile_requires_local_vault_unlock(&profile, cx) {
            self.defer_app_command(
                DeferredAppCommand::Sftp(SftpDeferredCommand::OpenProfile {
                    profile_id: profile.id,
                    owner: Some(session_tab_id),
                }),
                cx,
            );
            return None;
        }

        let tab_id = self.workspace.allocate_tab_id();
        let mut tab = TabState::new_sftp(tab_id, &profile);
        tab.placement = TabPlacement::SessionSidecar {
            owner: session_tab_id,
        };
        let start_result = self.controllers.sftp.update(cx, |controller, cx| {
            controller.start_tab(tab_id, profile.clone(), Some(session_tab_id), cx)
        });
        if let Err(error) = start_result {
            log::warn!("failed to open session SFTP tab: {error}");
            self.shell.status_message =
                i18n::string("session.messages.open_sftp_requires_active_ssh");
            cx.notify();
            return None;
        }
        self.insert_sftp_tab(tab, cx);
        self.sync_sftp_path_inputs_for_tab(tab_id, cx);
        self.sync_sftp_tables_for_tab(tab_id, cx);
        self.shell.status_message = i18n::string_args(
            "sftp.messages.opened_tab_for",
            &[("profile", &profile.name)],
        );
        self.sync_session_port_snapshot(cx);
        cx.notify();
        Some(tab_id)
    }

    pub(in crate::ui::shell) fn open_sftp_tab(
        &mut self,
        profile: SessionProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !profile.is_ssh() || self.terminal_profile_changed(&profile, cx) {
            self.shell.status_message =
                i18n::string("session.messages.open_sftp_requires_active_ssh");
            cx.notify();
            return;
        }
        if self.profile_requires_local_vault_unlock(&profile, cx) {
            self.prompt_local_vault_unlock_for_action(
                DeferredAppCommand::Sftp(SftpDeferredCommand::OpenProfile {
                    profile_id: profile.id,
                    owner: None,
                }),
                window,
                cx,
            );
            return;
        }

        let tab_id = self.workspace.allocate_tab_id();
        let tab = TabState::new_sftp(tab_id, &profile);
        let start_result = self.controllers.sftp.update(cx, |controller, cx| {
            controller.start_tab(tab_id, profile.clone(), None, cx)
        });
        if let Err(error) = start_result {
            log::warn!("failed to open SFTP tab: {error}");
            self.shell.status_message = i18n::string("trusted.messages.profile_not_found");
            cx.notify();
            return;
        }
        self.unload_active_topbar_workspace(cx);
        self.insert_sftp_tab(tab, cx);
        let index = self.workspace.tabs.len() - 1;
        self.workspace.active_topbar_tab = self.workspace.tabs.id_at(index);
        self.controllers.sftp.read(cx).reset_path_editing();
        self.reset_loaded_workspace(cx);
        self.rebind_terminal_focus_reporting(window, cx);
        self.sync_terminal_focus_reporting(window, cx);
        self.restore_active_topbar_sidebar_section(cx);
        self.sync_sftp_path_inputs_for_tab(tab_id, cx);
        self.sync_sftp_tables_for_tab(tab_id, cx);
        self.shell.status_message = i18n::string_args(
            "sftp.messages.opened_tab_for",
            &[("profile", &profile.name)],
        );
        self.sync_session_port_snapshot(cx);
        self.sync_window_overlays(window, cx);
        cx.notify();
    }

    pub(in crate::ui::shell) fn open_hosts_tab(&mut self, cx: &mut Context<Self>) {
        self.unload_active_topbar_workspace(cx);

        let tab_id = self.workspace.allocate_tab_id();
        self.workspace.push_hosts_tab(TabState::new_hosts(tab_id));
        self.workspace.active_topbar_tab = Some(tab_id);
        self.workspace.workspace.active_tab = None;
        self.restore_active_topbar_sidebar_section(cx);
        self.shell.status_message = i18n::string("navigation.messages.opened_new_hosts_tab");
        self.sync_session_port_snapshot(cx);
        self.sync_agent_surface_lifecycle(cx);
        cx.notify();
    }

    pub(in crate::ui::shell) fn set_sidebar_section(
        &mut self,
        section: SidebarSection,
        cx: &mut Context<Self>,
    ) {
        let preserve_hosts_tab_selection = self.active_tab_is_hosts();

        if self.shell.shell_state.sidebar_section == section
            && (self.workspace.active_topbar_tab.is_none() || preserve_hosts_tab_selection)
        {
            return;
        }

        self.unload_active_topbar_workspace(cx);
        self.remember_active_page_editor_sidebar(None);
        self.set_sidebar_section_state(section);
        if !preserve_hosts_tab_selection {
            self.workspace.active_topbar_tab = None;
        }
        self.workspace.workspace.active_tab = None;
        self.apply_sidebar_section_effects(SidebarSectionTransition::Navigation, Some(section), cx);
        self.sync_session_port_snapshot(cx);
        self.sync_agent_surface_lifecycle(cx);
    }

    pub(in crate::ui::shell) fn open_terminal_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_id) = self
            .workspace
            .workspace
            .active_tab
            .filter(|tab_id| self.session_tab(*tab_id, cx).is_some())
        else {
            return;
        };
        let controller = self.controllers.session.clone();
        controller.update(cx, |controller, cx| {
            controller.open_terminal_search(tab_id, window, cx);
        });
        self.sync_terminal_cursor_blink(window, cx);
    }

    pub(in crate::ui::shell) fn close_terminal_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let terminal_focus = self.workspace.workspace.active_pane.terminal_focus.clone();
        let controller = self.controllers.session.clone();
        controller.update(cx, |controller, cx| {
            controller.close_terminal_search(&terminal_focus, window, cx);
        });
        self.sync_terminal_cursor_blink(window, cx);
    }

    pub(in crate::ui::shell) fn with_active_window(
        &mut self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut Window, &mut App) + 'static,
    ) {
        let Some(window_handle) = cx.active_window() else {
            return;
        };
        let _ = window_handle.update(cx, move |_, window, cx| {
            update(window, cx);
        });
    }

    pub(in crate::ui::shell) fn open_sync_provider_config_popup(
        &mut self,
        provider: SyncProvider,
        window: &mut super::Window,
        cx: &mut Context<Self>,
    ) {
        let controller = self.controllers.settings.clone();
        controller.update(cx, |controller, cx| {
            controller.open_sync_provider_config_popup(provider, window, cx);
        });
    }

    pub(in crate::ui::shell) fn edit_ai_provider(
        &mut self,
        provider_id: String,
        window: &mut super::Window,
        cx: &mut Context<Self>,
    ) {
        let controller = self.controllers.settings.clone();
        controller.update(cx, |controller, cx| {
            controller.edit_ai_provider(provider_id, window, cx);
        });
    }

    pub(in crate::ui::shell) fn open_web_search_config_popup(
        &mut self,
        window: &mut super::Window,
        cx: &mut Context<Self>,
    ) {
        let controller = self.controllers.settings.clone();
        controller.update(cx, |controller, cx| {
            controller.open_web_search_config_popup(window, cx);
        });
    }

    pub(in crate::ui::shell) fn set_auto_collect_session_monitoring(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let controller = self.controllers.settings.clone();
        let changed = controller.update(cx, |controller, cx| {
            controller.set_auto_collect_session_monitoring(enabled, cx)
        });
        if !changed {
            return;
        }

        self.controllers.session.update(cx, |controller, cx| {
            controller.apply_auto_collect_monitoring_preference(enabled, cx);
        });
        cx.notify();
    }

    pub(super) fn invalidate_terminal_metrics(&mut self) {
        self.workspace.workspace.active_pane.terminal_bounds = None;
        self.workspace.workspace.active_pane.terminal_cell_width = terminal_cell_width_default();
        self.workspace.workspace.active_pane.terminal_line_height = terminal_line_height_default();

        for parked in self.workspace.workspace.parked_panes.values_mut() {
            parked.terminal_bounds = None;
            parked.terminal_cell_width = terminal_cell_width_default();
            parked.terminal_line_height = terminal_line_height_default();
        }
    }

    fn start_local_data_reset(&mut self, window: &mut super::Window, cx: &mut Context<Self>) {
        if self
            .controllers
            .settings
            .read(cx)
            .local_data_reset_in_progress()
        {
            return;
        }

        let session_ids = self
            .controllers
            .session
            .read(cx)
            .profiles()
            .iter()
            .map(|session| session.id.clone())
            .collect();
        let managed_key_ids = self.controllers.keychain.read(cx).managed_key_ids();
        let ai_provider_ids = self
            .controllers
            .settings
            .read(cx)
            .settings()
            .clone()
            .ai_providers
            .into_iter()
            .map(|provider| provider.id)
            .collect();
        let agent_controller = self.controllers.agent.clone();
        agent_controller.update(cx, |controller, cx| {
            controller.close_chat_history(cx);
        });
        self.controllers.settings.update(cx, |controller, cx| {
            controller.start_local_data_reset(
                session_ids,
                managed_key_ids,
                ai_provider_ids,
                window,
                cx,
            );
        });
    }

    fn schedule_application_rebuild(&mut self, cx: &mut Context<Self>) {
        let runtime = self.controllers.settings.read(cx).runtime();
        let notification_window = cx.active_window();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(0))
                .await;

            let Some(window_handle) = notification_window else {
                let _ = this.update(cx, |this, cx| {
                    this.shell.status_message = i18n::string(
                        "settings.about.reset_local.notifications.window_unavailable.message",
                    );
                    cx.notify();
                });
                return;
            };

            let this_for_window = this.clone();
            let fallback_this = this.clone();
            let update_result = window_handle.update(cx, move |_, window, cx| {
                if let Err(error) = this_for_window.update(cx, move |this, cx| {
                    crate::ui::reload_application_state(runtime.clone(), cx);
                    *this = AppView::new(runtime, window, cx);
                    let message =
                        i18n::string("settings.about.reset_local.notifications.success.message");
                    this.shell.status_message = message.clone();
                    crate::ui::shell::push_app_notification(
                        window,
                        crate::ui::shell::success_notification(
                            i18n::string("settings.about.reset_local.notifications.success.title"),
                            message,
                        ),
                        cx,
                    );
                    cx.notify();
                }) {
                    log::debug!("failed to rebuild application after local data reset: {error:?}");
                }
            });

            if let Err(error) = update_result {
                log::debug!("failed to access active window after local data reset: {error:?}");
                let _ = fallback_this.update(cx, |this, cx| {
                    this.shell.status_message = i18n::string(
                        "settings.about.reset_local.notifications.window_unavailable.message",
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn handle_tab_open_request(&mut self, request: &TabOpenRequest, cx: &mut Context<Self>) {
        match request {
            TabOpenRequest::NewProfileEditor => {
                let entity = cx.entity();
                let window_handle = self.controllers.hosts.read(cx).owner_window();
                cx.defer(move |cx| {
                    let entity_for_window = entity.clone();
                    if let Err(error) = window_handle.update(cx, move |_, window, cx| {
                        entity_for_window.update(cx, |this, cx| {
                            let managed_key_options = ManagedKeySelectItem::sorted_items(
                                this.controllers.keychain.read(cx).managed_keys(),
                            );
                            this.set_sidebar_section(super::SidebarSection::Hosts, cx);
                            #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
                            this.sync_desktop(window, cx);
                            editor_drawer::guard(
                                &this.controllers.hosts,
                                window,
                                cx,
                                move |controller, window, cx| {
                                    controller.add_profile(managed_key_options, window, cx);
                                },
                            );
                            this.remember_active_page_editor_sidebar(Some(
                                PageEditorSidebarKind::Hosts,
                            ));
                        });
                    }) {
                        log::debug!("failed to open new host profile editor: {error:?}");
                    }
                });
            }
            TabOpenRequest::ProfileEditor {
                profile_id,
                open_hosts_tab,
            } => {
                let profile_id = profile_id.clone();
                let open_hosts_tab = *open_hosts_tab;
                let entity = cx.entity();
                let window_handle = self.controllers.hosts.read(cx).owner_window();
                cx.defer(move |cx| {
                    let entity_for_window = entity.clone();
                    if let Err(error) = window_handle.update(cx, move |_, window, cx| {
                        entity_for_window.update(cx, |this, cx| {
                            if this
                                .controllers
                                .hosts
                                .read(cx)
                                .profile_index(&profile_id)
                                .is_none()
                            {
                                this.shell.status_message =
                                    i18n::string("trusted.messages.profile_not_found");
                                cx.notify();
                                return;
                            };
                            let managed_key_options = ManagedKeySelectItem::sorted_items(
                                this.controllers.keychain.read(cx).managed_keys(),
                            );
                            if open_hosts_tab {
                                this.open_hosts_tab(cx);
                            } else {
                                this.set_sidebar_section(super::SidebarSection::Hosts, cx);
                            }
                            #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
                            this.sync_desktop(window, cx);
                            if this
                                .controllers
                                .hosts
                                .read(cx)
                                .editing_profile_id()
                                .as_ref()
                                == Some(&profile_id)
                            {
                                return;
                            }
                            editor_drawer::guard(
                                &this.controllers.hosts,
                                window,
                                cx,
                                move |controller, window, cx| {
                                    // A catalog refresh can reorder the list while the prompt is open.
                                    let Some(index) = controller.profile_index(&profile_id) else {
                                        return;
                                    };
                                    controller.open_profile_editor(
                                        index,
                                        managed_key_options,
                                        window,
                                        cx,
                                    );
                                },
                            );
                            this.remember_active_page_editor_sidebar(Some(
                                PageEditorSidebarKind::Hosts,
                            ));
                        });
                    }) {
                        log::debug!("failed to open linked host profile: {error:?}");
                    }
                });
            }
            TabOpenRequest::ProfileConnectionTest { profile } => {
                let profile = (**profile).clone();
                let entity = cx.entity();
                cx.defer(move |cx| {
                    let Some(window_handle) = cx.active_window() else {
                        return;
                    };
                    let entity_for_window = entity.clone();
                    if let Err(error) = window_handle.update(cx, move |_, window, cx| {
                        entity_for_window.update(cx, |this, cx| {
                            this.start_profile_connection_test(profile, window, cx);
                        });
                    }) {
                        log::debug!("failed to start profile connection test: {error:?}");
                    }
                });
            }
            TabOpenRequest::Sftp { profile_id, owner } => {
                if let Some(owner) = owner {
                    self.ensure_session_side_panel_sftp_tab(*owner, cx);
                    return;
                }

                let profile_id = profile_id.clone();
                let entity = cx.entity();
                cx.defer(move |cx| {
                    let Some(window_handle) = cx.active_window() else {
                        return;
                    };
                    let entity_for_window = entity.clone();
                    if let Err(error) = window_handle.update(cx, move |_, window, cx| {
                        entity_for_window.update(cx, |this, cx| {
                            let profile = this
                                .controllers
                                .session
                                .read(cx)
                                .profiles()
                                .iter()
                                .find(|profile| profile.id == profile_id)
                                .cloned();
                            let Some(profile) = profile else {
                                this.shell.status_message =
                                    i18n::string("trusted.messages.profile_not_found");
                                cx.notify();
                                return;
                            };
                            this.open_sftp_tab(profile, window, cx);
                        });
                    }) {
                        log::debug!("failed to open profile SFTP tab: {error:?}");
                    }
                });
            }
            TabOpenRequest::Session { profile_id } => {
                let profile_id = profile_id.clone();
                let entity = cx.entity();
                let window_handle = self.controllers.hosts.read(cx).owner_window();
                cx.defer(move |cx| {
                    let entity_for_window = entity.clone();
                    if let Err(error) = window_handle.update(cx, move |_, window, cx| {
                        entity_for_window.update(cx, |this, cx| {
                            let profile = this
                                .controllers
                                .session
                                .read(cx)
                                .profiles()
                                .iter()
                                .enumerate()
                                .find(|(_, profile)| profile.id == profile_id)
                                .map(|(index, profile)| (index, profile.clone()));
                            let Some((index, profile)) = profile else {
                                this.shell.status_message =
                                    i18n::string("trusted.messages.profile_not_found");
                                cx.notify();
                                return;
                            };
                            this.controllers
                                .session
                                .read(cx)
                                .set_selected_profile(Some(index));
                            this.open_session_tab(profile, window, cx);
                        });
                    }) {
                        log::debug!("failed to open profile session tab: {error:?}");
                    }
                });
            }
            TabOpenRequest::Rdp { profile_id } => {
                self.controllers.session.update(cx, |controller, cx| {
                    controller.open_rdp_launch(profile_id, cx)
                });
            }
            #[cfg(feature = "embedded-rdp")]
            TabOpenRequest::EmbeddedDesktop(source) => {
                let source = source.clone();
                let entity = cx.entity();
                let window_handle = self.controllers.hosts.read(cx).owner_window();
                cx.defer(move |cx| {
                    if let Err(error) = window_handle.update(cx, move |_, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.open_embedded_profile(source, None, window, cx);
                        })
                    }) {
                        log::debug!("failed to open remote desktop tab: {error:?}");
                    }
                });
            }
            #[cfg(feature = "embedded-vnc")]
            TabOpenRequest::VncShortcut { profile_id } => {
                let source = miaominal_services::embedded_vnc::DesktopSource::ssh(profile_id);
                let entity = cx.entity();
                let window_handle = self.controllers.hosts.read(cx).owner_window();
                cx.defer(move |cx| {
                    let _ = window_handle.update(cx, move |_, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.open_vnc_profile(
                                source,
                                None,
                                crate::ui::shell::VncOpen::Shortcut,
                                window,
                                cx,
                            );
                        })
                    });
                });
            }
            TabOpenRequest::RdpConnect {
                profile_id,
                options,
            } => {
                let profile_id = profile_id.clone();
                let options = options.clone();
                let entity = cx.entity();
                // The session belongs to this root's window, not whichever window has focus.
                let window_handle = self.controllers.hosts.read(cx).owner_window();
                cx.defer(move |cx| {
                    if let Err(error) = window_handle.update(cx, move |_, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.start_rdp_connection(profile_id, options, window, cx)
                        })
                    }) {
                        log::debug!("failed to start remote desktop connection: {error:?}");
                    }
                });
            }
            TabOpenRequest::PortForwarding {
                profile_id,
                rule_id,
            } => {
                let profile_id = profile_id.clone();
                let rule_id = rule_id.clone();
                let entity = cx.entity();
                cx.defer(move |cx| {
                    entity.update(cx, |this, cx| {
                        let tab_id = this.workspace.allocate_tab_id();
                        let controller = this.controllers.session.clone();
                        let start = controller.update(cx, |controller, cx| {
                            controller.start_port_forward_session(tab_id, &profile_id, &rule_id, cx)
                        });
                        let Some(PortForwardSessionStart { tab, feedback }) = start else {
                            return;
                        };
                        this.register_session_tab_metadata(tab.into(), cx);
                        this.shell.status_message = feedback;
                        cx.notify();
                    });
                });
            }
            TabOpenRequest::NewPortForwardRule { profile_id } => {
                let profile_id = profile_id.clone();
                let entity = cx.entity();
                let window_handle = self.controllers.hosts.read(cx).owner_window();
                cx.defer(move |cx| {
                    let entity_for_window = entity.clone();
                    if let Err(error) =
                        window_handle.update(cx, move |_, window, cx| {
                            entity_for_window.update(cx, |this, cx| {
                                let is_ssh =
                                    this.controllers.hosts.read(cx).profiles().iter().any(
                                        |profile| profile.id == profile_id && profile.is_ssh(),
                                    );
                                if !is_ssh {
                                    this.shell.status_message =
                                        i18n::string("forwarding.messages.profile_not_found");
                                    cx.notify();
                                    return;
                                }
                                this.set_sidebar_section(super::SidebarSection::PortForwarding, cx);
                                #[cfg(any(feature = "embedded-rdp", feature = "embedded-vnc"))]
                                this.sync_desktop(window, cx);
                                this.controllers.forwarding.update(cx, |controller, cx| {
                                    controller.open_port_forward_panel_for_profile(
                                        &profile_id,
                                        window,
                                        cx,
                                    );
                                });
                                this.remember_active_page_editor_sidebar(Some(
                                    PageEditorSidebarKind::PortForwarding,
                                ));
                            });
                        })
                    {
                        log::debug!("failed to open new port forwarding rule editor: {error:?}");
                    }
                });
            }
        }
    }

    fn handle_snippet_save_request(
        &mut self,
        snippet: crate::ui::contracts::snippets::SnippetSaveSubmission,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .controllers
            .settings
            .read(cx)
            .sync_requires_local_vault_unlock()
        {
            if self.controllers.snippets.read(cx).defer_save(snippet) {
                self.defer_app_command_in_window(DeferredAppCommand::SaveSnippet, window, cx);
            }
            return;
        }

        let controller = self.controllers.snippets.clone();
        controller.update(cx, |controller, cx| {
            controller.commit_snippet_save_request(snippet, window, cx);
        });
    }

    pub(super) fn handle_app_command_in_window(
        &mut self,
        command: &AppCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            AppCommand::VaultUnlockRequested(command) => match command {
                Some(command) => self.defer_app_command_in_window(command.clone(), window, cx),
                None => self.prompt_local_vault_unlock_in_window(window, cx),
            },
            AppCommand::TerminalFocusReportingRequested => {
                self.sync_terminal_focus_reporting(window, cx);
                cx.notify();
            }
            AppCommand::WindowActivationChanged { active } => {
                self.sync_terminal_focus_reporting(window, cx);
                self.refresh_application_runtime_for_window(*active, window, cx);
                if !active {
                    self.finish_any_active_sftp_drag_selection(cx);
                }
                cx.notify();
            }
            AppCommand::TerminalMenuRequested { pane_id, command } => {
                if let Some(pane_id) = pane_id {
                    self.set_active_pane(*pane_id, window, cx);
                }
                match command {
                    TerminalMenuCommand::Copy => {
                        if let Some(tab_id) = self.workspace.workspace.active_tab {
                            let controller = self.controllers.session.clone();
                            controller.update(cx, |controller, cx| {
                                controller.copy_terminal_selection(tab_id, cx);
                            });
                        }
                        window.focus(&self.workspace.workspace.active_pane.terminal_focus, cx);
                        self.sync_terminal_focus_reporting(window, cx);
                    }
                    TerminalMenuCommand::Paste => {
                        if let Some(tab_id) = self.workspace.workspace.active_tab {
                            let controller = self.controllers.session.clone();
                            controller.update(cx, |controller, cx| {
                                controller.paste_terminal_clipboard(tab_id, cx);
                            });
                        }
                        window.focus(&self.workspace.workspace.active_pane.terminal_focus, cx);
                        self.sync_terminal_focus_reporting(window, cx);
                    }
                    TerminalMenuCommand::Split(direction) => {
                        self.split_active_pane(*direction, window, cx)
                    }
                    TerminalMenuCommand::ToggleZoomPane => {
                        let pane_id = self.workspace.workspace.active_pane_id;
                        self.toggle_zoom_pane(pane_id, window, cx);
                    }
                    TerminalMenuCommand::ToggleSyncPanes => {
                        self.toggle_sync_panes(cx);
                    }
                    TerminalMenuCommand::OpenSftp => self.open_sftp_tab_for_session(
                        self.workspace.workspace.active_tab,
                        window,
                        cx,
                    ),
                    TerminalMenuCommand::SyncSftpCwd => {
                        if let Some(tab_id) = self.workspace.workspace.active_tab
                            && let Some(dir) = self
                                .session_tab(tab_id, cx)
                                .and_then(|s| s.current_directory().map(ToOwned::to_owned))
                        {
                            let sftp = self.controllers.sftp.clone();
                            sftp.update(cx, |controller, cx| {
                                controller.navigate_remote_path(tab_id, dir, cx);
                            });
                        }
                    }
                    TerminalMenuCommand::ClosePane => self.close_active_pane(window, cx),
                    TerminalMenuCommand::JumpPreviousCommand => {
                        if let Some(tab_id) = self.workspace.workspace.active_tab {
                            let jumped = self.controllers.session.update(cx, |controller, cx| {
                                controller.jump_terminal_previous_command(tab_id, cx)
                            });
                            if jumped {
                                self.workspace
                                    .workspace
                                    .active_pane
                                    .terminal_pinned_command_id = None;
                                self.workspace
                                    .workspace
                                    .active_pane
                                    .terminal_hovered_command_bar = None;
                                self.touch_terminal_scrollbar_visibility(
                                    self.workspace.workspace.active_pane_id,
                                    cx,
                                );
                                self.sync_terminal_cursor_blink(window, cx);
                            }
                        }
                        window.focus(&self.workspace.workspace.active_pane.terminal_focus, cx);
                        self.sync_terminal_focus_reporting(window, cx);
                    }
                    TerminalMenuCommand::JumpNextCommand => {
                        if let Some(tab_id) = self.workspace.workspace.active_tab {
                            let jumped = self.controllers.session.update(cx, |controller, cx| {
                                controller.jump_terminal_next_command(tab_id, cx)
                            });
                            if jumped {
                                self.workspace
                                    .workspace
                                    .active_pane
                                    .terminal_pinned_command_id = None;
                                self.workspace
                                    .workspace
                                    .active_pane
                                    .terminal_hovered_command_bar = None;
                                self.touch_terminal_scrollbar_visibility(
                                    self.workspace.workspace.active_pane_id,
                                    cx,
                                );
                                self.sync_terminal_cursor_blink(window, cx);
                            }
                        }
                        window.focus(&self.workspace.workspace.active_pane.terminal_focus, cx);
                        self.sync_terminal_focus_reporting(window, cx);
                    }
                    TerminalMenuCommand::CopyCommandOutput(block_id) => {
                        if let Some(tab_id) = self.workspace.workspace.active_tab {
                            self.workspace
                                .workspace
                                .active_pane
                                .terminal_pinned_command_id = None;
                            self.workspace
                                .workspace
                                .active_pane
                                .terminal_hovered_command_bar = None;
                            let controller = self.controllers.session.clone();
                            controller.update(cx, |controller, cx| {
                                controller.copy_terminal_command_output(tab_id, *block_id, cx);
                            });
                        }
                        window.focus(&self.workspace.workspace.active_pane.terminal_focus, cx);
                        self.sync_terminal_focus_reporting(window, cx);
                    }
                    TerminalMenuCommand::DiagnoseCommandWithAi(block_id) => {
                        if let Some(tab_id) = self.workspace.workspace.active_tab
                            && self
                                .workspace
                                .tabs
                                .get(tab_id)
                                .is_some_and(|tab| !tab.is_plain_terminal())
                            && let Some(block) = self
                                .controllers
                                .session
                                .read(cx)
                                .terminal_command_block_by_id(tab_id, *block_id)
                        {
                            self.workspace
                                .workspace
                                .active_pane
                                .terminal_pinned_command_id = None;
                            self.workspace
                                .workspace
                                .active_pane
                                .terminal_hovered_command_bar = None;
                            let prompt = crate::ui::shell::layout::workspace_terminal_commands::format_command_diagnostic_prompt(&block);
                            self.controllers.agent.update(cx, |controller, cx| {
                                controller.diagnose_terminal_command(prompt, window, cx);
                            });
                            cx.notify();
                        }
                    }
                }
            }
            AppCommand::VaultActionRequested(request) => {
                self.handle_local_vault_action_request(request.clone(), window, cx)
            }
            AppCommand::ChatHistoryReopenRequested => {
                if let Err(error) = self
                    .controllers
                    .agent
                    .update(cx, |controller, cx| controller.reopen_chat_history(cx))
                {
                    log::warn!("failed to reopen chat history: {error:?}");
                }
            }
            AppCommand::LocalDataResetRequested => self.start_local_data_reset(window, cx),
            AppCommand::SaveSnippetRequested(snippet) => {
                self.handle_snippet_save_request((**snippet).clone(), window, cx)
            }
            AppCommand::ImportProfilesRequested(source) => {
                let controller = self.controllers.hosts.clone();
                let settings = self.controllers.settings.clone();
                let callback = settings
                    .read(cx)
                    .onboarding_import_callback(settings.clone());
                controller.update(cx, |controller, cx| {
                    controller.import_profiles_from_source(*source, callback, window, cx);
                });
            }
            AppCommand::SessionEventApplied { tab_id, outcome } => {
                if let Some((profile_id, connected_at)) = outcome.connected_profile.clone() {
                    application_state(cx).update(cx, |app, cx| {
                        app.record_connection(profile_id, connected_at, cx);
                    });
                }
                self.handle_session_event_outcome(*tab_id, outcome.clone(), window, cx)
            }
            AppCommand::ProxiesChanged => {
                let proxies = application_state(cx).read(cx).catalog_query().proxies();
                self.controllers.hosts.update(cx, |controller, cx| {
                    controller.replace_proxies_from_application(proxies.clone());
                    controller.refresh_entry_proxy_select(window, cx);
                });
                let proxies = proxies.clone();
                self.controllers.session.update(cx, |controller, cx| {
                    controller.replace_proxies(proxies.clone());
                    cx.notify();
                });
            }
            AppCommand::ManualSyncCompleted(result) => {
                application_state(cx).update(cx, |application, cx| {
                    application.apply_manual_sync_result((**result).clone(), cx);
                });
            }
            AppCommand::TerminalScrolledToBottom(tab_id) => {
                if let Some(pane_id) = self.pane_of_tab(*tab_id) {
                    self.touch_terminal_scrollbar_visibility(pane_id, cx);
                }
                self.sync_terminal_cursor_blink(window, cx);
            }
            _ => self.handle_app_command(command, cx),
        }
        self.sync_window_overlays(window, cx);
    }

    fn handle_app_command(&mut self, command: &AppCommand, cx: &mut Context<Self>) {
        match command {
            AppCommand::KnownHostsChanged | AppCommand::RefreshKnownHosts => {
                let requester =
                    matches!(command, AppCommand::RefreshKnownHosts).then(|| cx.weak_entity());
                application_state(cx).update(cx, |app, cx| {
                    app.refresh_known_hosts(cx, move |cx| {
                        if let Some(requester) = requester {
                            let _ = requester.update(cx, |view, cx| {
                                view.shell.status_message =
                                    i18n::string("trusted.messages.refreshed");
                                cx.notify();
                            });
                        }
                    })
                });
            }
            AppCommand::Feedback(message) => self.shell.status_message = message.clone(),
            AppCommand::RdpClientStarted { profile_id } => {
                let at = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                application_state(cx).update(cx, |app, cx| {
                    app.record_connection(profile_id.clone(), at, cx);
                });
            }
            AppCommand::TabStatusChanged { tab_id, status } => {
                if let Some(mut tab) = self.workspace.tabs.get_mut(*tab_id) {
                    tab.status = status.clone();
                }
            }
            AppCommand::TerminalFocusReportingRequested
            | AppCommand::TerminalScrolledToBottom(_)
            | AppCommand::WindowActivationChanged { .. }
            | AppCommand::TerminalMenuRequested { .. }
            | AppCommand::VaultActionRequested(_)
            | AppCommand::ChatHistoryReopenRequested
            | AppCommand::RdpSessionsChanged
            | AppCommand::LocalDataResetRequested
            | AppCommand::SaveSnippetRequested(_)
            | AppCommand::ImportProfilesRequested(_)
            | AppCommand::SessionEventApplied { .. }
            | AppCommand::ProxiesChanged
            | AppCommand::ManualSyncCompleted(_) => {}
            AppCommand::ManagedKeysChanged(change) => self.handle_managed_keys_change(change, cx),
            AppCommand::SidebarSectionRequested(section) => self.set_sidebar_section(*section, cx),
            AppCommand::SidebarEditorStateChanged(sidebar) => {
                self.remember_active_page_editor_sidebar(*sidebar);
            }
            AppCommand::EnsureSessionSftpRequested(tab_id) => {
                self.ensure_session_side_panel_sftp_tab(*tab_id, cx);
            }
            AppCommand::SessionMonitoringPreferenceChanged(enabled) => {
                self.set_auto_collect_session_monitoring(*enabled, cx)
            }
            AppCommand::AgentModePreferenceChanged(mode) => {
                self.controllers.settings.update(cx, |controller, cx| {
                    controller.persist_agent_mode_preference(*mode, cx);
                });
            }
            AppCommand::PersistSftpBrowserHiddenColumns {
                side,
                hidden_columns,
            } => {
                self.controllers.settings.update(cx, |controller, cx| {
                    controller.persist_sftp_browser_hidden_columns(
                        *side,
                        hidden_columns.clone(),
                        cx,
                    );
                });
            }
            AppCommand::PersistRemotePathFavorites {
                profile_id,
                favorites,
            } => {
                let target = profile_id.clone();
                let desired = favorites.clone();
                let service = crate::ui::application::profile_service(cx);
                let result = crate::ui::application::profile_commit_port(cx).commit(
                    cx,
                    move |mut latest| {
                        let profile = latest
                            .iter_mut()
                            .find(|profile| profile.id == target)
                            .ok_or_else(|| anyhow::anyhow!("missing profile {target}"))?;
                        profile.remote_path_favorites = desired;
                        service.persist_sessions(&latest)?;
                        Ok(latest)
                    },
                );
                let persisted = application_state(cx)
                    .read(cx)
                    .catalog_query()
                    .profile(profile_id)
                    .map(|profile| profile.remote_path_favorites)
                    .unwrap_or_default();
                self.controllers.sftp.update(cx, |controller, cx| {
                    controller.sync_remote_path_favorites(profile_id, &persisted, cx);
                });
                if let Err(error) = result {
                    self.shell.status_message = i18n::string_args(
                        "sftp.messages.remote_favorites_save_failed",
                        &[("error", &error.to_string())],
                    );
                }
            }
            AppCommand::VaultUnlockRequested(command) => match command {
                Some(command) => self.defer_app_command(command.clone(), cx),
                None => self.prompt_local_vault_unlock(cx),
            },
            AppCommand::VaultUnlockCancelled => self.replace_deferred_command(None, cx),
            AppCommand::CredentialsChanged => {
                let controller = self.controllers.settings.clone();
                if let Some(result) = controller.update(cx, |controller, _| {
                    controller.take_local_vault_operation_result()
                }) {
                    self.apply_local_vault_operation_result(result, cx);
                }
            }
            AppCommand::LocaleRefresh => {
                if let Some(window_handle) = cx.active_window()
                    && let Err(error) = window_handle.update(cx, |_, window, cx| {
                        self.refresh_localized_placeholders(window, cx);
                    })
                {
                    log::debug!(
                        "failed to refresh localized placeholders after language change: {error:?}"
                    );
                }
            }
            AppCommand::RebuildApplication => self.schedule_application_rebuild(cx),
            AppCommand::SessionNotificationRequested(notification) => {
                super::super::session::publish_session_notification(notification.clone(), cx);
            }
            AppCommand::OverlayDismissed(snapshot) => self.start_dialog_exit(snapshot.clone(), cx),
            AppCommand::OpenTab(request) => self.handle_tab_open_request(request, cx),
            AppCommand::CloseTab(tab_id) => {
                let tab_id = *tab_id;
                let entity = cx.entity();
                cx.defer(move |cx| {
                    entity.update(cx, |this, cx| {
                        let _ = this.remove_tab_metadata_after_controller_close(tab_id, cx);
                        this.prune_closed_tab_references();
                        cx.notify();
                    });
                });
            }
        }
        cx.notify();
    }

    fn handle_managed_keys_change(&mut self, change: &ManagedKeysChange, cx: &mut Context<Self>) {
        if let ManagedKeysChange::Removed { key_id } = change {
            let key_id_for_commit = key_id.clone();
            let service = crate::ui::application::profile_service(cx);
            let result =
                crate::ui::application::profile_commit_port(cx).commit(cx, move |mut latest| {
                    if super::clear_managed_key_profile_references(&mut latest, &key_id_for_commit)
                    {
                        service.persist_sessions(&latest)?;
                    }
                    Ok(latest)
                });
            self.controllers
                .hosts
                .read(cx)
                .remove_managed_key_from_editor(key_id, cx);
            if let Err(error) = result {
                self.shell.status_message = i18n::string_args(
                    "keychain.messages.removed_locally_session_save_failed",
                    &[("error", &error.to_string())],
                );
            }
        }

        let managed_key_options =
            ManagedKeySelectItem::sorted_items(self.controllers.keychain.read(cx).managed_keys());
        self.controllers.hosts.update(cx, |controller, cx| {
            controller.sync_managed_key_select_in_active_window(managed_key_options, None, cx);
        });
    }

    // There is one unlock dialog per window. Superseding the action must
    // retire the previous request just like cancelling the dialog does.
    pub(in crate::ui::shell) fn replace_deferred_command(
        &mut self,
        command: Option<DeferredAppCommand>,
        cx: &mut Context<Self>,
    ) {
        let previous = std::mem::replace(&mut self.shell.deferred_app_command, command);
        match previous {
            Some(
                DeferredAppCommand::SaveHostProfile | DeferredAppCommand::RevealHostPassword(_),
            ) if !matches!(
                self.shell.deferred_app_command,
                Some(
                    DeferredAppCommand::SaveHostProfile | DeferredAppCommand::RevealHostPassword(_)
                )
            ) =>
            {
                self.controllers
                    .hosts
                    .read(cx)
                    .invalidate_deferred_editor_actions();
            }
            #[cfg(feature = "embedded-vnc")]
            Some(DeferredAppCommand::Session(SessionDeferredCommand::EmbeddedVnc {
                tab_id,
                generation,
                ..
            })) => {
                if let Some((view, _)) = self.vnc_tab(tab_id) {
                    view.update(cx, |view, cx| view.cancel_unlock(generation, cx));
                }
            }
            _ => {}
        }
    }

    fn defer_app_command(&mut self, command: DeferredAppCommand, cx: &mut Context<Self>) {
        self.shell.status_message =
            i18n::string("settings.sync.vault.access_required_error.message");
        self.replace_deferred_command(Some(command), cx);
        self.open_local_vault_passphrase_popup_in_active_window(
            LocalVaultPassphrasePopupMode::PrimaryAction,
            cx,
        );
    }

    fn defer_app_command_in_window(
        &mut self,
        command: DeferredAppCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prompt_local_vault_unlock_for_action(command, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_restore_never_closes_sidebar_editor_drafts() {
        for visible_section in [
            None,
            Some(SidebarSection::Hosts),
            Some(SidebarSection::PortForwarding),
            Some(SidebarSection::Snippets),
            Some(SidebarSection::Keychain),
            Some(SidebarSection::Settings),
        ] {
            assert_eq!(
                sidebar_editor_retention(SidebarSectionTransition::TabRestore, visible_section),
                SidebarEditorRetention::ALL
            );
        }
    }

    #[test]
    fn explicit_navigation_still_closes_editors_outside_the_destination() {
        assert_eq!(
            sidebar_editor_retention(
                SidebarSectionTransition::Navigation,
                Some(SidebarSection::PortForwarding),
            ),
            SidebarEditorRetention {
                host_profile: false,
                port_forwarding: true,
                snippets: false,
                keychain: false,
                known_hosts: false,
            }
        );
        assert_eq!(
            sidebar_editor_retention(
                SidebarSectionTransition::Navigation,
                Some(SidebarSection::Settings),
            ),
            SidebarEditorRetention {
                host_profile: false,
                port_forwarding: false,
                snippets: false,
                keychain: false,
                known_hosts: false,
            }
        );

        assert_eq!(
            sidebar_editor_retention(
                SidebarSectionTransition::Navigation,
                Some(SidebarSection::KnownHosts),
            ),
            SidebarEditorRetention {
                host_profile: false,
                port_forwarding: false,
                snippets: false,
                keychain: false,
                known_hosts: true,
            }
        );
    }
}
