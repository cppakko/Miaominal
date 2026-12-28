use crate::ui::assets::AppIcon;
use crate::ui::components::animation::drawer_presentation;
use crate::ui::components::catalog_card::{
    card_feedback, catalog_card_content, catalog_card_icon, catalog_card_subtitle,
    catalog_card_surface, catalog_card_title,
};
use crate::ui::components::empty_state::{EmptyState, EmptyStateSize};
use crate::ui::components::shell_tokens::{ShellColors, ShellMetrics, space};
use crate::ui::components::{CatalogLayout, animated_card_collection};
use crate::ui::components::{
    EditorFooterActionTone, SegmentedSwitch, TextInputSurface, dock_action_button,
    editor_footer_actions, editor_footer_button, list_item_card, md3_select, md3_spinner,
    md3_switch, page_section_title, view_mode_switcher,
};
use crate::ui::components::{editor_drawer as drawer, page_primary_icon_tile};
use crate::ui::contracts::navigation::ProfileViewMode;
use crate::ui::features::forwarding::ForwardingController;
use crate::ui::i18n;
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, MouseButton, Window, div, px, rgb};
use miaominal_core::profile::{PortForwardKind, PortForwardRule, SessionProfile};
use miaominal_services::PortForwardRuntimeState;

use super::{
    components::{forwarding_empty_state, forwarding_section},
    render_helpers::{
        ForwardRuleActions, build_forward_rule_context_menu, forward_rule_display_label,
        render_forward_endpoint_editor,
    },
};

const FORWARD_RULE_CARD_ACTION_WIDTH: f32 = 52.0;

#[derive(Clone, Copy)]
struct ForwardRuleConnectionUiState {
    session_active: bool,
    connected: bool,
    connecting: bool,
}

impl ForwardRuleConnectionUiState {
    fn from_runtime(state: Option<&PortForwardRuntimeState>) -> Self {
        Self {
            session_active: state.is_some_and(PortForwardRuntimeState::is_active),
            connected: matches!(state, Some(PortForwardRuntimeState::Running)),
            connecting: matches!(
                state,
                Some(
                    PortForwardRuntimeState::Starting
                        | PortForwardRuntimeState::Reconnecting { .. }
                        | PortForwardRuntimeState::Stopping
                )
            ),
        }
    }
}

fn render_forward_rule_connection_control(
    actions: ForwardRuleActions,
    profile_id: String,
    rule_id: String,
    switch_id: String,
    state: ForwardRuleConnectionUiState,
) -> gpui_kit::AnyElement {
    div()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(if state.connecting {
            div()
                .min_w(px(44.0))
                .min_h(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .child(md3_spinner(18.0))
                .into_any_element()
        } else {
            md3_switch(switch_id)
                .checked(state.connected)
                .tooltip(i18n::string("forwarding.tooltips.toggle_rule"))
                .on_click(move |enabled, _window, cx| {
                    let profile_id = profile_id.clone();
                    let rule_id = rule_id.clone();
                    actions.set_enabled(profile_id, rule_id, *enabled, cx);
                })
                .into_any_element()
        })
        .into_any_element()
}

fn render_forward_rule_card(
    controller: Entity<ForwardingController>,
    actions: ForwardRuleActions,
    profile: &SessionProfile,
    rule: &PortForwardRule,
    state: ForwardRuleConnectionUiState,
    editing: bool,
) -> impl IntoElement {
    let item_id = format!("forward-rule-card-{}-{}", profile.id, rule.id);
    let switch_id = format!("forward-rule-switch-{}-{}", profile.id, rule.id);
    let menu_profile_id = profile.id.clone();
    let menu_rule_id = rule.id.clone();
    let menu_listen_host = rule.listen_host.clone();
    let menu_listen_port = rule.listen_port;
    let menu_kind = rule.kind;
    let click_profile_id = profile.id.clone();
    let click_rule_id = rule.id.clone();
    let title = forward_rule_display_label(rule);
    let click_controller = controller.clone();
    let menu_controller = controller;
    let control = render_forward_rule_connection_control(
        actions.clone(),
        profile.id.clone(),
        rule.id.clone(),
        switch_id,
        state,
    );

    card_feedback(
        catalog_card_surface().id(item_id),
        editing.then(|| ShellColors::current().selected),
    )
    .cursor_pointer()
    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
        ForwardingController::request_rule_edit(
            &click_controller,
            click_profile_id.clone(),
            click_rule_id.clone(),
            window,
            cx,
        );
    })
    .context_menu(move |menu, _window, _cx| {
        build_forward_rule_context_menu(
            menu,
            menu_controller.clone(),
            actions.clone(),
            menu_profile_id.clone(),
            menu_rule_id.clone(),
            state.session_active,
            menu_listen_host.clone(),
            menu_listen_port,
            menu_kind,
        )
    })
    .child(catalog_card_content(
        catalog_card_icon(AppIcon::Forward),
        catalog_card_title(title),
        Some(profile.name.clone().into()),
        Some(
            div()
                .flex_shrink_0()
                .w(px(FORWARD_RULE_CARD_ACTION_WIDTH))
                .flex()
                .items_center()
                .justify_center()
                .child(control)
                .into_any_element(),
        ),
        None,
    ))
}

