use super::*;
use crate::ui::i18n;
use gpui_kit::component::table::ColumnSort;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

impl SftpBrowserSide {
    fn id_segment(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Remote => "remote",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) struct SftpBrowserSelectionModifiers {
    pub(in crate::ui) shift: bool,
    pub(in crate::ui) toggle: bool,
}

impl SftpBrowserSelectionModifiers {
    fn from_gpui(modifiers: gpui_kit::Modifiers) -> Self {
        Self {
            shift: modifiers.shift,
            toggle: modifiers.control || modifiers.platform,
        }
    }

    pub(in crate::ui) fn modified(self) -> bool {
        self.shift || self.toggle
    }
}

#[derive(Clone, Debug)]
pub(in crate::ui) struct SftpBrowserTableRow {
    pub(in crate::ui) path: String,
    pub(in crate::ui) name: SharedString,
    pub(in crate::ui) is_directory: bool,
    pub(in crate::ui) kind: miaominal_sftp::SftpEntryKind,
    pub(in crate::ui) size: Option<u64>,
    pub(in crate::ui) type_label: SharedString,
    pub(in crate::ui) modified: Option<SystemTime>,
    pub(in crate::ui) attributes: Option<SharedString>,
    pub(in crate::ui) owner: Option<SharedString>,
    pub(in crate::ui) depth: usize,
    pub(in crate::ui) is_expanded: bool,
    pub(in crate::ui) is_loading_children: bool,
}

impl SftpBrowserTableRow {
    pub(in crate::ui) fn from_local(entry: &LocalSftpEntry) -> Self {
        let kind = if entry.is_directory {
            miaominal_sftp::SftpEntryKind::Directory
        } else if entry.is_symlink {
            miaominal_sftp::SftpEntryKind::Symlink
        } else {
            miaominal_sftp::SftpEntryKind::File
        };

        Self {
            path: entry.path.display().to_string(),
            name: entry.filename.clone().into(),
            is_directory: entry.is_directory,
            kind,
            size: entry.size,
            type_label: Self::localized_type_label(SftpBrowserSide::Local, kind).into(),
            modified: entry.modified,
            attributes: entry.attributes.clone().map(Into::into),
            owner: entry.owner.clone().map(Into::into),
            depth: 0,
            is_expanded: false,
            is_loading_children: false,
        }
    }

    pub(in crate::ui) fn from_remote(entry: &SftpEntry) -> Self {
        let type_label: SharedString =
            Self::localized_type_label(SftpBrowserSide::Remote, entry.kind).into();

        Self {
            path: entry.path.clone(),
            name: entry.filename.clone().into(),
            is_directory: entry.kind == miaominal_sftp::SftpEntryKind::Directory,
            kind: entry.kind,
            size: entry.size,
            type_label,
            modified: entry.modified,
            attributes: entry.attributes.clone().map(Into::into),
            owner: entry.owner.clone().map(Into::into),
            depth: 0,
            is_expanded: false,
            is_loading_children: false,
        }
    }

    fn refresh_localized_text(&mut self, side: SftpBrowserSide) {
        self.type_label = Self::localized_type_label(side, self.kind).into();
    }

