use crate::ui::assets::AppIcon;
use crate::ui::components::CatalogLayout;
use crate::ui::components::animation::drawer_presentation;
use crate::ui::components::catalog_card::{self as card, CardSize, CatalogCard, Mark};
use crate::ui::components::dock::{self, DockedPanel};
use crate::ui::components::editor_drawer as drawer;
use crate::ui::components::empty_state::{EmptyState, empty_state_tonal_action};
use crate::ui::components::md3_select;
use crate::ui::components::shell_tokens::{ShellMetrics, space};
use crate::ui::components::{
    TextInputSurface, dock_action_button, field_label, icon_button, page_section_title,
    surface_text_editor_stack, surface_text_input, view_mode_switcher,
};
use crate::ui::features::snippets::SnippetsController;
use crate::ui::i18n;
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    Icon,
    menu::{DropdownMenu as _, PopupMenuItem},
};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, SharedString, Window, div, px, rgb};
use miaominal_core::snippet::SnippetRecord;

const SNIPPET_EDITOR_HEIGHT: f32 = 288.0;

fn script_icon() -> Icon {
    Icon::default().data(include_bytes!("../../../assets/script.svg"))
}

fn snippet_package_card(
    title: String,
    count: usize,
    selected: bool,
    size: CardSize,
    cx: &App,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let count_label = i18n::string_args(
        if count == 1 {
            "snippets.package_card.count_one"
        } else {
            "snippets.package_card.count_other"
        },
        &[("count", &count.to_string())],
    );
    let mark = Mark::package(&title);
    let hint = if selected {
        AppIcon::Check
    } else {
        AppIcon::Next
    };
    CatalogCard {
        id: format!("snippet-package-card-{title}").into(),
        size,
        selected,
        emblem: mark.emblem(Icon::new(AppIcon::Folder), size.emblem_size()),
        tooltip: format!("{title} · {count_label}"),
        title,
        badge: None,
        details: card::metadata().child(count_label),
    }
    .render(card::Tail::Indicator(hint), cx, on_click)
}

fn copy_script(owner: &Entity<SnippetsController>, script: String, cx: &mut App) {
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(script));
    owner.update(cx, |_, cx| {
        cx.emit(crate::ui::contracts::commands::AppCommand::Feedback(
            i18n::string("editor_drawer.copy"),
        ))
    });
}

