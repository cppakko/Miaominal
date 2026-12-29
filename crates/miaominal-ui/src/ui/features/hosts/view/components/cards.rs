use super::badges::HostMetadata;
use crate::ui::components::button::{Button, ButtonCustomVariant};
use crate::ui::components::profile_icon::ProfileEmblem;
use crate::ui::components::shell_tokens::{ShellColors, ShellMetrics, space};
use crate::ui::i18n;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, IntoElement, SharedString, TestSupportExt as _, Window, div,
    prelude::*, rgb,
};
use miaominal_core::profile::SessionProfile;

fn visible_tags(tags: &[String]) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    for tag in tags
        .iter()
        .map(|tag| tag.trim().replace(['\n', '\r'], " "))
        .filter(|tag| !tag.is_empty())
    {
        if !result.iter().any(|item| item.eq_ignore_ascii_case(&tag)) {
            result.push(tag);
        }
    }
    result
}

#[derive(Clone, Copy)]
pub(in crate::ui::features::hosts) struct HostCardLayout {
    pub width: f32,
    pub height: f32,
    pub emblem: ProfileEmblem,
    pub group_selected: bool,
}

impl HostCardLayout {
    const GAP: f32 = 8.0;
    pub(in crate::ui::features::hosts) const ACTION_GAP: f32 = 2.0;
    pub(in crate::ui::features::hosts) const SHORTCUT_EXTRA_WIDTH: f32 = 8.0;

    pub(in crate::ui::features::hosts) fn split(self) -> bool {
        self.width >= 232.0
    }

    pub(in crate::ui::features::hosts) fn action_size(self) -> f32 {
        if self.is_list() || self.width < 310.0 {
            32.0
        } else {
            36.0
        }
    }

    fn padding(self) -> f32 {
        if self.width < 158.0 {
            4.0
        } else if self.is_list() || self.width < 328.0 {
            8.0
        } else {
            10.0
        }
    }

    fn emblem_size(self) -> Option<f32> {
        (self.width >= 186.0).then_some(if self.is_list() {
            28.0
        } else {
            ShellMetrics::CARD_ICON_SIZE
        })
    }

    fn text_width(self) -> f32 {
        let leading = self.emblem_size().map_or(0.0, |size| size + Self::GAP);
        let actions = if self.split() {
            2.0 * self.action_size() + Self::SHORTCUT_EXTRA_WIDTH + Self::ACTION_GAP
        } else {
            self.action_size()
        };
        self.width - 2.0 * self.padding() - leading - actions - Self::GAP
    }

    fn is_list(self) -> bool {
        // Switch to a single line before the title and badges would be clipped.
        self.height < 50.0
    }
}

pub(in crate::ui::features::hosts) enum HostCardAction {
    Connect,
    FilterGroup,
}

