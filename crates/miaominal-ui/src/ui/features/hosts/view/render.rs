use super::components::{HostCardAction, HostCardLayout, HostMarker, host_card, host_icon};
use crate::ui::assets::AppIcon;
use crate::ui::components::button::{Button, ButtonCustomVariant};
use crate::ui::components::empty_state::EmptyState;
use crate::ui::components::shell_tokens::{ShellColors, ShellMetrics, ShellTypography, space};
use crate::ui::components::{CatalogLayout, lazy_card_collection, view_mode_switcher};
use crate::ui::contracts::navigation::ProfileViewMode;
use crate::ui::features::hosts::{HostFilter, HostsController};
use crate::ui::i18n;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Icon, IconName, Selectable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, SharedString, TestSupportExt as _, Window, div, rgb};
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum HostShortcut {
    Sftp,
    Edit,
    EditOnly,
    Desktop,
}

impl HostShortcut {
    fn for_profile(profile: &SessionProfile) -> Self {
        if profile.is_remote_desktop() {
            Self::Desktop
        } else if !profile.is_ssh() {
            Self::EditOnly
        } else if profile.edit_shortcut {
            Self::Edit
        } else {
            Self::Sftp
        }
    }
}

fn build_host_context_menu(
    menu: PopupMenu,
    controller: Entity<HostsController>,
    actions: HostPageActions,
    profile_id: String,
    is_favorite: bool,
    shortcut: HostShortcut,
) -> PopupMenu {
    let favorite_controller = controller.clone();
    let duplicate_controller = controller.clone();
    let rdp_controller = controller.clone();
    let rdp_id = profile_id.clone();
    #[cfg(feature = "embedded-vnc")]
    let vnc_controller = controller.clone();
    #[cfg(feature = "embedded-vnc")]
    let vnc_id = profile_id.clone();
    let shortcut_controller = controller.clone();
    let shortcut_id = profile_id.clone();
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
            PopupMenuItem::new(i18n::string(if shortcut == HostShortcut::Desktop {
                "rdp.launch_title"
            } else {
                "hosts.home.connect"
            }))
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
    // Temporary desktop actions are only available on SSH hosts.
    let menu = if matches!(shortcut, HostShortcut::Sftp | HostShortcut::Edit) {
        let pin_edit = shortcut == HostShortcut::Sftp;
        let sftp_actions = actions.clone();
        let menu = menu
            .item(
                PopupMenuItem::new(i18n::string("hosts.menu.open_sftp")).on_click(
                    move |_, window, cx| {
                        sftp_actions.open_sftp(sftp_id.clone(), window, cx);
                    },
                ),
            )
            .item(
                PopupMenuItem::new(i18n::string("rdp.open_menu")).on_click(move |_, _, cx| {
                    rdp_controller.update(cx, |owner, cx| {
                        if !owner
                            .profiles()
                            .iter()
                            .any(|p| p.id == rdp_id && p.is_ssh())
                        {
                            return;
                        }
                        cx.emit(crate::ui::contracts::AppCommand::OpenTab(
                            crate::ui::contracts::TabOpenRequest::Rdp {
                                profile_id: rdp_id.clone(),
                            },
                        ));
                    });
                }),
            );
        #[cfg(feature = "embedded-vnc")]
        let menu = menu.item(PopupMenuItem::new(i18n::string("vnc.shortcut")).on_click(
            move |_, _, cx| {
                vnc_controller.update(cx, |owner, cx| {
                    if owner
                        .profiles()
                        .iter()
                        .any(|p| p.id == vnc_id && p.is_ssh())
                    {
                        cx.emit(crate::ui::contracts::AppCommand::OpenTab(
                            crate::ui::contracts::TabOpenRequest::VncShortcut {
                                profile_id: vnc_id.clone(),
                            },
                        ));
                    }
                });
            },
        ));
        menu.item(
            PopupMenuItem::new(i18n::string("hosts.menu.add_port_forwarding")).on_click(
                move |_, window, cx| {
                    actions.add_port_forwarding(forward_id.clone(), window, cx);
                },
            ),
        )
        .item(
            PopupMenuItem::new(i18n::string(if pin_edit {
                "hosts.menu.pin_edit"
            } else {
                "hosts.menu.pin_sftp"
            }))
            .on_click(move |_, _, cx| {
                shortcut_controller.update(cx, |owner, cx| {
                    owner.set_edit_shortcut(&shortcut_id, pin_edit, cx)
                });
            }),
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

fn local_shortcut(
    controller: Entity<HostsController>,
    actions: HostPageActions,
    locals: Vec<(String, String, bool)>,
    width: f32,
    icon: impl IntoElement,
) -> impl IntoElement {
    let colors = ShellColors::current();
    let (id, label, favorite) = locals[0].clone();
    let button_id = format!("quick-host-{id}");
    let local = i18n::string("hosts.home.local");
    let open = i18n::string_args("hosts.home.open_local", &[("name", &label)]);
    let more = if locals.len() > 1 {
        i18n::string("hosts.home.choose_local")
    } else {
        i18n::string_args("hosts.home.more", &[("name", &label)])
    };
    let connect_id = id.clone();
    let menu_controller = controller.clone();
    let menu_actions = actions.clone();
    let connect = actions.clone();
    h_flex()
        .w(space(width))
        .h(space(40.0))
        .bg(colors.primary_container)
        .text_color(colors.on_primary_container)
        .rounded_full()
        .context_menu(move |menu, _, _| {
            build_host_context_menu(
                menu,
                menu_controller.clone(),
                menu_actions.clone(),
                id.clone(),
                favorite,
                HostShortcut::EditOnly,
            )
        })
        .child(
            Button::new(SharedString::from(format!("{button_id}:connect")))
                .ghost()
                .rounded_full()
                .min_w_0()
                .flex_1()
                .h_full()
                .px(space(6.0))
                .text_color(colors.on_primary_container)
                .accessibility_label(open.clone())
                .tooltip(open)
                .child(icon)
                .when(width > 80.0, |b| {
                    b.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(space(14.0))
                            .child(local),
                    )
                })
                .capture_any_mouse_down(|event, window, _| {
                    if event.button == gpui_kit::MouseButton::Right {
                        window.prevent_default()
                    }
                })
                .on_click(move |event, window, cx| {
                    if event.click_count() == 1 {
                        connect.connect(connect_id.clone(), window, cx);
                    }
                }),
        )
        .child(
            Button::new(SharedString::from(format!("{button_id}:more")))
                .ghost()
                .rounded_full()
                .size(space(32.0))
                .p_0()
                .flex_shrink_0()
                .text_color(colors.on_primary_container)
                .child(
                    Icon::new(if locals.len() > 1 {
                        AppIcon::ChevronDown
                    } else {
                        AppIcon::MoreHorizontal
                    })
                    .size(space(16.0)),
                )
                .accessibility_label(more.clone())
                .tooltip(more)
                .dropdown_menu(move |mut menu, window, cx| {
                    for (id, name, favorite) in &locals {
                        let controller = controller.clone();
                        let actions = actions.clone();
                        let id = id.clone();
                        let favorite = *favorite;
                        if locals.len() == 1 {
                            return build_host_context_menu(
                                menu,
                                controller,
                                actions,
                                id,
                                favorite,
                                HostShortcut::EditOnly,
                            );
                        }
                        menu = menu.submenu(name.clone(), window, cx, move |sub, _, _| {
                            build_host_context_menu(
                                sub,
                                controller.clone(),
                                actions.clone(),
                                id.clone(),
                                favorite,
                                HostShortcut::EditOnly,
                            )
                        });
                    }
                    menu
                }),
        )
}

fn profile_item(
    controller: Entity<HostsController>,
    actions: HostPageActions,
    profile: &SessionProfile,
    layout: HostCardLayout,
    editing: bool,
    cx: &App,
) -> gpui_kit::AnyElement {
    let id = SharedString::from(format!("library-host-{}", profile.id));
    let menu_id = profile.id.clone();
    let more_id = menu_id.clone();
    let action_id = menu_id.clone();
    let group = profile.group.trim().to_owned();
    let is_favorite = profile.is_favorite;
    let shortcut = HostShortcut::for_profile(profile);
    let right_controller = controller.clone();
    let card_controller = controller.clone();
    let right_actions = actions.clone();
    let more_actions = actions.clone();
    let colors = ShellColors::current();
    let split = layout.split();
    let action_size = layout.action_size();
    let action_button = |suffix: &str, fill: gpui_kit::Hsla, ink: gpui_kit::Hsla| {
        Button::new(SharedString::from(format!("{id}:{suffix}")))
            .p_0()
            .h(space(action_size))
            .rounded_full()
            .bg(fill)
            .text_color(ink)
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(fill)
                    .foreground(ink)
                    .hover(colors.primary)
                    .hover_foreground(colors.on_primary)
                    .hold_hover_when_open()
                    .active(colors.primary.blend(colors.on_primary.opacity(0.12))),
            )
            .capture_any_mouse_down(|event, window, _| {
                if event.button == gpui_kit::MouseButton::Right {
                    window.prevent_default()
                }
            })
    };
    let more_label = i18n::string_args("hosts.home.more", &[("name", &profile.connection_label())]);
    let more = action_button("more", colors.chip, colors.muted)
        .w(space(action_size))
        .when(split, |button| {
            button.rounded_tl(space(4.0)).rounded_bl(space(4.0))
        })
        .child(host_icon!("more").size(space(19.0)))
        .accessibility_label(more_label.clone())
        .tooltip(more_label)
        .dropdown_menu(move |menu, _, _| {
            build_host_context_menu(
                menu,
                controller.clone(),
                more_actions.clone(),
                more_id.clone(),
                is_favorite,
                shortcut,
            )
        });
    let controls = h_flex()
        .gap(space(HostCardLayout::ACTION_GAP))
        .when(split, |row| {
            let (suffix, label, icon, action) = match shortcut {
                HostShortcut::Sftp => (
                    "sftp",
                    "hosts.menu.open_sftp",
                    host_icon!("folder"),
                    actions.open_sftp.clone(),
                ),
                HostShortcut::Edit | HostShortcut::EditOnly | HostShortcut::Desktop => (
                    "edit",
                    "hosts.home.edit",
                    Icon::new(AppIcon::Edit),
                    actions.edit.clone(),
                ),
            };
            let target = profile.id.clone();
            let label = i18n::string(label);
            row.child(
                action_button(
                    suffix,
                    colors.primary_container,
                    colors.on_primary_container,
                )
                .w(space(action_size + HostCardLayout::SHORTCUT_EXTRA_WIDTH))
                .rounded_tr(space(4.0))
                .rounded_br(space(4.0))
                .accessibility_label(label.clone())
                .tooltip(label)
                .child(icon.size(space(19.0)))
                .on_click(move |_, window, cx| action(target.clone(), window, cx)),
            )
        })
        .child(more);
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
                shortcut,
            )
        })
        .child(host_card(
            id,
            profile,
            layout,
            editing,
            controls.into_any_element(),
            cx,
            move |action, window, cx| match action {
                HostCardAction::Connect => actions.connect(action_id.clone(), window, cx),
                HostCardAction::FilterGroup => card_controller.update(cx, |owner, cx| {
                    owner.select_filter(HostFilter::Group(group.clone()), cx)
                }),
            },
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
            HostShortcut::for_profile(&profile),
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
        entrance: crate::ui::components::animation::WorkspaceEntrance,
    ) -> gpui_kit::AnyElement {
        let colors = ShellColors::current();
        let actions =
            HostPageActions::new(on_connect, on_edit, on_open_sftp, on_add_port_forwarding);
        let catalog = self.catalog_view();
        let profiles = self.profiles();
        let limit = miaominal_settings::current_settings().recent_connections_count as usize;
        let page = hosts_page_collections(&profiles, &catalog.filter, limit);
        let empty = || {
            EmptyState::new(AppIcon::Computer, i18n::string("hosts.home.empty"))
                .side_icons(IconName::SquareTerminal, AppIcon::Folder)
                .description(i18n::string("hosts.home.empty_copy"))
                .size(layout.empty_state_size)
                .build_page()
                .pb(space(layout.nav_clearance))
                .opacity(entrance.reveal(0.46, 0.83))
                .id("hosts-empty-region")
                .test_support()
        };
        let editing = self.editing_profile_id();
        let mut body = v_flex().size_full().min_h_0().bg(colors.canvas);
        let mut shortcuts_row = h_flex()
            .w_full()
            .max_w(space(ShellMetrics::CONTENT_MAX_WIDTH))
            .mx_auto()
            .h(space(ShellMetrics::SEARCH_HEIGHT))
            .gap(space(ShellMetrics::SEARCH_GAP))
            .justify_end();
        let width = ShellMetrics::local_terminal_width(layout.width);
        if let Some(&first) = page.local.first()
            && width > 0.
        {
            let local = &profiles[first];
            let local_icon = if editing.as_deref() == Some(local.id.as_str()) {
                let forms = self.host_editor_forms_state().borrow();
                let draft = &forms.icon;
                draft.custom.as_ref().map(|icon| {
                    HostMarker::Ungrouped.resolve(
                        Some(icon),
                        draft.favorite.unwrap_or(local.is_favorite),
                        local.kind,
                        &local.tags,
                    )
                })
            } else {
                local
                    .icon
                    .as_ref()
                    .map(|_| HostMarker::Ungrouped.for_profile(local))
            };
            let local_icon = match local_icon {
                Some(mark) => mark.render(28.).into_any_element(),
                None => crate::ui::assets::terminal_icon()
                    .size(space(18.))
                    .into_any_element(),
            };
            let shortcuts = page
                .local
                .iter()
                .map(|&i| {
                    let p = &profiles[i];
                    (p.id.clone(), p.connection_label(), p.is_favorite)
                })
                .collect();
            shortcuts_row = shortcuts_row.child(local_shortcut(
                controller.clone(),
                actions.clone(),
                shortcuts,
                width,
                local_icon,
            ));
        }
        let agent_width = ShellMetrics::agent_shortcut_width(layout.width);
        let open_agent = controller.clone();
        let agent = Button::new("quick-agent")
            .ghost()
            .rounded_full()
            .w(space(agent_width))
            .h(space(40.))
            .p_0()
            .gap(space(6.))
            .bg(colors.primary_container)
            .text_color(colors.on_primary_container)
            .accessibility_label("Agent")
            .tooltip("Agent")
            .child(Icon::new(AppIcon::Sparkles).size(space(18.)))
            .when(agent_width > 40., |button| {
                button.child(div().text_size(space(14.)).child("Agent"))
            })
            .on_click(move |_, _, cx| {
                open_agent.update(cx, |_, cx| {
                    cx.emit(crate::ui::contracts::AppCommand::OpenTab(
                        crate::ui::contracts::TabOpenRequest::Agent,
                    ));
                });
            });
        body = body.child(
            div()
                .opacity(entrance.reveal(0.38, 0.66))
                .w_full()
                .flex_shrink_0()
                .px(space(inset))
                .pb(space(ShellMetrics::SEARCH_GAP))
                .child(shortcuts_row.child(agent)),
        );
        if page.remote_count == 0 {
            return body
                .child(div().flex_1().min_h_0().child(empty()))
                .into_any_element();
        }
        let controls = host_controls(
            controller.clone(),
            &page,
            catalog.hosts_view_mode,
            layout.width,
        );
        let group_selected = matches!(page.selected, HostFilter::Group(_));
        let items = page
            .visible
            .into_iter()
            .enumerate()
            .map(|(order, index)| {
                let profile = &profiles[index];
                let marker = page
                    .groups
                    .get(profile.group.trim())
                    .map(|group| group.marker)
                    .unwrap_or_default();
                (
                    SharedString::from(format!("library-host-{}-layout", profile.id)),
                    (order, index, marker),
                )
            })
            .collect();
        let collection = lazy_card_collection(
            "library-host",
            catalog.hosts_view_mode,
            layout.columns(),
            1.0,
            items,
            move |(order, index, marker), width, height, cx| {
                let profiles = controller.read(cx).profiles();
                let Some(profile) = profiles.get(index) else {
                    return div().into_any_element();
                };
                let is_editing = editing.as_deref() == Some(profile.id.as_str());
                let emblem = if is_editing {
                    controller.read(cx).draft_emblem(profile.is_favorite, cx)
                } else {
                    marker.for_profile(profile)
                };
                let card = profile_item(
                    controller.clone(),
                    actions.clone(),
                    profile,
                    HostCardLayout {
                        width,
                        height,
                        emblem,
                        group_selected,
                    },
                    is_editing,
                    cx,
                );
                if !entrance.active() {
                    return card;
                }
                let start = 0.46 + (order.min(7) as f32) * 0.032;
                let t = entrance.reveal(start, start + 0.30);
                div()
                    .size_full()
                    .relative()
                    .top(space(17.0 * (1.0 - t)))
                    .opacity(t)
                    .child(card)
                    .into_any_element()
            },
        );
        body.child(
            div()
                .flex_shrink_0()
                .px(space(inset))
                .pb(space(ShellMetrics::SEARCH_GAP))
                .opacity(entrance.reveal(0.42, 0.7))
                .child(controls),
        )
        .child(
            div()
                .id("hosts-collection-scroll")
                .test_support()
                .flex_1()
                .min_h_0()
                .child(
                    div().size_full().overflow_y_scrollbar().child(
                        div().px(space(inset)).child(
                            div()
                                .id("hosts-library")
                                .test_support()
                                .w_full()
                                .max_w(space(ShellMetrics::CONTENT_MAX_WIDTH))
                                .mx_auto()
                                .pb(space(layout.nav_clearance))
                                .child(collection),
                        ),
                    ),
                ),
        )
        .into_any_element()
    }
}

