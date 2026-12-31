//! Settings routes are independent of the order in which editors are built.
use super::{SettingsDestination, SettingsGroupId as Group, SettingsPageId as Page, search};

pub(super) const PAGES: [Page; 8] = [
    Page::Appearance,
    Page::Connections,
    Page::OpenSshIntegration,
    Page::KeyBindings,
    Page::AiProviders,
    Page::Sync,
    Page::Vault,
    Page::About,
];

pub(super) struct Section {
    pub title: &'static str,
    pub groups: &'static [Group],
}

impl Page {
    pub(super) fn sections(self) -> &'static [Section] {
        match self {
            Self::Appearance => &[
                Section {
                    title: "settings.appearance.theme_group.title",
                    groups: &[Group::Theme],
                },
                Section {
                    title: "settings.appearance.typography_group.title",
                    groups: &[Group::Typography],
                },
                Section {
                    title: "settings.appearance.language_group.title",
                    groups: &[Group::Language],
                },
            ],
            Self::Connections => &[
                Section {
                    title: "settings.navigation.ssh",
                    groups: &[Group::SshNetwork, Group::Monitoring],
                },
                Section {
                    title: "settings.navigation.hosts",
                    groups: &[Group::RecentConnections, Group::Tabs],
                },
                Section {
                    title: "settings.navigation.desktop",
                    groups: &[
                        Group::Rdp,
                        #[cfg(feature = "embedded-vnc")]
                        Group::Vnc,
                    ],
                },
                Section {
                    title: "settings.navigation.import",
                    groups: &[Group::Proxies, Group::Import],
                },
            ],
            _ => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Route {
    pub page: Page,
    pub section: usize,
}

impl Route {
    pub fn resolve(destination: SettingsDestination) -> Option<(Self, Option<&'static str>)> {
        let (page, group, key) = match destination {
            SettingsDestination::Sync => {
                return Some((
                    Self {
                        page: Page::Sync,
                        section: 0,
                    },
                    None,
                ));
            }
            SettingsDestination::SshBridgeSecurity => (
                Page::OpenSshIntegration,
                Group::SshBridgeSecurityPending,
                search::group_title(Group::SshBridgeSecurityPending),
            ),
            SettingsDestination::SearchItem(key) => {
                let (page, group) = search::search_destination(key)?;
                (page, group, key)
            }
        };
        let section = if page.sections().is_empty() {
            0
        } else {
            page.sections()
                .iter()
                .position(|s| s.groups.contains(&group))?
        };
        Some((Self { page, section }, Some(key)))
    }

    pub fn section(self) -> Option<&'static Section> {
        self.page.sections().get(self.section)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Selection {
    pub page: Page,
    pub collapsed: bool,
    remembered: [usize; PAGES.len()],
}

impl Selection {
    pub fn new() -> Self {
        Self {
            page: Page::Appearance,
            collapsed: false,
            remembered: [0; PAGES.len()],
        }
    }
    pub fn route(self, page: Page) -> Route {
        Route {
            page,
            section: self.remembered[page as usize],
        }
    }
    pub fn select(&mut self, route: Route) {
        self.page = route.page;
        self.remembered[route.page as usize] = route.section;
        self.collapsed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::contracts::search::SearchTarget;

    #[test]
    fn all_catalog_destinations_resolve_by_key_including_optional_groups() {
        for entry in search::search_entries() {
            let SearchTarget::Setting(key) = *entry.target() else {
                panic!()
            };
            let (page, group) = search::search_destination(key).unwrap();
            let (route, mark) = Route::resolve(SettingsDestination::SearchItem(key)).unwrap();
            assert_eq!(route.page, page);
            assert_eq!(mark, Some(key));
            if !page.sections().is_empty() {
                assert_eq!(
                    page.sections()
                        .iter()
                        .filter(|s| s.groups.contains(&group))
                        .count(),
                    1
                );
                assert!(route.section().unwrap().groups.contains(&group));
            }
        }
        assert!(Route::resolve(SettingsDestination::SearchItem("deleted-setting")).is_none());
    }

    #[test]
    fn shell_destinations_preserve_the_pending_group_and_sync_page() {
        let (route, mark) = Route::resolve(SettingsDestination::SshBridgeSecurity).unwrap();
        assert_eq!(route.page, Page::OpenSshIntegration);
        assert_eq!(
            mark,
            Some("settings.openssh_integration.security_pending_group.title")
        );
        assert_eq!(
            Route::resolve(SettingsDestination::Sync),
            Some((
                Route {
                    page: Page::Sync,
                    section: 0
                },
                None
            ))
        );
    }

    #[test]
    fn each_branch_remembers_its_child_when_reopened() {
        let mut nav = Selection::new();
        let text = Route::resolve(SettingsDestination::SearchItem(
            "settings.appearance.interface_font_size.label",
        ))
        .unwrap()
        .0;
        let host = Route::resolve(SettingsDestination::SearchItem(
            "settings.connections.last_tab_close_behavior.label",
        ))
        .unwrap()
        .0;
        nav.select(text);
        nav.select(host);
        nav.select(nav.route(Page::Appearance));
        assert_eq!(nav.route(nav.page), text);
        assert_eq!(nav.route(Page::Connections), host);
        assert_eq!(
            text.section().unwrap().title,
            "settings.appearance.typography_group.title"
        );
        assert_eq!(host.section().unwrap().title, "settings.navigation.hosts");
    }
}
