//! Inline provider settings. Only destructive actions and leaving a dirty draft
//! participate in the shell's modal overlay stack.
use super::*;
use crate::ui::components::{
    HintedInput, SegmentedSwitch,
    animation::{indicator_motion, transition_progress},
    button::{ButtonCustomVariant, mix},
    md3_switch, register_input_hint,
    shell_tokens::{ShellColors, space},
};
use gpui_kit::{Div, ElementId, base::motion::transition, component::Disableable, radians};
use i18n::string as tr;
use miaominal_agent::model::{WireProtocol, provider_preset};

fn protocol_label(protocol: WireProtocol) -> String {
    tr(match protocol {
        WireProtocol::OpenAiChat => "settings.ai_providers.kind.openai",
        WireProtocol::Anthropic => "settings.ai_providers.kind.anthropic",
    })
}

fn pill(id: impl Into<ElementId>, c: ShellColors, cx: &App) -> Button {
    Button::new(id)
        .small()
        .rounded_full()
        .border_0()
        .h(space(32.))
        .custom(
            ButtonCustomVariant::new(cx)
                .color(c.card)
                .foreground(c.foreground)
                .hover(c.hover)
                .active(c.selected),
        )
}

fn field(input: &Entity<InputState>, c: ShellColors, busy: bool) -> Div {
    h_flex()
        .flex_1()
        .min_w_0()
        .px(space(11.))
        .h(space(35.))
        .rounded(space(11.))
        .bg(c.card)
        .child(
            div().flex_1().min_w_0().child(
                HintedInput::new(input)
                    .disabled(busy)
                    .appearance(false)
                    .w_full()
                    .p_0()
                    .hint_left(px(0.))
                    .text_color(c.foreground),
            ),
        )
}

fn line(label: &str, hint: &str, control: impl IntoElement, width: f32, c: ShellColors) -> Div {
    let stack = width < 590.;
    div()
        .flex()
        .flex_none()
        .w_full()
        .min_w_0()
        .gap(space(10.))
        .px(space(16.))
        .py(space(11.))
        .rounded(space(6.))
        .bg(c.navigation)
        .when(stack, |row| row.flex_col())
        .when(!stack, |row| row.items_center())
        .child(
            v_flex()
                .min_w_0()
                .when(!stack, |el| el.flex_1())
                .gap(space(3.))
                .child(div().font_weight(FontWeight::MEDIUM).child(tr(label)))
                .child(
                    div()
                        .text_size(space(12.))
                        .text_color(c.muted)
                        .child(tr(hint)),
                ),
        )
        .child(
            h_flex()
                .min_w_0()
                .gap(space(8.))
                .justify_end()
                .when(stack, |el| el.w_full())
                .when(!stack, |el| el.w(space((width * 0.55).min(530.))))
                .child(control),
        )
}

fn animated(el: Div, started: Instant, window: &mut Window, cx: &App) -> Div {
    let t = transition_progress(
        started,
        Duration::from_millis(210),
        cx.background_executor().now(),
        cx.reduce_motion(),
    );
    if t < 1. {
        window.request_animation_frame();
    }
    el.relative()
        .top(space(8. * (1. - t)))
        .opacity(0.2 + 0.8 * t)
}

fn muted(text: String, c: ShellColors) -> Div {
    div().text_size(space(12.)).text_color(c.muted).child(text)
}

impl SettingsController {
    pub(in crate::ui::features::settings) fn ai_busy(&self) -> bool {
        self.ai_provider_save_in_progress
    }

