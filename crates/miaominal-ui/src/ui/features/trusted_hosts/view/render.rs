use crate::ui::assets::AppIcon;
use crate::ui::components::CatalogLayout;
use crate::ui::components::animation::drawer_presentation;
use crate::ui::components::animation::render_basic_dialog;
use crate::ui::components::catalog_card::{
    card_feedback, catalog_card_chip, catalog_card_chips, catalog_card_content, catalog_card_icon,
    catalog_card_surface, catalog_card_title,
};
use crate::ui::components::empty_state::{EmptyState, EmptyStateSize, empty_state_tonal_action};
use crate::ui::components::metrics::EDITOR_DRAWER_WIDTH;
use crate::ui::components::shell_tokens::{ShellMetrics, space};
use crate::ui::components::{
    BasicDialogActionTone, EDITOR_FOOTER_ACTION_HEIGHT, badge, basic_dialog_action_button,
    dock_icon_action_button, editor_button_with_id, editor_footer_actions, icon_button,
    page_primary_icon_tile, page_section_title,
};
use crate::ui::features::trusted_hosts::{
    PendingKnownHostDeleteState, TrustedHostFilter, TrustedHostsController,
};
use crate::ui::i18n;
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, FontWeight, MouseButton, SharedString, div, px, rgb};
use miaominal_core::known_host::KnownHostEntry;
use miaominal_core::profile::SessionProfile;

#[derive(Clone, Debug, PartialEq, Eq)]
struct LinkedTrustedProfile {
    id: String,
    name: String,
    summary: String,
}

#[derive(Clone, Debug)]
struct TrustedKnownHostView {
    entry: KnownHostEntry,
    linked_profiles: Vec<LinkedTrustedProfile>,
    duplicate_count: usize,
}

impl TrustedKnownHostView {
    fn key_matches(&self, host: &str, port: u16, fingerprint: &str) -> bool {
        self.entry.host == host && self.entry.port == port && self.entry.fingerprint == fingerprint
    }

    fn is_orphaned(&self) -> bool {
        self.linked_profiles.is_empty()
    }

    fn address(&self) -> String {
        format!("{}:{}", self.entry.host, self.entry.port)
    }

    fn primary_profile_name(&self) -> String {
        self.linked_profiles
            .first()
            .map(|profile| profile.name.clone())
            .unwrap_or_else(|| i18n::string("trusted.page.unlinked"))
    }
}

fn derive_trusted_known_hosts(
    entries: &[KnownHostEntry],
    sessions: &[SessionProfile],
) -> Vec<TrustedKnownHostView> {
    entries
        .iter()
        .map(|entry| {
            let linked_profiles = sessions
                .iter()
                .filter(|profile| profile.host == entry.host && profile.port == entry.port)
                .map(|profile| LinkedTrustedProfile {
                    id: profile.id.clone(),
                    name: profile.connection_label(),
                    summary: profile.summary(),
                })
                .collect();
            let duplicate_count = entries
                .iter()
                .filter(|candidate| candidate.host == entry.host && candidate.port == entry.port)
                .count();

            TrustedKnownHostView {
                entry: entry.clone(),
                linked_profiles,
                duplicate_count,
            }
        })
        .collect()
}

fn trusted_host_matches_filter(view: &TrustedKnownHostView, filter: TrustedHostFilter) -> bool {
    match filter {
        TrustedHostFilter::All => true,
        TrustedHostFilter::Linked => !view.is_orphaned(),
        TrustedHostFilter::Orphaned => view.is_orphaned(),
        TrustedHostFilter::DefaultPort => view.entry.port == 22,
        TrustedHostFilter::CustomPort => view.entry.port != 22,
    }
}

fn selected_trusted_host<'a>(
    views: &'a [TrustedKnownHostView],
    selected: Option<&(String, u16, String)>,
) -> Option<&'a TrustedKnownHostView> {
    selected.and_then(|(host, port, fingerprint)| {
        views
            .iter()
            .find(|view| view.key_matches(host, *port, fingerprint))
    })
}

