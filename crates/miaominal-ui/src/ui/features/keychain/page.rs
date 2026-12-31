use super::*;
use crate::ui::components::CatalogLayout;
use crate::ui::components::SegmentedSwitch;
use crate::ui::components::animation::drawer_presentation;
use crate::ui::components::catalog_card::{self as card, CardSize, CatalogCard, Mark};
use crate::ui::components::dock::{self, DockedPanel};
use crate::ui::components::empty_state::EmptyState;
use crate::ui::components::shell_tokens::{ShellMetrics, space};
use crate::ui::components::view_mode_switcher;
use crate::ui::{
    components::{editor_drawer as drawer, md3_spinner},
    i18n,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu};
use miaominal_core::keychain::{ManagedKeyGenerationAlgorithm, ManagedKeySource};

fn managed_key_source_label(source: ManagedKeySource) -> String {
    match source {
        ManagedKeySource::Generated => i18n::string("keychain.source.generated"),
        ManagedKeySource::Imported => i18n::string("keychain.source.imported"),
    }
}

fn build_managed_key_context_menu(
    menu: PopupMenu,
    entity: Entity<KeychainController>,
    rename_id: String,
    delete_id: String,
) -> PopupMenu {
    let rename_entity = entity.clone();
    let delete_entity = entity;

    menu.item(
        PopupMenuItem::new(i18n::string("keychain.menu.rename")).on_click(move |_, window, cx| {
            rename_entity.update(cx, |this, cx| {
                this.request_managed_key_rename(&rename_id, window, cx);
            });
        }),
    )
    .item(
        PopupMenuItem::new(i18n::string("keychain.menu.delete")).on_click(move |_, _, cx| {
            delete_entity.update(cx, |this, cx| {
                this.request_managed_key_delete(&delete_id, cx);
            });
        }),
    )
}

impl KeychainController {
    /// The managed key card's context menu, for a key shown outside this page.
    pub(in crate::ui) fn build_search_context_menu(
        &self,
        controller: Entity<Self>,
        menu: PopupMenu,
        key_id: &str,
    ) -> PopupMenu {
        if !self.managed_keys().iter().any(|key| key.id == key_id) {
            return menu;
        }
        build_managed_key_context_menu(menu, controller, key_id.to_owned(), key_id.to_owned())
    }
}

fn key_mark(source: ManagedKeySource) -> Mark {
    match source {
        ManagedKeySource::Generated => Mark::Primary,
        ManagedKeySource::Imported => Mark::Green,
    }
}

fn show_key(
    owner: &Entity<KeychainController>,
    id: &str,
    mode: KeychainEditorMode,
    window: &mut Window,
    cx: &mut App,
) {
    let current = owner.read(cx);
    if current.editor_mode == mode && current.editor_item_id.as_deref() == Some(id) {
        return;
    }
    let id = id.to_owned();
    drawer::guard(owner, window, cx, move |this, window, cx| {
        if mode == KeychainEditorMode::Deploy {
            return this.open_keychain_deploy_editor(&id, window, cx);
        }
        this.clear_keychain_inputs(window, cx);
        this.editor_mode = mode;
        this.editor_item_id = Some(id);
        this.editor_open = true;
        cx.emit(AppCommand::SidebarEditorStateChanged(Some(
            PageEditorSidebarKind::Keychain,
        )));
        cx.notify();
    });
}

