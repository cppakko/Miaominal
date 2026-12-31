use super::super::*;
use super::session_agent_mentions;
use crate::ui::components::icon_button_with_tooltip;
use crate::ui::i18n;
use gpui_kit::component::{Disableable as _, menu::DropdownMenu as _};
use gpui_kit::{Animation, AnimationExt as _, ClipboardEntry};
use miaominal_agent::model::TokenUsage;
use miaominal_agent::policy::ApprovalMode;
use miaominal_settings::{ModelSelection, ReasoningLevel};
use std::time::Duration;

const SESSION_AGENT_SEND_PULSE_DURATION: Duration = Duration::from_millis(1100);

pub(in crate::ui::features::agent) fn format_context_usage_tooltip(
    context_usage: Option<(u64, u64)>,
    last_usage: Option<TokenUsage>,
) -> Option<String> {
    let mut lines = Vec::new();
    if let Some((used, window)) = context_usage.filter(|(_, window)| *window > 0) {
        let percent = (used.saturating_mul(100) / window).min(100);
        lines.push(i18n::string_args(
            "workspace.panel.agent.context_usage_detail",
            &[
                ("used", &used.to_string()),
                ("window", &window.to_string()),
                ("percent", &percent.to_string()),
            ],
        ));
    }
    if let Some(usage) = last_usage.filter(|usage| {
        usage.input_tokens > 0 || usage.output_tokens > 0 || usage.cached_input_tokens > 0
    }) {
        if usage.cached_input_tokens > 0 {
            lines.push(i18n::string_args(
                "workspace.panel.agent.token_usage_detail_cached",
                &[
                    ("input", &usage.input_tokens.to_string()),
                    ("cached", &usage.cached_input_tokens.to_string()),
                    ("output", &usage.output_tokens.to_string()),
                ],
            ));
        } else {
            lines.push(i18n::string_args(
                "workspace.panel.agent.token_usage_detail",
                &[
                    ("input", &usage.input_tokens.to_string()),
                    ("output", &usage.output_tokens.to_string()),
                ],
            ));
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn effort_label(level: Option<ReasoningLevel>) -> String {
    use ReasoningLevel::*;
    i18n::string(match level {
        None => "workspace.panel.agent.reasoning.default",
        Some(Off) => "workspace.panel.agent.reasoning.off",
        Some(Low) => "workspace.panel.agent.reasoning.low",
        Some(Medium) => "workspace.panel.agent.reasoning.medium",
        Some(High) => "workspace.panel.agent.reasoning.high",
        Some(XHigh) => "settings.ai_providers.ui.xhigh",
        Some(Max) => "settings.ai_providers.ui.max",
    })
}

fn agent_mode_label_key(mode: ApprovalMode) -> &'static str {
    match mode {
        ApprovalMode::ReadOnly => "agent.mode.ask",
        ApprovalMode::Standard => "agent.mode.execute",
        ApprovalMode::Cautious => "agent.mode.non_blocking",
        ApprovalMode::FullAuto => "agent.mode.full_auto",
    }
}

fn render_session_agent_mode_menu(
    agent: Entity<AgentController>,
    selected_mode: ApprovalMode,
) -> gpui_kit::AnyElement {
    let roles = miaominal_settings::current_theme().material.roles;
    let mode_label = i18n::string(agent_mode_label_key(selected_mode));
    let menu_agent = agent.clone();

    Button::new("session-agent-mode-menu")
        .ghost()
        .small()
        .compact()
        .dropdown_caret(true)
        .label(mode_label.clone())
        .tooltip(mode_label)
        .w_full()
        .min_w(px(0.0))
        .overflow_hidden()
        .rounded(px(14.0))
        .bg(rgb(roles.surface_container_high))
        .text_color(rgb(roles.on_surface))
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.min_w(180.0);
            for mode in [
                ApprovalMode::ReadOnly,
                ApprovalMode::Cautious,
                ApprovalMode::Standard,
                ApprovalMode::FullAuto,
            ] {
                let mode_agent = menu_agent.clone();
                menu = menu.item(
                    PopupMenuItem::new(i18n::string(agent_mode_label_key(mode)))
                        .checked(selected_mode == mode)
                        .on_click(move |_, _, cx| {
                            mode_agent.update(cx, |controller, cx| {
                                controller.select_agent_mode(mode, cx);
                            });
                        }),
                );
            }
            menu
        })
        .into_any_element()
}

