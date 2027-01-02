use super::super::*;
use super::session_agent_mentions;
use crate::ui::components::animation::{CONTAINER_TRANSITION_DURATION, transient_layer};
use crate::ui::components::{ContentMotion, icon_button_with_tooltip};
use crate::ui::i18n;
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{Animation, AnimationExt as _, ClipboardEntry};
use miaominal_agent::model::TokenUsage;
use miaominal_agent::policy::ApprovalMode;
use miaominal_settings::{ModelSelection, ReasoningLevel};
use std::time::Duration;

const SESSION_AGENT_STOP_PULSE_DURATION: Duration = Duration::from_millis(1100);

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

// Provider aliases may expose the same model ID and display name.
fn model_key(selection: Option<&ModelSelection>) -> usize {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut key = DefaultHasher::new();
    if let Some(s) = selection {
        (
            &s.provider_id,
            &s.model_id,
            s.reasoning_effort.map(|effort| effort as u8),
        )
            .hash(&mut key);
    }
    key.finish() as usize
}

fn render_terminal_settings(
    agent: Entity<AgentController>,
    state: &SessionAgentState,
    preview: &TerminalPreview,
) -> AnyElement {
    let r = miaominal_settings::current_theme().material.roles;
    let mode = agent.clone();
    let close = agent.clone();
    let attached = preview.target.is_some();
    let mut buttons = h_flex().gap_1().flex_wrap();
    for (action, key, checked) in [
        (
            TerminalAction::ToggleContent,
            if state.omit_terminal {
                "agent.flow.include"
            } else {
                "agent.flow.exclude"
            },
            false,
        ),
        (
            TerminalAction::ToggleCommand,
            "agent.flow.recent_command",
            state.include_latest,
        ),
        (
            TerminalAction::ToggleOutput,
            "agent.flow.include_output",
            preview.include_output,
        ),
    ] {
        if !attached || state.omit_terminal && action != TerminalAction::ToggleContent {
            continue;
        }
        let owner = agent.clone();
        buttons = buttons.child(
            Button::new(("agent-context", action as usize))
                .ghost()
                .small()
                .compact()
                .rounded(px(8.))
                .when(checked, |b| {
                    b.bg(rgb(r.secondary_container))
                        .text_color(rgb(r.on_secondary_container))
                })
                .label(i18n::string(key))
                .on_click(move |_, _, cx| owner.update(cx, |c, cx| c.preview_context(action, cx))),
        );
    }
    let description = if !attached {
        i18n::string("agent.flow.no_terminal")
    } else if state.omit_terminal {
        i18n::string("agent.flow.exclude")
    } else if preview.summary.is_empty() {
        i18n::string("agent.flow.terminal_empty")
    } else {
        format!(
            "{}\n{}",
            i18n::string("agent.flow.terminal_attached"),
            preview.summary
        )
    };
    v_flex()
        .w_full()
        .min_w_0()
        .p_2()
        .gap_2()
        .rounded(px(16.))
        .bg(rgb(r.surface_container_high))
        .text_size(miaominal_settings::scaled_font_size(12.))
        .child(
            h_flex()
                .w_full()
                .gap_1()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis()
                        .font_weight(FontWeight::MEDIUM)
                        .child(
                            preview
                                .target
                                .clone()
                                .unwrap_or_else(|| i18n::string("agent.flow.context")),
                        ),
                )
                .child(
                    Button::new("agent-context-channel")
                        .ghost()
                        .small()
                        .compact()
                        .label(i18n::string(if state.exec_mode.is_pty() {
                            "workspace.panel.agent.tooltips.disable_pty"
                        } else {
                            "workspace.panel.agent.tooltips.enable_pty"
                        }))
                        .on_click(move |_, _, cx| {
                            mode.update(cx, |c, cx| {
                                c.preview_context(TerminalAction::ToggleChannel, cx)
                            })
                        }),
                )
                .child(icon_button_with_tooltip(
                    AppIcon::Close,
                    i18n::string("dialogs.common.close"),
                    22.,
                    None,
                    Some(r.on_surface_variant),
                    None,
                    move |_, cx| {
                        close.update(cx, |c, cx| {
                            c.preview_context(TerminalAction::TogglePanel, cx)
                        })
                    },
                )),
        )
        .child(
            div()
                .id("agent-context-preview")
                .max_h(px(115.))
                .overflow_y_scroll()
                .text_color(rgb(r.on_surface_variant))
                .child(description),
        )
        .when(attached, |row| row.child(buttons))
        .into_any_element()
}

