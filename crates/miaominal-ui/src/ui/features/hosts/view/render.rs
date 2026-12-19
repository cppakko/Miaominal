use super::components::host_card;
use crate::ui::assets::AppIcon;
use crate::ui::components::button::Button;
use crate::ui::components::empty_state::{EmptyState, EmptyStateSize, empty_state_tonal_action};
use crate::ui::components::shell_tokens::{ShellColors, ShellMetrics, ShellTypography, space};
use crate::ui::components::{CatalogLayout, lazy_card_collection, view_mode_switcher};
use crate::ui::contracts::navigation::ProfileViewMode;
use crate::ui::features::hosts::HostsController;
use crate::ui::i18n;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Icon, Selectable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, SharedString, TestSupportExt as _, Window, div};
use miaominal_core::profile::SessionProfile;
use std::{collections::BTreeMap, rc::Rc};

type HostPageAction = Rc<dyn Fn(String, &mut Window, &mut App)>;

#[derive(Clone)]
struct HostPageActions {
    connect: HostPageAction,
    edit: HostPageAction,
    open_sftp: HostPageAction,
    add_port_forwarding: HostPageAction,
}

impl HostPageActions {
    fn new(
        connect: impl Fn(String, &mut Window, &mut App) + 'static,
        edit: impl Fn(String, &mut Window, &mut App) + 'static,
        open_sftp: impl Fn(String, &mut Window, &mut App) + 'static,
        add_port_forwarding: impl Fn(String, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            connect: Rc::new(connect),
            edit: Rc::new(edit),
            open_sftp: Rc::new(open_sftp),
            add_port_forwarding: Rc::new(add_port_forwarding),
        }
    }

    fn connect(&self, index: String, window: &mut Window, cx: &mut App) {
        (self.connect)(index, window, cx);
    }

    fn edit(&self, index: String, window: &mut Window, cx: &mut App) {
        (self.edit)(index, window, cx);
    }

    fn open_sftp(&self, index: String, window: &mut Window, cx: &mut App) {
        (self.open_sftp)(index, window, cx);
    }

    fn add_port_forwarding(&self, index: String, window: &mut Window, cx: &mut App) {
        (self.add_port_forwarding)(index, window, cx);
    }
}

fn build_host_context_menu(
    menu: PopupMenu,
    controller: Entity<HostsController>,
    actions: HostPageActions,
    profile_id: String,
    is_favorite: bool,
    is_ssh: bool,
) -> PopupMenu {
    let favorite_controller = controller.clone();
    let duplicate_controller = controller.clone();
    let rdp_controller = controller.clone();
    let rdp_id = profile_id.clone();
    let delete_controller = controller;
    let favorite_id = profile_id.clone();
    let duplicate_id = profile_id.clone();
    let sftp_id = profile_id.clone();
    let forward_id = profile_id.clone();

    let fav_label = if is_favorite {
        i18n::string("hosts.menu.remove_from_favorites")
    } else {
        i18n::string("hosts.menu.add_to_favorites")
    };

    let connect = actions.clone();
    let edit = actions.clone();
    let connect_id = profile_id.clone();
    let edit_id = profile_id.clone();
    let menu = menu
        .item(
            PopupMenuItem::new(i18n::string("hosts.home.connect"))
                .on_click(move |_, window, cx| connect.connect(connect_id.clone(), window, cx)),
        )
        .item(
            PopupMenuItem::new(i18n::string("hosts.home.edit"))
                .on_click(move |_, window, cx| edit.edit(edit_id.clone(), window, cx)),
        );
    let menu = menu.item(PopupMenuItem::new(fav_label).on_click(move |_, _, cx| {
        favorite_controller.update(cx, |controller, cx| {
            if let Some(index) = controller.profile_index(&favorite_id) {
                controller.toggle_profile_favorite(index, cx);
            }
        });
    }));
    // SFTP, Remote desktop, and port forwarding are SSH-only capabilities; local and Telnet hosts do not expose them.
    let menu = if is_ssh {
        let sftp_actions = actions.clone();
        menu.item(
            PopupMenuItem::new(i18n::string("hosts.menu.open_sftp")).on_click(
                move |_, window, cx| {
                    sftp_actions.open_sftp(sftp_id.clone(), window, cx);
                },
            ),
        )
        .item(
            PopupMenuItem::new(i18n::string("rdp.open_menu")).on_click(move |_, _, cx| {
                rdp_controller.update(cx, |_, cx| {
                    cx.emit(crate::ui::contracts::AppCommand::OpenTab(
                        crate::ui::contracts::TabOpenRequest::Rdp {
                            profile_id: rdp_id.clone(),
                        },
                    ));
                });
            }),
        )
        .item(
            PopupMenuItem::new(i18n::string("hosts.menu.add_port_forwarding")).on_click(
                move |_, window, cx| {
                    actions.add_port_forwarding(forward_id.clone(), window, cx);
                },
            ),
        )
    } else {
        menu
    };

    menu.item(PopupMenuItem::separator())
        .item(
            PopupMenuItem::new(i18n::string("hosts.menu.duplicate_profile")).on_click(
                move |_, _, cx| {
                    duplicate_controller.update(cx, |controller, cx| {
                        if let Some(index) = controller.profile_index(&duplicate_id) {
                            controller.duplicate_profile_at_index(index, cx);
                        }
                    });
                },
            ),
        )
        .item(
            PopupMenuItem::new(i18n::string("hosts.menu.delete_profile")).on_click(
                move |_, _, cx| {
                    delete_controller.update(cx, |controller, cx| {
                        if let Some(index) = controller.profile_index(&profile_id) {
                            controller.request_profile_delete_at_index(index, cx);
                        }
                    });
                },
            ),
        )
}