    fn localized_type_label(side: SftpBrowserSide, kind: miaominal_sftp::SftpEntryKind) -> String {
        match (side, kind) {
            (SftpBrowserSide::Local, miaominal_sftp::SftpEntryKind::Directory) => {
                i18n::string("sftp_browser.types.folder")
            }
            (_, miaominal_sftp::SftpEntryKind::Directory) => {
                i18n::string("sftp_browser.types.directory")
            }
            (_, miaominal_sftp::SftpEntryKind::Symlink) => {
                i18n::string("sftp_browser.types.symlink")
            }
            (_, miaominal_sftp::SftpEntryKind::Other) => i18n::string("sftp_browser.types.other"),
            (_, miaominal_sftp::SftpEntryKind::File) => i18n::string("sftp_browser.types.file"),
        }
    }
}

pub(in crate::ui) struct SftpBrowserTableDelegate {
    side: SftpBrowserSide,
    controller: Option<WeakEntity<SftpController>>,
    tab_id: Option<TabId>,
    source_rows: Vec<SftpBrowserTableRow>,
    children_source: HashMap<String, Vec<SftpBrowserTableRow>>,
    expanded_paths: HashSet<String>,
    // Virtual rows retain their final hitboxes. Animate only the exposed range.
    tree_reveal: Option<(std::ops::Range<usize>, std::time::Instant)>,
    loading_paths: HashSet<String>,
    rows: Vec<SftpBrowserTableRow>,
    selected_row: Option<usize>,
    selected_paths: HashSet<String>,
    primary_selected_path: Option<String>,
    empty_message: SharedString,
    loading: bool,
    sort_state: Option<(usize, ColumnSort)>,
    available_width: Pixels,
    scroll_clearance_rows: usize,
    hidden_columns: HashSet<usize>,
    visible_col_map: Vec<usize>,
    pending_select_modifiers: SftpBrowserSelectionModifiers,
    pub(in crate::ui) nested_context_menu_requested: bool,
    pub(in crate::ui) inline_rename_path: Option<String>,
}

impl SftpBrowserTableDelegate {
    pub(in crate::ui) fn new(side: SftpBrowserSide) -> Self {
        let hidden_columns = HashSet::from([4usize, 5usize]);
        let visible_col_map = (0..6usize)
            .filter(|i| !hidden_columns.contains(i))
            .collect();

        Self {
            side,
            controller: None,
            tab_id: None,
            source_rows: Vec::new(),
            children_source: HashMap::new(),
            expanded_paths: HashSet::new(),
            tree_reveal: None,
            loading_paths: HashSet::new(),
            rows: Vec::new(),
            selected_row: None,
            selected_paths: HashSet::new(),
            primary_selected_path: None,
            empty_message: Self::localized_empty_message(side).into(),
            loading: false,
            sort_state: None,
            available_width: px(0.),
            scroll_clearance_rows: 0,
            hidden_columns,
            visible_col_map,
            pending_select_modifiers: SftpBrowserSelectionModifiers::default(),
            nested_context_menu_requested: false,
            inline_rename_path: None,
        }
    }

    pub(in crate::ui) fn set_controller(&mut self, controller: WeakEntity<SftpController>) {
        self.controller = Some(controller);
    }

    pub(in crate::ui) fn set_rows(
        &mut self,
        rows: Vec<SftpBrowserTableRow>,
        loading: bool,
        tab_id: TabId,
    ) {
        self.source_rows = rows;
        self.loading = loading;
        self.empty_message = Self::localized_empty_message(self.side).into();
        self.tab_id = Some(tab_id);
        self.children_source.clear();
        self.expanded_paths.clear();
        self.loading_paths.clear();
        self.apply_sort();
    }

    pub(in crate::ui) fn row(&self, row_ix: usize) -> Option<&SftpBrowserTableRow> {
        self.rows.get(row_ix)
    }

    pub(in crate::ui) fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn set_scroll_clearance_rows(&mut self, rows: usize) {
        self.scroll_clearance_rows = rows;
    }

    pub(in crate::ui) fn directory_paths_in_selection(
        &self,
        selected_paths: &[std::path::PathBuf],
    ) -> Vec<std::path::PathBuf> {
        let selected_by_display: HashMap<_, _> = selected_paths
            .iter()
            .map(|path| (path.display().to_string(), path))
            .collect();

        self.rows
            .iter()
            .filter(|row| row.is_directory)
            .filter_map(|row| {
                selected_by_display
                    .get(&row.path)
                    .map(|path| path.as_path().to_path_buf())
            })
            .collect()
    }

    pub(in crate::ui) fn tab_id(&self) -> Option<TabId> {
        self.tab_id
    }

    pub(in crate::ui) fn row_index_by_path(&self, path: &str) -> Option<usize> {
        self.rows.iter().position(|row| row.path == path)
    }

    pub(in crate::ui) fn paths_in_row_range(
        &self,
        start_row: usize,
        end_row: usize,
    ) -> Vec<String> {
        if self.rows.is_empty() {
            return Vec::new();
        }

        let start_row = start_row.min(self.rows.len().saturating_sub(1));
        let end_row = end_row.min(self.rows.len().saturating_sub(1));
        let (start_row, end_row) = if start_row <= end_row {
            (start_row, end_row)
        } else {
            (end_row, start_row)
        };

        self.rows[start_row..=end_row]
            .iter()
            .map(|row| row.path.clone())
            .collect()
    }

