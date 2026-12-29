use super::*;
use crate::ui::contracts::search::{SearchEntry, SearchKind, SearchTarget};
use crate::ui::features::search::{SearchContextMenuBuilder, SearchEvent};
use crate::ui::i18n;
use gpui_kit::component::menu::PopupMenu;

/// Runs a result-menu action that leaves the search: close the results and
/// release the field first, so the destination is visible and keeps focus.
fn leave_search(
    view: &gpui_kit::WeakEntity<AppView>,
    window: &mut Window,
    cx: &mut App,
    action: impl FnOnce(&mut AppView, &mut Window, &mut Context<AppView>),
) {
    let Some(view) = view.upgrade() else {
        return;
    };
    let search = view.read(cx).shell.search.clone();
    search.update(cx, |search, cx| search.release_focus(window, cx));
    view.update(cx, |this, cx| {
        action(this, window, cx);
        cx.notify();
    });
}

impl AppView {
    /// Result menus reuse each page's own context menu, so a right-click on a
    /// search result offers exactly what a right-click on the item would.
    pub(super) fn search_context_menu_builder(
        view: gpui_kit::WeakEntity<Self>,
    ) -> SearchContextMenuBuilder {
        std::rc::Rc::new(move |target, menu: PopupMenu, _window, cx| {
            let Some(app) = view.upgrade() else {
                return menu;
            };
            let controllers = &app.read(cx).controllers;
            match target {
                SearchTarget::Host(profile_id)
                | SearchTarget::Rdp(profile_id)
                | SearchTarget::Vnc(profile_id) => {
                    let hosts = controllers.hosts.clone();
                    let (connect, edit, sftp, port_forwarding) =
                        (view.clone(), view.clone(), view.clone(), view.clone());
                    hosts.read(cx).build_search_context_menu(
                        hosts.clone(),
                        menu,
                        profile_id,
                        move |id, window, cx| {
                            leave_search(&connect, window, cx, |this, _, cx| {
                                this.controllers.hosts.update(cx, |controller, cx| {
                                    if let Some(index) = controller.profile_index(&id) {
                                        controller.request_session_at_profile_index(index, cx);
                                    }
                                });
                            })
                        },
                        move |id, window, cx| {
                            leave_search(&edit, window, cx, |this, _, cx| {
                                this.set_sidebar_section(SidebarSection::Hosts, cx);
                                this.controllers.hosts.update(cx, |controller, cx| {
                                    if let Some(index) = controller.profile_index(&id) {
                                        controller.request_profile_editor_at_index(index, cx);
                                    }
                                });
                            })
                        },
                        move |id, window, cx| {
                            leave_search(&sftp, window, cx, |this, _, cx| {
                                this.controllers.hosts.update(cx, |controller, cx| {
                                    if let Some(index) = controller.profile_index(&id) {
                                        controller.request_sftp_at_profile_index(index, cx);
                                    }
                                });
                            })
                        },
                        move |id, window, cx| {
                            leave_search(&port_forwarding, window, cx, |this, _, cx| {
                                this.controllers.hosts.update(cx, |controller, cx| {
                                    if let Some(index) = controller.profile_index(&id) {
                                        controller
                                            .request_port_forwarding_at_profile_index(index, cx);
                                    }
                                });
                            })
                        },
                    )
                }
                SearchTarget::Key(key_id) => {
                    let keychain = controllers.keychain.clone();
                    keychain
                        .read(cx)
                        .build_search_context_menu(keychain.clone(), menu, key_id)
                }
                SearchTarget::Forward { profile, rule } => {
                    let forwarding = controllers.forwarding.clone();
                    let edit = view.clone();
                    forwarding.read(cx).build_search_context_menu(
                        forwarding.clone(),
                        menu,
                        profile,
                        rule,
                        move |profile, rule, window, cx| {
                            leave_search(&edit, window, cx, |this, window, cx| {
                                this.set_sidebar_section(SidebarSection::PortForwarding, cx);
                                crate::ui::features::forwarding::ForwardingController::request_rule_edit(&this.controllers.forwarding,profile,rule,window,cx);
                            })
                        },
                    )
                }
                // These pages have no item menu; their results only activate.
                SearchTarget::Snippet(_)
                | SearchTarget::Trust { .. }
                | SearchTarget::Setting(_) => menu,
            }
        })
    }

