use crate::ui::assets::AppIcon;
use crate::ui::components::button::{Button, ButtonCustomVariant};
use crate::ui::components::forms::{new_input_state, set_input_value};
use crate::ui::components::group_accent::tag_colors;
use crate::ui::components::shell_tokens::{ShellColors, space};
use crate::ui::components::{HintedInput, field_label};
use crate::ui::i18n;
use gpui_kit::component::{
    Icon, h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    App, Context, Entity, Focusable as _, KeyDownEvent, Render, SharedString, Subscription,
    TestSupportExt as _, Window, div, prelude::*, px,
};
use miaominal_core::profile::SessionProfile;
use miaominal_services::ProfileService;
use std::collections::HashMap;

const SEPARATORS: [char; 4] = [',', '，', '\r', '\n'];

pub(super) struct TagEditor {
    pub(super) input: Entity<InputState>,
    selected: Vec<String>,
    existing: Vec<String>,
    _subscription: Subscription,
}

fn append_tag(tags: &mut Vec<String>, value: &str) {
    let tag = value.trim();
    if !tag.is_empty() && !tags.iter().any(|item| item.eq_ignore_ascii_case(tag)) {
        tags.push(tag.to_owned());
    }
}

fn existing_tags(profiles: &[SessionProfile]) -> Vec<String> {
    let mut tags = HashMap::new();
    for label in profiles.iter().flat_map(|profile| &profile.tags) {
        let label = label.trim();
        if !label.is_empty() {
            let entry = tags
                .entry(label.to_ascii_lowercase())
                .or_insert((label, 0usize));
            entry.1 += 1;
        }
    }
    let mut tags = tags.into_values().collect::<Vec<_>>();
    tags.sort_unstable_by_key(|&(label, count)| (std::cmp::Reverse(count), label));
    tags.into_iter()
        .map(|(label, _)| label.to_owned())
        .collect()
}

impl TagEditor {
    pub(super) fn new(
        selected: &[String],
        profiles: &[SessionProfile],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = new_input_state(
            i18n::string("placeholders.host_editor.tags"),
            "",
            false,
            window,
            cx,
        );
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                let state = input.read(cx);
                if !state.is_composing()
                    && (matches!(event, InputEvent::PressEnter { .. })
                        || (matches!(event, InputEvent::Change)
                            && state.value().contains(SEPARATORS)))
                {
                    this.commit(window, cx);
                }
                cx.notify();
            },
        );
        let mut editor = Self {
            input,
            selected: Vec::new(),
            existing: Vec::new(),
            _subscription: subscription,
        };
        editor.reset(selected, profiles, window, cx);
        editor
    }

    pub(super) fn reset(
        &mut self,
        selected: &[String],
        profiles: &[SessionProfile],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected.clear();
        for tag in selected {
            append_tag(&mut self.selected, tag);
        }
        self.existing = existing_tags(profiles);
        set_input_value(&self.input, "", window, cx);
        cx.notify();
    }

    /// Saving the form also commits text that has not yet become a chip.
    pub(super) fn value(&self, cx: &App) -> Vec<String> {
        let mut tags = self.selected.clone();
        let draft = self.input.read(cx).value();
        for tag in ProfileService::parse_tags(&draft.replace(SEPARATORS, ",")) {
            append_tag(&mut tags, &tag);
        }
        tags
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = self.value(cx);
        set_input_value(&self.input, "", window, cx);
        cx.notify();
    }

    fn suggestions(&self, text: &str) -> Vec<String> {
        let query = text.trim().to_lowercase();
        self.existing
            .iter()
            .filter(|tag| !self.selected.iter().any(|t| t.eq_ignore_ascii_case(tag)))
            .filter(|tag| query.is_empty() || tag.to_lowercase().contains(&query))
            .take(4)
            .cloned()
            .collect()
    }

    fn backspace(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "backspace" || event.is_held || self.selected.is_empty() {
            return;
        }
        let input = self.input.read(cx);
        if !input.is_composing()
            && input.value().is_empty()
            && self.input.focus_handle(cx).is_focused(window)
        {
            self.selected.pop();
            cx.stop_propagation();
            window.prevent_default();
            cx.notify();
        }
    }

    fn chip(&self, label: String, selected: bool, cx: &Context<Self>) -> Button {
        let colors = ShellColors::current();
        let material = miaominal_settings::current_theme().material;
        let (fill, ink) = if selected {
            tag_colors(&label, &material, colors.chip)
        } else {
            (colors.chip, colors.muted)
        };
        let key = if selected {
            "hosts.editor.tags.remove"
        } else {
            "hosts.editor.tags.choose"
        };
        let action = i18n::string_args(key, &[("tag", &label)]);
        Button::new(SharedString::from(format!(
            "host-tag-{}-{label}",
            if selected { "remove" } else { "add" }
        )))
        .h(space(28.0))
        .max_w_full()
        .min_w_0()
        .px(space(8.0))
        .gap(space(5.0))
        .rounded(miaominal_settings::scaled_font_size(9.0))
        .bg(fill)
        .text_color(ink)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(fill)
                .foreground(ink)
                .hover(fill.blend(ink.opacity(0.09)))
                .active(fill.blend(ink.opacity(0.15))),
        )
        .accessibility_label(action.clone())
        .tooltip(action)
        .when(!selected, |button| {
            button.child(Icon::new(AppIcon::Plus).size(space(13.0)).flex_shrink_0())
        })
        .child(
            div()
                .min_w_0()
                .max_w(space(184.0))
                .truncate()
                .text_size(space(13.0))
                .child(label.clone()),
        )
        .when(selected, |button| {
            button.child(Icon::new(AppIcon::Close).size(space(13.0)).flex_shrink_0())
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            if selected {
                this.selected.retain(|tag| tag != &label);
            } else {
                append_tag(&mut this.selected, &label);
                set_input_value(&this.input, "", window, cx);
            }
            this.input.focus_handle(cx).focus(window, cx);
            cx.notify();
        }))
    }
}