    pub(in crate::ui) fn take_pending_select_modifiers(&mut self) -> SftpBrowserSelectionModifiers {
        let modifiers = self.pending_select_modifiers;
        self.pending_select_modifiers = SftpBrowserSelectionModifiers::default();
        modifiers
    }

    pub(in crate::ui) fn set_selected_paths(
        &mut self,
        paths: Vec<String>,
        primary_path: Option<String>,
    ) {
        let mut first_path = None;
        let mut selected_paths = HashSet::new();

        for path in paths {
            if first_path.is_none() {
                first_path = Some(path.clone());
            }
            selected_paths.insert(path);
        }

        self.primary_selected_path = primary_path.or(first_path);
        self.selected_paths = selected_paths;
        self.selected_row = self
            .primary_selected_path
            .as_deref()
            .and_then(|path| self.row_index_by_path(path));
    }

    pub(in crate::ui) fn select_context_path(&mut self, path: String) -> bool {
        if self.selected_paths.contains(&path) {
            return false;
        }

        self.set_selected_paths(vec![path.clone()], Some(path));
        true
    }

    pub(in crate::ui) fn has_single_selection(&self) -> bool {
        self.selected_paths.len() == 1
    }

    pub(in crate::ui) fn set_loading(&mut self, loading: bool) {
        self.loading = loading;
    }

    pub(in crate::ui) fn receive_children(
        &mut self,
        path: String,
        children: Vec<SftpBrowserTableRow>,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.loading_paths.remove(&path);
        self.children_source.insert(path.clone(), children);
        self.set_directory_expanded(path, true, cx);
        cx.notify();
    }

    pub(in crate::ui) fn refresh_localized_text(&mut self) {
        self.empty_message = Self::localized_empty_message(self.side).into();
        for row in &mut self.source_rows {
            row.refresh_localized_text(self.side);
        }
        for children in self.children_source.values_mut() {
            for row in children {
                row.refresh_localized_text(self.side);
            }
        }
        self.apply_sort();
    }

    fn localized_empty_message(side: SftpBrowserSide) -> String {
        match side {
            SftpBrowserSide::Local => i18n::string("sftp_browser.empty.local"),
            SftpBrowserSide::Remote => i18n::string("sftp_browser.empty.remote"),
        }
    }

    fn column_label(col_ix: usize) -> String {
        match col_ix {
            0 => i18n::string("sftp_browser.columns.name"),
            1 => i18n::string("sftp_browser.columns.size"),
            2 => i18n::string("sftp_browser.columns.type"),
            3 => i18n::string("sftp_browser.columns.modified"),
            4 => i18n::string("sftp_browser.columns.attributes"),
            _ => i18n::string("sftp_browser.columns.owner"),
        }
    }

    fn apply_sort(&mut self) {
        self.tree_reveal = None;
        self.rows = Vec::new();
        let source = self.source_rows.clone();
        self.flatten_into_visible(&source, 0);
        self.selected_row = self
            .primary_selected_path
            .as_deref()
            .and_then(|path| self.row_index_by_path(path));
    }

    fn flatten_into_visible(&mut self, entries: &[SftpBrowserTableRow], depth: usize) {
        let mut sorted = entries.to_vec();
        if let Some((col_ix, sort)) = self.sort_state
            && !matches!(sort, ColumnSort::Default)
        {
            sorted.sort_by(|left, right| Self::compare_rows(left, right, col_ix, sort));
        } else {
            sorted.sort_by(|left, right| {
                right
                    .is_directory
                    .cmp(&left.is_directory)
                    .then_with(|| Self::compare_text(left.name.as_ref(), right.name.as_ref()))
            });
        }

        for mut row in sorted {
            row.depth = depth;
            row.is_expanded = self.expanded_paths.contains(&row.path);
            row.is_loading_children = self.loading_paths.contains(&row.path);
            let path = row.path.clone();
            let is_directory = row.is_directory;
            let is_expanded = row.is_expanded;
            self.rows.push(row);
            if is_directory
                && is_expanded
                && let Some(children) = self.children_source.get(&path).cloned()
            {
                self.flatten_into_visible(&children, depth + 1);
            }
        }
    }