fn render_session_agent_provider_menu(
    agent: Entity<AgentController>,
    selection: Option<ModelSelection>,
    settings: AgentPreferencesPort,
    preferences: AgentPreferencesSnapshot,
) -> gpui_kit::AnyElement {
    let roles = miaominal_settings::current_theme().material.roles;
    let selected = preferences.selected(selection.as_ref());
    let has_provider = preferences.providers().next().is_some();
    let caps = selected
        .as_ref()
        .map(|(_, m)| m.reasoning.clone())
        .unwrap_or_default();
    let current = selection
        .as_ref()
        .and_then(|s| s.reasoning_effort)
        .filter(|l| caps.accepts(*l));
    let name = effort_label(current);
    let provider_label = selected
        .as_ref()
        .map(|(_, m)| m.display_name.clone())
        .unwrap_or_else(|| i18n::string("workspace.panel.agent.provider_menu.empty"));
    let tooltip = selected.as_ref().map_or_else(
        || {
            i18n::string(if selection.is_some() {
                "workspace.panel.agent.provider_missing"
            } else {
                "workspace.panel.agent.no_provider_configured"
            })
        },
        |(p, m)| {
            if caps.levels.is_empty() {
                i18n::string_args(
                    if m.suggestions.is_empty() {
                        "workspace.panel.agent.tooltips.provider_reasoning_unsupported"
                    } else {
                        "workspace.panel.agent.tooltips.provider_reasoning_unknown"
                    },
                    &[("provider", &p.name), ("model", &m.id), ("level", &name)],
                )
            } else {
                i18n::string_args(
                    "workspace.panel.agent.tooltips.provider_and_reasoning",
                    &[("provider", &p.name), ("level", &name)],
                )
            }
        },
    );
    let reasoning_submenu_label = i18n::string_args(
        if caps.levels.is_empty() {
            "workspace.panel.agent.provider_menu.reasoning_unsupported"
        } else {
            "workspace.panel.agent.provider_menu.reasoning"
        },
        &[("level", &name)],
    );
    Button::new("session-agent-provider-menu")
        .ghost()
        .small()
        .compact()
        .dropdown_caret(true)
        .label(provider_label)
        .tooltip(tooltip)
        .disabled(!has_provider)
        .w_full()
        .min_w(px(0.0))
        .overflow_hidden()
        .rounded(px(14.0))
        .bg(rgb(roles.surface_container_high))
        .text_color(rgb(roles.on_surface))
        .dropdown_menu(move |menu, window, cx| {
            let mut menu = menu.min_w(200.);
            for provider in preferences.providers() {
                let p = provider.clone();
                let port = settings.clone();
                let target = agent.clone();
                let selected = selection.clone();
                menu = menu.submenu(provider.name.clone(), window, cx, move |mut menu, _, _| {
                    for m in p.configured_models() {
                        let r = miaominal_services::provider_service::resolve_model(&p, &m);
                        let next = ModelSelection {
                            provider_id: p.id.clone(),
                            model_id: m.id.clone(),
                            reasoning_effort: current.filter(|l| r.reasoning.accepts(*l)),
                        };
                        let checked = selected
                            .as_ref()
                            .is_some_and(|s| s.provider_id == p.id && s.model_id == m.id);
                        let writer = port.clone();
                        let controller = target.clone();
                        menu = menu.item(
                            PopupMenuItem::new(r.display_name)
                                .checked(checked)
                                .on_click(move |_, _, cx| {
                                    controller.update(cx, |owner, cx| {
                                        owner.choose_model(next.clone(), &writer, cx)
                                    });
                                }),
                        );
                    }
                    menu
                });
            }
            let Some(selected) = selection.clone() else {
                return menu;
            };
            if caps.levels.is_empty() && !caps.supports_none {
                return menu;
            }
            let levels = caps.levels.clone();
            let supports_none = caps.supports_none;
            let writer = settings.clone();
            let target = agent.clone();
            menu.separator().submenu(
                reasoning_submenu_label.clone(),
                window,
                cx,
                move |mut menu, _, _| {
                    for level in std::iter::once(None)
                        .chain(supports_none.then_some(Some(ReasoningLevel::Off)))
                        .chain(levels.iter().copied().map(Some))
                    {
                        let mut next = selected.clone();
                        next.reasoning_effort = level;
                        let controller = target.clone();
                        let port = writer.clone();
                        menu = menu.item(
                            PopupMenuItem::new(effort_label(level))
                                .checked(current == level)
                                .on_click(move |_, _, cx| {
                                    controller.update(cx, |owner, cx| {
                                        owner.choose_model(next.clone(), &port, cx)
                                    });
                                }),
                        );
                    }
                    menu
                },
            )
        })
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_session_agent_composer(
    agent_controller: &AgentController,
    agent: Entity<AgentController>,
    settings: AgentPreferencesPort,
    cx: &App,
) -> gpui_kit::AnyElement {
    let material = miaominal_settings::current_theme().material;
    let roles = material.roles;
    let text_muted = crate::ui::theme::palette_tone_rgb(
        material.palettes.neutral_variant,
        if material.dark { 65 } else { 50 },
    );
    let state = agent_controller.session_agent();
    let prompt_input = agent_controller.prompt_input();
    let selected_agent_mode = agent_controller.agent_mode();
    let preferences = settings.snapshot(cx);
    let selection = state.selection.clone();
    let selected = preferences.selected(selection.as_ref());
    let has_provider = selected.is_some();
    let vision = selected.as_ref().is_some_and(|(_, r)| r.vision);
    let context_usage = agent_controller
        .context_usage()
        .and_then(|(used, _)| selected.as_ref().map(|(_, m)| (used, m.context_window)))
        .filter(|(_, window)| *window > 0);
    let last_token_usage = agent_controller.last_token_usage();
    let can_compact_context = agent_controller.can_compact_session_agent_context();
    let context_usage_label = context_usage.map(|(used, window)| {
        let percent = (used.saturating_mul(100) / window).min(100);
        i18n::string_args(
            "workspace.panel.agent.context_usage",
            &[("percent", &percent.to_string())],
        )
    });
    let context_usage_tooltip = format_context_usage_tooltip(context_usage, last_token_usage)
        .unwrap_or_else(|| i18n::string("workspace.panel.agent.compact_context"));
    let compact_controller = agent.clone();
    let prompt_menu_input = prompt_input.clone();
    let pty_toggle_controller = agent.clone();
    let attach_controller = agent.clone();
    let paste_controller = agent.clone();
    let badge_controller = agent.clone();
    let mention_controller = agent.clone();
    let send_controller = agent.clone();
    let waiting = state.is_busy();
    let has_attachments = !state.pending_attachments.is_empty();
    let has_pending_images = state
        .pending_attachments
        .iter()
        .any(|attachment| attachment.is_image());
    let has_targets = !state.selected_at_targets.is_empty();
    let at_mention_query = state.at_mention_query.clone();
    let at_mention_selected_index = state.at_mention_selected_index;
    let selected_at_targets = state.selected_at_targets.clone();
    let pending_attachments = state.pending_attachments.clone();
    let exec_mode_is_pty = state.exec_mode.is_pty();
    let target_candidates = agent_controller.target_candidates();
    let image_text_fallback = has_pending_images && !vision;
    let model_agent = agent.clone();
    let badges = crate::ui::components::ContentMotion::badges(
        "session-agent-badges",
        selected_at_targets.len() + pending_attachments.len(),
        div().w_full().when(has_targets || has_attachments, |row| {
            row.child(render_composer_badge_row(
                badge_controller,
                roles,
                has_targets,
                has_attachments,
                target_candidates.clone(),
                selected_at_targets,
                pending_attachments,
            ))
        }),
    );

    div()
        .flex_shrink_0()
        .p_2()
        .relative()
        .on_drop::<ExternalPaths>({
            let drop_controller = agent.clone();
            move |paths: &ExternalPaths, _window, cx| {
                if crate::ui::contracts::workspace::is_internal_tab_drag_paths(paths, cx) {
                    return;
                }
                let local_paths: Vec<std::path::PathBuf> = paths.paths().to_vec();
                drop_controller.update(cx, |controller, cx| {
                    controller.ingest_attachment_paths_and_report(local_paths, cx);
                });
            }
        })
        .child(
            v_flex()
                .w_full()
                .gap_2()
                .when_some(at_mention_query, |this, query| {
                    this.child(
                        session_agent_mentions::render_session_agent_at_mention_popup(
                            mention_controller.clone(),
                            target_candidates.clone(),
                            query,
                            at_mention_selected_index,
                        ),
                    )
                })
                .child(
                    v_flex()
                        .rounded(px(8.0))
                        .bg(rgb(roles.surface_container_high))
                        .p_2()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_h(px(86.0))
                                .max_h(px(190.0))
                                .rounded(px(6.0))
                                .relative()
                                .overflow_hidden()
                                .id("session-agent-prompt-input-menu")
                                .child(badges)
                                .when(image_text_fallback, |this| {
                                    this.child(
                                        h_flex()
                                            .w_full()
                                            .gap_1()
                                            .items_center()
                                            .px_1()
                                            .py_1()
                                            .text_size(miaominal_settings::FontSize::Body.scaled())
                                            .text_color(rgb(text_muted))
                                            .child(Icon::new(AppIcon::Sparkles).small())
                                            .child(i18n::string(
                                                "workspace.panel.agent.messages.image_attachments_text_fallback",
                                            )),
                                    )
                                })
                                .child(
                                    div().flex_1().child(
                                        HintedTextarea::new(&prompt_input)
                                            .w_full()
                                            .appearance(false)
                                            .p_1()
                                            .outer_padding(px(4.0)),
                                    ),
                                )
                                .on_key_down({
                                    let controller = paste_controller.clone();
                                    move |event: &KeyDownEvent, _window, cx| {
                                        handle_paste_key(event, controller.clone(), cx);
                                    }
                                })
                                .context_menu(move |menu, _window, cx| {
                                    let state = prompt_menu_input.read(cx);
                                    let has_selection = !state.selected_range().is_empty();
                                    let has_text = !state.value().is_empty();
                                    let focus = state.focus_handle(cx);
                                    menu.action_context(focus)
                                        .menu_with_disabled(
                                            i18n::string("workspace.menu.cut"),
                                            Box::new(gpui_kit::component::input::Cut),
                                            !has_selection,
                                        )
                                        .menu_with_disabled(
                                            i18n::string("workspace.menu.copy"),
                                            Box::new(gpui_kit::component::input::Copy),
                                            !has_selection,
                                        )
                                        .menu_with_disabled(
                                            i18n::string("workspace.menu.paste"),
                                            Box::new(gpui_kit::component::input::Paste),
                                            cx.read_from_clipboard().is_none(),
                                        )
                                        .item(PopupMenuItem::separator())
                                        .menu_with_disabled(
                                            i18n::string("workspace.menu.select_all"),
                                            Box::new(gpui_kit::component::input::SelectAll),
                                            !has_text,
                                        )
                                }),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .min_h(px(32.0))
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .items_center()
                                        .gap_1p5()
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(64.0))
                                                .max_w(px(112.0))
                                                .child(render_session_agent_provider_menu(
                                                    model_agent,selection,
                                                    settings.clone(),
                                                    preferences,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(64.0))
                                                .max_w(px(112.0))
                                                .child(render_session_agent_mode_menu(
                                                    agent.clone(),
                                                    selected_agent_mode,
                                                )),
                                        )
                                        .when_some(context_usage_label, move |this, label| {
                                            let compact_controller = compact_controller.clone();
                                            let tooltip_text = context_usage_tooltip.clone();
                                            this.child(
                                                Button::new("session-agent-context-usage")
                                                    .ghost()
                                                    .small()
                                                    .compact()
                                                    .dropdown_caret(true)
                                                    .label(label)
                                                    .tooltip(tooltip_text.clone())
                                                    .flex_shrink_0()
                                                    .rounded(px(14.0))
                                                    .bg(rgb(roles.surface_container_high))
                                                    .text_color(rgb(text_muted))
                                                    .dropdown_menu(move |menu, _, _| {
                                                        let mut menu = menu.min_w(220.0);
                                                        for line in tooltip_text.lines() {
                                                            menu = menu.item(
                                                                PopupMenuItem::new(line.to_string())
                                                                    .disabled(true),
                                                            );
                                                        }
                                                        let compact_controller =
                                                            compact_controller.clone();
                                                        menu.item(PopupMenuItem::separator()).item(
                                                            PopupMenuItem::new(i18n::string(
                                                                "workspace.panel.agent.compact_context",
                                                            ))
                                                            .disabled(!can_compact_context)
                                                            .on_click(move |_, _, cx| {
                                                                compact_controller.update(
                                                                    cx,
                                                                    |controller, cx| {
                                                                        controller
                                                                            .compact_session_agent_context(
                                                                                cx,
                                                                            );
                                                                    },
                                                                );
                                                            }),
                                                        )
                                                    }),
                                            )
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap_1p5()
                                        .child(icon_button_with_tooltip(
                                            AppIcon::Paperclip,
                                            i18n::string(
                                                "workspace.panel.agent.tooltips.attach_file",
                                            ),
                                            24.0,
                                            8.0,
                                            Some(roles.surface_container_high),
                                            Some(text_muted),
                                            None,
                                            move |window, cx| {
                                                let controller = attach_controller.clone();
                                                controller.update(cx, |controller, cx| {
                                                    controller.open_attachment_picker(window, cx);
                                                });
                                            },
                                        ))
                                        .child(icon_button_with_tooltip(
                                            AppIcon::LaptopMinimal,
                                            i18n::string(if exec_mode_is_pty {
                                                "workspace.panel.agent.tooltips.disable_pty"
                                            } else {
                                                "workspace.panel.agent.tooltips.enable_pty"
                                            }),
                                            24.0,
                                            8.0,
                                            Some(if exec_mode_is_pty {
                                                roles.secondary_container
                                            } else {
                                                roles.surface_container_high
                                            }),
                                            Some(if exec_mode_is_pty {
                                                roles.on_secondary_container
                                            } else {
                                                text_muted
                                            }),
                                            None,
                                            move |_window, cx| {
                                                let controller = pty_toggle_controller.clone();
                                                controller.update(cx, |controller, cx| {
                                                    controller.toggle_execution_mode(cx);
                                                });
                                            },
                                        ))
                                        .child(
                                            div().id("session-agent-send-action").flex_shrink_0()
                                        .child(
                                            Button::new("session-agent-send-button")
                                                .text()
                                                .small()
                                                .tab_stop(false)
                                                .w_12()
                                                .h_6()
                                                .p_0()
                                                .rounded_full()
                                                .tooltip(if !has_provider && !waiting {
                                                i18n::string(
                                                    "workspace.panel.agent.no_provider_configured",
                                                )
                                            } else {
                                                i18n::string(if waiting {
                                                "workspace.panel.agent.tooltips.stop_response"
                                            } else {
                                                "workspace.panel.agent.tooltips.send_message"
                                                })
                                            })
                                                .accessibility_label(i18n::string(if waiting {
                                                    "workspace.panel.agent.tooltips.stop_response"
                                                } else {
                                                    "workspace.panel.agent.tooltips.send_message"
                                                }))
                                                .bg(rgb(if waiting {
                                                roles.error_container
                                            } else if !has_provider {
                                                roles.surface_container_highest
                                            } else {
                                                roles.primary
                                            }))
                                                .text_color(rgb(if waiting {
                                                roles.on_error_container
                                            } else if !has_provider {
                                                text_muted
                                            } else {
                                                roles.on_primary
                                            }))
                                                .child(Icon::new(if waiting {
                                                    AppIcon::Pause
                                                } else {
                                                    AppIcon::ChevronUp
                                                }).small())
                                                .on_click(move |_, window, cx| {
                                                let controller = send_controller.clone();
                                                controller.update(cx, |controller, cx| {
                                                    if controller.session_agent().is_busy() {
                                                        controller.stop_session_agent_stream(cx);
                                                    } else {
                                                        controller
                                                            .submit_session_agent_prompt(window, cx);
                                                    }
                                                });
                                            }),
                                        )
                                        .with_animation(
                                            SharedString::from(format!(
                                                "session-agent-send-state-{waiting}"
                                            )),
                                            if waiting {
                                                Animation::new(SESSION_AGENT_SEND_PULSE_DURATION)
                                                    .repeat()
                                                    .with_easing(gpui_kit::bounce(gpui_kit::ease_in_out))
                                            } else {
                                                short_feedback_animation()
                                            },
                                            move |element, delta| {
                                                if waiting {
                                                    element.opacity(0.72 + delta * 0.28)
                                                } else {
                                                    element.opacity(0.64 + delta * 0.36)
                                                }
                                            },
                                        ),
                                        ),
                                ),
                        ),
                ),
        )
        .into_any_element()
}