fn quick_columns(width: f32) -> u16 {
    if width > 920.0 {
        4
    } else if width > 520.0 {
        2
    } else {
        1
    }
}

fn profile_item(
    controller: Entity<HostsController>,
    actions: HostPageActions,
    profile: &SessionProfile,
    list: bool,
    editing: bool,
    prefix: &'static str,
    cx: &App,
) -> gpui_kit::AnyElement {
    let id = SharedString::from(format!("{prefix}-{}", profile.id));
    let menu_id = profile.id.clone();
    let more_id = menu_id.clone();
    let connect_id = menu_id.clone();
    let is_favorite = profile.is_favorite;
    let is_ssh = profile.is_ssh();
    let right_controller = controller.clone();
    let right_actions = actions.clone();
    let more_actions = actions.clone();
    let more = Button::new(SharedString::from(format!("{id}:more")))
        .ghost()
        .child(Icon::new(AppIcon::MoreHorizontal).size(space(20.0)))
        .text_color(ShellColors::current().muted)
        .accessibility_label(i18n::string_args(
            "hosts.home.more",
            &[("name", &profile.name)],
        ))
        .size(space(40.0))
        .rounded_full()
        // Right-click opens the card context menu; it must not focus this button,
        // or the menu restores that focus on dismiss and draws a focus ring.
        // Capture phase, so the press also never paints the pressed fill.
        .capture_any_mouse_down(|event, window, _| {
            if event.button == gpui_kit::MouseButton::Right {
                window.prevent_default()
            }
        })
        .dropdown_menu(move |menu, _, _| {
            build_host_context_menu(
                menu,
                controller.clone(),
                more_actions.clone(),
                more_id.clone(),
                is_favorite,
                is_ssh,
            )
        });
    div()
        .id(id.clone())
        .min_w_0()
        .context_menu(move |menu, _, _| {
            build_host_context_menu(
                menu,
                right_controller.clone(),
                right_actions.clone(),
                menu_id.clone(),
                is_favorite,
                is_ssh,
            )
        })
        .child(host_card(
            id,
            profile,
            list,
            editing,
            more.into_any_element(),
            cx,
            move |window, cx| actions.connect(connect_id.clone(), window, cx),
        ))
        .into_any_element()
}