fn trusted_filter_label(filter: TrustedHostFilter) -> String {
    i18n::string(match filter {
        TrustedHostFilter::All => "trusted.filters.all",
        TrustedHostFilter::Linked => "trusted.filters.linked",
        TrustedHostFilter::Orphaned => "trusted.filters.orphaned",
        TrustedHostFilter::DefaultPort => "trusted.filters.default_port",
        TrustedHostFilter::CustomPort => "trusted.filters.custom_port",
    })
}

fn trusted_filter_button(
    controller: Entity<TrustedHostsController>,
    filter: TrustedHostFilter,
    active: bool,
) -> impl IntoElement {
    let roles = miaominal_settings::current_theme().material.roles;
    let background = if active {
        roles.secondary_container
    } else {
        roles.surface_container_high
    };
    let foreground = if active {
        roles.on_secondary_container
    } else {
        roles.on_surface_variant
    };

    div()
        .px_3()
        .h(px(32.0))
        .rounded(px(16.0))
        .bg(rgb(background))
        .flex()
        .items_center()
        .cursor_pointer()
        .text_size(miaominal_settings::FontSize::Body.scaled())
        .text_color(rgb(foreground))
        .child(trusted_filter_label(filter))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            controller.update(cx, |controller, cx| {
                controller.set_trusted_host_filter(filter, cx);
            });
        })
}

fn trusted_stat_tile(label: String, value: String, tone: u32) -> impl IntoElement {
    let roles = miaominal_settings::current_theme().material.roles;

    div()
        .min_w(px(112.0))
        .rounded(px(8.0))
        .bg(rgb(roles.surface_container_high))
        .p_3()
        .child(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_size(miaominal_settings::FontSize::Body.scaled())
                        .text_color(rgb(roles.on_surface_variant))
                        .child(label),
                )
                .child(
                    div()
                        .text_size(miaominal_settings::FontSize::Subtitle.scaled())
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(tone))
                        .child(value),
                ),
        )
}

fn risk_badge(view: &TrustedKnownHostView) -> Option<gpui_kit::AnyElement> {
    let roles = miaominal_settings::current_theme().material.roles;

    if view.duplicate_count > 1 {
        Some(
            badge(
                i18n::string_args(
                    "trusted.badges.duplicates",
                    &[("count", &view.duplicate_count.to_string())],
                ),
                roles.surface_container_high,
                roles.error,
            )
            .into_any_element(),
        )
    } else {
        None
    }
}

fn trusted_host_card(
    controller: Entity<TrustedHostsController>,
    view: TrustedKnownHostView,
) -> impl IntoElement {
    let roles = miaominal_settings::current_theme().material.roles;
    let address = view.address();
    let select_host = view.entry.host.clone();
    let select_fingerprint = view.entry.fingerprint.clone();
    let copy_host = view.entry.host.clone();
    let port = view.entry.port;
    let item_id = SharedString::from(format!(
        "trusted-host-card-{}-{}-{}",
        view.entry.host.as_str(),
        view.entry.port,
        view.entry.fingerprint.as_str()
    ));

    // One non-wrapping row: chips shrink instead of spilling out of the card.
    let badges_row = catalog_card_chips()
        .child(catalog_card_chip(view.entry.algorithm.clone(), None))
        .child(catalog_card_chip(
            i18n::string_args("trusted.page.port_badge", &[("port", &port.to_string())]),
            None,
        ))
        .when(view.duplicate_count > 1, |row| {
            row.child(catalog_card_chip(
                i18n::string_args(
                    "trusted.badges.duplicates",
                    &[("count", &view.duplicate_count.to_string())],
                ),
                Some(rgb(roles.error).into()),
            ))
        });

    card_feedback(catalog_card_surface().id(item_id), None)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, {
            let controller = controller.clone();
            move |_, window, cx| {
                let host = select_host.clone();
                let fingerprint = select_fingerprint.clone();
                controller.update(cx, |controller, cx| {
                    controller.select_trusted_known_host(host, port, fingerprint, cx);
                    controller.focus_details(window, cx);
                });
            }
        })
        .child(catalog_card_content(
            catalog_card_icon(AppIcon::FingerPrint),
            catalog_card_title(address).font_weight(FontWeight::MEDIUM),
            view.linked_profiles
                .first()
                .map(|profile| SharedString::from(profile.name.clone())),
            None,
            Some(badges_row.into_any_element()),
        ))
        .on_mouse_up(MouseButton::Right, move |_, _, cx| {
            let host = copy_host.clone();
            controller.update(cx, |controller, cx| {
                controller.copy_known_host_address(host, port, cx);
            });
        })
}

