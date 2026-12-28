use crate::ui::components::{group_accent::GroupAccentPalette, shell_tokens::space};
use gpui_kit::{
    Div,
    component::{Icon, h_flex},
    div,
    prelude::*,
    rgb,
};
use miaominal_core::profile::ProfileIcon;

mod glyphs;
mod picker;
use glyphs::Glyph;
pub(in crate::ui) use picker::{IconDraft, IconEditor, IconPicker, subscribe_search};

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
pub(in crate::ui) use host_icon;

const SHAPES: [(&str, &str); 4] = [
    ("hexagon", "hosts.icon.hexagon"),
    ("clover", "hosts.icon.clover"),
    ("diamond", "hosts.icon.diamond"),
    ("circle", "hosts.icon.circle"),
];
const COLORS: [(&str, &str); 8] = [
    ("primary", "hosts.icon.primary"),
    ("blue", "hosts.icon.blue"),
    ("teal", "hosts.icon.teal"),
    ("green", "hosts.icon.green"),
    ("amber", "hosts.icon.amber"),
    ("red", "hosts.icon.red"),
    ("tertiary", "hosts.icon.tertiary"),
    ("secondary", "hosts.icon.secondary"),
];

pub(in crate::ui) fn palette(index: usize) -> GroupAccentPalette {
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

pub(in crate::ui) fn shape(index: usize, favorite: bool) -> Icon {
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
pub(in crate::ui) struct ProfileEmblem {
    shape: usize,
    color: usize,
    glyph: &'static Glyph,
    favorite: bool,
    ungrouped_terminal: bool,
}

impl ProfileEmblem {
    pub(in crate::ui) fn resolve(
        custom: Option<&ProfileIcon>,
        favorite: bool,
        (shape, color): (usize, usize),
        fallback: Option<&'static str>,
    ) -> Self {
        let selected = custom.and_then(|v| glyphs::find(&v.glyph));
        let glyph = selected
            .or_else(|| glyphs::find(fallback.unwrap_or("terminal")))
            .expect("automatic profile glyph is bundled");
        ProfileEmblem {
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

    fn choice(self) -> ProfileIcon {
        ProfileIcon {
            shape: SHAPES[self.shape].0.into(),
            color: COLORS[self.color].0.into(),
            glyph: self.glyph.id.into(),
        }
    }
    pub(in crate::ui) fn render(self, size: f32) -> Div {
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