impl HostsController {
    /// The host card's context menu, for a profile shown outside this page.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::ui) fn build_search_context_menu(
        &self,
        controller: Entity<Self>,
        menu: PopupMenu,
        profile_id: &str,
        on_connect: impl Fn(String, &mut Window, &mut App) + 'static,
        on_edit: impl Fn(String, &mut Window, &mut App) + 'static,
        on_open_sftp: impl Fn(String, &mut Window, &mut App) + 'static,
        on_add_port_forwarding: impl Fn(String, &mut Window, &mut App) + 'static,
    ) -> PopupMenu {
        let Some(profile) = self
            .profiles()
            .iter()
            .find(|profile| profile.id == profile_id)
            .cloned()
        else {
            return menu;
        };
        build_host_context_menu(
            menu,
            controller,
            HostPageActions::new(on_connect, on_edit, on_open_sftp, on_add_port_forwarding),
            profile.id.clone(),
            profile.is_favorite,
            profile.is_ssh(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::ui) fn render_hosts_page(
        &self,
        controller: Entity<Self>,
        on_connect: impl Fn(String, &mut Window, &mut App) + 'static,
        on_edit: impl Fn(String, &mut Window, &mut App) + 'static,
        on_open_sftp: impl Fn(String, &mut Window, &mut App) + 'static,
        on_add_port_forwarding: impl Fn(String, &mut Window, &mut App) + 'static,
        layout: CatalogLayout,
        inset: f32,
        cx: &App,
    ) -> gpui_kit::AnyElement {
        let colors = ShellColors::current();
        let actions =
            HostPageActions::new(on_connect, on_edit, on_open_sftp, on_add_port_forwarding);
        let catalog = self.catalog_view();
        let profiles = self.profiles();
        if profiles.is_empty() {
            return EmptyState::new(AppIcon::Computer, i18n::string("hosts.home.empty"))
                .description(i18n::string("hosts.home.empty_copy"))
                .build_page()
                .id("hosts-empty-region")
                .test_support()
                .into_any_element();
        }
        let editor_visibility = layout.visibility;
        let HostCollections {
            remote_count,
            groups,
            quick,
            recent_count,
            visible,
            favorites,
        } = hosts_page_collections(
            &profiles,
            catalog.hosts_group_filter.as_deref(),
            miaominal_settings::current_settings().recent_connections_count as usize,
            editor_visibility >= 1.0,
        );
        let selected = catalog
            .hosts_group_filter
            .as_deref()
            .filter(|_| remote_count > 0);
        let has_quick = !quick.is_empty();
        let is_list = catalog.hosts_view_mode == ProfileViewMode::List;
        let editing_profile_id = self.editing_profile_id();
        let render_collection = |items: Vec<usize>, quick: bool, prefix: &'static str| {
            let controller = controller.clone();
            let actions = actions.clone();
            let editing = editing_profile_id.clone();
            let items = items
                .into_iter()
                .map(|index| {
                    let id = &profiles[index].id;
                    (SharedString::from(format!("{prefix}-{id}-layout")), index)
                })
                .collect();
            lazy_card_collection(
                prefix,
                if quick {
                    ProfileViewMode::Grid
                } else {
                    catalog.hosts_view_mode
                },
                if quick {
                    layout
                        .columns_for(quick_columns)
                        .with_collapsing_prefix(recent_count)
                } else {
                    layout.columns()
                },
                ShellMetrics::CARD_GAP,
                items,
                move |index, cx| {
                    // These indices live for a single layout pass. Commands
                    // still resolve by profile ID after the frame is drawn.
                    let profiles = controller.read(cx).profiles();
                    let Some(profile) = profiles.get(index) else {
                        return div().into_any_element();
                    };
                    profile_item(
                        controller.clone(),
                        actions.clone(),
                        profile,
                        is_list && !quick,
                        editing.as_deref() == Some(profile.id.as_str()),
                        prefix,
                        cx,
                    )
                },
            )
            .into_any_element()
        };
        let filter = |name: String, label: String, count: usize, active: bool| {
            let controller = controller.clone();
            Button::new(SharedString::from(format!("host-filter:{name}")))
                .ghost()
                .selected(active)
                .h(space(37.0))
                .px(space(16.0))
                .rounded_full()
                .flex_shrink_0()
                .bg(if active {
                    colors.selected
                } else {
                    colors.navigation
                })
                .text_color(if active {
                    colors.on_selected
                } else {
                    colors.muted
                })
                .when(active, |button| {
                    button.child(Icon::new(AppIcon::Check).size(space(16.0)))
                })
                .child(
                    div()
                        .max_w(space(192.0))
                        .truncate()
                        .text_size(space(ShellTypography::BODY_SIZE))
                        .line_height(space(ShellTypography::BODY_LINE_HEIGHT))
                        .font_weight(gpui_kit::FontWeight::NORMAL)
                        .child(label),
                )
                .child(
                    div()
                        .text_size(space(ShellTypography::SUPPORTING_SIZE))
                        .line_height(space(ShellTypography::SUPPORTING_LINE_HEIGHT))
                        .child(count.to_string()),
                )
                .on_click(move |_, _, cx| {
                    controller.update(cx, |controller, cx| {
                        if name.is_empty() {
                            controller.catalog_view.borrow_mut().hosts_group_filter = None;
                            cx.notify();
                        } else {
                            controller.toggle_hosts_group_filter(name.clone(), cx);
                        }
                    })
                })
        };
        let controls = h_flex()
            .id("host-group-filters")
            .w_full()
            .max_w(space(ShellMetrics::CONTENT_MAX_WIDTH))
            .mx_auto()
            .gap(space(8.0))
            .pt(space(4.0))
            .pb(space(16.0))
            .overflow_x_scroll()
            .child(filter(
                String::new(),
                i18n::string("hosts.home.all"),
                remote_count,
                selected.is_none(),
            ))
            .children(groups.into_iter().map(|(name, count)| {
                filter(
                    name.to_owned(),
                    name.to_owned(),
                    count,
                    selected == Some(name),
                )
            }));
        let mut content = v_flex()
            .w_full()
            .max_w(space(ShellMetrics::CONTENT_MAX_WIDTH))
            .mx_auto()
            .when(visible.is_empty(), |content| {
                content
                    .h_full()
                    .min_h_0()
                    .pb(space(ShellMetrics::NAV_CONTENT_SAFE_AREA))
            })
            .when(!visible.is_empty(), |content| content.pb(space(112.0)));
        if has_quick {
            // If there are no local terminals, the heading and section margins
            // must leave with the last row instead of vanishing on the next frame.
            let keep_heading = quick.len() > recent_count;
            let fraction = if keep_heading {
                1.0
            } else {
                1.0 - editor_visibility
            };
            content = content.child(
                v_flex()
                    .flex_shrink_0()
                    .mb(space(24.0 * fraction))
                    .pb(space(4.0 * fraction))
                    .overflow_hidden()
                    .child(
                        div()
                            .h(space(
                                (ShellTypography::TITLE_LINE_HEIGHT + 16.0) * fraction,
                            ))
                            .overflow_hidden()
                            .opacity(fraction)
                            .child(section_heading(i18n::string("hosts.home.quick"))),
                    )
                    .child(render_collection(quick, true, "quick-host")),
            );
        }
        if !favorites.is_empty() {
            content = content.child(
                v_flex()
                    .mb(space(24.0))
                    .gap(space(12.0))
                    .child(section_heading(i18n::string("hosts.page.favorites")))
                    .child(render_collection(favorites, false, "favorite-host")),
            );
        }
        let view_toggle = view_mode_switcher("hosts-view-mode", catalog.hosts_view_mode, {
            let controller = controller.clone();
            move |mode, _, cx| {
                controller.update(cx, |controller, cx| {
                    controller.set_hosts_view_mode(mode, cx)
                })
            }
        });
        let heading = library_heading(
            layout,
            selected
                .map(str::to_owned)
                .unwrap_or_else(|| i18n::string("hosts.home.collection")),
            visible.len(),
            view_toggle,
        );
        let empty_library = visible.is_empty();
        let library = if empty_library {
            let empty = if remote_count == 0 {
                EmptyState::new(AppIcon::Computer, i18n::string("hosts.home.empty"))
                    .description(i18n::string("hosts.home.empty_copy"))
            } else {
                let clear_controller = controller.clone();
                EmptyState::new(AppIcon::Filter, i18n::string("hosts.home.empty_group"))
                    .description(i18n::string("hosts.home.empty_group_copy"))
                    .action(empty_state_tonal_action(
                        "hosts-clear-group-filter",
                        Some(AppIcon::Rotate),
                        i18n::string("hosts.home.clear_filter"),
                        cx,
                        move |_, cx| {
                            clear_controller.update(cx, |controller, cx| {
                                controller.catalog_view.borrow_mut().hosts_group_filter = None;
                                cx.notify();
                            });
                        },
                    ))
            };
            empty
                .size(if !has_quick {
                    EmptyStateSize::Page
                } else {
                    EmptyStateSize::Panel
                })
                .build_page()
                .id("hosts-empty-region")
                .test_support()
                .h_auto()
                .flex_1()
                .min_h_0()
                .into_any_element()
        } else {
            render_collection(visible, false, "library-host").into_any_element()
        };
        content = content.child(
            v_flex()
                .id("hosts-library")
                .test_support()
                .gap(space(12.0))
                .when(empty_library, |section| section.flex_1().min_h_0())
                .when(!empty_library, |section| {
                    section.child(heading.flex_shrink_0())
                })
                .child(library),
        );
        div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(colors.canvas)
            .pt(space(8.0))
            .when(remote_count > 0, |page| {
                page.child(div().px(space(inset)).child(controls))
            })
            .child(
                div()
                    .id("hosts-collection-scroll")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div().size_full().overflow_y_scrollbar().child(
                            div()
                                .px(space(inset))
                                .pt(space(8.0))
                                .when(empty_library, |body| body.h_full())
                                .child(content),
                        ),
                    ),
            )
            .into_any_element()
    }
}