fn managed_key_card(
    key: &ManagedKeyRecord,
    entity: Entity<KeychainController>,
    size: CardSize,
    cx: &App,
) -> impl IntoElement {
    let id = key.id.clone();
    let item_id = format!("managed-key-card-{id}");
    let mark = key_mark(key.source);
    let source = managed_key_source_label(key.source);
    let icon = match key.source {
        ManagedKeySource::Generated => AppIcon::Lock,
        ManagedKeySource::Imported => AppIcon::Upload,
    };
    let details = card::metadata()
        .child(card::reference(icon, source.clone()))
        .child(card::separator())
        .child(mark.chip(card::algorithm(&key.algorithm)));
    let deploy = card::action(
        format!("deploy-key-{id}"),
        size,
        AppIcon::Upload,
        i18n::string("keychain.deploy.title"),
        true,
        cx,
    )
    .on_click({
        let id = id.clone();
        let owner = entity.clone();
        move |_, w, cx| show_key(&owner, &id, KeychainEditorMode::Deploy, w, cx)
    });
    let menu = {
        let owner = entity.clone();
        let id = id.clone();
        move |menu: PopupMenu| {
            let deploy_id = id.clone();
            let deploy_owner = owner.clone();
            let menu = menu.item(
                PopupMenuItem::new(i18n::string("keychain.deploy.title")).on_click(
                    move |_, w, cx| {
                        show_key(&deploy_owner, &deploy_id, KeychainEditorMode::Deploy, w, cx)
                    },
                ),
            );
            build_managed_key_context_menu(menu, owner.clone(), id.clone(), id.clone())
        }
    };
    let dropdown = menu.clone();
    let more = card::more(&item_id, size, cx).dropdown_menu(move |m, _, _| dropdown(m));
    let actions = h_flex().gap(space(2.)).child(deploy).child(more);
    let owner = entity.read(cx);
    let selected = matches!(
        owner.editor_mode,
        KeychainEditorMode::Deploy | KeychainEditorMode::ManagedDetails
    ) && owner.editor_item_id.as_ref() == Some(&id);
    CatalogCard {
        id: item_id.into(),
        size,
        selected,
        emblem: mark.emblem(Icon::new(AppIcon::Key), size.emblem_size()),
        title: key.name.clone(),
        badge: None,
        details,
        tooltip: format!(
            "{} · {} · {} · {}",
            key.name,
            source,
            key.algorithm,
            i18n::string("keychain.card.os_keyring_badge")
        ),
    }
    .render(
        card::Tail::Actions(actions.into_any_element()),
        cx,
        move |w, cx| show_key(&entity, &id, KeychainEditorMode::ManagedDetails, w, cx),
    )
    .context_menu(move |m, _, _| menu(m))
}

// The Agent kind describes public keys vs certificates. The algorithm is the
// first field of the OpenSSH record, and only that field belongs in the chip.
fn agent_algorithm(identity: &miaominal_ssh::AgentIdentitySummary) -> &str {
    identity
        .serialized
        .split_whitespace()
        .next()
        .unwrap_or(&identity.kind)
}

fn agent_identity_card(
    identity: &miaominal_ssh::AgentIdentitySummary,
    entity: Entity<KeychainController>,
    size: CardSize,
    cx: &App,
) -> impl IntoElement {
    let id = identity.serialized.clone();
    let mark = Mark::Tertiary;
    let owner = entity.read(cx);
    let selected = owner.editor_mode == KeychainEditorMode::AgentDetails
        && owner.editor_item_id.as_ref() == Some(&id);
    CatalogCard {
        id: format!("agent-identity-card-{id}").into(),
        size,
        selected,
        emblem: mark.emblem(Icon::new(AppIcon::FingerPrint), size.emblem_size()),
        title: identity.label.clone(),
        badge: None,
        details: card::metadata()
            .child(card::reference(AppIcon::FingerPrint, "SSH Agent"))
            .child(card::separator())
            .child(mark.chip(card::algorithm(agent_algorithm(identity)))),
        tooltip: format!(
            "{} · {} · {} · {}",
            identity.label,
            identity.kind,
            agent_algorithm(identity),
            i18n::string("keychain.card.available_through_ssh_agent")
        ),
    }
    .render(card::Tail::Indicator(AppIcon::Lock), cx, move |w, cx| {
        show_key(&entity, &id, KeychainEditorMode::AgentDetails, w, cx)
    })
}

