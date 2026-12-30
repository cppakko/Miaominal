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
        if old.len() != next.len() {
            return Self::all();
        }
        let mut changes = Self::default();
        for (a, b) in old.iter_mut().zip(next) {
            if a.id != b.id || a.kind != b.kind {
                return Self::all();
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
            if b.is_rdp() {
                changes.rdp = true
            } else if b.is_vnc() {
                changes.vnc = true
            } else {
                return Self::all();
            }
        }
        changes
    }
}

impl ApplicationState {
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
                        persistence::warning("persistence.projection", cx)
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