    pub(super) fn handle_management_search_event(
        &mut self,
        event: &SearchEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SearchEvent::QueryChanged(query) => {
                if let Some(mut tab) = self
                    .shell
                    .search_tab
                    .and_then(|id| self.workspace.tabs.get_mut(id))
                {
                    tab.set_management_query(query.clone());
                } else {
                    self.shell.unattached_search_query = query.clone();
                }
            }
            SearchEvent::Activate(target) => {
                // Resolve again at activation: an open result may have been deleted elsewhere.
                match target {
                    SearchTarget::Setting(id) => {
                        if let Some(destination) =
                            crate::ui::features::settings::search_destination(id)
                        {
                            self.navigate_to_settings_destination(destination, cx);
                        }
                    }
                    SearchTarget::Vnc(_id) => {
                        #[cfg(feature = "embedded-vnc")]
                        self.open_vnc_profile(
                            miaominal_services::embedded_vnc::DesktopSource::ssh(_id),
                            None,
                            VncOpen::Shortcut,
                            window,
                            cx,
                        );
                    }
                    SearchTarget::Rdp(id) => {
                        self.controllers
                            .session
                            .update(cx, |controller, cx| controller.open_rdp_launch(id, cx));
                    }
                    SearchTarget::Host(id) => {
                        self.controllers.hosts.update(cx, |controller, cx| {
                            if let Some(index) = controller.profile_index(id) {
                                controller.request_session_at_profile_index(index, cx);
                            }
                        })
                    }
                    SearchTarget::Key(id) => {
                        if self
                            .controllers
                            .keychain
                            .read(cx)
                            .managed_keys()
                            .iter()
                            .any(|key| &key.id == id)
                        {
                            self.set_sidebar_section(SidebarSection::Keychain, cx);
                            self.controllers.keychain.update(cx, |controller, cx| {
                                controller.request_managed_key_rename(id, window, cx)
                            });
                        }
                    }
                    SearchTarget::Snippet(id) => {
                        if self
                            .controllers
                            .snippets
                            .read(cx)
                            .snippets()
                            .iter()
                            .any(|snippet| &snippet.id == id)
                        {
                            self.set_sidebar_section(SidebarSection::Snippets, cx);
                            crate::ui::features::snippets::SnippetsController::request_snippet_edit(
                                &self.controllers.snippets,
                                id.clone(),
                                window,
                                cx,
                            );
                        }
                    }
                    SearchTarget::Forward { profile, rule } => {
                        let exists =
                            self.controllers
                                .hosts
                                .read(cx)
                                .profiles()
                                .iter()
                                .any(|host| {
                                    &host.id == profile
                                        && host.is_ssh()
                                        && host
                                            .port_forwarding_rules
                                            .iter()
                                            .any(|item| &item.id == rule)
                                });
                        if exists {
                            self.set_sidebar_section(SidebarSection::PortForwarding, cx);
                            crate::ui::features::forwarding::ForwardingController::request_rule_edit(&self.controllers.forwarding,profile.clone(),rule.clone(),window,cx);
                        }
                    }
                    SearchTarget::Trust {
                        host,
                        port,
                        fingerprint,
                    } => {
                        if self
                            .controllers
                            .trusted_hosts
                            .read(cx)
                            .search_snapshot()
                            .iter()
                            .any(|item| {
                                &item.host == host
                                    && item.port == *port
                                    && &item.fingerprint == fingerprint
                            })
                        {
                            self.set_sidebar_section(SidebarSection::KnownHosts, cx);
                            self.controllers.trusted_hosts.update(cx, |controller, cx| {
                                controller.select_trusted_known_host(
                                    host.clone(),
                                    *port,
                                    fingerprint.clone(),
                                    cx,
                                );
                                controller.focus_details(window, cx);
                            });
                        }
                    }
                }
                cx.notify();
            }
        }
    }
    pub(super) fn sync_management_search(
        &mut self,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab_id = self.workspace.active_topbar_tab.filter(|id| {
            self.workspace
                .tabs
                .get(*id)
                .is_some_and(|tab| tab.is_hosts())
        });
        if visible && self.shell.search_tab != tab_id {
            let query = tab_id
                .and_then(|id| self.workspace.tabs.get(id))
                .map(|tab| tab.management_query().to_owned())
                .unwrap_or_else(|| self.shell.unattached_search_query.clone());
            self.shell.search_tab = tab_id;
            self.shell
                .search
                .update(cx, |search, cx| search.load_query(query, window, cx));
        }
        if !visible && self.shell.search.read(cx).results_mounted() {
            self.shell
                .search
                .update(cx, |search, cx| search.dismiss(false, window, cx));
        }
        if self.shell.search_generation == Some(self.application_generations) {
            return;
        }
        self.shell.search_generation = Some(self.application_generations);
        let mut entries = Vec::new();
        for profile in self.controllers.hosts.read(cx).profiles().iter() {
            let (category, protocol) = if profile.is_local() {
                (
                    i18n::string("hosts.home.local"),
                    "local terminal shell 本地终端",
                )
            } else if profile.is_telnet() {
                (format!("Telnet · {}", profile.summary()), "telnet")
            } else if profile.is_vnc() {
                (
                    format!("VNC · {}", profile.summary()),
                    "vnc rfb remote desktop 远程桌面",
                )
            } else if profile.is_rdp() {
                (
                    format!("RDP · {}", profile.summary()),
                    SearchEntry::RDP_TERMS,
                )
            } else {
                (profile.summary(), "ssh sftp")
            };
            let entry = SearchEntry::new(
                format!("host:{}", profile.id),
                SearchKind::Host,
                profile.connection_label(),
                category,
                format!(
                    "{} {} {} {} {protocol}",
                    profile.host,
                    profile.username,
                    profile.group,
                    profile.tags.join(" ")
                ),
                SearchTarget::Host(profile.id.clone()),
            )
            .with_recent(profile.last_connected_at);
            if !profile.is_ssh() {
                // Saved desktops have a single primary action and no SSH tools.
                entries.push(entry);
                continue;
            }
            entries.push(entry.with_remote_desktop());
            for rule in &profile.port_forwarding_rules {
                entries.push(SearchEntry::new(
                    format!("forward:{}:{}", profile.id, rule.id),
                    SearchKind::Forward,
                    if rule.label.is_empty() {
                        format!("{}:{}", rule.listen_host, rule.listen_port)
                    } else {
                        rule.label.clone()
                    },
                    profile.name.clone(),
                    format!(
                        "{:?} {} {} {} {}",
                        rule.kind,
                        rule.listen_host,
                        rule.listen_port,
                        rule.target_host,
                        rule.target_port
                    ),
                    SearchTarget::Forward {
                        profile: profile.id.clone(),
                        rule: rule.id.clone(),
                    },
                ));
            }
        }
        for key in self.controllers.keychain.read(cx).managed_keys() {
            entries.push(SearchEntry::new(
                format!("key:{}", key.id),
                SearchKind::Key,
                key.name.clone(),
                key.algorithm.clone(),
                key.id.clone(),
                SearchTarget::Key(key.id.clone()),
            ));
        }
        for snippet in self.controllers.snippets.read(cx).snippets() {
            entries.push(SearchEntry::new(
                format!("snippet:{}", snippet.id),
                SearchKind::Snippet,
                snippet.description.clone(),
                snippet.package.clone(),
                format!("{} {}", snippet.language, snippet.script),
                SearchTarget::Snippet(snippet.id),
            ));
        }
        for item in self.controllers.trusted_hosts.read(cx).search_snapshot() {
            entries.push(SearchEntry::new(
                format!("trust:{}:{}:{}", item.host, item.port, item.fingerprint),
                SearchKind::Trust,
                item.host.clone(),
                item.algorithm.clone(),
                format!("{} {}", item.port, item.fingerprint),
                SearchTarget::Trust {
                    host: item.host,
                    port: item.port,
                    fingerprint: item.fingerprint,
                },
            ));
        }
        entries.extend(crate::ui::features::settings::search_entries());
        self.shell.search.update(cx, |search, cx| {
            search.set_entries(entries);
            cx.notify();
        });
    }
}
