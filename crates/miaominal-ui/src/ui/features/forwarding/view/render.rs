use crate::ui::assets::AppIcon;
use crate::ui::components::CatalogLayout;
use crate::ui::components::animation::drawer_presentation;
use crate::ui::components::catalog_card::{self as card, CardSize, CatalogCard, Mark};
use crate::ui::components::dock::{self, DockedPanel};
use crate::ui::components::editor_drawer as drawer;
use crate::ui::components::empty_state::{EmptyState, EmptyStateSize, empty_state_tonal_action};
use crate::ui::components::profile_icon::{IconPicker, ProfileEmblem};
use crate::ui::components::shell_tokens::{ShellMetrics, space};
use crate::ui::components::{
    SWITCH_HEIGHT, SWITCH_WIDTH, SegmentedSwitch, TextInputSurface, dock_action_button, md3_select,
    md3_spinner, md3_switch, page_section_title, view_mode_switcher,
};
use crate::ui::contracts::commands::AppCommand;
use crate::ui::contracts::navigation::SidebarSection;
use crate::ui::features::forwarding::ForwardingController;
use crate::ui::i18n;
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, MouseButton, Window, div, px, rgb};
use miaominal_core::profile::{PortForwardKind, PortForwardRule, ProfileIcon, SessionProfile};
use miaominal_services::PortForwardRuntimeState;

