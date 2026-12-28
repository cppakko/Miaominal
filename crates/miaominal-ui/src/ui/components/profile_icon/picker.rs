use super::{
    COLORS, ProfileEmblem, SHAPES,
    glyphs::{self, CATEGORIES, Glyph},
    palette, shape,
};
use crate::ui::{
    assets::AppIcon,
    components::{
        SearchInputStyle,
        animation::{CONTAINER_TRANSITION_DURATION, VisibilityMotion},
        button::{Button, ButtonCustomVariant},
        editor_drawer as drawer,
        forms::set_input_value,
        search_filter_input,
        shell_tokens::space,
    },
    i18n,
};
use gpui_kit::{
    App, Div, ElementId, Entity, ScrollHandle, SharedString, Window,
    base::MotionReveal,
    component::{Disableable as _, Icon, IconName, h_flex, input::InputState, v_flex},
    div,
    prelude::*,
    rgb,
};
use miaominal_core::profile::ProfileIcon;
use std::{cell::RefMut, time::Instant};

const COLUMNS: usize = 7;
const PAGE: usize = COLUMNS * 2;

#[derive(Clone, Default)]
pub(in crate::ui) struct IconDraft {
    pub(in crate::ui) custom: Option<ProfileIcon>,
    // Keep the last custom combination when comparing it with automatic mode.
    previous: Option<ProfileIcon>,
    pub(in crate::ui) favorite: Option<bool>,
    expanded: bool,
    category: usize,
    page: usize,
}

impl IconDraft {
    pub(in crate::ui) fn new(custom: Option<ProfileIcon>) -> Self {
        Self {
            custom,
            ..Default::default()
        }
    }
}

pub(in crate::ui) trait IconEditor: 'static {
    fn icon_draft_mut(&self) -> RefMut<'_, IconDraft>;
}

pub(in crate::ui) fn subscribe_search<T: IconEditor>(
    input: &Entity<InputState>,
    cx: &mut gpui_kit::Context<T>,
) -> gpui_kit::Subscription {
    cx.subscribe(
        input,
        |owner, _, event: &gpui_kit::component::input::InputEvent, cx| {
            if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                owner.icon_draft_mut().page = 0;
                cx.notify();
            }
        },
    )
}

pub(in crate::ui) struct IconPicker<'a> {
    pub draft: &'a IconDraft,
    pub search: &'a Entity<InputState>,
    pub scroll: &'a ScrollHandle,
    pub mark: ProfileEmblem,
    pub original_favorite: bool,
    pub edit_label: &'static str,
    pub motion_id: ElementId,
}

fn change(controller: &Entity<impl IconEditor>, cx: &mut App, edit: impl FnOnce(&mut IconDraft)) {
    controller.update(cx, |owner, cx| {
        edit(&mut owner.icon_draft_mut());
        cx.notify();
    });
}

fn locate(draft: &mut IconDraft, id: &str) {
    for (category, items) in CATEGORIES.iter().enumerate() {
        if let Some(index) = items.iter().position(|g| g.id == id) {
            draft.category = category;
            draft.page = index / PAGE;
            return;
        }
    }
}

impl IconPicker<'_> {
    pub(in crate::ui) fn trigger(&self, controller: &Entity<impl IconEditor>) -> Button {
        let mark = self.mark;
        let expanded = self.draft.expanded;
        let input = self.search.clone();
        let scroll = self.scroll.clone();
        let owner = controller.clone();
        let roles = miaominal_settings::current_theme().material.roles;
        let label = i18n::string(self.edit_label);
        Button::new("host-editor-icon")
            .ghost()
            .p_0()
            .rounded_full()
            .size(space(44.))
            .flex_shrink_0()
            .accessibility_label(label.clone())
            .tooltip(label)
            .toggled(expanded)
            .child(
                div()
                    .relative()
                    .size(space(44.))
                    .child(mark.render(44.))
                    .child(
                        h_flex()
                            .absolute()
                            .right(space(-1.))
                            .bottom_0()
                            .size(space(18.))
                            .rounded_full()
                            .justify_center()
                            .bg(rgb(roles.primary))
                            .child(
                                Icon::new(AppIcon::Edit)
                                    .size(space(10.))
                                    .text_color(rgb(roles.on_primary)),
                            ),
                    ),
            )
            .on_click(move |_, window, cx| {
                if !expanded {
                    scroll.set_offset(Default::default());
                    if !input.read(cx).value().is_empty() {
                        set_input_value(&input, "", window, cx);
                    }
                }
                change(&owner, cx, |draft| {
                    draft.expanded = !expanded;
                    if !expanded {
                        locate(draft, mark.glyph.id);
                    }
                });
            })
    }
}