    fn compare_rows(
        left: &SftpBrowserTableRow,
        right: &SftpBrowserTableRow,
        col_ix: usize,
        sort: ColumnSort,
    ) -> Ordering {
        let directory_order = right.is_directory.cmp(&left.is_directory);
        if directory_order != Ordering::Equal {
            return directory_order;
        }

        let order = match col_ix {
            0 => Self::compare_text(left.name.as_ref(), right.name.as_ref()),
            1 => left.size.cmp(&right.size),
            2 => Self::compare_text(left.type_label.as_ref(), right.type_label.as_ref()),
            3 => left.modified.cmp(&right.modified),
            4 => {
                Self::compare_optional_text(left.attributes.as_deref(), right.attributes.as_deref())
            }
            _ => Self::compare_optional_text(left.owner.as_deref(), right.owner.as_deref()),
        };

        let order = match sort {
            ColumnSort::Ascending => order,
            ColumnSort::Descending => order.reverse(),
            ColumnSort::Default => Ordering::Equal,
        };

        if order == Ordering::Equal {
            Self::compare_text(left.path.as_str(), right.path.as_str())
        } else {
            order
        }
    }

    fn compare_text(left: &str, right: &str) -> Ordering {
        left.to_lowercase().cmp(&right.to_lowercase())
    }

    fn compare_optional_text(left: Option<&str>, right: Option<&str>) -> Ordering {
        match (left, right) {
            (Some(left), Some(right)) => Self::compare_text(left, right),
            (Some(_), None) => Ordering::Greater,
            (None, Some(_)) => Ordering::Less,
            (None, None) => Ordering::Equal,
        }
    }

    fn set_directory_expanded(&mut self, path: String, expanded: bool, cx: &App) {
        let parent = self.row_index_by_path(&path);
        let before = self.rows.len();
        if expanded {
            self.expanded_paths.insert(path);
        } else {
            self.expanded_paths.remove(&path);
        }
        self.apply_sort();
        if !cx.reduce_motion()
            && let Some(parent) = parent
            && before != self.rows.len()
        {
            let first = parent + 1;
            // On collapse, soften the rows which filled the removed subtree.
            let end = if expanded {
                first + self.rows.len().saturating_sub(before)
            } else {
                self.rows.len()
            };
            self.tree_reveal = Some((first..end, cx.background_executor().now()));
        }
    }

    pub(in crate::ui) fn set_available_width(&mut self, width: Pixels) -> bool {
        let diff = ((self.available_width - width) / px(1.0)).abs();
        if diff > 1.0 {
            self.available_width = width;
            true
        } else {
            false
        }
    }

    pub(in crate::ui) fn cancel_expand(&mut self, path: &str) {
        self.loading_paths.remove(path);
        self.apply_sort();
    }

    pub(in crate::ui) fn cancel_all_loading(&mut self) {
        self.loading = false;
        self.loading_paths.clear();
        self.apply_sort();
    }

    pub(in crate::ui) fn take_nested_context_menu_requested(&mut self) -> bool {
        let v = self.nested_context_menu_requested;
        self.nested_context_menu_requested = false;
        v
    }

    fn compute_visible_col_map(&mut self) {
        self.visible_col_map = (0..6usize)
            .filter(|i| !self.hidden_columns.contains(i))
            .collect();
    }

    pub(in crate::ui) fn set_hidden_columns(&mut self, hidden_columns: Vec<usize>) {
        self.hidden_columns = hidden_columns.into_iter().collect();
        if self.hidden_columns.len() >= 6 {
            self.hidden_columns = HashSet::from([4usize, 5usize]);
        }
        self.compute_visible_col_map();
        self.sort_state = self
            .sort_state
            .filter(|(sorted_ix, _)| !self.hidden_columns.contains(sorted_ix));
    }

    pub(in crate::ui) fn hidden_columns(&self) -> Vec<usize> {
        let mut columns: Vec<usize> = self.hidden_columns.iter().copied().collect();
        columns.sort_unstable();
        columns
    }

