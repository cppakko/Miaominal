//! Miaominal's settings surface. Only the selected section mounts live controls.
//! Search indexes the public catalog and never reads editor values.
use super::navigation::{PAGES, Route, Selection};
use super::{SettingsGroupId as Group, SettingsPageId as Page, *};
use crate::ui::components::{
    CatalogLayout, HintedInput,
    animation::{indicator_motion, transition_progress},
    button::{ButtonCustomVariant, HoverSurface, mix},
    dock::DockedPanel,
    shell_tokens::{ShellColors, space},
};
use crate::ui::contracts::search::SearchTarget;
use gpui_kit::assets::IconName;
use gpui_kit::base::motion::{Transition, transition};
use gpui_kit::component::input::InputEvent;
use gpui_kit::{Div, FocusHandle, ScrollHandle, TestSupportExt as _, radians};
use std::rc::Rc;

pub(in crate::ui::features::settings) trait Field:
    'static
{
    type Element: IntoElement;
    fn render_field(&self, window: &mut Window, cx: &mut App) -> Self::Element;
}

type Control = Box<dyn FnOnce(&mut Window, &mut App) -> AnyElement>;
pub(super) struct SettingItem {
    key: &'static str,
    help: Option<String>,
    stacked: bool,
    control: Control,
}

impl SettingItem {
    pub fn new(key: &'static str, field: impl Field) -> Self {
        Self::custom(key, move |window, cx| field.render_field(window, cx))
    }
    pub fn custom<E: IntoElement>(
        key: &'static str,
        render: impl FnOnce(&mut Window, &mut App) -> E + 'static,
    ) -> Self {
        Self {
            key,
            help: None,
            stacked: false,
            control: Box::new(move |w, cx| render(w, cx).into_any_element()),
        }
    }
    pub fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }
    pub fn description(mut self, help: String) -> Self {
        self.help = Some(help);
        self
    }
}

pub(super) struct SettingGroup {
    id: Group,
    help: Option<String>,
    items: Vec<SettingItem>,
}

impl SettingGroup {
    pub fn new(id: Group) -> Self {
        Self {
            id,
            help: None,
            items: Vec::new(),
        }
    }
    pub fn description(mut self, help: String) -> Self {
        self.help = Some(help);
        self
    }
    pub fn items(mut self, items: Vec<SettingItem>) -> Self {
        self.items = items;
        self
    }
    pub fn item(mut self, item: SettingItem) -> Self {
        self.items.push(item);
        self
    }
}

#[derive(Clone)]
struct Hit {
    key: &'static str,
    title: String,
    path: String,
}

fn matches(query: &str) -> Vec<Hit> {
    search::search_entries()
        .into_iter()
        .filter(|entry| entry.matches(query))
        .filter_map(|entry| {
            let SearchTarget::Setting(key) = *entry.target() else {
                return None;
            };
            Some(Hit {
                key,
                title: entry.title().to_owned(),
                path: entry.category().to_owned(),
            })
        })
        .collect()
}

#[derive(Clone)]
struct Navigation {
    settings: WeakEntity<SettingsController>,
    selection: Selection,
    input: Entity<InputState>,
    hits: Option<Rc<Vec<Hit>>>,
    cursor: usize,
    results_scroll: ScrollHandle,
    scrolls: Rc<HashMap<(Page, usize), ScrollHandle>>,
    rail_scroll: ScrollHandle,
    focus: Rc<HashMap<&'static str, FocusHandle>>,
    menu_focus: FocusHandle,
    drawer: bool,
    entered: Instant,
    direction: f32,
    mark: Option<&'static str>,
    reveal: bool,
}

