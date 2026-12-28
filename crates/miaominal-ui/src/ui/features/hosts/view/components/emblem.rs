use crate::ui::components::{
    group_accent::GroupAccentPalette,
    profile_icon::{ProfileEmblem, palette, shape},
};
use crate::ui::features::hosts::HostsController;
use gpui_kit::{App, component::Icon};
use miaominal_core::profile::{ProfileIcon, ProfileKind, SessionProfile};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui::features::hosts) enum HostMarker {
    #[default]
    Ungrouped,
    Group(usize),
}

impl HostMarker {
    fn defaults(self) -> (usize, usize) {
        match self {
            Self::Ungrouped => (3, 7),
            Self::Group(i) => (i % 3, [0, 3, 6, 4, 1][i % 5]),
        }
    }

    pub(in crate::ui::features::hosts) fn palette(self) -> GroupAccentPalette {
        palette(self.defaults().1)
    }

    pub(in crate::ui::features::hosts) fn shape(self, favorite: bool) -> Icon {
        shape(self.defaults().0, favorite)
    }

    pub(in crate::ui::features::hosts) fn for_profile(
        self,
        profile: &SessionProfile,
    ) -> ProfileEmblem {
        self.resolve(
            profile.icon.as_ref(),
            profile.is_favorite,
            profile.kind,
            &profile.tags,
        )
    }

    pub(in crate::ui::features::hosts) fn resolve(
        self,
        custom: Option<&ProfileIcon>,
        favorite: bool,
        kind: ProfileKind,
        tags: &[String],
    ) -> ProfileEmblem {
        ProfileEmblem::resolve(
            custom,
            favorite,
            self.defaults(),
            host_glyph(kind, tags, self),
        )
    }
}

impl HostsController {
    pub(in crate::ui::features::hosts) fn draft_emblem(
        &self,
        favorite: bool,
        cx: &App,
    ) -> ProfileEmblem {
        let forms = self.host_editor_forms_state().borrow();
        let group = self.group_value(cx);
        let marker = if group.is_empty() || forms.profile_kind == ProfileKind::Local {
            HostMarker::Ungrouped
        } else {
            let profiles = self.profiles();
            let distinct = profiles
                .iter()
                .filter(|p| !p.is_local())
                .map(|p| p.group.trim())
                .take_while(|name| *name != group)
                .filter(|name| !name.is_empty())
                .collect::<std::collections::HashSet<_>>();
            HostMarker::Group(distinct.len())
        };
        marker.resolve(
            forms.icon.custom.as_ref(),
            forms.icon.favorite.unwrap_or(favorite),
            forms.profile_kind,
            &forms.tags.read(cx).value(cx),
        )
    }
}

// Only use explicit tags for the role. Neither the host name nor its address
// needs to follow a convention to get a consistent group marker.
fn host_glyph(kind: ProfileKind, tags: &[String], marker: HostMarker) -> Option<&'static str> {
    match kind {
        ProfileKind::Telnet => return Some("radio"),
        ProfileKind::Rdp => return Some("windows"),
        _ => {}
    }
    for tag in tags {
        return Some(match tag.trim().to_ascii_lowercase().as_str() {
            "database" | "db" | "mysql" | "postgresql" | "postgres" | "数据库" => "database",
            "docker" | "container" | "k8s" | "容器" => "box",
            "backup" | "archive" | "备份" => "archive",
            "ci" | "runner" | "build" | "构建" => "terminal",
            "redis" | "cache" | "缓存" => "layers",
            "monitor" | "grafana" | "监控" => "activity",
            "network" | "gateway" | "kong" | "网关" => "network",
            _ => continue,
        });
    }
    (marker != HostMarker::Ungrouped).then_some("server")
}
