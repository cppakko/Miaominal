//! Search owns matching, input, selection and focus; Shell supplies sanitized data.
use crate::ui::assets::AppIcon;
use crate::ui::components::button::{Button, HoverSurface};
use crate::ui::components::{
    HintedInput,
    animation::{CONTAINER_TRANSITION_DURATION, VisibilityMotion},
    forms::{new_input_state, set_input_value},
    shell_tokens::{ShellColors, ShellMetrics, ShellTypography, space},
    tokens::color_with_alpha,
};
use crate::ui::contracts::search::SearchKind;
use crate::ui::contracts::search::{SearchEntry, SearchTarget};
use crate::ui::i18n;
use gpui_kit::base::IndexPath;
use gpui_kit::component::{
    ElementExt as _, FocusTrapElement as _, Icon, IconName,
    command::{Command, CommandEntry, CommandGroup, CommandItem, CommandState},
    input::{InputEvent, InputState},
    menu::{ContextMenuExt as _, PopupMenu},
};
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, Focusable as _, InteractiveElement as _,
    IntoElement, MouseButton, Pixels, Render, SharedString, Styled as _, Subscription,
    TestSupportExt as _, WeakEntity, Window, div, prelude::*, px, rgb,
};
use miaominal_settings::theme::Md3Roles;
use std::{cell::Cell, rc::Rc};

pub(in crate::ui) enum SearchEvent {
    QueryChanged(String),
    Activate(SearchTarget),
}
/// Builds the context menu of one result; the owner of the target's actions supplies it.
pub(in crate::ui) type SearchContextMenuBuilder =
    Rc<dyn Fn(&SearchTarget, PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;
pub(in crate::ui) struct SearchView {
    input: Entity<InputState>,
    command_state: Entity<CommandState>,
    entries: Vec<SearchEntry>,
    results: Vec<SearchEntry>,
    query: String,
    open: bool,
    motion: Cell<VisibilityMotion>,
    card_height: Rc<Cell<Pixels>>,
    suppress_next_focus: bool,
    context_menu_builder: Option<SearchContextMenuBuilder>,
    context_menu: Option<WeakEntity<PopupMenu>>,
    _subscriptions: Vec<Subscription>,
}
impl EventEmitter<SearchEvent> for SearchView {}

fn matching_entries(entries: &[SearchEntry], query: &str, recent_limit: usize) -> Vec<SearchEntry> {
    let mut results: Vec<_> = entries
        .iter()
        .filter(|entry| {
            if query.trim().is_empty() {
                entry.recent().is_some()
            } else {
                entry.matches(query)
            }
        })
        .cloned()
        .collect();
    if query.trim().is_empty() {
        results.sort_by_key(|entry| std::cmp::Reverse(entry.recent()));
        results.truncate(recent_limit);
    } else {
        results.sort_by(|a, b| {
            a.kind()
                .cmp(&b.kind())
                .then_with(|| a.title().to_lowercase().cmp(&b.title().to_lowercase()))
                .then_with(|| a.id().cmp(b.id()))
        });
    }
    results
}
impl SearchView {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = new_input_state(i18n::string("search.placeholder"), "", false, window, cx);
        let command_state = cx.new(|cx| CommandState::new(window, cx));
        let subscription = cx.subscribe_in(&input, window, |this, input, event, _, cx| {
            match event {
                InputEvent::Change => {
                    let value = input.read(cx).value().to_string();
                    if value != this.query {
                        this.query = value.clone();
                        this.refresh();
                        this.open = true;
                        cx.emit(SearchEvent::QueryChanged(value));
                    }
                }
                InputEvent::Focus => {
                    if this.suppress_next_focus {
                        this.suppress_next_focus = false;
                    } else {
                        this.open = true;
                    }
                }
                _ => {}
            }
            cx.notify();
        });
        Self {
            input,
            command_state,
            entries: Vec::new(),
            results: Vec::new(),
            query: String::new(),
            open: false,
            motion: Cell::default(),
            card_height: Rc::default(),
            suppress_next_focus: false,
            context_menu_builder: None,
            context_menu: None,
            _subscriptions: vec![subscription],
        }
    }
    pub(in crate::ui) fn set_context_menu_builder(&mut self, builder: SearchContextMenuBuilder) {
        self.context_menu_builder = Some(builder);
    }
    /// Whether a result's context menu currently owns keyboard focus.
    #[cfg(test)]
    fn context_menu_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        self.context_menu
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .is_some_and(|menu| {
                let focus = menu.focus_handle(cx);
                focus.is_focused(window) || focus.contains_focused(window, cx)
            })
    }
    /// Closes the results and leaves the input unfocused. The blur is deferred
    /// so focus a closing menu hands back to the input is released as well,
    /// while focus that moved elsewhere (a dialog, another field) is kept.
    pub(in crate::ui) fn release_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        let input = self.input.clone();
        window.defer(cx, move |window, cx| {
            if input.focus_handle(cx).is_focused(window) {
                window.blur(cx);
            }
        });
        cx.notify();
    }
    fn refresh(&mut self) {
        self.results = matching_entries(
            &self.entries,
            &self.query,
            miaominal_settings::current_settings().recent_connections_count as usize,
        );
    }
    pub(in crate::ui) fn set_entries(&mut self, entries: Vec<SearchEntry>) {
        self.entries = entries;
        self.refresh();
    }
    pub(in crate::ui) fn load_query(
        &mut self,
        query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open = false;
        self.motion.take();
        self.query = query.clone();
        set_input_value(&self.input, query, window, cx);
        self.refresh();
        cx.notify();
    }
    pub(in crate::ui) fn refresh_locale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::ui::components::forms::set_input_placeholder(
            &self.input,
            i18n::string("search.placeholder"),
            window,
            cx,
        );
    }
    pub(in crate::ui) fn is_open(&self) -> bool {
        self.open
    }
    /// The shell scrim and the results card follow the same reversible timeline.
    pub(in crate::ui) fn results_visibility(&self, window: &Window, cx: &gpui_kit::App) -> f32 {
        let mut motion = self.motion.get();
        let visibility = motion.sample(
            self.open,
            CONTAINER_TRANSITION_DURATION,
            cx.background_executor().now(),
            cx.reduce_motion(),
        );
        self.motion.set(motion);
        if motion.is_animating() {
            window.request_animation_frame();
        }
        visibility
    }

    pub(in crate::ui) fn results_mounted(&self) -> bool {
        self.open
            || self
                .motion
                .get()
                .visibility(CONTAINER_TRANSITION_DURATION)
                .is_some()
    }

    pub(in crate::ui) fn dismiss(
        &mut self,
        restore_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if restore_focus {
            self.suppress_next_focus = !self.input.focus_handle(cx).is_focused(window);
            self.input.update(cx, |input, cx| input.focus(window, cx));
        } else {
            // Leaving the management page unmounts the entire search surface.
            self.motion.take();
        }
        self.open = false;
        cx.notify();
    }
}
const SEARCH_CARD_RADIUS: f32 = ShellMetrics::SEARCH_HEIGHT / 2.0;