fn host_controls(
    controller: Entity<HostsController>,
    page: &HostCollections<'_>,
    mode: ProfileViewMode,
    width: f32,
) -> gpui_kit::Div {
    let colors = ShellColors::current();
    let filter = |kind: HostFilter, label: String, count: usize| {
        let active = page.selected == kind;
        let id = match &kind {
            HostFilter::All => "host-filter:".to_string(),
            HostFilter::Favorites => "host-favorites".to_string(),
            HostFilter::Recent => "host-recent".to_string(),
            HostFilter::Group(name) => format!("host-filter:{name}"),
        };
        let controller = controller.clone();
        let marker = match &kind {
            HostFilter::Group(name) => Some(page.groups[name.as_str()].marker),
            _ => None,
        };
        let icon = match kind {
            HostFilter::Favorites => Some(Icon::new(IconName::Star)),
            HostFilter::Recent => Some(Icon::new(AppIcon::Rotate)),
            HostFilter::All if active => Some(Icon::new(AppIcon::Check)),
            _ => None,
        };
        let (fill, ink) = if !active {
            (colors.canvas, colors.muted)
        } else if let Some(marker) = marker {
            let palette = marker.palette();
            (
                rgb(palette.accent_container).into(),
                rgb(palette.on_accent_container).into(),
            )
        } else {
            (colors.selected, colors.on_selected)
        };
        Button::new(SharedString::from(id))
            .ghost()
            .selected(active)
            .aria_selected(active)
            .h(space(32.0))
            .px(space(8.0))
            .gap(space(5.0))
            .rounded(miaominal_settings::scaled_font_size(8.0))
            .flex_shrink_0()
            .bg(fill)
            .text_color(ink)
            .when(!active, |b| {
                b.border_1()
                    .border_color(rgb(miaominal_settings::current_theme()
                        .material
                        .roles
                        .outline_variant))
            })
            .accessibility_label(format!("{label} {count}"))
            .tooltip(format!("{label}  {count}"))
            .when_some(icon, |b, icon| b.child(icon.size(space(15.0))))
            .when_some(marker, |b, marker| {
                b.child(
                    marker
                        .shape(false)
                        .size(space(14.0))
                        .text_color(rgb(marker.palette().accent)),
                )
            })
            .child(
                div()
                    .max_w(space(154.0))
                    .truncate()
                    .text_size(space(13.0))
                    .child(label),
            )
            .when(marker.is_none(), |b| {
                b.child(
                    div()
                        .text_size(space(ShellTypography::SUPPORTING_SIZE))
                        .child(count.to_string()),
                )
            })
            .when(active && marker.is_some(), |b| {
                b.child(Icon::new(AppIcon::Check).size(space(13.0)))
            })
            .on_click(move |_, _, cx| {
                controller.update(cx, |owner, cx| owner.select_filter(kind.clone(), cx))
            })
    };
    let mut items = vec![(
        HostFilter::All,
        i18n::string("hosts.home.all"),
        page.remote_count,
    )];
    if page.favorite_count > 0 {
        items.push((
            HostFilter::Favorites,
            i18n::string("hosts.page.favorites"),
            page.favorite_count,
        ));
    }
    if page.recent_count > 0 {
        items.push((
            HostFilter::Recent,
            i18n::string("hosts.home.recent"),
            page.recent_count,
        ));
    }
    let pinned_count = items.len();
    items.extend(page.groups.iter().map(|(&name, group)| {
        (
            HostFilter::Group(name.to_owned()),
            name.to_owned(),
            group.count,
        )
    }));

    // Keep the selector reachable beside an open drawer or at large text sizes.
    // Collapse the group names first, then the entire strip if necessary.
    let available = (width - 88.0).max(0.0);
    let pinned_width = 87.0 * pinned_count as f32;
    let group_width = page
        .groups
        .keys()
        .map(|name| 42.0 + 13.0 * name.chars().count() as f32)
        .sum::<f32>();
    let split = if available < pinned_width + if page.groups.is_empty() { 0.0 } else { 96.0 } {
        0
    } else if available < pinned_width + group_width {
        pinned_count
    } else {
        items.len()
    };
    let overflow = items.split_off(split);
    let mut filters = h_flex()
        .id("host-group-filters")
        .test_support()
        .flex_1()
        .min_w_0()
        .gap(space(4.0))
        .overflow_x_scroll();
    for (index, (kind, label, count)) in items.into_iter().enumerate() {
        if index == pinned_count {
            filters = filters.child(
                div()
                    .flex_shrink_0()
                    .w(space(1.0))
                    .h(space(16.0))
                    .bg(colors.muted.opacity(0.25)),
            );
        }
        filters = filters.child(filter(kind, label, count));
    }
    if !overflow.is_empty() {
        let selected = page.selected.clone();
        let selection = overflow.iter().find(|(kind, _, _)| *kind == selected);
        let active = selection.is_some();
        let marker = match &selected {
            HostFilter::Group(name) => page.groups.get(name.as_str()).map(|group| group.marker),
            _ => None,
        };
        let label = selection
            .map(|(_, name, _)| name.clone())
            .unwrap_or_else(|| i18n::string("hosts.editor.fields.group"));
        let controller = controller.clone();
        filters = filters.child(
            Button::new("host-filter-menu")
                .ghost()
                .rounded(miaominal_settings::scaled_font_size(8.0))
                .h(space(32.0))
                .min_w_0()
                .px(space(8.0))
                .bg(if active { colors.selected } else { colors.card })
                .text_color(if active {
                    colors.on_selected
                } else {
                    colors.muted
                })
                .accessibility_label(label.clone())
                .tooltip(label.clone())
                .when_some(marker, |b, marker| {
                    b.child(
                        marker
                            .shape(false)
                            .size(space(14.0))
                            .flex_shrink_0()
                            .text_color(rgb(marker.palette().accent)),
                    )
                })
                .when(available >= 72.0, |b| {
                    b.child(
                        div()
                            .min_w_0()
                            .max_w(space(
                                (available
                                    - if split == 0 {
                                        40.0
                                    } else {
                                        pinned_width + 40.0
                                    })
                                .max(32.0),
                            ))
                            .truncate()
                            .text_size(space(13.0))
                            .child(label),
                    )
                })
                .child(
                    Icon::new(if available < 72.0 {
                        AppIcon::Filter
                    } else {
                        AppIcon::ChevronDown
                    })
                    .size(space(15.0))
                    .flex_shrink_0(),
                )
                .dropdown_menu(move |mut menu, _, _| {
                    for (kind, label, count) in &overflow {
                        let controller = controller.clone();
                        let kind = kind.clone();
                        menu = menu.item(
                            PopupMenuItem::new(format!("{label}  {count}"))
                                .checked(kind == selected)
                                .on_click(move |_, _, cx| {
                                    controller.update(cx, |owner, cx| {
                                        owner.select_filter(kind.clone(), cx)
                                    })
                                }),
                        );
                    }
                    menu
                }),
        );
    }
    h_flex()
        .w_full()
        .max_w(space(ShellMetrics::CONTENT_MAX_WIDTH))
        .mx_auto()
        .gap(space(6.0))
        .child(filters)
        .child(view_mode_switcher(
            "hosts-view-mode",
            mode,
            move |mode, _, cx| {
                controller.update(cx, |owner, cx| owner.set_hosts_view_mode(mode, cx))
            },
        ))
}