fn snippet_command_card(
    controller: Entity<SnippetsController>,
    snippet: &SnippetRecord,
    selected: bool,
    size: CardSize,
    cx: &App,
    on_open: impl Fn(&mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let preview = snippet
        .script
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| i18n::string("snippets.preview.empty"));
    let title = snippet.description.clone();
    let tooltip = [
        title.as_str(),
        snippet.package.trim(),
        snippet.language.trim(),
        &preview,
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    let mark = Mark::package(&snippet.package);
    let item_id = if size.list() {
        format!("snippet-row-{}", snippet.id)
    } else {
        format!("snippet-card-{}", snippet.id)
    };
    let id = snippet.id.clone();
    let copy = {
        let controller = controller.clone();
        let id = id.clone();
        move |cx: &mut App| {
            let script = controller
                .read(cx)
                .snippets
                .borrow()
                .iter()
                .find(|s| s.id == id)
                .map(|s| s.script.clone());
            if let Some(script) = script {
                copy_script(&controller, script, cx)
            }
        }
    };
    let shortcut = card::action(
        format!("snippet-copy-{id}"),
        size,
        AppIcon::Copy,
        i18n::string("workspace.menu.copy"),
        true,
        cx,
    )
    .on_click({
        let copy = copy.clone();
        move |_, _, cx| copy(cx)
    });
    let open = on_open.clone();
    let more = card::more(&item_id, size, cx).dropdown_menu(move |menu, _, _| {
        let open = open.clone();
        let copy = copy.clone();
        let controller = controller.clone();
        let id = id.clone();
        menu.item(
            PopupMenuItem::new(i18n::string("snippets.editor.edit_title"))
                .on_click(move |_, w, cx| open(w, cx)),
        )
        .item(
            PopupMenuItem::new(i18n::string("workspace.menu.copy"))
                .on_click(move |_, _, cx| copy(cx)),
        )
        .separator()
        .item(
            PopupMenuItem::new(i18n::string("dialogs.snippet_delete.confirm")).on_click(
                move |_, _, cx| {
                    controller.update(cx, |owner, cx| owner.request_snippet_delete(&id, cx))
                },
            ),
        )
    });
    let actions = h_flex().gap(space(2.)).child(shortcut).child(more);
    CatalogCard {
        id: item_id.into(),
        size,
        selected,
        emblem: mark.emblem(script_icon(), size.emblem_size()),
        title,
        tooltip,
        badge: None,
        details: card::metadata().child(card::code(preview)),
    }
    .render(card::Tail::Actions(actions.into_any_element()), cx, on_open)
}

impl SnippetsController {
    pub(in crate::ui) fn render_snippets_page(
        &self,
        controller: Entity<Self>,
        on_open_existing: impl Fn(String, &mut Window, &mut App) + Clone + 'static,
        layout: CatalogLayout,
        cx: &App,
    ) -> gpui_kit::AnyElement {
        let catalog_view = self.catalog_view();
        let snippets = self.snippets();
        let editing_snippet_id = self.editing_snippet_id();
        let selected_package_filter = catalog_view.snippets_package_filter.as_deref();
        let mut package_summaries: Vec<_> = snippets
            .iter()
            .filter_map(|snippet| {
                let package = snippet.package.trim();
                (!package.is_empty()).then(|| package.to_string())
            })
            .collect();
        package_summaries.sort_by_key(|package| package.to_ascii_lowercase());
        package_summaries.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
        let package_summaries: Vec<_> = package_summaries
            .into_iter()
            .map(|package| {
                let count = snippets
                    .iter()
                    .filter(|snippet| snippet.package.eq_ignore_ascii_case(package.as_str()))
                    .count();
                (package, count)
            })
            .collect();

        let catalog_empty = snippets.is_empty();
        let mut visible_snippets: Vec<_> = snippets
            .into_iter()
            .filter(|snippet| {
                selected_package_filter
                    .is_none_or(|package| snippet.package.eq_ignore_ascii_case(package))
            })
            .collect();
        visible_snippets.sort_by(|left, right| {
            left.description
                .to_ascii_lowercase()
                .cmp(&right.description.to_ascii_lowercase())
                .then_with(|| left.id.cmp(&right.id))
        });

        let empty_results = visible_snippets.is_empty();
        if catalog_empty {
            return EmptyState::new(
                AppIcon::Notebook,
                i18n::string("snippets.empty.no_snippets_title"),
            )
            .side_icons(
                gpui_kit::assets::IconName::CodeXml,
                gpui_kit::assets::IconName::SquareTerminal,
            )
            .description(i18n::string("snippets.empty.no_snippets"))
            .size(layout.empty_state_size)
            .build_page()
            .pb(space(layout.nav_clearance))
            .into_any_element();
        }

        let has_groups = !package_summaries.is_empty();
        let header = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap_6()
            .px(space(ShellMetrics::CATALOG_INSET))
            .child(
                h_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .max_w(space(ShellMetrics::CONTENT_MAX_WIDTH))
                    .mx_auto()
                    .justify_between()
                    .child(page_section_title(i18n::string(if has_groups {
                        "snippets.page.packages"
                    } else {
                        "snippets.page.snippets"
                    })))
                    .child(view_mode_switcher(
                        "snippets-view-mode",
                        catalog_view.snippets_view_mode,
                        {
                            let controller = controller.clone();
                            move |mode, _, cx| {
                                controller.update(cx, |controller, cx| {
                                    controller.set_snippets_view_mode(mode, cx);
                                });
                            }
                        },
                    )),
            );

        let content = v_flex()
            .w_full()
            .min_w(px(0.0))
            .max_w(space(ShellMetrics::CONTENT_MAX_WIDTH))
            .mx_auto()
            .gap(space(18.))
            .when(empty_results, |content| content.h_full().min_h_0())
            .when(!empty_results, |content| content.pb(space(12.0)))
            .when(has_groups, |this| {
                this.child(
                    v_flex()
                        .w_full()
                        .min_w(px(0.0))
                        .gap_2()
                        .flex_shrink_0()
                        .text_size(miaominal_settings::FontSize::Input.scaled())
                        .child(
                            layout.cards(
                                "snippet-packages-grid",
                                catalog_view.snippets_view_mode,
                                package_summaries
                                    .into_iter()
                                    .map(|(package, count)| {
                                        let selected =
                                            selected_package_filter.is_some_and(|filter| {
                                                filter.eq_ignore_ascii_case(&package)
                                            });
                                        (
                                            SharedString::from(package.clone()),
                                            (package, count, selected),
                                        )
                                    })
                                    .collect(),
                                {
                                    let controller = controller.clone();
                                    move |(package, count, selected), size, cx| {
                                        let controller = controller.clone();
                                        snippet_package_card(
                                            package.clone(),
                                            count,
                                            selected,
                                            size,
                                            cx,
                                            move |_, cx| {
                                                controller.update(cx, |controller, cx| {
                                                    controller.toggle_snippets_package_filter(
                                                        package.clone(),
                                                        cx,
                                                    );
                                                });
                                            },
                                        )
                                        .into_any_element()
                                    }
                                },
                            ),
                        ),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .gap(space(8.))
                    .when(empty_results, |section| section.flex_1().min_h_0())
                    .when(has_groups, |section| {
                        section.child(page_section_title(i18n::string("snippets.page.snippets")))
                    })
                    .child(if visible_snippets.is_empty() {
                        let clear_controller = controller.clone();
                        EmptyState::new(
                            AppIcon::Folder,
                            i18n::string("snippets.empty.no_package_matches_title"),
                        )
                        .side_icons(AppIcon::Notebook, gpui_kit::assets::IconName::CodeXml)
                        .size(layout.empty_state_size)
                        .description(i18n::string("snippets.empty.no_package_matches"))
                        .action(empty_state_tonal_action(
                            "snippets-clear-package-filter",
                            Some(AppIcon::Rotate),
                            i18n::string("snippets.empty.clear_package_filter"),
                            cx,
                            move |_, cx| {
                                clear_controller.update(cx, |controller, cx| {
                                    controller.catalog_view.borrow_mut().snippets_package_filter =
                                        None;
                                    cx.notify();
                                });
                            },
                        ))
                        .build_page()
                        .h_auto()
                        .flex_1()
                        .min_h_0()
                        .into_any_element()
                    } else {
                        layout
                            .cards(
                                "snippets-grid",
                                catalog_view.snippets_view_mode,
                                visible_snippets
                                    .into_iter()
                                    .map(|s| (format!("snippet-layout-{}", s.id).into(), s))
                                    .collect(),
                                move |snippet, size, cx| {
                                    let on_open_existing = on_open_existing.clone();
                                    let id = snippet.id.clone();
                                    let editing = editing_snippet_id.as_ref() == Some(&id);
                                    snippet_command_card(
                                        controller.clone(),
                                        &snippet,
                                        editing,
                                        size,
                                        cx,
                                        move |window, cx| on_open_existing(id.clone(), window, cx),
                                    )
                                    .into_any_element()
                                },
                            )
                            .into_any_element()
                    }),
            );

        div()
            .size_full()
            .overflow_hidden()
            .child(
                v_flex()
                    .size_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .gap(space(8.))
                    .child(header)
                    .child(
                        div()
                            .id("snippets-collection-scroll")
                            .test_support()
                            .flex_1()
                            .min_w(px(0.0))
                            .min_h(px(0.0))
                            .child(
                                div().size_full().overflow_y_scrollbar().child(
                                    div()
                                        .px(space(ShellMetrics::CATALOG_INSET))
                                        .pb(space(layout.nav_clearance))
                                        .when(empty_results, |body| body.h_full())
                                        .child(content),
                                ),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// The page's create command, docked into the bottom navigation bar.
    pub(in crate::ui) fn render_snippets_dock_action(
        &self,
        cx: &App,
        on_open: impl Fn(&mut Window, &mut App) + 'static,
    ) -> gpui_kit::AnyElement {
        dock_action_button(
            "snippets-create-fab",
            i18n::string("snippets.editor.create_title"),
            cx,
            on_open,
        )
        .into_any_element()
    }

    pub(in crate::ui) fn render_snippets_editor_sidebar(
        &self,
        controller: Entity<Self>,
        on_save: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &App,
    ) -> DockedPanel {
        let roles = miaominal_settings::current_theme().material.roles;
        let (is_editing, revision) = drawer_presentation(
            "snippet-editor-mode",
            self.editor_open(),
            (
                self.selected_snippet().is_some(),
                self.editor_revision.get(),
            ),
            window,
        );
        let available_packages = Self::collect_available_snippet_packages(&self.snippets.borrow());
        let forms = self.snippets_forms();

        let more = is_editing.then(|| {
            let target = controller.clone();
            drawer::delete_action(
                "snippets-editor-delete",
                i18n::string("dialogs.snippet_delete.confirm"),
                move |cx| {
                    target.update(cx, |owner, cx| owner.request_selected_snippet_delete(cx));
                },
            )
        });
        let close = controller.clone();
        let package = self.snippet_package_value(cx);
        let header = drawer::header(
            Mark::package(&package).emblem(script_icon(), 44.),
            drawer::name(
                &forms.description_input,
                i18n::string("snippets.editor.action_description"),
            ),
            more.map(IntoElement::into_any_element),
            drawer::close_action(close),
        );
        let script = forms.script_input.clone();
        let copy = controller.clone();
        let busy = self.saving.get();
        let commands = dock::actions(vec![
            dock::button(
                "snippets-editor-copy",
                i18n::string("workspace.menu.copy"),
                Some(AppIcon::Copy),
                dock::Action::Secondary,
                window,
                cx,
                move |_, cx| {
                    let text = script.read(cx).value().to_string();
                    copy_script(&copy, text, cx);
                },
            )
            .into_any_element(),
            dock::cancel(
                "snippets-editor-cancel",
                i18n::string("snippets.editor.cancel"),
                busy,
                window,
                cx,
                drawer::close_action(controller.clone()),
            ),
            dock::button(
                "snippets-editor-save",
                i18n::string("snippets.editor.save"),
                Some(AppIcon::Check),
                dock::Action::Save { busy },
                window,
                cx,
                on_save,
            )
            .into_any_element(),
        ]);
        let packages = v_flex()
            .w_full()
            .gap_2()
            .child(field_label(i18n::string("snippets.editor.package"), false))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(
                        md3_select(&forms.package_select)
                            .large()
                            .w_full()
                            .rounded(px(14.0))
                            .border_0()
                            .bg(rgb(TextInputSurface::Editor.background()))
                            .cleanable(true)
                            .placeholder(if available_packages.is_empty() {
                                i18n::string("snippets.editor.no_existing_packages")
                            } else {
                                i18n::string("snippets.editor.select_existing_package")
                            })
                            .disabled(available_packages.is_empty()),
                    )
                    .child(icon_button(
                        AppIcon::Plus,
                        30.0,
                        99.0,
                        None,
                        None,
                        Some(roles.outline_variant),
                        {
                            let controller = controller.clone();
                            move |window, cx| {
                                controller.update(cx, |controller, cx| {
                                    controller.begin_new_snippet_package(window, cx);
                                });
                            }
                        },
                    )),
            )
            .when(forms.creating_new_package, |this| {
                this.child(
                    surface_text_input(&forms.package_input, TextInputSurface::Editor).large(),
                )
            });
        let contents = v_flex()
            .w_full()
            .gap_4()
            .child(surface_text_editor_stack(
                i18n::string("snippets.editor.script"),
                forms.script_input.clone(),
                SNIPPET_EDITOR_HEIGHT,
                TextInputSurface::Editor,
                true,
            ))
            .child(packages);
        let panel = drawer::frame(
            ("snippet-draft", revision as usize),
            header,
            drawer::scroll(contents),
            drawer::error_feedback(self.validation_error.borrow().clone()),
        )
        .id("snippets-editor-sidebar");
        DockedPanel::new(panel).with_action("snippet-editor", commands)
    }
}
