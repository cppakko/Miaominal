use crate::ui::assets::AppIcon;
use crate::ui::components::group_accent::tag_colors;
use crate::ui::components::shell_tokens::{ShellColors, space};
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::{
    App, Hsla, IntoElement, RenderOnce, SharedString, TestSupportExt as _, Window, div, prelude::*,
};

const HEIGHT: f32 = 20.0;
const GROUP_FONT_SIZE: f32 = 12.0;
const FOLDER_SIZE: f32 = 14.0;
const SEPARATOR_GAP: f32 = 8.0;
const FONT_SIZE: f32 = 11.5;
const PADDING: f32 = 6.0;
const GAP: f32 = 4.0;
const MAX_BADGES: usize = 4;

// Keep complete labels when possible. A single long tag can ellipsize
// beside the count without displacing the rest of the card.
fn visible_count(tags: &[String], available: f32, text_width: impl Fn(&str) -> f32) -> usize {
    let mut widths = [0.0; MAX_BADGES];
    let mut used = 0.0;
    for (i, tag) in tags.iter().take(MAX_BADGES).enumerate() {
        used += text_width(tag) + PADDING * 2.0;
        widths[i] = used;
        used += GAP;
    }
    for count in (1..=tags.len().min(MAX_BADGES)).rev() {
        let remaining = tags.len() - count;
        let extra = if remaining == 0 {
            0.0
        } else {
            GAP + PADDING * 2.0 + text_width(&format!("+{remaining}"))
        };
        if widths[count - 1] + extra <= available {
            return count;
        }
    }
    // If a truncated first label would be little more than an ellipsis,
    // give the entire slot to the count.
    let minimum = if tags.len() == 1 { 34.0 } else { 64.0 };
    usize::from(!tags.is_empty() && available >= minimum)
}

#[derive(IntoElement)]
pub(super) struct HostMetadata {
    pub id: SharedString,
    pub group: Option<String>,
    pub tags: Vec<String>,
    pub width: f32,
    pub surface: Hsla,
}

impl RenderOnce for HostMetadata {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let material = miaominal_settings::current_theme().material;
        let colors = ShellColors::current();
        let style = window.text_style();
        let text_width = |text: &str, size: f32| {
            let line = window.text_system().shape_line(
                SharedString::from(text.to_owned()),
                space(size).to_pixels(window.rem_size()),
                &[style.to_run(text.len())],
                None,
            );
            (f32::from(line.width()) * 14.0 / f32::from(window.rem_size())).ceil()
        };
        let tag_width = |tag: &str| text_width(tag, FONT_SIZE);
        let (group_width, available) = self.group.as_deref().map_or((0.0, self.width), |group| {
            let natural = FOLDER_SIZE + GAP + text_width(group, GROUP_FONT_SIZE);
            let divider = 2.0 * SEPARATOR_GAP + 1.0;
            // Give tags at least their count when the group stays legible.
            // A group on its own can use the entire secondary line.
            if !self.tags.is_empty() {
                let count_width = tag_width(&format!("+{}", self.tags.len())) + 2.0 * PADDING;
                let limit = self.width - divider - count_width;
                if limit >= natural.min(52.0) {
                    let width = natural.min((self.width * 0.5).max(84.0)).min(limit);
                    return (width, self.width - width - divider);
                }
            }
            (natural.min(self.width), 0.0)
        });
        let show_tags = !self.tags.is_empty() && available > 0.0;
        let count = visible_count(&self.tags, available, tag_width);
        let hidden = self.tags.len() - count;
        let badge = |label: String, fill: Hsla, ink: Hsla| {
            div()
                .min_w_0()
                .truncate()
                .rounded(space(6.0))
                .px(space(PADDING))
                .text_size(space(FONT_SIZE))
                .line_height(space(HEIGHT))
                .bg(fill)
                .text_color(ink)
                .child(label)
        };
        let tags = h_flex()
            .id(SharedString::from(format!("{}:tags", self.id)))
            .test_support()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .gap(space(GAP))
            .children(self.tags.into_iter().take(count).map(|label| {
                let (fill, ink) = tag_colors(&label, &material, self.surface);
                badge(label, fill, ink)
            }))
            .when(hidden > 0, |row| {
                row.child(badge(format!("+{hidden}"), colors.chip, colors.muted).flex_shrink_0())
            });

        h_flex()
            .w_full()
            .min_w_0()
            .h(space(HEIGHT))
            .flex_shrink_0()
            .overflow_hidden()
            .gap(space(SEPARATOR_GAP))
            .when_some(self.group, |row, group| {
                row.child(
                    h_flex()
                        .id(SharedString::from(format!("{}:group-label", self.id)))
                        .test_support()
                        .w(space(group_width))
                        .flex_shrink_0()
                        .gap(space(GAP))
                        .text_color(colors.muted)
                        .child(
                            Icon::new(AppIcon::Folder)
                                .size(space(FOLDER_SIZE))
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(space(GROUP_FONT_SIZE))
                                .line_height(space(HEIGHT))
                                .child(group),
                        ),
                )
                .when(show_tags, |row| {
                    row.child(
                        div()
                            .w(space(1.0))
                            .h(space(12.0))
                            .flex_shrink_0()
                            .bg(colors.muted.opacity(0.35)),
                    )
                })
            })
            .when(show_tags, |row| row.child(tags))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badges_reserve_the_count_and_keep_long_labels_readable() {
        let tags = vec!["Redis".to_owned(); 8];
        let width = |text: &str| if text.starts_with('+') { 15.0 } else { 30.0 };
        assert_eq!(visible_count(&[], 160.0, width), 0);
        assert_eq!(visible_count(&tags[..3], 160.0, width), 3);
        assert_eq!(visible_count(&tags[..3], 48.0, width), 0);
        assert_eq!(visible_count(&tags[..1], 35.0, width), 1);
        assert_eq!(visible_count(&tags[..1], 26.0, width), 0);
        assert_eq!(visible_count(&tags[..4], 138.0, width), 2);
        assert_eq!(visible_count(&tags, 160.0, |_| 300.0), 1);
        assert_eq!(visible_count(&tags, 600.0, width), MAX_BADGES);
    }
}
