use crate::ui::components::group_accent::tag_colors;
use crate::ui::components::shell_tokens::{ShellColors, space};
use gpui_kit::component::h_flex;
use gpui_kit::{App, Hsla, IntoElement, RenderOnce, SharedString, Window, div, prelude::*};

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
    usize::from(!tags.is_empty())
}

#[derive(IntoElement)]
pub(super) struct TagBadges {
    pub tags: Vec<String>,
    pub width: f32,
    pub height: f32,
    pub surface: Hsla,
}

impl RenderOnce for TagBadges {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let material = miaominal_settings::current_theme().material;
        let colors = ShellColors::current();
        let font_size = space(FONT_SIZE).to_pixels(window.rem_size());
        let style = window.text_style();
        let count = visible_count(&self.tags, self.width, |tag| {
            let line = window.text_system().shape_line(
                SharedString::from(tag.to_owned()),
                font_size,
                &[style.to_run(tag.len())],
                None,
            );
            (f32::from(line.width()) * 14.0 / f32::from(window.rem_size())).ceil()
        });
        let hidden = self.tags.len() - count;
        let badge = |label: String, fill: Hsla, ink: Hsla| {
            div()
                .min_w_0()
                .truncate()
                .rounded(space(6.0))
                .px(space(PADDING))
                .text_size(space(FONT_SIZE))
                .line_height(space(self.height))
                .bg(fill)
                .text_color(ink)
                .child(label)
        };
        h_flex()
            .w_full()
            .min_w_0()
            .h(space(self.height))
            .flex_shrink_0()
            .overflow_hidden()
            .gap(space(GAP))
            .children(self.tags.into_iter().take(count).map(|label| {
                let (fill, ink) = tag_colors(&label, &material, self.surface);
                badge(label, fill, ink)
            }))
            .when(hidden > 0, |row| {
                row.child(badge(format!("+{hidden}"), colors.chip, colors.muted).flex_shrink_0())
            })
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
        assert_eq!(visible_count(&tags[..4], 138.0, width), 2);
        assert_eq!(visible_count(&tags, 160.0, |_| 300.0), 1);
        assert_eq!(visible_count(&tags, 600.0, width), MAX_BADGES);
    }
}