fn render_forward_rule_list_row(
    controller: Entity<ForwardingController>,
    actions: ForwardRuleActions,
    profile: &SessionProfile,
    rule: &PortForwardRule,
    state: ForwardRuleConnectionUiState,
    editing: bool,
) -> impl IntoElement {
    let item_id = format!("forward-rule-row-{}-{}", profile.id, rule.id);
    let switch_id = format!("forward-rule-list-switch-{}-{}", profile.id, rule.id);
    let menu_profile_id = profile.id.clone();
    let menu_rule_id = rule.id.clone();
    let menu_listen_host = rule.listen_host.clone();
    let menu_listen_port = rule.listen_port;
    let menu_kind = rule.kind;
    let click_profile_id = profile.id.clone();
    let click_rule_id = rule.id.clone();
    let title = forward_rule_display_label(rule);
    let click_controller = controller.clone();
    let menu_controller = controller;
    let control = render_forward_rule_connection_control(
        actions.clone(),
        profile.id.clone(),
        rule.id.clone(),
        switch_id,
        state,
    );

    card_feedback(
        list_item_card(
            catalog_card_icon(AppIcon::Forward).into_any_element(),
            v_flex()
                .flex_1()
                .min_w(px(0.0))
                .justify_center()
                .child(catalog_card_title(title))
                .child(catalog_card_subtitle(profile.name.clone()))
                .into_any_element(),
            None,
            Some(
                h_flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(control)
                    .into_any_element(),
            ),
            move |window, cx| {
                ForwardingController::request_rule_edit(
                    &click_controller,
                    click_profile_id.clone(),
                    click_rule_id.clone(),
                    window,
                    cx,
                );
            },
        )
        .id(item_id),
        editing.then(|| ShellColors::current().selected),
    )
    .cursor_pointer()
    .context_menu(move |menu, _window, _cx| {
        build_forward_rule_context_menu(
            menu,
            menu_controller.clone(),
            actions.clone(),
            menu_profile_id.clone(),
            menu_rule_id.clone(),
            state.session_active,
            menu_listen_host.clone(),
            menu_listen_port,
            menu_kind,
        )
    })
    .border_0()
}

fn route_stop(content: impl IntoElement, first: bool, last: bool) -> impl IntoElement {
    let roles = miaominal_settings::current_theme().material.roles;
    div()
        .w_full()
        .relative()
        .pl(px(28.))
        .when(!first, |row| {
            row.child(
                div()
                    .absolute()
                    .left(px(7.))
                    .top(px(-16.))
                    .h(space(55.))
                    .w(px(2.))
                    .bg(rgb(roles.outline_variant)),
            )
        })
        .when(!last, |row| {
            row.child(
                div()
                    .absolute()
                    .left(px(7.))
                    .top(space(49.))
                    .bottom(px(-16.))
                    .w(px(2.))
                    .bg(rgb(roles.outline_variant)),
            )
        })
        .child(
            div()
                .absolute()
                .left(px(2.))
                .top(space(38.))
                .size(px(12.))
                .rounded_full()
                .border_2()
                .border_color(rgb(roles.primary))
                .bg(rgb(if last {
                    roles.primary
                } else {
                    roles.surface_container
                })),
        )
        .child(content)
}

