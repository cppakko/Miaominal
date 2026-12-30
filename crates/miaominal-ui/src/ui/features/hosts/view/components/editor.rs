use crate::ui::assets::AppIcon;
use crate::ui::components::animation::drawer_presentation;
use crate::ui::components::profile_icon::IconPicker;
use crate::ui::components::{button::Button, editor_drawer as drawer};
use crate::ui::features::hosts::{EditorSection, HostEditorFeedback};
use gpui_kit::component::{
    Disableable as _, Icon,
    menu::{DropdownMenu as _, PopupMenuItem},
};

use crate::ui::components::shell_tokens::{ShellColors, space};
use crate::ui::components::{EditorFooterActionTone, editor_footer_button, md3_spinner};
use crate::ui::components::{
    TextInputSurface, editor_footer_actions, icon_button, md3_select,
    surface_secret_text_input_stack, surface_text_editor_stack, surface_text_input,
    surface_text_input_action_stack, surface_text_input_stack,
};
use crate::ui::features::hosts::HostsController;
use crate::ui::utils::truncate_with_ellipsis;
use crate::ui::{components::SegmentedSwitch, i18n};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::stepper::Stepper;
use gpui_kit::component::{IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, SharedString, Window, div, px, rgb};
use miaominal_core::profile::{AuthMethod, RdpConnectionMode, RdpOpenMode, ShellType};

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::Size;
use rfd::AsyncFileDialog;

#[path = "editor/desktop.rs"]
mod desktop;
#[path = "editor/fields.rs"]
mod fields;
#[path = "editor/motion.rs"]
mod motion;
#[path = "editor/rdp_settings.rs"]
mod rdp_settings;
#[path = "editor/sections.rs"]
mod sections;

use fields::{editor_environment_variable_row, editor_static_field};
use motion::{SectionFields, section_frames};
use sections::{HostEditorKindLayout, proxy_jump_stepper_item};