#[derive(Default)]
struct HostCollections<'a> {
    remote_count: usize,
    groups: BTreeMap<&'a str, usize>,
    quick: Vec<usize>,
    recent_count: usize,
    visible: Vec<usize>,
    favorites: Vec<usize>,
}

fn hosts_page_collections<'a>(
    profiles: &'a [SessionProfile],
    selected_group: Option<&str>,
    recent_limit: usize,
    host_editor_open: bool,
) -> HostCollections<'a> {
    let mut result = HostCollections::default();
    let mut local = Vec::new();
    let show_recent = selected_group.is_none() && !host_editor_open && recent_limit > 0;
    for (index, profile) in profiles.iter().enumerate() {
        if profile.is_local() {
            local.push(index);
            continue;
        }
        result.remote_count += 1;
        let group = profile.group.trim();
        if !group.is_empty() {
            *result.groups.entry(group).or_default() += 1;
        }
        if show_recent && profile.last_connected_at.is_some() {
            result.quick.push(index);
        }
        if selected_group.is_none_or(|selected| group == selected) {
            result.visible.push(index);
            if profile.is_favorite {
                result.favorites.push(index);
            }
        }
    }
    result
        .quick
        .sort_by_key(|&index| std::cmp::Reverse(profiles[index].last_connected_at));
    result.quick.truncate(recent_limit);
    result.recent_count = result.quick.len();
    result.quick.extend(local);
    result
}