impl ForwardingController {
    fn render_port_forward_rule_composer(
        &self,
        controller: Entity<Self>,
        profiles: &[SessionProfile],

        kind: PortForwardKind,
        is_editing_rule: bool,
    ) -> gpui_kit::AnyElement {
        let forms = self.forms.clone();
        let material = miaominal_settings::current_theme().material;
        let text_muted = crate::ui::theme::palette_tone_rgb(
            material.palettes.neutral_variant,
            if material.dark { 65 } else { 50 },
        );
        let forward_kind_selected_index = match kind {
            PortForwardKind::Local => 0,
            PortForwardKind::Remote => 1,
            PortForwardKind::Dynamic => 2,
        };
        let is_dynamic = kind == PortForwardKind::Dynamic;
        let (listen_title, destination_title) = match kind {
            PortForwardKind::Local => (
                "forwarding.editor.listen_locally",
                Some("forwarding.editor.destination_behind_ssh_host"),
            ),
            PortForwardKind::Remote => (
                "forwarding.editor.expose_on_ssh_host",
                Some("forwarding.editor.destination_on_this_machine"),
            ),
            PortForwardKind::Dynamic => ("forwarding.editor.listen_socks5_locally", None),
        };
        let profile_select = md3_select(&forms.profile_select)
            .large()
            .w_full()
            .rounded(px(14.0))
            .border_0()
            .bg(rgb(TextInputSurface::Editor.background()))
            .icon(IconName::Search)
            .cleanable(!is_editing_rule)
            .search_placeholder(i18n::string("forwarding.editor.search_host_profiles"))
            .placeholder(if profiles.is_empty() {
                i18n::string("forwarding.editor.no_saved_host_profiles")
            } else {
                i18n::string("forwarding.editor.select_host_profile")
            })
            .disabled(profiles.is_empty() || is_editing_rule);
        let forward_kind_tabs = SegmentedSwitch::new("port-forward-editor-kind")
            .selected_index(forward_kind_selected_index)
            .width(drawer::CONTENT_WIDTH)
            .height(38.0)
            .padding(2.0)
            .item(i18n::string("forwarding.editor.local"))
            .item(i18n::string("forwarding.editor.remote"))
            .item(i18n::string("forwarding.editor.dynamic"))
            .on_click({
                let controller = controller.clone();
                move |index, _, cx| {
                    let kind = match index {
                        0 => PortForwardKind::Local,
                        1 => PortForwardKind::Remote,
                        2 => PortForwardKind::Dynamic,
                        _ => return,
                    };
                    controller.update(cx, |controller, cx| {
                        controller.set_port_forward_kind(kind, cx);
                    });
                }
            });

        let host = drawer::field(
            i18n::string("forwarding.fields.ssh_host_profile"),
            profile_select,
        )
        .when(is_editing_rule, |field| {
            field.child(
                div()
                    .text_size(space(12.))
                    .text_color(rgb(text_muted))
                    .child(i18n::string("forwarding.editor.profile_switching_disabled")),
            )
        });
        v_flex()
            .w_full()
            .gap(space(14.))
            .child(drawer::field(
                i18n::string("forwarding.fields.mode"),
                forward_kind_tabs,
            ))
            .child(route_stop(
                render_forward_endpoint_editor(
                    i18n::string(listen_title),
                    forms.listen_host_input.clone(),
                    forms.listen_port_input.clone(),
                ),
                true,
                false,
            ))
            .child(route_stop(host, false, is_dynamic))
            .when_some(destination_title, |row, title| {
                row.child(route_stop(
                    render_forward_endpoint_editor(
                        i18n::string(title),
                        forms.target_host_input.clone(),
                        forms.target_port_input.clone(),
                    ),
                    false,
                    true,
                ))
            })
            .into_any_element()
    }