impl HostsController {
    pub(in crate::ui) fn render_hosts_editor_sidebar(
        &self,
        controller: Entity<Self>,
        connection_test: crate::ui::features::hosts::HostConnectionTest,
        on_test_connection: impl Fn(&mut Window, &mut App) + 'static,
        on_save: impl Fn(&mut Window, &mut App) + 'static,
        on_toggle_password: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &App,
    ) -> impl IntoElement {
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let host_editor = self.host_editor_forms_state().borrow();
        let profiles = self.profiles();
        let auth_method = host_editor.editing_auth_method;
        let state = self.editor_state();
        let (host_editor_is_new, draft_id) = drawer_presentation(
            "host-editor-mode",
            state.host_editor_open,
            (state.host_editor_is_new, state.draft_id),
            window,
        );
        let connection_test_in_progress = connection_test.in_progress
            && matches!(
                *self.test_feedback.borrow(),
                Some(HostEditorFeedback::Running { .. })
            );
        let scroll_handle = self.host_editor_scroll_handle();

        let kind_layout = HostEditorKindLayout::for_kind(host_editor.profile_kind);
        let title = i18n::string(kind_layout.title_key(host_editor_is_new));
        let show_delete = !host_editor_is_new && self.selected_profile().is_some();

        let has_groups = kind_layout.shows_group()
            && profiles
                .iter()
                .any(|profile| !profile.group.trim().is_empty());
        let has_proxy_jump_candidates = kind_layout.shows_proxy_jump()
            && Self::proxy_jump_candidates(
                &profiles,
                &self.current_host_editor_profile_id().unwrap_or_default(),
                &host_editor.proxy_jump_profile_ids,
            )
            .next()
            .is_some();

        let auth_method_selected_index = match auth_method {
            AuthMethod::Password => 0,
            AuthMethod::KeyFile | AuthMethod::ManagedKey => 1,
            AuthMethod::Agent => 2,
            AuthMethod::KeyboardInteractive => 3,
        };
        let auth_method_tabs = SegmentedSwitch::new("host-editor-auth-method")
            .selected_index(auth_method_selected_index)
            .width(drawer::CONTENT_WIDTH)
            .height(38.0)
            .padding(2.0)
            .item(i18n::string("hosts.editor.auth_methods.password"))
            .item(i18n::string("hosts.editor.auth_methods.managed_key"))
            .item(i18n::string("hosts.editor.auth_methods.ssh_agent"))
            .item(i18n::string("hosts.editor.auth_methods.interactive"))
            .on_click({
                let controller = controller.clone();
                move |index, _, cx| {
                    let auth_method = match index {
                        0 => AuthMethod::Password,
                        1 => AuthMethod::ManagedKey,
                        2 => AuthMethod::Agent,
                        3 => AuthMethod::KeyboardInteractive,
                        _ => return,
                    };
                    controller.update(cx, |controller, cx| {
                        controller.set_auth_method(auth_method, cx);
                    });
                }
            });
        let agent_forwarding_tabs = SegmentedSwitch::new("host-editor-agent-forwarding")
            .selected_index(if host_editor.agent_forwarding_enabled {
                1
            } else {
                0
            })
            .width(204.0)
            .height(38.0)
            .padding(2.0)
            .item(i18n::string("settings.values.off"))
            .item(i18n::string("settings.values.on"))
            .on_click({
                let controller = controller.clone();
                move |index, _, cx| {
                    controller.update(cx, |controller, cx| {
                        controller.set_agent_forwarding_enabled(index == 1, cx);
                    });
                }
            });
        let telnet_agent_exec_tabs = SegmentedSwitch::new("host-editor-telnet-agent-exec")
            .selected_index(if host_editor.telnet_agent_exec_enabled {
                1
            } else {
                0
            })
            .width(204.0)
            .height(38.0)
            .padding(2.0)
            .item(i18n::string("settings.values.off"))
            .item(i18n::string("settings.values.on"))
            .on_click({
                let controller = controller.clone();
                move |index, _, cx| {
                    controller.update(cx, |controller, cx| {
                        controller.set_telnet_agent_exec_enabled(index == 1, cx);
                    });
                }
            });

        let shell_type_selected_index = match host_editor.shell_type {
            ShellType::Posix => 0,
            ShellType::Fish => 1,
            ShellType::PowerShell => 2,
            ShellType::Cmd => 3,
        };
        let shell_type_tabs = SegmentedSwitch::new("host-editor-shell-type")
            .selected_index(shell_type_selected_index)
            .width(drawer::CONTENT_WIDTH)
            .height(38.0)
            .padding(2.0)
            .item(i18n::string("hosts.editor.shell_types.posix"))
            .item(i18n::string("hosts.editor.shell_types.fish"))
            .item(i18n::string("hosts.editor.shell_types.powershell"))
            .item(i18n::string("hosts.editor.shell_types.cmd"))
            .on_click({
                let controller = controller.clone();
                move |index, _, cx| {
                    let shell_type = match index {
                        0 => ShellType::Posix,
                        1 => ShellType::Fish,
                        2 => ShellType::PowerShell,
                        3 => ShellType::Cmd,
                        _ => return,
                    };
                    controller.update(cx, |controller, cx| {
                        controller.set_shell_type(shell_type, cx);
                    });
                }
            });

        let labels = HostEditorKindLayout::KINDS.map(|(_, key)| i18n::string(key));
        let selected = kind_layout.kind_index();
        let protocol = Button::new("host-editor-profile-kind-section")
            .ghost()
            .w_full()
            .h(px(38.))
            .px(px(10.))
            .rounded(px(13.))
            .dropdown_caret(false)
            .bg(rgb(TextInputSurface::Editor.background()))
            .accessibility_label(labels[selected].clone())
            .when(kind_layout.is_local(), |b| {
                b.tooltip(i18n::string("hosts.local_only.hint"))
            })
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .text_size(space(14.))
                    .text_color(rgb(roles.on_surface))
                    .child(labels[selected].clone())
                    .child(Icon::new(AppIcon::ChevronDown).size(space(15.))),
            )
            .dropdown_menu({
                let controller = controller.clone();
                move |mut menu, _, _| {
                    for (index, label) in labels.iter().enumerate() {
                        if !cfg!(feature = "embedded-vnc")
                            && index != selected
                            && HostEditorKindLayout::kind_for_index(index)
                                == Some(miaominal_core::profile::ProfileKind::Vnc)
                        {
                            continue;
                        }
                        let controller = controller.clone();
                        menu = menu.item(
                            PopupMenuItem::new(label.clone())
                                .checked(index == selected)
                                .on_click(move |_, window, cx| {
                                    if let Some(kind) = HostEditorKindLayout::kind_for_index(index)
                                    {
                                        controller.update(cx, |owner, cx| {
                                            owner.set_host_editor_profile_kind(kind, window, cx)
                                        })
                                    }
                                }),
                        );
                    }
                    menu
                }
            });
        let endpoint = h_flex()
            .w_full()
            .items_start()
            .gap(px(10.))
            .child(
                drawer::field(i18n::string("editor_drawer.protocol"), protocol)
                    .when(kind_layout.shows_address_fields(), |field| {
                        field.w(px(90.)).flex_shrink_0()
                    }),
            )
            .when(kind_layout.shows_address_fields(), |row| {
                row.child(
                    drawer::field(
                        i18n::string("hosts.editor.fields.address"),
                        surface_text_input(&host_editor.host_input, TextInputSurface::Editor)
                            .large(),
                    )
                    .flex_1(),
                )
                .child(
                    drawer::field(
                        i18n::string(if kind_layout.is_vnc() {
                            "vnc.port"
                        } else {
                            "forwarding.fields.port"
                        }),
                        surface_text_input(&host_editor.port_input, TextInputSurface::Editor)
                            .large(),
                    )
                    .w(px(76.))
                    .flex_shrink_0(),
                )
            });
        let proxy_jump_stepper = || {
            let mut items = Vec::with_capacity(host_editor.proxy_jump_profile_ids.len() + 1);
            for id in &host_editor.proxy_jump_profile_ids {
                let Some(profile) = profiles.iter().find(|profile| profile.id == *id) else {
                    continue;
                };
                let label = if profile.name.trim().is_empty() {
                    profile.summary()
                } else {
                    profile.name.clone()
                };
                let hop = (items.len() + 1).to_string();
                items.push(proxy_jump_stepper_item(
                    IconName::Building2,
                    truncate_with_ellipsis(&label, 24),
                    SharedString::from(i18n::string_args(
                        "hosts.editor.proxy_jump.hop",
                        &[("index", &hop)],
                    )),
                ));
            }
            let target = i18n::string("hosts.editor.proxy_jump.target");
            let name = host_editor.name_input.read(cx).value();
            let title = if name.trim().is_empty() {
                &target
            } else {
                name.trim()
            };
            let selected = host_editor
                .selected_proxy_jump_hop
                .unwrap_or(items.len())
                .min(items.len());
            items.push(proxy_jump_stepper_item(
                IconName::CircleCheck,
                truncate_with_ellipsis(title, 24),
                target,
            ));
            Stepper::new("proxy-jump-stepper")
                .vertical()
                .selected_index(selected)
                .items(items)
        };

