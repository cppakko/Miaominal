use crate::ui::assets::AppIcon;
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

impl HostMarker {
    // Cycle shape and color independently so the first 15 groups have
    // distinct combinations, even when the filter strip has collapsed.
    pub(in crate::ui::features::hosts) fn palette(self) -> GroupAccentPalette {
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let slot = match self {
            Self::Ungrouped => {
                return GroupAccentPalette {
                    accent: roles.secondary,
                    on_accent: roles.on_secondary,
                    accent_container: roles.secondary_container,
                    on_accent_container: roles.on_secondary_container,
                };
            }
            Self::Group(index) => index % 5,
        };
        let extended = match slot {
            0 => {
                return GroupAccentPalette {
                    accent: roles.primary,
                    on_accent: roles.on_primary,
                    accent_container: roles.primary_container,
                    on_accent_container: roles.on_primary_container,
                };
            }
            1 => material.extended.success,
            2 => {
                return GroupAccentPalette {
                    accent: roles.tertiary,
                    on_accent: roles.on_tertiary,
                    accent_container: roles.tertiary_container,
                    on_accent_container: roles.on_tertiary_container,
                };
            }
            3 => material.extended.warning,
            _ => material.extended.info,
        };
        GroupAccentPalette {
            accent: extended.color,
            on_accent: extended.on_color,
            accent_container: extended.color_container,
            on_accent_container: extended.on_color_container,
        }
    }

    pub(in crate::ui::features::hosts) fn shape(self, favorite: bool) -> Icon {
        let slot = match self {
            Self::Ungrouped if !favorite => return host_icon!("circle"),
            Self::Ungrouped => return host_icon!("circle-cat"),
            Self::Group(index) => index % 3,
        };
        match (slot, favorite) {
            (0, false) => host_icon!("hexagon"),
            (1, false) => host_icon!("clover"),
            (_, false) => host_icon!("diamond"),
            (0, true) => host_icon!("hexagon-cat"),
            (1, true) => host_icon!("clover-cat"),
            (_, true) => host_icon!("diamond-cat"),
        }
    }

    pub(super) fn emblem(self, profile: &SessionProfile, size: f32) -> impl IntoElement {
        self.editor_emblem(
            profile.is_favorite,
            profile.is_telnet(),
            &profile.tags,
            size,
        )
    }

    pub(super) fn editor_emblem(
        self,
        favorite: bool,
        telnet: bool,
        tags: &[String],
        size: f32,
    ) -> impl IntoElement {
        let palette = self.palette();
        let (fill, ink) = if favorite {
            (palette.accent, palette.on_accent)
        } else {
            (palette.accent_container, palette.on_accent_container)
        };
        h_flex()
            .relative()
            .flex_shrink_0()
            .size(space(size))
            .justify_center()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(self.shape(favorite).size(space(size)).text_color(rgb(fill))),
            )
            .when(favorite, |mark| mark.pt(space(2.0)))
            .child(
                host_glyph(telnet, tags, self)
                    .size(space(size * 0.54))
                    .text_color(rgb(ink)),
            )
    }
}

// Only use explicit tags for the role. Neither the host name nor its address
// needs to follow a convention to get a consistent group marker.
fn host_glyph(telnet: bool, tags: &[String], marker: HostMarker) -> Icon {
    if telnet {
        return Icon::new(AppIcon::Radio);
    }
    for tag in tags {
        match tag.trim().to_ascii_lowercase().as_str() {
            "database" | "db" | "mysql" | "postgresql" | "postgres" | "数据库" => {
                return host_icon!("database");
            }
            "docker" | "container" | "k8s" | "容器" => return host_icon!("box"),
            "backup" | "archive" | "备份" => return host_icon!("archive"),
            "ci" | "runner" | "build" | "构建" => return host_icon!("terminal"),
            "redis" | "cache" | "缓存" => return host_icon!("layers"),
            "monitor" | "grafana" | "监控" => return host_icon!("activity"),
            "network" | "gateway" | "kong" | "网关" => return host_icon!("network"),
            _ => {}
        }
    }
    if marker == HostMarker::Ungrouped {
        crate::ui::assets::terminal_icon()
    } else {
        host_icon!("server")
    }
}