pub(in crate::ui::features::hosts) fn host_card(
    id: SharedString,
    profile: &SessionProfile,
    layout: HostCardLayout,
    editing: bool,
    actions: AnyElement,
    cx: &App,
    on_action: impl Fn(HostCardAction, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let colors = ShellColors::current();
    let material = miaominal_settings::current_theme().material;
    let (surface, state_layer) = if editing {
        (colors.selected, colors.foreground)
    } else if material.dark {
        (colors.hover, colors.foreground)
    } else {
        (
            rgb(material.roles.surface_container_lowest).into(),
            colors.primary,
        )
    };
    let list = layout.is_list();
    let radius = if list {
        14.0
    } else {
        ShellMetrics::CARD_RADIUS
    };
    let tags = visible_tags(&profile.tags);
    let group = profile.group.trim();
    let address = profile.summary();
    let (name, mut tooltip) = if profile.name.trim().is_empty() {
        (profile.host.clone(), address.clone())
    } else {
        (
            profile.name.clone(),
            format!("{} · {address}", profile.name),
        )
    };
    if !group.is_empty() {
        tooltip.push_str(&format!(" · {group}"));
    }
    if !tags.is_empty() {
        tooltip.push_str(&format!(" · {}", tags.join(", ")));
    }
    let connect_label = i18n::string_args(
        if profile.is_vnc() {
            "vnc.open"
        } else if profile.is_rdp() {
            "hosts.home.open_rdp"
        } else {
            "hosts.home.connect_name"
        },
        &[("name", &name)],
    );
    let show_group = !layout.group_selected && !group.is_empty();
    let title = h_flex()
        .min_w_0()
        .gap(space(7.0))
        .overflow_hidden()
        .when(list, |row| row.flex_1())
        .when(!list, |row| row.w_full())
        .child(
            div()
                .id(SharedString::from(format!("{id}:name")))
                .test_support()
                .min_w_0()
                .truncate()
                .text_size(space(if list { 14.0 } else { 15.0 }))
                .line_height(space(if list { 20.0 } else { 22.0 }))
                .font_weight(FontWeight::MEDIUM)
                .child(name),
        )
        .when(profile.is_remote_desktop(), |row| {
            row.child(
                div()
                    .flex_shrink_0()
                    .text_size(space(12.0))
                    .text_color(colors.muted)
                    .child(i18n::string(if profile.is_vnc() {
                        "vnc.protocol"
                    } else {
                        "hosts.editor.profile_kinds.rdp"
                    })),
            )
        })
        .when(list && show_group && layout.width >= 466.0, |row| {
            row.child(
                div()
                    .size(space(3.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(colors.muted.opacity(0.7)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_shrink_0()
                    .max_w(space(88.0))
                    .truncate()
                    .text_size(space(12.0))
                    .line_height(space(18.0))
                    .text_color(colors.muted)
                    .child(group.to_owned()),
            )
        });
    let has_tags = !tags.is_empty();
    let metadata = |width| HostMetadata {
        id: id.clone(),
        group: (!list && show_group).then(|| group.to_owned()),
        tags,
        width,
        surface,
    };
    let content = if list {
        h_flex()
            .flex_1()
            .min_w_0()
            .gap(space(10.0))
            .child(title)
            .when(layout.width >= 340.0, |row| {
                row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(colors.muted)
                        .text_size(space(12.0))
                        .line_height(space(18.0))
                        .child(address),
                )
            })
            .when(has_tags && layout.width >= 600.0, |row| {
                let width = (layout.width * 0.22).min(220.0);
                row.child(div().w(space(width)).flex_shrink_0().child(metadata(width)))
            })
    } else {
        let compact = layout.height < 76.0;
        let width = layout.text_width();
        v_flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .justify_center()
            .child(title)
            .when((show_group || has_tags) && width >= 64.0, |column| {
                column.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .mt(space(if compact { 5.0 } else { 7.0 }))
                        .child(metadata(width)),
                )
            })
    };
    let filter = on_action.clone();
    let row = h_flex()
        .absolute()
        .inset_0()
        .px(space(layout.padding()))
        .gap(space(HostCardLayout::GAP))
        .text_color(colors.foreground)
        .when_some(layout.emblem_size(), |row, size| {
            let mark = layout.emblem.render(size);
            if group.is_empty() {
                return row.child(mark);
            }
            let label = i18n::string_args(
                if layout.group_selected {
                    "hosts.menu.clear_group"
                } else {
                    "hosts.menu.filter_group"
                },
                &[("group", group)],
            );
            row.child(
                Button::new(SharedString::from(format!("{id}:group")))
                    .ghost()
                    .flex_shrink_0()
                    .rounded_full()
                    .p_0()
                    .size(space(size))
                    .accessibility_label(label.clone())
                    .tooltip(label)
                    .child(mark)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        filter(HostCardAction::FilterGroup, window, cx)
                    }),
            )
        })
        .child(content)
        .child(
            div()
                .id(SharedString::from(format!("{id}:menu-region")))
                .flex_shrink_0()
                .occlude()
                .on_click(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation()
                })
                .child(actions),
        );

    // The full-card connection target sits behind its independent controls.
    div()
        .w_full()
        .min_w_0()
        .h(space(layout.height))
        .relative()
        .overflow_hidden()
        .rounded(space(radius))
        .bg(surface)
        .child(
            Button::new(SharedString::from(format!("{id}:connect")))
                .ghost()
                .w_full()
                .h_full()
                .p_0()
                .rounded(miaominal_settings::scaled_font_size(radius))
                .bg(surface)
                .text_color(colors.foreground)
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(surface)
                        .foreground(colors.foreground)
                        .hover(surface.blend(state_layer.opacity(0.08)))
                        .active(surface.blend(state_layer.opacity(0.12))),
                )
                .accessibility_label(connect_label)
                .tooltip(tooltip)
                .capture_any_mouse_down(|event, window, _| {
                    if event.button == gpui_kit::MouseButton::Right {
                        window.prevent_default()
                    }
                })
                .on_click(move |event, window, cx| {
                    if event.click_count() == 1 {
                        on_action(HostCardAction::Connect, window, cx)
                    }
                }),
        )
        .child(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tags_keep_full_text_and_deduplicate() {
        assert_eq!(
            visible_tags(&[
                " dev ".into(),
                "DEV".into(),
                "".into(),
                "long tag without character clipping".into()
            ]),
            vec!["dev", "long tag without character clipping"]
        );
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use gpui_kit::{
        Context, Entity, Render, TestAppContext, component::Root, test::TestWindowExt as _,
    };
    use std::{cell::Cell, rc::Rc};
    struct CardHarness {
        profile: SessionProfile,
        connects: Rc<Cell<usize>>,
        more: Rc<Cell<usize>>,
    }
    impl Render for CardHarness {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let more = self.more.clone();
            let connects = self.connects.clone();
            host_card(
                "fixture".into(),
                &self.profile,
                HostCardLayout {
                    width: 280.0,
                    height: ShellMetrics::HOST_CARD_HEIGHT,
                    emblem: super::super::HostMarker::Group(0).for_profile(&self.profile),
                    group_selected: false,
                },
                false,
                Button::new("fixture-more")
                    .label("More")
                    .on_click(move |_, _, _| more.set(more.get() + 1))
                    .into_any_element(),
                cx,
                move |action, _, _| {
                    if matches!(action, HostCardAction::Connect) {
                        connects.set(connects.get() + 1);
                    }
                },
            )
        }
    }
    #[gpui_kit::test]
    fn card_height_is_identical_with_optional_group_and_tags(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let mut expected_height = None;
        for (group, tags) in [
            ("", vec![]),
            ("Production", vec![]),
            ("", vec!["dev".to_string()]),
            ("Production", vec!["dev".to_string(), "ssh".to_string()]),
        ] {
            let has_tags = !tags.is_empty();
            let (_, window_cx) = cx.add_window_view(move |window, cx| {
                let mut profile = SessionProfile::blank("fixture", 0);
                profile.name = "Fixture host".into();
                profile.group = group.into();
                profile.tags = tags;
                let view = cx.new(|_| CardHarness {
                    profile,
                    connects: Rc::new(Cell::new(0)),
                    more: Rc::new(Cell::new(0)),
                });
                Root::new(view, window, cx)
            });
            window_cx.update(|window, cx| {
                window.render_frame(cx);
                let card = window.find("fixture:connect").bounds();
                let height = card.size.height;
                let name = window.find("fixture:name").bounds();
                let label = window.try_find("fixture:group-label").map(|e| e.bounds());
                let tags = window.try_find("fixture:tags").map(|e| e.bounds());
                assert_eq!(label.is_some(), !group.is_empty());
                assert_eq!(tags.is_some(), has_tags);
                for item in [label, tags].into_iter().flatten() {
                    assert!(item.top() >= name.bottom());
                    assert!(item.bottom() <= card.bottom());
                }
                if let (Some(label), Some(tags)) = (label, tags) {
                    assert!(label.right() < tags.left());
                    assert_eq!(label.center().y, tags.center().y);
                }
                if let Some(expected) = expected_height {
                    assert_eq!(
                        height, expected,
                        "group and tags must not change card height"
                    );
                } else {
                    expected_height = Some(height);
                }
            });
        }
    }

    #[gpui_kit::test]
    fn card_main_and_more_have_independent_hit_regions(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let connects = Rc::new(Cell::new(0));
        let more = Rc::new(Cell::new(0));
        let output = connects.clone();
        let more_output = more.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let mut profile = SessionProfile::blank("fixture", 0);
            profile.name = "Fixture host".into();
            let view: Entity<CardHarness> = cx.new(|_| CardHarness {
                profile,
                connects: output,
                more: more_output,
            });
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.click("fixture-more", cx);
            assert_eq!(more.get(), 1);
            assert_eq!(connects.get(), 0);
            window.click("fixture:connect", cx);
            assert_eq!(connects.get(), 1);
            assert_eq!(more.get(), 1);
            let bounds = window.find("fixture:connect").bounds();
            let initial_scale = window.scale_factor();
            for scale in [1.5, 2.0] {
                window.set_scale_factor(scale);
                window.render_frame(cx);
                let scaled = window.find("fixture:connect").bounds();
                assert_eq!(scaled.origin, bounds.origin);
                assert_eq!(scaled.size.width, bounds.size.width);
                // The two text lines snap separately to device pixels. Their
                // combined natural height can vary by two physical pixels.
                let height_tolerance = 2.0 / scale.min(initial_scale);
                assert!(
                    (f32::from(scaled.size.height - bounds.size.height)).abs()
                        <= height_tolerance + 0.001,
                    "scale {scale}: baseline {bounds:?}, observed {scaled:?}",
                );
                window.click("fixture-more", cx);
                assert_eq!(connects.get(), 1);
            }
            assert_eq!(more.get(), 3);
        });
    }

    #[gpui_kit::test]
    fn card_multi_click_connects_once_and_allows_later_activations(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let connects = Rc::new(Cell::new(0));
        let more = Rc::new(Cell::new(0));
        let output = connects.clone();
        let more_output = more.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let view = cx.new(|_| CardHarness {
                profile: SessionProfile::blank("fixture", 0),
                connects: output,
                more: more_output,
            });
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.double_click("fixture:connect", cx);
            assert_eq!(connects.get(), 1, "a double-click must connect only once");
            window.click_with_options(
                "fixture:connect",
                gpui_kit::test::ClickOptions::new().with_count(3),
                cx,
            );
            assert_eq!(connects.get(), 2, "a triple-click must connect only once");
            window.click("fixture:connect", cx);
            window.click("fixture:connect", cx);
            assert_eq!(
                connects.get(),
                4,
                "separate single-clicks must still connect"
            );
            assert_eq!(more.get(), 0);
        });
    }

    #[gpui_kit::test]
    fn card_keyboard_activation_connects_once_per_press(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let connects = Rc::new(Cell::new(0));
        let output = connects.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let view = cx.new(|_| CardHarness {
                profile: SessionProfile::blank("fixture", 0),
                connects: output,
                more: Rc::new(Cell::new(0)),
            });
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.focus_next(cx);
            window.render_frame(cx);
            assert_eq!(window.find("fixture:connect").focused(), Some(true));
            window.press("enter", cx);
            assert_eq!(connects.get(), 1);
            window.press("space", cx);
            assert_eq!(connects.get(), 2);
        });
    }

    #[gpui_kit::test]
    fn right_click_does_not_focus_the_card(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let mut profile = SessionProfile::blank("fixture", 0);
            profile.name = "Fixture host".into();
            let view: Entity<CardHarness> = cx.new(|_| CardHarness {
                profile,
                connects: Rc::new(Cell::new(0)),
                more: Rc::new(Cell::new(0)),
            });
            Root::new(view, window, cx)
        });
        let center = cx.update(|window, cx| {
            window.render_frame(cx);
            window.find("fixture:connect").bounds().center()
        });
        cx.simulate_mouse_down(center, gpui_kit::MouseButton::Right, Default::default());
        cx.simulate_mouse_up(center, gpui_kit::MouseButton::Right, Default::default());
        cx.run_until_parked();
        cx.update(|window, cx| {
            assert!(
                window.focused(cx).is_none(),
                "a right-click must not leave focus (and its ring) on the card"
            );
        });
    }
}