impl Navigation {
    fn new(
        settings: WeakEntity<SettingsController>,
        destination: Option<SettingsDestination>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = new_input_state(
            i18n::string("settings.navigation.search"),
            "",
            false,
            window,
            cx,
        );
        cx.subscribe_in(
            &input,
            window,
            |nav, input, event, window, cx| match event {
                InputEvent::Change => {
                    let value = input.read(cx).value();
                    let query = value.trim();
                    let searching = !query.is_empty();
                    if nav.hits.is_some() != searching {
                        nav.entered = cx.background_executor().now();
                        nav.direction = 1.;
                    }
                    nav.hits = searching.then(|| Rc::new(matches(query)));
                    nav.cursor = 0;
                    nav.results_scroll.set_offset(Default::default());
                    if searching {
                        nav.drawer = false;
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(hit) = nav.hits.as_ref().and_then(|hits| hits.get(nav.cursor)) {
                        nav.open(hit.key, window, cx);
                    }
                }
                InputEvent::Focus | InputEvent::Blur => cx.notify(),
            },
        )
        .detach();
        let mut selection = Selection::new();
        let mut mark = None;
        if let Some((route, key)) = destination.and_then(Route::resolve) {
            selection.select(route);
            mark = key;
        }
        Self {
            settings,
            selection,
            input,
            hits: None,
            cursor: 0,
            results_scroll: ScrollHandle::new(),
            scrolls: Rc::default(),
            rail_scroll: ScrollHandle::new(),
            focus: Rc::new(
                PAGES
                    .into_iter()
                    .flat_map(|page| {
                        std::iter::once(search::page_title(page))
                            .chain(page.sections().iter().map(|s| s.title))
                    })
                    .map(|key| (key, cx.focus_handle()))
                    .collect(),
            ),
            menu_focus: cx.focus_handle(),
            drawer: false,
            entered: cx.background_executor().now(),
            direction: 1.,
            mark,
            reveal: mark.is_some(),
        }
    }

    fn route(&self) -> Route {
        self.selection.route(self.selection.page)
    }

    fn move_focus(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.selection.page;
        let sections = page.sections();
        let parent = search::page_title(page);
        let index = |current: usize, count: usize| match key {
            "up" => (current + count - 1) % count,
            "down" => (current + 1) % count,
            "home" => 0,
            "end" => count - 1,
            _ => current,
        };
        if let Some(i) = sections
            .iter()
            .position(|s| self.focus[s.title].is_focused(window))
        {
            if key == "left" {
                self.focus[parent].focus(window, cx);
                return;
            }
            let next = index(i, sections.len());
            self.focus[sections[next].title].focus(window, cx);
            if !self.drawer && next != i {
                self.select(
                    Route {
                        page,
                        section: next,
                    },
                    None,
                    window,
                    cx,
                );
            }
        } else if let Some(i) = PAGES
            .iter()
            .position(|p| self.focus[search::page_title(*p)].is_focused(window))
        {
            let focused = PAGES[i];
            if key == "left" && focused == page {
                self.selection.collapsed = true;
            } else if key == "right" && !focused.sections().is_empty() {
                let route = self.selection.route(focused);
                let drawer = self.drawer;
                self.select(route, None, window, cx);
                self.drawer = drawer;
                self.focus[focused.sections()[route.section].title].focus(window, cx);
            } else {
                let next = index(i, PAGES.len());
                self.focus[search::page_title(PAGES[next])].focus(window, cx);
                let branch_before =
                    !self.selection.collapsed && !sections.is_empty() && (page as usize) < next;
                self.rail_scroll
                    .scroll_to_item(next + usize::from(branch_before));
            }
        }
        cx.notify();
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input.read(cx).value().is_empty() {
            set_input_value(&self.input, "", window, cx);
        }
        self.hits = None;
    }

    fn select(
        &mut self,
        route: Route,
        mark: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = self.route();
        if old.page == Page::AiProviders
            && (route != old || mark.is_some())
            && let Some(settings) = self.settings.upgrade()
            && settings.read(cx).ai_editor_open()
        {
            if settings.read(cx).ai_dirty(cx) || settings.read(cx).ai_busy() {
                let nav = cx.weak_entity();
                settings.update(cx, |owner, cx| {
                    owner.request_ai_leave(window, cx, move |_, window, cx| {
                        let _ = nav.update(cx, |nav, cx| nav.apply_route(route, mark, window, cx));
                    })
                });
                return;
            }
            settings.update(cx, |owner, cx| {
                owner.request_ai_leave(window, cx, |_, _, _| {})
            });
        }
        self.apply_route(route, mark, window, cx);
    }

    fn apply_route(
        &mut self,
        route: Route,
        mark: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = self.route();
        if route != old || self.hits.is_some() || mark.is_some() {
            self.direction =
                if (route.page as usize, route.section) < (old.page as usize, old.section) {
                    -1.
                } else {
                    1.
                };
            self.entered = cx.background_executor().now();
            self.mark = mark;
            self.reveal = mark.is_some();
        }
        self.clear(window, cx);
        self.selection.select(route);
        if self.drawer && window.last_input_was_keyboard() {
            self.menu_focus.focus(window, cx);
        }
        self.drawer = false;
        cx.notify();
    }

    fn open(&mut self, key: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((route, mark)) = Route::resolve(SettingsDestination::SearchItem(key)) {
            self.select(route, mark, window, cx);
        }
    }
}

fn page_details(page: Page) -> (Icon, &'static str) {
    match page {
        Page::Appearance => (
            Icon::new(IconName::Palette),
            "settings.pages.appearance.description",
        ),
        Page::Connections => (
            Icon::new(AppIcon::LaptopMinimal),
            "settings.pages.connections.description",
        ),
        Page::OpenSshIntegration => (
            Icon::new(IconName::SquareTerminal),
            "settings.pages.openssh_integration.description",
        ),
        Page::KeyBindings => (
            Icon::new(IconName::Keyboard),
            "settings.pages.key_bindings.description",
        ),
        Page::AiProviders => (
            Icon::new(AppIcon::Sparkles),
            "settings.pages.ai_providers.description",
        ),
        Page::Sync => (
            Icon::new(AppIcon::Rotate),
            "settings.pages.sync.description",
        ),
        Page::Vault => (
            Icon::new(AppIcon::Vault),
            "settings.pages.vault.description",
        ),
        Page::About => (
            Icon::new(IconName::Info),
            "settings.pages.about.description",
        ),
    }
}

fn group_icon(group: Group) -> Icon {
    match group {
        Group::SshNetwork => Icon::new(IconName::Activity),
        Group::Monitoring => Icon::new(AppIcon::Radio),
        Group::RecentConnections | Group::AutoSync => Icon::new(IconName::Clock),
        Group::Rdp => Icon::new(AppIcon::Rdp),
        #[cfg(feature = "embedded-vnc")]
        Group::Vnc => Icon::new(AppIcon::LaptopMinimal),
        Group::Import | Group::DataDirectory => Icon::new(AppIcon::FolderOpen),
        Group::Proxies => Icon::new(IconName::Network),
        Group::SshBridgeIntegration | Group::TerminalKeys => Icon::new(IconName::SquareTerminal),
        Group::AgentSafety | Group::SshBridgeSecurityPolicy | Group::SshBridgeSecurityPending => {
            Icon::new(IconName::ShieldCheck)
        }
        Group::WorkspaceKeys => Icon::new(IconName::Keyboard),
        Group::WebSearch | Group::Language => Icon::new(IconName::Globe),
        Group::AiProviders => Icon::new(AppIcon::Sparkles),
        Group::Licenses => Icon::new(IconName::FileText),
        Group::SyncEncryption | Group::Vault => Icon::new(AppIcon::Lock),
        Group::SyncStatus | Group::Reset => Icon::new(AppIcon::Rotate),
        Group::Overview | Group::LocalOnly => Icon::new(IconName::Info),
        Group::Typography => Icon::new(IconName::Type),
        Group::Theme => Icon::new(IconName::Palette),
        Group::Mouse | Group::Tabs | Group::Onboarding | Group::SyncProvider => {
            Icon::new(AppIcon::Sliders)
        }
    }
}

fn search_box(
    state: &Entity<Navigation>,
    nav: &Navigation,
    c: ShellColors,
    window: &Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let focused = nav.input.focus_handle(cx).is_focused(window);
    let owner = state.clone();
    let input = nav.input.clone();
    let inset = space(3.).to_pixels(window.rem_size());
    crate::ui::components::register_input_hint(
        &input,
        i18n::string("settings.navigation.search"),
        cx,
    );
    h_flex()
        .id("settings-search")
        .test_support()
        .h(space(44.))
        .w_full()
        .flex_none()
        .rounded_full()
        .bg(c.chrome)
        .px(space(12.))
        .gap(space(6.))
        .text_color(c.muted)
        .border_1()
        .border_color(if focused { c.primary } else { c.chrome })
        .child(Icon::new(AppIcon::Search).size(space(18.)))
        .child(
            div().flex_1().min_w_0().child(
                HintedInput::new(&input)
                    .appearance(false)
                    .w_full()
                    .p_0()
                    .px(inset)
                    .hint_left(inset)
                    .text_color(c.foreground),
            ),
        )
        .when(!input.read(cx).value().is_empty(), |row| {
            row.child(
                Button::new("settings-clear")
                    .ghost()
                    .rounded_full()
                    .p_0()
                    .size(space(26.))
                    .accessibility_label(i18n::string("search.clear"))
                    .child(Icon::new(AppIcon::Close).size(space(15.)))
                    .on_click(move |_, window, cx| {
                        owner.update(cx, |nav, cx| {
                            nav.clear(window, cx);
                            nav.input.update(cx, |input, cx| input.focus(window, cx));
                            cx.notify();
                        })
                    }),
            )
        })
}

fn nav_button(
    id: impl Into<gpui_kit::ElementId>,
    label: &str,
    fg: gpui_kit::Hsla,
    cx: &App,
) -> Button {
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(fg.opacity(0.))
                .foreground(fg)
                .hover(fg.opacity(0.07))
                .active(fg.opacity(0.13)),
        )
        .accessibility_label(label.to_owned())
        .rounded_full()
        .w_full()
        .min_w_0()
        .p_0()
        .flex_none()
}

