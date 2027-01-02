use super::*;
use std::sync::atomic::Ordering;

#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct Refresh {
    ssh: bool,
    forwards: bool,
    rdp: bool,
    vnc: bool,
}
impl Refresh {
    pub(super) fn all() -> Self {
        Self {
            ssh: true,
            forwards: true,
            rdp: true,
            vnc: true,
        }
    }
    pub(super) fn between(mut old: Vec<SessionProfile>, next: &[SessionProfile]) -> Self {
        let mut changes = Self::default();
        // Adding/removing a desktop target does not change the generated SSH routes.
        let mut prior = old
            .iter_mut()
            .map(|p| (p.id.clone(), p))
            .collect::<std::collections::HashMap<_, _>>();
        for b in next {
            let Some(a) = prior.remove(&b.id) else {
                changes.include(b);
                continue;
            };
            if a.kind != b.kind {
                changes.include(a);
                changes.include(b);
                continue;
            }
            a.is_favorite = b.is_favorite;
            a.edit_shortcut = b.edit_shortcut;
            a.remote_path_favorites.clone_from(&b.remote_path_favorites);
            a.last_connected_at = b.last_connected_at;
            if a.port_forwarding_rules != b.port_forwarding_rules {
                changes.forwards = true;
                a.port_forwarding_rules.clone_from(&b.port_forwarding_rules);
            }
            if a == b {
                continue;
            }
            changes.include(b);
        }
        for a in prior.values() {
            changes.include(a);
        }
        changes
    }
    fn include(&mut self, p: &SessionProfile) {
        if p.is_rdp() {
            self.rdp = true;
        } else if p.is_vnc() {
            self.vnc = true;
        } else if p.is_ssh() {
            *self = Self::all();
        }
    }
}

impl ApplicationState {
    pub(crate) fn retry_open_ssh_projection(&self, cx: &mut Context<Self>) -> bool {
        if !self.persistence.suspended() {
            self.refresh_connection_catalog_services(
                Refresh {
                    ssh: true,
                    ..Default::default()
                },
                cx,
            );
            true
        } else {
            false
        }
    }
    pub(super) fn refresh_connection_catalog_services(
        &self,
        changes: Refresh,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "embedded-vnc")]
        if changes.vnc {
            self.services
                .vnc_service
                .replace_catalogs(self.catalog.profiles(), self.catalog.proxies());
        }
        if changes.rdp {
            self.services
                .rdp_service
                .replace_catalogs(self.catalog.profiles(), self.catalog.proxies());
        }
        if changes.forwards {
            self.services
                .port_forward_manager
                .replace_catalogs(self.catalog.profiles(), self.catalog.proxies());
        }
        if changes.ssh {
            let integration = self.services.open_ssh_integration_service.clone();
            let profiles = self.catalog.profiles();
            let proxies = self.catalog.proxies();
            let version = self.projection_version.clone();
            let current = version.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
            self.persistence.follow_up(
                cx,
                false,
                move || {
                    if current == version.load(Ordering::Relaxed) {
                        integration.refresh(profiles, proxies)?;
                    }
                    Ok(())
                },
                |result, cx| {
                    if result.is_err() {
                        use crate::ui::components::notifications::*;
                        publish_app_notification(
                            AppNotification::new(
                                AppNotificationTone::Warning,
                                AppNotificationPriority::High,
                                i18n::string("persistence.projection"),
                                String::new(),
                            )
                            .stable_id("persistence.projection".to_string())
                            .structured_action(
                                AppNotificationAction::RetryOpenSshProjection,
                                i18n::string("persistence.retry"),
                            ),
                            cx,
                        );
                    }
                    result
                },
            );
        }
    }
}

#[test]
fn only_routes_and_rules_refresh_services() {
    let old = SessionProfile::blank("id", 1);
    let mut next = old.clone();
    next.is_favorite = true;
    next.edit_shortcut = true;
    next.remote_path_favorites.push("/var".into());
    next.last_connected_at = Some(11);
    assert_eq!(
        Refresh::between(vec![old.clone()], &[next.clone()]),
        Refresh::default()
    );
    next.host = "changed".into();
    assert_eq!(Refresh::between(vec![old], &[next]), Refresh::all());
}

#[test]
fn desktop_only_insert_and_delete_skip_ssh() {
    let vnc = SessionProfile::blank_vnc("vnc", 1);
    let expected = Refresh {
        vnc: true,
        ..Default::default()
    };
    assert_eq!(
        Refresh::between(vec![], std::slice::from_ref(&vnc)),
        expected
    );
    assert_eq!(Refresh::between(vec![vnc], &[]), expected);
}
