//! The exhausted terminal retry stays over the terminal, in the same position as the countdown.
use super::{SessionController, connection, copy_error_button, opening_error_lines};
use crate::ui::{
    assets::AppIcon,
    components::{
        EditorFooterActionTone, button::Button, editor_footer_button, shell_tokens::space,
    },
    contracts::TabId,
    i18n,
};
use gpui_kit::{
    App, AvailableSpace, Entity, FontWeight, IntoElement, RenderOnce, SharedString, WeakEntity,
    Window,
    base::motion::{Transition, transition},
    canvas,
    component::{
        Disableable, Icon, h_flex, live_region::LiveRegion, scroll::ScrollableElement, v_flex,
    },
    div,
    prelude::*,
    rgb,
};
use std::time::{Duration, Instant};

#[derive(IntoElement)]
pub(super) struct Notice {
    pub(super) tab_id: TabId,
    pub(super) owner: WeakEntity<SessionController>,
    pub(super) profile_id: Option<String>,
    pub(super) summary: String,
    pub(super) error: SharedString,
    pub(super) finished: Option<Instant>,
}

// Keep the untouched worker error for details and copying. Only summarize known causes.
fn reason_key(error: &str) -> &'static str {
    let cause = opening_error_lines(error).0.to_ascii_lowercase();
    if cause.contains("connection refused") || cause.contains("actively refused") {
        "session.workspace.reconnect_refused"
    } else if cause.contains("timed out") || cause.contains("timeout") {
        "session.workspace.reconnect_timeout"
    } else if cause.contains("unreachable") || cause.contains("no route to host") {
        "session.workspace.reconnect_unreachable"
    } else {
        "session.workspace.reconnect_offline"
    }
}

impl RenderOnce for Notice {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = ("reconnect-notice", self.tab_id.raw());
        let details = window.use_keyed_state(id, cx, |_, _| false);
        let expanded = *details.read(cx);
        let reveal = transition(
            (id, "details"),
            if expanded { 1.0f32 } else { 0.0 },
            Transition::new(Duration::from_millis(270)).ease(gpui_kit::ease_in_out),
            window,
            cx,
        );
        let progress = match self.finished {
            Some(at) if !cx.reduce_motion() => (at.elapsed().as_secs_f32() / 0.36).min(1.),
            _ => 1.,
        };
        if progress < 1. {
            window.request_animation_frame();
        }

        // Measure this pane, not the entire window. Split panes can be narrower than the actions.
        div().absolute().inset_0().child(
            canvas(
                move |bounds, window, cx| {
                    let scale = f32::from(window.rem_size()) / 14.;
                    let width = f32::from(bounds.size.width) / scale;
                    let height = f32::from(bounds.size.height) / scale;
                    let mut overlay = self
                        .layout(width, height, progress, reveal, details, cx)
                        .into_any_element();
                    overlay.prepaint_as_root(
                        bounds.origin,
                        bounds.size.map(AvailableSpace::Definite),
                        window,
                        cx,
                    );
                    overlay
                },
                |_, mut overlay, window, cx| overlay.paint(window, cx),
            )
            .size_full(),
        )
    }
}