/// Handles Ctrl+V / Cmd+V in the composer: if the clipboard holds an image,
/// ingest it as an attachment; otherwise let the default text paste proceed.
fn handle_paste_key(
    event: &KeyDownEvent,
    controller: Entity<AgentController>,
    cx: &mut gpui_kit::App,
) {
    let keystroke = &event.keystroke;
    let is_paste = (keystroke.key == "v" || keystroke.key == "V")
        && (keystroke.modifiers.control || keystroke.modifiers.platform);
    if !is_paste {
        return;
    }
    let Some(item) = cx.read_from_clipboard() else {
        return;
    };
    for entry in item.entries() {
        if let ClipboardEntry::Image(image) = entry {
            let bytes = image.bytes.clone();
            let format = image.format;
            controller.update(cx, |controller, cx| {
                controller.ingest_clipboard_image_and_report(format, bytes, cx);
            });
            return;
        }
    }
}

/// Renders target-chips and attachment badges in a single flex-wrap row
/// using the same pill style (`.rounded(px(999.0))`). Attachment badges
/// show a filename with a Close button; target chips show `@name` with
/// a Close button.
fn render_composer_badge_row(
    agent: Entity<AgentController>,
    roles: miaominal_settings::theme::Md3Roles,
    has_targets: bool,
    has_attachments: bool,
    candidates: Vec<SessionAgentTargetCandidate>,
    selected_at_targets: Vec<String>,
    pending_attachments: Vec<miaominal_core::chat_attachment::ChatAttachment>,
) -> gpui_kit::AnyElement {
    h_flex()
        .w_full()
        .gap_1()
        .flex_wrap()
        .when(has_targets, |this| {
            let names = selected_at_targets.clone();
            this.children(names.into_iter().map(|name| {
                let remove_name = name.clone();
                let badge_id =
                    SharedString::from(format!("session-agent-target-badge-{}", name.as_str()));
                let remove_id =
                    SharedString::from(format!("session-agent-target-remove-{}", name.as_str()));
                let remove_controller = agent.clone();
                let resolved = candidates.iter().any(|candidate| {
                    candidate.name == name
                        || candidate
                            .name
                            .strip_prefix(&name)
                            .is_some_and(|suffix| suffix.starts_with(' '))
                });
                div()
                    .id(badge_id)
                    .flex_none()
                    .px_2()
                    .py_1()
                    .rounded(px(999.0))
                    .bg(rgb(if resolved {
                        roles.secondary_container
                    } else {
                        roles.error_container
                    }))
                    .text_color(rgb(if resolved {
                        roles.on_secondary_container
                    } else {
                        roles.on_error_container
                    }))
                    .text_size(miaominal_settings::FontSize::Body.scaled())
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(format!("@{name}"))
                            .child(
                                div()
                                    .id(remove_id)
                                    .size(px(16.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        gpui_kit::MouseButton::Left,
                                        move |_, _window, cx| {
                                            let controller = remove_controller.clone();
                                            let name = remove_name.clone();
                                            controller.update(cx, |controller, cx| {
                                                controller.remove_at_target(&name, cx);
                                            });
                                        },
                                    )
                                    .child(Icon::new(AppIcon::Close).size(px(12.0)).text_color(
                                        rgb(if resolved {
                                            roles.on_secondary_container
                                        } else {
                                            roles.on_error_container
                                        }),
                                    )),
                            ),
                    )
                    .into_any_element()
            }))
        })
        .when(has_attachments, |this| {
            let attachments = pending_attachments.clone();
            this.children(attachments.iter().map(|attachment| {
                let attachment_id = attachment.id.clone();
                let filename = SharedString::from(attachment.filename.clone());
                let remove_controller = agent.clone();
                let remove_id = attachment_id.clone();
                let icon = match &attachment.content {
                    miaominal_core::chat_attachment::ChatAttachmentContent::Image(_) => {
                        AppIcon::Upload
                    }
                    miaominal_core::chat_attachment::ChatAttachmentContent::TextFile(_) => {
                        AppIcon::File
                    }
                };
                let bg = roles.secondary_container;
                let fg = roles.on_secondary_container;
                div()
                    .id(SharedString::from(format!(
                        "attachment-badge-{}",
                        attachment_id.as_str()
                    )))
                    .flex_none()
                    .px_2()
                    .py_1()
                    .rounded(px(999.0))
                    .bg(rgb(bg))
                    .text_size(miaominal_settings::FontSize::Body.scaled())
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(Icon::new(icon).small().text_color(rgb(fg)))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .text_color(rgb(fg))
                                    .child(truncate_with_ellipsis(filename.as_ref(), 24)),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "attachment-badge-remove-{attachment_id}"
                                    )))
                                    .size(px(16.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        gpui_kit::MouseButton::Left,
                                        move |_, _window, cx| {
                                            let controller = remove_controller.clone();
                                            let id = remove_id.clone();
                                            controller.update(cx, |controller, cx| {
                                                controller.remove_pending_attachment_and_report(
                                                    id.as_ref(),
                                                    cx,
                                                );
                                            });
                                        },
                                    )
                                    .child(
                                        Icon::new(AppIcon::Close)
                                            .size(px(12.0))
                                            .text_color(rgb(fg)),
                                    ),
                            ),
                    )
                    .into_any_element()
            }))
        })
        .into_any_element()
}