fn render_model_picker(
    controller: &AgentController,
    agent: Entity<AgentController>,
    selection: Option<ModelSelection>,
    settings: AgentPreferencesPort,
    preferences: &AgentPreferencesSnapshot,
    cx: &App,
) -> AnyElement {
    let r = miaominal_settings::current_theme().material.roles;
    let query = controller
        .model_search
        .read(cx)
        .value()
        .trim()
        .to_lowercase();
    let mut list = v_flex()
        .id("agent-model-list")
        .w_full()
        .max_h(px(208.))
        .overflow_y_scroll()
        .gap_1();
    if let Some((_, model)) = preferences.selected(selection.as_ref()) {
        let caps = &model.reasoning;
        if !caps.levels.is_empty() || caps.supports_none {
            let mut levels = h_flex().gap_1().flex_wrap();
            for (i, level) in std::iter::once(None)
                .chain(caps.supports_none.then_some(Some(ReasoningLevel::Off)))
                .chain(caps.levels.iter().copied().map(Some))
                .enumerate()
            {
                if let Some(mut next) = selection.clone() {
                    let checked = next.reasoning_effort == level;
                    next.reasoning_effort = level;
                    let ctrl = agent.clone();
                    let writer = settings.clone();
                    levels = levels.child(
                        div()
                            .id(("effort", i))
                            .cursor_pointer()
                            .rounded_full()
                            .px_2()
                            .py_1()
                            .when(checked, |el| el.bg(rgb(r.secondary_container)))
                            .child(effort_label(level))
                            .on_click(move |_, window, cx| {
                                ctrl.update(cx, |c, cx| {
                                    c.choose_model(next.clone(), &writer, window, cx)
                                })
                            }),
                    );
                }
            }
            list = list.child(levels);
        }
    }
    let mut groups = vec![(
        i18n::string("agent.flow.recent"),
        controller.recent_models.clone(),
    )];
    for provider in preferences.providers() {
        groups.push((
            provider.name.clone(),
            provider
                .configured_models()
                .into_iter()
                .map(|m| ModelSelection {
                    provider_id: provider.id.clone(),
                    model_id: m.id.clone(),
                    reasoning_effort: None,
                })
                .collect(),
        ));
    }
    for (n, (label, models)) in groups.into_iter().enumerate() {
        if n == 0 && !query.is_empty() {
            continue;
        }
        let mut heading = true;
        for (i, mut next) in models.into_iter().enumerate() {
            let Some((provider, m)) = preferences.selected(Some(&next)) else {
                continue;
            };
            if !format!("{} {} {}", provider.name, m.id, m.display_name)
                .to_lowercase()
                .contains(&query)
            {
                continue;
            }
            if heading {
                list = list.child(
                    div()
                        .pt_1()
                        .text_color(rgb(r.on_surface_variant))
                        .child(label.clone()),
                );
                heading = false;
            }
            let checked = selection
                .as_ref()
                .is_some_and(|s| s.provider_id == provider.id && s.model_id == m.id);
            if n != 0 {
                next.reasoning_effort = selection
                    .as_ref()
                    .and_then(|s| s.reasoning_effort)
                    .filter(|l| m.reasoning.accepts(*l));
            }
            let ctrl = agent.clone();
            let writer = settings.clone();
            let mut hints = Vec::new();
            if m.vision {
                hints.push(i18n::string("agent.flow.vision"));
            }
            if m.tool_call == Some(true) {
                hints.push(i18n::string("agent.flow.tools"));
            }
            if m.context_window > 0 {
                hints.push(format!("{}k", m.context_window / 1000));
            }
            list = list.child(
                h_flex()
                    .id(SharedString::from(format!("model-{n}-{i}")))
                    .test_support()
                    .w_full()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(checked, |el| el.bg(rgb(r.secondary_container)))
                    .hover(|s| s.bg(rgb(r.surface_container_highest)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .child(m.display_name.clone()),
                    )
                    .child(
                        div()
                            .text_color(rgb(r.on_surface_variant))
                            .max_w(gpui_kit::relative(0.55))
                            .text_ellipsis()
                            .child(if n == 0 {
                                provider.name.clone()
                            } else {
                                hints.join(" · ")
                            }),
                    )
                    .on_click(move |_, window, cx| {
                        ctrl.update(cx, |c, cx| {
                            c.choose_model(next.clone(), &writer, window, cx)
                        })
                    }),
            );
        }
    }
    v_flex()
        .p_2()
        .gap_1()
        .rounded(px(16.))
        .bg(rgb(r.surface_container_high))
        .text_size(miaominal_settings::scaled_font_size(12.))
        .child(search_filter_input(
            &controller.model_search,
            SearchInputStyle::Compact,
            None,
        ))
        .child(list)
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_session_agent_composer(
    agent_controller: &AgentController,
    agent: Entity<AgentController>,
    settings: AgentPreferencesPort,
    window: &mut Window,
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
    let label = selected
        .as_ref()
        .map(|(_, m)| m.display_name.clone())
        .or_else(|| selection.as_ref().map(|s| s.model_id.clone()))
        .unwrap_or_else(|| i18n::string("workspace.panel.agent.provider_menu.empty"));
    let chat_only = selected
        .as_ref()
        .is_some_and(|(_, m)| m.tool_call == Some(false));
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
    let terminal_controller = agent.clone();
    let attach_controller = agent.clone();
    let paste_controller = agent.clone();
    let badge_controller = agent.clone();
    let mention_controller = agent.clone();
    let send_controller = agent.clone();
    let can_send =
        !state.pending_attachments.is_empty() || !prompt_input.read(cx).value().trim().is_empty();
    let stop_controller = agent.clone();
    let waiting = state.is_busy();
    let editing = state.editing_question();
    let send_label = i18n::string(if editing {
        "agent.flow.resend"
    } else {
        "agent.flow.send"
    });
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
    let host = (!agent_controller.workspace.active)
        .then(|| agent_controller.capture_execution_context())
        .flatten()
        .and_then(|b| agent_controller.profile_for_execution_context(&b))
        .map(|p| p.name);
    #[cfg(debug_assertions)]
    let host = host.or_else(|| agent_controller.preview.then(|| "Cloud API".to_string()));
    let model_agent = agent.clone();
    let model_motion = ContentMotion::progress(
        "agent-model-selection",
        model_key(selection.as_ref()),
        window,
        cx,
    );
    let terminal_tooltip = host.as_ref().map_or_else(
        || i18n::string("agent.flow.terminal_settings"),
        |name| format!("{} · {name}", i18n::string("agent.flow.terminal_settings")),
    );
    let model_tip = selected
        .as_ref()
        .map(|(provider, model)| format!("{} · {}", provider.name, model.id));
    let terminal_open = !agent_controller.workspace.active
        && state.context_preview.is_some()
        && !agent_controller.model_picker;
    let terminal_options = ContentMotion::fields(
        "agent-terminal-options",
        usize::from(terminal_open),
        div().w_full().when_some(
            state.context_preview.as_ref().filter(|_| terminal_open),
            |row, preview| {
                row.pb_2()
                    .child(render_terminal_settings(agent.clone(), &state, preview))
            },
        ),
    )
    .duration(CONTAINER_TRANSITION_DURATION);
    // Keep drawing the menu during dismissal, but don't let its fading rows
    // receive a second click. Only the visibility is retained between frames.
    let picker = transient_layer(
        "agent-model-menu",
        agent_controller.model_picker.then_some(()),
        CONTAINER_TRANSITION_DURATION,
        window,
        cx,
    )
    .map(|(_, progress)| {
        let body = div().w_full().pb_2().child(render_model_picker(
            agent_controller,
            agent.clone(),
            selection.clone(),
            settings.clone(),
            &preferences,
            cx,
        ));
        if cx.reduce_motion() {
            return body;
        }
        div()
            .w_full()
            .relative()
            .opacity(progress)
            .child(gpui_kit::base::MotionReveal::new(
                "agent-model-height",
                progress,
                body.into_any_element(),
            ))
            .when(!agent_controller.model_picker, |panel| {
                panel.child(div().absolute().inset_0().block_mouse_except_scroll())
            })
    });
    let badges = crate::ui::components::ContentMotion::badges(
        "session-agent-badges",
        selected_at_targets.len() + pending_attachments.len(),
        div().w_full().when(has_targets || has_attachments, |row| {
            row.child(render_composer_badge_row(
                badge_controller,
                roles,
                agent_controller.workspace.active,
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
        .child(terminal_options)
        .children(picker)
        .child(
            v_flex()
                .w_full()
                .gap_2()
                .when(!editing && (waiting || !state.recovered.is_empty() || state.summary.is_some()),|el|{
                    let mut controls=h_flex().gap_2().flex_wrap().text_color(rgb(text_muted)).text_size(miaominal_settings::scaled_font_size(12.));
                    if waiting && !has_attachments && !has_targets{
                        for (i,key) in [(0,"agent.flow.queue"),(3,"agent.flow.steer")]{
                            let owner=agent.clone();
                            controls=controls.child(div().id(("agent-queue",i)).cursor_pointer().rounded(px(8.)).px_1().hover(|s|s.bg(rgb(roles.surface_container_high))).child(i18n::string(key)).on_click(move|_,window,cx|owner.update(cx,|c,cx|if i==3{c.submit_session_agent_prompt(window,cx)}else{c.queue_prompt(i,window,cx)})));
                        }
                    }
                    if state.queued>0 || !state.recovered.is_empty(){
                        let owner=agent.clone();
                        let (action,label)=if state.queued>0{(1,format!("{} {} ×",i18n::string("agent.flow.queued"),state.queued))}else{(2,i18n::string("agent.flow.queue_recover"))};
                        controls=controls.child(div().id("queue-recover").cursor_pointer().child(label).on_click(move|_,window,cx|owner.update(cx,|c,cx|c.queue_prompt(action,window,cx))));
                    }
                    if state.summary.is_some(){
                        let owner=agent.clone();
                        controls=controls.child(div().id("agent-summary").cursor_pointer().child(i18n::string("agent.flow.summary")).on_click(move|_,_,cx|owner.update(cx,|c,cx|c.toggle_summary(cx))));
                    }
                    el.child(controls)
                })
                .when_some(state.summary.as_ref().filter(|_|!editing && state.show_summary),|el,s|el.child(div().id("agent-summary-detail").max_h(px(142.)).overflow_y_scroll().p_2().child(s.clone())))
                .when_some(state.manual.clone(),|el,m|{
                    let yes=agent.clone();let no=agent.clone();
                    el.child(v_flex().gap_1().p_2().rounded(px(12.)).bg(rgb(roles.surface_container_high))
                    .child(i18n::string("agent.flow.review"))
                    .child(div().id("manual-review").max_h(px(165.)).overflow_y_scroll().text_size(miaominal_settings::scaled_font_size(12.)).child(format!("{} · {}\n{:?} · {}\n$ {}",m.target,m.cwd.unwrap_or_else(||i18n::string("agent.flow.default_dir")),m.risk,m.reason,m.command)))
                    .child(h_flex().gap_2().child(Button::new("manual-cancel").ghost().small().label(i18n::string("agent.flow.cancel")).on_click(move|_,_,cx|no.update(cx,|c,cx|c.decide_manual(false,cx))))
                    .child(Button::new("manual-run").ghost().small().label(i18n::string("agent.flow.run")).on_click(move|_,_,cx|yes.update(cx,|c,cx|c.decide_manual(true,cx))))))
                })
                .when(chat_only || !has_provider,|el|el.child(div().px_2().text_color(rgb(text_muted)).text_size(miaominal_settings::scaled_font_size(12.)).child(i18n::string(if chat_only{"agent.flow.chat_only"}else if selection.is_some(){"workspace.panel.agent.provider_missing"}else{"workspace.panel.agent.no_provider_configured"}))))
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
                        .rounded(px(16.0))
                        .bg(rgb(roles.surface_container_high))
                        .p_2()
                        .when(editing, |composer| {
                            let cancel = agent.clone();
                            composer.child(h_flex().w_full().gap_1().pb_1().px_1().items_center()
                                .text_size(miaominal_settings::scaled_font_size(12.))
                                .text_color(rgb(roles.on_surface_variant))
                                .child(Icon::new(AppIcon::Edit).small().text_color(rgb(roles.primary)))
                                .child(div().flex_1().min_w_0().child(i18n::string("agent.flow.edit_hint")))
                                .when(!waiting, |row| row.child(div().id("agent-cancel-edit").test_support().flex_shrink_0()
                                    .child(Button::new("cancel-question-edit").ghost().small()
                                        .label(i18n::string("agent.flow.cancel"))
                                        .on_click(move |_, window, cx| cancel.update(cx, |c, cx| c.cancel_question_edit(window, cx)))))))
                        })
                        .child(
                            v_flex()
                                .flex_1()
                                .min_h(px(62.0))
                                .max_h(px(190.0))
                                .rounded(px(6.0))
                                .relative()
                                .overflow_hidden()
                                .id("session-agent-prompt-input-menu").test_support()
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
                                        .gap_1()
                                        .child(Button::new("agent-attach-file").small().ghost().size_6().p_0().rounded_full()
                                            .icon(AppIcon::Paperclip)
                                            .text_color(rgb(text_muted))
                                            .tooltip(i18n::string(if waiting { "agent.flow.attach_busy" } else { "workspace.panel.agent.tooltips.attach_file" }))
                                            .accessibility_label(i18n::string("workspace.panel.agent.tooltips.attach_file"))
                                            .when(!waiting, |button| button.on_click(move|_,window,cx|
                                                attach_controller.update(cx,|c,cx|c.open_attachment_picker(window,cx)))))
                                        .when(!agent_controller.workspace.active, |row| row.child(
                                            Button::new("agent-terminal-settings").small().ghost().size_6().p_0().rounded_full()
                                                .child(crate::ui::assets::terminal_icon().size(px(15.)))
                                                .text_color(rgb(if exec_mode_is_pty || terminal_open { roles.primary } else {text_muted}))
                                                .tooltip(terminal_tooltip.clone())
                                                .accessibility_label(terminal_tooltip)
                                                .on_click(move |_,_,cx|terminal_controller.update(cx,|c,cx|c.preview_context(TerminalAction::TogglePanel,cx)))))
                                        .child(div().flex_1().min_w_0())
                                        .child(div().max_w(px(82.)).min_w_0().flex_shrink_0().child(render_session_agent_mode_menu(agent.clone(),selected_agent_mode)))
                                        .child(
                                            h_flex().id("agent-model-toggle").test_support().min_w_0().max_w(px(128.)).rounded(px(8.)).px_1().py_1().gap_1().cursor_pointer()
                                                .hover(|s|s.bg(rgb(roles.surface_container_highest)))
                                                .when_some(model_tip, |el, tip| el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
                                                .child(div().id("agent-model-label").test_support().relative().top(px((1.-model_motion)*5.)).opacity(0.2+0.8*model_motion)
                                                    .text_size(miaominal_settings::scaled_font_size(12.)).min_w_0().text_ellipsis().child(label))
                                                .child(Icon::from(if agent_controller.model_picker {AppIcon::ChevronUp} else {AppIcon::ChevronDown}).size(px(12.)))
                                                .on_click(move |_,window,cx|model_agent.update(cx,|c,cx|{
                                                    if c.session_agent().context_preview.is_some() { c.preview_context(TerminalAction::TogglePanel,cx); }
                                                    c.model_picker=!c.model_picker;
                                                    if c.model_picker {
                                                        set_input_value(&c.model_search,String::new(),window,cx);
                                                        window.focus(&c.model_search.focus_handle(cx),cx);
                                                    } else {
                                                        window.focus(&c.prompt_input().focus_handle(cx),cx);
                                                    }
                                                    cx.notify();
                                                })),
                                        )
                                        .when_some(context_usage_label, move |this, label| {
                                            let compact_controller = compact_controller.clone();
                                            let tooltip_text = context_usage_tooltip.clone();
                                            this.child(
                                                Button::new("session-agent-context-usage")
                                                    .ghost()
                                                    .small()
                                                    .size_6().p_0()
                                                    .child(gpui_kit::component::progress::ProgressCircle::new("agent-context-circle").with_size(px(15.)).color(rgb(roles.primary)).value(context_usage.map_or(0.,|(u,w)|100.*u as f32 / w as f32)).accessibility_label(label))
                                                    .tooltip(tooltip_text.clone())
                                                    .flex_shrink_0()
                                                    .rounded_full()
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
                                                        menu.item(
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
                                .when(!waiting, |row| row.child(
                                    Button::new("agent-send").small().ghost().p_0().size(px(28.)).rounded_full()
                                        .flex_shrink_0().icon(AppIcon::Send)
                                        .tooltip(send_label.clone())
                                        .accessibility_label(send_label)
                                        .bg(rgb(if can_send {roles.primary} else {roles.surface_container_highest}))
                                        .text_color(rgb(if can_send {roles.on_primary} else {text_muted}))
                                        .when(can_send, |b| b.on_click(move|_,window,cx|send_controller.update(cx,|c,cx|c.submit_session_agent_prompt(window,cx))))
                                ))
                                .when(waiting, |row| {
                                    let stop = i18n::string("workspace.panel.agent.tooltips.stop_response");
                                    let button = div()
                                        .id("session-agent-stop-action")
                                        .test_support()
                                        .flex_shrink_0()
                                        .child(
                                            Button::new("session-agent-stop-button")
                                                .text()
                                                .small()
                                                .tab_stop(false)
                                                .w_6()
                                                .h_6()
                                                .p_0()
                                                .rounded_full()
                                                .tooltip(stop.clone())
                                                .accessibility_label(stop)
                                                .bg(rgb(roles.error_container))
                                                .text_color(rgb(roles.on_error_container))
                                                .child(Icon::new(AppIcon::Pause).small())
                                                .on_click(move |_, _, cx| {
                                                    stop_controller.update(cx, |controller, cx| {
                                                        controller.stop_session_agent_stream(cx);
                                                    });
                                                }),
                                        );
                                    if cx.reduce_motion() {
                                        return row.child(button);
                                    }
                                    row.child(button.with_animation(
                                        "session-agent-stop-pulse",
                                        Animation::new(SESSION_AGENT_STOP_PULSE_DURATION)
                                            .repeat()
                                            .with_easing(gpui_kit::bounce(gpui_kit::ease_in_out)),
                                        |element, delta| element.opacity(0.72 + delta * 0.28),
                                    ))
                                }),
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

/// Targets and attachments wrap together. The first target in the standalone
/// workspace determines the default execution host for the next turn.
fn render_composer_badge_row(
    agent: Entity<AgentController>,
    roles: miaominal_settings::theme::Md3Roles,
    workspace: bool,
    has_attachments: bool,
    candidates: Vec<SessionAgentTargetCandidate>,
    selected_at_targets: Vec<String>,
    pending_attachments: Vec<miaominal_core::chat_attachment::ChatAttachment>,
) -> gpui_kit::AnyElement {
    h_flex()
        .w_full()
        .gap_1()
        .flex_wrap()
        .when(!selected_at_targets.is_empty(), |this| {
            this.children(
                selected_at_targets
                    .into_iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let primary = workspace && i == 0;
                        let prefer = agent.clone();
                        let target = name.clone();
                        let remove_name = name.clone();
                        let badge_id = SharedString::from(format!(
                            "session-agent-target-badge-{}",
                            name.as_str()
                        ));
                        let remove_id = SharedString::from(format!(
                            "session-agent-target-remove-{}",
                            name.as_str()
                        ));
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
                            .test_support()
                            .max_w_full()
                            .min_w_0()
                            .flex_none()
                            .tooltip({
                                let name = name.clone();
                                let tip = if workspace && !primary {
                                    i18n::string_args("agent.workspace.prefer", &[("name", &name)])
                                } else {
                                    format!("@{name}")
                                };
                                move |window, cx| Tooltip::new(tip.clone()).build(window, cx)
                            })
                            .px_2()
                            .py_1()
                            .rounded(px(8.))
                            .bg(rgb(if !resolved {
                                roles.error_container
                            } else if primary {
                                roles.primary_container
                            } else {
                                roles.surface_container_highest
                            }))
                            .text_color(rgb(if !resolved {
                                roles.on_error_container
                            } else if primary {
                                roles.on_primary_container
                            } else {
                                roles.on_surface_variant
                            }))
                            .text_size(miaominal_settings::FontSize::Body.scaled())
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .min_w_0()
                                    .child(
                                        h_flex()
                                            .id(("agent-target-choice", i))
                                            .test_support()
                                            .min_w_0()
                                            .gap_1()
                                            .items_center()
                                            .when(workspace && !primary, |row| {
                                                row.cursor_pointer().on_click(move |_, _, cx| {
                                                    prefer.update(cx, |c, cx| {
                                                        c.prefer_target(&target, cx)
                                                    })
                                                })
                                            })
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .text_ellipsis()
                                                    .child(format!("@{name}")),
                                            )
                                            .when(primary, |row| {
                                                row.child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "agent-default-{name}"
                                                        )))
                                                        .test_support()
                                                        .flex_shrink_0()
                                                        .pl_1()
                                                        .border_l_1()
                                                        .border_color(
                                                            rgb(roles.primary).opacity(0.35),
                                                        )
                                                        .text_size(
                                                            miaominal_settings::scaled_font_size(
                                                                10.5,
                                                            ),
                                                        )
                                                        .child(i18n::string(
                                                            "agent.workspace.default_target",
                                                        )),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(remove_id)
                                            .flex_shrink_0()
                                            .size(px(16.0))
                                            .rounded_full()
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
                                            .child(
                                                Icon::new(AppIcon::Close)
                                                    .size(px(12.0))
                                                    .text_color(rgb(if resolved {
                                                        roles.on_secondary_container
                                                    } else {
                                                        roles.on_error_container
                                                    })),
                                            ),
                                    ),
                            )
                            .into_any_element()
                    }),
            )
        })
        .when(has_attachments, |this| {
            let attachments = pending_attachments.clone();
            this.children(attachments.iter().enumerate().map(|(index, attachment)| {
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
                                    .id(("agent-attachment", index))
                                    .test_support()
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
                                    .rounded_full()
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
    fn switching_provider_with_the_same_model_still_changes_the_motion_key() {
        let mut selection = ModelSelection {
            provider_id: "one".into(),
            model_id: "same".into(),
            reasoning_effort: None,
        };
        let first = model_key(Some(&selection));
        selection.provider_id = "two".into();
        assert_ne!(model_key(Some(&selection)), first);
    }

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