impl KeychainController {
    pub(in crate::ui) fn render_keychain_page(
        &self,
        entity: Entity<Self>,
        layout: CatalogLayout,
        _cx: &App,
    ) -> gpui_kit::AnyElement {
        let keychain_page_view = self.page_view;
        let selected_keychain_page_view_index = match keychain_page_view {
            KeychainPageView::ManagedKeys => 0,
            KeychainPageView::AgentIdentities => 1,
        };
        let show_managed_keys = keychain_page_view == KeychainPageView::ManagedKeys;
        let show_agent_identities = keychain_page_view == KeychainPageView::AgentIdentities;

        // Reserve equal space on both sides so the tabs stay on the catalog centerline.
        let inset = ShellMetrics::VIEW_MODE_INSET;
        let mode_width = 2. * ShellMetrics::VIEW_MODE_ITEM_WIDTH + 3. * inset;
        let gap = 8.;
        let available = layout.width - 2. * (mode_width + gap);
        let stacked = available < 260.;
        let tabs_width = if stacked { layout.width } else { available }.min(332.);
        let scaled = |value| miaominal_settings::scaled_font_size(value).as_f32();
        let tabs = SegmentedSwitch::new("keychain-view-tabs")
            .selected_index(selected_keychain_page_view_index)
            .width(scaled(tabs_width))
            .height(scaled(ShellMetrics::VIEW_MODE_ITEM_HEIGHT + 2. * inset))
            .padding(scaled(inset))
            .item(i18n::string("keychain.page.managed_keys"))
            .item(i18n::string("keychain.page.agent_identities"))
            .on_click({
                let entity = entity.clone();
                move |index, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.page_view = match index {
                            0 => KeychainPageView::ManagedKeys,
                            _ => KeychainPageView::AgentIdentities,
                        };
                        cx.notify();
                    });
                }
            });
        let mode = view_mode_switcher("keychain-view-mode", self.view_mode, {
            let owner = entity.clone();
            move |mode, _, cx| {
                owner.update(cx, |this, cx| {
                    this.view_mode = mode;
                    cx.notify()
                })
            }
        });
        let controls = if stacked {
            v_flex()
                .items_center()
                .child(tabs)
                .child(h_flex().w_full().justify_end().child(mode))
        } else {
            h_flex()
                .child(div().flex_1())
                .child(tabs)
                .child(h_flex().flex_1().justify_end().child(mode))
        };
        let header = v_flex()
            .w_full()
            .flex_shrink_0()
            .px(space(ShellMetrics::CATALOG_INSET))
            .child(
                controls
                    .w_full()
                    .max_w(space(ShellMetrics::CONTENT_MAX_WIDTH))
                    .mx_auto()
                    .gap(space(gap)),
            );

        let body = |content: AnyElement, empty: bool| {
            v_flex()
                .size_full()
                .min_h_0()
                .gap(space(if empty { 8. } else { 14. }))
                .when(empty, |column| column.pb(space(layout.nav_clearance)))
                .child(header)
                .child(div().flex_1().w_full().min_h_0().child(
                    crate::ui::components::ContentMotion::panel(
                        "keychain-content",
                        selected_keychain_page_view_index,
                        content,
                    ),
                ))
                .into_any_element()
        };
        if (show_managed_keys && self.managed_keys.is_empty())
            || (show_agent_identities && self.agent_identities.is_empty())
        {
            let empty = if show_managed_keys {
                EmptyState::new(
                    AppIcon::Key,
                    i18n::string("keychain.empty.no_managed_keys_title"),
                )
                .side_icons(AppIcon::Lock, gpui_kit::assets::IconName::ShieldCheck)
                .description(i18n::string("keychain.empty.no_managed_keys_copy"))
            } else {
                EmptyState::new(
                    gpui_kit::assets::IconName::User,
                    i18n::string("keychain.empty.no_agent_identities_title"),
                )
                .side_icons(AppIcon::Key, gpui_kit::assets::IconName::SquareTerminal)
                .description(i18n::string("keychain.empty.no_agent_identities_copy"))
            };
            return body(
                div()
                    .id("keychain-empty-region")
                    .test_support()
                    .size_full()
                    .child(empty.size(layout.empty_state_size).build_page())
                    .into_any_element(),
                true,
            );
        }

        let controller = entity.clone();
        let cards = if show_managed_keys {
            let mut items = self.managed_keys.iter().enumerate().collect::<Vec<_>>();
            items.sort_by_cached_key(|(_, item)| (item.name.to_ascii_lowercase(), &item.id));
            layout
                .cards(
                    "keychain-managed-grid",
                    self.view_mode,
                    items
                        .into_iter()
                        .map(|(index, item)| (SharedString::from(item.id.clone()), index))
                        .collect(),
                    move |index, size, cx| {
                        let item = &controller.read(cx).managed_keys[index];
                        managed_key_card(item, controller.clone(), size, cx).into_any_element()
                    },
                )
                .into_any_element()
        } else {
            let mut items = self.agent_identities.iter().enumerate().collect::<Vec<_>>();
            items.sort_by_cached_key(|(_, item)| {
                (item.label.to_ascii_lowercase(), &item.serialized)
            });
            layout
                .cards(
                    "keychain-agent-grid",
                    self.view_mode,
                    items
                        .into_iter()
                        .map(|(index, item)| (SharedString::from(item.serialized.clone()), index))
                        .collect(),
                    move |index, size, cx| {
                        let item = &controller.read(cx).agent_identities[index];
                        agent_identity_card(item, controller.clone(), size, cx).into_any_element()
                    },
                )
                .into_any_element()
        };
        let content = v_flex()
            .w_full()
            .min_w_0()
            .max_w(space(ShellMetrics::CONTENT_MAX_WIDTH))
            .mx_auto()
            .pb(space(12.0 + layout.nav_clearance))
            .child(cards);

        body(
            div()
                .size_full()
                .overflow_y_scrollbar()
                .child(div().px(space(ShellMetrics::CATALOG_INSET)).child(content))
                .into_any_element(),
            false,
        )
    }

    /// Refresh and create commands, docked into the bottom navigation bar.
    pub(in crate::ui) fn render_keychain_dock_action(
        &self,
        entity: Entity<Self>,
        cx: &App,
    ) -> AnyElement {
        h_flex()
            .gap(space(8.0))
            .child(dock_icon_action_button(
                "keychain-refresh-fab",
                AppIcon::Rotate,
                i18n::string("keychain.page.refresh"),
                false,
                cx,
                {
                    let entity = entity.clone();
                    move |_, cx| {
                        entity.update(cx, |this, cx| {
                            this.refresh_keychain_data(cx);
                        });
                    }
                },
            ))
            .child(dock_action_button(
                "keychain-create-fab",
                i18n::string("keychain.editor.title"),
                cx,
                move |window, cx| {
                    drawer::guard(
                        &entity,
                        window,
                        cx,
                        KeychainController::open_keychain_editor,
                    );
                },
            ))
            .into_any_element()
    }

    pub(in crate::ui) fn render_keychain_editor_sidebar(
        &self,
        entity: Entity<Self>,
        window: &mut gpui_kit::Window,
        cx: &App,
    ) -> DockedPanel {
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let text_muted = crate::ui::theme::palette_tone_rgb(
            material.palettes.neutral_variant,
            if material.dark { 65 } else { 50 },
        );
        let store_available = self.keychain_store.is_some();
        let generation_in_progress = self.generation_in_progress;
        let import_available = store_available && !generation_in_progress;
        let forms = &self.forms;
        let (mode, key_id) = drawer_presentation(
            "keychain-editor-mode",
            self.editor_open,
            (self.editor_mode, self.editor_item_id.clone()),
            window,
        );
        if matches!(
            mode,
            KeychainEditorMode::ManagedDetails | KeychainEditorMode::AgentDetails
        ) {
            return self.key_details(
                entity,
                mode,
                key_id.as_deref().unwrap_or_default(),
                window,
                cx,
            );
        }
        let is_deploy_mode = mode == KeychainEditorMode::Deploy;
        let deploy_in_progress = self.deploy_in_progress;
        let selected_deploy_key =
            key_id.and_then(|id| self.managed_keys.iter().find(|key| key.id == id));
        let deployable_profile_count = self
            .catalog
            .profiles()
            .iter()
            .filter(|profile| Self::keychain_profile_supports_deploy(profile))
            .count();

        let close = entity.clone();
        let name = if is_deploy_mode {
            drawer::title(
                selected_deploy_key
                    .map(|key| key.name.clone())
                    .unwrap_or_else(|| i18n::string("keychain.deploy.key_missing")),
            )
        } else {
            drawer::name(&forms.name_input, i18n::string("keychain.editor.key_name"))
        };
        let header = drawer::header(
            selected_deploy_key
                .map(|key| key_mark(key.source))
                .unwrap_or(Mark::Primary)
                .emblem(Icon::new(AppIcon::Key), 44.),
            name,
            selected_deploy_key
                .filter(|key| !key.public_key.trim().is_empty())
                .map(|key| {
                    let public_key = key.public_key.trim().to_owned();
                    let owner = entity.clone();
                    drawer::icon_action(
                        "keychain-copy-public",
                        AppIcon::Copy,
                        i18n::string("editor_drawer.copy_public"),
                    )
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                            public_key.clone(),
                        ));
                        owner.update(cx, |_, cx| {
                            cx.emit(AppCommand::Feedback(i18n::string(
                                "editor_drawer.copied_public",
                            )))
                        });
                    })
                    .into_any_element()
                }),
            drawer::close_action(close),
        );
        let key_details_section = v_flex()
            .gap_3()
            .when(!store_available, |section| {
                section.child(
                    drawer::subtitle(i18n::string("keychain.editor.storage_unavailable"))
                        .text_color(rgb(roles.error)),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(field_label(
                        i18n::string("keychain.editor.import_private_key_file"),
                        false,
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_2()
                            .child(
                                div().flex_1().min_w(px(0.0)).child(
                                    surface_text_input(
                                        &forms.import_path_input,
                                        TextInputSurface::Editor,
                                    )
                                    .large(),
                                ),
                            )
                            .child(icon_button(
                                AppIcon::Folder,
                                30.0,
                                10.0,
                                None,
                                None,
                                Some(roles.outline_variant),
                                {
                                    let entity = entity.clone();
                                    move |window, cx| {
                                        if !store_available {
                                            return;
                                        }

                                        entity.update(cx, |this, cx| {
                                            this.open_import_file_picker(window, cx);
                                        });
                                    }
                                },
                            )),
                    )
                    .child(
                        div()
                            .text_size(miaominal_settings::FontSize::Body.scaled())
                            .line_height(miaominal_settings::scaled_line_height(18.0))
                            .text_color(rgb(text_muted))
                            .child(i18n::string("keychain.editor.choose_private_key_file_copy")),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(field_label(
                        i18n::string("keychain.editor.or_paste_private_key"),
                        false,
                    ))
                    .child(surface_text_editor(
                        &forms.import_private_key_input,
                        114.0,
                        TextInputSurface::Editor,
                    )),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(field_label(
                        i18n::string("keychain.editor.or_paste_public_key"),
                        false,
                    ))
                    .child(surface_text_editor(
                        &forms.import_public_key_input,
                        114.0,
                        TextInputSurface::Editor,
                    )),
            )
            .child(surface_secret_text_input_stack(
                i18n::string("keychain.editor.import_passphrase"),
                forms.import_passphrase_input.clone(),
                SecretTextInputStackOptions {
                    surface: TextInputSurface::Editor,
                    size: gpui_kit::component::Size::Large,
                    required: false,
                    disabled: self.generation_in_progress,
                    trailing: None,
                    reveal_icon: if self.import_passphrase_visible() {
                        AppIcon::EyeOff
                    } else {
                        AppIcon::Eye
                    },
                },
                {
                    let entity = entity.clone();
                    move |window, cx| {
                        entity.update(cx, |this, cx| {
                            this.toggle_import_passphrase_visibility(window, cx);
                        });
                    }
                },
            ));

        let deploy_profile_select = md3_select(&forms.deploy_profile_select)
            .large()
            .w_full()
            .rounded(px(14.0))
            .border_0()
            .bg(rgb(TextInputSurface::Editor.background()))
            .icon(IconName::Search)
            .cleanable(true)
            .search_placeholder(i18n::string("keychain.deploy.search_profiles"))
            .placeholder(if deployable_profile_count == 0 {
                i18n::string("keychain.deploy.no_profiles")
            } else {
                i18n::string("keychain.deploy.select_profile")
            });

        let deploy_section = v_flex()
            .gap_3()
            .when_some(selected_deploy_key, |section, key| {
                section.child(drawer::line(
                    managed_key_source_label(key.source),
                    key.algorithm.clone(),
                ))
            })
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(field_label(i18n::string("keychain.deploy.profile"), true))
                    .child(deploy_profile_select)
                    .when(deployable_profile_count == 0, |this| {
                        this.child(
                            div()
                                .text_size(miaominal_settings::FontSize::Body.scaled())
                                .line_height(miaominal_settings::scaled_line_height(18.0))
                                .text_color(rgb(text_muted))
                                .child(i18n::string("keychain.deploy.no_profiles_copy")),
                        )
                    }),
            )
            .child(surface_text_input_stack(
                i18n::string("keychain.deploy.location"),
                forms.deploy_location_input.clone(),
                TextInputSurface::Editor,
                true,
            ))
            .child(surface_text_input_stack(
                i18n::string("keychain.deploy.filename"),
                forms.deploy_filename_input.clone(),
                TextInputSurface::Editor,
                true,
            ))
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_size(miaominal_settings::FontSize::Body.scaled())
                            .text_color(rgb(roles.on_surface_variant))
                            .child(i18n::string("keychain.deploy.command")),
                    )
                    .child(surface_text_editor(
                        &forms.deploy_command_input,
                        132.0,
                        TextInputSurface::Editor,
                    ))
                    .child(
                        div()
                            .text_size(miaominal_settings::FontSize::Body.scaled())
                            .line_height(miaominal_settings::scaled_line_height(18.0))
                            .text_color(rgb(text_muted))
                            .child(i18n::string("keychain.deploy.command_copy")),
                    ),
            );

        let generate_disabled = !store_available || generation_in_progress;
        let generate_button = dock::button(
            "keychain-editor-footer-generate",
            i18n::string(if generation_in_progress {
                "keychain.editor.generating"
            } else {
                "keychain.editor.generate_key"
            }),
            Some(AppIcon::Key),
            dock::Action::Secondary,
            window,
            cx,
            |_, _| {},
        )
        .disabled(generate_disabled)
        .opacity(if generate_disabled { 0.38 } else { 1.0 })
        .when(!dock::compact(window, dock::Action::Secondary), |button| {
            button.child(Icon::new(IconName::ChevronDown).xsmall())
        })
        .dropdown_menu({
            let menu_entity = entity.clone();
            move |menu, _, _| {
                let ed25519_entity = menu_entity.clone();
                let rsa_entity = menu_entity.clone();
                menu.min_w(220.0)
                    .item(
                        PopupMenuItem::new(i18n::string("keychain.editor.generate_ed25519"))
                            .on_click(move |_, window, cx| {
                                ed25519_entity.update(cx, |this, cx| {
                                    this.generate_managed_key(
                                        ManagedKeyGenerationAlgorithm::Ed25519,
                                        window,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new(i18n::string("keychain.editor.generate_rsa_4096"))
                            .on_click(move |_, window, cx| {
                                rsa_entity.update(cx, |this, cx| {
                                    this.generate_managed_key(
                                        ManagedKeyGenerationAlgorithm::Rsa4096,
                                        window,
                                        cx,
                                    );
                                });
                            }),
                    )
            }
        });

        let import_actions = dock::actions(vec![
            generate_button.into_any_element(),
            dock::button(
                "keychain-editor-footer-cancel",
                i18n::string("dialogs.common.cancel"),
                None,
                dock::Action::Secondary,
                window,
                cx,
                drawer::close_action(entity.clone()),
            )
            .into_any_element(),
            dock::button(
                "keychain-editor-footer-import",
                i18n::string("keychain.editor.import_key"),
                Some(AppIcon::Upload),
                dock::Action::Primary,
                window,
                cx,
                {
                    let entity = entity.clone();
                    move |window, cx| {
                        if !import_available {
                            return;
                        }

                        entity.update(cx, |this, cx| {
                            this.import_managed_key(window, cx);
                        });
                    }
                },
            )
            .disabled(!import_available)
            .opacity(if import_available { 1.0 } else { 0.38 })
            .into_any_element(),
        ]);

        let deploy_actions = dock::actions(vec![
            dock::button(
                "keychain-deploy-footer-cancel",
                i18n::string("dialogs.common.cancel"),
                None,
                dock::Action::Secondary,
                window,
                cx,
                drawer::close_action(entity.clone()),
            )
            .into_any_element(),
            if deploy_in_progress {
                div()
                    .id("keychain-editor-footer-deploy-spinner")
                    .min_w(space(36.0))
                    .min_h(space(ShellMetrics::EDITOR_ACTION_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(md3_spinner(18.0))
                    .into_any_element()
            } else {
                let deploy_disabled =
                    selected_deploy_key.is_none() || deployable_profile_count == 0;
                dock::button(
                    "keychain-editor-footer-deploy",
                    i18n::string("keychain.deploy.deploy_button"),
                    Some(AppIcon::Upload),
                    dock::Action::Primary,
                    window,
                    cx,
                    {
                        let entity = entity.clone();
                        move |_, cx| {
                            entity.update(cx, |this, cx| {
                                this.deploy_managed_key(cx);
                            });
                        }
                    },
                )
                .disabled(deploy_disabled)
                .opacity(if deploy_disabled { 0.38 } else { 1.0 })
                .into_any_element()
            },
        ]);

        let (body, commands) = if is_deploy_mode {
            (deploy_section, deploy_actions)
        } else {
            (key_details_section, import_actions)
        };
        let panel = drawer::frame(
            gpui_kit::SharedString::from(
                selected_deploy_key
                    .map(|key| format!("deploy-{}", key.id))
                    .unwrap_or_else(|| "import-key".into()),
            ),
            header,
            drawer::scroll(body),
            drawer::error_feedback(self.editor_error.clone()),
        )
        .id("keychain-editor-sidebar")
        .test_support();
        DockedPanel::new(panel).with_action(
            if is_deploy_mode {
                "key-deploy"
            } else {
                "key-import"
            },
            commands,
        )
    }

    fn key_details(
        &self,
        entity: Entity<Self>,
        mode: KeychainEditorMode,
        id: &str,
        window: &gpui_kit::Window,
        cx: &App,
    ) -> DockedPanel {
        let mut commands = Vec::new();
        let mut body = v_flex().gap(space(12.));
        let (mark, glyph, title) = if let Some(key) = self
            .managed_keys
            .iter()
            .find(|k| mode == KeychainEditorMode::ManagedDetails && k.id == id)
        {
            body = body
                .child(drawer::line(
                    i18n::string("keychain.card.source"),
                    managed_key_source_label(key.source),
                ))
                .child(drawer::line(
                    i18n::string("keychain.card.storage"),
                    i18n::string("keychain.card.os_keyring_badge"),
                ));
            let owner = entity.clone();
            let rename_id = id.to_owned();
            commands.push(
                dock::button(
                    "key-detail-rename",
                    i18n::string("keychain.menu.rename"),
                    Some(AppIcon::Edit),
                    dock::Action::Secondary,
                    window,
                    cx,
                    move |w, cx| {
                        owner.update(cx, |this, cx| {
                            this.request_managed_key_rename(&rename_id, w, cx)
                        })
                    },
                )
                .into_any_element(),
            );

            let owner = entity.clone();
            let deploy_id = id.to_owned();
            commands.push(
                dock::button(
                    "key-detail-deploy",
                    i18n::string("keychain.deploy.deploy_button"),
                    Some(AppIcon::Upload),
                    dock::Action::Primary,
                    window,
                    cx,
                    move |w, cx| show_key(&owner, &deploy_id, KeychainEditorMode::Deploy, w, cx),
                )
                .into_any_element(),
            );
            (key_mark(key.source), AppIcon::Key, key.name.clone())
        } else if let Some(agent) = self
            .agent_identities
            .iter()
            .find(|a| mode == KeychainEditorMode::AgentDetails && a.serialized == id)
        {
            let comment = if agent.comment.trim().is_empty() {
                i18n::string("keychain.card.no_comment")
            } else {
                agent.comment.clone()
            };
            body = body
                .child(drawer::line(i18n::string("keychain.card.comment"), comment))
                .child(drawer::subtitle(i18n::string(
                    "keychain.card.available_through_ssh_agent",
                )));
            (Mark::Tertiary, AppIcon::FingerPrint, agent.label.clone())
        } else {
            (
                Mark::Unlinked,
                AppIcon::Key,
                i18n::string("keychain.card.unavailable"),
            )
        };
        if commands.is_empty() {
            commands.push(
                dock::button(
                    "key-detail-close",
                    i18n::string("editor_drawer.close"),
                    None,
                    dock::Action::Primary,
                    window,
                    cx,
                    drawer::close_action(entity.clone()),
                )
                .into_any_element(),
            );
        }
        let delete = (mode == KeychainEditorMode::ManagedDetails
            && self.managed_keys.iter().any(|key| key.id == id))
        .then(|| {
            let owner = entity.clone();
            let id = id.to_owned();
            drawer::delete_action(
                "key-detail-delete",
                i18n::string("keychain.menu.delete"),
                move |cx| {
                    owner.update(cx, |this, cx| this.request_managed_key_delete(&id, cx));
                },
            )
            .into_any_element()
        });
        let header = drawer::header(
            mark.emblem(Icon::new(glyph), 44.),
            drawer::title(title),
            delete,
            drawer::close_action(entity),
        );
        let panel = drawer::frame(
            SharedString::from(format!("key-detail-{id}")),
            header,
            drawer::scroll(body),
            None,
        )
        .id("keychain-editor-sidebar")
        .test_support();
        DockedPanel::new(panel).with_action("key-detail", dock::actions(commands))
    }
}