    pub(in crate::ui) fn toggle_column_visibility(&mut self, orig_col_ix: usize) {
        if self.hidden_columns.contains(&orig_col_ix) {
            self.hidden_columns.remove(&orig_col_ix);
        } else if self.visible_col_map.len() > 1 {
            self.hidden_columns.insert(orig_col_ix);
        }
        self.compute_visible_col_map();
        self.sort_state = self
            .sort_state
            .filter(|(sorted_ix, _)| !self.hidden_columns.contains(sorted_ix));
    }
}

const SFTP_BASE_COLUMN_WIDTHS: [f32; 6] = [240.0, 96.0, 92.0, 168.0, 120.0, 108.0];
const SFTP_MIN_NAME_COLUMN_WIDTH: f32 = 140.0;
const SFTP_TABLE_RESERVED_CHROME_WIDTH: f32 = 24.0;

fn sftp_column_width(
    orig_col_ix: usize,
    available_width: Pixels,
    hidden_columns: &HashSet<usize>,
) -> Pixels {
    let base = SFTP_BASE_COLUMN_WIDTHS[orig_col_ix];
    if orig_col_ix != 0 || available_width <= px(0.0) {
        return px(base);
    }

    let usable = (available_width.as_f32() - SFTP_TABLE_RESERVED_CHROME_WIDTH).max(0.0);
    let metadata_total: f32 = SFTP_BASE_COLUMN_WIDTHS
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(ix, _)| !hidden_columns.contains(ix))
        .map(|(_, width)| *width)
        .sum();
    px((usable - metadata_total).max(SFTP_MIN_NAME_COLUMN_WIDTH))
}

impl TableDelegate for SftpBrowserTableDelegate {
    fn columns_count(&self, _: &App) -> usize {
        self.visible_col_map.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
            + if self.rows.is_empty() {
                0
            } else {
                self.scroll_clearance_rows
            }
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let orig_col_ix = self.visible_col_map.get(col_ix).copied().unwrap_or(col_ix);
        let sort = self
            .sort_state
            .and_then(|(sorted_orig_ix, sort)| (sorted_orig_ix == orig_col_ix).then_some(sort));

        let width = sftp_column_width(orig_col_ix, self.available_width, &self.hidden_columns);

        match orig_col_ix {
            0 => Column::new("name", Self::column_label(0))
                .sort(sort.unwrap_or(ColumnSort::Default))
                .width(width)
                .fixed_left()
                .resizable(true),
            1 => Column::new("size", Self::column_label(1))
                .sort(sort.unwrap_or(ColumnSort::Default))
                .width(width)
                .text_right()
                .resizable(true),
            2 => Column::new("type", Self::column_label(2))
                .sort(sort.unwrap_or(ColumnSort::Default))
                .width(width)
                .resizable(true),
            3 => Column::new("modified", Self::column_label(3))
                .sort(sort.unwrap_or(ColumnSort::Default))
                .width(width)
                .resizable(true),
            4 => Column::new("attributes", Self::column_label(4))
                .sort(sort.unwrap_or(ColumnSort::Default))
                .width(width)
                .resizable(true),
            _ => Column::new("owner", Self::column_label(5))
                .sort(sort.unwrap_or(ColumnSort::Default))
                .width(width)
                .resizable(true),
        }
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) {
        let orig_col_ix = self.visible_col_map.get(col_ix).copied().unwrap_or(col_ix);
        self.sort_state = Some((orig_col_ix, sort));
        self.apply_sort();
    }

