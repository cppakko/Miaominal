use crate::ui::components::group_accent::GroupAccentPalette;
use crate::ui::components::shell_tokens::space;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::{IntoElement, div, prelude::*, rgb};
use miaominal_core::profile::SessionProfile;

macro_rules! host_icon {
    ($name:literal) => {
        Icon::default().data(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/ui/assets/hosts/",
            $name,
            ".svg"
        )))
    };
}
pub(in crate::ui::features::hosts) use host_icon;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui::features::hosts) enum HostMarker {
    #[default]
    Ungrouped,
    Group(usize),
}

use super::glyphs::{self, Glyph};
use crate::ui::features::hosts::HostsController;
use gpui_kit::App;
use miaominal_core::profile::ProfileIcon;

pub(super) const SHAPES: [(&str, &str); 4] = [
    ("hexagon", "hosts.icon.hexagon"),
    ("clover", "hosts.icon.clover"),
    ("diamond", "hosts.icon.diamond"),
    ("circle", "hosts.icon.circle"),
];
pub(super) const COLORS: [(&str, &str); 8] = [
    ("primary", "hosts.icon.primary"),
    ("blue", "hosts.icon.blue"),
    ("teal", "hosts.icon.teal"),
    ("green", "hosts.icon.green"),
    ("amber", "hosts.icon.amber"),
    ("red", "hosts.icon.red"),
    ("tertiary", "hosts.icon.tertiary"),
    ("secondary", "hosts.icon.secondary"),
];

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
    ) -> HostEmblem {
        self.resolve(
            profile.icon.as_ref(),
            profile.is_favorite,
            profile.is_telnet(),
            &profile.tags,
        )
    }

    pub(in crate::ui::features::hosts) fn resolve(
        self,
        custom: Option<&ProfileIcon>,
        favorite: bool,
        telnet: bool,
        tags: &[String],
    ) -> HostEmblem {
        let (shape, color) = self.defaults();
        let selected = custom.and_then(|v| glyphs::find(&v.glyph));
        let fallback = host_glyph(telnet, tags, self);
        let glyph = selected
            .or_else(|| glyphs::find(fallback.unwrap_or("terminal")))
            .expect("automatic host glyph is bundled");
        HostEmblem {
            shape: custom
                .and_then(|v| SHAPES.iter().position(|s| s.0 == v.shape))
                .unwrap_or(shape),
            color: custom
                .and_then(|v| COLORS.iter().position(|c| c.0 == v.color))
                .unwrap_or(color),
            glyph,
            favorite,
            ungrouped_terminal: selected.is_none() && fallback.is_none(),
        }
    }
}

impl HostsController {
    pub(in crate::ui::features::hosts) fn draft_emblem(
        &self,
        favorite: bool,
        cx: &App,
    ) -> HostEmblem {
        let forms = self.host_editor_forms_state().borrow();
        let group = self.group_value(cx);
        let marker = if group.is_empty()
            || forms.profile_kind == miaominal_core::profile::ProfileKind::Local
        {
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
            forms.profile_kind == miaominal_core::profile::ProfileKind::Telnet,
            &forms.tags.read(cx).value(cx),
        )
    }
}

pub(super) fn palette(index: usize) -> GroupAccentPalette {
    let theme = miaominal_settings::current_theme().material;
    let roles = theme.roles;
    let role = match index {
        0 => {
            return GroupAccentPalette {
                accent: roles.primary,
                on_accent: roles.on_primary,
                accent_container: roles.primary_container,
                on_accent_container: roles.on_primary_container,
            };
        }
        1 => theme.extended.info,
        2 => {
            // Dedicated teal swatch between the theme's blue and green roles.
            let (accent, on_accent, accent_container, on_accent_container) = if theme.dark {
                (0x64dbc9, 0x003732, 0x00534f, 0xaaf7ed)
            } else {
                (0x007c77, 0xffffff, 0xa0f2e4, 0x003e39)
            };
            return GroupAccentPalette {
                accent,
                on_accent,
                accent_container,
                on_accent_container,
            };
        }
        3 => theme.extended.success,
        4 => theme.extended.warning,
        5 => {
            return GroupAccentPalette {
                accent: roles.error,
                on_accent: roles.on_error,
                accent_container: roles.error_container,
                on_accent_container: roles.on_error_container,
            };
        }
        6 => {
            return GroupAccentPalette {
                accent: roles.tertiary,
                on_accent: roles.on_tertiary,
                accent_container: roles.tertiary_container,
                on_accent_container: roles.on_tertiary_container,
            };
        }
        _ => {
            return GroupAccentPalette {
                accent: roles.secondary,
                on_accent: roles.on_secondary,
                accent_container: roles.secondary_container,
                on_accent_container: roles.on_secondary_container,
            };
        }
    };
    GroupAccentPalette {
        accent: role.color,
        on_accent: role.on_color,
        accent_container: role.color_container,
        on_accent_container: role.on_color_container,
    }
}

pub(super) fn shape(index: usize, favorite: bool) -> Icon {
    match (index, favorite) {
        (0, false) => host_icon!("hexagon"),
        (1, false) => host_icon!("clover"),
        (2, false) => host_icon!("diamond"),
        (0, true) => host_icon!("hexagon-cat"),
        (1, true) => host_icon!("clover-cat"),
        (2, true) => host_icon!("diamond-cat"),
        (_, false) => host_icon!("circle"),
        (_, true) => host_icon!("circle-cat"),
    }
}

#[derive(Clone, Copy)]
pub(in crate::ui::features::hosts) struct HostEmblem {
    pub(super) shape: usize,
    pub(super) color: usize,
    pub(super) glyph: &'static Glyph,
    pub(super) favorite: bool,
    ungrouped_terminal: bool,
}

impl HostEmblem {
    pub(super) fn choice(self) -> ProfileIcon {
        ProfileIcon {
            shape: SHAPES[self.shape].0.into(),
            color: COLORS[self.color].0.into(),
            glyph: self.glyph.id.into(),
        }
    }
    pub(in crate::ui::features::hosts) fn render(self, size: f32) -> impl IntoElement {
        let palette = palette(self.color);
        let (fill, ink) = if self.favorite {
            (palette.accent, palette.on_accent)
        } else {
            (palette.accent_container, palette.on_accent_container)
        };
        let glyph = if self.ungrouped_terminal {
            crate::ui::assets::terminal_icon()
        } else {
            (self.glyph.icon)()
        };
        h_flex()
            .relative()
            .flex_shrink_0()
            .size(space(size))
            .justify_center()
            .child(
                div().absolute().inset_0().child(
                    shape(self.shape, self.favorite)
                        .size(space(size))
                        .text_color(rgb(fill)),
                ),
            )
            .when(self.favorite, |mark| mark.pt(space(2.)))
            .child(glyph.size(space(size * 0.54)).text_color(rgb(ink)))
    }
}

// Only use explicit tags for the role. Neither the host name nor its address
// needs to follow a convention to get a consistent group marker.
fn host_glyph(telnet: bool, tags: &[String], marker: HostMarker) -> Option<&'static str> {
    if telnet {
        return Some("radio");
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
