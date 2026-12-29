use super::*;
use crate::ui::components::{FontFamilyPickerState, font_family_picker, md3_switch};
use gpui_kit::{ScrollAnchor, base::MotionReveal, radians};
use miaominal_settings::TerminalRightClickBehavior;

const ADVANCED_DURATION: Duration = Duration::from_millis(260);

const ACCENTS: [(&str, u32, &str); 6] = [
    ("#a75b23", 0xa75b23, "onboarding.preferences.amber"),
    ("#2f6fed", 0x2f6fed, "onboarding.preferences.blue"),
    ("#5568a4", 0x5568a4, "onboarding.preferences.indigo"),
    ("#24785d", 0x24785d, "onboarding.preferences.jade"),
    ("#915286", 0x915286, "onboarding.preferences.violet"),
    ("#a6425b", 0xa6425b, "onboarding.preferences.rose"),
];

pub(super) fn color_name(seed: &str) -> String {
    ACCENTS
        .iter()
        .find(|(hex, ..)| seed.eq_ignore_ascii_case(hex))
        .map(|(_, _, key)| i18n::string(key))
        .unwrap_or_else(|| seed.to_owned())
}

fn row(colors: ShellColors, key: &'static str, control: impl IntoElement) -> impl IntoElement {
    h_flex()
        .min_w(space(265.0))
        .flex_1()
        .rounded(space(20.0))
        .bg(colors.card)
        .gap(space(8.0))
        .min_h(space(62.0))
        .px(space(14.0))
        .py(space(9.0))
        .items_center()
        .justify_between()
        .child(i18n::string(key))
        .child(control)
}