    fn render_th(
        &mut self,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let orig_col_ix = self.visible_col_map.get(col_ix).copied().unwrap_or(col_ix);
        let col_name: SharedString = Self::column_label(orig_col_ix).into();
        let hidden_columns = self.hidden_columns.clone();
        let table = cx.entity().clone();
        let controller = self.controller.clone();
        let side = self.side;

        div()
            .id(("sftp-th-menu", orig_col_ix))
            .size_full()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|table, _: &MouseDownEvent, _, cx| {
                    table.set_right_clicked_row(None, cx);
                    table.delegate_mut().nested_context_menu_requested = true;
                }),
            )
            .child(col_name)
            .context_menu(move |menu, _window, _cx| {
                (0..6).fold(menu, |menu, i| {
                    let is_visible = !hidden_columns.contains(&i);
                    let table = table.clone();
                    let controller = controller.clone();
                    let name = Self::column_label(i);
                    menu.item(PopupMenuItem::new(name).checked(is_visible).on_click(
                        move |_, _, cx| {
                            table.update(cx, |table, cx| {
                                let hidden_columns = {
                                    let delegate = table.delegate_mut();
                                    delegate.toggle_column_visibility(i);
                                    delegate.hidden_columns()
                                };
                                if let Some(controller) =
                                    controller.as_ref().and_then(WeakEntity::upgrade)
                                {
                                    controller.update(cx, |controller, cx| {
                                        controller.emit(
                                            AppCommand::PersistSftpBrowserHiddenColumns {
                                                side,
                                                hidden_columns,
                                            },
                                            cx,
                                        );
                                    });
                                }
                                table.refresh(cx);
                            });
                        },
                    ))
                })
            })
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let title = match self.side {
            SftpBrowserSide::Local => i18n::string("sftp_browser.empty.local_title"),
            SftpBrowserSide::Remote => i18n::string("sftp_browser.empty.remote_title"),
        };
        crate::ui::components::empty_state::EmptyState::new(AppIcon::Folder, title)
            .description(self.empty_message.clone())
            .size(crate::ui::components::empty_state::EmptyStateSize::Compact)
            .min_height(0.0)
            .build()
            .into_any_element()
    }

    fn render_tr(
        &mut self,
        row_ix: usize,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        if row_ix >= self.rows.len() {
            // Scroll-only space below the files; it has no file actions or selection.
            return div().id(("sftp-scroll-clearance", row_ix));
        }
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let row_path = self
            .rows
            .get(row_ix)
            .map(|row| row.path.clone())
            .unwrap_or_default();
        let is_selected = self.selected_paths.contains(&row_path);
        let select_path = row_path.clone();
        let context_path = row_path.clone();
        let row_id = SharedString::from(format!(
            "sftp-row-{}-{}",
            self.side.id_segment(),
            row_path.as_str()
        ));

        let mut opacity = 1.;
        if let Some((range, start)) = &self.tree_reveal {
            let progress = crate::ui::components::animation::transition_progress(
                *start,
                crate::ui::components::animation::CONTAINER_TRANSITION_DURATION,
                cx.background_executor().now(),
                cx.reduce_motion(),
            );
            if progress >= 1. {
                self.tree_reveal = None;
            } else if range.contains(&row_ix) {
                opacity = 0.24 + 0.76 * progress;
                window.request_animation_frame();
            }
        }
        div()
            .id(row_id)
            .opacity(opacity)
            .when(is_selected, |this| {
                this.relative()
                    .text_color(rgb(roles.on_secondary_container))
                    .child(
                        div()
                            .absolute()
                            .left(px(4.0))
                            .right(px(4.0))
                            .top(px(2.0))
                            .bottom(px(2.0))
                            .rounded(px(16.0))
                            .bg(rgb(roles.secondary_container)),
                    )
            })
            .on_click(cx.listener(move |table, e: &ClickEvent, _window, cx| {
                cx.stop_propagation();
                let modifiers = SftpBrowserSelectionModifiers::from_gpui(e.modifiers());
                let delegate = table.delegate_mut();
                delegate.pending_select_modifiers = modifiers;
                if !modifiers.modified() {
                    delegate
                        .set_selected_paths(vec![select_path.clone()], Some(select_path.clone()));
                }
                table.set_right_clicked_row(None, cx);
                cx.emit(TableEvent::SelectRow(row_ix));
                if e.click_count() == 2 {
                    cx.emit(TableEvent::DoubleClickedRow(row_ix));
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |table, _: &MouseDownEvent, _window, cx| {
                    if table
                        .delegate_mut()
                        .select_context_path(context_path.clone())
                    {
                        cx.notify();
                    }
                }),
            )
    }

    fn loading(&self, _: &App) -> bool {
        self.loading
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let material = miaominal_settings::current_theme().material;
        let roles = material.roles;
        let text_muted = crate::ui::theme::palette_tone_rgb(
            material.palettes.neutral_variant,
            if material.dark { 65 } else { 50 },
        );
        let Some(row) = self.rows.get(row_ix) else {
            return div().into_any_element();
        };
        let is_selected = self.selected_paths.contains(&row.path);

        let orig_col_ix = self.visible_col_map.get(col_ix).copied().unwrap_or(col_ix);

        match orig_col_ix {
            0 => {
                let depth = row.depth;
                let is_directory = row.is_directory;
                let is_expanded = row.is_expanded;
                let is_loading = row.is_loading_children;
                let expand_path = row.path.clone();
                let disclosure_id = SharedString::from(format!(
                    "sftp-disclosure-{}-{}",
                    self.side.id_segment(),
                    row.path.as_str()
                ));
                let angle = if is_directory {
                    let t = gpui_kit::base::motion::transition(
                        (disclosure_id.clone(), "rotation"),
                        if is_expanded { 1f32 } else { 0. },
                        crate::ui::components::animation::indicator_motion(cx),
                        window,
                        cx,
                    );
                    gpui_kit::radians(t * std::f32::consts::FRAC_PI_2)
                } else {
                    gpui_kit::radians(0.)
                };
                let icon = if row.kind == miaominal_sftp::SftpEntryKind::Symlink {
                    AppIcon::FolderSymlink
                } else if row.is_directory {
                    if row.is_expanded || row.is_loading_children {
                        AppIcon::FolderOpen
                    } else {
                        AppIcon::Folder
                    }
                } else {
                    AppIcon::File
                };
                let name_icon_size = px(18.0);
                let icon_tint = if is_selected {
                    roles.on_secondary_container
                } else if row.is_directory {
                    roles.primary
                } else if row.kind == miaominal_sftp::SftpEntryKind::Symlink {
                    roles.tertiary
                } else {
                    roles.on_surface_variant
                };
                let name = row.name.clone();
                let is_renaming = self.inline_rename_path.as_deref() == Some(row.path.as_str());

                if is_renaming
                    && let Some(inline_rename_input) = self
                        .controller
                        .as_ref()
                        .and_then(WeakEntity::upgrade)
                        .map(|controller| controller.read(cx).inline_rename_input())
                {
                    return h_flex()
                        .w_full()
                        .h_full()
                        .items_center()
                        .gap_1()
                        .overflow_hidden()
                        .pl(px(4.0 + 16.0 * depth as f32))
                        .child(
                            div()
                                .w(px(16.0))
                                .h(px(16.0))
                                .flex()
                                .items_center()
                                .justify_center(),
                        )
                        .child(
                            div()
                                .w(px(20.0))
                                .h(px(20.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(render_system_file_icon(
                                    row,
                                    icon,
                                    icon_tint,
                                    name_icon_size,
                                    window,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_mouse_down(MouseButton::Right, |_, _, cx| {
                                    // The input handles the press before this wrapper; do not
                                    // let the table's empty menu steal its focus afterwards.
                                    cx.stop_propagation();
                                })
                                .capture_any_mouse_down(cx.listener(
                                    |table, event: &MouseDownEvent, _, _| {
                                        if event.button == MouseButton::Right {
                                            table.delegate_mut().nested_context_menu_requested =
                                                true;
                                        }
                                    },
                                ))
                                .child(
                                    HintedInput::new(&inline_rename_input)
                                        .appearance(false)
                                        .border_1()
                                        .border_color(rgb(roles.primary))
                                        .small()
                                        .w_full(),
                                ),
                        )
                        .into_any_element();
                }

                h_flex()
                    .w_full()
                    .h_full()
                    .items_center()
                    .gap_1()
                    .overflow_hidden()
                    .pl(px(4.0 + 16.0 * depth as f32))
                    .child(
                        div()
                            .w(px(16.0))
                            .h(px(16.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(is_directory && is_loading, |this| {
                                this.child(
                                    Icon::new(IconName::LoaderCircle)
                                        .small()
                                        .text_color(rgb(text_muted)),
                                )
                            })
                            .when(is_directory && !is_loading, |this| {
                                this.child(
                                    div()
                                        .id(disclosure_id)
                                        .cursor_pointer()
                                        .child(
                                            Icon::new(IconName::ChevronRight)
                                                .rotate(angle)
                                                .small()
                                                .text_color(rgb(text_muted)),
                                        )
                                        .on_click(cx.listener(
                                            move |table, _event, _window, cx| {
                                                cx.stop_propagation();
                                                let delegate = table.delegate_mut();
                                                let path = expand_path.clone();
                                                if is_expanded
                                                    || delegate.children_source.contains_key(&path)
                                                {
                                                    delegate.set_directory_expanded(
                                                        path,
                                                        !is_expanded,
                                                        cx,
                                                    );
                                                } else {
                                                    let Some(tab_id) = delegate.tab_id else {
                                                        return;
                                                    };
                                                    let controller = delegate.controller.clone();
                                                    let side = delegate.side;
                                                    delegate.loading_paths.insert(path.clone());
                                                    delegate.apply_sort();
                                                    // Defer via spawn so the current TableState
                                                    // update completes before expand_sftp_directory
                                                    // attempts to update this same entity again.
                                                    cx.spawn(async move |_this, cx| {
                                                        cx.update(|app| {
                                                            let Some(controller) = controller
                                                            else {
                                                                return;
                                                            };
                                                            controller
                                                                .update(app, |controller, cx| {
                                                                    controller
                                                                        .request_expand_directory(
                                                                            tab_id, side, path, cx,
                                                                        );
                                                                })
                                                                .ok();
                                                        });
                                                    })
                                                    .detach();
                                                }
                                                cx.notify();
                                            },
                                        )),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w(px(20.0))
                            .h(px(20.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(render_system_file_icon(
                                row,
                                icon,
                                icon_tint,
                                name_icon_size,
                                window,
                                cx,
                            )),
                    )
                    .child(div().flex_1().min_w(px(0.0)).overflow_hidden().child(name))
                    .into_any_element()
            }
            1 => div()
                .h_full()
                .flex()
                .items_center()
                .justify_end()
                .child(format_byte_size(row.size))
                .into_any_element(),
            2 => div()
                .h_full()
                .flex()
                .items_center()
                .child(row.type_label.clone())
                .into_any_element(),
            3 => div()
                .h_full()
                .flex()
                .items_center()
                .child(format_local_timestamp(row.modified))
                .into_any_element(),
            4 => div()
                .h_full()
                .flex()
                .items_center()
                .child(row.attributes.clone().unwrap_or_else(|| "--".into()))
                .into_any_element(),
            _ => div()
                .h_full()
                .flex()
                .items_center()
                .child(row.owner.clone().unwrap_or_else(|| "--".into()))
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_selects_an_unselected_path_before_menu_construction() {
        let mut delegate = SftpBrowserTableDelegate::new(SftpBrowserSide::Remote);
        delegate.set_selected_paths(
            vec!["/remote/first".into(), "/remote/second".into()],
            Some("/remote/first".into()),
        );

        assert!(delegate.select_context_path("/remote/third".into()));
        assert!(delegate.has_single_selection());
        assert!(delegate.selected_paths.contains("/remote/third"));
    }

    #[test]
    fn context_preserves_multi_selection_when_clicked_path_is_selected() {
        let mut delegate = SftpBrowserTableDelegate::new(SftpBrowserSide::Remote);
        delegate.set_selected_paths(
            vec!["/remote/first".into(), "/remote/second".into()],
            Some("/remote/first".into()),
        );

        assert!(!delegate.select_context_path("/remote/second".into()));
        assert!(!delegate.has_single_selection());
        assert_eq!(delegate.selected_paths.len(), 2);
    }

    #[test]
    fn modified_column_keeps_readable_width_in_narrow_and_wide_panes() {
        let hidden = HashSet::from([4usize, 5usize]);
        assert_eq!(sftp_column_width(3, px(340.0), &hidden), px(168.0));
        assert_eq!(sftp_column_width(0, px(340.0), &hidden), px(140.0));
        assert_eq!(sftp_column_width(3, px(900.0), &hidden), px(168.0));
        assert_eq!(
            sftp_column_width(0, px(900.0), &hidden),
            px(900.0 - 24.0 - (96.0 + 92.0 + 168.0))
        );
    }
}