    /// The page's create command, docked into the bottom navigation bar.
    pub(in crate::ui) fn render_forward_dock_action(
        &self,
        controller: Entity<Self>,
        cx: &App,
    ) -> gpui_kit::AnyElement {
        dock_action_button(
            "forwarding-create-fab",
            i18n::string("forwarding.actions.create_rule"),
            cx,
            move |window, cx| {
                controller.update(cx, |controller, cx| {
                    controller.open_port_forward_panel(window, cx);
                });
            },
        )
        .into_any_element()
    }

    pub(in crate::ui) fn render_port_forward_editor_sidebar(
        &self,
        controller: Entity<Self>,
        on_save: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &App,
    ) -> impl IntoElement {
        let state = self.editor_state();
        let editor_state = drawer_presentation(
            "forward-editor-selection",
            state.port_forward_editor_open,
            state,
            window,
        );
        let profiles = self.profiles();
        let selected_rule_label = editor_state
            .port_forward_editor_profile_id
            .as_deref()
            .zip(editor_state.port_forward_editor_rule_id.as_deref())
            .and_then(|(profile_id, rule_id)| {
                profiles
                    .iter()
                    .find(|profile| profile.id == profile_id)
                    .and_then(|profile| {
                        profile
                            .port_forwarding_rules
                            .iter()
                            .find(|rule| rule.id == rule_id)
                    })
            })
            .map(forward_rule_display_label);
        let is_editing_rule = selected_rule_label.is_some();
        let selected_rule_target = editor_state
            .port_forward_editor_profile_id
            .as_deref()
            .zip(editor_state.port_forward_editor_rule_id.as_deref())
            .map(|(profile_id, rule_id)| (profile_id.to_string(), rule_id.to_string()));
        let selected_profile = editor_state
            .port_forward_editor_profile_id
            .as_deref()
            .and_then(|profile_id| profiles.iter().find(|profile| profile.id == profile_id));

        let draft_id = selected_rule_target
            .as_ref()
            .map(|(profile, rule)| format!("forwarding-{profile}-{rule}"))
            .unwrap_or_else(|| "new-forwarding".into());
        let more = selected_rule_target.map(|(profile_id, rule_id)| {
            let owner = controller.clone();
            drawer::more(
                "forwarding-editor-delete",
                i18n::string("forwarding.actions.delete_rule"),
                move |cx| {
                    owner.update(cx, |this, cx| {
                        this.request_port_forward_rule_removal(&profile_id, &rule_id, cx)
                    })
                },
            )
        });
        let close = controller.clone();
        let subtitle = if let Some(profile) = selected_profile {
            let active = self
                .runtime
                .online_session_count_for_profile(&profile.id, cx)
                .to_string();
            i18n::string_args(
                "editor_drawer.route_summary",
                &[
                    ("name", &profile.name),
                    ("rules", &profile.port_forwarding_rules.len().to_string()),
                    ("online", &active),
                ],
            )
        } else {
            i18n::string(if is_editing_rule {
                "forwarding.editor.edit_tunnel_rule"
            } else {
                "forwarding.editor.add_tunnel_rule"
            })
        };
        let header = drawer::header(
            page_primary_icon_tile(AppIcon::Forward, 44., 16.),
            drawer::name(
                &self.forms.label_input,
                i18n::string("forwarding.fields.label"),
            ),
            drawer::subtitle(subtitle),
            more,
            drawer::close_action(close),
        );
        let mut footer_actions = Vec::new();
        footer_actions.push(
            editor_footer_button(
                "forwarding-editor-cancel",
                i18n::string("forwarding.actions.cancel"),
                None,
                EditorFooterActionTone::Text,
                cx,
                drawer::close_action(controller.clone()),
            )
            .into_any_element(),
        );
        footer_actions.push(
            editor_footer_button(
                "forwarding-editor-save",
                if is_editing_rule {
                    i18n::string("forwarding.actions.save_rule")
                } else {
                    i18n::string("forwarding.actions.create_rule")
                },
                Some(AppIcon::Check),
                EditorFooterActionTone::Primary,
                cx,
                on_save,
            )
            .into_any_element(),
        );
        let footer = editor_footer_actions(footer_actions);

        let body = if profiles.is_empty() {
            EmptyState::new(
                AppIcon::Computer,
                i18n::string("forwarding.empty.no_hosts_available_title"),
            )
            .description(i18n::string("forwarding.empty.no_hosts_available"))
            .size(EmptyStateSize::Panel)
            .build_page()
            .into_any_element()
        } else {
            drawer::scroll(self.render_port_forward_rule_composer(
                controller,
                &profiles,
                editor_state.port_forward_kind,
                is_editing_rule,
            ))
            .into_any_element()
        };
        let footer = drawer::footer_with_error(footer, self.validation_error.borrow().clone());
        drawer::frame(gpui_kit::SharedString::from(draft_id), header, body, footer)
            .id("port-forward-editor-sidebar")
    }