#[cfg(test)]
mod reasoning_menu_tests {
    use super::*;

    #[test]
    fn explicit_off_is_distinct_from_an_unspecified_effort() {
        assert_ne!(effort_label(Some(ReasoningLevel::Off)), effort_label(None));
    }

    #[test]
    fn format_context_usage_tooltip_includes_context_and_token_breakdowns() {
        assert_eq!(format_context_usage_tooltip(None, None), None);

        let uncached = format_context_usage_tooltip(
            Some((12_800, 128_000)),
            Some(TokenUsage {
                input_tokens: 12_500,
                output_tokens: 300,
                cached_input_tokens: 0,
            }),
        )
        .expect("context and uncached token usage tooltip");
        assert!(
            uncached.contains("12800 / 128000 (10%)") || uncached.contains("12800 / 128000（10%）")
        );
        assert!(uncached.contains("12500"));
        assert!(uncached.contains("300"));

        let cached = format_context_usage_tooltip(
            Some((64_000, 128_000)),
            Some(TokenUsage {
                input_tokens: 60_000,
                output_tokens: 4_000,
                cached_input_tokens: 48_000,
            }),
        )
        .expect("context and cached token usage tooltip");
        assert!(
            cached.contains("64000 / 128000 (50%)") || cached.contains("64000 / 128000（50%）")
        );
        assert!(cached.contains("60000"));
        assert!(cached.contains("48000"));
        assert!(cached.contains("4000"));
    }
}