use super::{
    components::{forwarding_empty_state, forwarding_section},
    render_helpers::{
        ForwardRuleActions, build_forward_rule_context_menu, forward_rule_display_label,
        render_forward_endpoint_editor,
    },
    utils::rule_summary,
};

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
                .w(space(SWITCH_WIDTH))
                .h(space(SWITCH_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .child(md3_spinner(18.0))
                .into_any_element()
        } else {
            md3_switch(switch_id)
                .checked(state.connected)
                .accessibility_label(i18n::string("forwarding.tooltips.toggle_rule"))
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

fn forward_emblem(
    kind: PortForwardKind,
    icon: Option<&ProfileIcon>,
    favorite: bool,
) -> ProfileEmblem {
    let (shape_color, glyph) = match kind {
        PortForwardKind::Local => ((0, 0), "forward-local"),
        PortForwardKind::Remote => ((1, 3), "forward-remote"),
        PortForwardKind::Dynamic => ((2, 6), "forward-dynamic"),
    };
    ProfileEmblem::resolve(icon, favorite, shape_color, Some(glyph))
}

impl super::super::ForwardEditorState {
    fn emblem(&self) -> ProfileEmblem {
        forward_emblem(
            self.port_forward_kind,
            self.icon.custom.as_ref(),
            self.icon.favorite.unwrap_or(self.original_favorite),
        )
    }
}

fn forward_route(rule: &PortForwardRule) -> String {
    if rule.kind == PortForwardKind::Dynamic {
        format!("{} · SOCKS5", rule.listen_port)
    } else {
        format!("{} → {}", rule.listen_port, rule.target_port)
    }
}

fn render_forward_rule_card(
    controller: Entity<ForwardingController>,
    actions: ForwardRuleActions,
    profile: &SessionProfile,
    rule: &PortForwardRule,
    size: CardSize,
    cx: &App,
) -> impl IntoElement {
    let owner = controller.read(cx);
    let state = ForwardRuleConnectionUiState::from_runtime(
        owner
            .port_forward_rule_runtime_state(&profile.id, &rule.id)
            .as_ref(),
    );
    let selected = owner
        .editing_rule_key()
        .is_some_and(|(p, r)| p == profile.id && r == rule.id);
    let id = format!("{}-{}", profile.id, rule.id);
    let (item_id, switch_id) = if size.list() {
        (
            format!("forward-rule-row-{id}"),
            format!("forward-rule-list-switch-{id}"),
        )
    } else {
        (
            format!("forward-rule-card-{id}"),
            format!("forward-rule-switch-{id}"),
        )
    };
    let kind = rule.kind;
    let (mark, mode) = match kind {
        PortForwardKind::Local => (Mark::Primary, "forwarding.editor.local"),
        PortForwardKind::Remote => (Mark::Green, "forwarding.editor.remote"),
        PortForwardKind::Dynamic => (Mark::Tertiary, "forwarding.page.dynamic"),
    };
    let mode = i18n::string(mode);
    let emblem = if selected {
        owner.editor_state.borrow().emblem()
    } else {
        forward_emblem(kind, rule.icon.as_ref(), rule.is_favorite)
    };
    let host = profile.connection_label();
    let title = forward_rule_display_label(rule);
    let endpoint = if kind == PortForwardKind::Dynamic {
        format!("{}:{} · SOCKS5", rule.listen_host, rule.listen_port)
    } else {
        rule_summary(rule)
    };
    let tooltip = format!("{title} · {mode} · {host} · {endpoint}");
    let details = card::metadata()
        .child(card::reference(AppIcon::Computer, host))
        .child(card::separator())
        .child(card::code(forward_route(rule)).flex_shrink_0());
    let control = render_forward_rule_connection_control(
        actions.clone(),
        profile.id.clone(),
        rule.id.clone(),
        switch_id,
        state,
    );
    let (p, r) = (profile.id.clone(), rule.id.clone());
    let (menu_p, menu_r) = (p.clone(), r.clone());
    let listen_host = rule.listen_host.clone();
    let port = rule.listen_port;
    let menu_owner = controller.clone();
    CatalogCard {
        id: item_id.into(),
        size,
        selected,
        emblem: emblem.render(size.emblem_size()),
        title,
        badge: Some(mark.chip(mode).flex_shrink_0()),
        details,
        tooltip,
    }
    .render(card::Tail::Actions(control), cx, move |window, cx| {
        ForwardingController::request_rule_edit(&controller, p.clone(), r.clone(), window, cx);
    })
    .context_menu(move |menu, _, _| {
        build_forward_rule_context_menu(
            menu,
            menu_owner.clone(),
            actions.clone(),
            menu_p.clone(),
            menu_r.clone(),
            state.session_active,
            listen_host.clone(),
            port,
            kind,
        )
    })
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
            .child(crate::ui::components::ContentMotion::fields(
                "forward-route",
                forward_kind_selected_index,
                v_flex()
                    .w_full()
                    .gap(space(14.))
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
                    }),
            ))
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
    ) -> DockedPanel {
        let state = self.editor_state();
        let editor_state = drawer_presentation(
            "forward-editor-selection",
            state.port_forward_editor_open,
            state,
            window,
        );
        let profiles = self.profiles();
        let has_ssh_host = profiles.iter().any(SessionProfile::is_ssh);
        let selected_rule_target = editor_state
            .port_forward_editor_profile_id
            .as_deref()
            .zip(editor_state.port_forward_editor_rule_id.as_deref())
            .map(|(profile_id, rule_id)| (profile_id.to_string(), rule_id.to_string()));
        let is_editing_rule = selected_rule_target
            .as_ref()
            .is_some_and(|(profile_id, rule_id)| {
                profiles.iter().any(|profile| {
                    profile.id == *profile_id
                        && profile
                            .port_forwarding_rules
                            .iter()
                            .any(|rule| rule.id == *rule_id)
                })
            });

        let draft_id = selected_rule_target
            .as_ref()
            .map(|(profile, rule)| format!("forwarding-{profile}-{rule}"))
            .unwrap_or_else(|| "new-forwarding".into());
        let more = selected_rule_target.map(|(profile_id, rule_id)| {
            let owner = controller.clone();
            drawer::delete_action(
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
        let picker = IconPicker {
            draft: &editor_state.icon,
            search: &self.forms.icon_search,
            scroll: &self.forms.scroll,
            mark: editor_state.emblem(),
            original_favorite: editor_state.original_favorite,
            edit_label: "forwarding.editor.edit_icon",
            motion_id: ("forward-icon-motion", editor_state.icon_revision as usize).into(),
        };
        let header = drawer::header(
            picker.trigger(&controller).disabled(!has_ssh_host),
            drawer::name(
                &self.forms.label_input,
                i18n::string("forwarding.fields.label"),
            ),
            more.map(IntoElement::into_any_element),
            drawer::close_action(close),
        );
        let busy = self.saving_revision.get() == Some(self.editor_revision.get());
        let mut actions = Vec::new();
        actions.push(dock::cancel(
            "forwarding-editor-cancel",
            i18n::string("forwarding.actions.cancel"),
            busy,
            window,
            cx,
            drawer::close_action(controller.clone()),
        ));
        actions.push(
            dock::button(
                "forwarding-editor-save",
                if is_editing_rule {
                    i18n::string("forwarding.actions.save_rule")
                } else {
                    i18n::string("forwarding.actions.create_rule")
                },
                Some(AppIcon::Check),
                dock::Action::Save { busy },
                window,
                cx,
                on_save,
            )
            .into_any_element(),
        );
        let commands = dock::actions(actions);

        let body = if !has_ssh_host {
            EmptyState::new(
                AppIcon::Computer,
                i18n::string("forwarding.empty.no_hosts_available_title"),
            )
            .description(i18n::string("forwarding.empty.no_hosts_available"))
            .size(EmptyStateSize::Panel)
            .action(empty_state_tonal_action(
                "forwarding-go-to-hosts",
                Some(AppIcon::Computer),
                i18n::string("forwarding.empty.go_to_hosts"),
                cx,
                move |_, cx| {
                    controller.update(cx, |_, cx| {
                        cx.emit(AppCommand::SidebarSectionRequested(SidebarSection::Hosts));
                    });
                },
            ))
            .build_page()
            .into_any_element()
        } else {
            let content = v_flex()
                .w_full()
                .min_w_0()
                .children(picker.panel(&controller, window, cx))
                .child(self.render_port_forward_rule_composer(
                    controller,
                    &profiles,
                    editor_state.port_forward_kind,
                    is_editing_rule,
                ));
            div()
                .size_full()
                .child(
                    v_flex()
                        .id("forward-editor-scroll")
                        .size_full()
                        .track_scroll(&self.forms.scroll)
                        .overflow_y_scroll()
                        .child(
                            drawer::stack()
                                .flex_shrink_0()
                                .child(content)
                                .child(drawer::dock_clearance()),
                        ),
                )
                .vertical_scrollbar(&self.forms.scroll)
                .into_any_element()
        };
        let feedback = drawer::error_feedback(self.validation_error.borrow().clone());
        let panel = drawer::frame(
            gpui_kit::SharedString::from(draft_id),
            header,
            body,
            feedback,
        )
        .id("port-forward-editor-sidebar");
        DockedPanel::new(panel).with_action("forwarding-editor", commands)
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
            .flat_map(|(p, profile)| {
                profile
                    .port_forwarding_rules
                    .iter()
                    .enumerate()
                    .map(move |(r, rule)| {
                        (
                            format!("forward-rule-layout-{}-{}", profile.id, rule.id).into(),
                            (p, r),
                        )
                    })
            })
            .collect();

        if rules_with_profiles.is_empty() {
            return forwarding_section(forwarding_empty_state(i18n::string(
                "forwarding.empty.no_group_rules",
            )))
            .into_any_element();
        }

        let rules = layout.cards(
            "forwarding-grid",
            self.view_mode.get(),
            rules_with_profiles,
            move |(p, r), size, cx| {
                let profile = &profiles[p];
                render_forward_rule_card(
                    controller.clone(),
                    actions.clone(),
                    profile,
                    &profile.port_forwarding_rules[r],
                    size,
                    cx,
                )
                .into_any_element()
            },
        );

        rules.into_any_element()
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

        if !profiles.iter().any(SessionProfile::is_ssh) {
            return EmptyState::new(
                AppIcon::Computer,
                i18n::string("forwarding.empty.no_host_profiles_title"),
            )
            .side_icons(AppIcon::Forward, AppIcon::Key)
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
            .side_icons(AppIcon::Computer, gpui_kit::assets::IconName::Network)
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
                    .justify_between()
                    .child(page_section_title(i18n::string(
                        "forwarding.page.forwarding_rules",
                    )))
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
                    .gap(space(8.))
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