#[derive(Clone, Copy)]
struct SearchSurfaceTheme {
    colors: ShellColors,
    roles: Md3Roles,
    dark: bool,
}

impl SearchSurfaceTheme {
    fn current() -> Self {
        let material = miaominal_settings::current_theme().material;
        Self {
            colors: ShellColors::current(),
            roles: material.roles,
            dark: material.dark,
        }
    }

    fn item_icon_tile_bg(&self, selected: bool) -> gpui_kit::Hsla {
        if selected {
            self.colors.primary
        } else {
            color_with_alpha(self.roles.primary, if self.dark { 0x2E } else { 0x22 }).into()
        }
    }
}

fn render_search_input_region(
    input: Entity<InputState>,
    query: String,
    open: bool,
    focused: bool,
    surface: SearchSurfaceTheme,
    rem_size: Pixels,
    owner: WeakEntity<SearchView>,
) -> AnyElement {
    let colors = surface.colors;
    let caret_inset = space(4.0).to_pixels(rem_size);
    let input_view = HintedInput::new(&input)
        .appearance(false)
        .text_metrics(
            miaominal_settings::scaled_font_size(ShellTypography::TITLE_SIZE),
            miaominal_settings::scaled_line_height(ShellTypography::TITLE_LINE_HEIGHT),
        )
        .hint_left(caret_inset)
        .hint_color(colors.muted)
        .h(space(ShellMetrics::SEARCH_HEIGHT))
        .w_full()
        .p_0()
        .px(caret_inset);

    let owner_for_open = owner.clone();
    let region = div()
        .id("search-input-region")
        .capture_any_mouse_down(move |event, window, cx| {
            if event.button == MouseButton::Left {
                owner_for_open
                    .update(cx, |search, cx| {
                        search.open = true;
                        if !search.input.focus_handle(cx).is_focused(window) {
                            search.suppress_next_focus = false;
                            search.input.update(cx, |input, cx| input.focus(window, cx));
                        }
                        cx.notify();
                    })
                    .ok();
            }
        })
        .h(space(ShellMetrics::SEARCH_HEIGHT))
        .w_full()
        .relative()
        .px(space(14.0))
        .flex()
        .items_center()
        .gap(space(8.0))
        .child(
            Icon::new(IconName::Search)
                .size(space(20.0))
                .text_color(if open || focused {
                    colors.primary
                } else {
                    colors.muted
                }),
        )
        .child(div().flex_1().min_w_0().child(input_view))
        .when(!query.is_empty(), |region| {
            let owner = owner.clone();
            region.child(
                Button::new("search-clear")
                    .ghost()
                    .rounded_full()
                    .p_0()
                    .size(space(32.0))
                    .text_color(colors.muted)
                    .tooltip(i18n::string("search.clear"))
                    .accessibility_label(i18n::string("search.clear"))
                    .child(Icon::new(IconName::Close).size(space(18.0)))
                    .on_click(move |_, window, cx| {
                        owner
                            .update(cx, |search, cx| {
                                set_input_value(&search.input, "", window, cx);
                                search.input.update(cx, |input, cx| input.focus(window, cx));
                            })
                            .ok();
                    }),
            )
        });

    if open {
        region.test_support().into_any_element()
    } else {
        HoverSurface::new(region.rounded_full(), colors.card, colors.hover).into_any_element()
    }
}

impl SearchView {
    fn activate(&mut self, target: SearchTarget, cx: &mut Context<Self>) {
        // Ignore late confirmations from a result still mounted during its exit animation.
        if self.open {
            self.open = false;
            cx.emit(SearchEvent::Activate(target));
            cx.notify();
        }
    }

