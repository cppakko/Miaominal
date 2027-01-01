use crate::ui::assets::AppIcon;
use crate::ui::components::button::{Button, ButtonCustomVariant};
use crate::ui::components::shell_tokens::{ShellColors, space};
use gpui_kit::component::{Icon, IconNamed, h_flex, scroll::ScrollableElement as _, v_flex};
use gpui_kit::{
    AnyElement, App, Bounds, Div, Easing, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _,
    TimedTransformation, Transformation, Window, canvas, div, fill, point, prelude::*, px, radians,
    relative, rgb, size, svg,
};
use miaominal_settings::FontSize;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(in crate::ui) enum EmptyStateTone {
    /// Unified Material 3 primary tonal presentation for all standard empty states.
    #[default]
    Primary,
    /// Recoverable error state (`error_container`).
    ErrorRecovery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(in crate::ui) enum EmptyStateSize {
    /// Full management page or main workspace viewport.
    #[default]
    Page,
    /// Side panel, drawer, or inspector pane.
    Panel,
    /// Compact card region, table viewport, or popover list.
    Compact,
    /// Inline row inside a dropdown picker, combobox, or settings bar.
    Inline,
}

struct EmptyLayout {
    min_height: f32,
    max_width: f32,
    emblem_width: f32,
    gap: f32,
    title: (FontSize, f32),
    description: (FontSize, f32),
}

struct TonePalette {
    flower: Hsla,
    glyph: Hsla,
    accent: Hsla,
}

impl EmptyStateTone {
    fn palette(self) -> TonePalette {
        let roles = miaominal_settings::current_theme().material.roles;
        let (flower, glyph, accent) = match self {
            Self::Primary => (
                roles.primary_container,
                roles.on_primary_container,
                roles.primary,
            ),
            Self::ErrorRecovery => (roles.error_container, roles.on_error_container, roles.error),
        };
        TonePalette {
            flower: rgb(flower).into(),
            glyph: rgb(glyph).into(),
            accent: rgb(accent).into(),
        }
    }
}

pub(in crate::ui) struct EmptyState {
    icon: Icon,
    side_icons: Option<[SharedString; 2]>,
    title: SharedString,
    description: Option<SharedString>,
    tone: EmptyStateTone,
    size: EmptyStateSize,
    min_height: Option<f32>,
    action: Option<AnyElement>,
}

impl EmptyState {
    pub fn new(icon: impl Into<Icon>, copy: impl Into<SharedString>) -> Self {
        let raw: SharedString = copy.into();
        let (title, description) = split_title_and_description(raw);
        Self {
            icon: icon.into(),
            side_icons: None,
            title,
            description,
            tone: EmptyStateTone::Primary,
            size: EmptyStateSize::Page,
            min_height: None,
            action: None,
        }
    }

    /// Only full pages have space for the two floating side tiles.
    pub fn side_icons(mut self, left: impl IconNamed, right: impl IconNamed) -> Self {
        self.side_icons = Some([left.path(), right.path()]);
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        let text: SharedString = description.into();
        if !text.as_ref().trim().is_empty() {
            self.description = Some(text);
        }
        self
    }

    pub fn tone(mut self, tone: EmptyStateTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn size(mut self, size: EmptyStateSize) -> Self {
        self.size = size;
        self
    }

    pub fn min_height(mut self, min_height: f32) -> Self {
        self.min_height = Some(min_height);
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }

    pub fn build(self) -> Div {
        let roles = miaominal_settings::current_theme().material.roles;
        let palette = self.tone.palette();

        let is_page = self.size == EmptyStateSize::Page;
        let layout = match self.size {
            EmptyStateSize::Page => EmptyLayout {
                min_height: 220.,
                max_width: 448.,
                emblem_width: 370.,
                gap: 14.,
                title: (FontSize::PageTitle, 28.),
                description: (FontSize::Heading, 22.),
            },
            EmptyStateSize::Panel => EmptyLayout {
                min_height: 164.,
                max_width: 246.,
                emblem_width: 74.,
                gap: 12.,
                title: (FontSize::Title, 23.),
                description: (FontSize::Subheading, 20.),
            },
            EmptyStateSize::Compact => EmptyLayout {
                min_height: 0.,
                max_width: 285.,
                emblem_width: 52.,
                gap: 8.,
                title: (FontSize::Heading, 21.),
                description: (FontSize::Input, 18.),
            },
            EmptyStateSize::Inline => {
                return self.build_inline(roles.on_surface, roles.on_surface_variant, palette);
            }
        };
        let min_height = self.min_height.unwrap_or(layout.min_height);
        let dots = self.side_icons.is_some();
        let emblem = build_emblem(
            self.icon,
            self.side_icons,
            is_page,
            dots,
            layout.emblem_width,
            palette,
        );
        let (title_font, title_line_height) = layout.title;
        let (desc_font, desc_line_height) = layout.description;

        let text_group = v_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(space(if is_page { 7.0 } else { 4.0 }))
            .child(
                div()
                    .w_full()
                    .text_size(title_font.scaled())
                    .line_height(miaominal_settings::scaled_line_height(title_line_height))
                    .font_weight(FontWeight::MEDIUM)
                    .text_center()
                    .text_color(rgb(roles.on_surface))
                    .child(self.title),
            )
            .when_some(self.description, |this, description| {
                this.child(
                    div()
                        .w_full()
                        .text_size(desc_font.scaled())
                        .line_height(miaominal_settings::scaled_line_height(desc_line_height))
                        .text_center()
                        .text_color(rgb(roles.on_surface_variant))
                        .child(description),
                )
            });

        div()
            .size_full()
            .min_w_0()
            .min_h(space(min_height))
            .flex()
            .items_center()
            .justify_center()
            .px(space(if is_page { 24.0 } else { 12.0 }))
            .py(space(if is_page { 16.0 } else { 8.0 }))
            .child(
                v_flex()
                    .id("empty-state-content")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .max_w(space(layout.max_width))
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .gap(space(layout.gap))
                    .child(emblem)
                    .child(text_group)
                    .when_some(self.action, |this, action| {
                        this.child(
                            div()
                                .pt(space(4.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(action),
                        )
                    }),
            )
    }

    pub fn build_page(self) -> Div {
        let inline = self.size == EmptyStateSize::Inline;
        scrollable_empty_page(
            self.build()
                .min_h_0()
                .p_0()
                .when(inline, |page| page.h_full().flex().items_center()),
        )
    }

    fn build_inline(self, on_surface: u32, on_surface_variant: u32, palette: TonePalette) -> Div {
        div().w_full().min_w_0().child(
            h_flex()
                .id("empty-state-content")
                .test_support()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(space(9.0))
                .px(space(10.0))
                .py(space(8.0))
                .child(self.icon.size(space(16.0)).text_color(palette.accent))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(space(1.0))
                        .child(
                            div()
                                .w_full()
                                .text_size(miaominal_settings::FontSize::Input.scaled())
                                .line_height(miaominal_settings::scaled_line_height(17.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(on_surface))
                                .child(self.title),
                        )
                        .when_some(self.description, |this, description| {
                            this.child(
                                div()
                                    .w_full()
                                    .text_size(miaominal_settings::FontSize::Body.scaled())
                                    .line_height(miaominal_settings::scaled_line_height(15.0))
                                    .text_color(rgb(on_surface_variant))
                                    .child(description),
                            )
                        }),
                )
                .when_some(self.action, |this, action| {
                    this.child(div().flex_shrink_0().child(action))
                }),
        )
    }
}

// All page artwork shares a 380 × 162 coordinate system. Percentages keep
// the tiles, grid and center aligned as a drawer narrows the workspace.
fn dot_field(color: Hsla) -> impl IntoElement {
    // Fade each dot directly. Rasterizing a tiled SVG through a gradient mask
    // on the UI thread stalls the first paint at each new size.
    div()
        .id("empty-state-dots")
        .test_support()
        .absolute()
        .size_full()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let center = bounds.center();
                    let scale = bounds.size.width / 380.;
                    let radius = scale * 1.05;
                    for row in -5..=5 {
                        let y = (row * 14) as f32;
                        for column in -12..=12 {
                            let x = (column * 15) as f32;
                            let distance = (x / 190.).hypot(y / 81.);
                            if distance >= 1. {
                                continue;
                            }
                            let alpha = 0.72 * ((1. - distance) * 2.).min(1.);
                            let position = center + point(scale * x, scale * y);
                            let dot = Bounds::centered_at(position, size(radius * 2., radius * 2.));
                            window.paint_quad(fill(dot, color.opacity(alpha)).corner_radii(radius));
                        }
                    }
                },
            )
            .size_full(),
        )
}

fn side_tile(
    path: SharedString,
    x: f32,
    y: f32,
    degrees: f32,
    drift: f32,
    period: Duration,
) -> Div {
    // Keep the icon and tile together. Reduced motion preserves their original pose.
    let tilt = Transformation::rotate(radians(degrees.to_radians()));
    let float = TimedTransformation::new(period)
        .from(tilt)
        .to(tilt.with_translation(point(px(0.), px(drift))))
        .with_translation_easing(Easing::EaseInOut)
        .alternate()
        .with_max_fps(24.);
    let colors = ShellColors::current();
    div()
        .absolute()
        .left(relative((x - 29.) / 380.))
        .top(relative((y - 29.) / 162.))
        .w(relative(58. / 380.))
        .h(relative(58. / 162.))
        .flex()
        .items_center()
        .justify_center()
        .child(
            svg()
                .data(include_bytes!("../assets/empty-tile.svg"))
                .size_full()
                .text_color(colors.selected)
                .with_timed_transformation(float),
        )
        .child(
            svg()
                .absolute()
                .path(path)
                .size(relative(27. / 58.))
                .text_color(colors.muted)
                .with_timed_transformation(float),
        )
}

pub(in crate::ui) fn empty_state_emblem(icon: impl Into<Icon>, width: f32) -> Div {
    build_emblem(
        icon.into(),
        None,
        true,
        true,
        width,
        EmptyStateTone::Primary.palette(),
    )
}

fn build_emblem(
    icon: Icon,
    sides: Option<[SharedString; 2]>,
    page: bool,
    dots: bool,
    width: f32,
    palette: TonePalette,
) -> Div {
    let roles = miaominal_settings::current_theme().material.roles;
    let mut art = div()
        .relative()
        .w(space(width))
        .max_w_full()
        .aspect_ratio(if page { 380. / 162. } else { 1. })
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center();

    if dots {
        art = art.child(dot_field(rgb(roles.outline_variant).into()));
    }
    if page && let Some([left, right]) = sides {
        art = art
            .child(side_tile(
                left,
                73.,
                104.,
                -10.,
                -6.,
                Duration::from_secs(8),
            ))
            .child(side_tile(
                right,
                307.,
                58.,
                10.,
                6.,
                Duration::from_secs(10),
            ));
    }

    let spin = TimedTransformation::rotation(Duration::from_secs(48), Transformation::default())
        .with_max_fps(24.);
    let centered = |side: f32| {
        if page {
            (relative(side / 380.), relative(side / 162.))
        } else {
            (relative(side / 124.), relative(side / 124.))
        }
    };
    let (flower_w, flower_h) = centered(116.);
    let (icon_w, icon_h) = centered(if page { 45. } else { 50. });
    art.child(
        svg()
            .absolute()
            .w(flower_w)
            .h(flower_h)
            .data(include_bytes!("../assets/empty-flower.svg"))
            .text_color(palette.flower)
            .with_timed_transformation(spin)
            .id("empty-state-flower")
            .test_support(),
    )
    .child(
        icon.absolute()
            .w(icon_w)
            .h(icon_h)
            .text_color(palette.glyph),
    )
}

fn split_title_and_description(copy: SharedString) -> (SharedString, Option<SharedString>) {
    let raw = copy.as_ref().trim();
    if let Some((first, rest)) = raw.split_once('\n') {
        let title = first.trim();
        let desc = rest.trim();
        if !title.is_empty() && !desc.is_empty() {
            return (
                SharedString::from(title.to_string()),
                Some(SharedString::from(desc.to_string())),
            );
        }
    }
    (copy, None)
}

/// Material 3 Filled Tonal pill button for empty-state primary/recovery actions.
pub(in crate::ui) fn empty_state_tonal_action(
    id: impl Into<ElementId>,
    icon: Option<AppIcon>,
    label: impl Into<SharedString>,
    cx: &App,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Button {
    let label = label.into();
    let colors = ShellColors::current();
    let background = colors.selected;
    let foreground = colors.on_selected;

    Button::new(id)
        .ghost()
        .h(space(38.0))
        .px(space(20.0))
        .rounded_full()
        .custom(
            ButtonCustomVariant::new(cx)
                .color(background)
                .foreground(foreground)
                .hover(background.blend(foreground.opacity(0.08)))
                .active(background.blend(foreground.opacity(0.14))),
        )
        .bg(background)
        .text_color(foreground)
        .child(
            h_flex()
                .items_center()
                .gap(space(8.0))
                .when_some(icon, |row, icon| {
                    row.child(Icon::new(icon).size(space(16.0)))
                })
                .child(
                    div()
                        .text_size(miaominal_settings::FontSize::Heading.scaled())
                        .font_weight(FontWeight::MEDIUM)
                        .child(label),
                ),
        )
        .on_click(move |_, window, cx| on_click(window, cx))
}

pub(in crate::ui) fn scrollable_empty_page(content: Div) -> Div {
    // Scrollable gives the content an automatic height and a viewport-sized
    // minimum: short content centers, while oversized content grows downward
    // instead of placing its first half above the reachable scroll range.
    div()
        .size_full()
        .min_w_0()
        .min_h_0()
        .child(content.min_h_0().px_5().overflow_y_scrollbar())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        Bounds, Context, Render, ScrollDelta, TestAppContext, Window, WindowBounds, WindowOptions,
        point, px, size,
    };
    use std::cell::Cell;
    use std::rc::Rc;

    fn compact_empty_state(icon: AppIcon, copy: impl Into<SharedString>, min_height: f32) -> Div {
        EmptyState::new(icon, copy)
            .size(EmptyStateSize::Compact)
            .min_height(min_height)
            .build()
    }

    fn empty_page(icon: AppIcon, copy: impl Into<SharedString>) -> Div {
        EmptyState::new(icon, copy)
            .side_icons(AppIcon::Key, AppIcon::Folder)
            .build_page()
    }

    struct EmptyPageHarness {
        base_font: f32,
        compact: bool,
    }

    impl Render for EmptyPageHarness {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            window.set_rem_size(px(self.base_font));
            let content = if self.compact {
                compact_empty_state(AppIcon::FolderOpen, "No favorites", 0.0)
            } else {
                empty_page(
                    AppIcon::Notebook,
                    "No snippets\nCreate a snippet to get started.",
                )
            };
            v_flex()
                .size_full()
                .child(div().h(space(88.0)).flex_shrink_0())
                .child(
                    div()
                        .id("empty-body")
                        .test_support()
                        .flex_1()
                        .min_h_0()
                        .child(content),
                )
        }
    }

    #[gpui_kit::test]
    fn empty_page_content_tracks_short_viewports_zoom_and_display_scale(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for base_font in [14.0, 18.0, 22.0] {
            for (width, body_height) in [(800.0, 600.0), (332.0, 233.0)] {
                let scale = base_font / 14.0;
                let (handle, _) = crate::ui::windowing::open_test_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Default::default(),
                            size(px(width * scale), px((88.0 + body_height) * scale)),
                        ))),
                        ..Default::default()
                    },
                    cx,
                    |_, cx| {
                        cx.new(|_| EmptyPageHarness {
                            base_font,
                            compact: false,
                        })
                    },
                );
                cx.update_window(handle, |_, window, cx| {
                    for display_scale in [1.0, 1.25, 1.5, 2.0] {
                        window.set_scale_factor(display_scale);
                        window.render_frame(cx);
                        let body = window.find("empty-body").bounds();
                        let content = window.find("empty-state-content").bounds();
                        let tolerance = 1.0 / display_scale;
                        let dots = window.find("empty-state-dots").bounds();
                        let flower = window.find("empty-state-flower").bounds();
                        assert!(dots.left() >= content.left() && dots.right() <= content.right());
                        assert!(
                            (flower.size.width - flower.size.height).as_f32().abs()
                                <= 2. * tolerance
                        );
                        assert!(flower.size.width > px(70. * scale));
                        assert!((flower.center().x - dots.center().x).as_f32().abs() <= tolerance);
                        assert!((flower.center().y - dots.center().y).as_f32().abs() <= tolerance);
                        assert!(f32::from(content.center().x - body.center().x).abs() <= tolerance);
                        if content.size.height + window.rem_size() * 2.0 <= body.size.height {
                            assert!(
                                f32::from(content.center().y - body.center().y).abs() <= tolerance
                            );
                            assert!(content.top() >= body.top());
                            assert!(content.bottom() <= body.bottom());
                        } else {
                            // Larger copy can wrap past the short viewport.
                            // It must stay top-reachable and scroll to its end.
                            assert!(content.top() >= body.top());
                            window.scroll(
                                "empty-body",
                                ScrollDelta::Pixels(point(px(0.0), px(-1000.0))),
                                cx,
                            );
                            assert!(
                                window.find("empty-state-content").bounds().bottom()
                                    <= body.bottom()
                            );
                            window.scroll(
                                "empty-body",
                                ScrollDelta::Pixels(point(px(0.0), px(1000.0))),
                                cx,
                            );
                            assert!(
                                (window.find("empty-state-content").bounds().top() - content.top())
                                    .as_f32()
                                    .abs()
                                    <= tolerance
                            );
                        }
                        assert!(content.left() >= body.left());
                        assert!(content.right() <= body.right());
                    }
                })
                .unwrap();
            }
        }
    }

    #[gpui_kit::test]
    fn oversized_empty_page_keeps_its_first_and_last_content_reachable(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (handle, _) = crate::ui::windowing::open_test_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(332.0), px(260.0)),
                ))),
                ..Default::default()
            },
            cx,
            |_, cx| {
                cx.new(|_| EmptyPageHarness {
                    base_font: 22.0,
                    compact: false,
                })
            },
        );
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let body = window.find("empty-body").bounds();
            let before = window.find("empty-state-content").bounds();
            assert!(before.size.height > body.size.height);
            assert!(before.top() >= body.top());
            window.scroll(
                "empty-body",
                ScrollDelta::Pixels(point(px(0.0), px(-1000.0))),
                cx,
            );
            let after = window.find("empty-state-content").bounds();
            assert!(after.top() < before.top());
            assert!(after.bottom() <= body.bottom());
            window.scroll(
                "empty-body",
                ScrollDelta::Pixels(point(px(0.0), px(1000.0))),
                cx,
            );
            let restored = window.find("empty-state-content").bounds();
            assert!((restored.top() - before.top()).as_f32().abs() <= 1.0);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn compact_and_page_empty_states_keep_their_local_center(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for compact in [true, false] {
            let (handle, _) = crate::ui::windowing::open_test_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(332.0), px(if compact { 208.0 } else { 420.0 })),
                    ))),
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    cx.new(|_| EmptyPageHarness {
                        base_font: 14.0,
                        compact,
                    })
                },
            );
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                let body = window.find("empty-body").bounds();
                let content = window.find("empty-state-content").bounds();
                assert!(f32::from(content.center().x - body.center().x).abs() <= 1.0);
                assert!(f32::from(content.center().y - body.center().y).abs() <= 1.0);
                assert!(content.top() >= body.top());
                assert!(content.bottom() <= body.bottom());
                assert_eq!(window.try_find("empty-state-dots").is_none(), compact);
                assert!(window.find("empty-state-flower").visible());
            })
            .unwrap();
        }
    }

    struct ExpressiveActionHarness {
        clicks: Rc<Cell<usize>>,
    }

    impl Render for ExpressiveActionHarness {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let clicks = self.clicks.clone();
            div().id("expressive-body").size_full().child(
                EmptyState::new(AppIcon::Filter, "No matching hosts")
                    .description("Clear the group filter to see all saved hosts.")
                    .action(empty_state_tonal_action(
                        "empty-state-reset-action",
                        Some(AppIcon::Rotate),
                        "Reset filter",
                        cx,
                        move |_, _| {
                            clicks.set(clicks.get() + 1);
                        },
                    ))
                    .build_page(),
            )
        }
    }

    #[gpui_kit::test]
    fn expressive_empty_state_renders_and_dispatches_tonal_action(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let clicks = Rc::new(Cell::new(0));
        let clicks_for_view = clicks.clone();
        let (handle, _) = crate::ui::windowing::open_test_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(480.0), px(360.0)),
                ))),
                ..Default::default()
            },
            cx,
            |_, cx| {
                cx.new(|_| ExpressiveActionHarness {
                    clicks: clicks_for_view,
                })
            },
        );
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("empty-state-content").visible());
            assert!(window.find("empty-state-reset-action").visible());
            window.click("empty-state-reset-action", cx);
        })
        .unwrap();
        assert_eq!(clicks.get(), 1);
    }
}