fn heading(key: &str, value: String) -> Div {
    h_flex()
        .w_full()
        .justify_between()
        .gap(space(8.))
        .text_size(space(13.))
        .child(div().flex_shrink_0().child(i18n::string(key)))
        .child(drawer::subtitle(value).text_right())
}

fn choice(id: String, label: String, selected: bool, cx: &App) -> Button {
    let r = miaominal_settings::current_theme().material.roles;
    let bg = rgb(if selected {
        r.primary_container
    } else {
        r.surface_container_low
    })
    .into();
    let fg = rgb(if selected {
        r.on_primary_container
    } else {
        r.on_surface_variant
    })
    .into();
    Button::new(SharedString::from(id))
        .ghost()
        .flex_1()
        .min_w_0()
        .h(space(36.))
        .p_0()
        .rounded(miaominal_settings::scaled_font_size(10.))
        .bg(bg)
        .text_color(fg)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(bg)
                .foreground(fg)
                .hover(rgb(r.secondary_container).into())
                .hover_foreground(rgb(r.on_secondary_container).into())
                .active(rgb(r.primary_container).into()),
        )
        .aria_selected(selected)
        .accessibility_label(label.clone())
        .tooltip(label)
}

fn option(
    controller: &Entity<impl IconEditor>,
    mark: ProfileEmblem,
    id: String,
    label: String,
    selected: bool,
    cx: &App,
    update: impl Fn(&mut ProfileIcon) + 'static,
) -> Button {
    let owner = controller.clone();
    choice(id, label, selected, cx).on_click(move |_, _, cx| {
        change(&owner, cx, |draft| {
            let mut value = mark.choice();
            update(&mut value);
            draft.custom = Some(value);
        })
    })
}

fn mode(controller: &Entity<impl IconEditor>, mark: ProfileEmblem, custom: bool, cx: &App) -> Div {
    let r = miaominal_settings::current_theme().material.roles;
    let mut row = h_flex()
        .w(space(124.))
        .max_w(gpui_kit::px(152.))
        .rounded_full()
        .p(space(3.))
        .gap(space(2.))
        .bg(rgb(r.surface_container_high));
    for (value, key) in [(false, "hosts.icon.auto"), (true, "hosts.icon.custom")] {
        let owner = controller.clone();
        let label = i18n::string(key);
        row = row.child(
            choice(
                format!("host-icon-mode-{value}"),
                label.clone(),
                custom == value,
                cx,
            )
            .h(space(28.))
            .rounded_full()
            .child(div().text_size(space(12.)).child(label))
            .on_click(move |_, _, cx| {
                if value == custom {
                    return;
                }
                change(&owner, cx, |draft| {
                    if value {
                        draft.custom = Some(draft.previous.take().unwrap_or_else(|| mark.choice()));
                    } else {
                        draft.previous = draft.custom.take();
                    }
                });
            }),
        );
    }
    row
}