    fn render_port_forward_saved_rules(
        &self,
        controller: Entity<Self>,
        actions: ForwardRuleActions,
        layout: CatalogLayout,
    ) -> gpui_kit::AnyElement {
        let profiles = self.profiles();
        let rules_with_profiles: Vec<_> = profiles
            .iter()
            .enumerate()
            .flat_map(|(profile_index, profile)| {
                profile
                    .port_forwarding_rules
                    .iter()
                    .map(move |rule| (profile_index, profile, rule))
            })
            .collect();

        if rules_with_profiles.is_empty() {
            return forwarding_section(forwarding_empty_state(i18n::string(
                "forwarding.empty.no_rules",
            )))
            .into_any_element();
        }

        let is_list = self.view_mode.get() == ProfileViewMode::List;
        let editing_rule_key = self.editing_rule_key();
        let mut rules = Vec::with_capacity(rules_with_profiles.len());

        for (_profile_index, profile, rule) in rules_with_profiles {
            let runtime_state = self.port_forward_rule_runtime_state(&profile.id, &rule.id);
            let state = ForwardRuleConnectionUiState::from_runtime(runtime_state.as_ref());
            let editing = editing_rule_key
                .as_ref()
                .is_some_and(|(profile_id, rule_id)| {
                    *profile_id == profile.id && *rule_id == rule.id
                });

            let item = if is_list {
                render_forward_rule_list_row(
                    controller.clone(),
                    actions.clone(),
                    profile,
                    rule,
                    state,
                    editing,
                )
                .into_any_element()
            } else {
                render_forward_rule_card(
                    controller.clone(),
                    actions.clone(),
                    profile,
                    rule,
                    state,
                    editing,
                )
                .into_any_element()
            };
            rules.push((
                format!("forward-rule-layout-{}-{}", profile.id, rule.id).into(),
                item,
            ));
        }

        let rules = animated_card_collection(
            "forwarding-grid",
            self.view_mode.get(),
            layout.columns(),
            8.0,
            rules,
        );

        v_flex()
            .w_full()
            .min_w_0()
            .gap_4()
            .child(page_section_title(i18n::string(
                "forwarding.page.forwarding_rules",
            )))
            .child(rules)
            .into_any_element()
    }