struct HostGroup {
    count: usize,
    marker: HostMarker,
}

#[derive(Default)]
struct HostCollections<'a> {
    remote_count: usize,
    groups: BTreeMap<&'a str, HostGroup>,
    local: Vec<usize>,
    recent_count: usize,
    favorite_count: usize,
    selected: HostFilter,
    visible: Vec<usize>,
}

fn hosts_page_collections<'a>(
    profiles: &'a [SessionProfile],
    filter: &HostFilter,
    recent_limit: usize,
) -> HostCollections<'a> {
    let mut page = HostCollections::default();
    let mut recent = Vec::new();
    for (index, profile) in profiles.iter().enumerate() {
        if profile.is_local() {
            page.local.push(index);
            continue;
        }
        page.visible.push(index);
        if profile.is_favorite {
            page.favorite_count += 1;
        }
        if recent_limit > 0 && profile.last_connected_at.is_some() {
            recent.push(index);
        }
        let group = profile.group.trim();
        if !group.is_empty() {
            // Allocate from the complete catalog before applying any filter.
            let slot = page.groups.len();
            page.groups
                .entry(group)
                .or_insert_with(|| HostGroup {
                    count: 0,
                    marker: HostMarker::Group(slot),
                })
                .count += 1;
        }
    }
    recent.sort_by_key(|&i| std::cmp::Reverse(profiles[i].last_connected_at));
    recent.truncate(recent_limit);
    page.recent_count = recent.len();
    page.remote_count = page.visible.len();
    // A deleted group or the last unstarred host must not leave an invisible filter.
    match filter {
        HostFilter::Recent if !recent.is_empty() => page.visible = recent,
        HostFilter::Favorites if page.favorite_count > 0 => {
            page.visible.retain(|&i| profiles[i].is_favorite)
        }
        HostFilter::Group(name) if page.groups.contains_key(name.as_str()) => {
            page.visible.retain(|&i| profiles[i].group.trim() == name)
        }
        _ => return page,
    }
    page.selected = filter.clone();
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_show_each_remote_once_and_keep_local_terminals() {
        let mut profiles = vec![SessionProfile::blank_local("local", 0)];
        for (index, time) in [1, 3, 3, 2].into_iter().enumerate() {
            let mut host = SessionProfile::blank(format!("host-{index}"), 1);
            host.last_connected_at = Some(time);
            host.is_favorite = index == 3;
            if index < 2 {
                host.group = " Prod ".into();
            }
            profiles.push(host);
        }
        let page = |kind| hosts_page_collections(&profiles, &kind, 2);
        assert_eq!(page(HostFilter::All).visible, vec![1, 2, 3, 4]);
        assert_eq!(page(HostFilter::Recent).visible, vec![2, 3]);
        assert_eq!(page(HostFilter::Favorites).visible, vec![4]);
        let group = page(HostFilter::Group("Prod".into()));
        assert_eq!(group.local, vec![0]);
        assert_eq!(group.visible, vec![1, 2]);
        assert_eq!(group.remote_count, 4);
        assert_eq!(group.recent_count, 2);
        assert_eq!(group.favorite_count, 1);
        assert_eq!(
            page(HostFilter::Group("Missing".into())).selected,
            HostFilter::All
        );
        assert_eq!(
            hosts_page_collections(&profiles, &HostFilter::Recent, 0).selected,
            HostFilter::All
        );
    }

    #[test]
    fn group_markers_do_not_depend_on_filter_or_recent_sort_order() {
        let profiles = ["A", "B", "B", "C"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                let mut profile = SessionProfile::blank(i.to_string(), i);
                profile.group = name.into();
                profile.is_favorite = i == 2;
                profile.last_connected_at = Some(i as u64);
                profile
            })
            .collect::<Vec<_>>();
        for filter in [
            HostFilter::All,
            HostFilter::Group("B".into()),
            HostFilter::Favorites,
            HostFilter::Recent,
        ] {
            let page = hosts_page_collections(&profiles, &filter, 3);
            assert_eq!(page.groups["B"].marker, HostMarker::Group(1));
            assert_eq!(page.groups["B"].count, 2);
        }
    }

    #[test]
    fn host_grid_adds_columns_before_cards_grow_too_wide() {
        assert_eq!(CatalogLayout::column_count(531.0), 1);
        assert_eq!(CatalogLayout::column_count(532.0), 2);
        assert_eq!(CatalogLayout::column_count(652.0), 2);
        assert_eq!(CatalogLayout::column_count(812.0), 2);
        assert_eq!(CatalogLayout::column_count(813.0), 3);
        assert_eq!(CatalogLayout::column_count(1224.0), 3);
        assert_eq!(CatalogLayout::column_count(1225.0), 4);
        assert_eq!(
            CatalogLayout::column_count(ShellMetrics::CONTENT_MAX_WIDTH),
            4
        );
    }
}