pub(super) fn render(
    settings: Entity<SettingsController>,
    short: bool,
    scroll: &ScrollHandle,
    colors: ShellColors,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let advanced = window.use_keyed_state("onboarding-preferences-advanced", cx, |_, _| false);
    let expanded = *advanced.read(cx);
    let progress = transition(
        "onboarding-advanced-reveal",
        if expanded { 1.0_f32 } else { 0.0 },
        Transition::new(ADVANCED_DURATION).easing(cx.theme().motion_tokens().easing_move.clone()),
        window,
        cx,
    );
    let gap = space(if short { 8.0 } else { 12.0 });
    let anchor = ScrollAnchor::for_handle(scroll.clone());
    // Follow the growing panel only until the toggle reaches the top of the
    // scroll area. Keep it reachable even if the options exceed the viewport.
    if expanded && progress < 1.0 {
        anchor.scroll_to(window, cx);
    }
    let toggle_anchor = anchor.clone();
    let controller = settings.read(cx);
    let prefs = controller.settings();
    let size = prefs.terminal_font_size;
    let swatches = h_flex()
        .gap(space(6.0))
        .items_center()
        .children(ACCENTS.into_iter().map(|(hex, color, key)| {
            let selected = hex.eq_ignore_ascii_case(controller.onboarding_seed());
            let entity = settings.clone();
            Button::new(key)
                .rounded(px(999.0))
                .p_0()
                .size(space(22.0))
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(rgb(color).into())
                        .foreground(rgb(0xffffff).into())
                        .hover(rgb(color).opacity(0.78).into()),
                )
                .bg(rgb(color))
                .aria_selected(selected)
                .accessibility_label(i18n::string(key))
                .tooltip(i18n::string(key))
                .when(selected, |this| {
                    this.child(Icon::new(AppIcon::Check).size(space(15.0)))
                })
                .on_click(move |_, window, cx| {
                    entity.update(cx, |controller, cx| {
                        if controller.update_seed_color(hex.to_string(), cx) {
                            controller
                                .forms
                                .seed_color_picker
                                .update(cx, |picker, cx| picker.set_value(rgb(color), window, cx));
                            controller.forms.terminal_color_scheme_select.update(
                                cx,
                                |select, cx| {
                                    select.set_selected_value(
                                        &miaominal_settings::TerminalColorScheme::ThemeDefault,
                                        window,
                                        cx,
                                    );
                                },
                            );
                        }
                    })
                })
        }));
    let toggle = Button::new("onboarding-preferences-advanced-toggle")
        .ghost()
        .toggled(expanded)
        .rounded(px(999.0))
        .h(space(28.0))
        .text_color(colors.muted)
        .accessibility_label(i18n::string("onboarding.preferences.advanced_title"))
        .child(
            h_flex()
                .gap(space(6.0))
                .text_size(space(12.0))
                .child(i18n::string("onboarding.preferences.advanced_title"))
                .child(
                    Icon::new(AppIcon::ChevronDown)
                        .rotate(radians(-std::f32::consts::PI * progress))
                        .size(space(14.0)),
                ),
        )
        .on_click(move |_, window, cx| {
            if !expanded && cx.reduce_motion() {
                toggle_anchor.scroll_to(window, cx);
            }
            advanced.update(cx, |value, cx| {
                *value = !*value;
                cx.notify();
            })
        });
    let disclosure = v_flex()
        .id("onboarding-advanced-disclosure")
        .test_support()
        .w_full()
        .items_center()
        .anchor_scroll(Some(anchor))
        .child(toggle)
        .when(expanded || progress > 0.0, |this| {
            let panel = div()
                .id("onboarding-advanced-options")
                .test_support()
                .w_full()
                .pt(gap)
                .opacity(progress)
                .child(advanced_options(
                    settings.clone(),
                    short,
                    colors,
                    window,
                    cx,
                ));
            if cx.reduce_motion() {
                return this.child(panel);
            }
            this.child(MotionReveal::new(
                "onboarding-advanced-height",
                progress,
                panel.into_any_element(),
            ))
        });
    v_flex()
        .w_full()
        .items_center()
        .gap(gap)
        .child(heading(
            "onboarding.preferences.title",
            Some("onboarding.preferences.subtitle"),
            OnboardingStep::Preferences,
            colors,
        ))
        .child(
            h_flex()
                .w_full()
                .gap(space(10.0))
                .flex_wrap()
                .child(row(colors, "onboarding.preferences.accent", swatches))
                .child(row(
                    colors,
                    "onboarding.preferences.size",
                    onboarding_terminal_font_size_stepper(size.to_string(), settings.clone(), cx),
                )),
        )
        .child(
            v_flex()
                .w_full()
                .rounded(space(20.0))
                .bg(colors.chip)
                .px(space(18.0))
                .py(space(11.0))
                .font_family(miaominal_settings::terminal_font_family())
                .text_size(px(size))
                .line_height(px(size * 1.45))
                .text_color(colors.muted)
                .child(
                    h_flex()
                        .gap(px(size * 0.6))
                        .flex_wrap()
                        .child(div().text_color(colors.primary).child("dev@atlas"))
                        .child("~/projects $ ls"),
                )
                .child("assets   src   Cargo.toml")
                .child(
                    h_flex()
                        .gap(px(size * 0.6))
                        .flex_wrap()
                        .child(div().text_color(colors.primary).child("dev@atlas"))
                        .child("~/projects $")
                        .child(div().w(px(size * 0.54)).h(px(size)).bg(colors.primary)),
                ),
        )
        .child(disclosure)
        .into_any_element()
}