fn trusted_detail_panel(
    controller: Entity<TrustedHostsController>,
    view: &TrustedKnownHostView,
    path: String,
    focus: gpui_kit::FocusHandle,
) -> impl IntoElement {
    let roles = miaominal_settings::current_theme().material.roles;
    let address = view.address();
    let copy_fingerprint = view.entry.fingerprint.clone();
    let copy_address_host = view.entry.host.clone();
    let remove_host = view.entry.host.clone();
    let port = view.entry.port;
    let close_footer_controller = controller.clone();
    let escape_controller = controller.clone();

    let mut linked_profiles = v_flex().gap_2();
    if view.linked_profiles.is_empty() {
        linked_profiles = linked_profiles.child(
            div()
                .text_size(miaominal_settings::FontSize::Input.scaled())
                .text_color(rgb(roles.on_surface_variant))
                .child(i18n::string("trusted.details.no_profiles")),
        );
    } else {
        for profile in &view.linked_profiles {
            let open_id = profile.id.clone();
            let item_id =
                SharedString::from(format!("known-host-linked-profile-{}", profile.id.as_str()));
            linked_profiles = linked_profiles.child(
                div()
                    .id(item_id)
                    .rounded(px(8.0))
                    .bg(rgb(roles.surface_container_high))
                    .p_3()
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(miaominal_settings::FontSize::Input.scaled())
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(roles.on_surface))
                                            .child(profile.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(miaominal_settings::FontSize::Body.scaled())
                                            .text_color(rgb(roles.on_surface_variant))
                                            .child(profile.summary.clone()),
                                    ),
                            )
                            .child(icon_button(
                                AppIcon::Edit,
                                30.0,
                                8.0,
                                Some(roles.surface_container),
                                Some(roles.on_surface_variant),
                                None,
                                {
                                    let controller = controller.clone();
                                    move |_window, cx| {
                                        let profile_id = open_id.clone();
                                        controller.update(cx, |controller, cx| {
                                            controller.open_linked_profile_from_known_host(
                                                profile_id, cx,
                                            );
                                        });
                                    }
                                },
                            )),
                    ),
            );
        }
    }

    let header = h_flex()
        .w_full()
        .gap_3()
        .items_center()
        .child(page_primary_icon_tile(AppIcon::FingerPrint, 48.0, 14.0))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.0))
                .gap_1()
                .child(
                    div()
                        .text_size(miaominal_settings::FontSize::Subheading.scaled())
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(roles.on_surface))
                        .child(address.clone()),
                )
                .child(
                    div()
                        .text_size(miaominal_settings::FontSize::Body.scaled())
                        .text_color(rgb(roles.on_surface_variant))
                        .child(view.primary_profile_name()),
                ),
        );

    let footer = editor_footer_actions(vec![
        editor_button_with_id(
            "known-host-copy-fingerprint",
            i18n::string("trusted.actions.copy_fingerprint"),
            false,
            true,
            false,
            {
                let controller = controller.clone();
                move |_, cx| {
                    let fingerprint = copy_fingerprint.clone();
                    controller.update(cx, |controller, cx| {
                        controller.copy_known_host_fingerprint(fingerprint, cx);
                    });
                }
            },
        )
        .into_any_element(),
        editor_button_with_id(
            "known-host-copy-address",
            i18n::string("trusted.actions.copy_address"),
            false,
            true,
            false,
            {
                let controller = controller.clone();
                move |_, cx| {
                    let host = copy_address_host.clone();
                    controller.update(cx, |controller, cx| {
                        controller.copy_known_host_address(host, port, cx);
                    });
                }
            },
        )
        .into_any_element(),
        div()
            .id("known-host-delete-detail")
            .child(icon_button(
                AppIcon::Trash,
                EDITOR_FOOTER_ACTION_HEIGHT,
                12.0,
                Some(roles.error),
                Some(roles.on_error),
                Some(roles.error),
                move |_, cx| {
                    let host = remove_host.clone();
                    controller.update(cx, |controller, cx| {
                        controller.request_trusted_known_host_removal(host, port, cx);
                    });
                },
            ))
            .into_any_element(),
        div()
            .id("known-host-sidebar-close")
            .test_support()
            .child(icon_button(
                AppIcon::Close,
                EDITOR_FOOTER_ACTION_HEIGHT,
                12.0,
                None,
                None,
                Some(roles.outline_variant),
                move |_, cx| {
                    close_footer_controller.update(cx, |controller, cx| {
                        controller.close_trusted_known_host_sidebar(cx);
                    });
                },
            ))
            .into_any_element(),
    ]);

    div()
        .id("known-hosts-detail-sidebar")
        .test_support()
        .track_focus(&focus)
        .on_key_down(move |event, _, cx| {
            if event.keystroke.key == "escape"
                && event.keystroke.modifiers == Default::default()
                && escape_controller
                    .read(cx)
                    .pending_known_host_delete()
                    .is_none()
            {
                escape_controller.update(cx, |controller, cx| {
                    controller.close_trusted_known_host_sidebar(cx);
                });
                cx.stop_propagation();
            }
        })
        .w(px(EDITOR_DRAWER_WIDTH))
        .min_w(px(360.0))
        .h_full()
        .rounded(space(ShellMetrics::CARD_RADIUS))
        .bg(rgb(roles.surface_container))
        .child(
            v_flex()
                .size_full()
                .child(div().px_4().pt_4().pb_3().child(header))
                .child(
                    div().flex_1().min_h_0().child(
                        div().size_full().overflow_y_scrollbar().child(
                            v_flex()
                                .w_full()
                                .px_4()
                                .gap_5()
                                .pb_4()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .flex_wrap()
                                        .child(badge(
                                            view.entry.algorithm.clone(),
                                            roles.surface_container_high,
                                            roles.on_surface_variant,
                                        ))
                                        .child(badge(
                                            i18n::string_args(
                                                "trusted.page.port_badge",
                                                &[("port", &view.entry.port.to_string())],
                                            ),
                                            roles.surface_container_high,
                                            roles.on_surface_variant,
                                        ))
                                        .when_some(risk_badge(view), |this, risk| this.child(risk)),
                                )
                                .child(
                                    div()
                                        .rounded(px(8.0))
                                        .bg(rgb(roles.surface_container_high))
                                        .p_4()
                                        .child(
                                            v_flex()
                                                .gap_3()
                                                .child(detail_row(
                                                    i18n::string("trusted.details.algorithm"),
                                                    &view.entry.algorithm,
                                                ))
                                                .child(detail_row(
                                                    i18n::string(
                                                        "trusted.details.fingerprint_sha256",
                                                    ),
                                                    &view.entry.fingerprint,
                                                ))
                                                .child(detail_row(
                                                    i18n::string("trusted.details.file_path"),
                                                    &path,
                                                )),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .gap_3()
                                        .child(page_section_title(i18n::string(
                                            "trusted.details.linked_profiles",
                                        )))
                                        .child(linked_profiles),
                                ),
                        ),
                    ),
                )
                .child(div().px_4().pt_3().pb_4().child(footer)),
        )
}