    pub(in crate::ui::features::settings) fn provider_header(
        &self,
        entity: Entity<Self>,
        width: f32,
        c: ShellColors,
        cx: &App,
    ) -> Div {
        let editing = self.ai_editor.is_some();
        let title = if editing {
            self.editing_ai_provider_id
                .as_ref()
                .and_then(|id| self.settings().ai_providers.iter().find(|p| &p.id == id))
                .map(|p| p.name.clone())
                .unwrap_or_else(|| tr("settings.ai_providers.actions.add"))
        } else {
            tr("settings.ai_providers.ui.all")
        };
        let back = entity.clone();
        let category = tr("settings.pages.ai_providers.title");
        let narrow = width < 480.;
        h_flex()
            .min_w_0()
            .flex_1()
            .gap(space(7.))
            .when(editing, |row| {
                row.child(
                    Button::new("ai-back")
                        .small()
                        .p_0()
                        .rounded_full()
                        .accessibility_label(tr("settings.ai_providers.ui.all"))
                        .when(narrow, |b| b.icon(AppIcon::ChevronLeft))
                        .when(!narrow, |b| b.label(category.clone()))
                        .text_color(c.muted)
                        .on_click(move |_, window, cx| {
                            back.update(cx, |owner, cx| {
                                owner.request_ai_leave(window, cx, |_, _, _| {})
                            })
                        }),
                )
            })
            .when(!editing && !narrow, |row| {
                row.child(div().text_color(c.muted).child(category))
            })
            .when(!narrow, |row| {
                row.child(
                    Icon::new(AppIcon::Next)
                        .size(space(15.))
                        .text_color(c.muted),
                )
            })
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(space(19.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(title),
            )
            .when(self.ai_dirty(cx), |row| {
                row.child(
                    muted(tr("settings.ai_providers.ui.dirty"), c)
                        .text_color(c.primary)
                        .px(space(10.))
                        .py(space(4.))
                        .rounded_full()
                        .bg(c.navigation),
                )
            })
            .when(!editing, |row| {
                row.child(
                    Button::new("ai-provider-add")
                        .primary()
                        .small()
                        .rounded_full()
                        .icon(AppIcon::Plus)
                        .accessibility_label(tr("settings.ai_providers.actions.add"))
                        .when(width >= 385., |b| {
                            b.label(tr("settings.ai_providers.actions.add"))
                        })
                        .on_click(move |_, window, cx| {
                            entity.update(cx, |owner, cx| owner.navigate_provider(None, window, cx))
                        }),
                )
            })
    }

    pub(in crate::ui::features::settings) fn render_provider_list(
        &self,
        entity: Entity<Self>,
        width: f32,
        c: ShellColors,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let filter = &self.ai_filter;
        let query = filter.read(cx).value().trim().to_lowercase();
        register_input_hint(filter, tr("settings.ai_providers.ui.filter"), cx);
        let clear = filter.clone();
        let search = field(filter, c, false)
            .rounded_full()
            .when(!query.is_empty(), |el| {
                el.child(
                    Button::new("ai-filter-clear")
                        .small()
                        .rounded_full()
                        .icon(AppIcon::Close)
                        .accessibility_label(tr("search.clear"))
                        .on_click(move |_, window, cx| set_input_value(&clear, "", window, cx)),
                )
            });
        let mut list = v_flex().w_full().flex_none().gap(space(3.)).child(
            line(
                "settings.ai_providers.saved.label",
                "settings.ai_providers.saved.description",
                search,
                width,
                c,
            )
            .rounded(space(19.)),
        );
        let mut found = false;
        for enabled in [true, false] {
            let items = self
                .settings()
                .ai_providers
                .iter()
                .filter(|p| {
                    p.enabled == enabled
                        && (query.is_empty()
                            || p.name.to_lowercase().contains(&query)
                            || p.model_ids().any(|id| id.to_lowercase().contains(&query)))
                })
                .collect::<Vec<_>>();
            if items.is_empty() {
                continue;
            }
            found = true;
            let open = enabled || self.ai_disabled_open || !query.is_empty();
            let caption = tr(if enabled {
                "settings.ai_providers.ui.enabled"
            } else {
                "settings.ai_providers.ui.disabled"
            });
            let count = items.len();
            let label = h_flex()
                .gap(space(8.))
                .text_color(c.primary)
                .child(caption.clone())
                .child(
                    muted(count.to_string(), c)
                        .rounded_full()
                        .px(space(7.))
                        .bg(c.navigation),
                );
            let toggle = entity.clone();
            let header = h_flex()
                .mt(space(14.))
                .mb(space(4.))
                .px(space(10.))
                .h(space(30.));
            list = list.child(if enabled || !query.is_empty() {
                header.child(label)
            } else {
                let t = transition(
                    "ai-disabled-arrow",
                    if open { 1f32 } else { 0. },
                    indicator_motion(cx),
                    window,
                    cx,
                );
                header.child(
                    Button::new("ai-disabled")
                        .p_0()
                        .rounded_full()
                        .aria_expanded(open)
                        .accessibility_label(caption)
                        .child(label)
                        .child(
                            Icon::new(AppIcon::Next)
                                .size(space(14.))
                                .rotate(radians(t * std::f32::consts::FRAC_PI_2)),
                        )
                        .on_click(move |_, _, cx| {
                            toggle.update(cx, |owner, cx| {
                                owner.ai_disabled_open = !owner.ai_disabled_open;
                                cx.notify();
                            })
                        }),
                )
            });
            if !open {
                continue;
            }
            for (i, p) in items.into_iter().enumerate() {
                let description = i18n::string_args(
                    "settings.ai_providers.saved.summary",
                    &[
                        (
                            "protocol",
                            &protocol_label(provider_preset(p.kind).protocol),
                        ),
                        ("count", &p.model_ids().count().to_string()),
                    ],
                );
                let label = i18n::string_args(
                    "settings.ai_providers.actions.edit",
                    &[("provider", &p.name)],
                );
                let id = p.id.clone();
                let editor = entity.clone();
                let toggle = entity.clone();
                let toggle_id = id.clone();
                let edit = move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                    editor.update(cx, |owner, cx| {
                        owner.navigate_provider(Some(id.clone()), window, cx)
                    });
                };
                list = list.child(
                    h_flex()
                        .w_full()
                        .flex_none()
                        .gap(space(12.))
                        .px(space(14.))
                        .py(space(7.))
                        .bg(c.navigation)
                        .rounded(space(5.))
                        .when(i == 0, |row| row.rounded_t(space(19.)))
                        .when(i + 1 == count, |row| row.rounded_b(space(19.)))
                        .child(
                            Button::new(SharedString::from(format!("ai-row-{}", p.id)))
                                .p_0()
                                .flex_1()
                                .min_w_0()
                                .h(space(48.))
                                .accessibility_label(label.clone())
                                .child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(space(3.))
                                        .child(
                                            div()
                                                .truncate()
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(p.name.clone()),
                                        )
                                        .child(muted(description, c).truncate()),
                                )
                                .on_click(edit.clone()),
                        )
                        .child(
                            md3_switch(SharedString::from(format!("ai-toggle-{}", p.id)))
                                .borderless()
                                .accessibility_label(p.name.clone())
                                .checked(enabled)
                                .on_click(move |checked, _, cx| {
                                    toggle.update(cx, |owner, cx| {
                                        if !*checked {
                                            owner.ai_disabled_open = true;
                                        }
                                        owner.set_ai_provider_enabled(&toggle_id, *checked, cx)
                                    })
                                }),
                        )
                        .child(
                            Button::new(SharedString::from(format!("ai-edit-{}", p.id)))
                                .small()
                                .rounded_full()
                                .icon(AppIcon::Edit)
                                .accessibility_label(label)
                                .on_click(edit),
                        ),
                );
            }
        }
        list.when(!found, |el| {
            el.child(
                muted(
                    tr(if query.is_empty() {
                        "settings.ai_providers.providers_group.description"
                    } else {
                        "settings.navigation.empty"
                    }),
                    c,
                )
                .p(space(16.))
                .text_center(),
            )
        })
    }

    fn connection_panel(
        &self,
        entity: &Entity<Self>,
        editor: &AiEditor,
        width: f32,
        c: ShellColors,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let f = &self.forms;
        let saving = self.ai_provider_save_in_progress;
        let loading = self.ai_provider_api_key_load_in_progress.is_some();
        let anthropic = f.ai_protocol == WireProtocol::Anthropic;
        let open = editor.connection;
        let t = transition(
            "ai-connection-open",
            if open { 1f32 } else { 0. },
            indicator_motion(cx),
            window,
            cx,
        );
        let url = f.ai_provider_base_url_input.read(cx).value();
        let host = url
            .split_once("://")
            .map(|(_, v)| {
                v.split(['/', '?', '#'])
                    .next()
                    .unwrap_or("")
                    .rsplit('@')
                    .next()
                    .unwrap_or("")
            })
            .unwrap_or("");
        let mut summary = protocol_label(f.ai_protocol);
        if !host.is_empty() {
            summary.push_str(" · ");
            summary.push_str(host);
        }
        let toggle = entity.clone();
        let mut panel = v_flex().w_full().gap(space(2.)).flex_none().child(
            div()
                .w_full()
                .rounded(space(19.))
                .when(open, |el| el.rounded_b(space(6.)))
                .bg(c.navigation)
                .child(
                    Button::new("ai-connection")
                        .w_full()
                        .p_0()
                        .rounded(px(18.))
                        .h(space(48.))
                        .aria_expanded(open)
                        .accessibility_label(tr("settings.ai_providers.ui.connection"))
                        .child(
                            h_flex()
                                .w_full()
                                .px(space(16.))
                                .gap(space(9.))
                                .child(
                                    Icon::new(AppIcon::Radio)
                                        .text_color(c.primary)
                                        .size(space(16.)),
                                )
                                .child(tr("settings.ai_providers.ui.connection"))
                                .child(muted(summary, c).min_w_0().flex_1().truncate().text_right())
                                .child(
                                    Icon::new(AppIcon::ChevronDown)
                                        .size(space(15.))
                                        .rotate(radians(-std::f32::consts::PI * t)),
                                ),
                        )
                        .on_click(move |_, _, cx| {
                            toggle.update(cx, |owner, cx| {
                                if let Some(editor) = &mut owner.ai_editor {
                                    editor.connection = !editor.connection;
                                }
                                cx.notify();
                            })
                        }),
                ),
        );
        if !open && t <= 0. {
            return panel;
        }
        let protocol = entity.clone();
        let switch = SegmentedSwitch::new("ai-provider-protocol")
            .width((width - 36.).clamp(180., 304.) * f32::from(window.rem_size()) / 14.)
            .height(34.)
            .item(protocol_label(WireProtocol::OpenAiChat))
            .item(protocol_label(WireProtocol::Anthropic))
            .selected_index(usize::from(anthropic))
            .on_click(move |i, _, cx| {
                protocol.update(cx, |owner, cx| {
                    if owner.ai_busy() {
                        return;
                    }
                    owner.forms.ai_protocol = if i == 0 {
                        WireProtocol::OpenAiChat
                    } else {
                        WireProtocol::Anthropic
                    };
                    owner.reset_provider_test(cx);
                })
            });
        let target = SecretRevealTarget::AiProviderApiKey(
            self.editing_ai_provider_id.clone().unwrap_or_default(),
        );
        let visible = self.secret_visibility.is_visible(&target);
        let reveal = entity.clone();
        let key = field(&f.ai_provider_api_key_input, c, saving || loading)
            .when(loading, |row| {
                row.child(crate::ui::components::md3_spinner(16.))
            })
            .when(!loading, |row| {
                row.child(
                    Button::new("ai-reveal")
                        .small()
                        .rounded_full()
                        .disabled(saving)
                        .icon(if visible {
                            AppIcon::EyeOff
                        } else {
                            AppIcon::Eye
                        })
                        .accessibility_label(tr(if visible {
                            "settings.ai_providers.ui.hide"
                        } else {
                            "settings.ai_providers.ui.show"
                        }))
                        .on_click(move |_, window, cx| {
                            reveal.update(cx, |owner, cx| {
                                owner.toggle_secret_visibility(target.clone(), window, cx);
                            })
                        }),
                )
            });
        let url = h_flex()
            .flex_1()
            .min_w_0()
            .gap(space(7.))
            .child(field(&f.ai_provider_base_url_input, c, saving))
            .child(
                pill("ai-detect", c, cx)
                    .disabled(true)
                    .label(tr("settings.ai_providers.ui.detect"))
                    .tooltip(tr("settings.ai_providers.ui.pending")),
            );
        let body = v_flex()
            .w_full()
            .gap(space(2.))
            .flex_none()
            .child(line(
                "settings.ai_providers.name.label",
                "settings.ai_providers.ui.name_hint",
                field(&f.ai_provider_name_input, c, saving),
                width,
                c,
            ))
            .child(line(
                "settings.ai_providers.kind.label",
                if anthropic {
                    "settings.ai_providers.ui.anthropic_hint"
                } else {
                    "settings.ai_providers.ui.openai_hint"
                },
                switch,
                width,
                c,
            ))
            .child(line(
                "settings.ai_providers.base_url.label",
                if anthropic {
                    "settings.ai_providers.ui.root_hint"
                } else {
                    "settings.ai_providers.ui.url_hint"
                },
                url,
                width,
                c,
            ))
            .child(
                line(
                    "settings.ai_providers.api_key.label",
                    "settings.ai_providers.ui.key_hint",
                    key,
                    width,
                    c,
                )
                .rounded_b(space(19.)),
            );
        panel = panel.child(
            div()
                .w_full()
                .overflow_hidden()
                .opacity(t.clamp(0., 1.))
                .when(t < 1., |el| {
                    el.h(space(t.max(0.) * if width < 590. { 444. } else { 272. }))
                })
                .child(body),
        );
        panel
    }

    fn model_details(
        &self,
        entity: &Entity<Self>,
        id: &str,
        width: f32,
        c: ShellColors,
        cx: &App,
    ) -> Div {
        let f = &self.forms;
        let saving = self.ai_busy();
        let reset = entity.clone();
        let close = entity.clone();
        let model = id.to_owned();
        let header = h_flex()
            .w_full()
            .gap(space(7.))
            .text_size(space(13.))
            .child(
                Icon::new(AppIcon::Sliders)
                    .size(space(16.))
                    .text_color(c.primary),
            )
            .child(div().min_w_0().truncate().child(id.to_owned()))
            .when(width > 440., |el| {
                el.child(muted(tr("settings.ai_providers.editor_group.title"), c))
            })
            .child(div().flex_1())
            .child(
                Button::new("ai-reset-model")
                    .small()
                    .rounded_full()
                    .disabled(saving)
                    .icon(AppIcon::Rotate)
                    .label(tr("settings.ai_providers.ui.reset"))
                    .on_click(move |_, window, cx| {
                        reset.update(cx, |owner, cx| {
                            for input in [
                                &owner.forms.ai_provider_context_window_input,
                                &owner.forms.ai_provider_max_tokens_input,
                            ] {
                                set_input_value(input, "", window, cx);
                            }
                            owner.reset_provider_test(cx);
                        })
                    }),
            )
            .child(
                Button::new("ai-collapse-model")
                    .small()
                    .rounded_full()
                    .disabled(saving)
                    .icon(AppIcon::ChevronUp)
                    .accessibility_label(tr("settings.ai_providers.ui.collapse"))
                    .on_click(move |_, window, cx| {
                        close.update(cx, |owner, cx| owner.edit_ai_model(&model, window, cx))
                    }),
            );
        let spec = |label: &str, control: Div| {
            v_flex()
                .gap(space(6.))
                .min_w_0()
                .when(width >= 575., |el| el.flex_1())
                .when(width < 575., |el| el.w_full())
                .child(div().text_size(space(13.)).child(tr(label)))
                .child(h_flex().w_full().child(control))
        };
        let limit = |input: &Entity<InputState>| {
            field(input, c, saving).child(muted("tokens".to_owned(), c))
        };
        let alias = h_flex()
            .flex_1()
            .min_w_0()
            .px(space(11.))
            .h(space(35.))
            .rounded(space(11.))
            .bg(c.card)
            .child(muted(id.to_owned(), c).truncate())
            .opacity(0.65);
        let fields = div()
            .flex()
            .w_full()
            .gap(space(12.))
            .when(width < 575., |el| el.flex_col())
            .child(spec("settings.ai_providers.name.label", alias))
            .child(spec(
                "settings.ai_providers.context_window.label",
                limit(&f.ai_provider_context_window_input),
            ))
            .child(spec(
                "settings.ai_providers.max_tokens.label",
                limit(&f.ai_provider_max_tokens_input),
            ));
        // These capabilities have no persisted per-model representation yet.
        // Do not present a local toggle that silently forgets its value on save.
        let mut effort = h_flex()
            .flex_wrap()
            .gap(space(5.))
            .child(tr("settings.ai_providers.ui.effort"));
        for (i, label) in [
            "settings.ai_providers.ui.low",
            "settings.ai_providers.ui.medium",
            "settings.ai_providers.ui.high",
            "settings.ai_providers.ui.xhigh",
            "settings.ai_providers.ui.max",
        ]
        .into_iter()
        .enumerate()
        {
            effort = effort.child(
                pill(("ai-effort", i), c, cx)
                    .disabled(true)
                    .label(tr(label)),
            );
        }
        let extras = h_flex()
            .w_full()
            .flex_wrap()
            .gap(space(16.))
            .text_size(space(13.))
            .text_color(c.muted)
            .child(
                h_flex()
                    .gap(space(8.))
                    .child(tr("settings.ai_providers.ui.vision"))
                    .child(
                        md3_switch("ai-image")
                            .checked(miaominal_agent::model::supports_vision(
                                self.ai_draft_kind(),
                                id,
                            ))
                            .borderless()
                            .disabled(true)
                            .accessibility_label(tr("settings.ai_providers.ui.vision")),
                    ),
            )
            .child(effort);
        v_flex()
            .w_full()
            .gap(space(15.))
            .child(header)
            .child(fields)
            .child(extras)
            .child(
                v_flex()
                    .gap(space(7.))
                    .child(
                        div()
                            .text_size(space(13.))
                            .text_color(c.muted)
                            .child(tr("settings.ai_providers.ui.prompt")),
                    )
                    .child(
                        muted(tr("settings.ai_providers.ui.prompt_hint"), c)
                            .w_full()
                            .min_h(space(76.))
                            .bg(c.card)
                            .rounded(space(11.))
                            .p(space(11.)),
                    ),
            )
    }

    fn models_panel(
        &self,
        entity: &Entity<Self>,
        editor: &AiEditor,
        width: f32,
        c: ShellColors,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let f = &self.forms;
        let saving = self.ai_busy();
        let mut chips = h_flex().w_full().flex_wrap().gap(space(8.));
        for (i, model) in f.ai_models.iter().enumerate() {
            let id = model.id.clone();
            let remove_id = id.clone();
            let active = f.ai_editing_model.as_ref() == Some(&id);
            let t = transition(
                (SharedString::from(format!("ai-chip-{i}")), "selected"),
                if active { 1f32 } else { 0. },
                indicator_motion(cx),
                window,
                cx,
            )
            .clamp(0., 1.);
            let edit = entity.clone();
            let remove = entity.clone();
            let label = tr("settings.ai_providers.actions.edit_model");
            let delete = i18n::string_args(
                "settings.ai_providers.actions.remove_model",
                &[("model", &id)],
            );
            let chip = h_flex()
                .min_w_0()
                .max_w_full()
                .rounded_full()
                .h(space(32.))
                .bg(mix(c.card, c.selected, t))
                .child(
                    Button::new(("ai-chip", i))
                        .small()
                        .min_w_0()
                        .rounded_full()
                        .p_0()
                        .h_full()
                        .pl(space(11.))
                        .pr(space(4.))
                        .disabled(saving)
                        .aria_expanded(active)
                        .accessibility_label(format!("{id} · {label}"))
                        .tooltip(format!("{id} · {label}"))
                        .when(
                            model.context_window.is_some() || model.max_tokens.is_some() || active,
                            |button| {
                                button.child(
                                    Icon::new(AppIcon::Sliders)
                                        .size(space(13.))
                                        .text_color(c.primary),
                                )
                            },
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(mix(c.foreground, c.on_selected, t))
                                .text_size(space(13.))
                                .child(id.clone()),
                        )
                        .on_click(move |_, window, cx| {
                            edit.update(cx, |owner, cx| owner.edit_ai_model(&id, window, cx))
                        }),
                )
                .child(
                    Button::new(("ai-remove", i))
                        .small()
                        .p_0()
                        .size(space(27.))
                        .rounded_full()
                        .disabled(saving)
                        .accessibility_label(delete)
                        .child(Icon::new(AppIcon::Close).size(space(13.)))
                        .on_click(move |_, _, cx| {
                            remove.update(cx, |owner, cx| {
                                owner.show_ai_prompt(AiPrompt::Remove(remove_id.clone()), cx)
                            })
                        }),
                );
            chips = chips.child(animated(chip, editor.entered, window, cx));
        }
        let manual = entity.clone();
        chips = chips.child(
            pill("ai-manual", c, cx)
                .icon(AppIcon::Plus)
                .disabled(saving)
                .aria_expanded(editor.manual)
                .text_color(c.primary)
                .label(tr("settings.ai_providers.ui.manual"))
                .on_click(move |_, window, cx| {
                    manual.update(cx, |owner, cx| {
                        if let Some(id) = owner.forms.ai_editing_model.clone() {
                            owner.edit_ai_model(&id, window, cx);
                            if owner.forms.ai_editing_model.is_some() {
                                return;
                            }
                        }
                        if let Some(e) = &mut owner.ai_editor {
                            e.manual = !e.manual;
                            e.panel_entered = cx.background_executor().now();
                            if e.manual {
                                owner
                                    .forms
                                    .ai_provider_model_input
                                    .update(cx, |input, cx| input.focus(window, cx));
                            }
                        }
                        cx.notify();
                    })
                }),
        );
        let mut panel = v_flex()
            .w_full()
            .min_w_0()
            .flex_none()
            .rounded(space(20.))
            .p(space(if width < 490. { 12. } else { 18. }))
            .gap(space(15.))
            .bg(c.navigation)
            .child(chips);
        if editor.manual {
            let add = entity.clone();
            let close = entity.clone();
            let row = h_flex()
                .w_full()
                .gap(space(7.))
                .child(field(&f.ai_provider_model_input, c, saving))
                .child(
                    Button::new("ai-add-model")
                        .small()
                        .primary()
                        .disabled(saving)
                        .rounded_full()
                        .label(tr("settings.ai_providers.actions.add_model"))
                        .on_click(move |_, window, cx| {
                            add.update(cx, |owner, cx| owner.add_ai_models(window, cx))
                        }),
                )
                .child(
                    Button::new("ai-close-manual")
                        .small()
                        .rounded_full()
                        .icon(AppIcon::Close)
                        .accessibility_label(tr("settings.ai_providers.ui.collapse"))
                        .on_click(move |_, _, cx| {
                            close.update(cx, |owner, cx| {
                                if let Some(e) = &mut owner.ai_editor {
                                    e.manual = false;
                                }
                                cx.notify();
                            })
                        }),
                );
            panel = panel.child(animated(row, editor.panel_entered, window, cx));
        } else if let Some(id) = &f.ai_editing_model {
            panel = panel.child(animated(
                self.model_details(entity, id, width, c, cx),
                editor.panel_entered,
                window,
                cx,
            ));
        } else {
            panel = panel.child(muted(
                tr(if f.ai_models.is_empty() {
                    "settings.ai_providers.ui.empty"
                } else {
                    "settings.ai_providers.editor_group.description"
                }),
                c,
            ));
        }
        if !editor.manual && !f.ai_provider_model_input.read(cx).value().trim().is_empty() {
            panel = panel.child(
                muted(
                    i18n::string_args(
                        "settings.ai_providers.ui.pending_models",
                        &[("models", &f.ai_provider_model_input.read(cx).value())],
                    ),
                    c,
                )
                .truncate(),
            );
        }
        panel
    }

    pub(in crate::ui::features::settings) fn render_provider_editor(
        &self,
        entity: Entity<Self>,
        width: f32,
        c: ShellColors,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let editor = self.ai_editor.as_ref().expect("inline provider editor");
        let busy = self.ai_busy();
        let waiting = busy || self.ai_provider_api_key_load_in_progress.is_some();
        let f = &self.forms;
        let test = entity.clone();
        let testing = self.ai_provider_test_in_progress;
        let tools = h_flex()
            .w_full()
            .flex_wrap()
            .gap(space(8.))
            .mt(space(8.))
            .px(space(6.))
            .child(
                h_flex()
                    .gap(space(8.))
                    .text_color(c.primary)
                    .font_weight(FontWeight::MEDIUM)
                    .child(Icon::new(AppIcon::Grid).size(space(16.)))
                    .child(tr("settings.ai_providers.model.label"))
                    .child(
                        muted(f.ai_models.len().to_string(), c)
                            .bg(c.navigation)
                            .rounded_full()
                            .px(space(7.)),
                    ),
            )
            .child(div().flex_1())
            .child(
                pill("ai-fetch", c, cx)
                    .disabled(true)
                    .icon(AppIcon::Download)
                    .label(tr("settings.ai_providers.ui.fetch"))
                    .tooltip(tr("settings.ai_providers.ui.pending")),
            )
            .child(
                pill("ai-test", c, cx)
                    .disabled(waiting || testing || f.ai_models.is_empty())
                    .when(testing, |b| {
                        b.child(crate::ui::components::md3_spinner(14.))
                    })
                    .when(!testing, |b| b.icon(AppIcon::Play))
                    .label(tr("settings.ai_providers.actions.test_connection"))
                    .on_click(move |_, _, cx| {
                        test.update(cx, |owner, cx| owner.test_ai_provider_connection(cx))
                    }),
            );
        let mut body = v_flex()
            .w_full()
            .flex_none()
            .gap(space(13.))
            .child(self.connection_panel(&entity, editor, width, c, window, cx))
            .child(tools)
            .child(self.models_panel(&entity, editor, width, c, window, cx));
        if let Some((_, model)) = &editor.removed {
            let undo = entity.clone();
            body = body.child(
                h_flex()
                    .w_full()
                    .gap(space(6.))
                    .child(
                        muted(
                            i18n::string_args(
                                "settings.ai_providers.ui.removed",
                                &[("model", &model.id)],
                            ),
                            c,
                        )
                        .truncate(),
                    )
                    .child(
                        Button::new("ai-undo")
                            .small()
                            .rounded_full()
                            .disabled(busy)
                            .text_color(c.primary)
                            .label(tr("settings.ai_providers.ui.undo"))
                            .on_click(move |_, _, cx| {
                                undo.update(cx, |owner, cx| {
                                    if let Some((index, model)) =
                                        owner.ai_editor.as_mut().and_then(|e| e.removed.take())
                                    {
                                        owner
                                            .forms
                                            .ai_models
                                            .insert(index.min(owner.forms.ai_models.len()), model);
                                        owner.reset_provider_test(cx);
                                    }
                                })
                            }),
                    ),
            );
        }
        if let Some((ok, message)) = &self.ai_provider_test_status {
            body = body.child(muted(message.clone(), c).text_color(if *ok {
                c.primary
            } else {
                c.danger
            }));
        }
        let mut footer = h_flex().w_full().flex_wrap().gap(space(8.));
        if let Some(provider) = self
            .settings()
            .ai_providers
            .iter()
            .find(|p| Some(&p.id) == self.editing_ai_provider_id.as_ref())
        {
            let delete = entity.clone();
            let prompt = AiPrompt::Delete {
                id: provider.id.clone(),
                name: provider.name.clone(),
                count: provider.model_ids().count(),
            };
            footer = footer.child(
                Button::new("ai-delete")
                    .small()
                    .rounded_full()
                    .disabled(busy)
                    .text_color(c.danger)
                    .icon(AppIcon::Trash)
                    .accessibility_label(tr("settings.ai_providers.actions.delete"))
                    .when(width > 385., |el| {
                        el.label(tr("settings.ai_providers.actions.delete"))
                    })
                    .on_click(move |_, _, cx| {
                        delete.update(cx, |owner, cx| owner.show_ai_prompt(prompt.clone(), cx))
                    }),
            );
        }
        let cancel = entity.clone();
        footer = footer
            .child(div().flex_1())
            .child(
                pill("ai-cancel", c, cx)
                    .disabled(busy)
                    .label(tr("settings.sync.dialogs.common.cancel"))
                    .on_click(move |_, window, cx| {
                        cancel.update(cx, |owner, cx| {
                            owner.request_ai_leave(window, cx, |_, _, _| {})
                        })
                    }),
            )
            .child(
                Button::new("ai-save")
                    .small()
                    .rounded_full()
                    .primary()
                    .disabled(waiting)
                    .when(busy, |b| b.child(crate::ui::components::md3_spinner(14.)))
                    .when(!busy, |b| b.icon(AppIcon::Check))
                    .label(tr("settings.ai_providers.actions.save"))
                    .on_click(move |_, window, cx| {
                        entity.update(cx, |owner, cx| {
                            if let Some(e) = &mut owner.ai_editor {
                                e.next = None;
                            }
                            owner.submit_ai_provider_save(window, cx);
                        })
                    }),
            );
        animated(body.child(footer), editor.entered, window, cx).into_any_element()
    }
}
