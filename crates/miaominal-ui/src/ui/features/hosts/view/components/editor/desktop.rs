//! The SSH entry picker always lists SSH profiles only. VNC never inherits
//! terminal options, RDP settings or credentials from the entry host.
use super::*;
use crate::ui::{components::md3_switch, features::hosts::HostEditorForms};
use miaominal_core::profile::{
    ProfileKind, SessionProfile, VncAuthMode, VncConnectionMode, VncProfile,
};

pub(super) fn ssh_picker(
    owner: &Entity<HostsController>,
    profiles: &[SessionProfile],
    editing: Option<String>,
    kind: ProfileKind,
    selected: Option<String>,
) -> impl IntoElement {
    let options: Vec<_> = profiles
        .iter()
        .filter(|p| p.is_ssh() && Some(&p.id) != editing.as_ref())
        .map(|p| (p.id.clone(), format!("{} · {}", p.name, p.summary())))
        .collect();
    let label = options
        .iter()
        .find(|(id, _)| Some(id) == selected.as_ref())
        .map(|(_, label)| label.clone())
        .unwrap_or_else(|| i18n::string("rdp.desktop.choose_ssh"));
    let owner = owner.clone();
    let picker = Button::new(if kind == ProfileKind::Vnc {
        "host-editor-vnc-ssh"
    } else {
        "host-editor-rdp-ssh"
    })
    .ghost()
    .w_full()
    .label(label)
    .disabled(options.is_empty())
    .dropdown_menu(move |mut menu, _, _| {
        for (id, label) in &options {
            let owner = owner.clone();
            let id = id.clone();
            menu = menu.item(
                PopupMenuItem::new(label.clone())
                    .checked(Some(&id) == selected.as_ref())
                    .on_click(move |_, window, cx| {
                        owner.update(cx, |owner, cx| {
                            if owner.host_editor_forms_state().borrow().profile_kind != kind {
                                return;
                            }
                            if kind == ProfileKind::Vnc {
                                owner.host_editor_forms_mut().vnc_route.ssh_profile_id =
                                    Some(id.clone());
                                owner.vnc_target_edited(window, cx);
                            } else {
                                owner.invalidate_deferred_editor_actions();
                                owner.host_editor_forms_mut().rdp_route.ssh_profile_id =
                                    Some(id.clone());
                            }
                            cx.notify();
                        })
                    }),
            );
        }
        menu
    });
    drawer::field(i18n::string("rdp.desktop.ssh_entry"), picker)
}

fn toggle(
    owner: &Entity<HostsController>,
    key: &'static str,
    checked: bool,
    set: fn(&mut VncProfile, bool),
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
                .on_click(move |value, _, cx| {
                    owner.update(cx, |owner, cx| {
                        owner.invalidate_deferred_editor_actions();
                        set(&mut owner.host_editor_forms_mut().vnc_route, *value);
                        cx.notify();
                    })
                }),
        )
}

pub(super) fn vnc_options(
    owner: &Entity<HostsController>,
    forms: &HostEditorForms,
    profiles: &[SessionProfile],
    editing: Option<String>,
    cx: &App,
) -> impl IntoElement {
    let route = &forms.vnc_route;
    let tunnel = route.connection_mode == VncConnectionMode::SshTunnel;
    let ard = route.auth_mode == VncAuthMode::AppleArd;
    let route_owner = owner.clone();
    let auth_owner = owner.clone();
    let auth_control = SegmentedSwitch::new("host-editor-vnc-auth")
        .selected_index(usize::from(ard))
        .width(drawer::CONTENT_WIDTH)
        .height(38.)
        .padding(2.)
        .item(i18n::string("vnc.auth_password"))
        .item(i18n::string("vnc.auth_ard"))
        .on_click(move |index, window, cx| {
            auth_owner.update(cx, |owner, cx| {
                owner.host_editor_forms_mut().vnc_route.auth_mode = if index == 1 {
                    VncAuthMode::AppleArd
                } else {
                    VncAuthMode::Password
                };
                owner.vnc_target_edited(window, cx);
            });
        });
    let control = SegmentedSwitch::new("host-editor-vnc-route")
        .selected_index(usize::from(tunnel))
        .width(drawer::CONTENT_WIDTH)
        .height(38.)
        .padding(2.)
        .item(i18n::string("rdp.direct"))
        .item(i18n::string("rdp.tunnel"))
        .on_click(move |index, window, cx| {
            route_owner.update(cx, |owner, cx| {
                owner.host_editor_forms_mut().vnc_route.connection_mode = if index == 1 {
                    VncConnectionMode::SshTunnel
                } else {
                    VncConnectionMode::Direct
                };
                owner.vnc_target_edited(window, cx);
            });
        });
    let hint = |key| {
        div()
            .text_sm()
            .text_color(ShellColors::current().muted)
            .child(i18n::string(key))
    };
    v_flex()
        .gap_3()
        .w_full()
        .when(!cfg!(feature = "embedded-vnc"), |row| {
            row.child(hint("vnc.unavailable"))
        })
        .child(hint("vnc.port_hint"))
        .child(crate::ui::components::ContentMotion::fields(
            "vnc-auth-options",
            usize::from(ard),
            v_flex()
                .gap_3()
                .child(drawer::field(
                    i18n::string("settings.proxies.fields.auth_mode"),
                    auth_control,
                ))
                .when(ard, |body| body.child(hint("vnc.ard_hint"))),
        ))
        .child(drawer::field(i18n::string("rdp.mode_label"), control))
        .child(crate::ui::components::ContentMotion::fields(
            "vnc-route-options",
            usize::from(tunnel),
            v_flex()
                .gap_3()
                .when(tunnel, |body| {
                    body.child(ssh_picker(
                        owner,
                        profiles,
                        editing,
                        ProfileKind::Vnc,
                        route.ssh_profile_id.clone(),
                    ))
                })
                .child(hint(if tunnel {
                    "vnc.tunnel_hint"
                } else {
                    "vnc.direct_notice"
                })),
        ))
        .child(toggle(owner, "vnc.view_only", route.view_only, |r, v| {
            r.view_only = v
        }))
        .child(toggle(owner, "vnc.shared", route.shared, |r, v| {
            r.shared = v
        }))
        .when(!route.shared, |body| {
            body.child(hint("vnc.exclusive_warning"))
        })
        .when(
            forms
                .original_vnc
                .as_ref()
                .is_some_and(|v| v.stored && !v.matches_input(forms, cx)),
            |body| body.child(hint("vnc.reset_password")),
        )
}