impl TrustedHostsController {
    pub(in crate::ui::features::trusted_hosts) fn render_trusted_known_host_delete_prompt(
        controller: Entity<Self>,
        prompt: &PendingKnownHostDeleteState,
        deleting: bool,
        revision: u64,
        exit_progress: Option<f32>,
    ) -> gpui_kit::AnyElement {
        let subtitle = i18n::string_args(
            "dialogs.known_host_delete.message",
            &[
                ("host", prompt.host.as_str()),
                ("port", &prompt.port.to_string()),
            ],
        );

        let controller_cancel = controller.clone();
        let controller_confirm = controller;

        let actions = h_flex()
            .gap_2()
            .justify_end()
            .child(
                basic_dialog_action_button(
                    "known-host-delete-cancel",
                    i18n::string("dialogs.known_host_delete.cancel"),
                    BasicDialogActionTone::Default,
                )
                .disabled(deleting)
                .on_click(move |_, _, cx| {
                    controller_cancel.update(cx, |controller, cx| {
                        if controller
                            .overlay_revisions
                            .borrow()
                            .current("known-host-delete")
                            == revision
                        {
                            controller.cancel_trusted_known_host_removal(cx);
                        }
                    });
                }),
            )
            .child(
                basic_dialog_action_button(
                    "known-host-delete-confirm",
                    i18n::string("dialogs.known_host_delete.confirm"),
                    BasicDialogActionTone::Destructive,
                )
                .disabled(deleting)
                .on_click(move |_, _, cx| {
                    controller_confirm.update(cx, |controller, cx| {
                        if controller
                            .overlay_revisions
                            .borrow()
                            .current("known-host-delete")
                            == revision
                        {
                            controller.confirm_trusted_known_host_removal(cx);
                        }
                    });
                }),
            );

        render_basic_dialog(
            "known-host-delete",
            i18n::string("dialogs.known_host_delete.title"),
            Some(subtitle),
            None,
            actions.into_any_element(),
            exit_progress,
        )
    }