fn library_heading(
    layout: CatalogLayout,
    title: String,
    count: usize,
    view_toggle: impl IntoElement,
) -> gpui_kit::Div {
    const GAP: f32 = 12.0;
    const TITLE_HEIGHT: f32 = ShellTypography::SUPPORTING_LINE_HEIGHT + 8.0;
    const CONTROL_HEIGHT: f32 =
        ShellMetrics::VIEW_MODE_ITEM_HEIGHT + 2.0 * ShellMetrics::VIEW_MODE_INSET;
    const CONTROL_WIDTH: f32 =
        2.0 * ShellMetrics::VIEW_MODE_ITEM_WIDTH + 3.0 * ShellMetrics::VIEW_MODE_INSET;
    let colors = ShellColors::current();
    let compact = layout.compact_progress(420.0);
    // Make room below the title before sliding across it. Both legs retrace
    // the same path if the drawer reverses, even for long, truncated groups.
    let drop = 1.0 - (1.0 - compact).powi(3);
    let slide = ((compact - 0.45) / 0.55).clamp(0.0, 1.0);

    div()
        .relative()
        .w_full()
        .h(space(CONTROL_HEIGHT + (TITLE_HEIGHT + GAP) * drop))
        .child(
            h_flex()
                .w_full()
                .h(space(
                    CONTROL_HEIGHT + (TITLE_HEIGHT - CONTROL_HEIGHT) * drop,
                ))
                .pr(space((CONTROL_WIDTH + GAP) * (1.0 - slide)))
                .gap(space(GAP))
                .child(section_heading(title))
                .child(
                    div()
                        .id("hosts-library-count")
                        .test_support()
                        .flex_shrink_0()
                        .text_size(space(12.0))
                        .line_height(space(ShellTypography::SUPPORTING_LINE_HEIGHT))
                        .px(space(8.0))
                        .py(space(4.0))
                        .rounded(space(8.0))
                        .bg(colors.navigation)
                        .text_color(colors.muted)
                        .child(i18n::string_args(
                            "hosts.home.count",
                            &[("count", &count.to_string())],
                        )),
                ),
        )
        .child(
            h_flex()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .child(div().flex_grow(1.0 - slide))
                .child(view_toggle)
                .child(div().flex_grow(slide)),
        )
}