impl IconPicker<'_> {
    pub(in crate::ui) fn panel(
        &self,
        controller: &Entity<impl IconEditor>,
        window: &mut Window,
        cx: &App,
    ) -> Option<MotionReveal> {
        let expanded = self.draft.expanded;
        let progress = window.with_global_id(self.motion_id.clone(), |id, window| {
            window.with_element_state(id, |state: Option<VisibilityMotion>, window| {
                let mut motion = state.unwrap_or_default();
                let progress = motion.sample(
                    expanded,
                    CONTAINER_TRANSITION_DURATION,
                    Instant::now(),
                    cx.reduce_motion(),
                );
                if motion.is_animating() {
                    window.request_animation_frame();
                }
                (progress, motion)
            })
        });
        // Measure on the first opening frame and collapse the gap along with the panel.
        (expanded || progress > 0.).then(|| {
            MotionReveal::new(
                "host-icon-reveal",
                progress,
                div()
                    .w_full()
                    .pb(space(12.))
                    .opacity(progress)
                    .child(self.panel_content(controller, cx))
                    .into_any_element(),
            )
        })
    }

    fn panel_content(&self, controller: &Entity<impl IconEditor>, cx: &App) -> Div {
        let mark = self.mark;
        let original_favorite = self.original_favorite;
        let r = miaominal_settings::current_theme().material.roles;
        let close = controller.clone();
        let fav = controller.clone();
        let fav_label = i18n::string(if mark.favorite {
            "hosts.menu.remove_from_favorites"
        } else {
            "hosts.menu.add_to_favorites"
        });
        let top = h_flex()
            .w_full()
            .gap(space(6.))
            .child(
                Button::new("host-icon-collapse")
                    .ghost()
                    .p_0()
                    .rounded(miaominal_settings::scaled_font_size(8.))
                    .h(space(32.))
                    .accessibility_label(i18n::string("hosts.icon.title"))
                    .child(
                        h_flex()
                            .gap(space(5.))
                            .text_size(space(14.))
                            .child(i18n::string("hosts.icon.title"))
                            .child(Icon::new(AppIcon::ChevronUp).size(space(15.))),
                    )
                    .on_click(move |_, _, cx| change(&close, cx, |d| d.expanded = false)),
            )
            .child(div().flex_1())
            .child(
                Button::new("host-icon-favorite")
                    .ghost()
                    .p_0()
                    .size(space(32.))
                    .rounded_full()
                    .toggled(mark.favorite)
                    .tooltip(fav_label.clone())
                    .accessibility_label(fav_label)
                    .child(Icon::new(IconName::Star).size(space(18.)).text_color(rgb(
                        if mark.favorite {
                            r.primary
                        } else {
                            r.on_surface_variant
                        },
                    )))
                    .on_click(move |_, _, cx| {
                        change(&fav, cx, |d| {
                            let favorite = !mark.favorite;
                            d.favorite = (favorite != original_favorite).then_some(favorite)
                        })
                    }),
            )
            .child(mode(controller, mark, self.draft.custom.is_some(), cx));

        let mut shapes = h_flex().w_full().gap(space(6.));
        for (i, (id, key)) in SHAPES.into_iter().enumerate() {
            shapes = shapes.child(
                option(
                    controller,
                    mark,
                    format!("host-shape-{id}"),
                    i18n::string(key),
                    mark.shape == i,
                    cx,
                    move |v| v.shape = id.into(),
                )
                .h(space(42.))
                .child(shape(i, mark.favorite).size(space(26.))),
            );
        }
        let mut colors = h_flex().w_full().gap(space(2.));
        for (i, (id, key)) in COLORS.into_iter().enumerate() {
            let p = palette(i);
            let selected = mark.color == i;
            let dot = h_flex()
                .size(space(25.))
                .rounded_full()
                .justify_center()
                .bg(rgb(p.accent))
                .when(selected, |dot| {
                    dot.child(
                        Icon::new(AppIcon::Check)
                            .size(space(16.))
                            .text_color(rgb(p.on_accent)),
                    )
                });
            let label = i18n::string(key);
            let owner = controller.clone();
            colors = colors.child(
                Button::new(SharedString::from(format!("host-color-{id}")))
                    .ghost()
                    .p_0()
                    .min_w_0()
                    .flex_1()
                    .h(space(34.))
                    .rounded_full()
                    .aria_selected(selected)
                    .accessibility_label(label.clone())
                    .tooltip(label)
                    .child(dot)
                    .on_click(move |_, _, cx| {
                        change(&owner, cx, |d| {
                            let mut value = mark.choice();
                            value.color = id.into();
                            d.custom = Some(value);
                        })
                    }),
            );
        }
        v_flex()
            .w_full()
            .gap(space(10.))
            .p(space(12.))
            .rounded(space(16.))
            .bg(rgb(r.surface_container_lowest))
            .child(top)
            .child(heading(
                "hosts.icon.shape",
                i18n::string(SHAPES[mark.shape].1),
            ))
            .child(shapes)
            .child(heading(
                "hosts.icon.color",
                i18n::string(COLORS[mark.color].1),
            ))
            .child(colors)
            .child(heading("hosts.icon.glyph", mark.glyph.label()))
            .child(self.glyph_picker(controller, cx))
    }

    fn glyph_picker(&self, controller: &Entity<impl IconEditor>, cx: &App) -> Div {
        let mark = self.mark;
        let query = self.search.read(cx).value();
        let filter = query.trim().to_ascii_lowercase();
        let clear = (!query.is_empty()).then(|| {
            let state = self.search.clone();
            drawer::icon_action(
                "host-icon-clear",
                AppIcon::Close,
                i18n::string("hosts.icon.clear"),
            )
            .on_click(move |_, window, cx| set_input_value(&state, "", window, cx))
            .into_any_element()
        });
        let search = search_filter_input(self.search, SearchInputStyle::Compact, clear);
        let category = self.draft.category;
        let matches: Vec<&Glyph> = if filter.is_empty() {
            CATEGORIES[category].iter().collect()
        } else {
            glyphs::all().filter(|g| g.matches(&filter)).collect()
        };
        if matches.is_empty() {
            return v_flex().w_full().gap(space(6.)).child(search).child(
                drawer::subtitle(i18n::string("hosts.icon.no_matches"))
                    .text_center()
                    .py(space(14.)),
            );
        }
        let pages = matches.len().div_ceil(PAGE);
        let page = self.draft.page.min(pages.saturating_sub(1));
        let mut controls = h_flex().w_full().gap(space(4.));
        if filter.is_empty() {
            for (i, key) in [
                "hosts.icon.general",
                "hosts.icon.systems",
                "hosts.icon.software",
            ]
            .into_iter()
            .enumerate()
            {
                let owner = controller.clone();
                let label = i18n::string(key);
                controls = controls.child(
                    choice(
                        format!("host-icon-category-{i}"),
                        label.clone(),
                        i == category,
                        cx,
                    )
                    .h(space(30.))
                    .child(div().text_size(space(12.)).child(label))
                    .on_click(move |_, _, cx| {
                        change(&owner, cx, |d| {
                            d.category = i;
                            d.page = 0;
                        })
                    }),
                );
            }
        } else {
            controls = controls.child(
                drawer::subtitle(i18n::string_args(
                    "hosts.icon.results",
                    &[("count", &matches.len().to_string())],
                ))
                .flex_1(),
            );
        }
        if pages > 1 {
            let prev = controller.clone();
            let next = controller.clone();
            controls = controls
                .child(
                    drawer::icon_action(
                        "host-icons-prev",
                        AppIcon::ChevronLeft,
                        i18n::string("hosts.icon.prev"),
                    )
                    .disabled(page == 0)
                    .on_click(move |_, _, cx| {
                        change(&prev, cx, |d| d.page = page.saturating_sub(1))
                    }),
                )
                .child(drawer::subtitle(format!("{} / {}", page + 1, pages)))
                .child(
                    drawer::icon_action(
                        "host-icons-next",
                        AppIcon::Next,
                        i18n::string("hosts.icon.next"),
                    )
                    .disabled(page + 1 >= pages)
                    .on_click(move |_, _, cx| {
                        change(&next, cx, |d| d.page = (page + 1).min(pages - 1))
                    }),
                );
        }
        let mut body = v_flex()
            .w_full()
            .gap(space(6.))
            .child(search)
            .child(controls);
        let start = page * PAGE;
        let end = (start + PAGE).min(matches.len());
        for chunk in matches[start..end].chunks(COLUMNS) {
            let mut row = h_flex().w_full().gap(space(5.));
            for g in chunk {
                let id = g.id;
                row = row.child(
                    option(
                        controller,
                        mark,
                        format!("host-glyph-{id}"),
                        g.label(),
                        mark.glyph.id == id,
                        cx,
                        move |v| v.glyph = id.into(),
                    )
                    .child((g.icon)().size(space(20.))),
                );
            }
            for _ in chunk.len()..COLUMNS {
                row = row.child(div().flex_1());
            }
            body = body.child(row);
        }
        body
    }
}