impl Render for TagEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = ShellColors::current();
        let draft = self.input.read(cx).value();
        let focused = self.input.focus_handle(cx).is_focused(window);
        let suggestions = self.suggestions(&draft);
        let add = i18n::string("hosts.editor.tags.add");
        let field = v_flex()
            .w_full()
            .min_w_0()
            .rounded(space(14.0))
            .bg(colors.chip)
            .border_2()
            .border_color(if focused { colors.primary } else { colors.chip })
            .px(space(8.0))
            .py(space(5.0))
            .gap(space(4.0))
            .when(!self.selected.is_empty(), |field| {
                field.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(space(6.0))
                        .pt(space(3.0))
                        .children(
                            self.selected
                                .iter()
                                .map(|tag| self.chip(tag.clone(), true, cx)),
                        ),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(space(4.0))
                    .child(
                        div()
                            .id("host-tag-input")
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .capture_key_down(cx.listener(Self::backspace))
                            .child(
                                HintedInput::new(&self.input)
                                    .appearance(false)
                                    .w_full()
                                    .px_0()
                                    .hint_left(px(0.0)),
                            ),
                    )
                    .child(
                        Button::new("host-tag-add")
                            .size(space(30.0))
                            .p_0()
                            .rounded_full()
                            .bg(colors.primary_container)
                            .text_color(colors.on_primary_container)
                            .accessibility_label(add.clone())
                            .tooltip(add)
                            .child(Icon::new(AppIcon::Plus).size(space(18.0)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.commit(window, cx);
                                this.input.focus_handle(cx).focus(window, cx);
                            })),
                    ),
            );
        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(field_label(i18n::string("hosts.editor.fields.tags"), false))
            .child(field)
            .when(!suggestions.is_empty(), |editor| {
                editor.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(space(6.0))
                        .child(
                            div()
                                .text_size(space(12.0))
                                .text_color(colors.muted)
                                .child(i18n::string("hosts.editor.tags.existing")),
                        )
                        .children(
                            suggestions
                                .into_iter()
                                .map(|label| self.chip(label, false, cx)),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{TestAppContext, component::Root, test::TestWindowExt as _};

    #[test]
    fn suggestions_deduplicate_variants_and_prioritize_frequent_labels() {
        let mut first = SessionProfile::blank("first", 0);
        first.tags = vec!["Alpha".into(), " Web API ".into(), " ".into()];
        let mut second = SessionProfile::blank("second", 1);
        second.tags = vec!["web api".into(), "主库".into()];
        assert_eq!(
            existing_tags(&[first, second]),
            ["Web API", "Alpha", "主库"]
        );
    }

    #[gpui_kit::test]
    fn edit_tags_with_keyboard_suggestions_and_chip_actions(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let mut profile = SessionProfile::blank("test", 0);
        profile.tags = vec!["Docker".into(), "SSH".into(), "Web API".into()];
        let mut editor = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| TagEditor::new(&["SSH".into()], &[profile], window, cx));
            editor = Some(view.clone());
            Root::new(view, window, cx)
        });
        let editor = editor.unwrap();
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("host-tag-add-SSH").is_none());
            window.click("host-tag-input", cx);
            window.input("doc", cx);
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("host-tag-add-Web API").is_none());
            window.click("host-tag-add-Docker", cx);
            assert_eq!(editor.read(cx).value(cx), ["SSH", "Docker"]);
            window.input("Web API", cx);
            window.press("enter", cx);
        });
        cx.update(|window, cx| {
            assert_eq!(editor.read(cx).selected, ["SSH", "Docker", "Web API"]);
            window.input("ssh, 主库，Dev,dev", cx);
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert_eq!(
                editor.read(cx).selected,
                ["SSH", "Docker", "Web API", "主库", "Dev"]
            );
            window.press("backspace", cx);
            window.click("host-tag-remove-SSH", cx);
            assert_eq!(editor.read(cx).value(cx), ["Docker", "Web API", "主库"]);
            window.input("ab", cx);
            window.press("backspace", cx);
            window.click("host-tag-add", cx);
            assert_eq!(editor.read(cx).selected, ["Docker", "Web API", "主库", "a"]);
            window.input("pending", cx);
            assert_eq!(
                editor.read(cx).value(cx),
                ["Docker", "Web API", "主库", "a", "pending"]
            );
            editor.update(cx, |editor, cx| {
                editor.reset(&["Test".into()], &[], window, cx)
            });
            assert_eq!(editor.read(cx).value(cx), ["Test"]);
        });
    }
}