    pub(in crate::ui) fn render_forward_page(
        &self,
        controller: Entity<Self>,
        layout: CatalogLayout,
        _cx: &App,
    ) -> gpui_kit::AnyElement {
        let actions = ForwardRuleActions::new(controller.clone());
        let profiles = self.profiles();
        let total_rules = profiles
            .iter()
            .map(|profile| profile.port_forwarding_rules.len())
            .sum::<usize>();

        if profiles.is_empty() {
            return EmptyState::new(
                AppIcon::Computer,
                i18n::string("forwarding.empty.no_host_profiles_title"),
            )
            .description(i18n::string("forwarding.empty.no_host_profiles"))
            .size(layout.empty_state_size)
            .build_page()
            .pb(space(layout.nav_clearance))
            .into_any_element();
        }

        if total_rules == 0 {
            return EmptyState::new(
                AppIcon::Forward,
                i18n::string("forwarding.empty.no_rules_title"),
            )
            .description(i18n::string("forwarding.empty.no_rules"))
            .size(layout.empty_state_size)
            .build_page()
            .pb(space(layout.nav_clearance))
            .into_any_element();
        }

        let header = v_flex()
            .w_full()
            .gap_4()
            .px(space(ShellMetrics::CATALOG_INSET))
            .child(
                h_flex()
                    .w_full()
                    .max_w(space(ShellMetrics::CONTENT_MAX_WIDTH))
                    .mx_auto()
                    .justify_end()
                    .child(view_mode_switcher(
                        "forwarding-view-mode",
                        self.view_mode.get(),
                        {
                            let controller = controller.clone();
                            move |mode, _, cx| {
                                controller.update(cx, |controller, cx| {
                                    controller.set_forward_view_mode(mode, cx);
                                });
                            }
                        },
                    )),
            );

        div()
            .size_full()
            .overflow_hidden()
            .child(
                v_flex()
                    .size_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .gap_4()
                    .child(header)
                    .child(
                        div().flex_1().min_w(px(0.0)).min_h(px(0.0)).child(
                            div().size_full().overflow_y_scrollbar().child(
                                div().px(space(ShellMetrics::CATALOG_INSET)).child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .max_w(space(ShellMetrics::CONTENT_MAX_WIDTH))
                                        .mx_auto()
                                        .pt_5()
                                        .pb(space(12.0 + layout.nav_clearance))
                                        .child(self.render_port_forward_saved_rules(
                                            controller, actions, layout,
                                        )),
                                ),
                            ),
                        ),
                    ),
            )
            .into_any_element()
    }

    /// The rule card's context menu, for a rule shown outside this page.
    pub(in crate::ui) fn build_search_context_menu(
        &self,
        controller: Entity<Self>,
        menu: gpui_kit::component::menu::PopupMenu,
        profile_id: &str,
        rule_id: &str,
        on_edit: impl Fn(String, String, &mut Window, &mut App) + 'static,
    ) -> gpui_kit::component::menu::PopupMenu {
        let profiles = self.profiles();
        let Some(rule) = profiles
            .iter()
            .find(|profile| profile.id == profile_id)
            .and_then(|profile| {
                profile
                    .port_forwarding_rules
                    .iter()
                    .find(|rule| rule.id == rule_id)
            })
        else {
            return menu;
        };
        let runtime_state = self.port_forward_rule_runtime_state(profile_id, rule_id);
        let state = ForwardRuleConnectionUiState::from_runtime(runtime_state.as_ref());
        build_forward_rule_context_menu(
            menu,
            controller.clone(),
            ForwardRuleActions::new(controller).with_edit(on_edit),
            profile_id.to_owned(),
            rule_id.to_owned(),
            state.session_active,
            rule.listen_host.clone(),
            rule.listen_port,
            rule.kind,
        )
    }
}

#[cfg(test)]
mod connection_ui_state_tests {
    use super::*;

    #[test]
    fn runtime_state_drives_forwarding_status_without_a_status_tab() {
        let running =
            ForwardRuleConnectionUiState::from_runtime(Some(&PortForwardRuntimeState::Running));
        assert!(running.session_active);
        assert!(running.connected);
        assert!(!running.connecting);

        let reconnecting = ForwardRuleConnectionUiState::from_runtime(Some(
            &PortForwardRuntimeState::Reconnecting {
                error: "retry".into(),
                attempt: 1,
                max_attempts: 10,
                retry_after_secs: 1,
            },
        ));
        assert!(reconnecting.session_active);
        assert!(!reconnecting.connected);
        assert!(reconnecting.connecting);

        let stopped =
            ForwardRuleConnectionUiState::from_runtime(Some(&PortForwardRuntimeState::Stopped));
        assert!(!stopped.session_active);
        assert!(!stopped.connected);
        assert!(!stopped.connecting);
    }
}