    fn command_item(
        &self,
        entry: &SearchEntry,
        path: IndexPath,
        surface: SearchSurfaceTheme,
        command_state: Entity<CommandState>,
        selection: Rc<Cell<Option<IndexPath>>>,
        owner: WeakEntity<SearchView>,
    ) -> CommandItem {
        let colors = surface.colors;
        let id = entry.id().to_owned();
        let title = entry.title().to_owned();
        let category = entry.category().to_owned();
        let kind = entry.kind();
        let target = entry.target().clone();
        let rdp = entry.remote_desktop().cloned();
        let vnc = entry.vnc().cloned();
        let prefer_vnc = matches!(entry.default_target(&self.query), SearchTarget::Vnc(_));
        let prefer_rdp = matches!(entry.default_target(&self.query), SearchTarget::Rdp(_));
        let menu_target = target.clone();
        let menu_builder = self.context_menu_builder.clone();
        let menu_owner = owner.clone();
        CommandItem::new()
            .label(title.clone())
            .keywords([category.clone()])
            .child(move |window, _cx| {
                let title = title.clone();
                let category = category.clone();
                let menu_target = menu_target.clone();
                let selected = selection.get() == Some(path);
                let foreground = if selected {
                    colors.on_primary_container
                } else {
                    colors.foreground
                };
                let muted = if selected {
                    colors.on_primary_container.opacity(0.78)
                } else {
                    colors.muted
                };
                let compact =
                    f32::from(window.viewport_size().width) / f32::from(window.rem_size()) < 36.0;
                let action = |key: &str,
                              label: String,
                              destination: SearchTarget,
                              primary: bool| {
                    let owner = owner.clone();
                    let highlighted = primary && selected;
                    Button::new(SharedString::from(format!("search-{key}:{id}")))
                        .ghost()
                        .rounded_full()
                        .h(space(30.0))
                        .px(space(10.0))
                        .flex_shrink_0()
                        .bg(if highlighted {
                            colors.primary
                        } else {
                            colors.chip
                        })
                        .text_color(if highlighted {
                            colors.on_primary
                        } else {
                            colors.foreground
                        })
                        .accessibility_label(format!("{label} · {title}"))
                        .child(div().text_size(space(12.0)).child(label))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            owner
                                .update(cx, |search, cx| search.activate(destination.clone(), cx))
                                .ok();
                        })
                };
                let trailing = if let Some(rdp) = rdp.as_ref() {
                    let label = if compact || vnc.is_some() {
                        "RDP".to_owned()
                    } else {
                        i18n::string("rdp.title")
                    };
                    gpui_kit::component::h_flex()
                        .gap(space(6.0))
                        .flex_shrink_0()
                        .child(action(
                            "ssh",
                            "SSH".to_owned(),
                            target.clone(),
                            !prefer_rdp && !prefer_vnc,
                        ))
                        .child(action("rdp", label, rdp.clone(), prefer_rdp))
                        .when_some(vnc.clone(), |row, vnc| {
                            row.child(action("vnc", "VNC".to_owned(), vnc, prefer_vnc))
                        })
                        .into_any_element()
                } else {
                    Icon::new(AppIcon::Next)
                        .size(space(16.0))
                        .text_color(if selected {
                            colors.on_primary_container
                        } else {
                            colors.muted.opacity(0.65)
                        })
                        .into_any_element()
                };
                let command_state_for_right_click = command_state.clone();
                let menu_builder = menu_builder.clone();
                let menu_owner = menu_owner.clone();
                div()
                    .id(SharedString::from(format!("search-result:{id}")))
                    .test_support()
                    .w_full()
                    .px(space(4.0))
                    .py(space(4.0))
                    .capture_any_mouse_down(move |event: &gpui_kit::MouseDownEvent, window, cx| {
                        if event.button == MouseButton::Right {
                            let command_state = command_state_for_right_click.clone();
                            window.defer(cx, move |window, cx| {
                                command_state.update(cx, |state, cx| {
                                    state.set_selected_index(Some(path), window, cx);
                                });
                            });
                            window.prevent_default();
                        }
                    })
                    .context_menu(move |menu, window, cx| {
                        let Some(builder) = menu_builder.as_ref() else {
                            return menu;
                        };
                        let menu_handle = cx.weak_entity();
                        menu_owner
                            .update(cx, |search, _| search.context_menu = Some(menu_handle))
                            .ok();
                        builder(&menu_target, menu, window, cx)
                    })
                    .child(
                        gpui_kit::component::h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap(space(12.0))
                            .text_color(foreground)
                            .child(
                                div()
                                    .size(space(36.0))
                                    .flex_shrink_0()
                                    .rounded(space(10.0))
                                    .bg(surface.item_icon_tile_bg(selected))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new(match kind {
                                            SearchKind::Host => AppIcon::Computer,
                                            SearchKind::Key => AppIcon::Key,
                                            SearchKind::Forward => AppIcon::Forward,
                                            SearchKind::Snippet => AppIcon::Notebook,
                                            SearchKind::Trust => AppIcon::FingerPrint,
                                            SearchKind::Setting => AppIcon::Settings,
                                        })
                                        .size(space(18.0))
                                        .text_color(
                                            if selected {
                                                colors.on_primary
                                            } else {
                                                colors.primary
                                            },
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .items_start()
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(space(ShellTypography::TITLE_SIZE))
                                            .line_height(space(ShellTypography::TITLE_LINE_HEIGHT))
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(space(ShellTypography::SUPPORTING_SIZE))
                                            .line_height(space(
                                                ShellTypography::SEARCH_CATEGORY_LINE_HEIGHT,
                                            ))
                                            .text_color(muted)
                                            .when(rdp.is_some(), |line| {
                                                line.font_family(
                                                    miaominal_settings::terminal_font_family(),
                                                )
                                            })
                                            .child(category),
                                    ),
                            )
                            .child(trailing),
                    )
                    .into_any_element()
            })
    }

    fn command_entries(
        &self,
        surface: SearchSurfaceTheme,
        command_state: Entity<CommandState>,
        selection: Rc<Cell<Option<IndexPath>>>,
        owner: WeakEntity<SearchView>,
    ) -> (Vec<CommandEntry>, Vec<(IndexPath, SearchTarget)>) {
        let recent = self.query.trim().is_empty();
        let mut targets = Vec::new();
        let mut entries = Vec::new();
        if recent {
            let items = self.results.iter().enumerate().map(|(row, entry)| {
                let path = IndexPath::new(row).section(0);
                targets.push((path, entry.default_target(&self.query).clone()));
                self.command_item(
                    entry,
                    path,
                    surface,
                    command_state.clone(),
                    selection.clone(),
                    owner.clone(),
                )
            });
            entries.push(
                CommandGroup::new()
                    .label(format!(
                        "{} · {}",
                        i18n::string("search.recent"),
                        self.results.len()
                    ))
                    .items(items)
                    .into(),
            );
        } else {
            let kinds = self.results.iter().map(SearchEntry::kind).fold(
                Vec::<SearchKind>::new(),
                |mut kinds, kind| {
                    if !kinds.contains(&kind) {
                        kinds.push(kind);
                    }
                    kinds
                },
            );
            for (section, kind) in kinds.into_iter().enumerate() {
                let matching = self.results.iter().filter(|entry| entry.kind() == kind);
                let count = matching.clone().count();
                let items = matching.enumerate().map(|(row, entry)| {
                    let path = IndexPath::new(row).section(section);
                    targets.push((path, entry.default_target(&self.query).clone()));
                    self.command_item(
                        entry,
                        path,
                        surface,
                        command_state.clone(),
                        selection.clone(),
                        owner.clone(),
                    )
                });
                entries.push(
                    CommandGroup::new()
                        .label(format!("{} · {}", i18n::string(kind.label_key()), count))
                        .items(items)
                        .into(),
                );
            }
        }
        (entries, targets)
    }
}