fn section_heading(text: String) -> impl IntoElement {
    div()
        .min_w_0()
        .truncate()
        .text_size(space(ShellTypography::TITLE_SIZE))
        .line_height(space(ShellTypography::TITLE_LINE_HEIGHT))
        .font_weight(gpui_kit::FontWeight::NORMAL)
        .text_color(ShellColors::current().foreground)
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn drawer_wraps_the_view_switcher_without_crossing_long_group_titles(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{
            AppContext as _, Context, Render, component::Root, px, test::TestWindowExt as _,
        };
        use std::cell::Cell;

        struct Heading(Rc<Cell<(f32, f32, f32)>>);
        impl Render for Heading {
            fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let (font, width, progress) = self.0.get();
                window.set_rem_size(px(font));
                let layout = CatalogLayout::new(width, 468.0 * 14.0 / font, progress);
                div().w(space(layout.width)).child(library_heading(
                    layout,
                    "Long host group ".repeat(10),
                    12345,
                    view_mode_switcher("toggle", ProfileViewMode::Grid, |_, _, _| {}),
                ))
            }
        }

        cx.update(gpui_kit::init);
        let config = Rc::new(Cell::new((14.0, 724.0, 0.0)));
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| Heading(config.clone()));
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| {
            for (font, width, scale, wraps) in [
                (14.0, 724.0, 2.0, true),
                (17.0, 560.0, 1.25, true),
                (14.0, 888.0, 1.0, false),
            ] {
                window.set_scale_factor(scale);
                let mut path = Vec::new();
                for step in (0..=40).chain((0..40).rev()) {
                    config.set((font, width, step as f32 / 40.0));
                    window.render_frame(cx);
                    let toggle = window.find("toggle").bounds();
                    let count = window.find("hosts-library-count").bounds();
                    assert!(
                        count.right() <= toggle.left() || count.bottom() <= toggle.top(),
                        "{step}: {count:?} {toggle:?}"
                    );
                    if step < path.len() {
                        assert_eq!(toggle.origin, path[step]);
                    } else {
                        path.push(toggle.origin);
                    }
                }
                for pair in path.windows(2) {
                    let delta = pair[0] - pair[1];
                    assert!(delta.x >= px(0.0) && delta.x <= px(40.0), "{pair:?}");
                    assert!(delta.y <= px(0.0) && delta.y >= px(-5.0), "{pair:?}");
                }
                if wraps {
                    assert_eq!(path.last().unwrap().x, px(0.0));
                    assert!(path.last().unwrap().y > px(30.0));
                } else {
                    assert_eq!(path.last().unwrap().y, px(0.0));
                }
            }
        });
    }

    #[test]
    fn quick_connections_keep_their_own_breakpoints() {
        assert_eq!(quick_columns(921.0), 4);
        assert_eq!(quick_columns(920.0), 2);
        assert_eq!(quick_columns(520.0), 1);
    }

    #[test]
    fn quick_connect_keeps_local_terminals_under_group_filter_and_editor() {
        let mut prod = SessionProfile::blank("prod", 1);
        prod.group = "Prod".into();
        prod.last_connected_at = Some(100);
        let local = SessionProfile::blank_local("local-shell", 2);
        let profiles = vec![prod, local];

        let filtered = hosts_page_collections(&profiles, Some("Other"), 4, false);
        assert!(filtered.visible.is_empty());
        assert_eq!(filtered.quick, vec![1]);
        assert_eq!(filtered.remote_count, 1);
        assert_eq!(filtered.groups["Prod"], 1);

        let editor = hosts_page_collections(&profiles, None, 4, true);
        assert_eq!(editor.quick, vec![1]);
        assert_eq!(editor.visible, vec![0]);
    }

    #[test]
    fn recent_limit_keeps_stable_ties_and_does_not_count_local_terminals() {
        let mut profiles = vec![SessionProfile::blank_local("local", 0)];
        for (index, time) in [1, 3, 3, 2].into_iter().enumerate() {
            let mut host = SessionProfile::blank(&format!("host-{index}"), 1);
            host.last_connected_at = Some(time);
            host.is_favorite = index == 3;
            profiles.push(host);
        }
        let page = hosts_page_collections(&profiles, None, 2, false);
        assert_eq!(page.quick, vec![2, 3, 0]);
        assert_eq!(page.recent_count, 2);
        assert_eq!(page.visible, vec![1, 2, 3, 4]);
        assert_eq!(page.favorites, vec![4]);
    }
}