        let can_remove_environment_variable = host_editor.environment_variable_rows.len() > 1;
        let mut environment_variables = v_flex().w_full().gap_3().items_center();
        for (index, variable) in host_editor.environment_variable_rows.iter().enumerate() {
            let remove_controller = controller.clone();
            environment_variables = environment_variables.child(editor_environment_variable_row(
                index,
                variable.name_input.clone(),
                variable.value_input.clone(),
                can_remove_environment_variable,
                move |window, cx| {
                    remove_controller.update(cx, |controller, cx| {
                        controller.remove_environment_variable_row(index, window, cx);
                    });
                },
            ));
        }
        environment_variables = environment_variables.child(icon_button(
            AppIcon::Plus,
            30.0,
            99.0,
            None,
            None,
            Some(roles.outline_variant),
            {
                let controller = controller.clone();
                move |window, cx| {
                    controller.update(cx, |controller, cx| {
                        controller.add_environment_variable_row(window, cx);
                    });
                }
            },
        ));

        let group = if kind_layout.shows_group() {
            self.group_value(cx)
        } else {
            String::new()
        };
        let tags = host_editor.tags.read(cx).value(cx);
        let saved = self
            .editing_profile_id()
            .and_then(|id| profiles.iter().find(|profile| profile.id == id));
        let favorite = saved.is_some_and(|p| p.is_favorite);
        let icon_picker = IconPicker {
            draft: &host_editor.icon,
            search: &host_editor.icon_search,
            scroll: &scroll_handle,
            mark: self.draft_emblem(favorite, cx),
            original_favorite: favorite,
            edit_label: "hosts.icon.edit",
            motion_id: ("host-icon-motion", draft_id).into(),
        };
        let mut organization_summary = std::iter::once(group.as_str())
            .chain(tags.iter().map(String::as_str))
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        if organization_summary.is_empty() {
            organization_summary = i18n::string("editor_drawer.unset");
        }
        let more = show_delete.then(|| {
            let owner = controller.clone();
            drawer::more(
                "host-editor-delete",
                i18n::string("hosts.menu.delete_profile"),
                move |cx| {
                    owner.update(cx, |this, cx| this.request_selected_profile_delete(cx));
                },
            )
        });
        let close = controller.clone();
        let header = drawer::header(
            icon_picker.trigger(&controller),
            drawer::name_field(
                &host_editor.name_input,
                Some(i18n::string("hosts.editor.fields.label")),
                i18n::string("editor_drawer.edit_name"),
            ),
            more,
            drawer::close_action(close),
        );
        let organization = || {
            SectionFields::default()
                .when(kind_layout.shows_group(), |this| {
                    this.child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(drawer::subtitle(i18n::string("hosts.editor.fields.group")))
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        md3_select(&host_editor.group_select)
                                            .large()
                                            .w_full()
                                            .rounded(px(14.0))
                                            .border_0()
                                            .bg(rgb(TextInputSurface::Editor.background()))
                                            .cleanable(true)
                                            .placeholder(if !has_groups {
                                                i18n::string(
                                                    "hosts.editor.group.no_existing_groups",
                                                )
                                            } else {
                                                i18n::string("hosts.editor.group.select_existing")
                                            })
                                            .disabled(!has_groups),
                                    )
                                    .child(icon_button(
                                        AppIcon::Plus,
                                        30.0,
                                        99.0,
                                        None,
                                        None,
                                        Some(roles.outline_variant),
                                        {
                                            let controller = controller.clone();
                                            move |window, cx| {
                                                controller.update(cx, |controller, cx| {
                                                    controller.begin_new_group(window, cx);
                                                });
                                            }
                                        },
                                    )),
                            )
                            .when(host_editor.creating_new_group, |this| {
                                this.child(
                                    surface_text_input(
                                        &host_editor.group_input,
                                        TextInputSurface::Editor,
                                    )
                                    .large(),
                                )
                            }),
                    )
                })
                .child(if kind_layout.shows_group() {
                    drawer::field(
                        i18n::string("hosts.editor.fields.tags"),
                        host_editor.tags.clone(),
                    )
                } else {
                    v_flex().child(host_editor.tags.clone())
                })
        };
        // Only SSH supports the identity picker.
        let credential_auth_method = if kind_layout.shows_auth_method() {
            auth_method
        } else {
            AuthMethod::Password
        };
        let vnc_ard = kind_layout.is_vnc()
            && host_editor.vnc_route.auth_mode == miaominal_core::profile::VncAuthMode::AppleArd;
        let credentials_section = || {
            v_flex()
                .gap_3()
                .when(!kind_layout.is_vnc() || vnc_ard, |column| {
                    column.child(surface_text_input_stack(
                        i18n::string("hosts.editor.fields.username"),
                        host_editor.username_input.clone(),
                        TextInputSurface::Editor,
                        false,
                    ))
                })
                .when(kind_layout.is_rdp(), |this| {
                    this.child(surface_text_input_stack(
                        i18n::string("hosts.editor.fields.rdp_domain"),
                        host_editor.rdp_domain_input.clone(),
                        TextInputSurface::Editor,
                        false,
                    ))
                })
                .when(kind_layout.shows_auth_method(), |this| {
                    this.child(
                        v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(miaominal_settings::FontSize::Body.scaled())
                                    .text_color(rgb(roles.on_surface_variant))
                                    .child(i18n::string("hosts.editor.fields.identity_source")),
                            )
                            .child(auth_method_tabs),
                    )
                })
                .when(kind_layout.is_telnet(), |this| {
                    this.child(
                        div()
                            .text_size(miaominal_settings::FontSize::Body.scaled())
                            .text_color(rgb(roles.on_surface_variant))
                            .child(i18n::string("hosts.editor.telnet.auto_login_hint")),
                    )
                })
                .child(crate::ui::components::ContentMotion::fields(
                    ("host-auth-method", draft_id),
                    auth_method_selected_index,
                    v_flex()
                        .gap_3()
                        .when(credential_auth_method == AuthMethod::Password, |this| {
                            this.child(surface_secret_text_input_stack(
                                i18n::string(if kind_layout.is_vnc() && !vnc_ard {
                                    "vnc.password"
                                } else {
                                    "hosts.editor.fields.password"
                                }),
                                host_editor.password_input.clone(),
                                crate::ui::components::SecretTextInputStackOptions {
                                    surface: TextInputSurface::Editor,
                                    size: Size::Large,
                                    required: false,
                                    disabled: false,
                                    trailing: None,
                                    reveal_icon: self.host_password_reveal_icon(),
                                },
                                on_toggle_password,
                            ))
                        })
                        .when(
                            credential_auth_method == AuthMethod::ManagedKey
                                || credential_auth_method == AuthMethod::KeyFile,
                            |this| {
                                this.child(
                                    v_flex()
                                        .w_full()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(
                                                    miaominal_settings::FontSize::Body.scaled(),
                                                )
                                                .text_color(rgb(roles.on_surface_variant))
                                                .child(i18n::string(
                                                    "hosts.editor.fields.managed_key_id",
                                                )),
                                        )
                                        .child(
                                            md3_select(&host_editor.managed_key_select)
                                                .large()
                                                .w_full()
                                                .rounded(px(14.0))
                                                .border_0()
                                                .bg(rgb(TextInputSurface::Editor.background()))
                                                .cleanable(true)
                                                .placeholder(i18n::string(
                                                    "placeholders.host_editor.managed_key_id",
                                                )),
                                        ),
                                )
                            },
                        )
                        .when(credential_auth_method == AuthMethod::Agent, |this| {
                            this.child(surface_text_input_stack(
                                i18n::string("hosts.editor.fields.agent_identity"),
                                host_editor.agent_identity_input.clone(),
                                TextInputSurface::Editor,
                                false,
                            ))
                        })
                        .when(credential_auth_method != AuthMethod::Password, |this| {
                            this.child(surface_text_input_stack(
                                i18n::string("hosts.editor.fields.certificate"),
                                host_editor.certificate_input.clone(),
                                TextInputSurface::Editor,
                                false,
                            ))
                        }),
                ))
        };

        let telnet_options = || {
            v_flex().when(kind_layout.is_telnet(), |this| {
                this.child(
                    v_flex()
                        .id("host-editor-telnet-agent-exec-section")
                        .test_support()
                        .gap_2()
                        .child(
                            div()
                                .text_size(miaominal_settings::FontSize::Body.scaled())
                                .text_color(rgb(roles.on_surface_variant))
                                .child(i18n::string("hosts.editor.fields.telnet_agent_exec")),
                        )
                        .child(telnet_agent_exec_tabs)
                        .child(
                            div()
                                .text_size(miaominal_settings::FontSize::Body.scaled())
                                .text_color(rgb(roles.on_surface_variant))
                                .child(i18n::string("hosts.editor.telnet.agent_exec_hint")),
                        ),
                )
            })
        };
        let route_options = || {
            SectionFields::default()
                .when(kind_layout.shows_agent_forwarding(), |this| {
                    this.child(
                        v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(miaominal_settings::FontSize::Body.scaled())
                                    .text_color(rgb(roles.on_surface_variant))
                                    .child(i18n::string("hosts.editor.fields.agent_forwarding")),
                            )
                            .child(agent_forwarding_tabs),
                    )
                })
                .child(
                    v_flex()
                        .w_full()
                        .gap_3()
                        .child(
                            div()
                                .text_size(miaominal_settings::FontSize::Body.scaled())
                                .text_color(rgb(roles.on_surface_variant))
                                .child(i18n::string("hosts.editor.fields.host_chaining")),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(miaominal_settings::FontSize::Body.scaled())
                                        .text_color(rgb(roles.on_surface_variant))
                                        .child(i18n::string("hosts.editor.entry_proxy.label")),
                                )
                                .child(
                                    md3_select(&host_editor.entry_proxy_select)
                                        .large()
                                        .w_full()
                                        .rounded(px(14.0))
                                        .border_0()
                                        .bg(rgb(TextInputSurface::Editor.background())),
                                ),
                        )
                )
                .when(kind_layout.shows_proxy_jump(), |this| this.child(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .child(
                            div()
                                .text_size(miaominal_settings::FontSize::Body.scaled())
                                .text_color(rgb(roles.on_surface_variant))
                                .child(i18n::string("hosts.editor.proxy_jump.add_jump_host")),
                        )
                        .when(
                            !has_proxy_jump_candidates,
                            |this| {
                                this.child(editor_static_field(
                                    i18n::string("hosts.editor.proxy_jump.available_hosts"),
                                    i18n::string(
                                        "hosts.editor.proxy_jump.no_additional_saved_hosts",
                                    ),
                                ))
                            },
                        )
                        .when(
                            has_proxy_jump_candidates,
                            |this| {
                                this.child(
                                    v_flex()
                                        .w_full()
                                        .gap_2()
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    md3_select(&host_editor.proxy_jump_select)
                                                        .large()
                                                        .w_full()
                                                        .rounded(px(14.0))
                                                        .border_0()
                                                        .bg(rgb(TextInputSurface::Editor.background()))
                                                        .cleanable(true)
                                                        .placeholder(i18n::string(
                                                            "hosts.editor.proxy_jump.search_saved_hosts",
                                                        )),
                                                ),
                                        ),
                                )
                            },
                        ),
                ))
                .when(kind_layout.shows_proxy_jump(), |this| this.child(
                    div()
                        .w_full()
                        .rounded(px(14.0))
                        .bg(rgb(TextInputSurface::Editor.background()))
                        .p_3()
                        .child(
                            v_flex()
                                .w_full()
                                .gap_3()
                                .child(
                                    proxy_jump_stepper()
                                        .on_click({
                                            let controller = controller.clone();
                                            move |step, _, cx| {
                                                controller.update(cx, |controller, cx| {
                                                    controller
                                                        .select_proxy_jump_step(*step, cx);
                                                });
                                            }
                                        }),
                                )
                                .child(
                                    v_flex()
                                        .w_full()
                                        .gap_2()
                                        .child(
                                            h_flex()
                                                .gap_2()
                                                .flex_wrap()
                                                .child(icon_button(
                                                    AppIcon::Upload,
                                                    30.0,
                                                    99.0,
                                                    Some(roles.surface_container_highest),
                                                    Some(roles.on_surface),
                                                    Some(roles.outline_variant),
                                                    {
                                                        let controller = controller.clone();
                                                        move |_, cx| {
                                                            controller.update(cx, |controller, cx| {
                                                                controller.move_selected_proxy_jump_hop_up(cx);
                                                            });
                                                        }
                                                    },
                                                ))
                                                .child(icon_button(
                                                    AppIcon::Download,
                                                    30.0,
                                                    99.0,
                                                    Some(roles.surface_container_highest),
                                                    Some(roles.on_surface),
                                                    Some(roles.outline_variant),
                                                    {
                                                        let controller = controller.clone();
                                                        move |_, cx| {
                                                            controller.update(cx, |controller, cx| {
                                                                controller.move_selected_proxy_jump_hop_down(cx);
                                                            });
                                                        }
                                                    },
                                                ))
                                                .child(icon_button(
                                                    AppIcon::Close,
                                                    30.0,
                                                    99.0,
                                                    Some(roles.surface_container_highest),
                                                    Some(roles.on_surface),
                                                    Some(roles.outline_variant),
                                                    {
                                                        let controller = controller.clone();
                                                        move |_, cx| {
                                                            controller.update(cx, |controller, cx| {
                                                                controller.remove_selected_proxy_jump_hop(cx);
                                                            });
                                                        }
                                                    },
                                                )),
                                        ),
                                ),
                        ),
                ))
        };
        let startup_options = || {
            SectionFields::default()
                .when(kind_layout.shows_remote_advanced_fields(), |this| {
                    this.child(surface_text_editor_stack(
                        i18n::string("hosts.editor.fields.startup_command"),
                        host_editor.startup_command_input.clone(),
                        116.0,
                        TextInputSurface::Editor,
                        false,
                    ))
                })
                .when(kind_layout.shows_environment_variables(), |this| {
                    this.child(
                        v_flex()
                            .w_full()
                            .gap_3()
                            .child(
                                div()
                                    .text_size(miaominal_settings::FontSize::Body.scaled())
                                    .text_color(rgb(roles.on_surface_variant))
                                    .child(i18n::string(
                                        "hosts.editor.environment_variables.section_title",
                                    )),
                            )
                            .child(environment_variables),
                    )
                })
        };
        let terminal_options = || {
            SectionFields::default()
                .when(kind_layout.shows_address_fields(), |this| {
                    this.child(editor_static_field(
                        i18n::string("hosts.editor.fields.backspace"),
                        i18n::string("hosts.editor.values.default"),
                    ))
                })
                .when(kind_layout.shows_shell_type(), |this| {
                    this.child(
                        v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(miaominal_settings::FontSize::Body.scaled())
                                    .text_color(rgb(roles.on_surface_variant))
                                    .child(i18n::string("hosts.editor.fields.shell_type")),
                            )
                            .child(shell_type_tabs),
                    )
                })
                .child(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .child(
                            div()
                                .text_size(miaominal_settings::FontSize::Body.scaled())
                                .text_color(rgb(roles.on_surface_variant))
                                .child(i18n::string("hosts.editor.fields.character_set")),
                        )
                        .child(
                            md3_select(&host_editor.charset_select)
                                .large()
                                .w_full()
                                .rounded(px(14.0))
                                .border_0()
                                .bg(rgb(TextInputSurface::Editor.background()))
                                .placeholder(i18n::string(
                                    "hosts.editor.fields.search_character_set",
                                )),
                        ),
                )
        };
        let on_pick_local_shell = {
            let controller = controller.clone();
            move |window: &mut Window, cx: &mut App| {
                let dialog = AsyncFileDialog::new()
                    .set_parent(window)
                    .set_title(i18n::string("hosts.editor.local_shell.select_executable"));
                let window_handle = window.window_handle();
                let controller = controller.clone();
                cx.spawn(async move |cx| {
                    let Some(file) = dialog.pick_file().await else {
                        return;
                    };
                    let path = file.path().to_path_buf();
                    cx.update(move |cx| {
                        if let Err(error) = window_handle.update(cx, move |_, window, cx| {
                            controller.update(cx, |this, cx| {
                                this.set_local_shell_path(path, window, cx);
                            });
                        }) {
                            log::debug!("failed to apply the selected local shell: {error:?}");
                        }
                    });
                })
                .detach();
            }
        };

        let on_pick_local_working_directory = {
            let controller = controller.clone();
            move |window: &mut Window, cx: &mut App| {
                let dialog = AsyncFileDialog::new()
                    .set_parent(window)
                    .set_title(i18n::string(
                        "hosts.editor.local_shell.select_working_directory",
                    ));
                let window_handle = window.window_handle();
                let controller = controller.clone();
                cx.spawn(async move |cx| {
                    let Some(directory) = dialog.pick_folder().await else {
                        return;
                    };
                    let path = directory.path().to_path_buf();
                    cx.update(move |cx| {
                        if let Err(error) = window_handle.update(cx, move |_, window, cx| {
                            controller.update(cx, |this, cx| {
                                this.set_local_working_directory_path(path, window, cx);
                            });
                        }) {
                            log::debug!(
                                "failed to apply the selected local working directory: {error:?}"
                            );
                        }
                    });
                })
                .detach();
            }
        };

        let terminal_section = || {
            v_flex()
                .gap_3()
                .child(surface_text_input_action_stack(
                    i18n::string("hosts.editor.fields.local_shell"),
                    host_editor.local_shell_input.clone(),
                    TextInputSurface::Editor,
                    false,
                    icon_button(
                        AppIcon::Folder,
                        30.0,
                        10.0,
                        None,
                        None,
                        Some(roles.outline_variant),
                        on_pick_local_shell,
                    )
                    .into_any_element(),
                ))
                .child(surface_text_input_stack(
                    i18n::string("hosts.editor.fields.local_shell_args"),
                    host_editor.local_shell_args_input.clone(),
                    TextInputSurface::Editor,
                    false,
                ))
                .child(surface_text_input_action_stack(
                    i18n::string("hosts.editor.fields.working_directory"),
                    host_editor.local_working_directory_input.clone(),
                    TextInputSurface::Editor,
                    false,
                    icon_button(
                        AppIcon::Folder,
                        30.0,
                        10.0,
                        None,
                        None,
                        Some(roles.outline_variant),
                        on_pick_local_working_directory,
                    )
                    .into_any_element(),
                ))
                .child(surface_text_editor_stack(
                    i18n::string("hosts.editor.fields.startup_command"),
                    host_editor.startup_command_input.clone(),
                    116.0,
                    TextInputSurface::Editor,
                    false,
                ))
        };

        let rdp_connection = || {
            let tunnel = host_editor.rdp_route.connection_mode == RdpConnectionMode::SshTunnel;
            let route_owner = controller.clone();
            let route = SegmentedSwitch::new("host-editor-rdp-route")
                .selected_index(usize::from(tunnel))
                .width(drawer::CONTENT_WIDTH)
                .height(38.0)
                .padding(2.0)
                .item(i18n::string("rdp.direct"))
                .item(i18n::string("rdp.tunnel"))
                .on_click(move |index, _, cx| {
                    route_owner.update(cx, |owner, cx| {
                        owner.invalidate_deferred_editor_actions();
                        owner.host_editor_forms_mut().rdp_route.connection_mode = if index == 1 {
                            RdpConnectionMode::SshTunnel
                        } else {
                            RdpConnectionMode::Direct
                        };
                        cx.notify();
                    })
                });
            let embedded = rdp_settings::embedded(&host_editor.rdp_route);
            let selected = match host_editor.rdp_route.open_mode {
                RdpOpenMode::Default => 0,
                RdpOpenMode::Embedded => 1,
                RdpOpenMode::External => 2,
            };
            let owner = controller.clone();
            let opening = SegmentedSwitch::new("host-editor-rdp-open")
                .selected_index(selected)
                .width(drawer::CONTENT_WIDTH)
                .height(38.0)
                .padding(2.0)
                .item(i18n::string("rdp.desktop.follow"))
                .item_with_tooltip_disabled(
                    i18n::string("rdp.desktop.embedded"),
                    i18n::string(if cfg!(feature = "embedded-rdp") {
                        "rdp.desktop.trust"
                    } else {
                        "rdp.desktop.unavailable"
                    }),
                    !cfg!(feature = "embedded-rdp"),
                )
                .item(i18n::string("rdp.desktop.external_client"))
                .on_click(move |index, _, cx| {
                    owner.update(cx, |owner, cx| {
                        owner.invalidate_deferred_editor_actions();
                        owner.host_editor_forms_mut().rdp_route.open_mode = match index {
                            0 => RdpOpenMode::Default,
                            1 if cfg!(feature = "embedded-rdp") => RdpOpenMode::Embedded,
                            2 => RdpOpenMode::External,
                            _ => return,
                        };
                        cx.notify();
                    })
                });
            SectionFields::default()
                .child(drawer::field(i18n::string("rdp.mode_label"), route))
                .when(tunnel, |body| {
                    body.child(desktop::ssh_picker(
                        &controller,
                        &profiles,
                        self.editing_profile_id(),
                        host_editor.profile_kind,
                        host_editor.rdp_route.ssh_profile_id.clone(),
                    ))
                    .child(
                        div()
                            .text_sm()
                            .text_color(ShellColors::current().muted)
                            .child(i18n::string("rdp.desktop.route_hint")),
                    )
                })
                .child(drawer::field(
                    i18n::string("rdp.desktop.open_mode"),
                    opening,
                ))
                .when(
                    selected == 0 || (embedded && !cfg!(feature = "embedded-rdp")),
                    |body| {
                        body.child(
                            div()
                                .text_sm()
                                .text_color(ShellColors::current().muted)
                                .child(i18n::string(if !embedded {
                                    "rdp.desktop.default_external"
                                } else if cfg!(feature = "embedded-rdp") {
                                    "rdp.desktop.default_embedded"
                                } else {
                                    "rdp.desktop.unavailable"
                                })),
                        )
                    },
                )
        };

        let frames = section_frames(
            draft_id,
            kind_layout.kind_index(),
            state.expanded,
            &scroll_handle,
            window,
            cx,
        );
        let section = |kind: EditorSection,
                       icon: Icon,
                       label: &str,
                       summary: String,
                       fields: Box<dyn FnOnce() -> SectionFields + '_>| {
            let frame = frames[kind as usize];
            let expanded = state.expanded == Some(kind);
            let label = i18n::string(label);
            let id = match kind {
                EditorSection::Organization => "host-editor-organization",
                EditorSection::Route => "host-editor-route",
                EditorSection::Startup => "host-editor-startup",
                EditorSection::Terminal => "host-editor-terminal",
                EditorSection::RdpDisplay => "host-editor-rdp-display",
                EditorSection::RdpDevices => "host-editor-rdp-devices",
                EditorSection::RdpKeyboard => "host-editor-rdp-keyboard",
            };
            let controller = controller.clone();
            // Extend the highlight into the drawer gutters without moving the icons.
            let outset = px(10.);
            let header = Button::new(id)
                .ghost()
                .mx(-outset)
                .px(outset)
                .my(space(3.))
                .py_0()
                .h(space(37.))
                .rounded(px(12.))
                .toggled(expanded)
                .accessibility_label(label.clone())
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap(space(10.))
                        .text_size(space(14.))
                        .text_color(rgb(roles.on_surface))
                        .child(
                            icon.size(space(17.))
                                .text_color(rgb(roles.on_surface_variant))
                                .flex_shrink_0(),
                        )
                        .child(div().flex_shrink_0().child(label))
                        .child(drawer::subtitle(summary).flex_1().text_right())
                        .child(
                            Icon::new(AppIcon::ChevronDown)
                                .rotate(gpui_kit::radians(-std::f32::consts::PI * frame.rotation))
                                .size(space(15.))
                                .flex_shrink_0(),
                        ),
                )
                .on_click(move |_, _, cx| {
                    controller.update(cx, |owner, cx| {
                        owner.editor_state.borrow_mut().expanded = (!expanded).then_some(kind);
                        cx.notify();
                    })
                });
            v_flex()
                .w_full()
                .border_t_1()
                .border_color(rgb(roles.outline_variant).opacity(0.45))
                .child(header)
                .children(frame.panel(id, expanded, fields, cx))
        };
        let mut route = Vec::new();
        if let Some(proxy) = host_editor
            .entry_proxy_select
            .read(cx)
            .selected_value()
            .and_then(Option::as_ref)
        {
            route.push(
                self.proxies
                    .borrow()
                    .iter()
                    .find(|v| v.id == *proxy)
                    .map(|v| v.connection_label())
                    .unwrap_or_else(|| proxy.clone()),
            );
        }
        if kind_layout.shows_proxy_jump() {
            for id in &host_editor.proxy_jump_profile_ids {
                route.push(
                    profiles
                        .iter()
                        .find(|p| p.id == *id)
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| id.clone()),
                );
            }
        }
        let route_label = if route.is_empty() {
            i18n::string("editor_drawer.direct")
        } else {
            route.join(" → ")
        };
        let configured = host_editor
            .environment_variable_rows
            .iter()
            .any(|row| !row.name_input.read(cx).value().is_empty())
            || !host_editor
                .startup_command_input
                .read(cx)
                .value()
                .is_empty();
        let terminal_label = if kind_layout.shows_shell_type() {
            let key = [
                "hosts.editor.shell_types.posix",
                "hosts.editor.shell_types.fish",
                "hosts.editor.shell_types.powershell",
                "hosts.editor.shell_types.cmd",
            ][shell_type_selected_index];
            format!("{} · {}", i18n::string(key), self.session_charset_value(cx))
        } else {
            self.session_charset_value(cx)
        };
        let advanced = v_flex()
            .w_full()
            .px(px(20.))
            .py(space(4.))
            .child(section(
                EditorSection::Organization,
                Icon::new(AppIcon::Folder),
                if kind_layout.shows_group() {
                    "editor_drawer.group"
                } else {
                    "hosts.editor.fields.tags"
                },
                organization_summary,
                Box::new(organization),
            ))
            .when(kind_layout.is_rdp(), |rows| {
                let route = &host_editor.rdp_route;
                let settings = rdp_settings::preferences(route);
                let embedded = rdp_settings::embedded(route);
                rows.child(section(
                    EditorSection::Route,
                    Icon::new(AppIcon::Forward),
                    "rdp.desktop.connection_group",
                    rdp_settings::connection_summary(route),
                    Box::new(rdp_connection),
                ))
                .child(section(
                    EditorSection::RdpDisplay,
                    Icon::new(AppIcon::Computer),
                    "rdp.desktop.display_group",
                    rdp_settings::display_summary(settings),
                    Box::new(|| rdp_settings::display(&controller, settings)),
                ))
                .child(section(
                    EditorSection::RdpDevices,
                    Icon::new(gpui_kit::assets::IconName::Headphones),
                    "rdp.desktop.devices",
                    rdp_settings::devices_summary(settings),
                    Box::new(|| rdp_settings::devices(&controller, settings, embedded)),
                ))
                .child(section(
                    EditorSection::RdpKeyboard,
                    Icon::new(gpui_kit::assets::IconName::Keyboard),
                    "rdp.desktop.keyboard",
                    rdp_settings::keyboard_summary(settings),
                    Box::new(|| rdp_settings::keyboard(&controller, settings, embedded)),
                ))
            })
            .when(kind_layout.shows_remote_advanced_fields(), |rows| {
                rows.child(section(
                    EditorSection::Route,
                    Icon::new(AppIcon::Forward),
                    if kind_layout.is_telnet() {
                        "hosts.editor.entry_proxy.label"
                    } else {
                        "editor_drawer.proxy"
                    },
                    route_label,
                    Box::new(route_options),
                ))
            })
            .when(!kind_layout.is_desktop(), |rows| {
                rows.child(section(
                    EditorSection::Startup,
                    Icon::new(AppIcon::Computer),
                    if kind_layout.is_local() {
                        "hosts.editor.environment_variables.section_title"
                    } else if kind_layout.is_telnet() {
                        "hosts.editor.fields.startup_command"
                    } else {
                        "editor_drawer.startup"
                    },
                    i18n::string(if configured {
                        "editor_drawer.configured"
                    } else {
                        "hosts.editor.values.default"
                    }),
                    Box::new(startup_options),
                ))
                .child(section(
                    EditorSection::Terminal,
                    Icon::new(AppIcon::Sliders),
                    "hosts.editor.sections.terminal",
                    terminal_label,
                    Box::new(terminal_options),
                ))
            });
        let picker = icon_picker.panel(&controller, window, cx);
        let main = drawer::stack()
            .child(v_flex().w_full().min_w_0().children(picker).child(endpoint))
            .when(
                !host_editor_is_new
                    && host_editor.original_kind != host_editor.profile_kind
                    && (kind_layout.is_desktop()
                        || saved.is_some_and(|p| {
                            p.is_remote_desktop()
                                || p.has_stored_password
                                || p.has_stored_passphrase
                        })),
                |body| {
                    body.child(
                        div()
                            .text_sm()
                            .text_color(ShellColors::current().muted)
                            .child(i18n::string(
                                if kind_layout.is_desktop()
                                    || saved.is_some_and(|p| p.is_remote_desktop())
                                {
                                    "hosts.editor.rdp_change_hint"
                                } else {
                                    "hosts.editor.protocol_change_hint"
                                },
                            )),
                    )
                },
            )
            .when(kind_layout.is_vnc(), |body| {
                body.child(desktop::vnc_options(
                    &controller,
                    &host_editor,
                    &profiles,
                    self.editing_profile_id(),
                    cx,
                ))
            })
            .when(kind_layout.shows_credentials(), |body| {
                body.child(crate::ui::components::ContentMotion::fields(
                    ("host-login", draft_id),
                    usize::from(vnc_ard),
                    credentials_section(),
                ))
            })
            .when(kind_layout.is_vnc(), |body| {
                body.child(
                    div()
                        .text_sm()
                        .text_color(ShellColors::current().muted)
                        .child(i18n::string("vnc.save_hint")),
                )
            })
            .when(kind_layout.is_rdp(), |body| {
                body.child(
                    div()
                        .text_sm()
                        .text_color(ShellColors::current().muted)
                        .child(i18n::string("rdp.desktop.local")),
                )
            })
            .when(kind_layout.is_telnet(), |body| body.child(telnet_options()))
            .when(kind_layout.shows_terminal_section(), |body| {
                body.child(terminal_section())
            });
        let body = div()
            .relative()
            .size_full()
            .child(
                v_flex()
                    .id("host-editor-scroll")
                    .test_support()
                    .size_full()
                    .track_scroll(&scroll_handle)
                    .overflow_y_scroll()
                    .child(main.flex_shrink_0())
                    .child(advanced.flex_shrink_0()),
            )
            .vertical_scrollbar(&scroll_handle);

        let mut footer_actions = Vec::new();
        if kind_layout.shows_test_connection() {
            let owner = controller.clone();
            footer_actions.push(
                editor_footer_button(
                    "host-editor-test-connection",
                    i18n::string(if connection_test_in_progress {
                        "editor_drawer.stop"
                    } else {
                        "hosts.editor.buttons.test_connection"
                    }),
                    Some(if connection_test_in_progress {
                        AppIcon::Close
                    } else {
                        AppIcon::Radio
                    }),
                    EditorFooterActionTone::Tonal,
                    cx,
                    move |window, cx| {
                        if connection_test_in_progress {
                            owner.read(cx).clear_test_feedback();
                            connection_test.cancel(cx);
                        } else {
                            on_test_connection(window, cx)
                        }
                    },
                )
                .into_any_element(),
            );
            footer_actions.push(div().flex_1().into_any_element());
        }
        footer_actions.push(
            editor_footer_button(
                "host-editor-cancel",
                i18n::string("dialogs.common.cancel"),
                None,
                EditorFooterActionTone::Text,
                cx,
                drawer::close_action(controller.clone()),
            )
            .into_any_element(),
        );
        footer_actions.push(
            editor_footer_button(
                "host-editor-save",
                i18n::string(if self.saving.get().is_some() {
                    "persistence.saving"
                } else {
                    "hosts.editor.buttons.save"
                }),
                Some(AppIcon::Check),
                EditorFooterActionTone::Primary,
                cx,
                on_save,
            )
            .into_any_element(),
        );

        let feedback = self.test_feedback.borrow().clone();
        let footer = v_flex()
            .w_full()
            .gap(space(8.))
            .when_some(feedback, |footer, state| {
                let (color, icon, text) = match state {
                    HostEditorFeedback::Running { phase, .. } => {
                        (roles.primary, md3_spinner(16.).into_any_element(), phase)
                    }
                    HostEditorFeedback::Succeeded(elapsed) => (
                        material.extended.success.color,
                        Icon::new(AppIcon::Check)
                            .size(space(16.))
                            .into_any_element(),
                        i18n::string_args(
                            "editor_drawer.success",
                            &[("ms", &elapsed.as_millis().to_string())],
                        ),
                    ),
                    HostEditorFeedback::Failed(error) => (
                        roles.error,
                        Icon::new(AppIcon::Close)
                            .size(space(16.))
                            .into_any_element(),
                        error,
                    ),
                };
                footer.child(
                    h_flex()
                        .id("host-editor-connection-test-panel")
                        .test_support()
                        .w_full()
                        .gap_2()
                        .text_color(rgb(color))
                        .child(icon)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .max_h(space(64.))
                                .overflow_y_scrollbar()
                                .text_size(space(13.))
                                .line_height(space(18.))
                                .child(text),
                        ),
                )
            })
            .child(editor_footer_actions(footer_actions));
        drawer::frame(("host-draft", draft_id), header, body, footer)
            .id("host-editor-sidebar")
            .role(gpui_kit::Role::Group)
            .aria_label(title)
    }
}