impl Render for SearchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let surface = SearchSurfaceTheme::current();
        let colors = surface.colors;
        let focus = self.input.focus_handle(cx);
        let owner = cx.weak_entity();
        let input = self.input.clone();
        let query = self.query.clone();
        let open = self.open;
        let visibility = self.results_visibility(window, cx);
        let command_state = self.command_state.clone();
        let focused = focus.is_focused(window)
            || (open && command_state.focus_handle(cx).contains_focused(window, cx));
        let rem_size = window.rem_size();
        let selection = Rc::new(Cell::new(command_state.read(cx).selected_index()));
        let (entries, targets) = self.command_entries(
            surface,
            command_state.clone(),
            selection.clone(),
            owner.clone(),
        );
        if !targets
            .iter()
            .any(|(path, _)| Some(*path) == selection.get())
        {
            selection.set(targets.first().map(|(path, _)| *path));
        }
        // The command limits only the scrolling results. Reserve the surrounding
        // chrome, input, footer and a small gap below the overlay.
        let reserved = ShellMetrics::TOPBAR_HEIGHT
            + ShellMetrics::MANAGEMENT_TOP_INSET
            + ShellMetrics::SEARCH_HEIGHT
            + 36.0
            + 16.0;
        let max_height = (f32::from(window.viewport_size().height)
            - f32::from(space(reserved).to_pixels(rem_size)))
        .max(1.0);
        let mut command = Command::new(&command_state)
            .searchable(false)
            .filterable(false)
            .on_select({
                let selection = selection.clone();
                let owner = owner.clone();
                move |index, _, cx| {
                    selection.set(Some(index));
                    owner.update(cx, |_, cx| cx.notify()).ok();
                }
            })
            .bordered(false)
            .bg(gpui_kit::transparent_black())
            .rounded(space(SEARCH_CARD_RADIUS))
            .max_h(px(max_height));
        for entry in entries {
            command = match entry {
                CommandEntry::Item(item) => command.item(item),
                CommandEntry::Group(group) => command.group(group),
                CommandEntry::Separator => command.separator(),
            };
        }
        let mut content = div()
            .id("management-search")
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                if this.input.focus_handle(cx).is_focused(window) {
                    this.release_focus(window, cx);
                }
            }))
            .w_full()
            .flex()
            .flex_col();

        if open || visibility > 0.0 {
            let header_input = input.clone();
            let header_query = query.clone();
            let header_owner = owner.clone();
            let target_owner = owner.clone();
            let target_map = targets.clone();
            let empty_owner = owner.clone();
            let footer_count = self.results.len().to_string();
            let command_element = command
                .header(move |_, _, _| {
                    render_search_input_region(
                        header_input.clone(),
                        header_query.clone(),
                        open,
                        focused,
                        surface,
                        rem_size,
                        header_owner.clone(),
                    )
                })
                .on_confirm(move |index, _, cx| {
                    let Some((_, target)) = target_map.iter().find(|(path, _)| *path == index)
                    else {
                        return;
                    };
                    let target = target.clone();
                    target_owner
                        .update(cx, |search, cx| search.activate(target, cx))
                        .ok();
                })
                .on_cancel(move |window, cx| {
                    empty_owner
                        .update(cx, |search, cx| search.dismiss(true, window, cx))
                        .ok();
                })
                .empty(move |_, _, _| {
                    div().py(space(12.0)).child(
                        crate::ui::components::empty_state::EmptyState::new(
                            AppIcon::Search,
                            i18n::string("search.empty_title"),
                        )
                        .description(i18n::string("search.empty"))
                        .size(crate::ui::components::empty_state::EmptyStateSize::Compact)
                        .min_height(0.0)
                        .build(),
                    )
                })
                .footer(move |_, window, _| {
                    gpui_kit::component::h_flex()
                        .w_full()
                        .min_h(space(36.0))
                        .rounded_b(space(SEARCH_CARD_RADIUS))
                        .bg(rgb(surface.roles.surface_container))
                        .px(space(20.0))
                        .py(space(8.0))
                        .justify_between()
                        .gap(space(12.0))
                        .text_size(space(12.0))
                        .line_height(space(16.0))
                        .text_color(colors.muted)
                        .child(i18n::string_args(
                            "search.result_count",
                            &[("count", &footer_count)],
                        ))
                        .when(
                            f32::from(window.viewport_size().width)
                                > f32::from(window.rem_size()) / 14.0 * 700.0,
                            |row| row.child(i18n::string("search.shortcuts")),
                        )
                })
                .w_full();

            // Measure the full command without shrinking its list or moving the input.
            let height = self.card_height.clone();
            let header = space(ShellMetrics::SEARCH_HEIGHT).to_pixels(rem_size);
            content = content
                .relative()
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(space(SEARCH_CARD_RADIUS))
                        .shadow_lg()
                        .opacity(visibility),
                )
                .child(
                    div()
                        .id("search-results")
                        .test_support()
                        .relative()
                        .w_full()
                        .flex()
                        .flex_col()
                        .rounded(space(SEARCH_CARD_RADIUS))
                        .bg(colors.card)
                        .overflow_hidden()
                        .when(visibility < 1.0, |card| {
                            card.h(header + (height.get() - header).max(px(0.0)) * visibility)
                        })
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .flex_none()
                                .on_prepaint(move |bounds, _, _| height.set(bounds.size.height))
                                .child(command_element),
                        )
                        .when(!open, |card| {
                            card.child(div().absolute().inset_0().top(header).occlude())
                        }),
                );
        } else {
            content = content.child(render_search_input_region(
                input, query, false, focused, surface, rem_size, owner,
            ));
        }

        content
            .focus_trap("management-search-focus", &focus)
            .into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::contracts::search::SearchKind;
    fn host(id: &str, title: &str, recent: Option<u64>) -> SearchEntry {
        SearchEntry::new(
            id.into(),
            SearchKind::Host,
            title.into(),
            "Production".into(),
            "ssh Linux".into(),
            SearchTarget::Host(id.into()),
        )
        .with_recent(recent)
    }
    #[test]
    fn search_uses_all_words_case_insensitively_and_does_not_mutate_catalog() {
        let entries = vec![host("a", "Alpha", Some(2)), host("b", "Beta", Some(4))];
        assert_eq!(
            matching_entries(&entries, "ALPHA linux production", 4)[0].id(),
            "a"
        );
        assert!(matching_entries(&entries, "Alpha Beta", 4).is_empty());
        assert_eq!(entries.len(), 2);
    }
    #[test]
    fn empty_query_uses_real_recent_order_and_setting_limit() {
        let entries = vec![
            host("a", "Alpha", Some(2)),
            host("b", "Beta", Some(4)),
            host("c", "New", None),
        ];
        assert_eq!(matching_entries(&entries, " ", 1)[0].id(), "b");
        assert!(matching_entries(&entries, "", 0).is_empty());
    }
    #[test]
    fn ssh_and_remote_desktop_share_one_result_and_one_recent_slot() {
        let entries = [host("box", "Production", Some(3)).with_remote_desktop()];
        for query in [
            "",
            "production",
            "rdp",
            "remote desktop",
            "远程桌面 production",
        ] {
            let matches = matching_entries(&entries, query, 4);
            assert_eq!(matches.len(), 1);
            assert_eq!(
                matches[0].remote_desktop(),
                Some(&SearchTarget::Rdp("box".into()))
            );
        }
        assert_eq!(
            entries[0].default_target("production"),
            &SearchTarget::Host("box".into())
        );
        assert_eq!(
            entries[0].default_target("RDP production"),
            &SearchTarget::Rdp("box".into())
        );
        assert!(host("other", "other", None).remote_desktop().is_none());
    }

    #[cfg(feature = "embedded-vnc")]
    #[test]
    fn vnc_shortcut_has_a_separate_action_but_shares_the_ssh_result() {
        let entries = [host("entry", "Lab", Some(7)).with_remote_desktop()];
        for query in ["VNC", "lab rfb", "vnc remote desktop"] {
            let results = matching_entries(&entries, query, 4);
            assert_eq!(results.len(), 1);
            assert_eq!(
                results[0].default_target(query),
                &SearchTarget::Vnc("entry".into())
            );
        }
        let saved = host("saved", "VNC Lab", Some(9));
        assert_eq!(
            saved.default_target("vnc"),
            &SearchTarget::Host("saved".into())
        );
        assert!(saved.remote_desktop().is_none() && saved.vnc().is_none());
    }

    #[test]
    fn replacing_snapshot_removes_deleted_targets() {
        let mut entries = vec![host("a", "Alpha", Some(2))];
        assert_eq!(matching_entries(&entries, "Alpha", 4).len(), 1);
        entries.clear();
        assert!(matching_entries(&entries, "Alpha", 4).is_empty());
    }

    #[test]
    fn aggregate_results_include_every_kind_and_only_limit_recents() {
        let entries = vec![
            host("host:a", "Shared", None),
            SearchEntry::new(
                "key:a".into(),
                SearchKind::Key,
                "Shared".into(),
                String::new(),
                String::new(),
                SearchTarget::Key("a".into()),
            ),
            SearchEntry::new(
                "forward:a".into(),
                SearchKind::Forward,
                "Shared".into(),
                String::new(),
                String::new(),
                SearchTarget::Forward {
                    profile: "a".into(),
                    rule: "b".into(),
                },
            ),
            SearchEntry::new(
                "snippet:a".into(),
                SearchKind::Snippet,
                "Shared".into(),
                String::new(),
                String::new(),
                SearchTarget::Snippet("a".into()),
            ),
            SearchEntry::new(
                "trust:a".into(),
                SearchKind::Trust,
                "Shared".into(),
                String::new(),
                String::new(),
                SearchTarget::Trust {
                    host: "example.test".into(),
                    port: 22,
                    fingerprint: "fixture".into(),
                },
            ),
            SearchEntry::new(
                "setting:a".into(),
                SearchKind::Setting,
                "Shared".into(),
                String::new(),
                String::new(),
                SearchTarget::Setting("settings.appearance.font_family.label"),
            ),
        ];
        let results = matching_entries(&entries, "SHARED", 1);
        assert_eq!(
            results.iter().map(SearchEntry::kind).collect::<Vec<_>>(),
            vec![
                SearchKind::Host,
                SearchKind::Key,
                SearchKind::Forward,
                SearchKind::Snippet,
                SearchKind::Trust,
                SearchKind::Setting
            ]
        );
        assert_eq!(
            matching_entries(&entries, "端口转发 profile", 1)[0].id(),
            "forward:a"
        );
        assert_eq!(
            matching_entries(&entries, "SSH profile", 1)[0].id(),
            "host:a"
        );
        assert_eq!(
            matching_entries(&entries, "settings shared", 1)[0].id(),
            "setting:a"
        );
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use crate::ui::contracts::search::SearchKind;
    use gpui_kit::{TestAppContext, component::Root, test::TestWindowExt as _};

    struct NotificationSearchHost {
        search: Entity<SearchView>,
    }

    impl Render for NotificationSearchHost {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .relative()
                .child(div().w(px(420.0)).child(self.search.clone()))
                .child(div().absolute().bottom_4().right_4().child(
                    crate::ui::components::notifications::render_status_center_popover(
                        None, window, cx,
                    ),
                ))
                .child(
                    Button::new("outside-notifications")
                        .absolute()
                        .bottom_4()
                        .left_4()
                        .label("Outside"),
                )
        }
    }

    #[gpui_kit::test]
    fn results_reverse_from_the_painted_height_and_keep_the_input_fixed(cx: &mut TestAppContext) {
        let clock = cx.background_executor.clone();
        cx.update(gpui_kit::init);
        let mut search = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| SearchView::new(window, cx));
            search = Some(view.clone());
            Root::new(view, window, cx)
        });
        let search = search.unwrap();
        let header = cx.update(|window, cx| {
            window.render_frame(cx);
            let header = window.find("search-input-region").bounds();
            window.click("search-input-region", cx);
            window.render_frame(cx);
            header
        });
        let height = |window: &mut Window, cx: &mut gpui_kit::App| {
            window.render_frame(cx);
            assert_eq!(window.find("search-input-region").bounds(), header);
            window.find("search-results").bounds().size.height
        };
        clock.advance_clock(CONTAINER_TRANSITION_DURATION / 2);
        let halfway = cx.update(height);
        assert!(halfway > header.size.height);
        clock.advance_clock(CONTAINER_TRANSITION_DURATION / 2);
        let full = cx.update(height);
        assert!(full > halfway);
        cx.update(|window, cx| {
            window.press("escape", cx);
            assert_eq!(height(window, cx), full);
            assert!(!search.read(cx).is_open());
        });
        clock.advance_clock(CONTAINER_TRANSITION_DURATION / 2);
        cx.update(|window, cx| {
            assert_eq!(height(window, cx), halfway);
            window.click("search-input-region", cx);
            assert_eq!(height(window, cx), halfway);
        });
        clock.advance_clock(CONTAINER_TRANSITION_DURATION / 2);
        assert_eq!(cx.update(height), full);
        cx.update(|window, cx| {
            window.press("escape", cx);
            window.render_frame(cx);
        });
        clock.advance_clock(CONTAINER_TRANSITION_DURATION);
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("search-results").is_none());
            cx.set_reduce_motion(true);
            window.click("search-input-region", cx);
            assert_eq!(height(window, cx), full);
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("search-results").is_none());
        });
    }

    #[gpui_kit::test]
    fn closing_notifications_does_not_reopen_dismissed_search(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let captured = std::rc::Rc::new(std::cell::RefCell::new(None));
        let output = captured.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let search = cx.new(|cx| SearchView::new(window, cx));
            output.replace(Some(search.clone()));
            let host = cx.new(|_| NotificationSearchHost { search });
            Root::new(host, window, cx)
        });
        let search = captured.borrow().as_ref().unwrap().clone();
        cx.update(|window, cx| {
            window.render_frame(cx);
            let input_id = ("input", search.read(cx).input.entity_id());
            window.click(input_id, cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            assert!(search.read(cx).is_open());
            search.update(cx, |search, cx| search.dismiss(true, window, cx));
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            assert!(!search.read(cx).is_open());
            assert!(search.read(cx).input.focus_handle(cx).is_focused(window));
            window.click("notification-center-trigger-button", cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.click("notification-center-trigger-button", cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(!search.read(cx).is_open());
        });
    }

    #[gpui_kit::test]
    fn right_click_opens_the_owner_menu_and_it_keeps_its_keys(cx: &mut TestAppContext) {
        use gpui_kit::component::menu::PopupMenuItem;
        use std::{cell::Cell, rc::Rc};
        let clock = cx.background_executor.clone();
        cx.update(gpui_kit::init);
        let captured = Rc::new(std::cell::RefCell::new(None));
        let output = captured.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let search = cx.new(|cx| SearchView::new(window, cx));
            output.replace(Some(search.clone()));
            Root::new(search, window, cx)
        });
        let search = captured.borrow().as_ref().unwrap().clone();
        let acted = Rc::new(Cell::new(None::<SearchTarget>));
        let record = acted.clone();
        cx.update(|window, cx| {
            search.update(cx, |search, cx| {
                search.set_context_menu_builder(Rc::new(move |target, menu, _, _| {
                    let record = record.clone();
                    let target = target.clone();
                    menu.item(
                        PopupMenuItem::new("Act")
                            .on_click(move |_, _, _| record.set(Some(target.clone()))),
                    )
                }));
                search.set_entries(vec![
                    SearchEntry::new(
                        "host:a".into(),
                        SearchKind::Host,
                        "Alpha".into(),
                        "Work".into(),
                        String::new(),
                        SearchTarget::Host("a".into()),
                    ),
                    SearchEntry::new(
                        "host:b".into(),
                        SearchKind::Host,
                        "Alpha Two".into(),
                        "Work".into(),
                        String::new(),
                        SearchTarget::Host("b".into()),
                    ),
                ]);
                search.load_query("alpha".into(), window, cx);
            });
            window.render_frame(cx);
            window.click("search-input-region", cx);
        });
        cx.run_until_parked();
        clock.advance_clock(CONTAINER_TRANSITION_DURATION);
        let center = cx.update(|window, cx| {
            window.render_frame(cx);
            assert_eq!(
                search.read(cx).command_state.read(cx).selected_index(),
                Some(IndexPath::new(0).section(0))
            );
            window.find("search-result:host:b").bounds().center()
        });
        cx.simulate_mouse_down(center, MouseButton::Right, Default::default());
        cx.simulate_mouse_up(center, MouseButton::Right, Default::default());
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(search.read(cx).is_open());
            assert_eq!(
                search.read(cx).command_state.read(cx).selected_index(),
                Some(IndexPath::new(1).section(0)),
                "the highlight follows the right-clicked result"
            );
            assert!(search.read(cx).context_menu_focused(window, cx));
        });
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        assert_eq!(acted.take(), Some(SearchTarget::Host("b".into())));
    }

    #[gpui_kit::test]
    fn pressing_outside_releases_the_search_field(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let captured = std::rc::Rc::new(std::cell::RefCell::new(None));
        let output = captured.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let search = cx.new(|cx| SearchView::new(window, cx));
            output.replace(Some(search.clone()));
            let host = cx.new(|_| NotificationSearchHost { search });
            Root::new(host, window, cx)
        });
        let search = captured.borrow().as_ref().unwrap().clone();
        cx.update(|window, cx| {
            window.render_frame(cx);
            let input_id = ("input", search.read(cx).input.entity_id());
            window.click(input_id, cx);
        });
        cx.run_until_parked();
        let blank = cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(search.read(cx).is_open());
            assert!(search.read(cx).input.focus_handle(cx).is_focused(window));
            let region = window.find("search-input-region").bounds();
            gpui_kit::point(region.center().x, region.bottom() + px(400.0))
        });
        cx.simulate_click(blank, Default::default());
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(!search.read(cx).is_open());
            assert!(!search.read(cx).input.focus_handle(cx).is_focused(window));
        });
    }

    #[gpui_kit::test]
    fn protocol_buttons_override_the_default_and_activate_exactly_once(cx: &mut TestAppContext) {
        use std::{cell::RefCell, rc::Rc};
        cx.update(gpui_kit::init);
        for (query, button, expected) in [
            ("alpha", "search-rdp:host:a", SearchTarget::Rdp("a".into())),
            ("rdp", "search-ssh:host:a", SearchTarget::Host("a".into())),
        ] {
            let activated = Rc::new(RefCell::new(Vec::new()));
            let targets = activated.clone();
            let captured = Rc::new(RefCell::new(None));
            let output = captured.clone();
            let (_, cx) = cx.add_window_view(move |window, cx| {
                cx.set_reduce_motion(true);
                let search = cx.new(|cx| SearchView::new(window, cx));
                let subscription = cx.subscribe(&search, move |_, _, event, _| {
                    if let SearchEvent::Activate(target) = event {
                        targets.borrow_mut().push(target.clone());
                    }
                });
                search.update(cx, |search, cx| {
                    search.set_entries(vec![
                        SearchEntry::new(
                            "host:a".into(),
                            SearchKind::Host,
                            "Alpha".into(),
                            "Work".into(),
                            String::new(),
                            SearchTarget::Host("a".into()),
                        )
                        .with_remote_desktop(),
                    ]);
                    search.load_query(query.into(), window, cx);
                });
                output.replace(Some((search.clone(), subscription)));
                Root::new(search, window, cx)
            });
            let search = captured.borrow().as_ref().unwrap().0.clone();
            cx.update(|window, cx| {
                window.render_frame(cx);
                window.click("search-input-region", cx);
            });
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.render_frame(cx);
                assert!(search.read(cx).is_open());
                window.click(button, cx);
            });
            cx.run_until_parked();
            cx.update(|_, cx| assert!(!search.read(cx).is_open()));
            assert_eq!(activated.borrow().as_slice(), &[expected]);
        }
    }

    #[gpui_kit::test]
    fn keyboard_selection_emits_one_target_without_running_a_connection(cx: &mut TestAppContext) {
        use std::{cell::RefCell, rc::Rc};
        let clock = cx.background_executor.clone();
        cx.update(gpui_kit::init);
        let captured = Rc::new(RefCell::new(None));
        let output = captured.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let search = cx.new(|cx| SearchView::new(window, cx));
            output.replace(Some(search.clone()));
            Root::new(search, window, cx)
        });
        let search = captured.borrow().as_ref().unwrap().clone();
        let activated = Rc::new(RefCell::new(Vec::new()));
        let targets = activated.clone();
        let _subscription = cx.update(|_, cx| {
            cx.subscribe(&search, move |_, event, _| {
                if let SearchEvent::Activate(target) = event {
                    targets.borrow_mut().push(target.clone());
                }
            })
        });
        cx.update(|window, cx| {
            search.update(cx, |search, cx| {
                search.set_entries(vec![
                    SearchEntry::new(
                        "host:a".into(),
                        SearchKind::Host,
                        "Alpha".into(),
                        "Work".into(),
                        String::new(),
                        SearchTarget::Host("a".into()),
                    ),
                    SearchEntry::new(
                        "key:b".into(),
                        SearchKind::Key,
                        "Beta".into(),
                        "Work".into(),
                        String::new(),
                        SearchTarget::Key("b".into()),
                    ),
                ]);
                search.load_query("work".into(), window, cx);
            });
            window.render_frame(cx);
            window.click("search-input-region", cx);
        });
        cx.run_until_parked();
        clock.advance_clock(CONTAINER_TRANSITION_DURATION);
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(search.read(cx).is_open());
            assert!(window.find("search-result:host:a").visible());
            assert!(window.find("search-result:key:b").visible());
            window.press("down", cx);
            window.press("enter", cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(!search.read(cx).is_open());
            assert!(window.try_find("search-results").is_some());
            window.press("enter", cx);
        });
        cx.run_until_parked();
        assert_eq!(
            activated.borrow().as_slice(),
            &[SearchTarget::Key("b".into())]
        );
        cx.update(|window, cx| {
            search.update(cx, |search, cx| search.dismiss(false, window, cx));
            window.render_frame(cx);
            assert!(window.try_find("search-results").is_none());
        });
    }
    #[gpui_kit::test]
    fn dismiss_restores_input_focus_and_loading_another_query_does_not_reopen(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let captured = std::rc::Rc::new(std::cell::RefCell::new(None));
        let output = captured.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let search = cx.new(|cx| SearchView::new(window, cx));
            output.replace(Some(search.clone()));
            Root::new(search, window, cx)
        });
        let search = captured.borrow().as_ref().unwrap().clone();
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.render_frame(cx);
            let input_id = ("input", search.read(cx).input.entity_id());
            window.click(input_id, cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            assert!(search.read(cx).is_open());
            window.press("escape", cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            assert!(!search.read(cx).is_open());
            assert!(search.read(cx).input.focus_handle(cx).is_focused(window));
            search.update(cx, |search, cx| {
                search.load_query("another tab".into(), window, cx)
            });
        });
        cx.run_until_parked();
        cx.update(|_, cx| assert!(!search.read(cx).is_open()));
    }
    #[gpui_kit::test]
    fn replacement_keeps_stable_selection_and_drops_deleted_result(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let search = cx.new(|cx| SearchView::new(window, cx));
            Root::new(search, window, cx)
        });
        cx.update(|window, cx| {
            let view = cx.new(|cx| SearchView::new(window, cx));
            view.update(cx, |search, _| {
                let entry = SearchEntry::new(
                    "host:a".into(),
                    SearchKind::Host,
                    "Alpha".into(),
                    "Work".into(),
                    String::new(),
                    SearchTarget::Host("a".into()),
                )
                .with_recent(Some(3));
                search.set_entries(vec![entry.clone()]);
                assert_eq!(search.results[0].id(), "host:a");
                search.set_entries(vec![entry]);
                assert_eq!(search.results[0].id(), "host:a");
                search.set_entries(vec![]);
                assert!(search.results.is_empty());
            });
        });
    }
}
