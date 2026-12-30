use super::*;
use crate::ui::components::md3_switch;
use miaominal_core::{profile::RdpProfile, rdp::*};

fn change(owner: &Entity<HostsController>, cx: &mut App, edit: impl FnOnce(&mut RdpPreferences)) {
    owner.update(cx, |owner, cx| {
        owner.invalidate_deferred_editor_actions();
        let mut forms = owner.host_editor_forms_mut();
        let defaults = defaults(&forms.rdp_route);
        edit(forms.rdp_route.desktop.get_or_insert(defaults));
        cx.notify();
    });
}

pub(super) fn embedded(route: &RdpProfile) -> bool {
    crate::ui::contracts::preferences::use_embedded_rdp(
        route.open_mode,
        miaominal_settings::current_settings().embed_rdp,
    )
}

fn defaults(route: &RdpProfile) -> RdpPreferences {
    if embedded(route) {
        RdpPreferences::default()
    } else {
        RdpPreferences::external_defaults()
    }
}

fn toggle(
    owner: &Entity<HostsController>,
    key: &'static str,
    checked: bool,
    disabled: bool,
    set: fn(&mut RdpPreferences, bool),
) -> impl IntoElement {
    let owner = owner.clone();
    let label = i18n::string(key);
    h_flex()
        .w_full()
        .justify_between()
        .child(drawer::subtitle(label.clone()))
        .child(
            md3_switch(key)
                .accessibility_label(label)
                .checked(checked)
                .disabled(disabled)
                .on_click(move |value, _, cx| change(&owner, cx, |s| set(s, *value))),
        )
}

