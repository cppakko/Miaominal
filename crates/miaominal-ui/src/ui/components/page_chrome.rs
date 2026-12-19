use super::icon_tile::{IconTileTone, icon_tile};
use super::view_mode_motion::view_mode_progress;
use crate::ui::assets::AppIcon;
use crate::ui::components::button::{Button, ButtonCustomVariant};
use crate::ui::components::shell_tokens::{ShellColors, ShellMetrics, space};
use crate::ui::contracts::navigation::ProfileViewMode;
use crate::ui::i18n;
use gpui_kit::component::{Icon, Sizable as _, h_flex};
use gpui_kit::{
    App, Div, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseUpEvent,
    ParentElement, RenderOnce, Role, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled, TestSupportExt as _, Window, WindowControlArea, div, prelude::FluentBuilder as _, px,
    rgb,
};
use std::rc::Rc;

pub(in crate::ui) fn topbar_drag_surface() -> Stateful<Div> {
    div()
        .id("topbar-window-drag")
        // The complete empty titlebar surface, including padding and tab gaps,
        // is native chrome. Interactive children occlude this hitbox.
        .window_control_area(WindowControlArea::Drag)
        // Windows forwards non-client presses through GPUI before DefWindowProc.
        // Stopping them here prevents the native move/zoom loop; start_window_move
        // is a no-op on Windows. Let the OS handle its caption events instead.
        .when(!cfg!(target_os = "windows"), |element| {
            element
                .on_mouse_down(MouseButton::Left, |event: &MouseDownEvent, window, cx| {
                    if event.click_count == 1 {
                        window.start_window_move();
                    }
                    cx.stop_propagation();
                })
                .on_mouse_up(MouseButton::Left, |event: &MouseUpEvent, window, cx| {
                    if event.click_count == 2 {
                        if cfg!(target_os = "macos") {
                            window.titlebar_double_click();
                        } else {
                            window.zoom_window();
                        }
                    }
                    cx.stop_propagation();
                })
        })
}

pub(crate) fn page_section_title(title: impl Into<SharedString>) -> impl IntoElement {
    let roles = miaominal_settings::current_theme().material.roles;

    div()
        .text_size(miaominal_settings::FontSize::SectionTitle.scaled())
        .text_color(rgb(roles.on_surface))
        .child(title.into())
}

pub(in crate::ui) fn view_mode_switcher(
    id: &'static str,
    selected_mode: ProfileViewMode,
    on_change: impl Fn(ProfileViewMode, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    ViewModeSwitcher {
        id,
        selected_mode,
        on_change: Rc::new(on_change),
    }
}

type ViewModeChange = Rc<dyn Fn(ProfileViewMode, &mut Window, &mut App)>;

#[derive(IntoElement)]
struct ViewModeSwitcher {
    id: &'static str,
    selected_mode: ProfileViewMode,
    on_change: ViewModeChange,
}

impl RenderOnce for ViewModeSwitcher {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            selected_mode,
            on_change,
        } = self;
        let progress = view_mode_progress(id, selected_mode, window, cx);
        let colors = ShellColors::current();
        // GPUI snaps authored lengths before layout. Match the buttons' separate
        // inset, width and gap snapping so the animated indicator stays aligned
        // when the interface font or display scale produces fractional metrics.
        let device_scale = window.scale_factor();
        let snap = |value| {
            let pixels = f32::from(space(value).to_pixels(window.rem_size()));
            (pixels * device_scale - 0.5).ceil() / device_scale
        };
        let inset = ShellMetrics::VIEW_MODE_INSET;
        let indicator_left =
            snap(inset) + progress * (snap(ShellMetrics::VIEW_MODE_ITEM_WIDTH) + snap(inset));
        h_flex()
            .id(id)
            .role(Role::Group)
            .aria_label(i18n::string("view_mode.label"))
            .test_support()
            .relative()
            .flex_shrink_0()
            .gap(space(inset))
            .p(space(inset))
            .rounded_full()
            .bg(colors.card)
            .child(
                div()
                    .id(SharedString::from(format!("{id}-indicator")))
                    .test_support()
                    .absolute()
                    .top(space(inset))
                    .left(px(indicator_left))
                    .w(space(ShellMetrics::VIEW_MODE_ITEM_WIDTH))
                    .h(space(ShellMetrics::VIEW_MODE_ITEM_HEIGHT))
                    .rounded_full()
                    .bg(colors.selected),
            )
            .children(
                [
                    (ProfileViewMode::Grid, AppIcon::Grid, "grid"),
                    (ProfileViewMode::List, AppIcon::List, "list"),
                ]
                .into_iter()
                .map(|(mode, icon, suffix)| {
                    let selected = selected_mode == mode;
                    let emphasis = if mode == ProfileViewMode::List {
                        progress
                    } else {
                        1.0 - progress
                    };
                    let foreground = colors.muted.blend(colors.on_selected.opacity(emphasis));
                    let label = i18n::string(if mode == ProfileViewMode::Grid {
                        "view_mode.grid"
                    } else {
                        "view_mode.list"
                    });
                    let on_change = on_change.clone();
                    Button::new(SharedString::from(format!("{id}-{suffix}")))
                        .ghost()
                        .toggled(selected)
                        .accessibility_label(label.clone())
                        .tooltip(label)
                        .w(space(ShellMetrics::VIEW_MODE_ITEM_WIDTH))
                        .h(space(ShellMetrics::VIEW_MODE_ITEM_HEIGHT))
                        .rounded_full()
                        .custom(
                            ButtonCustomVariant::new(cx)
                                .color(gpui_kit::transparent_black())
                                .foreground(foreground)
                                .hover(foreground.opacity(0.08))
                                .active(foreground.opacity(0.12)),
                        )
                        .child(Icon::new(icon).size(space(ShellMetrics::VIEW_MODE_ICON_SIZE)))
                        .on_click(move |_, window, cx| {
                            if mode != selected_mode {
                                on_change(mode, window, cx);
                            }
                        })
                }),
            )
    }
}

pub(crate) fn page_primary_icon_tile(icon: AppIcon, size: f32, corner_radius: f32) -> Div {
    icon_tile(
        Icon::new(icon).small(),
        size,
        corner_radius,
        IconTileTone::Primary,
    )
}