fn rail(
    state: &Entity<Navigation>,
    nav: &Navigation,
    c: ShellColors,
    narrow: bool,
    nav_clearance: f32,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let mut list = v_flex()
        .id("settings-rail")
        .track_scroll(&nav.rail_scroll)
        .capture_key_down({
            let owner = state.clone();
            move |event, window, cx| {
                let key = event.keystroke.key.as_str();
                if !matches!(key, "left" | "right" | "up" | "down" | "home" | "end") {
                    return;
                }
                owner.update(cx, |nav, cx| nav.move_focus(key, window, cx));
                cx.stop_propagation();
            }
        })
        .w_full()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll();
    for page in PAGES {
        let sections = page.sections();
        let branch = !sections.is_empty() || page == Page::AiProviders;
        let selected = page == nav.selection.page;
        let expanded = selected && branch && !nav.selection.collapsed;
        let active = selected && nav.hits.is_none();
        let current = nav.selection.route(page);
        let t = transition(
            (search::page_title(page), "settings-expand"),
            if expanded { 1f32 } else { 0. },
            Transition::new(Duration::from_millis(270))
                .easing(cx.theme().motion_tokens().easing_move.clone()),
            window,
            cx,
        );
        let fg = if active && expanded {
            c.primary
        } else if active {
            c.on_selected
        } else {
            c.muted
        };
        let title = search::page_title(page);
        let label = i18n::string(title);
        let owner = state.clone();
        let (icon, description) = page_details(page);
        let btn = nav_button(title, &label, fg, cx)
            .tooltip(i18n::string(description))
            .h(space(38.))
            .aria_selected(active)
            .track_focus(&nav.focus[title])
            .when(branch, |btn| btn.aria_expanded(expanded))
            .child(
                h_flex()
                    .w_full()
                    .px(space(11.))
                    .gap(space(10.))
                    .text_color(fg)
                    .child(icon.size(space(18.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(space(14.))
                            .when(active, |el| el.font_weight(FontWeight::SEMIBOLD))
                            .child(label),
                    )
                    .when(branch, |el| {
                        el.child(
                            Icon::new(AppIcon::ChevronDown)
                                .size(space(15.))
                                .rotate(radians(-std::f32::consts::PI * t)),
                        )
                    }),
            )
            .on_click(move |_, window, cx| {
                owner.update(cx, |nav, cx| {
                    if page == nav.selection.page && branch && nav.hits.is_none() {
                        nav.selection.collapsed = !nav.selection.collapsed;
                        cx.notify();
                    } else {
                        nav.select(current, None, window, cx);
                        nav.drawer = narrow && branch;
                    }
                    if !narrow || nav.drawer {
                        nav.focus[title].focus(window, cx);
                    }
                })
            });
        list = list.child(
            div()
                .w_full()
                .flex_none()
                .rounded_full()
                .mb(space(2.))
                .when(active, |el| el.bg(c.selected.opacity(1. - t)))
                .child(btn),
        );
        if !branch {
            continue;
        }
        let y = transition(
            (search::page_title(page), "settings-indicator"),
            current.section as f32,
            indicator_motion(cx),
            window,
            cx,
        ) * 34.;
        if t <= 0. {
            continue;
        }
        if page == Page::AiProviders
            && let Some(settings) = nav.settings.upgrade()
        {
            let controller = settings.read(cx);
            let current = controller.ai_editor_id();
            let editing = controller.ai_editor_open();
            let mut entries = vec![(i18n::string("settings.ai_providers.ui.all"), None)];
            entries.extend(
                controller
                    .settings()
                    .ai_providers
                    .iter()
                    .filter(|p| p.enabled || current == Some(p.id.as_str()))
                    .map(|p| (p.name.clone(), Some(p.id.clone()))),
            );
            entries.push((i18n::string("settings.ai_providers.actions.add"), None));
            let mut sub = v_flex().w_full().pl(space(34.)).gap(space(2.));
            let height = entries.len() as f32 * 34. + 5.;
            for (index, (label, id)) in entries.into_iter().enumerate() {
                let chosen = active
                    && if index == 0 {
                        !editing
                    } else {
                        editing && current == id.as_deref()
                    };
                let fg = if chosen {
                    c.on_selected
                } else if index > 0 && id.is_none() {
                    c.primary
                } else {
                    c.muted
                };
                let target = settings.clone();
                let owner = state.clone();
                sub = sub.child(
                    div()
                        .w_full()
                        .flex_none()
                        .rounded_full()
                        .when(chosen, |el| el.bg(c.selected))
                        .child(
                            nav_button(("ai-nav", index), &label, fg, cx)
                                .h(space(32.))
                                .aria_selected(chosen)
                                .tab_stop(expanded)
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .px(space(12.))
                                        .text_size(space(13.))
                                        .text_color(fg)
                                        .child(label),
                                )
                                .on_click(move |_, window, cx| {
                                    owner.update(cx, |nav, cx| {
                                        nav.clear(window, cx);
                                        nav.drawer = false;
                                        cx.notify()
                                    });
                                    target.update(cx, |owner, cx| {
                                        if index == 0 {
                                            owner.request_ai_leave(window, cx, |_, _, _| {});
                                        } else {
                                            owner.navigate_provider(id.clone(), window, cx);
                                        }
                                    });
                                }),
                        ),
                );
            }
            list = list.child(
                div()
                    .w_full()
                    .flex_none()
                    .h(space(height * t))
                    .overflow_hidden()
                    .opacity(t)
                    .child(sub),
            );
            continue;
        }
        let mut sub = v_flex()
            .relative()
            .w_full()
            .flex_none()
            .pl(space(34.))
            .gap(space(2.))
            .child(
                div()
                    .absolute()
                    .left(space(19.))
                    .top(space(4.))
                    .bottom(space(4.))
                    .w(px(1.))
                    .bg(c.muted.opacity(0.24)),
            )
            .when(active, |el| {
                el.child(
                    div()
                        .absolute()
                        .left(space(34.))
                        .right_0()
                        .top(space(y))
                        .h(space(32.))
                        .rounded_full()
                        .bg(c.selected),
                )
                .child(
                    div()
                        .absolute()
                        .left(space(18.))
                        .top(space(y + 7.))
                        .w(space(3.))
                        .h(space(18.))
                        .rounded_full()
                        .bg(c.primary),
                )
            });
        for (i, section) in sections.iter().enumerate() {
            let owner = state.clone();
            let label = i18n::string(section.title);
            let chosen = active && current.section == i;
            let fg = if chosen { c.on_selected } else { c.muted };
            let button = nav_button(section.title, &label, fg, cx)
                .h(space(32.))
                .aria_selected(chosen)
                .track_focus(&nav.focus[section.title])
                .tab_stop(expanded)
                .child(
                    div()
                        .w_full()
                        .px(space(12.))
                        .text_size(space(13.))
                        .truncate()
                        .text_color(fg)
                        .when(chosen, |el| el.font_weight(FontWeight::SEMIBOLD))
                        .child(label),
                )
                .on_click(move |_, window, cx| {
                    owner.update(cx, |nav, cx| {
                        nav.select(Route { page, section: i }, None, window, cx);
                        if !narrow {
                            nav.focus[section.title].focus(window, cx);
                        }
                    })
                });
            sub = sub.child(button);
        }
        list = list.child(
            div()
                .flex_none()
                .w_full()
                .h(space((sections.len() as f32 * 34. + 5.) * t))
                .overflow_hidden()
                .opacity(t)
                .child(sub),
        );
    }
    v_flex()
        .size_full()
        .gap(space(13.))
        .when(!narrow, |el| {
            el.child(search_box(state, nav, c, window, cx))
        })
        .child(
            div()
                .flex_1()
                .min_h_0()
                .relative()
                .flex()
                .flex_col()
                .child(list.child(div().flex_none().h(space(8. + nav_clearance))))
                .vertical_scrollbar(&nav.rail_scroll),
        )
        .into_any_element()
}

fn terminal_preview(
    settings: &Entity<SettingsController>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    use miaominal_settings::TerminalCursorStyle;
    let prefs = settings.read(cx).settings();
    let family = prefs.effective_terminal_font_family().to_owned();
    let line_height = prefs.line_height;
    let palette = miaominal_settings::current_theme().terminal;
    let size = prefs.terminal_font_size;
    let (w, h) = match prefs.terminal_cursor_style {
        TerminalCursorStyle::Block => (size * 0.58, size),
        TerminalCursorStyle::Beam => (2., size),
        TerminalCursorStyle::Underline => (size * 0.58, 2.),
    };
    let w = transition("preview-cursor-width", w, indicator_motion(cx), window, cx);
    let h = transition("preview-cursor-height", h, indicator_motion(cx), window, cx);
    v_flex()
        .w_full()
        .flex_none()
        .mt(space(9.))
        .rounded(space(14.))
        .px(space(16.))
        .py(space(11.))
        .font_family(family)
        .text_size(px(size))
        .line_height(px(line_height.max(size)))
        .text_color(rgb(palette.default_fg))
        .bg(rgb(palette.default_bg))
        .overflow_hidden()
        .child(
            h_flex()
                .gap(px(size * 0.60))
                .child(div().text_color(rgb(palette.ansi[2])).child("miao@dev"))
                .child(div().text_color(rgb(palette.ansi[4])).child("~/src"))
                .child("% ls"),
        )
        .child(
            h_flex()
                .gap(px(size * 1.2))
                .child(
                    div()
                        .text_color(rgb(palette.ansi[6]))
                        .child("assets  crates  src"),
                )
                .child("Cargo.toml"),
        )
        .child(
            h_flex()
                .items_end()
                .gap(px(size * 0.60))
                .child("❯")
                .child(div().mb(px(2.)).w(px(w)).h(px(h)).bg(rgb(palette.cursor))),
        )
}

fn caption(label: &'static str, icon: Icon, c: ShellColors) -> Div {
    h_flex()
        .w_full()
        .gap(space(9.))
        .flex_none()
        .px(space(11.))
        .pt(space(5.))
        .pb(space(8.))
        .text_color(c.primary)
        .text_size(space(14.))
        .line_height(space(22.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(icon.size(space(17.)))
        .child(i18n::string(label))
}

struct Detail {
    colors: ShellColors,
    width: f32,
    progress: f32,
    direction: f32,
    intensity: f32,
}

impl Detail {
    fn enter(&self, el: Div, index: usize) -> Div {
        let lag = index.min(4) as f32 * 0.045;
        let p = ((self.progress - lag) / (1. - lag)).clamp(0., 1.);
        el.relative()
            .top(space(12. * self.direction * (1. - p)))
            .opacity(0.16 + 0.84 * p)
    }

    fn row(
        &self,
        group: Group,
        item: SettingItem,
        first: bool,
        last: bool,
        highlight: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let c = self.colors;
        let key = item.key;
        let full = matches!(
            group,
            Group::WorkspaceKeys
                | Group::TerminalKeys
                | Group::SyncStatus
                | Group::Vault
                | Group::AutoSync
                | Group::SyncProvider
                | Group::WebSearch
                | Group::SshBridgeIntegration
        );
        let color = key == "settings.appearance.seed_color.label";
        let stacked = item.stacked
            || key.is_empty()
            || self.width < 410.
            || (full && self.width < 570.)
            || ((color || key == "rdp.desktop.shortcuts") && self.width < 515.);
        let mut content = div()
            .flex()
            .w_full()
            .min_w_0()
            .gap(space(if stacked { 9. } else { 14. }))
            .when(stacked, |el| el.flex_col())
            .when(!stacked, |el| el.items_center().justify_between());
        if !key.is_empty() {
            content = content.child(
                v_flex()
                    .min_w_0()
                    .gap(space(3.))
                    .when(!stacked, |el| el.flex_1())
                    .child(
                        div()
                            .text_size(space(14.))
                            .line_height(space(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(i18n::string(key)),
                    )
                    .when_some(item.help.clone(), |el, text| {
                        el.child(
                            div()
                                .text_size(space(12.))
                                .line_height(space(18.))
                                .text_color(c.muted)
                                .child(text),
                        )
                    }),
            );
        }
        content = content.child(
            h_flex()
                .min_w_0()
                .max_w_full()
                .justify_end()
                .when(stacked, |el| el.w_full())
                .when(!stacked && full, |el| el.w(space(self.width * 0.55)))
                .when(!stacked && !full, |el| el.flex_none())
                .when(color, |el| el.max_w(space(332.)))
                .child((item.control)(window, cx)),
        );
        let surface = if highlight {
            mix(c.navigation, c.primary_container, self.intensity)
        } else {
            c.navigation
        };
        let row = div()
            .id(SharedString::from(format!("setting-row-{key}")))
            .flex()
            .items_center()
            .flex_none()
            .w_full()
            .min_w_0()
            .min_h(space(if item.help.is_some() { 68. } else { 56. }))
            .px(space(if self.width < 540. { 12. } else { 16. }))
            .py(space(10.))
            .mb(space(2.))
            .rounded(space(4.))
            .when(first, |el| el.rounded_t(space(20.)))
            .when(last, |el| el.rounded_b(space(20.)))
            .child(content);
        HoverSurface::new(row, surface, mix(surface, c.hover, 0.38)).into_any_element()
    }

    fn body(
        &self,
        settings: Entity<SettingsController>,
        nav: &Navigation,
        scroll: &ScrollHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let c = self.colors;
        let route = nav.route();
        let mut rows = Vec::new();
        if route.page == Page::AiProviders && settings.read(cx).ai_editor_open() {
            return vec![settings.update(cx, |owner, cx| {
                owner.render_provider_editor(settings.clone(), self.width, c, window, cx)
            })];
        }
        let mut groups = groups_for(route.page, settings.clone());
        if let Some(section) = route.section() {
            groups.retain(|g| section.groups.contains(&g.id));
            groups.sort_by_key(|g| section.groups.iter().position(|id| *id == g.id));
        }
        for (index, group) in groups.into_iter().enumerate() {
            let title = search::group_title(group.id);
            let marked = nav.mark == Some(title);
            if nav.reveal && marked {
                scroll.scroll_to_top_of_item(rows.len())
            }
            if group.id == Group::AiProviders {
                let providers = settings.update(cx, |owner, cx| {
                    owner.render_provider_list(settings.clone(), c, window, cx)
                });
                rows.push(self.enter(providers, 0).into_any_element());
                continue;
            }
            let show_caption = route.section().is_none_or(|section| section.title != title);
            let mut heading = v_flex()
                .flex_none()
                .w_full()
                .when(index > 0, |el| el.pt(space(14.)));
            if show_caption {
                heading = heading.child(caption(title, group_icon(group.id), c));
            }
            // Keep operational instructions. Simple preference groups already
            // carry the description on each row.
            if !matches!(
                group.id,
                Group::Theme
                    | Group::Typography
                    | Group::Language
                    | Group::SshNetwork
                    | Group::Monitoring
                    | Group::RecentConnections
                    | Group::Tabs
            ) && let Some(help) = group.help
            {
                heading = heading.child(
                    div()
                        .px(space(11.))
                        .pb(space(9.))
                        .text_size(space(12.))
                        .line_height(space(18.))
                        .text_color(c.muted)
                        .child(help),
                );
            }
            let items = group.items;
            let mut blocks = Vec::new();
            match group.id {
                Group::Theme => {
                    let (terminal, theme) = items.into_iter().partition(|item| {
                        item.key == "settings.appearance.terminal_cursor_style.label"
                    });
                    blocks.push((heading, theme));
                    blocks.push((
                        caption(
                            "settings.navigation.terminal",
                            Icon::new(IconName::SquareTerminal),
                            c,
                        )
                        .mt(space(14.)),
                        terminal,
                    ));
                }
                Group::Typography => {
                    let (interface, terminal) = items.into_iter().partition(|item| {
                        matches!(
                            item.key,
                            "settings.appearance.font_family.label"
                                | "settings.appearance.interface_font_size.label"
                        )
                    });
                    blocks.push((
                        caption(
                            "settings.navigation.interface_text",
                            group_icon(group.id),
                            c,
                        ),
                        interface,
                    ));
                    blocks.push((
                        caption(
                            "settings.navigation.terminal_text",
                            Icon::new(IconName::SquareTerminal),
                            c,
                        )
                        .mt(space(14.)),
                        terminal,
                    ));
                }
                _ => blocks.push((heading, items)),
            }
            for (heading, items) in blocks {
                let order = rows.len();
                rows.push(self.enter(heading, order).into_any_element());
                let count = items.len();
                for (i, item) in items.into_iter().enumerate() {
                    let hit = nav.mark == Some(item.key);
                    if hit && nav.reveal {
                        scroll.scroll_to_top_of_item(if i == 0 {
                            rows.len() - 1
                        } else {
                            rows.len()
                        });
                    }
                    let row = self.row(
                        group.id,
                        item,
                        i == 0,
                        i + 1 == count,
                        hit || marked,
                        window,
                        cx,
                    );
                    rows.push(
                        self.enter(div().flex_none().w_full().child(row), order)
                            .into_any_element(),
                    );
                }
            }
            if matches!(group.id, Group::Theme | Group::Typography) {
                rows.push(
                    self.enter(terminal_preview(&settings, window, cx), rows.len())
                        .into_any_element(),
                );
            }
        }
        rows
    }

    fn results(
        &self,
        hits: &[Hit],
        state: &Entity<Navigation>,
        cursor: usize,
        cx: &App,
    ) -> Vec<AnyElement> {
        let c = self.colors;
        if hits.is_empty() {
            return vec![
                div()
                    .p_5()
                    .text_center()
                    .text_color(c.muted)
                    .child(i18n::string("settings.navigation.empty"))
                    .into_any_element(),
            ];
        }
        hits.iter()
            .enumerate()
            .map(|(i, hit)| {
                let owner = state.clone();
                let key = hit.key;
                let bg = if i == cursor {
                    c.selected
                } else {
                    c.navigation
                };
                let fg = if i == cursor {
                    c.on_selected
                } else {
                    c.foreground
                };
                let button = nav_button(("settings-hit", i), &hit.title, fg, cx)
                    .aria_selected(i == cursor)
                    .rounded(px(14.))
                    .h(space(58.))
                    .child(
                        h_flex()
                            .w_full()
                            .px(space(14.))
                            .gap(space(8.))
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .flex_1()
                                    .gap(space(2.))
                                    .child(div().truncate().text_color(fg).child(hit.title.clone()))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(space(12.))
                                            .text_color(c.muted)
                                            .child(hit.path.clone()),
                                    ),
                            )
                            .child(Icon::new(AppIcon::Next).size(space(16.))),
                    )
                    .on_click(move |_, window, cx| {
                        owner.update(cx, |nav, cx| nav.open(key, window, cx))
                    });
                self.enter(
                    div()
                        .flex_none()
                        .w_full()
                        .rounded(space(14.))
                        .mb(space(3.))
                        .bg(bg)
                        .child(button),
                    i,
                )
                .into_any_element()
            })
            .collect()
    }
}

pub(in crate::ui) fn render_settings_page(
    settings: Entity<SettingsController>,
    generation: u64,
    destination: Option<SettingsDestination>,
    layout: CatalogLayout,
    window: &mut Window,
    cx: &mut App,
) -> DockedPanel {
    let state = window.use_keyed_state(("app-settings", generation), cx, |window, cx| {
        Navigation::new(settings.downgrade(), destination, window, cx)
    });
    let narrow = layout.width < 560.;
    let (nav, scroll) = state.update(cx, |nav, cx| {
        if !narrow {
            nav.drawer = false;
        }
        let route = nav.route();
        let scroll = if nav.hits.is_some() {
            nav.results_scroll.clone()
        } else if route.page == Page::AiProviders
            && let Some(scroll) = settings.read(cx).ai_editor_scroll()
        {
            scroll
        } else {
            let key = (route.page, route.section);
            if let Some(scroll) = nav.scrolls.get(&key) {
                scroll.clone()
            } else {
                Rc::make_mut(&mut nav.scrolls)
                    .entry(key)
                    .or_default()
                    .clone()
            }
        };
        let snapshot = nav.clone();
        nav.reveal = false;
        (snapshot, scroll)
    });
    let route = nav.route();
    let now = cx.background_executor().now();
    let progress = transition_progress(
        nav.entered,
        Duration::from_millis(255),
        now,
        cx.reduce_motion(),
    );
    let intensity = if nav.mark.is_some() {
        1. - transition_progress(
            nav.entered,
            Duration::from_millis(1250),
            now,
            cx.reduce_motion(),
        )
    } else {
        0.
    };
    if progress < 1. || intensity > 0. {
        window.request_animation_frame();
    }
    let c = transition(
        "settings-colors",
        ShellColors::current(),
        indicator_motion(cx),
        window,
        cx,
    );
    let rail_width = if narrow {
        layout.width.min(288.)
    } else {
        (layout.width * 0.215).clamp(178., 224.)
    };
    let gap = if layout.width < 760. { 14. } else { 26. };
    let width = if narrow {
        layout.width
    } else {
        layout.width - rail_width - gap
    };
    let detail = Detail {
        colors: c,
        width,
        progress,
        intensity,
        direction: nav.direction,
    };
    let mut header = h_flex().flex_none().w_full().h(space(44.)).gap(space(10.));
    if narrow {
        let owner = state.clone();
        header = header.child(
            Button::new("settings-categories")
                .ghost()
                .rounded_full()
                .p_0()
                .size(space(36.))
                .track_focus(&nav.menu_focus)
                .aria_expanded(nav.drawer)
                .accessibility_label(i18n::string("settings.navigation.categories"))
                .child(Icon::new(AppIcon::List).size(space(19.)))
                .on_click(move |_, window, cx| {
                    owner.update(cx, |nav, cx| {
                        nav.drawer = !nav.drawer;
                        if nav.drawer {
                            nav.focus[search::page_title(nav.selection.page)].focus(window, cx);
                        }
                        cx.notify();
                    })
                }),
        );
    }
    let provider_page = route.page == Page::AiProviders && nav.hits.is_none();
    if provider_page {
        header = header.child(
            settings
                .read(cx)
                .provider_header(settings.clone(), width, c, cx),
        );
    } else {
        let title = if nav.hits.is_some() {
            "settings.navigation.results"
        } else if let Some(section) = route.section() {
            header = header
                .child(
                    div()
                        .text_color(c.muted)
                        .text_size(space(15.))
                        .child(i18n::string(search::page_title(route.page))),
                )
                .child(
                    Icon::new(AppIcon::Next)
                        .size(space(15.))
                        .text_color(c.muted),
                );
            section.title
        } else {
            search::page_title(route.page)
        };
        header = header.child(
            detail.enter(
                div()
                    .text_size(space(19.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(i18n::string(title)),
                0,
            ),
        );
    }
    let recording = settings.read(cx).recording_binding().is_some();
    let rows = if let Some(hits) = &nav.hits {
        detail.results(hits, &state, nav.cursor, cx)
    } else {
        detail.body(settings.clone(), &nav, &scroll, window, cx)
    };
    // Both panes scroll behind the floating dock. Only their last items need clearance.
    let content = v_flex()
        .id("settings-content")
        .test_support()
        .w_full()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .children(rows)
        .child(div().flex_none().h(space(12. + layout.nav_clearance)));
    let panel = v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .gap(space(10.))
        .when(narrow, |el| {
            el.child(search_box(&state, &nav, c, window, cx))
        })
        .child(header)
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                // Put the scrollbar hit area in the page gutter, outside row actions.
                .mr(space(-16.))
                .pr(space(16.))
                .child(content)
                .vertical_scrollbar(&scroll),
        );
    let open = narrow && nav.drawer;
    let slide = transition(
        "settings-drawer",
        if open { 1f32 } else { 0. },
        indicator_motion(cx),
        window,
        cx,
    );
    let mut root = h_flex()
        .relative()
        .size_full()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .text_size(space(14.))
        .text_color(c.foreground)
        .gap(space(gap))
        .pr(space(16.))
        .items_start();
    if !narrow {
        root = root.child(div().w(space(rail_width)).flex_none().h_full().child(rail(
            &state,
            &nav,
            c,
            false,
            layout.nav_clearance,
            window,
            cx,
        )));
    }
    root = root.child(panel);
    if narrow && slide > 0. {
        let owner = state.clone();
        root = root
            .child(
                div()
                    .id("settings-scrim")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(c.scrim.opacity(0.38 * slide))
                    .on_click(move |_, _, cx| {
                        owner.update(cx, |nav, cx| {
                            nav.drawer = false;
                            cx.notify();
                        })
                    }),
            )
            .child(
                div()
                    .absolute()
                    .occlude()
                    .top_0()
                    .bottom_0()
                    .left(space((slide - 1.) * rail_width))
                    .w(space(rail_width))
                    .bg(c.canvas)
                    .rounded_r(space(22.))
                    .p(space(12.))
                    .child(rail(
                        &state,
                        &nav,
                        c,
                        true,
                        layout.nav_clearance,
                        window,
                        cx,
                    )),
            );
    }
    let action = (provider_page && !open).then(|| {
        settings
            .read(cx)
            .provider_dock_action(settings.clone(), window, cx)
    });
    let content = div()
        .id("settings-view")
        .size_full()
        .min_h_0()
        .max_w(space(1320.))
        .mx_auto()
        .pl(space(20.))
        .pr(space(4.))
        .pt(space(5.))
        .capture_key_down(move |event: &KeyDownEvent, window, cx| {
            let key = event.keystroke.key.as_str();
            let nav = state.read(cx);
            if key == "k"
                && (event.keystroke.modifiers.platform || event.keystroke.modifiers.control)
                && !recording
            {
                state.update(cx, |nav, cx| {
                    nav.drawer = false;
                    nav.input.update(cx, |input, cx| input.focus(window, cx));
                    cx.notify();
                });
            } else if key == "escape" && nav.drawer {
                state.update(cx, |nav, cx| {
                    nav.menu_focus.focus(window, cx);
                    nav.drawer = false;
                    cx.notify();
                });
            } else if nav.input.focus_handle(cx).is_focused(window)
                && nav.hits.is_some()
                && matches!(key, "up" | "down" | "escape")
            {
                state.update(cx, |nav, cx| {
                    if key == "escape" {
                        nav.clear(window, cx);
                    } else if let Some(hits) = &nav.hits
                        && !hits.is_empty()
                    {
                        nav.cursor = (nav.cursor + if key == "up" { hits.len() - 1 } else { 1 })
                            % hits.len();
                        nav.results_scroll.scroll_to_item(nav.cursor);
                    }
                    cx.notify();
                });
            } else if key == "escape" && provider_page && settings.read(cx).ai_editor_open() {
                settings.update(cx, |owner, cx| {
                    owner.request_ai_leave(window, cx, |_, _, _| {})
                });
            } else {
                return;
            }
            cx.stop_propagation();
        })
        .child(root)
        .into_any_element();
    DockedPanel { content, action }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::features::settings::onboarding::tests::{EmptyCatalog, test_settings_args};
    use gpui_kit::{TestAppContext, WindowBounds, WindowOptions, size, test::TestWindowExt as _};

    struct Harness(Entity<SettingsController>);
    impl Render for Harness {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            window.set_rem_size(px(14.));
            let (generation, destination) = self.0.read(cx).settings_render_request();
            let page = render_settings_page(
                self.0.clone(),
                generation,
                destination,
                CatalogLayout::new(f32::from(window.viewport_size().width) - 40., 0., 0.)
                    .with_bottom_navigation(),
                window,
                cx,
            );
            let prompts = self.0.read(cx).overlay_snapshots(self.0.clone(), cx);
            div()
                .size_full()
                .relative()
                .child(page.test_surface())
                .children(prompts.iter().map(|prompt| {
                    div()
                        .absolute()
                        .inset_0()
                        .child(prompt.render(None, 700., cx))
                }))
        }
    }

    fn with_settings_window(
        cx: &mut TestAppContext,
        test: impl FnOnce(&mut TestAppContext, gpui_kit::AnyWindowHandle, Entity<SettingsController>),
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            miaominal_settings::sync_component_theme(cx);
        });
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let store =
            miaominal_storage::SettingsStore::load_with_path(dir.path().join("settings.toml"))
                .unwrap();
        let args = test_settings_args(
            dir.path(),
            &runtime,
            store,
            SettingsPersistencePort::new(|_, _| {}),
        );
        let (handle, harness) = crate::ui::windowing::open_test_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(1024.), px(690.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                let settings = cx.new(|cx| {
                    SettingsController::new(
                        args,
                        CatalogQueryPort::new(Rc::new(EmptyCatalog)),
                        window,
                        cx,
                    )
                });
                cx.new(|_| Harness(settings))
            },
        );
        let settings = cx.update(|cx| harness.read(cx).0.clone());
        test(cx, handle, settings);
    }

    #[gpui_kit::test]
    fn saved_provider_navigation_and_delete_keep_the_original_until_confirmed(
        cx: &mut TestAppContext,
    ) {
        with_settings_window(cx, |cx, handle, settings| {
            let dir = tempfile::tempdir().unwrap();
            let mut store =
                miaominal_storage::SettingsStore::load_with_path(dir.path().join("settings.toml"))
                    .unwrap();
            let mut data = store.settings().clone();
            for name in ["alpha", "beta"] {
                let mut p = miaominal_settings::AiProviderConfig::new(
                    miaominal_settings::AiProviderKind::Custom,
                );
                p.id = name.into();
                p.name = name.into();
                p.enabled = true;
                p.model = format!("{name}-chat");
                p.base_url = "https://example.com/v1".into();
                data.ai_providers.push(p);
            }
            store.replace(data).unwrap();
            cx.update_window(handle, |_, window, cx| {
                cx.set_reduce_motion(true);
                settings.update(cx, |owner, cx| owner.replace_settings_store(store, cx));
                window.render_frame(cx);
                window.click("settings.pages.ai_providers.title", cx);
                window.render_frame(cx);
                assert!(window.find("ai-row-alpha").visible());
                assert!(window.find("ai-row-beta").visible());
                assert!(window.try_find("ai-edit-alpha").is_none());
                window.click("ai-toggle-alpha", cx);
                window.render_frame(cx);
                assert!(!settings.read(cx).ai_editor_open());
                assert!(!settings.read(cx).settings().ai_providers[0].enabled);
                window.click("ai-disabled", cx);
                window.render_frame(cx);
                assert!(window.try_find("ai-row-alpha").is_none());
                assert!(window.find("ai-row-beta").visible());
                window.click("ai-disabled", cx);
                window.render_frame(cx);
                window.click("ai-toggle-alpha", cx);
                window.render_frame(cx);
                let row = window.find("ai-row-alpha").bounds();
                let switch = window.find("ai-toggle-alpha").bounds();
                assert!(row.contains(&switch.center()));
                window.click_at(
                    "ai-row-alpha",
                    gpui_kit::point(row.size.width - px(5.), row.size.height / 2.),
                    cx,
                );
                window.render_frame(cx);
                assert_eq!(settings.read(cx).ai_editor_id(), Some("alpha"));
                assert!(window.try_find("ai-toggle-alpha").is_none());
                window.click("ai-delete", cx);
                window.render_frame(cx);
                assert!(window.find("ai-confirm").visible());
                window.click("ai-provider-popup-cancel", cx);
                window.render_frame(cx);
                assert_eq!(settings.read(cx).settings().ai_providers.len(), 2);
                window.click(("ai-chip", 0usize), cx);
                window.render_frame(cx);
                let limit = settings.read(cx).forms().ai_provider_context_window_input;
                set_input_value(&limit, "128K", window, cx);
                assert!(settings.read(cx).ai_dirty(cx));
                set_input_value(&limit, "", window, cx);
                assert!(!settings.read(cx).ai_dirty(cx));
                set_input_value(&limit, "1M", window, cx);
                window.render_frame(cx);
                window.click(("ai-nav", 2usize), cx);
                window.render_frame(cx);
                assert_eq!(settings.read(cx).ai_editor_id(), Some("alpha"));
                window.click("ai-discard", cx);
                window.render_frame(cx);
                assert_eq!(settings.read(cx).ai_editor_id(), Some("beta"));
                assert!(!settings.read(cx).ai_dirty(cx));
            })
            .unwrap();
            cx.simulate_window_resize(handle, size(px(420.), px(600.)));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                let body = window.find("settings-content").bounds();
                assert!(window.find("ai-manual").bounds().right() <= body.right());
                window.click("ai-back", cx);
                window.render_frame(cx);
                assert!(!settings.read(cx).ai_editor_open());
                assert!(window.find("ai-row-alpha").visible());
            })
            .unwrap();
        });
    }

    #[gpui_kit::test]
    fn provider_actions_stay_docked_while_the_form_scrolls(cx: &mut TestAppContext) {
        use crate::ui::components::shell_tokens::ShellMetrics;
        with_settings_window(cx, |cx, handle, settings| {
            cx.update_window(handle, |_, window, cx| {
                cx.set_reduce_motion(true);
                window.render_frame(cx);
                window.click("settings.pages.ai_providers.title", cx);
                window.click("ai-provider-add", cx);
            })
            .unwrap();
            cx.simulate_window_resize(handle, size(px(440.), px(380.)));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                let scroll = settings.read(cx).ai_editor_scroll().unwrap();
                assert!(scroll.max_offset().y > px(0.));
                let save = window.find("ai-save").bounds();
                let top = window.viewport_size().height - px(ShellMetrics::NAV_BAR_HEIGHT);
                assert!(save.top() >= top);
                assert!(window.find("ai-cancel").bounds().right() <= save.left());
                assert!(window.try_find("ai-delete").is_none());
                scroll.scroll_to_bottom();
                window.render_frame(cx);
                assert_eq!(window.find("ai-save").bounds(), save);
                assert!(window.find("ai-manual").bounds().bottom() <= top);
            })
            .unwrap();
        });
    }

    #[gpui_kit::test]
    fn manually_added_badges_enter_independently(cx: &mut TestAppContext) {
        with_settings_window(cx, |cx, handle, settings| {
            cx.update_window(handle, |_, window, cx| {
                cx.set_reduce_motion(false);
                window.render_frame(cx);
                window.click("settings.pages.ai_providers.title", cx);
                window.click("ai-provider-add", cx);
            })
            .unwrap();
            for (index, name) in ["a", "b"].into_iter().enumerate() {
                cx.background_executor
                    .advance_clock(Duration::from_millis(400));
                cx.update_window(handle, |_, window, cx| {
                    window.simulate_next_frame(cx);
                    window.render_frame(cx);
                    window.click("ai-manual", cx);
                    let input = settings.read(cx).forms().ai_provider_model_input;
                    set_input_value(&input, name, window, cx);
                    window.click("ai-add-model", cx);
                    window.render_frame(cx);
                    let baseline = window.find("ai-manual").bounds().center().y;
                    assert!(window.find(("ai-chip", index)).bounds().center().y > baseline);
                    if index > 0 {
                        assert_eq!(
                            window.find(("ai-chip", 0usize)).bounds().center().y,
                            baseline
                        );
                    }
                })
                .unwrap();
            }
        });
    }

    #[gpui_kit::test]
    fn inline_provider_draft_guards_navigation_and_supports_undo(cx: &mut TestAppContext) {
        with_settings_window(cx, |cx, handle, settings| {
            cx.update_window(handle, |_, window, cx| {
                cx.set_reduce_motion(true);
                window.render_frame(cx);
                window.click("settings.pages.ai_providers.title", cx);
                window.render_frame(cx);
                window.click("ai-provider-add", cx);
                window.render_frame(cx);
                assert!(window.find("ai-connection").visible());
                assert!(!settings.read(cx).ai_dirty(cx));
                window.click("ai-cancel", cx);
                window.render_frame(cx);
                assert!(!settings.read(cx).ai_editor_open());
                window.click("ai-provider-add", cx);
                window.render_frame(cx);
                window.click("ai-manual", cx);
                window.render_frame(cx);
                let input = settings.read(cx).forms().ai_provider_model_input;
                set_input_value(&input, "alpha,beta", window, cx);
                window.render_frame(cx);
                window.click("ai-add-model", cx);
                window.render_frame(cx);
                window.click("ai-connection", cx);
                window.render_frame(cx);
                window.click(("ai-chip", 0usize), cx);
                window.render_frame(cx);
                assert!(window.find("ai-reset-model").visible());
                window.click(("ai-remove", 1usize), cx);
                window.render_frame(cx);
                window.click("ai-confirm", cx);
                window.render_frame(cx);
                window.click("ai-undo", cx);
                window.render_frame(cx);
                assert!(window.find(("ai-chip", 1usize)).visible());
                window.click("ai-cancel", cx);
                window.render_frame(cx);
                window.click("ai-provider-popup-cancel", cx);
                window.render_frame(cx);
                assert!(settings.read(cx).ai_dirty(cx));
                window.click("settings.pages.connections.title", cx);
                window.render_frame(cx);
                assert!(settings.read(cx).ai_editor_open());
                window.click("ai-discard", cx);
                window.render_frame(cx);
                assert!(!settings.read(cx).ai_editor_open());
                assert_eq!(
                    window.find("settings.pages.connections.title").selected(),
                    Some(true)
                );
            })
            .unwrap();
        });
    }

    #[gpui_kit::test]
    fn seed_swatches_show_their_actual_colors_and_open_the_picker(cx: &mut TestAppContext) {
        with_settings_window(cx, |cx, handle, settings| {
            // Let the settings rows finish fading in before checking their paint.
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            cx.background_executor
                .advance_clock(Duration::from_millis(350));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                let quads = window.painted_quads();
                for (hex, color, _) in ACCENTS {
                    assert!(
                        quads
                            .iter()
                            .any(|quad| quad.background == gpui_kit::Background::from(rgb(color))),
                        "missing opaque swatch for {hex}"
                    );
                }

                let picker = settings.read(cx).forms().seed_color_picker;
                window.click("settings-palette", cx);
                assert!(picker.read(cx).is_open());
                picker.update(cx, |state, cx| state.set_open(false, cx));
                window.render_frame(cx);
                window.click_at("settings-palette", gpui_kit::point(px(24.), px(6.)), cx);
                assert!(picker.read(cx).is_open());
            })
            .unwrap();
        });
    }

    #[gpui_kit::test]
    fn settings_navigation_mounts_real_fields_and_preserves_search_targets(
        cx: &mut TestAppContext,
    ) {
        with_settings_window(cx, |cx, handle, settings| {
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                let theme = window
                    .find("settings.appearance.theme_group.title")
                    .bounds();
                let body = window.find("settings-content").bounds();
                assert!(body.left() > theme.right());
                assert!(
                    window
                        .find("setting-row-settings.appearance.dark_mode.label")
                        .visible()
                );
                window.click("settings.pages.connections.title", cx);
                window.render_frame(cx);
                assert!(
                    window
                        .find("setting-row-settings.connections.ssh_keepalive_interval.label")
                        .visible()
                );
            })
            .unwrap();
            cx.background_executor
                .advance_clock(Duration::from_millis(350));
            cx.update_window(handle, |_, window, cx| {
                window.simulate_next_frame(cx);
                window.render_frame(cx);
                assert_eq!(
                    window.find("settings.navigation.ssh").selected(),
                    Some(true)
                );
                let before = settings.read(cx).settings().ssh_keepalive_max;
                window.click("settings-keepalive-max-inc", cx);
                assert_eq!(settings.read(cx).settings().ssh_keepalive_max, before + 1);
                window.click("settings.navigation.ssh", cx);
                window.render_frame(cx);
                assert_eq!(window.find("settings.navigation.ssh").focused(), Some(true));
                window.press("down", cx);
                window.render_frame(cx);
                assert_eq!(
                    window.find("settings.navigation.hosts").selected(),
                    Some(true)
                );
                window.render_frame(cx);
                assert!(
                    window
                        .find("setting-row-settings.connections.recent_count.label")
                        .visible()
                );
                cx.set_reduce_motion(true);
                window.click("settings.pages.appearance.title", cx);
                window.render_frame(cx);
                window.click("settings.appearance.typography_group.title", cx);
                window.render_frame(cx);
                assert!(window.find("settings-interface-font-family").visible());
                window.click("settings.pages.connections.title", cx);
                window.render_frame(cx);
                assert_eq!(
                    window.find("settings.navigation.hosts").selected(),
                    Some(true)
                );
                window.click("settings-search", cx);
                window.input("keepalive", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                assert!(window.find(("settings-hit", 0usize)).visible());
                window.press("enter", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                assert_eq!(
                    window.find("settings.navigation.ssh").selected(),
                    Some(true)
                );
                for page in PAGES {
                    window.click(search::page_title(page), cx);
                    window.render_frame(cx);
                    assert_eq!(window.find(search::page_title(page)).selected(), Some(true));
                    let (row_id, control) = match page {
                        Page::Sync => (
                            "setting-row-settings.sync.status.state.label",
                            window.find("settings-sync-state"),
                        ),
                        Page::Vault => {
                            let row = "setting-row-settings.sync.vault.auto_lock_duration.label";
                            (row, window.within(row).find("input"))
                        }
                        _ => continue,
                    };
                    let right = window.find(row_id).bounds().right() - px(16.);
                    assert!(
                        (right - control.bounds().right()).abs() <= px(1.),
                        "{page:?}: expected {right:?}, got {:?}",
                        control.bounds()
                    );
                }
                settings
                    .read(cx)
                    .request_settings_destination(SettingsDestination::SshBridgeSecurity);
                window.render_frame(cx);
                window.render_frame(cx);
                assert!(
                    window
                        .find("setting-row-settings.openssh_integration.security.pending_label")
                        .visible()
                );
            })
            .unwrap();
            cx.simulate_window_resize(handle, size(px(480.), px(580.)));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("settings-categories", cx);
                window.render_frame(cx);
                window.click("settings.pages.connections.title", cx);
                window.render_frame(cx);
                window.click("settings.navigation.desktop", cx);
                window.render_frame(cx);
                assert!(window.find("setting-row-rdp.client").visible());
                assert!(window.try_find("settings-rail").is_none());
                let segment = |index: usize| {
                    gpui_kit::ElementId::from((
                        gpui_kit::ElementId::from("settings-rdp-client"),
                        format!("item-{index}"),
                    ))
                };
                assert_eq!(window.find(segment(0)).selected(), Some(true));
                window.click(segment(1), cx);
                window.render_frame(cx);
                assert_eq!(window.find(segment(1)).selected(), Some(true));
                assert!(window.find("rdp-browse").visible());
                window.click(segment(0), cx);
                window.render_frame(cx);
                assert!(window.try_find("rdp-browse").is_none());
            })
            .unwrap();
        });
    }
}