fn choice<T: Copy + Eq + 'static>(
    owner: &Entity<HostsController>,
    key: &'static str,
    selected: T,
    choices: [(T, &'static str); 3],
    set: fn(&mut RdpPreferences, T),
) -> impl IntoElement {
    let owner = owner.clone();
    let mut control = SegmentedSwitch::new(key)
        .selected_index(
            choices
                .iter()
                .position(|(value, _)| *value == selected)
                .unwrap_or_default(),
        )
        .width(drawer::CONTENT_WIDTH)
        .height(38.)
        .padding(2.);
    for (_, label) in choices {
        control = control.item(i18n::string(label));
    }
    drawer::field(
        i18n::string(key),
        control.on_click(move |index, _, cx| {
            if let Some(&(value, _)) = choices.get(index) {
                change(&owner, cx, |s| set(s, value));
            }
        }),
    )
}

fn resolution(owner: &Entity<HostsController>, selected: RdpResolution) -> impl IntoElement {
    use RdpResolution::*;
    let owner = owner.clone();
    let label = |resolution: RdpResolution| {
        resolution
            .dimensions()
            .map(|(w, h)| format!("{w} × {h}"))
            .unwrap_or_else(|| i18n::string("rdp.desktop.auto_size"))
    };
    let picker = Button::new("rdp-resolution")
        .ghost()
        .w_full()
        .h(px(38.))
        .rounded(px(13.))
        .bg(rgb(TextInputSurface::Editor.background()))
        .label(label(selected))
        .dropdown_menu(move |mut menu, _, _| {
            for value in [Auto, Hd, FullHd, Qhd, Uhd] {
                let owner = owner.clone();
                menu = menu.item(
                    PopupMenuItem::new(label(value))
                        .checked(value == selected)
                        .on_click(move |_, _, cx| change(&owner, cx, |s| s.resolution = value)),
                );
            }
            menu
        });
    drawer::field(i18n::string("rdp.desktop.resolution"), picker)
}

pub(super) fn preferences(route: &RdpProfile) -> RdpPreferences {
    route.desktop.unwrap_or_else(|| defaults(route))
}

pub(super) fn connection_summary(route: &RdpProfile) -> String {
    let path = if route.connection_mode == RdpConnectionMode::SshTunnel {
        "rdp.tunnel"
    } else {
        "rdp.direct"
    };
    let client = if embedded(route) {
        "rdp.desktop.embedded"
    } else {
        "rdp.desktop.external_client"
    };
    format!("{} · {}", i18n::string(path), i18n::string(client))
}

pub(super) fn display_summary(s: RdpPreferences) -> String {
    let mode = i18n::string(match s.display {
        RdpDisplayMode::Fit => "rdp.desktop.fit",
        RdpDisplayMode::Actual => "rdp.desktop.actual",
        RdpDisplayMode::Dynamic => "rdp.desktop.resize",
    });
    match s.fixed_size() {
        Some((w, h)) => format!("{w} × {h} · {mode}"),
        None => mode,
    }
}

pub(super) fn devices_summary(s: RdpPreferences) -> String {
    let enabled = [
        (s.microphone, "rdp.desktop.mic_short"),
        (s.camera, "rdp.desktop.camera_short"),
        (s.clipboard, "rdp.desktop.clipboard_short"),
        (s.audio != RdpAudio::Disabled, "rdp.desktop.sound_short"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, key)| i18n::string(key))
    .collect::<Vec<_>>();
    if enabled.is_empty() {
        i18n::string("settings.values.off")
    } else {
        enabled.join(" · ")
    }
}

pub(super) fn keyboard_summary(s: RdpPreferences) -> String {
    i18n::string(match s.shortcuts {
        RdpShortcuts::Local => "rdp.desktop.on_device",
        RdpShortcuts::Remote => "rdp.desktop.on_remote",
        RdpShortcuts::Fullscreen => "rdp.desktop.only_fullscreen",
    })
}

fn hint(key: &str) -> impl IntoElement {
    div()
        .text_sm()
        .text_color(ShellColors::current().muted)
        .child(i18n::string(key))
}

pub(super) fn display(owner: &Entity<HostsController>, s: RdpPreferences) -> SectionFields {
    SectionFields::default()
        .child(choice(
            owner,
            "rdp.desktop.scaling",
            s.display,
            [
                (RdpDisplayMode::Fit, "rdp.desktop.fit"),
                (RdpDisplayMode::Actual, "rdp.desktop.actual"),
                (RdpDisplayMode::Dynamic, "rdp.desktop.resize"),
            ],
            |s, v| s.display = v,
        ))
        .child(crate::ui::components::ContentMotion::fields(
            "rdp-resolution",
            usize::from(s.display == RdpDisplayMode::Dynamic),
            v_flex()
                .when(s.display != RdpDisplayMode::Dynamic, |body| {
                    body.child(resolution(owner, s.resolution))
                })
                .when(s.display == RdpDisplayMode::Dynamic, |body| {
                    body.child(hint("rdp.desktop.resize_hint"))
                }),
        ))
        .child(toggle(
            owner,
            "rdp.desktop.start_fullscreen",
            s.fullscreen,
            false,
            |s, v| s.fullscreen = v,
        ))
}

pub(super) fn devices(
    owner: &Entity<HostsController>,
    s: RdpPreferences,
    embedded: bool,
) -> SectionFields {
    let camera_available = cfg!(any(windows, target_os = "macos"));
    SectionFields::default()
        .child(crate::ui::components::ContentMotion::fields(
            "rdp-clipboard-hint",
            usize::from(embedded && s.clipboard),
            v_flex()
                .gap_3()
                .child(toggle(
                    owner,
                    "rdp.desktop.clipboard",
                    s.clipboard,
                    false,
                    |s, v| s.clipboard = v,
                ))
                .when(embedded && s.clipboard, |body| {
                    body.child(hint("rdp.desktop.clipboard_hint"))
                }),
        ))
        .child(choice(
            owner,
            "rdp.desktop.audio",
            s.audio,
            [
                (RdpAudio::Disabled, "settings.values.off"),
                (RdpAudio::Local, "rdp.desktop.on_device"),
                (RdpAudio::Remote, "rdp.desktop.on_remote"),
            ],
            |s, v| s.audio = v,
        ))
        .child(toggle(
            owner,
            "rdp.desktop.microphone",
            s.microphone,
            false,
            |s, v| s.microphone = v,
        ))
        .child(toggle(
            owner,
            "rdp.desktop.camera",
            s.camera,
            !camera_available && !s.camera,
            |s, v| s.camera = v,
        ))
        .child(hint(if camera_available {
            "rdp.desktop.capture_hint"
        } else {
            "rdp.desktop.no_camera"
        }))
}

pub(super) fn keyboard(
    owner: &Entity<HostsController>,
    s: RdpPreferences,
    embedded: bool,
) -> SectionFields {
    SectionFields::default()
        .child(choice(
            owner,
            "rdp.desktop.shortcuts",
            s.shortcuts,
            [
                (RdpShortcuts::Local, "rdp.desktop.on_device"),
                (RdpShortcuts::Remote, "rdp.desktop.on_remote"),
                (RdpShortcuts::Fullscreen, "rdp.desktop.only_fullscreen"),
            ],
            |s, v| s.shortcuts = v,
        ))
        .child(hint(if embedded {
            "rdp.desktop.shortcut_hint"
        } else {
            "rdp.desktop.client_hint"
        }))
}