    pub(in crate::ui) fn render_trusted_page(
        &self,
        controller: Entity<Self>,
        layout: CatalogLayout,
        cx: &App,
    ) -> gpui_kit::AnyElement {
        let entries = self.known_hosts_entries().clone();
        let profiles = self.catalog.profiles();
        let views = derive_trusted_known_hosts(&entries, &profiles);
        let total = views.len();
        let linked = views.iter().filter(|view| !view.is_orphaned()).count();
        let orphaned = views.iter().filter(|view| view.is_orphaned()).count();
        let duplicated = views.iter().filter(|view| view.duplicate_count > 1).count();
        if views.is_empty() {
            return EmptyState::new(AppIcon::FingerPrint, i18n::string("trusted.page.empty"))
                .description(i18n::string("trusted.page.empty_detail"))
                .size(layout.empty_state_size)
                .build_page()
                .pb(space(layout.nav_clearance))
                .into_any_element();
        }

        let filter = self.filter;
        let filtered: Vec<_> = views
            .into_iter()
            .filter(|view| trusted_host_matches_filter(view, filter))
            .collect();
        let roles = miaominal_settings::current_theme().material.roles;
        let warning = miaominal_settings::current_theme()
            .material
            .extended
            .warning
            .color;

        div()
            .size_full()
            .overflow_hidden()
            .pt_5()
            .child(
                div()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(space(
                                ShellMetrics::CONTENT_MAX_WIDTH + ShellMetrics::CATALOG_INSET * 2.0,
                            ))
                            .mx_auto()
                            .px(space(ShellMetrics::CATALOG_INSET))
                            .gap_4()
                            .child(page_section_title(i18n::string(
                                "trusted.page.trust_center",
                            )))
                            .child(
                                h_flex()
                                    .gap_3()
                                    .flex_wrap()
                                    .child(trusted_stat_tile(
                                        i18n::string("trusted.stats.total"),
                                        total.to_string(),
                                        roles.primary,
                                    ))
                                    .child(trusted_stat_tile(
                                        i18n::string("trusted.stats.linked"),
                                        linked.to_string(),
                                        roles.primary,
                                    ))
                                    .child(trusted_stat_tile(
                                        i18n::string("trusted.stats.orphaned"),
                                        orphaned.to_string(),
                                        warning,
                                    ))
                                    .child(trusted_stat_tile(
                                        i18n::string("trusted.stats.duplicates"),
                                        duplicated.to_string(),
                                        roles.error,
                                    )),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .flex_wrap()
                                    .child(trusted_filter_button(
                                        controller.clone(),
                                        TrustedHostFilter::All,
                                        filter == TrustedHostFilter::All,
                                    ))
                                    .child(trusted_filter_button(
                                        controller.clone(),
                                        TrustedHostFilter::Linked,
                                        filter == TrustedHostFilter::Linked,
                                    ))
                                    .child(trusted_filter_button(
                                        controller.clone(),
                                        TrustedHostFilter::Orphaned,
                                        filter == TrustedHostFilter::Orphaned,
                                    ))
                                    .child(trusted_filter_button(
                                        controller.clone(),
                                        TrustedHostFilter::DefaultPort,
                                        filter == TrustedHostFilter::DefaultPort,
                                    ))
                                    .child(trusted_filter_button(
                                        controller.clone(),
                                        TrustedHostFilter::CustomPort,
                                        filter == TrustedHostFilter::CustomPort,
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("trusted-hosts-results")
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .child(if filtered.is_empty() {
                                let reset_controller = controller.clone();
                                EmptyState::new(
                                    AppIcon::Filter,
                                    i18n::string("trusted.page.no_matches_title"),
                                )
                                .description(i18n::string("trusted.page.no_matches"))
                                .size(EmptyStateSize::Compact)
                                .action(empty_state_tonal_action(
                                    "trusted-clear-filter",
                                    Some(AppIcon::Rotate),
                                    i18n::string("trusted.page.clear_filter"),
                                    cx,
                                    move |_, cx| {
                                        reset_controller.update(cx, |controller, cx| {
                                            controller.set_trusted_host_filter(
                                                TrustedHostFilter::All,
                                                cx,
                                            );
                                        });
                                    },
                                ))
                                .build_page()
                                .pb(space(layout.nav_clearance))
                                .into_any_element()
                            } else {
                                div()
                                    .size_full()
                                    .overflow_y_scrollbar()
                                    .child(
                                        div().px(space(ShellMetrics::CATALOG_INSET)).child(
                                            div()
                                                .w_full()
                                                .max_w(space(ShellMetrics::CONTENT_MAX_WIDTH))
                                                .mx_auto()
                                                .pb(space(12.0 + layout.nav_clearance))
                                                .child(
                                                    layout.grid(
                                                        "trusted-hosts-grid",
                                                        filtered
                                                            .into_iter()
                                                            .map(|view| {
                                                                let entry = &view.entry;
                                                                let id = format!(
                                                                    "{}-{}-{}",
                                                                    entry.host,
                                                                    entry.port,
                                                                    entry.fingerprint
                                                                );
                                                                (SharedString::from(id), view)
                                                            })
                                                            .collect(),
                                                        move |view, _| {
                                                            trusted_host_card(
                                                                controller.clone(),
                                                                view,
                                                            )
                                                            .into_any_element()
                                                        },
                                                    ),
                                                ),
                                        ),
                                    )
                                    .into_any_element()
                            }),
                    ),
            )
            .into_any_element()
    }

    /// The page's refresh command, docked into the bottom navigation bar.
    pub(in crate::ui) fn render_known_hosts_dock_action(
        &self,
        controller: Entity<Self>,
        cx: &App,
    ) -> gpui_kit::AnyElement {
        dock_icon_action_button(
            "known-hosts-refresh-fab",
            AppIcon::Rotate,
            i18n::string("trusted.actions.refresh"),
            true,
            cx,
            move |_, cx| {
                controller.update(cx, |controller, cx| {
                    controller.refresh_known_hosts_with_feedback(cx);
                });
            },
        )
        .into_any_element()
    }

    pub(in crate::ui) fn render_trusted_known_host_sidebar(
        &self,
        controller: Entity<Self>,
        window: &mut gpui_kit::Window,
    ) -> impl IntoElement {
        let entries = self.known_hosts_entries().clone();
        let profiles = self.catalog.profiles();
        let views = derive_trusted_known_hosts(&entries, &profiles);
        let path = self.store.path().display().to_string();

        let selected = self.selected_known_host();
        let selected = drawer_presentation(
            "known-host-details-selection",
            selected.is_some(),
            selected,
            window,
        );
        selected_trusted_host(&views, selected.as_ref())
            .map(|view| {
                trusted_detail_panel(controller, view, path, self.details_focus.clone())
                    .into_any_element()
            })
            .unwrap_or_else(|| {
                EmptyState::new(
                    AppIcon::FingerPrint,
                    i18n::string("trusted.details.empty_title"),
                )
                .description(i18n::string("trusted.details.empty_copy"))
                .size(EmptyStateSize::Panel)
                .build_page()
                .into_any_element()
            })
    }
}

fn detail_row(label: String, value: &str) -> gpui_kit::AnyElement {
    let material = miaominal_settings::current_theme().material;
    let roles = material.roles;
    let text_muted = crate::ui::theme::palette_tone_rgb(
        material.palettes.neutral_variant,
        if material.dark { 65 } else { 50 },
    );

    h_flex()
        .gap_3()
        .items_start()
        .child(
            div()
                .w(px(132.0))
                .text_size(miaominal_settings::FontSize::Input.scaled())
                .text_color(rgb(text_muted))
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(miaominal_settings::FontSize::Input.scaled())
                .line_height(miaominal_settings::scaled_line_height(18.0))
                .text_color(rgb(roles.on_surface))
                .child(value.to_string()),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known_host(host: &str, port: u16, algorithm: &str, fingerprint: &str) -> KnownHostEntry {
        KnownHostEntry {
            host: host.into(),
            port,
            algorithm: algorithm.into(),
            fingerprint: fingerprint.into(),
        }
    }

    fn profile(id: &str, name: &str, host: &str, port: u16) -> SessionProfile {
        let mut profile = SessionProfile::blank(id, 1);
        profile.name = name.into();
        profile.host = host.into();
        profile.port = port;
        profile.username = "root".into();
        profile
    }

    #[test]
    fn derives_linked_profiles_by_host_and_port() {
        let entries = vec![known_host("example.com", 22, "ssh-ed25519", "SHA256:a")];
        let sessions = vec![
            profile("one", "Production", "example.com", 22),
            profile("two", "Other", "example.com", 2222),
        ];

        let views = derive_trusted_known_hosts(&entries, &sessions);

        assert_eq!(views[0].linked_profiles.len(), 1);
        assert_eq!(views[0].linked_profiles[0].name, "Production");
        assert!(!views[0].is_orphaned());
    }

    #[test]
    fn marks_orphaned_and_duplicate_entries() {
        let entries = vec![
            known_host("example.com", 22, "ssh-ed25519", "SHA256:a"),
            known_host("example.com", 22, "rsa-sha2-512", "SHA256:b"),
        ];

        let views = derive_trusted_known_hosts(&entries, &[]);

        assert!(views[0].is_orphaned());
        assert_eq!(views[0].duplicate_count, 2);
        assert_eq!(views[1].duplicate_count, 2);
    }

    #[test]
    fn selected_host_requires_explicit_selection() {
        let entries = vec![known_host("example.com", 22, "ssh-ed25519", "SHA256:abc")];
        let views = derive_trusted_known_hosts(&entries, &[]);

        assert!(selected_trusted_host(&views, None).is_none());
        assert!(
            selected_trusted_host(
                &views,
                Some(&("example.com".into(), 22, "SHA256:abc".into()))
            )
            .is_some()
        );
    }
}