impl Notice {
    fn layout(
        self,
        width: f32,
        height: f32,
        progress: f32,
        reveal: f32,
        details: Entity<bool>,
        cx: &App,
    ) -> impl IntoElement {
        let roles = miaominal_settings::current_theme().material.roles;
        let english = i18n::current_language() == miaominal_settings::AppLanguage::English;
        let max_width = if english { 556. } else { 448. };
        let stacked = width < max_width + 12.;
        let compact = width < if english { 320. } else { 258. };
        let margin = if height < 220. { 6. } else { 20. };
        let expand = 1. - (1. - progress).powi(3);
        let ink = ((progress - 0.24) / 0.57).clamp(0., 1.);
        let row_height = if stacked { 102. } else { 68. };
        let available = (height - row_height - margin - 8.).max(0.);
        let actions = self.actions(details, compact, english, cx);
        let reason = i18n::string(reason_key(&self.error));
        let caption = v_flex()
            .min_w_0()
            .flex_1()
            .gap(space(2.))
            .child(
                div()
                    .truncate()
                    .text_size(space(15.))
                    .line_height(space(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(roles.on_surface))
                    .child(LiveRegion::new(
                        SharedString::from(format!("reconnect-failed-{}", self.tab_id)),
                        i18n::string("session.workspace.reconnect_failed"),
                    )),
            )
            .child(
                div()
                    .truncate()
                    .text_size(space(13.))
                    .line_height(space(18.))
                    .text_color(rgb(roles.on_surface_variant))
                    .child(reason),
            );
        let heading = h_flex()
            .min_w_0()
            .gap(space(13.))
            .when(!compact, |row| {
                row.child(
                    div()
                        .size(space(41.))
                        .flex_shrink_0()
                        .child(connection::reconnect_failure_mark()),
                )
            })
            .child(caption)
            .when_else(stacked, |row| row.w_full(), |row| row.flex_1());
        let main = div()
            .flex()
            .items_center()
            .w_full()
            .min_w_0()
            .gap(space(6.))
            .h(space(44. + (row_height - 44.) * expand))
            .flex_shrink_0()
            .opacity(ink)
            .pl(space(if compact { 8. } else { 16. }))
            .pr(space(10.))
            .when(stacked, |row| row.flex_col().justify_center())
            .child(heading)
            .child(actions);
        let card = v_flex()
            .occlude()
            .w_full()
            .min_w_0()
            .max_w(space(268. + (max_width - 268.) * expand))
            .rounded(space(22. + 2. * expand))
            .shadow_md()
            .bg(rgb(roles.surface_container_high))
            .when(reveal > 0., |card| {
                card.child(self.details(reveal, available))
            })
            .child(main);
        v_flex()
            .size_full()
            .items_center()
            .justify_end()
            .px(space(if compact { 4. } else { 12. }))
            .pb(space(margin))
            .child(card)
    }

    fn actions(
        &self,
        details: Entity<bool>,
        compact: bool,
        english: bool,
        cx: &App,
    ) -> impl IntoElement {
        let tab_id = self.tab_id;
        let roles = miaominal_settings::current_theme().material.roles;
        let expanded = *details.read(cx);
        let label = SharedString::from(i18n::string(if expanded {
            "session.workspace.reconnect_collapse"
        } else {
            "session.workspace.reconnect_details"
        }));
        let toggle = Button::new(SharedString::from(format!("reconnect-details-{tab_id}")))
            .ghost()
            .rounded_full()
            .flex_shrink_0()
            .h(space(34.))
            .px(space(9.))
            .toggled(expanded)
            .accessibility_label(label.clone())
            // Reserve room for "Collapse" so the centered row stays still on toggle.
            .when(english && !compact, |button| button.w(space(92.)))
            .when(compact, |button| button.tooltip(label.clone()))
            .child(
                h_flex()
                    .gap(space(3.))
                    .text_size(space(13.))
                    .text_color(rgb(roles.on_surface_variant))
                    .when(!compact, |row| row.child(label))
                    .child(
                        Icon::new(if expanded {
                            AppIcon::ChevronDown
                        } else {
                            AppIcon::ChevronUp
                        })
                        .size(space(14.)),
                    ),
            )
            .on_click(move |_, _, cx| {
                details.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                })
            });
        let owner = self.owner.clone();
        let profile_id = self.profile_id.clone();
        let retry = editor_footer_button(
            SharedString::from(format!("session-reconnect-{tab_id}")),
            i18n::string("session.workspace.reconnect_action"),
            (!compact).then_some(AppIcon::Rotate),
            EditorFooterActionTone::Primary,
            cx,
            move |_, cx| {
                if let Some(profile) = &profile_id {
                    let _ = owner.update(cx, |controller, cx| {
                        if controller.shows_terminal_failure(tab_id) {
                            controller.reconnect_session_tab(tab_id, profile, true, cx);
                        }
                    });
                }
            },
        )
        .h(space(36.))
        .px(space(if compact { 8. } else { 16. }))
        .flex_shrink_0()
        .disabled(self.profile_id.is_none());
        let owner = self.owner.clone();
        let hide_label = SharedString::from(i18n::string("session.workspace.hide_action"));
        let hide = Button::new(SharedString::from(format!("session-hide-{tab_id}")))
            .ghost()
            .size(space(32.))
            .rounded_full()
            .p_0()
            .flex_shrink_0()
            .accessibility_label(hide_label.clone())
            .tooltip(hide_label)
            .child(
                Icon::new(AppIcon::Close)
                    .size(space(16.))
                    .text_color(rgb(roles.on_surface_variant)),
            )
            .on_click(move |_, _, cx| {
                let _ = owner.update(cx, |controller, cx| {
                    controller.hide_preserved_history_popup(tab_id, cx)
                });
            });
        h_flex()
            .gap(space(6.))
            .flex_shrink_0()
            .child(toggle)
            .child(retry)
            .child(hide)
    }

    fn details(self, reveal: f32, available: f32) -> impl IntoElement {
        let roles = miaominal_settings::current_theme().material.roles;
        let copy = copy_error_button(
            SharedString::from(format!("reconnect-copy-{}", self.tab_id)),
            self.error.clone(),
            self.owner,
        );
        let text = v_flex()
            .w_full()
            .min_w_0()
            .gap(space(5.))
            .text_size(space(13.))
            .line_height(space(18.))
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(roles.on_surface))
                    .child(self.summary),
            )
            .child(
                div()
                    .text_color(rgb(roles.on_surface_variant))
                    .child(self.error),
            );
        let body = h_flex()
            .w_full()
            .min_w_0()
            .rounded(space(14.))
            .bg(rgb(roles.surface_container_low))
            .pl(space(14.))
            .pr(space(8.))
            .py(space(11.))
            .gap(space(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .max_h(space((available - 32.).clamp(32., 115.)))
                    .overflow_y_scrollbar()
                    .id(("reconnect-error", self.tab_id.raw()))
                    .child(text),
            )
            .child(copy);
        v_flex()
            .w_full()
            .min_h_0()
            .overflow_hidden()
            .opacity(reveal)
            .when(reveal < 1., |area| {
                area.max_h(space(available.min(147.) * reveal))
            })
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(space(10.))
                    .pt(space(10.))
                    .child(body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::reason_key;

    #[test]
    fn only_known_reconnect_causes_get_specific_labels() {
        assert_eq!(
            reason_key("failed to connect to [::1]:22: Connection refused (os error 61)"),
            "session.workspace.reconnect_refused"
        );
        assert_eq!(
            reason_key("TCP connection to host:22 timed out after 5 seconds"),
            "session.workspace.reconnect_timeout"
        );
        assert_eq!(
            reason_key("failed to connect: No route to host"),
            "session.workspace.reconnect_unreachable"
        );
        assert_eq!(
            reason_key("failed to connect: network is unreachable"),
            "session.workspace.reconnect_unreachable"
        );
        assert_eq!(
            reason_key("SSH server closed the connection"),
            "session.workspace.reconnect_offline"
        );
    }
}