fn advanced_options(
    settings: Entity<SettingsController>,
    short: bool,
    colors: ShellColors,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let forms = settings.read(cx).forms();
    let prefs = settings.read(cx).settings();
    let interface_size = prefs.interface_font_size.to_string();
    let line_height = prefs.line_height.to_string();
    let shift = prefs.terminal_shift_right_click_context_menu;
    let seed = settings.read(cx).onboarding_seed().to_owned();
    let material = miaominal_settings::current_theme().material;
    if forms.seed_color_picker.read(cx).value() != Some(rgb(material.source).into()) {
        forms.seed_color_picker.update(cx, |picker, cx| {
            picker.set_value(rgb(material.source), window, cx)
        });
    }
    v_flex()
        .w_full()
        .gap(space(if short { 14.0 } else { 21.0 }))
        .bg(colors.chip)
        .p_4()
        .rounded(space(20.0))
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_start()
                .gap_3()
                .child(onboarding_field(
                    i18n::string("settings.appearance.font_family.label"),
                    onboarding_font_family_control(forms.font_family_picker, settings.clone(), cx),
                ))
                .child(onboarding_field(
                    i18n::string("settings.appearance.terminal_font_family.label"),
                    onboarding_terminal_font_family_control(
                        forms.terminal_font_family_picker,
                        settings.clone(),
                        cx,
                    ),
                )),
        )
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_start()
                .gap_3()
                .child(onboarding_field(
                    i18n::string("settings.appearance.interface_font_size.label"),
                    onboarding_interface_font_size_stepper(interface_size, settings.clone(), cx),
                ))
                .child(onboarding_field(
                    i18n::string("settings.appearance.line_height.label"),
                    onboarding_line_height_stepper(line_height, settings.clone(), cx),
                )),
        )
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_start()
                .gap_3()
                .child(onboarding_field(
                    i18n::string("settings.appearance.seed_color.label"),
                    ColorPicker::new(&forms.seed_color_picker)
                        .with_size(Size::Medium)
                        .label(seed)
                        .into_any_element(),
                ))
                .child(onboarding_field(
                    i18n::string("settings.appearance.font_fallbacks.label"),
                    onboarding_font_fallbacks_control(forms.font_fallbacks_input, settings.clone()),
                )),
        )
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_start()
                .gap_3()
                .child(onboarding_field(
                    i18n::string("settings.key_bindings.right_click.label"),
                    onboarding_right_click_behavior_control(
                        forms.terminal_right_click_behavior_select,
                    ),
                ))
                .child(onboarding_field(
                    i18n::string("settings.key_bindings.shift_right_click.label"),
                    onboarding_shift_right_click_control(shift, settings),
                )),
        )
        .into_any_element()
}

fn onboarding_field(label: impl Into<SharedString>, content: AnyElement) -> AnyElement {
    let roles = miaominal_settings::current_theme().material.roles;

    v_flex()
        .min_w(rems(15.0))
        .flex_1()
        .gap_2()
        .child(
            div()
                .text_size(miaominal_settings::FontSize::Input.scaled())
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(roles.on_surface_variant))
                .child(label.into()),
        )
        .child(content)
        .into_any_element()
}

fn onboarding_font_family_control(
    picker: Entity<FontFamilyPickerState>,
    entity: Entity<SettingsController>,
    cx: &App,
) -> AnyElement {
    setting_field_with_reset_action(
        font_family_picker(
            "onboarding-interface-font-family",
            &picker,
            Size::Medium,
            cx,
        ),
        false,
        move |window, cx| {
            entity.update(cx, |this, cx| {
                this.reset_font_family(window, cx);
            });
        },
    )
    .into_any_element()
}

fn onboarding_terminal_font_family_control(
    picker: Entity<FontFamilyPickerState>,
    entity: Entity<SettingsController>,
    cx: &App,
) -> AnyElement {
    setting_field_with_reset_action(
        font_family_picker("onboarding-terminal-font-family", &picker, Size::Medium, cx),
        false,
        move |window, cx| {
            entity.update(cx, |this, cx| {
                this.reset_terminal_font_family(window, cx);
            });
        },
    )
    .into_any_element()
}

fn onboarding_font_fallbacks_control(
    input: Entity<InputState>,
    entity: Entity<SettingsController>,
) -> AnyElement {
    let roles = miaominal_settings::current_theme().material.roles;

    setting_field_with_reset_action(
        div().flex_1().min_w(px(0.0)).child(
            surface_text_input(&input, TextInputSurface::Highest)
                .with_size(Size::Medium)
                .text_color(rgb(roles.on_surface))
                .into_any_element(),
        ),
        false,
        move |window, cx| {
            entity.update(cx, |this, cx| {
                this.reset_font_fallbacks(window, cx);
            });
        },
    )
    .into_any_element()
}

fn onboarding_right_click_behavior_control(
    select_state: Entity<SelectState<Vec<SelectOption<TerminalRightClickBehavior>>>>,
) -> AnyElement {
    md3_select(&select_state)
        .with_size(Size::Medium)
        .w_full()
        .into_any_element()
}

