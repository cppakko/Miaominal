use crate::ui::assets::AppIcon;
use crate::ui::components::animation::drawer_presentation;
use crate::ui::components::animation::render_rounded_prompt_overlay;
use crate::ui::components::metrics::EDITOR_DRAWER_WIDTH;
use crate::ui::components::shell_tokens::{ShellMetrics, space};
use crate::ui::components::{
    EditorFooterActionTone, editor_button, editor_footer_button, md3_spinner,
};
use crate::ui::components::{
    TextInputSurface, editor_footer_actions, icon_button, md3_select,
    surface_secret_text_input_stack, surface_text_editor_stack, surface_text_input,
    surface_text_input_action_stack, surface_text_input_stack,
};
use crate::ui::features::hosts::HostsController;
use crate::ui::utils::truncate_with_ellipsis;
use crate::ui::{
    components::{SectionCard, SegmentedSwitch},
    i18n,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::stepper::Stepper;
use gpui_kit::component::{IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, SharedString, Window, div, px, rgb};
use miaominal_core::profile::{AuthMethod, ShellType};

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::Size;
use rfd::AsyncFileDialog;

#[path = "editor/fields.rs"]
mod fields;
#[path = "editor/sections.rs"]
mod sections;

use fields::{editor_environment_variable_row, editor_static_field};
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
        let host_editor_is_new = drawer_presentation(
            "host-editor-mode",
            state.host_editor_open,
            state.host_editor_is_new,
            window,
        );
        let connection_test_in_progress = connection_test.in_progress;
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
            .width(320.0)
            .height(34.0)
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
            .height(34.0)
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
            .height(34.0)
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
            .width(320.0)
            .height(34.0)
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

        let profile_kind_tabs = SegmentedSwitch::new("host-editor-profile-kind")
            .selected_index(kind_layout.kind_index())
            .width(320.0)
            .height(34.0)
            .padding(2.0)
            .item(i18n::string("hosts.editor.profile_kinds.ssh"))
            .item(i18n::string("hosts.editor.profile_kinds.telnet"))
            .item_with_tooltip(
                i18n::string("hosts.editor.profile_kinds.local"),
                i18n::string("hosts.local_only.hint"),
            )
            .on_click({
                let controller = controller.clone();
                move |index, window, cx| {
                    let Some(kind) = HostEditorKindLayout::kind_for_index(index) else {
                        return;
                    };
                    controller.update(cx, |controller, cx| {
                        controller.set_host_editor_profile_kind(kind, window, cx);
                    });
                }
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

        let header = h_flex().w_full().items_start().gap_4().child(
            v_flex().flex_1().gap_1().child(
                div()
                    .text_size(miaominal_settings::FontSize::PageTitle.scaled())
                    .text_color(rgb(roles.on_surface))
                    .child(title),
            ),
        );

        let general_section = SectionCard::new(
            AppIcon::Notebook,
            i18n::string("hosts.editor.sections.general"),
            v_flex()
                .gap_3()
                .when(kind_layout.shows_address_fields(), |this| {
                    this.child(surface_text_input_stack(
                        i18n::string("hosts.editor.fields.address"),
                        host_editor.host_input.clone(),
                        TextInputSurface::Low,
                        false,
                    ))
                    .child(surface_text_input_stack(
                        i18n::string(kind_layout.port_label_key()),
                        host_editor.port_input.clone(),
                        TextInputSurface::Low,
                        false,
                    ))
                })
                .child(surface_text_input_stack(
                    i18n::string("hosts.editor.fields.label"),
                    host_editor.name_input.clone(),
                    TextInputSurface::Low,
                    false,
                ))
                .when(kind_layout.shows_group(), |this| {
                    this.child(
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(miaominal_settings::FontSize::Body.scaled())
                                    .text_color(rgb(roles.on_surface_variant))
                                    .child(i18n::string("hosts.editor.fields.group")),
                            )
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
                                            .bg(rgb(roles.surface_container_low))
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
                                        TextInputSurface::Low,
                                    )
                                    .large(),
                                )
                            }),
                    )
                })
                .child(surface_text_input_stack(
                    i18n::string("hosts.editor.fields.tags"),
                    host_editor.tags_input.clone(),
                    TextInputSurface::Low,
                    false,
                ))
                .when(kind_layout.shows_address_fields(), |this| {
                    this.child(editor_static_field(
                        i18n::string("hosts.editor.fields.backspace"),
                        i18n::string("hosts.editor.values.default"),
                    ))
                }),
        );

        // Telnet only offers an optional auto-login password.
        let credential_auth_method = if kind_layout.shows_auth_method() {
            auth_method
        } else {
            AuthMethod::Password
        };
        let credentials_section = || {
            SectionCard::new(
                AppIcon::Key,
                i18n::string("hosts.editor.sections.credentials"),
                v_flex()
                    .gap_3()
                    .child(surface_text_input_stack(
                        i18n::string("hosts.editor.fields.username"),
                        host_editor.username_input.clone(),
                        TextInputSurface::Low,
                        false,
                    ))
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
                    .when(credential_auth_method == AuthMethod::Password, |this| {
                        this.child(surface_secret_text_input_stack(
                            i18n::string("hosts.editor.fields.password"),
                            host_editor.password_input.clone(),
                            crate::ui::components::SecretTextInputStackOptions {
                                surface: TextInputSurface::Low,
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
                                            .text_size(miaominal_settings::FontSize::Body.scaled())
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
                                            .bg(rgb(roles.surface_container_low))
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
                            TextInputSurface::Low,
                            false,
                        ))
                    })
                    .when(credential_auth_method != AuthMethod::Password, |this| {
                        this.child(surface_text_input_stack(
                            i18n::string("hosts.editor.fields.certificate"),
                            host_editor.certificate_input.clone(),
                            TextInputSurface::Low,
                            false,
                        ))
                    }),
            )
        };

        let advanced_section = SectionCard::new(
            AppIcon::Settings,
            i18n::string("hosts.editor.sections.advanced"),
            v_flex()
                .gap_3()
                .when(kind_layout.is_telnet(), |this| {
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
                .when(kind_layout.shows_remote_advanced_fields(), |this| {
                    this.child(surface_text_editor_stack(
                    i18n::string("hosts.editor.fields.startup_command"),
                    host_editor.startup_command_input.clone(),
                    116.0,
                    TextInputSurface::Low,
                    false,
                ))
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
                                        .bg(rgb(roles.surface_container_low)),
                                ),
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
                                                                .bg(rgb(roles.surface_container_low))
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
                                .bg(rgb(roles.surface_container_low))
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
                )
                })
                .when(kind_layout.shows_environment_variables(), |this| this.child(
                    v_flex()
                        .w_full()
                        .gap_3()
                        .child(
                            div()
                                .text_size(miaominal_settings::FontSize::Body.scaled())
                                .text_color(rgb(roles.on_surface_variant))
                            .child(i18n::string("hosts.editor.environment_variables.section_title")),
                        )
                        .child(environment_variables),
                ))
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
                                .bg(rgb(roles.surface_container_low))
                                .placeholder(i18n::string(
                                    "hosts.editor.fields.search_character_set",
                                )),
                        ),
                ),
        );

        let kind_section = h_flex()
            .id("host-editor-profile-kind-section")
            .test_support()
            .w_full()
            .justify_center()
            .child(profile_kind_tabs);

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
            SectionCard::new(
                AppIcon::Computer,
                i18n::string("hosts.editor.sections.terminal"),
                v_flex()
                    .gap_3()
                    .child(surface_text_input_action_stack(
                        i18n::string("hosts.editor.fields.local_shell"),
                        host_editor.local_shell_input.clone(),
                        TextInputSurface::Low,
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
                        TextInputSurface::Low,
                        false,
                    ))
                    .child(surface_text_input_action_stack(
                        i18n::string("hosts.editor.fields.working_directory"),
                        host_editor.local_working_directory_input.clone(),
                        TextInputSurface::Low,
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
                        TextInputSurface::Low,
                        false,
                    )),
            )
        };

        let mut footer_actions = Vec::new();
        if kind_layout.shows_test_connection() {
            footer_actions.push(
                editor_footer_button(
                    "host-editor-test-connection",
                    i18n::string("hosts.editor.buttons.test_connection"),
                    None,
                    EditorFooterActionTone::Text,
                    cx,
                    on_test_connection,
                )
                .into_any_element(),
            );
        }
        if show_delete {
            footer_actions.push(
                editor_footer_button(
                    "host-editor-delete",
                    i18n::string("dialogs.profile_delete.confirm"),
                    Some(AppIcon::Trash),
                    EditorFooterActionTone::Destructive,
                    cx,
                    {
                        let controller = controller.clone();
                        move |_, cx| {
                            controller.update(cx, |controller, cx| {
                                controller.request_selected_profile_delete(cx);
                            });
                        }
                    },
                )
                .into_any_element(),
            );
        }
        footer_actions.push(
            editor_footer_button(
                "host-editor-cancel",
                i18n::string("dialogs.common.cancel"),
                Some(AppIcon::Close),
                EditorFooterActionTone::Text,
                cx,
                {
                    let controller = controller.clone();
                    move |_, cx| {
                        controller.update(cx, |controller, cx| {
                            controller.close_host_editor(cx);
                        });
                    }
                },
            )
            .into_any_element(),
        );
        footer_actions.push(
            editor_footer_button(
                "host-editor-save",
                i18n::string("hosts.editor.buttons.save"),
                Some(AppIcon::Check),
                EditorFooterActionTone::Primary,
                cx,
                on_save,
            )
            .into_any_element(),
        );
        let footer = editor_footer_actions(footer_actions);
        let connection_test_overlay = connection_test_in_progress.then(|| {
            let panel = v_flex()
                .id("host-editor-connection-test-panel")
                .mx_auto()
                .w(px(280.0))
                .items_center()
                .gap_3()
                .rounded(px(20.0))
                .bg(rgb(roles.surface_container_high))
                .p_5()
                .child(md3_spinner(48.0))
                .child(
                    div()
                        .text_size(miaominal_settings::FontSize::Input.scaled())
                        .text_color(rgb(roles.on_surface))
                        .child(i18n::string("hosts.editor.connection_test.testing")),
                )
                .child(editor_button(
                    i18n::string("dialogs.common.cancel"),
                    false,
                    false,
                    move |_, cx| {
                        connection_test.cancel(cx);
                    },
                ));
            render_rounded_prompt_overlay(
                panel.into_any_element(),
                "host-editor-connection-test",
                None,
                f32::from(miaominal_settings::scaled_font_size(
                    ShellMetrics::CARD_RADIUS,
                )),
            )
        });

        div()
            .id("host-editor-sidebar")
            .w(px(EDITOR_DRAWER_WIDTH))
            .min_w(px(360.0))
            .h_full()
            .relative()
            .rounded(space(ShellMetrics::CARD_RADIUS))
            .overflow_hidden()
            .bg(rgb(roles.surface_container))
            .child(
                v_flex()
                    .size_full()
                    .child(div().px_4().pt_4().pb_3().child(header))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .id("host-editor-scroll")
                                    .size_full()
                                    .track_scroll(&scroll_handle)
                                    .overflow_y_scroll()
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .min_h_full()
                                            .px_4()
                                            .gap_3()
                                            .pb_4()
                                            .child(kind_section)
                                            .child(general_section)
                                            .when(kind_layout.shows_credentials(), |this| {
                                                this.child(credentials_section())
                                            })
                                            .when(kind_layout.shows_terminal_section(), |this| {
                                                this.child(terminal_section())
                                            })
                                            .child(advanced_section),
                                    ),
                            )
                            .vertical_scrollbar(&scroll_handle),
                    )
                    .child(div().px_4().py_4().child(footer)),
            )
            .when_some(connection_test_overlay, |this, overlay| this.child(overlay))
    }
}
