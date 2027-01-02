//! The selected notification belongs to this popover. The history is shared by all windows.
use super::*;
use crate::ui::components::{
    ContentMotion,
    button::ButtonCustomVariant,
    empty_state::{EmptyState, EmptyStateSize},
    shell_tokens::space,
};
use gpui_kit::{
    Div, FontWeight, Hsla, Pixels, TestSupportExt as _,
    base::ElementExt as _,
    component::{Disableable as _, scroll::ScrollableElement},
};
use miaominal_settings::theme::{Md3Roles, RoleGroup};
use std::cell::Cell;

mod mark;

#[derive(Default)]
struct Panel {
    scroll: gpui_kit::ScrollHandle,
    selected: Option<u64>,
    feedback: Option<(u64, Feedback)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Feedback {
    Sending,
    Submitted,
    Unavailable,
}

fn featured_index(entries: &[AppNotificationEntry], selected: Option<u64>) -> Option<usize> {
    // History is priority-sorted. An explicit selection must still be actionable.
    entries
        .iter()
        .position(|e| Some(e.sequence) == selected && e.action.is_some())
        .or_else(|| {
            entries
                .iter()
                .position(|e| e.priority >= AppNotificationPriority::High || e.action.is_some())
        })
}

fn title(entry: &AppNotificationEntry) -> String {
    match entry.action {
        Some(AppNotificationAction::RetryPreferences) => {
            i18n::string("notifications.center.preferences")
        }
        Some(AppNotificationAction::RetryOpenSshProjection) => {
            i18n::string("notifications.center.projection")
        }
        _ => entry.title.clone(),
    }
}

fn message(entry: &AppNotificationEntry) -> &str {
    if entry.message.is_empty()
        && matches!(
            entry.action,
            Some(
                AppNotificationAction::RetryPreferences
                    | AppNotificationAction::RetryOpenSshProjection
            )
        )
    {
        &entry.title
    } else {
        &entry.message
    }
}

fn clock(created: SystemTime, today: time::OffsetDateTime) -> String {
    let at = time::OffsetDateTime::from(created).to_offset(today.offset());
    if at.date() == today.date() {
        format!("{:02}:{:02}", at.hour(), at.minute())
    } else if at.year() == today.year() {
        format!(
            "{:02}-{:02} {:02}:{:02}",
            at.month() as u8,
            at.day(),
            at.hour(),
            at.minute()
        )
    } else {
        at.date().to_string()
    }
}

fn close_button(id: impl Into<gpui_kit::ElementId>, label: String, color: u32) -> Button {
    Button::new(id)
        .ghost()
        .size(space(28.))
        .rounded_full()
        .p_0()
        .accessibility_label(label)
        .child(
            Icon::new(AppIcon::Close)
                .size(space(15.))
                .text_color(rgb(color)),
        )
}

pub(super) fn render(
    activity: Option<AnyElement>,
    popover: Entity<PopoverState>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let state = window.use_keyed_state("notification-panel", cx, |_, _| Panel::default());
    let mut entries = notification_center_entries(cx);
    let scroll = &state.read(cx).scroll;
    let focus = featured_index(&entries, state.read(cx).selected);
    if let Some(i) = focus {
        entries[..=i].rotate_right(1);
    }
    let live = activity.is_some();
    let roles = miaominal_settings::current_theme().material.roles;
    let count = entries.len();
    let undo = cx
        .try_global::<GlobalNotificationCenter>()
        .is_some_and(|center| !center.0.removed.is_empty());
    let viewport = window.viewport_size();
    let scale = f32::from(window.rem_size()) / 14.;
    let width = px(NOTIFICATION_PANEL_WIDTH * scale).min((viewport.width - px(16.)).max(px(1.)));
    let cap = (viewport.height - px(84.) * scale).max(px(120.));
    let close = popover.clone();
    let controls = h_flex()
        .gap_1()
        .when(undo, |bar| {
            bar.child(
                Button::new("notification-center-undo")
                    .compact()
                    .rounded_full()
                    .label(i18n::string(if count == 0 {
                        "notifications.center.undo_clear"
                    } else {
                        "notifications.center.undo"
                    }))
                    .on_click(|_, window, cx| {
                        cx.global_mut::<GlobalNotificationCenter>().0.undo_removal();
                        refresh_app_windows(cx);
                        window.refresh();
                    }),
            )
        })
        .when(!undo || count > 0, |bar| {
            bar.child(
                Button::new("notification-center-clear")
                    .compact()
                    .rounded_full()
                    .icon(AppIcon::Trash)
                    .when(undo, |b| {
                        let label = i18n::string("notifications.center.clear_all");
                        b.accessibility_label(label.clone()).tooltip(label)
                    })
                    .when(!undo, |b| {
                        b.label(i18n::string("notifications.center.clear_all"))
                    })
                    .disabled(count == 0)
                    .on_click(|_, window, cx| {
                        clear_all_notifications(cx);
                        window.refresh();
                    }),
            )
        });
    let today =
        time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    let mut history = v_flex().w_full().gap(space(2.));
    if entries.is_empty() {
        history = history.child(
            EmptyState::new(
                IconName::Bell,
                i18n::string("notifications.center.empty_title"),
            )
            .description(i18n::string("notifications.center.empty"))
            .size(EmptyStateSize::Compact)
            .min_height(132.)
            .build(),
        );
    }
    for (index, entry) in entries.into_iter().enumerate() {
        let selected = index == 0 && focus.is_some();
        let sequence = entry.sequence;
        let time = clock(entry.created_at, today);
        let row = if selected {
            hero(&entry, time, &state, &popover, cx)
        } else {
            compact(&entry, time, &state, roles)
        };
        let item =
            ContentMotion::fields(("notification-size", sequence), usize::from(selected), row);
        history = history.child(animated_row(&entry, item, window));
    }
    let count_badge = compact_badge(
        count.to_string(),
        roles.secondary_container,
        roles.on_secondary_container,
    );
    let mut controls = Some(controls);
    let mut count_badge = Some(count_badge);
    let main = h_flex()
        .w_full()
        .min_h(space(53.))
        .gap_2()
        .pl(space(17.))
        .pr(space(11.))
        .child(
            Icon::new(if live {
                gpui_kit::assets::IconName::Activity
            } else {
                gpui_kit::assets::IconName::Bell
            })
            .size(space(20.))
            .text_color(rgb(roles.primary)),
        )
        .child(
            div()
                .text_size(space(17.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(i18n::string(if live {
                    "notifications.center.status_title"
                } else {
                    "notifications.center.panel_title"
                })),
        )
        .when(!live, |bar| bar.children(count_badge.take()))
        .child(div().flex_1())
        .when(!live && width >= px(390.) * scale, |bar| {
            bar.children(controls.take())
        })
        .child(
            close_button(
                "notification-center-close",
                i18n::string("dialogs.common.close"),
                roles.on_surface_variant,
            )
            .on_click(move |_, window, cx| close.update(cx, |p, cx| p.dismiss(window, cx))),
        );
    v_flex()
        .id("notification-center-panel")
        .test_support()
        .w(width)
        .max_h(cap)
        .rounded(space(23.))
        .pb(space(9.))
        .bg(rgb(roles.surface_container))
        .text_color(rgb(roles.on_surface))
        .shadow_lg()
        .overflow_hidden()
        .child(main.flex_none())
        .when_some(activity, |panel, activity| {
            panel.child(
                div().w_full().px(space(9.)).flex_none().child(
                    div()
                        .w_full()
                        .max_h(cap * 0.42)
                        .overflow_y_scrollbar()
                        .child(activity),
                ),
            )
        })
        .when_some(controls, |panel, controls| {
            panel.child(
                h_flex()
                    .flex_none()
                    .min_h(space(42.))
                    .w_full()
                    .gap_2()
                    .pl(space(18.))
                    .pr(space(10.))
                    .flex_wrap()
                    .when(live, |row| {
                        row.child(
                            div()
                                .text_size(space(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(i18n::string("notifications.center.title")),
                        )
                    })
                    .children(count_badge)
                    .child(div().flex_1())
                    .child(controls),
            )
        })
        .child(
            v_flex()
                .w_full()
                .min_h_0()
                .relative()
                .max_h(space(426.))
                .overflow_hidden()
                .child(
                    div()
                        .id("notification-history-scroll")
                        .w_full()
                        .min_h_0()
                        .track_scroll(scroll)
                        .overflow_y_scroll()
                        .child(history.px(space(9.))),
                )
                .vertical_scrollbar(scroll),
        )
        .with_animation(
            "notification-center-panel-enter",
            notification_panel_enter_animation(),
            |el, t| {
                el.opacity(t)
                    .top(px((1. - t) * NOTIFICATION_PANEL_ENTER_OFFSET))
            },
        )
}

// Keep the measured height during the slide, then close the gap as the row fades.
fn animated_row(
    entry: &AppNotificationEntry,
    content: impl IntoElement,
    window: &mut Window,
) -> AnyElement {
    let key = entry.sequence;
    let height = window.with_global_id(("notification-measure", key).into(), |id, window| {
        window.with_element_state(id, |old: Option<Rc<Cell<Pixels>>>, _| {
            let h = old.unwrap_or_default();
            (h.clone(), h)
        })
    });
    let row = div()
        .id(SharedString::from(format!(
            "notification-history-{}",
            entry.id
        )))
        .test_support()
        .w_full()
        .flex_none()
        .child(content);
    if entry.dismissal_token.is_some() {
        let h = height.get();
        div()
            .w_full()
            .flex_none()
            .overflow_hidden()
            .capture_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .capture_any_mouse_up(|_, _, cx| cx.stop_propagation())
            .child(row)
            .with_animation(
                ("notification-exit", key),
                notification_item_exit_animation(),
                move |el, t| {
                    el.opacity(1. - t)
                        .left(px(t * NOTIFICATION_ITEM_EXIT_OFFSET))
                        .h(h * (1. - ((t - 0.25) / 0.75).max(0.)))
                },
            )
            .into_any_element()
    } else {
        row.on_prepaint(move |bounds, _, _| height.set(bounds.size.height))
            .with_animation(
                ("notification-enter", key),
                notification_item_enter_animation(),
                |el, t| {
                    el.opacity(t)
                        .top(px((1. - t) * NOTIFICATION_ITEM_ENTER_OFFSET))
                },
            )
            .into_any_element()
    }
}

fn remove(entry: &AppNotificationEntry, color: u32) -> Button {
    let id = entry.id.clone();
    close_button(
        SharedString::from(format!("notification-remove-{id}")),
        format!(
            "{} {}",
            i18n::string("notifications.center.remove"),
            title(entry)
        ),
        color,
    )
    .disabled(entry.dismissal_token.is_some())
    .on_click(move |_, window, cx| {
        remove_notification(&id, cx);
        window.refresh();
    })
}

fn compact(
    entry: &AppNotificationEntry,
    time: String,
    state: &Entity<Panel>,
    roles: Md3Roles,
) -> Div {
    let sync = entry.action == Some(AppNotificationAction::OpenSyncSettings);
    let accent = if sync {
        roles.primary
    } else if entry.history_icon == Some(AppIcon::Key) {
        roles.tertiary
    } else {
        notification_accent(entry.tone, &miaominal_settings::current_theme().material)
    };
    let icon = if sync {
        Icon::new(AppIcon::Rotate)
    } else if let Some(icon) = entry.history_icon {
        Icon::new(icon)
    } else {
        Icon::new(entry.tone.icon())
    };
    let sequence = entry.sequence;
    let mut summary = message(entry);
    if sync {
        // Keep the explanation here and show the next steps in the expanded card.
        summary = summary
            .split_inclusive(['。', '.'])
            .next()
            .unwrap_or_default();
    }
    let content = h_flex()
        .w_full()
        .items_start()
        .gap(space(10.))
        .child(
            div()
                .flex_none()
                .mt(space(3.))
                .size(space(34.))
                .rounded(space(12.))
                .flex()
                .items_center()
                .justify_center()
                .bg(color_with_alpha(accent, 28))
                .child(icon.size(space(18.)).text_color(rgb(accent))),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(space(2.))
                .child(
                    h_flex()
                        .w_full()
                        .gap_1()
                        .child(
                            div()
                                .min_w_0()
                                .when(entry.action.is_some(), |d| d.truncate())
                                .text_size(space(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(title(entry)),
                        )
                        .when(entry.action.is_some(), |row| {
                            row.child(
                                Icon::new(IconName::ChevronRight)
                                    .size(space(14.))
                                    .text_color(rgb(roles.on_surface_variant)),
                            )
                        }),
                )
                .when(!summary.is_empty(), |col| {
                    col.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .when(entry.action.is_some(), |d| d.truncate())
                            .text_size(space(12.5))
                            .line_height(space(19.))
                            .text_color(rgb(roles.on_surface_variant))
                            .child(summary.to_owned()),
                    )
                }),
        )
        .child(
            div()
                .flex_none()
                .text_size(space(11.5))
                .text_color(rgb(roles.on_surface_variant))
                .child(time),
        );
    let body = if entry.action.is_some() {
        let state = state.clone();
        Button::new(SharedString::from(format!(
            "notification-expand-{}",
            entry.id
        )))
        .ghost()
        .rounded(px(12.))
        .w_full()
        .h_auto()
        .p_0()
        .accessibility_label(format!(
            "{} {}",
            i18n::string("notifications.center.expand"),
            title(entry)
        ))
        .disabled(entry.dismissal_token.is_some())
        .child(content)
        .on_click(move |_, window, cx| {
            state.update(cx, |panel, cx| {
                panel.scroll.set_offset(Default::default());
                panel.selected = Some(sequence);
                panel.feedback = None;
                cx.notify();
            });
            window.refresh();
        })
        .into_any_element()
    } else {
        content.into_any_element()
    };
    h_flex()
        .w_full()
        .items_start()
        .gap_1()
        .min_h(space(58.))
        .pl(space(11.))
        .pr(space(5.))
        .py(space(9.))
        .rounded(space(15.))
        .child(div().flex_1().min_w_0().child(body))
        .child(remove(entry, roles.on_surface_variant))
}

fn hero(
    entry: &AppNotificationEntry,
    time: String,
    state: &Entity<Panel>,
    popover: &Entity<PopoverState>,
    cx: &App,
) -> Div {
    let material = miaominal_settings::current_theme().material;
    let roles = material.roles;
    let sync = entry.action == Some(AppNotificationAction::OpenSyncSettings);
    let sequence = entry.sequence;
    let feedback = state
        .read(cx)
        .feedback
        .filter(|(seq, _)| *seq == sequence)
        .map(|(_, v)| v);
    let sent = feedback == Some(Feedback::Submitted);
    let busy = feedback == Some(Feedback::Sending);
    let colors = if sent {
        material.extended.success
    } else if sync {
        RoleGroup {
            color: roles.primary,
            on_color: roles.on_primary,
            color_container: roles.primary_container,
            on_color_container: roles.on_primary_container,
        }
    } else if entry.priority == AppNotificationPriority::Critical
        || entry.tone == AppNotificationTone::Error
    {
        RoleGroup {
            color: roles.error,
            on_color: roles.on_error,
            color_container: roles.error_container,
            on_color_container: roles.on_error_container,
        }
    } else {
        material.extended.warning
    };
    let fg = colors.on_color_container;
    let background = Hsla::from(rgb(if material.dark {
        roles.surface_container
    } else {
        roles.surface_container_lowest
    }))
    .blend(
        Hsla::from(rgb(colors.color_container)).opacity(if material.dark { 0.42 } else { 0.64 }),
    );
    let color = Hsla::from(rgb(colors.color));
    let ink = Hsla::from(rgb(colors.on_color));
    let heading = match feedback {
        Some(Feedback::Submitted) => i18n::string("notifications.center.submitted"),
        Some(Feedback::Sending) => i18n::string("notifications.center.submitting"),
        Some(Feedback::Unavailable) => i18n::string("notifications.center.unavailable"),
        None => title(entry),
    };
    let message = if busy || sent {
        i18n::string(
            if entry.action == Some(AppNotificationAction::RetryPreferences) {
                "notifications.center.retry_preferences"
            } else {
                "notifications.center.retry_projection"
            },
        )
    } else if feedback.is_some() {
        title(entry)
    } else {
        message(entry).to_owned()
    };
    let actionable = entry.action.zip(entry.action_label.as_ref());
    let mut card = v_flex()
        .w_full()
        .relative()
        .overflow_hidden()
        .rounded(space(17.))
        .bg(background)
        .text_color(rgb(fg))
        .gap(space(6.))
        .pl(space(16.))
        .pr(space(8.))
        .pt(space(10.))
        .pb(space(14.))
        .mb(space(4.))
        .when(actionable.is_some(), |card| {
            card.min_h(space(120.))
                .child(mark::corner(sync, sent, busy, color, roles.error))
        })
        .child(
            h_flex()
                .w_full()
                .gap(space(7.))
                .child(
                    (if sent {
                        Icon::new(IconName::CircleCheck)
                    } else if sync {
                        Icon::new(AppIcon::Pause)
                    } else {
                        Icon::new(entry.tone.icon())
                    })
                    .size(space(18.))
                    .text_color(color),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(space(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(heading),
                )
                .child(div().text_size(space(11.5)).child(time))
                .child(remove(entry, fg)),
        );
    if !message.is_empty() {
        card = card.child(
            div()
                .w_full()
                .when(actionable.is_some(), |d| d.pr(space(100.)))
                .text_size(space(13.))
                .line_height(space(20.))
                .child(message),
        );
    }
    if let Some((action, label)) = actionable {
        let state = state.clone();
        let popover = popover.clone();
        let button = Button::new(SharedString::from(format!(
            "notification-history-action-{}",
            entry.id
        )))
        .custom(
            ButtonCustomVariant::new(cx)
                .color(color)
                .foreground(ink)
                .hover(color.blend(ink.opacity(0.08)))
                .active(color.blend(ink.opacity(0.12))),
        )
        .bg(color)
        .text_color(ink)
        .compact()
        .rounded_full()
        .px(space(14.))
        .min_w(space(81.))
        .h(space(32.))
        .border_0()
        .disabled(busy || sent || entry.dismissal_token.is_some())
        .when(sync, |b| b.icon(IconName::ExternalLink))
        .when(!sync && !busy, |b| {
            b.icon(if sent {
                AppIcon::Check
            } else {
                AppIcon::Rotate
            })
        })
        .when(busy, |b| {
            b.child(crate::ui::components::md3_spinner(14.).color(ink))
        })
        .label(if sent {
            i18n::string("notifications.center.sent")
        } else if busy {
            i18n::string("notifications.center.retrying")
        } else {
            label.clone()
        })
        .on_click(move |_, window, cx| dispatch(action, sequence, &state, &popover, window, cx));
        card = card.child(h_flex().mt(space(5.)).child(button));
    }
    card
}

fn dispatch(
    action: AppNotificationAction,
    sequence: u64,
    state: &Entity<Panel>,
    popover: &Entity<PopoverState>,
    window: &mut Window,
    cx: &mut App,
) {
    let accepted = execute_notification_action(action, window, cx);
    if accepted && action == AppNotificationAction::OpenSyncSettings {
        popover.update(cx, |popover, cx| popover.dismiss(window, cx));
        return;
    }
    let animate = accepted && !cx.reduce_motion();
    let result = if !accepted {
        Feedback::Unavailable
    } else if animate {
        Feedback::Sending
    } else {
        Feedback::Submitted
    };
    state.update(cx, |state, cx| {
        state.feedback = Some((sequence, result));
        cx.notify();
    });
    let state = state.downgrade();
    let popover = popover.downgrade();
    window
        .spawn(cx, async move |cx| {
            if animate {
                cx.background_executor()
                    .timer(Duration::from_millis(280))
                    .await;
                let _ = state.update(cx, |panel, cx| {
                    if panel.feedback == Some((sequence, Feedback::Sending)) {
                        panel.feedback = Some((sequence, Feedback::Submitted));
                        cx.notify();
                    }
                });
            }
            cx.background_executor()
                .timer(Duration::from_millis(1100))
                .await;
            let _ = cx.update(|window, cx| {
                let Some(state) = state.upgrade() else { return };
                let current = state.read(cx);
                if !current.feedback.is_some_and(|(seq, _)| seq == sequence) {
                    return;
                }
                let entries = notification_center_entries(cx);
                let unchanged = featured_index(&entries, current.selected).is_some_and(|i| {
                    entries[i].sequence == sequence && entries[i].dismissal_token.is_none()
                });
                state.update(cx, |panel, cx| {
                    panel.feedback = None;
                    cx.notify()
                });
                if accepted && unchanged {
                    let _ = popover.update(cx, |p, cx| p.dismiss(window, cx));
                }
            });
        })
        .detach();
}
