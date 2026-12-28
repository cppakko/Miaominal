use crate::ui::theme::MaterialTheme;
use gpui_kit::{Hsla, rgb};

#[derive(Clone, Copy)]
pub(in crate::ui) struct GroupAccentPalette {
    pub(in crate::ui) accent: u32,
    pub(in crate::ui) on_accent: u32,
    pub(in crate::ui) accent_container: u32,
    pub(in crate::ui) on_accent_container: u32,
}

/// Hash the name so filtering and reordering do not change its accent palette.
pub(in crate::ui) fn group_accent_palette(
    name: &str,
    material: &MaterialTheme,
) -> GroupAccentPalette {
    palette(fnv1a_slot(name), material)
}

/// Use the same tag colors in the profile grid and the host editor.
pub(in crate::ui) fn tag_colors(
    name: &str,
    material: &MaterialTheme,
    surface: Hsla,
) -> (Hsla, Hsla) {
    let palette = tag_accent_palette(name, material);
    let accent: Hsla = rgb(palette.accent).into();
    if material.dark {
        (surface.blend(accent.opacity(0.17)), accent)
    } else {
        let fill: Hsla = rgb(palette.accent_container).into();
        let ink: Hsla = rgb(palette.on_accent_container).into();
        (
            surface.blend(fill.opacity(0.7)),
            ink.blend(accent.opacity(0.55)),
        )
    }
}

/// Tags sit side by side. Use the green tonal family in place of the
/// near-neutral secondary palette to distinguish adjacent badges.
fn tag_accent_palette(name: &str, material: &MaterialTheme) -> GroupAccentPalette {
    match fnv1a_slot(name) {
        1 => {
            let green = material.extended.success;
            GroupAccentPalette {
                accent: green.color,
                on_accent: green.on_color,
                accent_container: green.color_container,
                on_accent_container: green.on_color_container,
            }
        }
        slot => palette(slot, material),
    }
}

fn palette(slot: usize, material: &MaterialTheme) -> GroupAccentPalette {
    let roles = material.roles;

    match slot {
        0 => GroupAccentPalette {
            accent: roles.primary,
            on_accent: roles.on_primary,
            accent_container: roles.primary_container,
            on_accent_container: roles.on_primary_container,
        },
        1 => GroupAccentPalette {
            accent: roles.secondary,
            on_accent: roles.on_secondary,
            accent_container: roles.secondary_container,
            on_accent_container: roles.on_secondary_container,
        },
        2 => GroupAccentPalette {
            accent: roles.tertiary,
            on_accent: roles.on_tertiary,
            accent_container: roles.tertiary_container,
            on_accent_container: roles.on_tertiary_container,
        },
        3 => GroupAccentPalette {
            accent: material.extended.info.color,
            on_accent: material.extended.info.on_color,
            accent_container: material.extended.info.color_container,
            on_accent_container: material.extended.info.on_color_container,
        },
        _ => GroupAccentPalette {
            accent: material.extended.warning.color,
            on_accent: material.extended.warning.on_color,
            accent_container: material.extended.warning.color_container,
            on_accent_container: material.extended.warning.on_color_container,
        },
    }
}

pub(super) fn fnv1a_slot(name: &str) -> usize {
    let mut hash: u64 = 14695981039346656037;
    for byte in name.bytes() {
        let b = if byte.is_ascii_uppercase() {
            byte + 32
        } else {
            byte
        };
        if b.is_ascii_alphanumeric() || !b.is_ascii() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(1099511628211);
        }
    }
    (hash % 5) as usize
}