fn onboarding_shift_right_click_control(
    enabled: bool,
    entity: Entity<SettingsController>,
) -> AnyElement {
    md3_switch("onboarding-shift-right-click-menu")
        .accessibility_label(i18n::string(
            "settings.key_bindings.shift_right_click.label",
        ))
        .checked(enabled)
        .on_click(move |enabled, _, cx| {
            entity.update(cx, |this, cx| {
                this.set_terminal_shift_right_click_context_menu(*enabled, cx);
            });
        })
        .into_any_element()
}

fn onboarding_interface_font_size_stepper(
    value: String,
    entity: Entity<SettingsController>,
    cx: &App,
) -> AnyElement {
    let entity_for_dec = entity.clone();
    let entity_for_inc = entity;

    onboarding_number_stepper(
        "onboarding-interface-font-size",
        value,
        cx,
        move |_, cx| {
            entity_for_dec.update(cx, |this, cx| {
                this.adjust_interface_font_size(-miaominal_settings::STEP, cx);
            });
        },
        move |_, cx| {
            entity_for_inc.update(cx, |this, cx| {
                this.adjust_interface_font_size(miaominal_settings::STEP, cx);
            });
        },
    )
}

fn onboarding_terminal_font_size_stepper(
    value: String,
    entity: Entity<SettingsController>,
    cx: &App,
) -> AnyElement {
    let entity_for_dec = entity.clone();
    let entity_for_inc = entity;

    onboarding_number_stepper(
        "onboarding-terminal-font-size",
        value,
        cx,
        move |_, cx| {
            entity_for_dec.update(cx, |this, cx| {
                this.adjust_terminal_font_size(-miaominal_settings::STEP, cx);
            });
        },
        move |_, cx| {
            entity_for_inc.update(cx, |this, cx| {
                this.adjust_terminal_font_size(miaominal_settings::STEP, cx);
            });
        },
    )
}

fn onboarding_line_height_stepper(
    value: String,
    entity: Entity<SettingsController>,
    cx: &App,
) -> AnyElement {
    let entity_for_dec = entity.clone();
    let entity_for_inc = entity;

    onboarding_number_stepper(
        "onboarding-line-height",
        value,
        cx,
        move |_, cx| {
            entity_for_dec.update(cx, |this, cx| {
                this.adjust_line_height(-miaominal_settings::STEP, cx);
            });
        },
        move |_, cx| {
            entity_for_inc.update(cx, |this, cx| {
                this.adjust_line_height(miaominal_settings::STEP, cx);
            });
        },
    )
}

fn onboarding_number_stepper(
    id_prefix: &'static str,
    value: String,
    cx: &App,
    on_decrement: impl Fn(&mut Window, &mut App) + 'static,
    on_increment: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let roles = miaominal_settings::current_theme().material.roles;
    let hover = color_with_alpha(roles.on_surface, 0x14).into();
    let active = color_with_alpha(roles.on_surface, 0x1E).into();
    type StepButtonAction = Box<dyn Fn(&mut Window, &mut App)>;
    let step_button = |suffix: &'static str, label: &'static str, on_click: StepButtonAction| {
        Button::new(SharedString::from(format!("{id_prefix}-{suffix}")))
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(rgb(roles.surface_container_low).into())
                    .foreground(rgb(roles.on_surface).into())
                    .hover(hover)
                    .active(active),
            )
            .size(space(32.0))
            .p_0()
            .rounded(px(999.0))
            .label(label)
            .on_click(move |_, window, cx| on_click(window, cx))
    };

    h_flex()
        .items_center()
        .gap_1()
        .p(space(4.0))
        .rounded(px(999.0))
        .bg(rgb(roles.surface_container_high))
        .child(step_button("dec", "-", Box::new(on_decrement)))
        .child(
            div()
                .min_w(rems(2.3))
                .px_2()
                .text_size(miaominal_settings::FontSize::Subheading.scaled())
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(roles.on_surface))
                .text_center()
                .child(value),
        )
        .child(step_button("inc", "+", Box::new(on_increment)))
        .into_any_element()
}
