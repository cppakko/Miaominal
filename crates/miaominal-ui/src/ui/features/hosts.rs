use crate::ui::application::persistence::Commit;
use crate::ui::assets::AppIcon;
use crate::ui::components::editor_drawer::{Draft, DraftBaseline};
use crate::ui::components::forms::{
    localized_secret_placeholder, new_input_state, set_code_editor_input_placeholder,
    set_editor_value, set_input_masked, set_input_placeholder, set_input_value,
};
use crate::ui::components::notifications::{ValidationFailure, error_notification};
use crate::ui::components::profile_icon::{IconDraft, IconEditor, subscribe_search};
use crate::ui::components::selection::{ManagedKeySelectItem, ProfileSelectItem, SelectOption};
use crate::ui::contracts::commands::{AppCommand, DeferredAppCommand, TabOpenRequest};
use crate::ui::contracts::navigation::{PageEditorSidebarKind, ProfileViewMode};
use crate::ui::contracts::security::LocalVaultStatus;
use gpui_kit::prelude::*;
#[cfg(test)]
use gpui_kit::{Bounds, div};
#[cfg(test)]
use miaominal_core::profile::{PortForwardKind, PortForwardRule};
mod import_labels;
mod tag_editor;
use crate::ui::contracts::overlay::{OverlayRevisionState, OverlaySnapshot};
use crate::ui::contracts::{CatalogQueryPort, ProfileCommitPort};
use crate::ui::i18n;
use crate::ui::utils::local_shell;
use gpui_kit::component::{
    input::{EditorState, InputEvent, InputState, TabSize},
    select::{SearchableVec, SelectEvent, SelectItem, SelectState},
};
use gpui_kit::{App, Context, Entity, EventEmitter, ScrollHandle, Subscription, Window};
use miaominal_core::{
    keychain::ManagedKeyRecord,
    profile::{
        AuthMethod, DEFAULT_SESSION_CHARSET, ImportIssue, ImportSourceKind, ImportedBatch,
        ProfileKind, RdpProfile, SessionEnvironmentVariable, SessionProfile, ShellType,
        VncConnectionMode, VncProfile,
    },
    proxy::ProxyProfile,
};
use miaominal_secrets::{SecretKind, SecretStore};
use miaominal_services::{ImportedProfilesResult, ProfileService};
use miaominal_storage::config_store::store::SessionStore;
#[cfg(test)]
use std::rc::Rc;
use std::{
    cell::{Cell, Ref, RefCell, RefMut},
    collections::HashSet,
    path::PathBuf,
};
use tag_editor::TagEditor;
#[path = "hosts/dialogs.rs"]
mod dialogs;
#[path = "hosts/profile_import.rs"]
mod profile_import;
#[path = "hosts/view.rs"]
mod view;
#[derive(Clone)]
pub(in crate::ui) struct HostEditorEnvironmentVariableRow {
    pub(in crate::ui) name_input: Entity<InputState>,
    pub(in crate::ui) value_input: Entity<InputState>,
}

impl IconEditor for HostsController {
    fn icon_draft_mut(&self) -> RefMut<'_, IconDraft> {
        RefMut::map(self.host_editor_forms_mut(), |forms| &mut forms.icon)
    }
}

#[derive(Clone)]
pub(in crate::ui) struct HostEditorForms {
    icon: IconDraft,
    icon_search: Entity<InputState>,
    pub(in crate::ui) name_input: Entity<InputState>,
    pub(in crate::ui) group_input: Entity<InputState>,
    pub(in crate::ui) group_select: Entity<SelectState<SearchableVec<String>>>,
    pub(in crate::ui) managed_key_select: Entity<SelectState<SearchableVec<ManagedKeySelectItem>>>,
    pub(in crate::ui) proxy_jump_select: Entity<SelectState<SearchableVec<ProfileSelectItem>>>,
    pub(in crate::ui) entry_proxy_select:
        Entity<SelectState<SearchableVec<SelectOption<Option<String>>>>>,
    pub(in crate::ui) charset_select: Entity<SelectState<SearchableVec<String>>>,
    pub(in crate::ui) creating_new_group: bool,
    tags: Entity<TagEditor>,
    pub(in crate::ui) host_input: Entity<InputState>,
    pub(in crate::ui) port_input: Entity<InputState>,
    automatic_port: Option<u16>,
    pub(in crate::ui) username_input: Entity<InputState>,
    rdp_domain_input: Entity<InputState>,
    rdp_route: RdpProfile,
    original_rdp_route: RdpProfile,
    vnc_route: VncProfile,
    original_vnc: Option<VncBaseline>,
    vnc_target_changed: bool,
    pub(in crate::ui) password_input: Entity<InputState>,
    pub(in crate::ui) private_key_input: Entity<InputState>,
    pub(in crate::ui) agent_identity_input: Entity<InputState>,
    pub(in crate::ui) certificate_input: Entity<InputState>,
    pub(in crate::ui) passphrase_input: Entity<InputState>,
    pub(in crate::ui) startup_command_input: Entity<EditorState>,
    pub(in crate::ui) proxy_jump_profile_ids: Vec<String>,
    pub(in crate::ui) selected_proxy_jump_hop: Option<usize>,
    pub(in crate::ui) environment_variable_rows: Vec<HostEditorEnvironmentVariableRow>,
    pub(in crate::ui) shell_type: ShellType,
    pub(in crate::ui) editing_auth_method: AuthMethod,
    pub(in crate::ui) agent_forwarding_enabled: bool,
    /// Telnet: allow the AI assistant to type commands into the terminal.
    pub(in crate::ui) telnet_agent_exec_enabled: bool,
    pub(in crate::ui) profile_kind: ProfileKind,
    original_kind: ProfileKind,
    pub(in crate::ui) local_shell_input: Entity<InputState>,
    pub(in crate::ui) local_shell_args_input: Entity<InputState>,
    pub(in crate::ui) local_working_directory_input: Entity<InputState>,
}

#[derive(Clone)]
pub(in crate::ui) struct HostsForms {
    pub(in crate::ui) filter_input: Entity<InputState>,
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct PendingProfileDeleteState {
    pub(in crate::ui) profile_id: String,
    pub(in crate::ui) profile_name: String,
    pub(in crate::ui) reload_inputs_after_delete: bool,
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct PendingProfileImportResultState {
    pub(in crate::ui) source: ImportSourceKind,
    pub(in crate::ui) imported_count: usize,
    pub(in crate::ui) issues: Vec<ImportIssue>,
}
fn is_valid_environment_variable_name(name: &str) -> bool {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return false;
    };

    if first != '_' && !first.is_ascii_alphabetic() {
        return false;
    }

    characters.all(|character| character == '_' || character.is_ascii_alphanumeric())
}

#[derive(Clone)]
pub(in crate::ui) struct HostEditorState {
    pub(in crate::ui) host_editor_open: bool,
    pub(in crate::ui) host_editor_is_new: bool,
    draft_id: u64,
    expanded: Option<EditorSection>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorSection {
    Organization,
    Route,
    Startup,
    Terminal,
    RdpDisplay,
    RdpDevices,
    RdpKeyboard,
}

impl EditorSection {
    const COUNT: usize = Self::RdpKeyboard as usize + 1;
}

/// Only the active draft can accept progress or a completion from its own test tab.
#[derive(Clone)]
enum HostEditorFeedback {
    Running {
        tab: crate::ui::contracts::TabId,
        started: std::time::Instant,
        phase: String,
    },
    Succeeded(std::time::Duration),
    Failed(String),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum HostFilter {
    #[default]
    All,
    Favorites,
    Recent,
    Group(String),
}

#[derive(Clone)]
pub(in crate::ui) struct HostsCatalogViewState {
    pub(in crate::ui) hosts_view_mode: ProfileViewMode,
    filter: HostFilter,
}
#[derive(Clone)]
pub(in crate::ui) struct HostsPanelForms {
    pub(in crate::ui) hosts: HostsForms,
}
#[derive(Default)]
struct HostsPendingDialogs {
    profile_delete: Option<PendingProfileDeleteState>,
    profile_import_result: Option<PendingProfileImportResultState>,
}
pub(in crate::ui) struct HostsControllerArgs {
    pub(in crate::ui) catalog_query: CatalogQueryPort,
    pub(in crate::ui) profile_commit: ProfileCommitPort,
    pub(in crate::ui) session_store: Option<SessionStore>,
    pub(in crate::ui) secrets: SecretStore,
    pub(in crate::ui) profiles: Vec<SessionProfile>,
    pub(in crate::ui) proxies: Vec<ProxyProfile>,
    pub(in crate::ui) selected_profile: Option<usize>,
    pub(in crate::ui) managed_keys: Vec<ManagedKeyRecord>,
    pub(in crate::ui) local_vault_status: LocalVaultStatus,
}
struct HostsServices {
    session_store: Option<SessionStore>,
    secrets: SecretStore,
    local_vault_status: LocalVaultStatus,
}
pub(in crate::ui) struct HostsController {
    services: HostsServices,
    catalog_query: CatalogQueryPort,
    profile_commit: ProfileCommitPort,
    window_handle: gpui_kit::AnyWindowHandle,
    managed_key_options: RefCell<Vec<ManagedKeySelectItem>>,
    pending_save: RefCell<Option<HostSaveSubmission>>,
    saving: Cell<Option<u64>>,
    deleting: Cell<bool>,
    original_profile: RefCell<Option<SessionProfile>>,
    editor_revision: Cell<u64>,
    loaded_password: Cell<Option<u64>>,
    baseline: DraftBaseline,
    editor_profile_id: RefCell<Option<String>>,
    profiles: RefCell<Vec<SessionProfile>>,
    proxies: RefCell<Vec<ProxyProfile>>,
    selected_profile: Cell<Option<usize>>,
    host_password_visible: bool,
    host_editor_forms: RefCell<HostEditorForms>,
    host_editor_scroll_handle: ScrollHandle,
    panel_forms: HostsPanelForms,
    editor_state: RefCell<HostEditorState>,
    test_feedback: RefCell<Option<HostEditorFeedback>>,
    catalog_view: RefCell<HostsCatalogViewState>,
    pending_dialogs: RefCell<HostsPendingDialogs>,
    overlay_revisions: RefCell<OverlayRevisionState>,
    _subscriptions: Vec<Subscription>,
}

/// Remember only the non-secret endpoint that was shown in the editor.
/// Concurrent edits and a delayed vault unlock must not retarget a password.
#[derive(Clone, PartialEq, Eq)]
struct VncBaseline {
    host: String,
    port: u16,
    username: String,
    options: VncProfile,
    stored: bool,
}

impl VncBaseline {
    fn from_profile(profile: &SessionProfile) -> Option<Self> {
        profile.is_vnc().then(|| Self {
            host: profile.host.clone(),
            port: profile.port,
            username: profile.username.clone(),
            options: profile.vnc.clone().unwrap_or_default(),
            stored: profile.has_stored_password,
        })
    }

    fn matches_input(&self, forms: &HostEditorForms, cx: &App) -> bool {
        let options = &forms.vnc_route;
        let username = if options.auth_mode == miaominal_core::profile::VncAuthMode::AppleArd {
            forms.username_input.read(cx).value().trim().to_owned()
        } else {
            String::new()
        };
        forms.host_input.read(cx).value().trim() == self.host
            && forms.port_input.read(cx).value().trim().parse::<u16>().ok() == Some(self.port)
            && username == self.username
            && options.connection_mode == self.options.connection_mode
            && options.auth_mode == self.options.auth_mode
            && (options.connection_mode == VncConnectionMode::Direct
                || options.ssh_profile_id == self.options.ssh_profile_id)
    }
}

#[derive(Clone)]
struct HostSaveSubmission {
    editor_revision: u64,
    favorite_override: Option<bool>,
    profile: SessionProfile,
    // None when creating a host. Reject edits if another window changed its protocol.
    original_kind: Option<ProfileKind>,
    original_rdp_route: Option<RdpProfile>,
    original_vnc: Option<VncBaseline>,
}

#[test]
fn merges_distinct_host_edits_and_rejects_collisions() {
    let old = SessionProfile::blank("host", 1);
    let mut current = old.clone();
    current.name = "concurrent".into();
    let mut next = old.clone();
    next.group = "new group".into();
    merge_concurrent_edits(&old, &current, &mut next).unwrap();
    assert_eq!(next.name, current.name);
    assert_eq!(next.group, "new group");
    next.name = "conflicting".into();
    assert!(merge_concurrent_edits(&old, &current, &mut next).is_err());
}

fn merge_concurrent_edits(
    old: &SessionProfile,
    current: &SessionProfile,
    next: &mut SessionProfile,
) -> anyhow::Result<()> {
    macro_rules! merge {
        ($($field:ident),*)=>{$(
            if old.$field!=current.$field {
                anyhow::ensure!(next.$field==old.$field || next.$field==current.$field,i18n::string("persistence.conflict"));
                next.$field=current.$field.clone();
            }
        )*}
    }
    if old.id != current.id {
        return Ok(());
    }
    if (!next.password.is_empty() || !next.passphrase.is_empty())
        && (old.host != current.host
            || old.port != current.port
            || old.username != current.username)
    {
        anyhow::bail!(i18n::string("persistence.conflict"));
    }
    merge!(
        name,
        group,
        tags,
        icon,
        host,
        port,
        username,
        auth_method,
        private_key_path,
        managed_key_id,
        agent_identity,
        agent_identity_label,
        certificate_path,
        agent_forwarding,
        startup_command,
        charset,
        environment_variables,
        shell_type,
        proxy_jump_profile_ids,
        entry_proxy_id,
        local_shell,
        local_shell_args,
        local_working_directory,
        telnet_agent_exec
    );
    Ok(())
}

fn rebase_host_submission(
    service: &ProfileService,
    profiles: &[SessionProfile],
    submission: HostSaveSubmission,
) -> anyhow::Result<(SessionProfile, Option<usize>)> {
    let mut profile = submission.profile;
    let Some(original_kind) = submission.original_kind else {
        profile.id = if profile.is_rdp() {
            format!("rdp-{}", uuid::Uuid::new_v4())
        } else {
            service.next_profile_id(profiles)
        };
        return Ok((profile, None));
    };
    let index = resolve_profile_index(profiles, &profile.id).ok_or_else(|| {
        anyhow::anyhow!(i18n::string_args(
            "profile.messages.already_removed",
            &[("name", &profile.name)]
        ))
    })?;
    let current = &profiles[index];
    if current.kind != original_kind {
        anyhow::bail!(i18n::string("errors.profile.validation.protocol_changed"));
    }
    if submission.original_vnc != VncBaseline::from_profile(current) {
        anyhow::bail!(i18n::string("vnc.changed"));
    }
    if profile.is_ssh() && current.is_ssh() {
        profile.port_forwarding_rules = current.port_forwarding_rules.clone();
        profile.remote_path_favorites = current.remote_path_favorites.clone();
    }
    if profile.is_rdp() && current.is_rdp() {
        // A concurrent route change must never convert a tunnel into a direct launch.
        let latest = current.rdp.clone().unwrap_or_default();
        if submission.original_rdp_route.as_ref() != Some(&latest) {
            anyhow::bail!(i18n::string("rdp.desktop.changed"));
        }
    }
    profile.is_favorite = submission.favorite_override.unwrap_or(current.is_favorite);
    profile.edit_shortcut = profile.is_ssh() && current.is_ssh() && current.edit_shortcut;
    profile.last_connected_at = current.last_connected_at;
    if profile.password.is_empty() {
        profile.has_stored_password = profile.kind == current.kind
            && current.has_stored_password
            && (!profile.is_vnc() || profile.same_vnc_target(current));
    }
    if profile.passphrase.is_empty() {
        profile.has_stored_passphrase =
            profile.is_ssh() && current.is_ssh() && current.has_stored_passphrase;
    }
    Ok((profile, Some(index)))
}

impl Draft for HostsController {
    fn dirty_revision(&self, cx: &App) -> Option<u64> {
        (self.editor_state().host_editor_open && self.baseline.changed(self.draft_stamp(cx)))
            .then(|| self.editor_revision.get())
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        self.close_host_editor(cx)
    }
}

impl HostsController {
    fn draft_stamp(&self, cx: &App) -> u64 {
        let f = self.host_editor_forms_state().borrow();
        let values = [
            &f.name_input,
            &f.host_input,
            &f.port_input,
            &f.username_input,
            &f.rdp_domain_input,
            &f.password_input,
            &f.private_key_input,
            &f.agent_identity_input,
            &f.certificate_input,
            &f.passphrase_input,
            &f.local_shell_input,
            &f.local_shell_args_input,
            &f.local_working_directory_input,
        ]
        .map(|input| input.read(cx).value());
        let env = f
            .environment_variable_rows
            .iter()
            .map(|row| {
                (
                    row.name_input.read(cx).value(),
                    row.value_input.read(cx).value(),
                )
            })
            .collect::<Vec<_>>();
        self.baseline.stamp((
            (
                values,
                self.group_value(cx),
                f.tags.read(cx).value(cx),
                &f.icon.custom,
                f.icon.favorite,
                self.session_charset_value(cx),
            ),
            (
                std::mem::discriminant(&f.profile_kind),
                std::mem::discriminant(&f.rdp_route.connection_mode),
                std::mem::discriminant(&f.rdp_route.open_mode),
                &f.rdp_route.ssh_profile_id,
                f.rdp_route.desktop,
                std::mem::discriminant(&f.shell_type),
                std::mem::discriminant(&f.editing_auth_method),
            ),
            (
                std::mem::discriminant(&f.vnc_route.connection_mode),
                &f.vnc_route.ssh_profile_id,
                f.vnc_route.view_only,
                f.vnc_route.shared,
            ),
            (
                f.agent_forwarding_enabled,
                f.telnet_agent_exec_enabled,
                &f.proxy_jump_profile_ids,
            ),
            (
                f.managed_key_select.read(cx).selected_value(),
                f.entry_proxy_select.read(cx).selected_value(),
            ),
            (env, f.startup_command_input.read(cx).value()),
        ))
    }

    fn build_forms(
        profiles: &[SessionProfile],
        proxies: &[ProxyProfile],
        selected_profile: Option<usize>,
        managed_keys: &[ManagedKeyRecord],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> HostEditorForms {
        let selection = initial_profile_selection(profiles, selected_profile);
        let selected_profile_data = selection.selected_profile_data;
        let selected_group = selection.selected_group;
        let selected_existing_group = selection.selected_existing_group;
        let name_input = new_input_state(
            i18n::string("placeholders.host_editor.profile_name"),
            selected_profile_data
                .as_ref()
                .map(|profile| profile.name.clone())
                .unwrap_or_default(),
            false,
            window,
            cx,
        );
        let group_input = new_input_state(
            i18n::string("placeholders.host_editor.new_group_name"),
            if selected_existing_group.is_none() {
                selected_group.clone()
            } else {
                String::new()
            },
            false,
            window,
            cx,
        );
        let tags = cx.new(|cx| {
            TagEditor::new(
                selected_profile_data
                    .as_ref()
                    .map(|p| p.tags.as_slice())
                    .unwrap_or_default(),
                profiles,
                window,
                cx,
            )
        });
        let host_input = new_input_state(
            i18n::string("placeholders.host_editor.host"),
            selected_profile_data
                .as_ref()
                .map(|profile| profile.host.clone())
                .unwrap_or_default(),
            false,
            window,
            cx,
        );
        let profile_kind = selected_profile_data
            .as_ref()
            .map(|p| p.kind)
            .unwrap_or_default();
        let automatic_port = Self::default_port_for_kind(profile_kind).unwrap_or(22);
        let port_input = new_input_state(
            automatic_port.to_string(),
            selected_profile_data
                .as_ref()
                .map_or(automatic_port, |p| p.port)
                .to_string(),
            false,
            window,
            cx,
        );
        let rdp_domain_input = new_input_state(
            i18n::string("placeholders.host_editor.rdp_domain"),
            selected_profile_data
                .as_ref()
                .filter(|p| p.is_rdp())
                .and_then(|p| p.rdp.as_ref())
                .map(|rdp| rdp.domain.clone())
                .unwrap_or_default(),
            false,
            window,
            cx,
        );
        let username_input = new_input_state(
            i18n::string("placeholders.host_editor.username"),
            selected_profile_data
                .as_ref()
                .map(|profile| profile.username.clone())
                .unwrap_or_default(),
            false,
            window,
            cx,
        );
        let password_input = new_input_state(
            localized_secret_placeholder(
                selected_profile_data
                    .as_ref()
                    .is_some_and(|profile| profile.has_stored_password),
                "placeholders.host_editor.password",
            ),
            "",
            true,
            window,
            cx,
        );
        let private_key_input = new_input_state(
            i18n::string("placeholders.host_editor.private_key_path"),
            selected_profile_data
                .as_ref()
                .map(|profile| profile.private_key_path.clone())
                .unwrap_or_default(),
            false,
            window,
            cx,
        );
        let agent_identity_input = new_input_state(
            i18n::string("placeholders.host_editor.agent_identity"),
            selected_profile_data
                .as_ref()
                .map(|profile| profile.agent_identity.clone())
                .unwrap_or_default(),
            false,
            window,
            cx,
        );
        let certificate_input = new_input_state(
            i18n::string("placeholders.host_editor.certificate_path"),
            selected_profile_data
                .as_ref()
                .map(|profile| profile.certificate_path.clone())
                .unwrap_or_default(),
            false,
            window,
            cx,
        );
        let passphrase_input = new_input_state(
            localized_secret_placeholder(
                selected_profile_data
                    .as_ref()
                    .is_some_and(|profile| profile.has_stored_passphrase),
                "placeholders.host_editor.key_passphrase",
            ),
            "",
            true,
            window,
            cx,
        );
        let startup_command_value = selected_profile_data
            .as_ref()
            .map(|profile| profile.startup_command.clone())
            .unwrap_or_default();
        let startup_command_input = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("bash")
                .indent_guides(false)
                .folding(false)
                .searchable(false)
                .tab_size(TabSize {
                    tab_size: 2,
                    ..Default::default()
                })
                .placeholder("")
                .default_value(startup_command_value)
        });
        set_code_editor_input_placeholder(
            &startup_command_input,
            i18n::string("placeholders.host_editor.startup_command"),
            false,
            window,
            cx,
        );
        let local_shell_input = new_input_state(
            local_shell::local_shell_placeholder(),
            selected_profile_data
                .as_ref()
                .map(|profile| profile.local_shell.clone())
                .unwrap_or_default(),
            false,
            window,
            cx,
        );
        let local_shell_args_input = new_input_state(
            i18n::string("placeholders.host_editor.local_shell_args"),
            selected_profile_data
                .as_ref()
                .map(|profile| profile.local_shell_args.clone())
                .unwrap_or_default(),
            false,
            window,
            cx,
        );
        let local_working_directory_input = new_input_state(
            i18n::string("placeholders.host_editor.local_working_directory"),
            selected_profile_data
                .as_ref()
                .map(|profile| profile.local_working_directory.clone())
                .unwrap_or_default(),
            false,
            window,
            cx,
        );
        let proxy_jump_profile_ids = selected_profile_data
            .as_ref()
            .map(|profile| profile.proxy_jump_profile_ids.clone())
            .unwrap_or_default();
        let selected_entry_proxy_id = selected_profile_data
            .as_ref()
            .and_then(|profile| profile.entry_proxy_id.clone());
        let environment_variable_rows = selected_profile_data
            .as_ref()
            .map(|profile| {
                Self::host_editor_environment_variable_rows(
                    &profile.environment_variables,
                    window,
                    cx,
                )
            })
            .unwrap_or_else(|| Self::host_editor_environment_variable_rows(&[], window, cx));
        let group_select = cx.new(|cx| {
            let mut state = SelectState::new(
                SearchableVec::new(selection.available_groups),
                None,
                window,
                cx,
            );
            if let Some(existing_group) = selected_existing_group.as_ref() {
                state.set_selected_value(existing_group, window, cx);
            }
            state
        });
        let managed_key_select = cx.new(|cx| {
            let mut state = SelectState::new(
                ManagedKeySelectItem::options(managed_keys),
                None,
                window,
                cx,
            )
            .searchable(true);
            if let Some(managed_key_id) = selected_profile_data
                .as_ref()
                .map(|profile| profile.managed_key_id.trim().to_string())
                .filter(|managed_key_id| !managed_key_id.is_empty())
            {
                state.set_selected_value(&managed_key_id, window, cx);
            }
            state
        });
        let selected_charset = selected_profile_data
            .as_ref()
            .map(|profile| profile.charset.trim().to_string())
            .filter(|charset| !charset.is_empty())
            .unwrap_or_else(|| DEFAULT_SESSION_CHARSET.to_string());
        let charset_select = cx.new(|cx| {
            let mut state = SelectState::new(
                SearchableVec::new(Self::available_session_charsets()),
                None,
                window,
                cx,
            )
            .searchable(true);
            state.set_selected_value(&selected_charset, window, cx);
            state
        });
        let proxy_jump_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(Vec::<ProfileSelectItem>::new()),
                None,
                window,
                cx,
            )
            .searchable(true)
        });
        let entry_proxy_options =
            Self::entry_proxy_select_options(proxies, selected_entry_proxy_id.as_deref());
        let selected_entry_proxy = entry_proxy_options
            .iter()
            .position(|option| option.value() == &selected_entry_proxy_id)
            .map(|index| gpui_kit::component::IndexPath::default().row(index));
        let entry_proxy_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(entry_proxy_options),
                selected_entry_proxy,
                window,
                cx,
            )
            .searchable(true)
        });
        HostEditorForms {
            icon: IconDraft::new(selected_profile_data.as_ref().and_then(|p| p.icon.clone())),
            icon_search: new_input_state(
                i18n::string("hosts.icon.search"),
                String::new(),
                false,
                window,
                cx,
            ),
            name_input,
            group_input,
            group_select,
            managed_key_select,
            proxy_jump_select,
            entry_proxy_select,
            charset_select,
            creating_new_group: !selected_group.is_empty() && selected_existing_group.is_none(),
            tags,
            host_input,
            port_input,
            automatic_port: Some(automatic_port),
            username_input,
            rdp_domain_input,
            rdp_route: selected_profile_data
                .as_ref()
                .and_then(|p| p.rdp.clone())
                .unwrap_or_default(),
            vnc_route: selected_profile_data
                .as_ref()
                .and_then(|p| p.vnc.clone())
                .unwrap_or_default(),
            vnc_target_changed: false,
            original_vnc: selected_profile_data
                .as_ref()
                .and_then(VncBaseline::from_profile),
            original_rdp_route: selected_profile_data
                .as_ref()
                .and_then(|p| p.rdp.clone())
                .unwrap_or_default(),
            password_input,
            private_key_input,
            agent_identity_input,
            certificate_input,
            passphrase_input,
            startup_command_input,
            proxy_jump_profile_ids,
            selected_proxy_jump_hop: None,
            environment_variable_rows,
            shell_type: selected_profile_data
                .as_ref()
                .map(|profile| profile.shell_type)
                .unwrap_or_default(),
            editing_auth_method: selection.editing_auth_method,
            agent_forwarding_enabled: selected_profile_data
                .as_ref()
                .is_some_and(|profile| profile.agent_forwarding),
            telnet_agent_exec_enabled: selected_profile_data
                .as_ref()
                .is_some_and(|profile| profile.telnet_agent_exec),
            original_kind: profile_kind,
            profile_kind,
            local_shell_input,
            local_shell_args_input,
            local_working_directory_input,
        }
    }
    pub(in crate::ui) fn refresh_localized_placeholders(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let host_editor = self.host_editor_forms();
        let tag_input = host_editor.tags.read(cx).input.clone();
        for (input, key) in [
            (&host_editor.icon_search, "hosts.icon.search"),
            (
                &host_editor.name_input,
                "placeholders.host_editor.profile_name",
            ),
            (
                &host_editor.group_input,
                "placeholders.host_editor.new_group_name",
            ),
            (&tag_input, "placeholders.host_editor.tags"),
            (&host_editor.host_input, "placeholders.host_editor.host"),
            (
                &host_editor.username_input,
                "placeholders.host_editor.username",
            ),
            (
                &host_editor.rdp_domain_input,
                "placeholders.host_editor.rdp_domain",
            ),
            (
                &host_editor.private_key_input,
                "placeholders.host_editor.private_key_path",
            ),
            (
                &host_editor.agent_identity_input,
                "placeholders.host_editor.agent_identity",
            ),
            (
                &host_editor.certificate_input,
                "placeholders.host_editor.certificate_path",
            ),
        ] {
            set_input_placeholder(input, i18n::string(key), window, cx);
        }
        self.refresh_protocol_placeholders(window, cx);
        set_code_editor_input_placeholder(
            &host_editor.startup_command_input,
            i18n::string("placeholders.host_editor.startup_command"),
            false,
            window,
            cx,
        );
        for row in &host_editor.environment_variable_rows {
            set_input_placeholder(
                &row.name_input,
                i18n::string("placeholders.host_editor.environment_variable_name"),
                window,
                cx,
            );
            set_input_placeholder(
                &row.value_input,
                i18n::string("placeholders.host_editor.environment_variable_value"),
                window,
                cx,
            );
        }

        set_input_placeholder(
            &self.panel_forms.hosts.filter_input,
            i18n::string("placeholders.hosts.filter"),
            window,
            cx,
        );
    }
    pub(in crate::ui) fn new(
        args: HostsControllerArgs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let host_editor = Self::build_forms(
            &args.profiles,
            &args.proxies,
            args.selected_profile,
            &args.managed_keys,
            window,
            cx,
        );
        let panel_forms = HostsPanelForms {
            hosts: HostsForms {
                filter_input: new_input_state(
                    i18n::string("placeholders.hosts.filter"),
                    "",
                    false,
                    window,
                    cx,
                ),
            },
        };
        macro_rules! subscribe_to_change {
            ($input:expr) => {
                cx.subscribe(&$input, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
            };
        }
        let group_input = host_editor.group_input.clone();
        let group_select = host_editor.group_select.clone();
        let managed_key_select = host_editor.managed_key_select.clone();
        let proxy_jump_select = host_editor.proxy_jump_select.clone();
        let entry_proxy_select = host_editor.entry_proxy_select.clone();
        let hosts_filter_input = panel_forms.hosts.filter_input.clone();
        let mut subscriptions = vec![
            cx.subscribe_in(
                &host_editor.host_input,
                window,
                |owner, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        owner.vnc_target_edited(window, cx);
                    }
                },
            ),
            // InputState::set_value is silent. Only a user edit opts out of
            // following defaults, even when it matches another protocol's port.
            cx.subscribe_in(
                &host_editor.port_input,
                window,
                |owner, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        owner.host_editor_forms_mut().automatic_port = None;
                        owner.vnc_target_edited(window, cx);
                    }
                },
            ),
            subscribe_to_change!(group_input),
            cx.observe(&host_editor.tags, |_, _, cx| cx.notify()),
            subscribe_search(&host_editor.icon_search, cx),
            cx.subscribe(
                &host_editor.charset_select,
                |controller, _, _: &SelectEvent<SearchableVec<String>>, cx| {
                    controller.clear_test_feedback();
                    cx.notify();
                },
            ),
            cx.subscribe(
                &group_select,
                |controller, _, event: &SelectEvent<SearchableVec<String>>, cx| {
                    let SelectEvent::Confirm(selected_group) = event;
                    if selected_group.is_some() {
                        controller.host_editor_forms_mut().creating_new_group = false;
                    }
                    cx.notify();
                },
            ),
            cx.subscribe(
                &managed_key_select,
                |controller, _, event: &SelectEvent<SearchableVec<ManagedKeySelectItem>>, cx| {
                    controller.clear_test_feedback();
                    cx.notify();
                    let SelectEvent::Confirm(selected_managed_key_id) = event;
                    if selected_managed_key_id.is_some()
                        && controller.host_editor_forms().editing_auth_method
                            != AuthMethod::ManagedKey
                    {
                        controller.host_editor_forms_mut().editing_auth_method =
                            AuthMethod::ManagedKey;
                        cx.notify();
                    }
                },
            ),
            cx.subscribe(
                &proxy_jump_select,
                |controller, _, event: &SelectEvent<SearchableVec<ProfileSelectItem>>, cx| {
                    let SelectEvent::Confirm(selected_profile_id) = event;
                    if let Some(selected_profile_id) = selected_profile_id.as_deref() {
                        controller.add_proxy_jump_profile(selected_profile_id, cx);
                    }
                },
            ),
            cx.subscribe(
                &entry_proxy_select,
                |controller,
                 _,
                 event: &SelectEvent<SearchableVec<SelectOption<Option<String>>>>,
                 cx| {
                    let SelectEvent::Confirm(_) = event;
                    controller.clear_test_feedback();
                    cx.notify();
                },
            ),
            subscribe_to_change!(hosts_filter_input),
        ];
        for input in [
            &host_editor.name_input,
            &host_editor.local_shell_input,
            &host_editor.local_shell_args_input,
            &host_editor.local_working_directory_input,
            &host_editor.private_key_input,
            &host_editor.passphrase_input,
            &host_editor.host_input,
            &host_editor.port_input,
            &host_editor.username_input,
            &host_editor.rdp_domain_input,
            &host_editor.password_input,
            &host_editor.certificate_input,
            &host_editor.agent_identity_input,
        ] {
            subscriptions.push(cx.subscribe(input, |owner, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && owner.test_feedback.take().is_some() {
                    cx.notify();
                }
            }));
        }
        Self {
            catalog_query: args.catalog_query,
            profile_commit: args.profile_commit,
            window_handle: window.window_handle(),
            managed_key_options: RefCell::new(ManagedKeySelectItem::sorted_items(
                &args.managed_keys,
            )),
            pending_save: RefCell::new(None),
            saving: Cell::new(None),
            deleting: Cell::new(false),
            original_profile: RefCell::new(None),
            editor_revision: Cell::new(0),
            loaded_password: Cell::new(None),
            baseline: DraftBaseline::default(),
            editor_profile_id: RefCell::new(None),
            services: HostsServices {
                session_store: args.session_store,
                secrets: args.secrets,
                local_vault_status: args.local_vault_status,
            },
            profiles: RefCell::new(args.profiles),
            proxies: RefCell::new(args.proxies),
            selected_profile: Cell::new(args.selected_profile),
            host_password_visible: false,
            host_editor_forms: RefCell::new(host_editor),
            host_editor_scroll_handle: ScrollHandle::new(),
            panel_forms,
            test_feedback: RefCell::default(),
            editor_state: RefCell::new(HostEditorState {
                draft_id: 0,
                expanded: None,
                host_editor_open: false,
                host_editor_is_new: false,
            }),
            catalog_view: RefCell::new(HostsCatalogViewState {
                hosts_view_mode: ProfileViewMode::Grid,
                filter: HostFilter::All,
            }),
            overlay_revisions: RefCell::default(),
            pending_dialogs: RefCell::new(HostsPendingDialogs::default()),
            _subscriptions: subscriptions,
        }
    }
    pub(in crate::ui) fn current_host_editor_profile_id(&self) -> Option<String> {
        let index = self.selected_profile.get()?;
        self.profiles
            .borrow()
            .get(index)
            .map(|profile| profile.id.clone())
    }

    /// Profile currently open in the editor for modification (not creation).
    pub(in crate::ui) fn editing_profile_id(&self) -> Option<String> {
        let state = self.editor_state.borrow();
        if !state.host_editor_open || state.host_editor_is_new {
            return None;
        }
        self.editor_profile_id.borrow().clone()
    }

    // Drawing the editor only needs to know whether one option exists.
    // Build and sort labels when refreshing the actual select instead.
    fn proxy_jump_candidates<'a>(
        profiles: &'a [SessionProfile],
        target_id: &'a str,
        hops: &'a [String],
    ) -> impl Iterator<Item = &'a SessionProfile> {
        let chained: HashSet<_> = hops.iter().map(String::as_str).collect();
        profiles.iter().filter(move |profile| {
            profile.is_ssh() && profile.id != target_id && !chained.contains(profile.id.as_str())
        })
    }

    fn proxy_jump_options(&self) -> SearchableVec<ProfileSelectItem> {
        let target_id = self.current_host_editor_profile_id().unwrap_or_default();
        let profiles = self.profiles();
        let forms = self.host_editor_forms_state().borrow();
        let mut candidates =
            Self::proxy_jump_candidates(&profiles, &target_id, &forms.proxy_jump_profile_ids)
                .collect::<Vec<_>>();
        candidates.sort_by_cached_key(|profile| (profile.name.to_ascii_lowercase(), &profile.id));
        SearchableVec::new(
            candidates
                .into_iter()
                .map(ProfileSelectItem::new)
                .collect::<Vec<_>>(),
        )
    }

    pub(in crate::ui) fn collect_available_groups(profiles: &[SessionProfile]) -> Vec<String> {
        let mut groups = profiles
            .iter()
            .filter_map(|profile| {
                let group = profile.group.trim();
                (!group.is_empty()).then(|| group.to_string())
            })
            .collect::<Vec<_>>();
        groups.sort_by_key(|group| group.to_ascii_lowercase());
        groups.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
        groups
    }

    pub(in crate::ui) fn available_groups(&self) -> Vec<String> {
        Self::collect_available_groups(&self.profiles.borrow())
    }

    pub(in crate::ui) fn set_auth_method(&self, auth_method: AuthMethod, cx: &mut Context<Self>) {
        self.clear_test_feedback();
        self.host_editor_forms_mut().editing_auth_method = match auth_method {
            AuthMethod::KeyFile => AuthMethod::ManagedKey,
            _ => auth_method,
        };
        cx.notify();
    }

    pub(in crate::ui) fn set_telnet_agent_exec_enabled(
        &self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.host_editor_forms_mut().telnet_agent_exec_enabled = enabled;
        cx.notify();
    }

    pub(in crate::ui) fn set_agent_forwarding_enabled(
        &self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.clear_test_feedback();
        self.host_editor_forms_mut().agent_forwarding_enabled = enabled;
        cx.notify();
    }

    pub(in crate::ui) fn set_host_editor_profile_kind(
        &mut self,
        kind: ProfileKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.host_editor_forms_state().borrow().profile_kind == kind {
            return;
        }
        self.invalidate_deferred_editor_actions();
        self.editor_state.borrow_mut().expanded = None;
        self.clear_test_feedback();
        self.set_host_password_visibility(false, false, window, cx);
        {
            let mut forms = self.host_editor_forms_mut();
            // Clear both the draft and its undo history before reusing the inputs.
            set_input_value(&forms.password_input, "", window, cx);
            set_input_value(&forms.passphrase_input, "", window, cx);
            forms.profile_kind = kind;
            if let Some(port) = Self::default_port_for_kind(kind) {
                let current = forms.port_input.read(cx).value();
                if current.trim().is_empty()
                    || forms
                        .automatic_port
                        .is_some_and(|p| current.trim() == p.to_string())
                {
                    set_input_value(&forms.port_input, port.to_string(), window, cx);
                    forms.automatic_port = Some(port);
                } else {
                    forms.automatic_port = None;
                }
            }
        }
        self.refresh_protocol_placeholders(window, cx);
        cx.notify();
    }

    fn default_port_for_kind(kind: ProfileKind) -> Option<u16> {
        match kind {
            ProfileKind::Ssh => Some(22),
            ProfileKind::Rdp => Some(miaominal_services::RdpLaunchOptions::DEFAULT_PORT),
            ProfileKind::Telnet => Some(miaominal_core::telnet::DEFAULT_TELNET_PORT),
            ProfileKind::Vnc => Some(miaominal_core::profile::DEFAULT_VNC_PORT),
            ProfileKind::Local => None,
        }
    }

    pub(in crate::ui) fn set_local_shell_path(
        &self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.host_editor_forms().local_shell_input.clone();
        set_input_value(&input, path.display().to_string(), window, cx);
        cx.notify();
    }

    pub(in crate::ui) fn set_local_working_directory_path(
        &self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self
            .host_editor_forms()
            .local_working_directory_input
            .clone();
        set_input_value(&input, path.display().to_string(), window, cx);
        cx.notify();
    }

    fn vnc_target_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let forms = self.host_editor_forms();
        if forms.profile_kind != ProfileKind::Vnc {
            return;
        }
        self.invalidate_deferred_editor_actions();
        let changed = forms
            .original_vnc
            .as_ref()
            .is_some_and(|v| v.stored && !v.matches_input(&forms, cx));
        self.host_editor_forms_mut().vnc_target_changed = changed;
        // Invalidate a revealed credential once, when leaving its target. A
        // replacement typed for the new target survives further address edits.
        if changed && !forms.vnc_target_changed {
            set_input_value(&forms.password_input, "", window, cx);
            self.set_host_password_visibility(false, false, window, cx);
        }
        self.refresh_protocol_placeholders(window, cx);
        cx.notify();
    }

    /// Only an existing draft for the same protocol may use the host's secret slots.
    fn credential_profile(&self, cx: &App) -> Option<SessionProfile> {
        let id = self.editing_profile_id()?;
        let forms = self.host_editor_forms_state().borrow();
        if forms.profile_kind != forms.original_kind || forms.profile_kind == ProfileKind::Local {
            return None;
        }
        self.catalog_query
            .profile(&id)
            .filter(|p| p.kind == forms.profile_kind)
            .filter(|p| {
                !p.is_vnc()
                    || (forms.original_vnc == VncBaseline::from_profile(p)
                        && forms
                            .original_vnc
                            .as_ref()
                            .is_some_and(|v| v.matches_input(&forms, cx)))
            })
    }

    fn refresh_protocol_placeholders(&self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.credential_profile(cx);
        let forms = self.host_editor_forms_state().borrow();
        if let Some(port) = Self::default_port_for_kind(forms.profile_kind) {
            set_input_placeholder(&forms.port_input, port.to_string(), window, cx);
        }
        set_input_placeholder(
            &forms.password_input,
            localized_secret_placeholder(
                saved.as_ref().is_some_and(|p| p.has_stored_password),
                "placeholders.host_editor.password",
            ),
            window,
            cx,
        );
        set_input_placeholder(
            &forms.passphrase_input,
            localized_secret_placeholder(
                saved
                    .as_ref()
                    .is_some_and(|p| p.is_ssh() && p.has_stored_passphrase),
                "placeholders.host_editor.key_passphrase",
            ),
            window,
            cx,
        );
    }

    pub(in crate::ui) fn set_shell_type(&self, shell_type: ShellType, cx: &mut Context<Self>) {
        self.clear_test_feedback();
        self.host_editor_forms_mut().shell_type = shell_type;
        cx.notify();
    }

    pub(in crate::ui) fn begin_new_group(&self, window: &mut Window, cx: &mut Context<Self>) {
        let forms = self.host_editor_forms();
        self.host_editor_forms_mut().creating_new_group = true;
        forms.group_select.update(cx, |select, cx| {
            select.set_selected_index(None, window, cx);
        });
        set_input_value(&forms.group_input, "", window, cx);
        cx.notify();
    }

    fn new_host_editor_environment_variable_row<T: 'static>(
        name: impl Into<String>,
        value: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> HostEditorEnvironmentVariableRow {
        HostEditorEnvironmentVariableRow {
            name_input: new_input_state(
                i18n::string("placeholders.host_editor.environment_variable_name"),
                name.into(),
                false,
                window,
                cx,
            ),
            value_input: new_input_state(
                i18n::string("placeholders.host_editor.environment_variable_value"),
                value.into(),
                false,
                window,
                cx,
            ),
        }
    }

    pub(in crate::ui) fn host_editor_environment_variable_rows<T: 'static>(
        variables: &[SessionEnvironmentVariable],
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Vec<HostEditorEnvironmentVariableRow> {
        if variables.is_empty() {
            return vec![Self::new_host_editor_environment_variable_row(
                "", "", window, cx,
            )];
        }

        variables
            .iter()
            .map(|variable| {
                Self::new_host_editor_environment_variable_row(
                    variable.name.clone(),
                    variable.value.clone(),
                    window,
                    cx,
                )
            })
            .collect()
    }

    pub(in crate::ui) fn add_environment_variable_row(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = Self::new_host_editor_environment_variable_row("", "", window, cx);
        self.host_editor_forms_mut()
            .environment_variable_rows
            .push(row);
        cx.notify();
    }

    pub(in crate::ui) fn remove_environment_variable_row(
        &self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let needs_replacement = {
            let mut forms = self.host_editor_forms_mut();
            if index < forms.environment_variable_rows.len() {
                forms.environment_variable_rows.remove(index);
            }
            forms.environment_variable_rows.is_empty()
        };
        if needs_replacement {
            let replacement = Self::new_host_editor_environment_variable_row("", "", window, cx);
            self.host_editor_forms_mut()
                .environment_variable_rows
                .push(replacement);
        }
        cx.notify();
    }

    pub(in crate::ui) fn select_proxy_jump_step(&self, step_index: usize, cx: &mut Context<Self>) {
        let mut forms = self.host_editor_forms_mut();
        forms.selected_proxy_jump_hop = if step_index < forms.proxy_jump_profile_ids.len() {
            Some(step_index)
        } else {
            None
        };
        drop(forms);
        cx.notify();
    }

    pub(in crate::ui) fn move_selected_proxy_jump_hop_up(&self, cx: &mut Context<Self>) {
        self.clear_test_feedback();
        let mut forms = self.host_editor_forms_mut();
        let Some(selected_index) = forms.selected_proxy_jump_hop else {
            return;
        };
        if selected_index == 0 {
            return;
        }
        forms
            .proxy_jump_profile_ids
            .swap(selected_index - 1, selected_index);
        forms.selected_proxy_jump_hop = Some(selected_index - 1);
        drop(forms);
        cx.notify();
    }

    pub(in crate::ui) fn move_selected_proxy_jump_hop_down(&self, cx: &mut Context<Self>) {
        self.clear_test_feedback();
        let mut forms = self.host_editor_forms_mut();
        let Some(selected_index) = forms.selected_proxy_jump_hop else {
            return;
        };
        if selected_index + 1 >= forms.proxy_jump_profile_ids.len() {
            return;
        }
        forms
            .proxy_jump_profile_ids
            .swap(selected_index, selected_index + 1);
        forms.selected_proxy_jump_hop = Some(selected_index + 1);
        drop(forms);
        cx.notify();
    }

    pub(in crate::ui) fn remove_selected_proxy_jump_hop(&self, cx: &mut Context<Self>) {
        self.clear_test_feedback();
        let mut forms = self.host_editor_forms_mut();
        let Some(selected_index) = forms.selected_proxy_jump_hop else {
            return;
        };
        if selected_index >= forms.proxy_jump_profile_ids.len() {
            forms.selected_proxy_jump_hop = None;
            return;
        }
        forms.proxy_jump_profile_ids.remove(selected_index);
        forms.selected_proxy_jump_hop = if forms.proxy_jump_profile_ids.is_empty() {
            None
        } else {
            Some(selected_index.min(forms.proxy_jump_profile_ids.len() - 1))
        };
        drop(forms);
        self.sync_proxy_jump_candidate_select_in_active_window(cx);
        cx.notify();
    }

    pub(in crate::ui) fn close_host_editor(&self, cx: &mut Context<Self>) {
        if !self.editor_state().host_editor_open {
            return;
        }
        self.set_host_editor_state(false, false);
        cx.emit(AppCommand::SidebarEditorStateChanged(None));
        cx.notify();
    }

    pub(in crate::ui) fn request_selected_profile_delete(&self, cx: &mut Context<Self>) {
        let Some(index) = self.selected_profile() else {
            cx.emit(AppCommand::Feedback(i18n::string(
                "profile.messages.select_profile_to_delete",
            )));
            return;
        };
        let Some(profile) = self.profiles.borrow().get(index).cloned() else {
            cx.emit(AppCommand::Feedback(i18n::string(
                "profile.messages.select_profile_to_delete",
            )));
            return;
        };
        self.set_pending_profile_delete(Some(PendingProfileDeleteState {
            profile_id: profile.id,
            profile_name: profile.name,
            reload_inputs_after_delete: true,
        }));
        cx.notify();
    }

    pub(in crate::ui) fn request_new_profile_editor(&self, cx: &mut Context<Self>) {
        cx.emit(AppCommand::OpenTab(TabOpenRequest::NewProfileEditor));
    }

    pub(in crate::ui) fn request_profile_editor_at_index(
        &self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(profile_id) = self
            .profiles
            .borrow()
            .get(index)
            .map(|profile| profile.id.clone())
        else {
            return;
        };
        self.request_profile_editor(profile_id, false, cx);
    }

    pub(in crate::ui) fn request_profile_editor(
        &self,
        profile_id: String,
        open_hosts_tab: bool,
        cx: &mut Context<Self>,
    ) {
        if !self
            .profiles
            .borrow()
            .iter()
            .any(|profile| profile.id == profile_id)
        {
            cx.emit(AppCommand::Feedback(i18n::string(
                "trusted.messages.profile_not_found",
            )));
            return;
        }
        cx.emit(AppCommand::OpenTab(TabOpenRequest::ProfileEditor {
            profile_id,
            open_hosts_tab,
        }));
    }

    pub(in crate::ui) fn clear_test_feedback(&self) {
        self.test_feedback.take();
    }

    pub(in crate::ui) fn begin_test_feedback(&self, tab: crate::ui::contracts::TabId) {
        self.test_feedback
            .replace(Some(HostEditorFeedback::Running {
                tab,
                started: std::time::Instant::now(),
                phase: i18n::string("session.workspace.connecting_to_host"),
            }));
    }

    pub(in crate::ui) fn update_test_feedback(
        &self,
        tab_id: crate::ui::contracts::TabId,
        phase: Option<&str>,
        result: Option<Result<(), &str>>,
    ) -> bool {
        let mut feedback = self.test_feedback.borrow_mut();
        let Some(HostEditorFeedback::Running {
            tab,
            started,
            phase: current,
        }) = feedback.as_mut()
        else {
            return false;
        };
        if *tab != tab_id {
            return false;
        }
        if let Some(result) = result {
            *feedback = Some(match result {
                Ok(()) => HostEditorFeedback::Succeeded(started.elapsed()),
                Err(error) => HostEditorFeedback::Failed(error.to_owned()),
            });
        } else if let Some(phase) = phase {
            *current = phase.to_owned();
        }
        true
    }

    pub(in crate::ui) fn request_profile_connection_test(&self, cx: &mut Context<Self>) {
        if self.host_editor_forms_state().borrow().profile_kind != ProfileKind::Ssh {
            return;
        }
        match self.read_profile_from_inputs(
            self.current_profile_id(),
            ProfileInputPurpose::ConnectionTest,
            cx,
        ) {
            Ok(profile) => {
                cx.emit(AppCommand::OpenTab(TabOpenRequest::ProfileConnectionTest {
                    profile: Box::new(profile),
                }));
            }
            Err(error) => {
                let message = error
                    .downcast_ref::<ValidationFailure>()
                    .map(|v| {
                        v.record(cx);
                        v.message.clone()
                    })
                    .unwrap_or_else(|| error.to_string());
                self.test_feedback
                    .replace(Some(HostEditorFeedback::Failed(message.clone())));
                cx.emit(AppCommand::Feedback(message));
                cx.notify();
            }
        }
    }

    pub(in crate::ui) fn request_profile_save(
        &mut self,
        sync_requires_unlock: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.read_profile_save_draft(cx) {
            Ok(profile) => {
                let forms = self.host_editor_forms();
                let original_kind =
                    (!self.editor_state().host_editor_is_new).then_some(forms.original_kind);
                let submission = HostSaveSubmission {
                    favorite_override: forms.icon.favorite,
                    editor_revision: self.editor_revision.get(),
                    profile,
                    original_kind,
                    original_vnc: forms.original_vnc,
                    original_rdp_route: (original_kind == Some(ProfileKind::Rdp))
                        .then_some(forms.original_rdp_route),
                };
                // ProfileService snapshots both credential slots for rollback even
                // when both inputs are empty or a protocol change clears the slots.
                if sync_requires_unlock
                    || self.services.local_vault_status == LocalVaultStatus::Locked
                {
                    self.pending_save.replace(Some(submission));
                    cx.emit(AppCommand::vault_unlock(
                        DeferredAppCommand::SaveHostProfile,
                    ));
                } else {
                    let options = self.managed_key_options.borrow().clone();
                    self.commit_profile_submission(submission, options, window, cx);
                }
            }
            Err(error) => self.report_profile_save_error(error, window, cx),
        }
    }

    fn commit_profile_submission(
        &mut self,
        submission: HostSaveSubmission,
        managed_key_options: Vec<ManagedKeySelectItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editor_state().host_editor_open
            || submission.editor_revision != self.editor_revision.get()
        {
            return;
        }
        let revision = submission.editor_revision;
        if self.saving.get().is_some() {
            return;
        }
        self.saving.set(Some(revision));
        let stamp = self.draft_stamp(cx);
        cx.notify();
        self.save_prepared_profile(submission, cx).in_window(
            self,
            window,
            cx,
            move |owner, result, window, cx| {
                owner.saving.set(None);
                cx.notify();
                if revision != owner.editor_revision.get() || !owner.editor_state().host_editor_open
                {
                    return;
                }
                match result {
                    Ok((profiles, profile)) => {
                        owner.replace_profiles_from_application(profiles);
                        if owner.draft_stamp(cx) != stamp {
                            owner.editor_profile_id.replace(Some(profile.id.clone()));
                            owner.original_profile.replace(Some(profile.clone()));
                            owner.editor_state.borrow_mut().host_editor_is_new = false;
                            owner.selected_profile.set(owner.profile_index(&profile.id));
                            return;
                        }
                        owner.selected_profile.set(owner.profile_index(&profile.id));
                        owner.load_selected_profile_into_inputs(managed_key_options, window, cx);
                        owner.set_host_editor_state(false, false);
                        cx.emit(AppCommand::SidebarEditorStateChanged(None));
                        cx.emit(AppCommand::Feedback(i18n::string_args(
                            "profile.messages.saved",
                            &[("name", &profile.name)],
                        )));
                    }
                    Err(error) => owner.report_profile_save_error(error, window, cx),
                }
            },
        );
    }

    pub(in crate::ui) fn request_sftp_at_profile_index(
        &self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(profile_id) = self
            .profiles
            .borrow()
            .get(index)
            .filter(|profile| profile.is_ssh())
            .map(|profile| profile.id.clone())
        else {
            return;
        };
        cx.emit(AppCommand::OpenTab(TabOpenRequest::Sftp {
            profile_id,
            owner: None,
        }));
    }

    pub(in crate::ui) fn request_port_forwarding_at_profile_index(
        &self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(profile_id) = self
            .profiles
            .borrow()
            .get(index)
            .filter(|profile| profile.is_ssh())
            .map(|profile| profile.id.clone())
        else {
            return;
        };
        cx.emit(AppCommand::OpenTab(TabOpenRequest::NewPortForwardRule {
            profile_id,
        }));
    }

    pub(in crate::ui) fn request_session_at_profile_index(
        &self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(profile_id) = self
            .profiles
            .borrow()
            .get(index)
            .map(|profile| profile.id.clone())
        else {
            return;
        };
        cx.emit(AppCommand::OpenTab(TabOpenRequest::Session { profile_id }));
    }

    pub(in crate::ui) fn host_password_reveal_icon(&self) -> AppIcon {
        if self.host_password_visible() {
            AppIcon::EyeOff
        } else {
            AppIcon::Eye
        }
    }

    pub(in crate::ui) fn host_editor_auth_method(auth_method: AuthMethod) -> AuthMethod {
        match auth_method {
            AuthMethod::KeyFile => AuthMethod::ManagedKey,
            _ => auth_method,
        }
    }

    fn sync_group_controls(&self, group: &str, window: &mut Window, cx: &mut Context<Self>) {
        let group = group.trim();
        let available_groups = self.available_groups();
        let selected_existing_group = available_groups
            .iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(group))
            .cloned();
        let forms = self.host_editor_forms();

        forms.group_select.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(available_groups), window, cx);
            if let Some(existing_group) = selected_existing_group.as_ref() {
                select.set_selected_value(existing_group, window, cx);
            } else {
                select.set_selected_index(None, window, cx);
            }
        });

        let creating_new_group = !group.is_empty() && selected_existing_group.is_none();
        self.host_editor_forms_mut().creating_new_group = creating_new_group;
        set_input_value(
            &forms.group_input,
            if creating_new_group {
                group.to_string()
            } else {
                String::new()
            },
            window,
            cx,
        );
    }

    pub(in crate::ui) fn sync_managed_key_select(
        &self,
        options: Vec<ManagedKeySelectItem>,
        selected_key_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.managed_key_options.replace(options.clone());
        let forms = self.host_editor_forms();
        let selected_key_id = selected_key_id
            .map(str::to_string)
            .or_else(|| forms.managed_key_select.read(cx).selected_value().cloned());
        let has_selected_key = selected_key_id.as_ref().is_some_and(|selected_key_id| {
            options.iter().any(|item| item.value() == selected_key_id)
        });

        forms.managed_key_select.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(options), window, cx);
            if has_selected_key {
                if let Some(selected_key_id) = selected_key_id.as_ref() {
                    select.set_selected_value(selected_key_id, window, cx);
                }
            } else {
                select.set_selected_index(None, window, cx);
            }
        });
    }

    fn sync_entry_proxy_select(
        &self,
        selected_proxy_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options =
            Self::entry_proxy_select_options(&self.proxies.borrow(), selected_proxy_id.as_deref());
        let select = self.host_editor_forms().entry_proxy_select;
        select.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(options), window, cx);
            select.set_selected_value(&selected_proxy_id, window, cx);
        });
    }

    pub(in crate::ui) fn refresh_entry_proxy_select(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected_proxy_id = self
            .host_editor_forms()
            .entry_proxy_select
            .read(cx)
            .selected_value()
            .cloned()
            .flatten();
        self.sync_entry_proxy_select(selected_proxy_id, window, cx);
    }

    pub(in crate::ui) fn sync_managed_key_select_in_active_window(
        &self,
        options: Vec<ManagedKeySelectItem>,
        selected_key_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.managed_key_options.replace(options.clone());
        let forms = self.host_editor_forms();
        let selected_key_id =
            selected_key_id.or_else(|| forms.managed_key_select.read(cx).selected_value().cloned());
        let has_selected_key = selected_key_id.as_ref().is_some_and(|selected_key_id| {
            options.iter().any(|item| item.value() == selected_key_id)
        });
        let managed_key_select = forms.managed_key_select;

        if let Some(window_handle) = Some(self.window_handle)
            && let Err(error) = window_handle.update(cx, move |_, window, cx| {
                managed_key_select.update(cx, |select, cx| {
                    select.set_items(SearchableVec::new(options), window, cx);
                    if has_selected_key {
                        if let Some(selected_key_id) = selected_key_id.as_ref() {
                            select.set_selected_value(selected_key_id, window, cx);
                        }
                    } else {
                        select.set_selected_index(None, window, cx);
                    }
                });
            })
        {
            log::debug!("failed to refresh managed key options: {error:?}");
        }
    }

    fn sync_proxy_jump_candidate_select(
        &self,
        selected_profile_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = self.proxy_jump_options();
        let selected_profile_id = selected_profile_id.map(str::to_string);
        let proxy_jump_select = self
            .host_editor_forms_state()
            .borrow()
            .proxy_jump_select
            .clone();

        proxy_jump_select.update(cx, |select, cx| {
            select.set_items(options, window, cx);
            if let Some(selected_profile_id) = selected_profile_id.as_ref() {
                select.set_selected_value(selected_profile_id, window, cx);
            } else {
                select.set_selected_index(None, window, cx);
            }
        });
    }

    pub(in crate::ui) fn set_host_password_visibility(
        &mut self,
        visible: bool,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.host_password_visible = visible;
        let password_input = self.host_editor_forms().password_input;
        set_input_masked(&password_input, !visible, focus, window, cx);
    }

    pub(in crate::ui) fn load_selected_profile_into_inputs(
        &mut self,
        managed_key_options: Vec<ManagedKeySelectItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = self
            .selected_profile()
            .and_then(|index| self.profiles.borrow().get(index).cloned());
        if let Some(profile) = profile {
            self.populate_profile_inputs(&profile, managed_key_options, window, cx);
        } else {
            self.clear_profile_inputs(managed_key_options, window, cx);
        }
    }

    fn populate_profile_inputs(
        &mut self,
        profile: &SessionProfile,
        managed_key_options: Vec<ManagedKeySelectItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_host_password_visibility(false, false, window, cx);
        let forms = self.host_editor_forms();
        self.host_editor_forms_mut().icon = IconDraft::new(profile.icon.clone());
        set_input_value(&forms.icon_search, "", window, cx);
        set_input_value(&forms.name_input, profile.name.clone(), window, cx);
        self.sync_group_controls(&profile.group, window, cx);
        forms.tags.update(cx, |editor, cx| {
            editor.reset(&profile.tags, &self.profiles(), window, cx)
        });
        set_input_value(&forms.host_input, profile.host.clone(), window, cx);
        let default_port = Self::default_port_for_kind(profile.kind).unwrap_or(22);
        set_input_placeholder(&forms.port_input, default_port.to_string(), window, cx);
        set_input_value(&forms.port_input, profile.port.to_string(), window, cx);
        set_input_value(&forms.username_input, profile.username.clone(), window, cx);
        set_input_value(
            &forms.rdp_domain_input,
            profile
                .rdp
                .as_ref()
                .filter(|_| profile.is_rdp())
                .map(|rdp| rdp.domain.clone())
                .unwrap_or_default(),
            window,
            cx,
        );
        set_input_value(&forms.password_input, "", window, cx);
        set_input_placeholder(
            &forms.password_input,
            localized_secret_placeholder(
                profile.has_stored_password,
                "placeholders.host_editor.password",
            ),
            window,
            cx,
        );
        set_input_value(
            &forms.private_key_input,
            profile.private_key_path.clone(),
            window,
            cx,
        );
        self.sync_managed_key_select(
            managed_key_options,
            Some(&profile.managed_key_id),
            window,
            cx,
        );
        set_input_value(
            &forms.agent_identity_input,
            profile.agent_identity.clone(),
            window,
            cx,
        );
        set_input_value(
            &forms.certificate_input,
            profile.certificate_path.clone(),
            window,
            cx,
        );
        set_input_value(&forms.passphrase_input, "", window, cx);
        set_input_placeholder(
            &forms.passphrase_input,
            localized_secret_placeholder(
                profile.has_stored_passphrase,
                "placeholders.host_editor.key_passphrase",
            ),
            window,
            cx,
        );
        set_editor_value(
            &forms.startup_command_input,
            profile.startup_command.clone(),
            window,
            cx,
        );
        set_input_value(
            &forms.local_shell_input,
            profile.local_shell.clone(),
            window,
            cx,
        );
        set_input_value(
            &forms.local_shell_args_input,
            profile.local_shell_args.clone(),
            window,
            cx,
        );
        set_input_value(
            &forms.local_working_directory_input,
            profile.local_working_directory.clone(),
            window,
            cx,
        );
        let selected_charset = if profile.charset.trim().is_empty() {
            DEFAULT_SESSION_CHARSET.to_string()
        } else {
            profile.charset.clone()
        };
        forms.charset_select.update(cx, |select, cx| {
            select.set_selected_value(&selected_charset, window, cx);
        });
        self.sync_entry_proxy_select(profile.entry_proxy_id.clone(), window, cx);
        {
            let mut forms = self.host_editor_forms_mut();
            forms.proxy_jump_profile_ids = profile.proxy_jump_profile_ids.clone();
            forms.selected_proxy_jump_hop = None;
        }
        self.sync_proxy_jump_candidate_select(None, window, cx);
        let environment_variable_rows =
            Self::host_editor_environment_variable_rows(&profile.environment_variables, window, cx);
        let mut forms = self.host_editor_forms_mut();
        forms.environment_variable_rows = environment_variable_rows;
        forms.shell_type = profile.shell_type;
        forms.editing_auth_method = Self::host_editor_auth_method(profile.effective_auth_method());
        forms.agent_forwarding_enabled = profile.agent_forwarding;
        forms.telnet_agent_exec_enabled = profile.telnet_agent_exec;
        forms.profile_kind = profile.kind;
        forms.original_kind = profile.kind;
        forms.rdp_route = profile.rdp.clone().unwrap_or_default();
        forms.original_rdp_route = forms.rdp_route.clone();
        forms.vnc_route = profile.vnc.clone().unwrap_or_default();
        forms.original_vnc = VncBaseline::from_profile(profile);
        forms.vnc_target_changed = false;
        forms.automatic_port = (profile.port == default_port).then_some(default_port);
    }

    fn clear_profile_inputs(
        &mut self,
        managed_key_options: Vec<ManagedKeySelectItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_host_password_visibility(false, false, window, cx);
        let forms = self.host_editor_forms();
        self.host_editor_forms_mut().icon = IconDraft::default();
        set_input_value(&forms.icon_search, "", window, cx);
        set_input_value(&forms.name_input, "", window, cx);
        self.sync_group_controls("", window, cx);
        forms.tags.update(cx, |editor, cx| {
            editor.reset(&[], &self.profiles(), window, cx)
        });
        set_input_value(&forms.host_input, "", window, cx);
        set_input_value(&forms.port_input, "22", window, cx);
        set_input_placeholder(&forms.port_input, "22", window, cx);
        set_input_value(&forms.username_input, "", window, cx);
        set_input_value(&forms.rdp_domain_input, "", window, cx);
        set_input_value(&forms.password_input, "", window, cx);
        set_input_placeholder(
            &forms.password_input,
            i18n::string("placeholders.host_editor.password"),
            window,
            cx,
        );
        set_input_value(&forms.private_key_input, "", window, cx);
        self.sync_managed_key_select(managed_key_options, Some(""), window, cx);
        set_input_value(&forms.agent_identity_input, "", window, cx);
        set_input_value(&forms.certificate_input, "", window, cx);
        set_input_value(&forms.passphrase_input, "", window, cx);
        set_input_placeholder(
            &forms.passphrase_input,
            i18n::string("placeholders.host_editor.key_passphrase"),
            window,
            cx,
        );
        set_editor_value(&forms.startup_command_input, "", window, cx);
        set_input_value(&forms.local_shell_input, "", window, cx);
        set_input_placeholder(
            &forms.local_shell_input,
            local_shell::local_shell_placeholder(),
            window,
            cx,
        );
        set_input_value(&forms.local_shell_args_input, "", window, cx);
        set_input_value(&forms.local_working_directory_input, "", window, cx);
        forms.charset_select.update(cx, |select, cx| {
            select.set_selected_value(&DEFAULT_SESSION_CHARSET.to_string(), window, cx);
        });
        self.sync_entry_proxy_select(None, window, cx);
        {
            let mut forms = self.host_editor_forms_mut();
            forms.proxy_jump_profile_ids.clear();
            forms.selected_proxy_jump_hop = None;
        }
        self.sync_proxy_jump_candidate_select(None, window, cx);
        let environment_variable_rows =
            Self::host_editor_environment_variable_rows(&[], window, cx);
        let mut forms = self.host_editor_forms_mut();
        forms.environment_variable_rows = environment_variable_rows;
        forms.shell_type = ShellType::Posix;
        forms.editing_auth_method = AuthMethod::Password;
        forms.agent_forwarding_enabled = false;
        forms.telnet_agent_exec_enabled = false;
        forms.profile_kind = ProfileKind::Ssh;
        forms.original_kind = ProfileKind::Ssh;
        forms.rdp_route = Default::default();
        forms.original_rdp_route = Default::default();
        forms.vnc_route = Default::default();
        forms.original_vnc = None;
        forms.vnc_target_changed = false;
        forms.automatic_port = Some(22);
    }

    pub(in crate::ui) fn add_profile(
        &mut self,
        managed_key_options: Vec<ManagedKeySelectItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile =
            SessionProfile::blank(self.next_profile_id(), self.profiles.borrow().len() + 1);
        self.set_selected_profile(None);
        self.set_host_editor_state(true, true);
        self.populate_profile_inputs(&profile, managed_key_options, window, cx);
        self.reset_host_editor_scroll();
        self.baseline.reset(self.draft_stamp(cx));
        cx.emit(AppCommand::SidebarEditorStateChanged(Some(
            PageEditorSidebarKind::Hosts,
        )));
        cx.emit(AppCommand::Feedback(i18n::string(
            "profile.messages.new_profile_created",
        )));
        cx.notify();
    }

    pub(in crate::ui) fn open_profile_editor(
        &mut self,
        index: usize,
        managed_key_options: Vec<ManagedKeySelectItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.profiles.borrow().get(index).cloned() else {
            return;
        };

        self.set_selected_profile(Some(index));
        self.populate_profile_inputs(&profile, managed_key_options, window, cx);
        self.set_host_editor_state(true, false);
        self.reset_host_editor_scroll();
        self.baseline.reset(self.draft_stamp(cx));
        cx.emit(AppCommand::SidebarEditorStateChanged(Some(
            PageEditorSidebarKind::Hosts,
        )));
        cx.emit(AppCommand::Feedback(i18n::string_args(
            "navigation.messages.editing_profile",
            &[("name", &profile.name)],
        )));
        cx.notify();
    }

    fn delete_profile_by_id(
        &mut self,
        profile_id: &str,
        profile_name: &str,
        reload_inputs_after_delete: bool,
        managed_key_options: Vec<ManagedKeySelectItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.deleting.replace(true) {
            return;
        }
        let revision = self.editor_revision.get();
        let id = profile_id.to_string();
        let name = profile_name.to_string();
        let service = self.profile_service();
        let snapshot = self.profile_delete_overlay(cx.entity());
        let target = id.clone();
        self.profile_commit
            .mutate(cx, move |profiles| {
                let mut selection = None;
                if let Some(index) = resolve_profile_index(profiles, &id) {
                    return service.delete_and_persist_profile(profiles, &mut selection, index);
                }
                Ok(None)
            })
            .in_window(self, window, cx, move |owner, result, window, cx| {
                owner.deleting.set(false);
                cx.notify();
                if !owner
                    .pending_profile_delete()
                    .is_some_and(|p| p.profile_id == target)
                {
                    return;
                }
                match result {
                    Ok((profiles, removed)) => {
                        owner.replace_profiles_from_application(profiles);
                        owner.take_pending_profile_delete();
                        if let Some(snapshot) = snapshot {
                            cx.emit(AppCommand::OverlayDismissed(snapshot));
                        }
                        if revision == owner.editor_revision.get() {
                            if owner.editor_profile_id.borrow().as_deref() == Some(&target) {
                                owner.set_host_editor_state(false, false);
                                cx.emit(AppCommand::SidebarEditorStateChanged(None));
                            }
                            if reload_inputs_after_delete {
                                owner.load_selected_profile_into_inputs(
                                    managed_key_options,
                                    window,
                                    cx,
                                );
                            }
                        }
                        cx.emit(AppCommand::Feedback(i18n::string_args(
                            if removed.is_some() {
                                "profile.messages.deleted"
                            } else {
                                "profile.messages.already_removed"
                            },
                            &[("name", &name)],
                        )));
                    }
                    Err(error) => cx.emit(AppCommand::Feedback(i18n::string_args(
                        "profile.messages.deleted_local_save_failed",
                        &[("name", &name), ("error", &error.to_string())],
                    ))),
                }
            });
    }

    fn password_source(&self, cx: &App) -> Option<String> {
        self.credential_profile(cx)
            .filter(|p| p.has_stored_password)
            .map(|p| p.id)
    }

    pub(in crate::ui) fn prepare_host_password_for_lock(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_host_password_visibility(false, false, window, cx);
        let input = self.host_editor_forms().password_input;
        if !self.editor_state().host_editor_open
            || self.loaded_password.take() == Some(self.baseline.stamp(input.read(cx).value()))
        {
            set_input_value(&input, "", window, cx);
        }
    }

    pub(in crate::ui) fn reveal_host_password_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.host_editor_forms().password_input;
        if let Some(id) = self
            .password_source(cx)
            .filter(|_| input.read(cx).value().is_empty())
        {
            let secrets = self.services.secrets.clone();
            let revision = self.editor_revision.get();
            let stamp = self.draft_stamp(cx);
            let source = id.clone();
            crate::ui::application::persistence::read(cx, move || {
                Ok(zeroize::Zeroizing::new(
                    secrets
                        .get(&source, SecretKind::Password)?
                        .unwrap_or_default(),
                ))
            })
            .in_window(self, window, cx, move |owner, r, window, cx| {
                if owner.editor_revision.get() != revision
                    || !owner.editor_state().host_editor_open
                    || owner.draft_stamp(cx) != stamp
                    || owner.password_source(cx) != Some(id)
                {
                    return;
                }
                match r {
                    Ok(mut password) => {
                        set_input_value(&input, std::mem::take(&mut *password), window, cx);
                        owner
                            .loaded_password
                            .set(Some(owner.baseline.stamp(input.read(cx).value())));
                        owner.set_host_password_visibility(true, true, window, cx);
                    }
                    Err(error) => {
                        let message = error.to_string();
                        cx.emit(AppCommand::Feedback(message.clone()));
                        crate::ui::components::notifications::push_app_notification(
                            window,
                            error_notification(
                                i18n::string("settings.sync.vault.notifications.failed_title"),
                                message,
                            ),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
            return;
        }
        self.set_host_password_visibility(true, true, window, cx);
        cx.notify();
    }

    pub(in crate::ui) fn toggle_host_password_visibility(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.host_password_visible() {
            self.set_host_password_visibility(false, true, window, cx);
            cx.notify();
            return;
        }

        let forms = self.host_editor_forms();
        let has_text = !forms.password_input.read(cx).value().is_empty();
        let has_stored_password = self
            .credential_profile(cx)
            .is_some_and(|p| p.has_stored_password);

        if has_text || !has_stored_password {
            self.set_host_password_visibility(true, true, window, cx);
            cx.notify();
            return;
        }

        if self.services.local_vault_status == LocalVaultStatus::Locked {
            cx.emit(AppCommand::vault_unlock(
                DeferredAppCommand::RevealHostPassword(self.editor_revision.get()),
            ));
            return;
        }

        self.reveal_host_password_input(window, cx);
    }

    pub(in crate::ui) fn continue_reveal_password_after_unlock(
        &mut self,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor_revision.get() == revision && self.editor_state().host_editor_open {
            self.reveal_host_password_input(window, cx);
        }
    }

    fn import_profiles(
        &self,
        batch: ImportedBatch,
        cx: &mut Context<Self>,
    ) -> Commit<(Vec<SessionProfile>, ImportedProfilesResult)> {
        let service = self.profile_service();
        self.profile_commit
            .mutate(cx, move |profiles| service.import_profiles(profiles, batch))
    }

    fn group_value(&self, cx: &App) -> String {
        let forms = self.host_editor_forms();
        if forms.creating_new_group {
            forms.group_input.read(cx).value().trim().to_string()
        } else {
            forms
                .group_select
                .read(cx)
                .selected_value()
                .cloned()
                .unwrap_or_default()
                .trim()
                .to_string()
        }
    }

    fn session_charset_value(&self, cx: &App) -> String {
        self.host_editor_forms()
            .charset_select
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_else(|| DEFAULT_SESSION_CHARSET.to_string())
            .trim()
            .to_string()
    }

    fn read_environment_variables(
        &self,
        cx: &App,
    ) -> anyhow::Result<Vec<SessionEnvironmentVariable>> {
        let mut variables = Vec::new();
        let forms = self.host_editor_forms();

        for (index, row) in forms.environment_variable_rows.iter().enumerate() {
            let raw_name = row.name_input.read(cx).value().to_string();
            let raw_value = row.value_input.read(cx).value().to_string();
            let name = raw_name.trim().to_string();

            if name.is_empty() {
                if raw_value.trim().is_empty() {
                    continue;
                }

                let index = (index + 1).to_string();
                anyhow::bail!(i18n::string_args(
                    "errors.host_editor.environment_variables.missing_name",
                    &[("index", &index)],
                ));
            }

            if !is_valid_environment_variable_name(&name) {
                anyhow::bail!(i18n::string_args(
                    "errors.host_editor.environment_variables.invalid_name",
                    &[("name", &name)],
                ));
            }

            variables.push(SessionEnvironmentVariable {
                name,
                value: raw_value,
            });
        }

        Ok(variables)
    }

    fn read_proxy_jump_profile_ids(&self, target_profile_id: &str) -> anyhow::Result<Vec<String>> {
        let mut seen = HashSet::new();
        let mut resolved = Vec::new();
        let forms = self.host_editor_forms();
        let profiles = self.profiles.borrow();

        for profile_id in &forms.proxy_jump_profile_ids {
            let profile_id = profile_id.trim();
            if profile_id.is_empty() {
                continue;
            }
            if profile_id == target_profile_id {
                anyhow::bail!("host chaining cannot reference the host being edited");
            }
            if !seen.insert(profile_id.to_string()) {
                anyhow::bail!("host chaining cannot include the same saved host more than once");
            }

            let profile = profiles
                .iter()
                .find(|profile| profile.id == profile_id && profile.is_ssh())
                .ok_or_else(|| anyhow::anyhow!("a selected jump host is no longer available"))?;
            resolved.push(profile.id.clone());
        }

        Ok(resolved)
    }

    fn current_profile_id(&self) -> String {
        self.editor_profile_id
            .borrow()
            .clone()
            .unwrap_or_else(|| self.next_profile_id())
    }

    pub(in crate::ui) fn next_profile_id(&self) -> String {
        self.profile_service()
            .next_profile_id(&self.catalog_query.profiles())
    }

    fn read_profile_from_inputs(
        &self,
        profile_id: String,
        purpose: ProfileInputPurpose,
        cx: &App,
    ) -> anyhow::Result<SessionProfile> {
        let forms = self.host_editor_forms();
        let name = forms.name_input.read(cx).value().trim().to_string();
        let group = self.group_value(cx).trim().to_string();
        let tags = forms.tags.read(cx).value(cx);
        let host = forms.host_input.read(cx).value().trim().to_string();
        let port_text = forms.port_input.read(cx).value().to_string();
        let username = forms.username_input.read(cx).value().trim().to_string();
        let password = forms.password_input.read(cx).value().to_string();
        let is_local_kind = forms.profile_kind == ProfileKind::Local;
        if !is_local_kind {
            if purpose.requires_name() && name.is_empty() {
                return Err(ValidationFailure::required(i18n::string(
                    "errors.profile.validation.profile_name_required",
                ))
                .into());
            }
            if host.is_empty() {
                return Err(ValidationFailure::required(i18n::string(
                    "errors.profile.validation.host_required",
                ))
                .into());
            }
            if username.is_empty()
                && !matches!(forms.profile_kind, ProfileKind::Telnet | ProfileKind::Vnc)
            {
                return Err(ValidationFailure::required(i18n::string(
                    "errors.profile.validation.username_required",
                ))
                .into());
            }
        }
        let saved = self.credential_profile(cx);
        let prior_password = saved.as_ref().is_some_and(|p| p.has_stored_password);
        if forms.profile_kind == ProfileKind::Vnc {
            let port = port_text
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|&p| p > 0)
                .ok_or_else(|| ValidationFailure::invalid(i18n::string("vnc.invalid_target")))?;
            let host = miaominal_core::profile::normalize_vnc_host(&host)
                .ok_or_else(|| ValidationFailure::invalid(i18n::string("vnc.invalid_target")))?
                .to_owned();
            let profiles = self.profiles();
            let mut options = forms.vnc_route.clone();
            let vnc_username = match options.auth_mode {
                miaominal_core::profile::VncAuthMode::Password => {
                    if password.len() > 8 {
                        return Err(ValidationFailure::invalid(i18n::string(
                            "vnc.invalid_password",
                        ))
                        .into());
                    }
                    String::new()
                }
                miaominal_core::profile::VncAuthMode::AppleArd => {
                    if username.len() > 63 || password.len() > 63 {
                        return Err(ValidationFailure::invalid(i18n::string(
                            "vnc.invalid_credentials",
                        ))
                        .into());
                    }
                    username
                }
            };
            if options.connection_mode == VncConnectionMode::Direct {
                options.ssh_profile_id = None;
            } else if !options.ssh_profile_id.as_ref().is_some_and(|id| {
                !id.eq_ignore_ascii_case(&profile_id)
                    && profiles.iter().any(|p| p.is_ssh() && p.id == *id)
            }) {
                return Err(
                    ValidationFailure::required(i18n::string("rdp.desktop.choose_ssh")).into(),
                );
            }
            let existing = profiles.iter().find(|p| p.id == profile_id);
            if forms.original_vnc != existing.and_then(VncBaseline::from_profile) {
                return Err(ValidationFailure::invalid(i18n::string("vnc.changed")).into());
            }
            return Ok(SessionProfile {
                name,
                group,
                tags,
                host,
                port,
                username: vnc_username,
                vnc: Some(options),
                has_stored_password: !password.is_empty() || prior_password,
                password,
                icon: forms.icon.custom,
                is_favorite: forms
                    .icon
                    .favorite
                    .unwrap_or_else(|| existing.is_some_and(|p| p.is_favorite)),
                last_connected_at: existing.and_then(|p| p.last_connected_at),
                ..SessionProfile::blank_vnc(profile_id, 1)
            });
        }
        if forms.profile_kind == ProfileKind::Rdp {
            // Hidden SSH routes, key material and terminal fields must neither
            // affect validation nor be copied into a desktop profile.
            let port = port_text
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|&p| p > 0)
                .ok_or_else(|| ValidationFailure::invalid(i18n::string("rdp.port_invalid")))?;
            let existing = self.profiles();
            let mut rdp = forms.rdp_route.clone();
            if rdp.connection_mode == miaominal_core::profile::RdpConnectionMode::SshTunnel {
                if !rdp.ssh_profile_id.as_ref().is_some_and(|id| {
                    id != &profile_id && existing.iter().any(|p| p.is_ssh() && p.id == *id)
                }) {
                    return Err(ValidationFailure::required(i18n::string(
                        "rdp.desktop.choose_ssh",
                    ))
                    .into());
                }
            } else {
                rdp.ssh_profile_id = None;
            }
            let existing = existing.iter().find(|p| p.id == profile_id);
            if let Some(current) = existing.filter(|p| p.is_rdp()) {
                let latest = current.rdp.as_ref().cloned().unwrap_or_default();
                if latest != forms.original_rdp_route {
                    return Err(
                        ValidationFailure::invalid(i18n::string("rdp.desktop.changed")).into(),
                    );
                }
            }
            return Ok(SessionProfile {
                name,
                group,
                tags,
                host,
                port,
                username,
                rdp: Some(RdpProfile {
                    domain: forms.rdp_domain_input.read(cx).value().trim().to_string(),
                    ..rdp
                }),
                has_stored_password: !password.is_empty() || prior_password,
                password,
                icon: forms.icon.custom,
                is_favorite: forms
                    .icon
                    .favorite
                    .unwrap_or_else(|| existing.is_some_and(|p| p.is_favorite)),
                last_connected_at: existing.and_then(|p| p.last_connected_at),
                ..SessionProfile::blank_rdp(profile_id, 1)
            });
        }
        let private_key_path = forms.private_key_input.read(cx).value().to_string();
        let managed_key_id = forms
            .managed_key_select
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_default();
        let agent_identity = forms.agent_identity_input.read(cx).value().to_string();
        let certificate_path = forms.certificate_input.read(cx).value().to_string();
        let passphrase = forms.passphrase_input.read(cx).value().to_string();
        let startup_command = forms.startup_command_input.read(cx).value().to_string();
        let charset = self.session_charset_value(cx);

        let private_key_path = private_key_path.trim().to_string();
        let managed_key_id = managed_key_id.trim().to_string();
        let agent_identity = agent_identity.trim().to_string();
        let certificate_path = certificate_path.trim().to_string();
        let startup_command = startup_command.trim().to_string();
        let charset = if charset.is_empty() {
            DEFAULT_SESSION_CHARSET.to_string()
        } else {
            charset
        };
        let environment_variables = if forms.profile_kind == ProfileKind::Telnet {
            Vec::new()
        } else {
            self.read_environment_variables(cx)?
        };
        let proxy_jump_profile_ids = if forms.profile_kind == ProfileKind::Ssh {
            self.read_proxy_jump_profile_ids(&profile_id)?
        } else {
            Vec::new()
        };
        let entry_proxy_id = if is_local_kind {
            None
        } else {
            forms
                .entry_proxy_select
                .read(cx)
                .selected_value()
                .cloned()
                .flatten()
        };
        if let Some(entry_proxy_id) = entry_proxy_id.as_deref()
            && !self
                .proxies
                .borrow()
                .iter()
                .any(|proxy| proxy.id == entry_proxy_id)
        {
            return Err(ValidationFailure::invalid(i18n::string_args(
                "errors.profile.validation.entry_proxy_missing",
                &[("id", entry_proxy_id)],
            ))
            .into());
        }

        if is_local_kind {
            let local_shell = forms.local_shell_input.read(cx).value().trim().to_string();
            let local_shell_args = forms
                .local_shell_args_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            let local_working_directory = forms
                .local_working_directory_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if local_shell.is_empty() {
                return Err(ValidationFailure::required(i18n::string(
                    "errors.profile.validation.local_shell_required",
                ))
                .into());
            }
            if !local_shell::local_shell_is_available(&local_shell) {
                return Err(ValidationFailure::invalid(i18n::string_args(
                    "errors.profile.validation.local_shell_not_found",
                    &[("path", &local_shell)],
                ))
                .into());
            }
            if !local_shell::local_working_directory_is_available(&local_working_directory) {
                return Err(ValidationFailure::invalid(i18n::string_args(
                    "errors.profile.validation.local_working_directory_not_found",
                    &[("path", &local_working_directory)],
                ))
                .into());
            }
            let profiles = self.profiles.borrow();
            let existing = profiles.iter().find(|profile| profile.id == profile_id);
            let name = if name.is_empty() {
                local_shell::local_terminal_label(&local_shell)
            } else {
                name
            };
            return Ok(SessionProfile {
                id: profile_id,
                name,
                group: String::new(),
                tags,
                kind: ProfileKind::Local,
                rdp: None,
                vnc: None,
                host: String::new(),
                port: 22,
                username: String::new(),
                password: String::new(),
                auth_method: None,
                private_key_path: String::new(),
                managed_key_id: String::new(),
                agent_identity: String::new(),
                agent_identity_label: String::new(),
                certificate_path: String::new(),
                passphrase: String::new(),
                agent_forwarding: false,
                startup_command,
                charset,
                environment_variables,
                shell_type: ShellType::Posix,
                proxy_jump_profile_ids: Vec::new(),
                entry_proxy_id: None,
                has_stored_password: false,
                has_stored_passphrase: false,
                port_forwarding_rules: existing
                    .map(|profile| profile.port_forwarding_rules.clone())
                    .unwrap_or_default(),
                icon: forms.icon.custom.clone(),
                is_favorite: forms
                    .icon
                    .favorite
                    .unwrap_or_else(|| existing.is_some_and(|profile| profile.is_favorite)),
                edit_shortcut: false,
                remote_path_favorites: Vec::new(),
                local_shell,
                local_shell_args,
                local_working_directory,
                telnet_agent_exec: false,
                last_connected_at: existing.and_then(|profile| profile.last_connected_at),
            });
        }

        let parse_port = || -> anyhow::Result<u16> {
            port_text.trim().parse().map_err(|_| {
                anyhow::anyhow!(ValidationFailure::invalid(i18n::string_args(
                    "errors.profile.validation.invalid_port",
                    &[("port", &port_text)],
                )))
            })
        };

        if forms.profile_kind == ProfileKind::Telnet {
            let port = parse_port()?;
            let profiles = self.profiles.borrow();
            let existing = profiles.iter().find(|profile| profile.id == profile_id);
            let has_password = !password.trim().is_empty();
            let name = if !name.is_empty() {
                name
            } else if username.is_empty() {
                host.clone()
            } else {
                format!("{}@{}", username, host)
            };
            let mut profile = SessionProfile::blank(profile_id, 1);
            profile.name = name;
            profile.group = group;
            profile.tags = tags;
            profile.kind = ProfileKind::Telnet;
            profile.host = host;
            profile.port = port;
            profile.username = username;
            profile.password = password;
            // Telnet has no SSH identity; the password only drives auto-login.
            profile.auth_method = Some(AuthMethod::Password);
            profile.startup_command = startup_command;
            profile.charset = charset;
            profile.entry_proxy_id = entry_proxy_id;
            profile.has_stored_password = has_password || prior_password;
            profile.telnet_agent_exec = forms.telnet_agent_exec_enabled;
            profile.icon = forms.icon.custom.clone();
            if let Some(existing) = existing {
                profile.is_favorite = existing.is_favorite;
                profile.last_connected_at = existing.last_connected_at;
            }
            profile.is_favorite = forms.icon.favorite.unwrap_or(profile.is_favorite);
            return Ok(profile);
        }

        let name = if name.is_empty() {
            format!("{}@{}", username, host)
        } else {
            name
        };
        let port = parse_port()?;

        let profiles = self.profiles.borrow();
        let existing = profiles.iter().find(|profile| profile.id == profile_id);
        let prior_passphrase = saved.as_ref().is_some_and(|p| p.has_stored_passphrase);
        let has_password = !password.trim().is_empty();
        let has_passphrase = !passphrase.trim().is_empty();
        let auth_method = Self::host_editor_auth_method(forms.editing_auth_method);

        match auth_method {
            AuthMethod::Password => {
                if !has_password && !prior_password {
                    return Err(ValidationFailure::required(i18n::string(
                        "errors.profile.validation.password_requires_password",
                    ))
                    .into());
                }
            }
            AuthMethod::KeyFile | AuthMethod::ManagedKey => {
                if managed_key_id.is_empty() {
                    return Err(ValidationFailure::required(i18n::string(
                        "errors.profile.validation.managed_key_requires_id",
                    ))
                    .into());
                }
            }
            AuthMethod::Agent => {
                if agent_identity.is_empty() {
                    return Err(ValidationFailure::required(i18n::string(
                        "errors.profile.validation.ssh_agent_requires_identity",
                    ))
                    .into());
                }
            }
            AuthMethod::KeyboardInteractive => {}
        }

        let private_key_path = if matches!(auth_method, AuthMethod::KeyFile) {
            private_key_path
        } else {
            String::new()
        };
        let passphrase = if matches!(auth_method, AuthMethod::KeyFile) {
            passphrase
        } else {
            String::new()
        };
        let has_stored_passphrase = if matches!(auth_method, AuthMethod::KeyFile) {
            has_passphrase || prior_passphrase
        } else {
            false
        };

        if !certificate_path.is_empty() && matches!(auth_method, AuthMethod::Password) {
            return Err(ValidationFailure::invalid(i18n::string(
                "errors.profile.validation.certificate_requires_key_based_identity",
            ))
            .into());
        }

        let form_local_shell = forms.local_shell_input.read(cx).value().trim().to_string();
        let form_local_shell_args = forms
            .local_shell_args_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let form_local_working_directory = forms
            .local_working_directory_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let local_shell = if form_local_shell.is_empty() {
            existing
                .map(|profile| profile.local_shell.clone())
                .unwrap_or_default()
        } else {
            form_local_shell
        };
        let local_shell_args = if form_local_shell_args.is_empty() {
            existing
                .map(|profile| profile.local_shell_args.clone())
                .unwrap_or_default()
        } else {
            form_local_shell_args
        };
        let local_working_directory = if form_local_working_directory.is_empty() {
            existing
                .map(|profile| profile.local_working_directory.clone())
                .unwrap_or_default()
        } else {
            form_local_working_directory
        };

        Ok(SessionProfile {
            id: profile_id,
            name,
            group,
            tags,
            kind: ProfileKind::Ssh,
            rdp: None,
            vnc: None,
            host,
            port,
            username,
            password,
            auth_method: Some(auth_method),
            private_key_path,
            passphrase,
            managed_key_id,
            agent_identity: agent_identity.clone(),
            agent_identity_label: existing
                .map(|profile| profile.agent_identity_label.clone())
                .filter(|label| !label.trim().is_empty())
                .unwrap_or(agent_identity),
            certificate_path,
            agent_forwarding: forms.agent_forwarding_enabled,
            startup_command,
            charset,
            environment_variables,
            shell_type: forms.shell_type,
            proxy_jump_profile_ids,
            entry_proxy_id,
            has_stored_password: has_password || prior_password,
            has_stored_passphrase,
            port_forwarding_rules: existing
                .map(|profile| profile.port_forwarding_rules.clone())
                .unwrap_or_default(),
            icon: forms.icon.custom.clone(),
            is_favorite: forms
                .icon
                .favorite
                .unwrap_or_else(|| existing.is_some_and(|profile| profile.is_favorite)),
            edit_shortcut: existing.is_some_and(|profile| profile.edit_shortcut),
            remote_path_favorites: existing
                .map(|profile| profile.remote_path_favorites.clone())
                .unwrap_or_default(),
            local_shell,
            local_shell_args,
            local_working_directory,
            telnet_agent_exec: false,
            last_connected_at: existing.and_then(|profile| profile.last_connected_at),
        })
    }

    pub(in crate::ui) fn read_profile_save_draft(
        &self,
        cx: &App,
    ) -> anyhow::Result<SessionProfile> {
        let id = self.current_profile_id();
        if !self.editor_state().host_editor_is_new
            && self.editor_profile_id.borrow().is_some()
            && self.profile_index(&id).is_none()
        {
            return Err(ValidationFailure::invalid(i18n::string_args(
                "profile.messages.already_removed",
                &[(
                    "name",
                    &self.host_editor_forms().name_input.read(cx).value(),
                )],
            ))
            .into());
        }
        self.read_profile_from_inputs(id, ProfileInputPurpose::Save, cx)
    }

    fn save_prepared_profile(
        &self,
        submission: HostSaveSubmission,
        cx: &mut Context<Self>,
    ) -> Commit<(Vec<SessionProfile>, SessionProfile)> {
        let service = self.profile_service();
        let original = self.original_profile.borrow().clone();
        self.profile_commit.mutate(cx, move |profiles| {
            let (mut profile, mut selected) =
                rebase_host_submission(&service, profiles, submission)?;
            if let (Some(old), Some(index)) = (original, selected) {
                merge_concurrent_edits(&old, &profiles[index], &mut profile)?;
            }
            service.save_profile(profiles, &mut selected, profile)?;
            Ok(profiles[selected.expect("saved entry")].clone())
        })
    }

    fn report_profile_save_error(
        &self,
        error: anyhow::Error,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(validation) = error.downcast_ref::<ValidationFailure>() {
            validation.record(cx);
            cx.emit(AppCommand::Feedback(validation.message.clone()));
            self.test_feedback
                .replace(Some(HostEditorFeedback::Failed(validation.message.clone())));
        } else {
            let message = error.to_string();
            let message =
                i18n::string_args("profile.messages.save_failed", &[("message", &message)]);
            self.test_feedback
                .replace(Some(HostEditorFeedback::Failed(message.clone())));
            cx.emit(AppCommand::Feedback(message));
        }
        cx.notify();
    }

    pub(in crate::ui) fn continue_save_profile_after_unlock(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(submission) = self.pending_save.take() else {
            return;
        };
        let options = self.managed_key_options.borrow().clone();
        self.commit_profile_submission(submission, options, window, cx);
    }

    fn sync_proxy_jump_candidate_select_in_active_window(&self, cx: &mut Context<Self>) {
        let options = self.proxy_jump_options();
        let select = self
            .host_editor_forms_state()
            .borrow()
            .proxy_jump_select
            .clone();
        if let Some(window_handle) = Some(self.window_handle)
            && let Err(error) = window_handle.update(cx, move |_, window, cx| {
                select.update(cx, |select, cx| {
                    select.set_items(options, window, cx);
                    select.set_selected_index(None, window, cx);
                });
            })
        {
            log::debug!("failed to refresh proxy jump candidates: {error:?}");
        }
    }

    fn add_proxy_jump_profile(&self, profile_id: &str, cx: &mut Context<Self>) {
        self.clear_test_feedback();
        let forms = self.host_editor_forms();
        if forms
            .proxy_jump_profile_ids
            .iter()
            .any(|existing| existing == profile_id)
            || self
                .current_host_editor_profile_id()
                .is_some_and(|current_id| current_id == profile_id)
        {
            return;
        }

        {
            let mut forms = self.host_editor_forms_mut();
            forms.proxy_jump_profile_ids.push(profile_id.to_string());
            forms.selected_proxy_jump_hop = Some(forms.proxy_jump_profile_ids.len() - 1);
        }
        self.sync_proxy_jump_candidate_select_in_active_window(cx);
        cx.notify();
    }

    fn available_session_charsets() -> Vec<String> {
        [
            "UTF-8",
            "GB18030",
            "GBK",
            "GB2312",
            "Big5",
            "Shift_JIS",
            "EUC-JP",
            "EUC-KR",
            "ISO-8859-1",
            "ISO-8859-15",
            "Windows-1252",
            "KOI8-R",
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    }

    fn entry_proxy_select_options(
        proxies: &[ProxyProfile],
        selected_proxy_id: Option<&str>,
    ) -> Vec<SelectOption<Option<String>>> {
        let mut options = vec![SelectOption::new(
            None,
            i18n::string("hosts.editor.entry_proxy.direct"),
        )];
        options.extend(
            proxies
                .iter()
                .map(|proxy| SelectOption::new(Some(proxy.id.clone()), proxy.connection_label())),
        );
        if let Some(selected_proxy_id) = selected_proxy_id
            && !proxies.iter().any(|proxy| proxy.id == selected_proxy_id)
        {
            options.push(SelectOption::new(
                Some(selected_proxy_id.to_string()),
                i18n::string_args(
                    "hosts.editor.entry_proxy.missing_option",
                    &[("id", selected_proxy_id)],
                ),
            ));
        }
        options
    }

    pub(in crate::ui) fn request_profile_delete_at_index(
        &self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.profiles.borrow().get(index).cloned() else {
            return;
        };

        self.set_pending_profile_delete(Some(PendingProfileDeleteState {
            profile_id: profile.id,
            profile_name: profile.name,
            reload_inputs_after_delete: false,
        }));
        cx.notify();
    }

    pub(in crate::ui) fn duplicate_profile_at_index(&self, index: usize, cx: &mut Context<Self>) {
        let Some(original) = self.profiles.borrow().get(index).cloned() else {
            return;
        };
        let service = self.profile_service();
        let id = original.id.clone();
        self.profile_commit
            .mutate(cx, move |profiles| {
                let index = resolve_profile_index(profiles, &id)
                    .ok_or_else(|| anyhow::anyhow!("profile no longer exists"))?;
                let name = i18n::string_args(
                    "profile.messages.duplicate_name",
                    &[("name", &profiles[index].name)],
                );
                let profile = service
                    .duplicate_profile(profiles, index, name)
                    .expect("resolved duplicate");
                service.persist_sessions(profiles)?;
                Ok(profile)
            })
            .on(self, cx, move |owner, result, cx| {
                let message = match result {
                    Ok((profiles, profile)) => {
                        owner.replace_profiles_from_application(profiles);
                        let key = if original.has_stored_password || original.has_stored_passphrase
                        {
                            "profile.messages.duplicated_without_credentials"
                        } else {
                            "profile.messages.duplicated_as"
                        };
                        i18n::string_args(key, &[("name", &profile.name)])
                    }
                    Err(error) => i18n::string_args(
                        "profile.messages.duplicated_local_save_failed",
                        &[("name", &original.name), ("error", &error.to_string())],
                    ),
                };
                cx.emit(AppCommand::Feedback(message));
                cx.notify();
            });
    }

    fn set_edit_shortcut(&self, id: &str, edit: bool, cx: &mut Context<Self>) {
        self.change_metadata(
            id.to_owned(),
            crate::ui::application::ProfileMutation::Shortcut(edit),
            cx,
        )
    }

    pub(in crate::ui) fn toggle_profile_favorite(&self, index: usize, cx: &mut Context<Self>) {
        let Some(original) = self.profiles.borrow().get(index).cloned() else {
            return;
        };
        self.change_metadata(
            original.id,
            crate::ui::application::ProfileMutation::Favorite(!original.is_favorite),
            cx,
        );
    }

    fn change_metadata(
        &self,
        id: String,
        change: crate::ui::application::ProfileMutation,
        cx: &mut Context<Self>,
    ) {
        if let Some(preview) = change.submit(id.clone(), cx) {
            self.replace_profiles_from_application(preview);
            cx.notify();
            return;
        }
        let service = self.profile_service();
        self.profile_commit
            .commit(cx, move |mut profiles| {
                change.apply(&id, &mut profiles)?;
                service.persist_sessions(&profiles)?;
                Ok(profiles)
            })
            .on(self, cx, |owner, result, cx| {
                if let Ok(profiles) = result {
                    owner.replace_profiles_from_application(profiles);
                }
                cx.notify();
            });
    }

    fn host_editor_forms_state(&self) -> &RefCell<HostEditorForms> {
        &self.host_editor_forms
    }

    fn host_editor_forms(&self) -> HostEditorForms {
        self.host_editor_forms_state().borrow().clone()
    }

    fn host_editor_forms_mut(&self) -> RefMut<'_, HostEditorForms> {
        self.host_editor_forms_state().borrow_mut()
    }

    pub(in crate::ui) fn host_editor_scroll_handle(&self) -> ScrollHandle {
        self.host_editor_scroll_handle.clone()
    }

    fn reset_host_editor_scroll(&self) {
        self.host_editor_scroll_handle
            .set_offset(Default::default());
    }

    pub(in crate::ui) fn pending_profile_delete(&self) -> Option<PendingProfileDeleteState> {
        self.pending_dialogs.borrow().profile_delete.clone()
    }

    pub(in crate::ui) fn set_pending_profile_delete(
        &self,
        pending: Option<PendingProfileDeleteState>,
    ) {
        self.overlay_revisions.borrow_mut().begin("profile-delete");
        self.pending_dialogs.borrow_mut().profile_delete = pending;
    }

    pub(in crate::ui) fn take_pending_profile_delete(&self) -> Option<PendingProfileDeleteState> {
        self.pending_dialogs.borrow_mut().profile_delete.take()
    }

    pub(in crate::ui) fn cancel_profile_delete(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.profile_delete_overlay(cx.entity());
        if self.take_pending_profile_delete().is_some()
            && let Some(snapshot) = snapshot
        {
            cx.emit(AppCommand::OverlayDismissed(snapshot));
        }
    }

    pub(in crate::ui) fn pending_profile_import_result(
        &self,
    ) -> Option<PendingProfileImportResultState> {
        self.pending_dialogs.borrow().profile_import_result.clone()
    }

    pub(in crate::ui) fn set_pending_profile_import_result(
        &self,
        pending: Option<PendingProfileImportResultState>,
    ) {
        self.overlay_revisions
            .borrow_mut()
            .begin("profile-import-result");
        self.pending_dialogs.borrow_mut().profile_import_result = pending;
    }

    pub(in crate::ui) fn dismiss_profile_import_result(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.profile_import_result_overlay(cx.entity());
        if self
            .pending_dialogs
            .borrow_mut()
            .profile_import_result
            .take()
            .is_some()
            && let Some(snapshot) = snapshot
        {
            cx.emit(AppCommand::OverlayDismissed(snapshot));
        }
    }

    pub(in crate::ui) fn host_password_visible(&self) -> bool {
        self.host_password_visible
    }

    pub(in crate::ui) fn invalidate_deferred_editor_actions(&self) {
        self.pending_save.take();
        self.editor_revision
            .set(self.editor_revision.get().wrapping_add(1).max(1));
    }

    pub(in crate::ui) fn set_host_editor_state(&self, open: bool, is_new: bool) {
        self.invalidate_deferred_editor_actions();
        self.original_profile.replace(if open && !is_new {
            self.selected_profile()
                .and_then(|index| self.profiles.borrow().get(index).cloned())
        } else {
            None
        });
        self.editor_profile_id.replace(if open && !is_new {
            self.selected_profile()
                .and_then(|index| self.profiles.borrow().get(index).map(|p| p.id.clone()))
        } else {
            None
        });
        let mut state = self.editor_state.borrow_mut();
        self.clear_test_feedback();
        // Snapshot the opening revision. Edits invalidate deferred actions without
        // restarting the drawer and section animations for this draft.
        if open {
            state.draft_id = self.editor_revision.get();
        }
        state.expanded = None;
        state.host_editor_open = open;
        state.host_editor_is_new = is_new;
    }

    pub(in crate::ui) fn set_hosts_view_mode(
        &mut self,
        mode: ProfileViewMode,
        cx: &mut Context<Self>,
    ) {
        self.catalog_view.get_mut().hosts_view_mode = mode;
        cx.notify();
    }

    pub(in crate::ui) fn has_local_terminal(&self) -> bool {
        self.profiles.borrow().iter().any(SessionProfile::is_local)
    }

    fn select_filter(&mut self, filter: HostFilter, cx: &mut Context<Self>) {
        let current = &mut self.catalog_view.get_mut().filter;
        *current = if *current == filter {
            HostFilter::All
        } else {
            filter
        };
        cx.notify();
    }

    pub(in crate::ui) fn remove_managed_key_from_editor(&self, key_id: &str, cx: &App) {
        let forms = self.host_editor_forms();
        if forms
            .managed_key_select
            .read(cx)
            .selected_value()
            .is_some_and(|id| id == key_id)
            && forms.editing_auth_method == AuthMethod::ManagedKey
        {
            self.host_editor_forms_mut().editing_auth_method = AuthMethod::Password;
        }
    }

    pub(in crate::ui) fn profile_index(&self, id: &str) -> Option<usize> {
        resolve_profile_index(&self.profiles.borrow(), id)
    }

    pub(in crate::ui) fn profiles(&self) -> Ref<'_, Vec<SessionProfile>> {
        self.profiles.borrow()
    }

    pub(in crate::ui) fn selected_profile(&self) -> Option<usize> {
        self.selected_profile.get()
    }

    pub(in crate::ui) fn set_selected_profile(&self, selected: Option<usize>) {
        self.selected_profile.set(selected);
    }

    fn profile_service(&self) -> ProfileService {
        ProfileService::new(
            self.services.session_store.clone(),
            self.services.secrets.clone(),
        )
    }

    pub(in crate::ui) fn owner_window(&self) -> gpui_kit::AnyWindowHandle {
        self.window_handle
    }

    pub(in crate::ui) fn editor_state(&self) -> HostEditorState {
        self.editor_state.borrow().clone()
    }
    pub(in crate::ui) fn catalog_view(&self) -> HostsCatalogViewState {
        self.catalog_view.borrow().clone()
    }
    pub(in crate::ui) fn replace_profiles_from_application(&self, profiles: Vec<SessionProfile>) {
        let selected_id = self.selected_profile().and_then(|ix| {
            self.profiles
                .borrow()
                .get(ix)
                .map(|profile| profile.id.clone())
        });
        self.selected_profile
            .set(selected_id.and_then(|id| profiles.iter().position(|profile| profile.id == id)));
        let filter = &mut self.catalog_view.borrow_mut().filter;
        let available = match &*filter {
            HostFilter::All => true,
            HostFilter::Favorites => profiles.iter().any(|p| !p.is_local() && p.is_favorite),
            HostFilter::Recent => profiles
                .iter()
                .any(|p| !p.is_local() && p.last_connected_at.is_some()),
            HostFilter::Group(group) => profiles
                .iter()
                .any(|p| !p.is_local() && p.group.trim() == group),
        };
        if !available {
            *filter = HostFilter::All;
        }
        self.profiles.replace(profiles);
    }
    pub(in crate::ui) fn replace_proxies_from_application(&self, proxies: Vec<ProxyProfile>) {
        self.proxies.replace(proxies);
    }
    pub(in crate::ui) fn credentials_changed(
        &mut self,
        secrets: SecretStore,
        status: LocalVaultStatus,
        cx: &mut Context<Self>,
    ) {
        self.services.secrets = secrets;
        self.services.local_vault_status = status;
        cx.notify();
    }
}
impl EventEmitter<AppCommand> for HostsController {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProfileInputPurpose {
    Save,
    ConnectionTest,
}

impl ProfileInputPurpose {
    fn requires_name(self) -> bool {
        matches!(self, Self::Save)
    }
}
pub(in crate::ui) struct HostConnectionTest {
    pub(in crate::ui) in_progress: bool,
    cancel: std::rc::Rc<dyn Fn(&mut App)>,
}
impl HostConnectionTest {
    pub(in crate::ui) fn new(in_progress: bool, cancel: impl Fn(&mut App) + 'static) -> Self {
        Self {
            in_progress,
            cancel: std::rc::Rc::new(cancel),
        }
    }
    pub(in crate::ui) fn cancel(&self, cx: &mut App) {
        (self.cancel)(cx);
    }
}

fn resolve_profile_index(profiles: &[SessionProfile], id: &str) -> Option<usize> {
    profiles.iter().position(|profile| profile.id == id)
}

impl HostsController {
    pub(in crate::ui) fn current_overlay(
        &self,
        controller: Entity<Self>,
    ) -> Option<OverlaySnapshot> {
        self.profile_delete_overlay(controller.clone())
            .or_else(|| self.profile_import_result_overlay(controller))
    }

    fn profile_delete_overlay(&self, controller: Entity<Self>) -> Option<OverlaySnapshot> {
        let prompt = self.pending_profile_delete()?;
        let revision = self.overlay_revisions.borrow().current("profile-delete");
        let render_controller = controller.clone();
        let dismiss_controller = controller.clone();
        Some(
            OverlaySnapshot::new(
                format!("hosts:profile-delete:{}", prompt.profile_id),
                revision,
                move |progress, _, _| {
                    Self::render_profile_delete_prompt(
                        render_controller.clone(),
                        &prompt,
                        revision,
                        progress,
                    )
                },
                move |_, cx| {
                    dismiss_controller.update(cx, |this, cx| {
                        if this.overlay_revisions.borrow().current("profile-delete") == revision {
                            this.cancel_profile_delete(cx);
                        }
                    });
                },
            )
            .with_submit(move |window, cx| {
                controller.update(cx, |this, cx| {
                    if this.overlay_revisions.borrow().current("profile-delete") == revision {
                        this.confirm_profile_delete(window, cx);
                    }
                });
            }),
        )
    }

    fn profile_import_result_overlay(&self, controller: Entity<Self>) -> Option<OverlaySnapshot> {
        let prompt = self.pending_profile_import_result()?;
        let revision = self
            .overlay_revisions
            .borrow()
            .current("profile-import-result");
        let render_controller = controller.clone();
        Some(OverlaySnapshot::new(
            "hosts:profile-import-result",
            revision,
            move |progress, _, _| {
                Self::render_profile_import_result(
                    render_controller.clone(),
                    &prompt,
                    revision,
                    progress,
                )
            },
            move |_, cx| {
                controller.update(cx, |this, cx| {
                    if this
                        .overlay_revisions
                        .borrow()
                        .current("profile-import-result")
                        == revision
                    {
                        this.dismiss_profile_import_result(cx);
                    }
                });
            },
        ))
    }
}

pub(in crate::ui) fn initial_profile_selection(
    profiles: &[SessionProfile],
    selected_profile: Option<usize>,
) -> InitialProfileSelection {
    let selected_profile_data = selected_profile.and_then(|index| profiles.get(index).cloned());
    let editing_auth_method = selected_profile_data
        .as_ref()
        .map(SessionProfile::effective_auth_method)
        .map(HostsController::host_editor_auth_method)
        .unwrap_or_default();
    let available_groups = HostsController::collect_available_groups(profiles);
    let selected_group = selected_profile_data
        .as_ref()
        .map(|profile| profile.group.trim().to_string())
        .unwrap_or_default();
    let selected_existing_group = available_groups
        .iter()
        .find(|group| group.eq_ignore_ascii_case(selected_group.as_str()))
        .cloned();

    InitialProfileSelection {
        selected_profile_data,
        editing_auth_method,
        available_groups,
        selected_group,
        selected_existing_group,
    }
}

pub(in crate::ui) struct InitialProfileSelection {
    pub(in crate::ui) selected_profile_data: Option<SessionProfile>,
    pub(in crate::ui) editing_auth_method: AuthMethod,
    pub(in crate::ui) available_groups: Vec<String>,
    pub(in crate::ui) selected_group: String,
    pub(in crate::ui) selected_existing_group: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::contracts::{CatalogReader, ProfileCommitOperation, ProfileCommitter};
    use gpui_kit::test::{TestEventExt, TestQueryExt, TestWindowExt};
    use gpui_kit::{Render, TestAppContext, WindowBounds, WindowOptions, point, px, size};
    use miaominal_secrets::CredentialStore;
    use miaominal_secrets::credential_backend::CredentialBackend;

    #[test]
    fn proxy_jump_options_exclude_current_host_existing_hops_and_non_ssh_profiles() {
        let profiles = [
            ProfileKind::Ssh,
            ProfileKind::Ssh,
            ProfileKind::Telnet,
            ProfileKind::Rdp,
            ProfileKind::Local,
            ProfileKind::Ssh,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, kind)| {
            let mut profile = SessionProfile::blank(index.to_string(), index);
            profile.kind = kind;
            profile
        })
        .collect::<Vec<_>>();
        let hops = ["1".to_owned()];
        let mut candidates = HostsController::proxy_jump_candidates(&profiles, "0", &hops);
        assert_eq!(candidates.next().unwrap().id, "5");
        assert!(candidates.next().is_none());
        assert!(
            HostsController::proxy_jump_candidates(&profiles[..5], "0", &hops)
                .next()
                .is_none()
        );
    }

    struct EmptyCredentials;
    impl CredentialBackend for EmptyCredentials {
        fn name(&self) -> &'static str {
            "host-tests"
        }
        fn get(&self, _: &str, _: &str) -> anyhow::Result<Option<String>> {
            Ok(None)
        }
        fn set(&self, _: &str, _: &str, _: &str) -> anyhow::Result<()> {
            Ok(())
        }
        fn delete(&self, _: &str, _: &str) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct CatalogFixture {
        profiles: RefCell<Vec<SessionProfile>>,
        commits: Cell<usize>,
    }

    impl CatalogReader for CatalogFixture {
        fn profiles(&self) -> Vec<SessionProfile> {
            self.profiles.borrow().clone()
        }
        fn profile(&self, id: &str) -> Option<SessionProfile> {
            self.profiles
                .borrow()
                .iter()
                .find(|profile| profile.id == id)
                .cloned()
        }
        fn proxies(&self) -> Vec<ProxyProfile> {
            Vec::new()
        }
    }

    impl ProfileCommitter for CatalogFixture {
        fn commit(
            &self,
            _: &mut App,
            operation: ProfileCommitOperation,
        ) -> crate::ui::application::persistence::Commit<Vec<SessionProfile>> {
            crate::ui::application::persistence::Commit::ready((|| {
                let profiles = operation(self.profiles())?;
                if profiles != *self.profiles.borrow() {
                    self.profiles.replace(profiles.clone());
                    self.commits.set(self.commits.get() + 1);
                }
                Ok(profiles)
            })())
        }
    }

    struct Harness {
        controller: Entity<HostsController>,
    }
    impl Render for Harness {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let save_controller = self.controller.clone();
            div().size_full().child(
                self.controller
                    .read(cx)
                    .render_hosts_editor_sidebar(
                        self.controller.clone(),
                        HostConnectionTest::new(false, |_| {}),
                        |_, _| {},
                        move |window, cx| {
                            save_controller.update(cx, |controller, cx| {
                                controller.request_profile_save(false, window, cx)
                            })
                        },
                        |_, _| {},
                        window,
                        cx,
                    )
                    .test_surface(),
            )
        }
    }

    fn test_args(
        catalog: &Rc<CatalogFixture>,
        profiles: Vec<SessionProfile>,
    ) -> HostsControllerArgs {
        HostsControllerArgs {
            catalog_query: CatalogQueryPort::new(catalog.clone()),
            profile_commit: ProfileCommitPort::new(catalog.clone()),
            session_store: None,
            secrets: SecretStore::with_credentials(CredentialStore::with_backend(
                "host-tests",
                EmptyCredentials,
            )),
            selected_profile: (!profiles.is_empty()).then_some(0),
            profiles,
            proxies: vec![],
            managed_keys: vec![],
            local_vault_status: LocalVaultStatus::Disabled,
        }
    }

    struct EmptyPageHarness {
        controller: Entity<HostsController>,
    }

    impl Render for EmptyPageHarness {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(self.controller.read(cx).render_hosts_page(
                    self.controller.clone(),
                    |_, _, _| {},
                    |_, _, _| {},
                    |_, _, _| {},
                    |_, _, _| {},
                    crate::ui::components::CatalogLayout::new(
                        window.viewport_size().width.as_f32() - 48.0,
                        0.0,
                        0.0,
                    ),
                    24.0,
                    crate::ui::components::animation::WorkspaceEntrance::COMPLETE,
                ))
        }
    }

    #[gpui_kit::test]
    fn host_empty_page_centers_below_shortcuts_without_catalog_controls(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let catalog = Rc::new(CatalogFixture::default());
        let (handle, view) = crate::ui::windowing::open_test_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(900.0), px(720.0)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    let controller =
                        cx.new(|cx| HostsController::new(test_args(&catalog, vec![]), window, cx));
                    EmptyPageHarness { controller }
                })
            },
        );
        for height in [720.0, 480.0, 720.0] {
            cx.simulate_window_resize(handle, size(px(900.0), px(height)));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                let region = window.find("hosts-empty-region").bounds();
                let content = window.find("empty-state-content").bounds();
                assert!(f32::from(content.center().x - region.center().x).abs() <= 1.0);
                assert!(f32::from(content.center().y - region.center().y).abs() <= 1.0);
                assert!(content.top() >= region.top());
                assert!(content.bottom() <= region.bottom());
                // The Agent shortcut remains available even without a local profile.
                assert!(window.find("quick-agent").visible());
                assert!(window.find("quick-agent").bounds().bottom() <= region.top());
                assert_eq!(region.size.width, window.viewport_size().width);
                assert_eq!(region.bottom(), window.viewport_size().height);
                assert!(window.try_find("host-filter:").is_none());
                assert!(window.try_find("hosts-view-mode").is_none());
                assert!(window.try_find("hosts-empty-create").is_none());
                assert!(window.try_find("hosts-library").is_none());
            })
            .unwrap();
        }
        let controller = cx.update(|cx| view.read(cx).controller.clone());
        cx.simulate_window_resize(handle, size(px(900.0), px(360.0)));
        cx.update_window(handle, |_, window, cx| {
            controller.update(cx, |owner, cx| {
                owner
                    .profiles
                    .replace(vec![SessionProfile::blank_local("local", 0)]);
                cx.notify();
            });
            window.render_frame(cx);
            let region = window.find("hosts-empty-region").bounds();
            let content = window.find("empty-state-content").bounds();
            assert!(region.size.height > px(0.0));
            assert!(content.top() >= region.top());
            assert!(window.find("quick-host-local:connect").visible());
            assert!(
                window.find("quick-host-local:more").bounds().right()
                    <= window.find("quick-agent").bounds().left()
            );
            assert!(window.try_find("host-filter:").is_none());
            assert!(window.try_find("hosts-view-mode").is_none());
            assert!(window.try_find("hosts-empty-create").is_none());
            if content.size.height > region.size.height {
                window.scroll(
                    "hosts-empty-region",
                    gpui_kit::ScrollDelta::Pixels(point(px(0.0), px(-1000.0))),
                    cx,
                );
                assert!(window.find("empty-state-content").bounds().bottom() <= region.bottom());
            } else {
                assert!(f32::from(content.center().y - region.center().y).abs() <= 1.0);
            }
        })
        .unwrap();
        cx.simulate_window_resize(handle, size(px(900.0), px(720.0)));
        cx.update_window(handle, |_, window, cx| {
            controller.update(cx, |owner, cx| {
                owner
                    .profiles
                    .replace(vec![SessionProfile::blank("remote", 0)]);
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.find("host-filter:").visible());
            assert!(window.find("hosts-view-mode").visible());
            assert!(window.try_find("empty-state-content").is_none());
            window.click("hosts-view-mode-list", cx);
            assert_eq!(
                controller.read(cx).catalog_view().hosts_view_mode,
                ProfileViewMode::List
            );
            controller.update(cx, |owner, cx| {
                owner.profiles.replace(Vec::new());
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.find("empty-state-content").visible());
            assert!(window.try_find("host-filter:").is_none());
            assert!(window.try_find("hosts-view-mode").is_none());
            assert!(window.try_find("hosts-empty-create").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn failed_saves_keep_drafts_and_refreshes_do_not_publish(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let catalog = Rc::new(CatalogFixture::default());
        let source = catalog.clone();
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let mut profile = SessionProfile::blank("alpha", 1);
            profile.host = "example.test".into();
            profile.username = "user".into();
            profile.auth_method = Some(AuthMethod::KeyboardInteractive);
            let controller = cx.new(|cx| {
                HostsController::new(
                    {
                        source.profiles.replace(vec![profile.clone()]);
                        let mut args = test_args(&source, vec![profile]);
                        args.session_store = Some(SessionStore::with_path(std::env::temp_dir()));
                        args
                    },
                    window,
                    cx,
                )
            });
            Harness { controller }
        });
        let controller = view.read_with(cx, |view, _| view.controller.clone());
        cx.update(|window, cx| {
            controller.update(cx, |controller, cx| {
                controller.open_profile_editor(0, vec![], window, cx);
                let forms = controller.host_editor_forms();
                set_input_value(&forms.name_input, "Unsaved draft", window, cx);
                let before = controller.profiles.borrow().clone();
                controller
                    .read_profile_save_draft(cx)
                    .expect("valid editor draft");
                controller.request_profile_save(false, window, cx);
                assert!(controller.editor_state().host_editor_open);
                assert_eq!(forms.name_input.read(cx).value(), "Unsaved draft");
                assert_eq!(*controller.profiles.borrow(), before);
                controller.toggle_profile_favorite(0, cx);
                controller.set_edit_shortcut("alpha", true, cx);
                controller.duplicate_profile_at_index(0, cx);
                assert_eq!(*controller.profiles.borrow(), before);
                controller.replace_profiles_from_application(before.clone());
                cx.notify();
                assert_eq!(forms.name_input.read(cx).value(), "Unsaved draft");
                controller
                    .host_editor_scroll_handle()
                    .set_offset(point(px(0.0), px(-120.0)));
                controller.open_profile_editor(0, vec![], window, cx);
                assert_eq!(
                    controller.host_editor_scroll_handle().offset(),
                    point(px(0.0), px(0.0))
                );
                controller.replace_profiles_from_application(vec![]);
                assert!(controller.read_profile_save_draft(cx).is_err());
                assert_eq!(controller.current_profile_id(), "alpha");
                controller.replace_profiles_from_application(before);
            })
        });
        assert_eq!(catalog.commits.get(), 0);
        let store_path = std::env::temp_dir().join(format!(
            "miaominal-host-commit-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        cx.update(|window, cx| {
            controller.update(cx, |controller, cx| {
                controller.services.session_store =
                    Some(SessionStore::with_path(store_path.clone()));
                controller.open_profile_editor(0, vec![], window, cx);
                let forms = controller.host_editor_forms();
                set_input_value(&forms.name_input, "Committed", window, cx);
                controller.request_profile_save(false, window, cx);
                assert!(!controller.editor_state().host_editor_open);
                assert_eq!(controller.profiles.borrow()[0].name, "Committed");
            })
        });
        assert_eq!(catalog.commits.get(), 1);
        cx.update(|_, cx| {
            controller.update(cx, |controller, cx| {
                let snapshot = controller.profiles.borrow().clone();
                controller.replace_profiles_from_application(snapshot);
                cx.notify();
            })
        });
        assert_eq!(catalog.commits.get(), 1);
        std::fs::remove_file(store_path).unwrap();
    }

    #[gpui_kit::test]
    fn desktop_options_keep_expanded_sections_visible(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let catalog = Rc::new(CatalogFixture::default());
        let (handle, harness) = crate::ui::windowing::open_test_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(480.), px(1600.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                let profiles = vec![
                    SessionProfile::blank_rdp("rdp", 1),
                    SessionProfile::blank_vnc("vnc", 2),
                ];
                let controller =
                    cx.new(|cx| HostsController::new(test_args(&catalog, profiles), window, cx));
                cx.new(|_| Harness { controller })
            },
        );
        let controller = cx.update(|cx| harness.read(cx).controller.clone());
        for (index, section, toggle, field) in [
            (
                0,
                "host-editor-rdp-display",
                "rdp.desktop.start_fullscreen",
                "rdp.desktop.start_fullscreen",
            ),
            (
                1,
                "host-editor-organization",
                "vnc.view_only",
                "host-tag-input",
            ),
        ] {
            cx.update_window(handle, |_, window, cx| {
                controller.update(cx, |owner, cx| {
                    owner.open_profile_editor(index, vec![], window, cx)
                });
                window.render_frame(cx);
                window.click(section, cx);
                window.render_frame(cx);
            })
            .unwrap();
            cx.background_executor
                .advance_clock(std::time::Duration::from_millis(240));
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                let before = window.find(field).bounds();
                let revision = controller.read(cx).editor_revision.get();
                window.click(toggle, cx);
                window.render_frame(cx);
                assert_ne!(controller.read(cx).editor_revision.get(), revision);
                // The very first frame must still contain the fully expanded fields.
                assert_eq!(window.find(field).bounds(), before);
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn changing_a_host_draft_resets_sections_and_rejects_stale_test_results(
        cx: &mut TestAppContext,
    ) {
        use crate::ui::contracts::TabId;
        cx.update(gpui_kit::init);
        cx.update(crate::ui::components::prompt::install);
        let source = Rc::new(CatalogFixture::default());
        let (handle, harness) = crate::ui::windowing::open_test_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(480.), px(720.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    let controller = cx.new(|cx| {
                        HostsController::new(
                            test_args(
                                &source,
                                vec![
                                    SessionProfile::blank("alpha", 1),
                                    SessionProfile::blank("beta", 2),
                                ],
                            ),
                            window,
                            cx,
                        )
                    });
                    controller.update(cx, |owner, cx| {
                        owner.open_profile_editor(0, vec![], window, cx)
                    });
                    Harness { controller }
                })
            },
        );
        let controller = cx.update(|cx| harness.read(cx).controller.clone());
        let (first, second) = (TabId::new(23), TabId::new(24));
        cx.update_window(handle, |_, window, cx| {
            for (action, section) in [
                ("host-editor-organization", EditorSection::Organization),
                ("host-editor-route", EditorSection::Route),
                ("host-editor-startup", EditorSection::Startup),
                ("host-editor-terminal", EditorSection::Terminal),
            ] {
                window.render_frame(cx);
                window.click(action, cx);
                assert!(controller.read(cx).editor_state().expanded == Some(section));
                window.render_frame(cx);
                window.click(action, cx);
                assert!(controller.read(cx).editor_state().expanded.is_none());
            }
            window.render_frame(cx);
            assert!(window.try_find("host-tag-input").is_none());
            window.click("host-editor-organization", cx);
            window.render_frame(cx);
            assert!(window.try_find("host-tag-input").is_none());
        })
        .unwrap();
        let section_gap = |window: &mut Window| {
            window.find("host-editor-route").bounds().top()
                - window.find("host-editor-organization").bounds().top()
        };
        let start = cx
            .update_window(handle, |_, window, _| section_gap(window))
            .unwrap();
        cx.background_executor
            .advance_clock(std::time::Duration::from_millis(120));
        let halfway = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                section_gap(window)
            })
            .unwrap();
        assert!(halfway > start);
        cx.background_executor
            .advance_clock(std::time::Duration::from_millis(120));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(section_gap(window) > halfway);
            assert!(window.find("host-tag-input").visible());
            assert!(controller.read(cx).dirty_revision(cx).is_none());
            let host = controller.read(cx);
            host.begin_test_feedback(first);
            assert!(!host.update_test_feedback(second, None, Some(Ok(()))));
            assert!(host.update_test_feedback(first, Some("waiting"), None));
            assert!(matches!(
                &*host.test_feedback.borrow(),
                Some(HostEditorFeedback::Running { phase, .. }) if phase == "waiting"
            ));
            controller.update(cx, |owner, cx| {
                owner.open_profile_editor(1, vec![], window, cx)
            });
            let host = controller.read(cx);
            assert!(host.editor_state().expanded.is_none());
            assert!(!host.update_test_feedback(first, None, Some(Err("old failure"))));
            assert!(host.test_feedback.borrow().is_none());
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            let host = controller.read(cx);
            host.begin_test_feedback(second);
            assert!(host.update_test_feedback(second, None, Some(Ok(()))));
            assert!(matches!(
                *host.test_feedback.borrow(),
                Some(HostEditorFeedback::Succeeded(_))
            ));
            assert!(!host.update_test_feedback(second, None, Some(Err("late"))));
            host.begin_test_feedback(first);
            assert!(host.update_test_feedback(first, None, Some(Err("refused"))));
            assert!(matches!(
                &*host.test_feedback.borrow(),
                Some(HostEditorFeedback::Failed(m)) if m == "refused"
            ));
            let input = host.host_editor_forms().host_input;
            let id = ("input", input.entity_id());
            window.render_frame(cx);
            window.click(id, cx);
            window.input("new.example", cx);
            assert_eq!(window.find(id).value(), Some("new.example"));
            let name = controller.read(cx).host_editor_forms().name_input;
            let name_id = ("input", name.entity_id());
            window.click("drawer-rename", cx);
            assert_eq!(window.find(name_id).focused(), Some(true));
            window.input("新名称", cx);
            assert_eq!(window.find(name_id).value(), Some("新名称"));
        })
        .unwrap();
        cx.run_until_parked();
        assert!(cx.update(|cx| controller.read(cx).test_feedback.borrow().is_none()));
        cx.update_window(handle, |_, window, cx| {
            assert!(controller.read(cx).dirty_revision(cx).is_some());
            window.render_frame(cx);
            window.click("drawer-close", cx);
        })
        .unwrap();
        cx.update_window(handle, |_, window, cx| {
            assert!(window.has_active_prompt());
            window.render_frame(cx);
            window.click("prompt-action-0", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            assert!(controller.read(cx).editor_state().host_editor_open);
            assert!(!window.has_active_prompt());
            window.render_frame(cx);
            window.click("host-editor-cancel", cx);
        })
        .unwrap();
        cx.update_window(handle, |_, window, cx| {
            assert!(window.has_active_prompt());
            window.render_frame(cx);
            window.click("prompt-action-1", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!cx.update(|cx| controller.read(cx).editor_state().host_editor_open));
    }

    #[gpui_kit::test]
    fn local_profile_editor_accepts_keyboard_input_and_saves_through_pointer(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let catalog = Rc::new(CatalogFixture::default());
        let source = catalog.clone();
        let store_path = std::env::temp_dir().join(format!(
            "miaominal-host-local-ui-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (window_handle, harness) = crate::ui::windowing::open_test_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(480.), px(1200.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    let controller = cx.new(|cx| {
                        let mut args = test_args(&source, vec![]);
                        args.session_store = Some(SessionStore::with_path(store_path.clone()));
                        HostsController::new(args, window, cx)
                    });
                    controller.update(cx, |controller, cx| {
                        controller.add_profile(vec![], window, cx)
                    });
                    Harness { controller }
                })
            },
        );
        let controller = cx.update(|cx| harness.read(cx).controller.clone());
        let forms = cx.update(|cx| controller.read(cx).host_editor_forms());
        let name_id = ("input", forms.name_input.entity_id());
        let shell_id = ("input", forms.local_shell_input.entity_id());
        let args_id = ("input", forms.local_shell_args_input.entity_id());
        cx.update_window(window_handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(shell_id).is_none());
            window.click("host-editor-profile-kind-section", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window_handle, |_, window, cx| {
            window.render_frame(cx);
            let target = window
                .find_by_label(&i18n::string("hosts.editor.profile_kinds.local"))
                .bounds()
                .center();
            window.pointer_move(target, None, cx);
            window.pointer_down(target, gpui_kit::MouseButton::Left, cx);
            window.pointer_up(target, gpui_kit::MouseButton::Left, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window_handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                controller.read(cx).host_editor_forms().profile_kind,
                ProfileKind::Local
            );
            assert!(window.find(shell_id).visible());
            window.click("host-editor-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(catalog.commits.get(), 0);
        assert!(cx.update(|cx| controller.read(cx).editor_state().host_editor_open));
        let executable = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        cx.update_window(window_handle, |_, window, cx| {
            window.click(name_id, cx);
            window.press("secondary-a", cx);
            window.input("本地草稿x", cx);
            window.press("backspace", cx);
            assert_eq!(window.find(name_id).value(), Some("本地草稿"));
            assert_eq!(window.find(name_id).focused(), Some(true));
            window.click(shell_id, cx);
            window.input(&executable, cx);
            assert_eq!(window.find(shell_id).value(), Some(executable.as_str()));
            window.click(args_id, cx);
            window.input("--login", cx);
            assert_eq!(window.find(args_id).value(), Some("--login"));
            assert!(window.try_find("host-tag-input").is_none());
            window.click("host-editor-organization", cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.background_executor
            .advance_clock(std::time::Duration::from_millis(240));
        cx.update_window(window_handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("host-tag-input", cx);
            window.input("Local shell", cx);
            window.click("host-editor-terminal", cx);
            window.render_frame(cx);
            assert!(window.try_find("host-tag-input").is_some());
        })
        .unwrap();
        cx.background_executor
            .advance_clock(std::time::Duration::from_millis(240));
        cx.update_window(window_handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("host-tag-input").is_none());
            assert!(controller.read(cx).editor_state().expanded == Some(EditorSection::Terminal));
            controller
                .read(cx)
                .read_profile_save_draft(cx)
                .expect("UI produced a valid local profile draft");
            window.click("host-editor-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(catalog.commits.get(), 1);
        let profile = &catalog.profiles.borrow()[0];
        assert_eq!(profile.kind, ProfileKind::Local);
        assert_eq!(profile.name, "本地草稿");
        assert_eq!(profile.local_shell, executable);
        assert_eq!(profile.local_shell_args, "--login");
        assert_eq!(profile.tags, ["Local shell"]);
        assert!(profile.host.is_empty());
        assert!(profile.proxy_jump_profile_ids.is_empty());
        assert!(!cx.update(|cx| controller.read(cx).editor_state().host_editor_open));
        std::fs::remove_file(store_path).unwrap();
    }

    #[gpui_kit::test]
    fn telnet_profile_editor_uses_telnet_defaults_and_saves_without_ssh_identity(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let catalog = Rc::new(CatalogFixture::default());
        let source = catalog.clone();
        let store_path = std::env::temp_dir().join(format!(
            "miaominal-host-telnet-ui-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (window_handle, harness) = crate::ui::windowing::open_test_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(480.), px(1200.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    let controller = cx.new(|cx| {
                        let mut args = test_args(&source, vec![]);
                        args.session_store = Some(SessionStore::with_path(store_path.clone()));
                        HostsController::new(args, window, cx)
                    });
                    controller.update(cx, |controller, cx| {
                        controller.add_profile(vec![], window, cx)
                    });
                    Harness { controller }
                })
            },
        );
        let controller = cx.update(|cx| harness.read(cx).controller.clone());
        let forms = cx.update(|cx| controller.read(cx).host_editor_forms());
        let name_id = ("input", forms.name_input.entity_id());
        let host_id = ("input", forms.host_input.entity_id());
        let port_id = ("input", forms.port_input.entity_id());
        let password_id = ("input", forms.password_input.entity_id());
        let agent_identity_id = ("input", forms.agent_identity_input.entity_id());
        cx.update_window(window_handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("host-editor-profile-kind-section", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window_handle, |_, window, cx| {
            window.render_frame(cx);
            let target = window
                .find_by_label(&i18n::string("hosts.editor.profile_kinds.telnet"))
                .bounds()
                .center();
            window.pointer_move(target, None, cx);
            window.pointer_down(target, gpui_kit::MouseButton::Left, cx);
            window.pointer_up(target, gpui_kit::MouseButton::Left, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window_handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                controller.read(cx).host_editor_forms().profile_kind,
                ProfileKind::Telnet
            );
            window.render_frame(cx);
            assert_eq!(window.find(port_id).value(), Some("23"));
            assert!(window.find(password_id).visible());
            assert!(window.try_find(agent_identity_id).is_none());
            assert!(window.try_find("host-editor-test-connection").is_none());
            assert!(
                window
                    .find("host-editor-telnet-agent-exec-section")
                    .visible()
            );

            window.click(host_id, cx);
            window.input("switch.lan", cx);
            window.click(name_id, cx);
            window.press("secondary-a", cx);
            window.input("Core switch", cx);
            let draft = controller
                .read(cx)
                .read_profile_save_draft(cx)
                .expect("a Telnet profile needs no username or SSH identity");
            assert_eq!(draft.kind, ProfileKind::Telnet);
            window.click("host-editor-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(catalog.commits.get(), 1);
        let profile = &catalog.profiles.borrow()[0];
        assert_eq!(profile.kind, ProfileKind::Telnet);
        assert_eq!(profile.name, "Core switch");
        assert_eq!(profile.host, "switch.lan");
        assert_eq!(profile.port, 23);
        assert!(profile.username.is_empty());
        assert!(profile.proxy_jump_profile_ids.is_empty());
        assert!(profile.environment_variables.is_empty());
        assert!(
            profile.agent_suggests_only(),
            "AI execution is opt-in for Telnet"
        );
        assert!(!cx.update(|cx| controller.read(cx).editor_state().host_editor_open));
        std::fs::remove_file(store_path).unwrap();
    }

    #[cfg(feature = "embedded-vnc")]
    #[gpui_kit::test]
    fn vnc_editor_saves_only_desktop_fields_and_validates_utf8_and_ssh(cx: &mut TestAppContext) {
        use gpui_kit::ElementId;
        cx.update(gpui_kit::init);
        let catalog = Rc::new(CatalogFixture::default());
        let mut ssh = SessionProfile::blank("entry", 1);
        ssh.host = "entry.invalid".into();
        ssh.username = "ssh-user".into();
        catalog.profiles.replace(vec![ssh]);
        let directory = tempfile::tempdir().unwrap();
        let (handle, harness) = crate::ui::windowing::open_test_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(480.), px(1350.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.set_reduce_motion(true);
                cx.new(|cx| {
                    let mut args = test_args(&catalog, catalog.profiles());
                    args.session_store = Some(SessionStore::with_path(
                        directory.path().join("sessions.toml"),
                    ));
                    let controller = cx.new(|cx| HostsController::new(args, window, cx));
                    controller.update(cx, |owner, cx| owner.add_profile(vec![], window, cx));
                    Harness { controller }
                })
            },
        );
        let owner = cx.update(|cx| harness.read(cx).controller.clone());
        let forms = cx.update(|cx| owner.read(cx).host_editor_forms());
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("host-editor-profile-kind-section", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let protocol = window.find_by_label("VNC").bounds().center();
            window.pointer_move(protocol, None, cx);
            window.pointer_down(protocol, gpui_kit::MouseButton::Left, cx);
            window.pointer_up(protocol, gpui_kit::MouseButton::Left, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                owner.read(cx).host_editor_forms().profile_kind,
                ProfileKind::Vnc
            );
            assert_eq!(forms.port_input.read(cx).value(), "5900");
            assert!(
                window
                    .try_find(("input", forms.username_input.entity_id()))
                    .is_none()
            );
            assert!(window.try_find("host-editor-test-connection").is_none());
            assert!(window.try_find("host-editor-terminal").is_none());
            set_input_value(&forms.name_input, "VNC Lab", window, cx);
            set_input_value(&forms.host_input, "::1", window, cx);
            set_input_value(&forms.username_input, "hidden", window, cx);
            set_input_value(&forms.private_key_input, "unused", window, cx);
            for port in ["0", "65536", ":1"] {
                set_input_value(&forms.port_input, port, window, cx);
                assert!(owner.read(cx).read_profile_save_draft(cx).is_err());
            }
            set_input_value(&forms.port_input, "5901", window, cx);
            set_input_value(&forms.password_input, "密码123", window, cx);
            assert!(owner.read(cx).read_profile_save_draft(cx).is_err());
            set_input_value(&forms.password_input, "密码12", window, cx);
            assert_eq!(
                owner
                    .read(cx)
                    .read_profile_save_draft(cx)
                    .unwrap()
                    .password
                    .len(),
                8
            );
            set_input_value(&forms.password_input, "", window, cx);
            window.click(
                ElementId::from((
                    ElementId::from("host-editor-vnc-route"),
                    "item-1".to_string(),
                )),
                cx,
            );
            window.render_frame(cx);
            assert!(owner.read(cx).read_profile_save_draft(cx).is_err());
            owner
                .read(cx)
                .host_editor_forms_mut()
                .vnc_route
                .ssh_profile_id = Some("entry".into());
            window.click("vnc.view_only", cx);
            window.click("vnc.shared", cx);
            window.click("host-editor-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(catalog.commits.get(), 1);
        let saved = catalog.profiles().pop().unwrap();
        assert!(saved.is_vnc() && saved.id.starts_with("vnc-"));
        assert_eq!((saved.host.as_str(), saved.port), ("::1", 5901));
        assert!(saved.username.is_empty() && saved.private_key_path.is_empty());
        assert!(!saved.has_stored_password && saved.rdp.is_none());
        let options = saved.vnc.unwrap();
        assert_eq!(options.connection_mode, VncConnectionMode::SshTunnel);
        assert_eq!(options.ssh_profile_id.as_deref(), Some("entry"));
        assert!(options.view_only && !options.shared);
    }

    #[gpui_kit::test]
    fn vnc_edit_clears_a_revealed_secret_and_rejects_a_concurrent_target_change(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let catalog = Rc::new(CatalogFixture::default());
        let mut host = SessionProfile::blank_vnc("vnc-a", 1);
        host.host = "127.0.0.1".into();
        host.has_stored_password = true;
        catalog.profiles.replace(vec![host.clone()]);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let args = test_args(&catalog, catalog.profiles());
            let controller = cx.new(|cx| HostsController::new(args, window, cx));
            Harness { controller }
        });
        let controller = view.read_with(cx, |view, _| view.controller.clone());
        cx.update(|window, cx| {
            controller.update(cx, |owner, cx| {
                owner.open_profile_editor(0, vec![], window, cx);
                let forms = owner.host_editor_forms();
                assert!(owner.credential_profile(cx).is_some());
                set_input_value(&forms.password_input, "previous", window, cx);
                set_input_value(&forms.host_input, "other.invalid", window, cx);
                owner.vnc_target_edited(window, cx);
                assert!(forms.password_input.read(cx).value().is_empty());
                assert!(owner.credential_profile(cx).is_none());
                let draft = owner.read_profile_save_draft(cx).unwrap();
                assert!(!draft.has_stored_password);
                set_input_value(&forms.password_input, "new", window, cx);
                set_input_value(&forms.port_input, "5901", window, cx);
                owner.vnc_target_edited(window, cx);
                assert_eq!(forms.password_input.read(cx).value().as_str(), "new");
                let submission = HostSaveSubmission {
                    original_vnc: forms.original_vnc.clone(),
                    original_rdp_route: None,
                    original_kind: Some(ProfileKind::Vnc),
                    profile: draft,
                    editor_revision: owner.editor_revision.get(),
                    favorite_override: None,
                };
                host.port += 1;
                assert!(
                    rebase_host_submission(&owner.profile_service(), &[host.clone()], submission)
                        .is_err()
                );
                owner.replace_profiles_from_application(vec![host]);
                assert!(owner.read_profile_save_draft(cx).is_err());
            });
        });
    }

    #[gpui_kit::test]
    fn rdp_editor_saves_device_and_display_choices_per_host(cx: &mut TestAppContext) {
        use gpui_kit::ElementId;
        use miaominal_core::rdp::{RdpAudio, RdpDisplayMode, RdpShortcuts};
        cx.update(gpui_kit::init);
        let catalog = Rc::new(CatalogFixture::default());
        let mut host = SessionProfile::blank_rdp("desktop", 1);
        host.host = "desktop.invalid".into();
        host.name = "Test desktop".into();
        host.username = "tester".into();
        catalog.profiles.replace(vec![host]);
        let directory = tempfile::tempdir().unwrap();
        let (handle, harness) = crate::ui::windowing::open_test_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(480.), px(1050.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.set_reduce_motion(true);
                cx.new(|cx| {
                    let mut args = test_args(&catalog, catalog.profiles());
                    args.session_store =
                        Some(SessionStore::with_path(directory.path().join("rdp.json")));
                    let controller = cx.new(|cx| HostsController::new(args, window, cx));
                    controller.update(cx, |owner, cx| {
                        owner.open_profile_editor(0, vec![], window, cx)
                    });
                    Harness { controller }
                })
            },
        );
        let controller = cx.update(|cx| harness.read(cx).controller.clone());
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let item = |key: &'static str, index: usize| {
                ElementId::from((ElementId::from(key), format!("item-{index}")))
            };
            for id in [
                "host-editor-route",
                "host-editor-rdp-display",
                "host-editor-rdp-devices",
                "host-editor-rdp-keyboard",
            ] {
                assert!(window.find(id).visible());
            }
            assert!(window.try_find("rdp.desktop.clipboard").is_none());
            assert!(window.try_find(item("rdp.desktop.scaling", 1)).is_none());
            window.click("host-editor-route", cx);
            window.render_frame(cx);
            assert!(window.find(item("host-editor-rdp-open", 0)).visible());
            window.click("host-editor-rdp-display", cx);
            window.render_frame(cx);
            assert!(window.try_find(item("host-editor-rdp-open", 0)).is_none());
            window.click(item("rdp.desktop.scaling", 1), cx);
            window.click("host-editor-rdp-devices", cx);
            window.render_frame(cx);
            assert!(window.try_find(item("rdp.desktop.scaling", 1)).is_none());
            window.click("rdp.desktop.clipboard", cx);
            window.click("rdp.desktop.microphone", cx);
            window.click(item("rdp.desktop.audio", 2), cx);
            window.click("host-editor-rdp-keyboard", cx);
            window.render_frame(cx);
            assert!(window.try_find("rdp.desktop.microphone").is_none());
            window.click(item("rdp.desktop.shortcuts", 0), cx);
            window.click("host-editor-rdp-keyboard", cx);
            window.render_frame(cx);
            assert!(window.try_find(item("rdp.desktop.shortcuts", 0)).is_none());
            window.click("host-editor-save", cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(catalog.commits.get(), 1);
        let saved = catalog.profiles()[0].rdp.as_ref().unwrap().desktop.unwrap();
        assert!(saved.microphone && !saved.clipboard && !saved.camera);
        assert_eq!(saved.display, RdpDisplayMode::Actual);
        assert_eq!(saved.audio, RdpAudio::Remote);
        assert_eq!(saved.shortcuts, RdpShortcuts::Local);
        cx.update_window(handle, |_, window, cx| {
            controller.update(cx, |owner, cx| {
                owner.open_profile_editor(0, vec![], window, cx);
                assert_eq!(owner.host_editor_forms().rdp_route.desktop, Some(saved));
            });
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rdp_editor_never_carries_over_ssh_secrets_or_validates_hidden_fields(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let mut ssh = SessionProfile::blank("alpha", 1);
        ssh.host = "example.test".into();
        ssh.username = "user".into();
        ssh.has_stored_password = true;
        ssh.has_stored_passphrase = true;
        ssh.proxy_jump_profile_ids = vec!["missing".into()];
        ssh.agent_forwarding = true;
        ssh.group = "Lab".into();
        ssh.tags = vec!["dev".into()];
        let catalog = Rc::new(CatalogFixture::default());
        catalog.profiles.replace(vec![ssh]);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut args = test_args(&catalog, catalog.profiles());
            args.secrets = SecretStore::new_locked_vault();
            let controller = cx.new(|cx| HostsController::new(args, window, cx));
            Harness { controller }
        });
        let controller = view.read_with(cx, |view, _| view.controller.clone());
        cx.update(|window, cx| {
            controller.update(cx, |owner, cx| {
                owner.open_profile_editor(0, vec![], window, cx);
                let forms = owner.host_editor_forms();
                let revision = owner.editor_revision.get();
                assert!(owner.password_source(cx).is_some());
                owner.reveal_host_password_input(window, cx);
                set_input_value(&forms.password_input, "ssh-draft", window, cx);
                set_input_value(&forms.passphrase_input, "key-draft", window, cx);
                owner.set_host_password_visibility(true, false, window, cx);
                owner.set_host_editor_profile_kind(ProfileKind::Rdp, window, cx);
                owner.continue_reveal_password_after_unlock(revision, window, cx);
                assert!(!owner.host_password_visible());
                assert!(forms.password_input.read(cx).value().is_empty());
                assert!(forms.passphrase_input.read(cx).value().is_empty());
                assert!(
                    owner.password_source(cx).is_none(),
                    "must not read the locked SSH slot"
                );
                set_input_value(&forms.rdp_domain_input, " LAB ", window, cx);
                let draft = owner.read_profile_save_draft(cx).unwrap();
                assert!(draft.is_rdp());
                assert_eq!(draft.port, 3389);
                assert_eq!(draft.group, "Lab");
                assert_eq!(draft.tags, ["dev"]);
                assert_eq!(draft.rdp_username(), r"LAB\user");
                assert_eq!(
                    draft.rdp,
                    Some(RdpProfile {
                        domain: "LAB".into(),
                        ..Default::default()
                    })
                );
                assert!(!draft.has_stored_password && !draft.has_stored_passphrase);
                assert!(!draft.agent_forwarding && draft.proxy_jump_profile_ids.is_empty());
                set_input_value(&forms.port_input, "0", window, cx);
                assert!(owner.read_profile_save_draft(cx).is_err());
                set_input_value(&forms.port_input, "3391", window, cx);
                set_input_value(&forms.password_input, "rdp-draft", window, cx);
                owner.request_profile_save(true, window, cx);
                assert!(owner.pending_save.borrow().is_some());
                owner.set_host_editor_profile_kind(ProfileKind::Local, window, cx);
                owner.set_host_editor_profile_kind(ProfileKind::Ssh, window, cx);
                assert!(owner.pending_save.borrow().is_none());
                assert!(forms.password_input.read(cx).value().is_empty());
                assert_eq!(forms.port_input.read(cx).value(), "3391");
            });
        });
    }

    #[test]
    fn editing_rdp_preserves_the_latest_transport_and_rejects_a_concurrent_protocol_change() {
        use miaominal_core::profile::{RdpConnectionMode, RdpOpenMode};
        let service = ProfileService::new(None, SecretStore::new_locked_vault());
        let mut draft = SessionProfile::blank_rdp("alpha", 1);
        draft.rdp.as_mut().unwrap().domain = "LAB".into();
        draft.rdp.as_mut().unwrap().open_mode = RdpOpenMode::Embedded;
        let mut submission = HostSaveSubmission {
            editor_revision: 0,
            original_rdp_route: Some(RdpProfile::default()),
            original_vnc: None,
            favorite_override: None,
            profile: draft,
            original_kind: Some(ProfileKind::Rdp),
        };
        let mut latest = SessionProfile::blank_rdp("alpha", 1);
        latest.has_stored_password = true;
        latest.rdp = Some(RdpProfile {
            connection_mode: RdpConnectionMode::SshTunnel,
            ssh_profile_id: Some("jump".into()),
            open_mode: RdpOpenMode::Embedded,
            ..Default::default()
        });
        assert!(rebase_host_submission(&service, &[latest.clone()], submission.clone()).is_err());
        submission.original_rdp_route = latest.rdp.clone();
        submission.profile.rdp = latest.rdp.clone();
        submission.profile.rdp.as_mut().unwrap().domain = "LAB".into();
        let (saved, _) =
            rebase_host_submission(&service, &[latest.clone()], submission.clone()).unwrap();
        latest.rdp.as_mut().unwrap().domain = "LAB".into();
        assert_eq!(saved.rdp, latest.rdp);
        assert!(saved.has_stored_password);
        let changed = SessionProfile::blank("alpha", 1);
        assert!(rebase_host_submission(&service, &[changed], submission).is_err());
    }

    #[test]
    fn editor_submission_rebases_stable_identity_and_preserves_other_profile_owners() {
        let service = ProfileService::new(
            None,
            SecretStore::with_credentials(CredentialStore::with_backend(
                "host-tests",
                EmptyCredentials,
            )),
        );
        let original = SessionProfile::blank("alpha", 1);
        let mut submitted = original.clone();
        submitted.name = "Edited".into();
        let mut latest = original;
        latest.is_favorite = true;
        latest.edit_shortcut = true;
        latest.last_connected_at = Some(99);
        latest.remote_path_favorites = vec!["/newer".into()];
        latest.has_stored_password = true;
        latest.has_stored_passphrase = true;
        latest.port_forwarding_rules = vec![PortForwardRule {
            icon: None,
            is_favorite: false,
            id: "newer".into(),
            label: "Newer rule".into(),
            kind: PortForwardKind::Local,
            listen_host: "127.0.0.1".into(),
            listen_port: 8000,
            target_host: "db".into(),
            target_port: 5432,
            enabled: true,
        }];
        let profiles = vec![SessionProfile::blank("beta", 2), latest.clone()];
        let (rebased, index) = rebase_host_submission(
            &service,
            &profiles,
            HostSaveSubmission {
                editor_revision: 0,
                original_rdp_route: None,
                original_vnc: None,
                favorite_override: None,
                profile: submitted.clone(),
                original_kind: Some(ProfileKind::Ssh),
            },
        )
        .unwrap();
        assert_eq!(index, Some(1));
        assert_eq!(rebased.name, "Edited");
        assert_eq!(rebased.port_forwarding_rules, latest.port_forwarding_rules);
        assert!(rebased.edit_shortcut);
        assert_eq!(rebased.remote_path_favorites, latest.remote_path_favorites);
        assert_eq!(rebased.last_connected_at, Some(99));
        assert!(
            rebased.is_favorite && rebased.has_stored_password && rebased.has_stored_passphrase
        );
        assert!(
            rebase_host_submission(
                &service,
                &profiles[..1],
                HostSaveSubmission {
                    editor_revision: 0,
                    original_rdp_route: None,
                    original_vnc: None,
                    favorite_override: None,
                    profile: submitted,
                    original_kind: Some(ProfileKind::Ssh)
                }
            )
            .is_err()
        );
    }

    #[gpui_kit::test]
    fn unlock_continuation_commits_captured_draft_and_rejects_deleted_identity(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let mut profile = SessionProfile::blank("alpha", 1);
        profile.host = "example.test".into();
        profile.username = "user".into();
        profile.auth_method = Some(AuthMethod::KeyboardInteractive);
        let catalog = Rc::new(CatalogFixture {
            profiles: RefCell::new(vec![profile.clone()]),
            ..Default::default()
        });
        let source = catalog.clone();
        let store_path = std::env::temp_dir().join(format!(
            "miaominal-host-unlock-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (view, cx) = cx.add_window_view(|window, cx| {
            let controller = cx.new(|cx| {
                let mut args = test_args(&source, vec![profile]);
                args.session_store = Some(SessionStore::with_path(store_path.clone()));
                HostsController::new(args, window, cx)
            });
            Harness { controller }
        });
        let controller = view.read_with(cx, |view, _| view.controller.clone());
        cx.update(|window, cx| {
            controller.update(cx, |controller, cx| {
                controller.open_profile_editor(0, vec![], window, cx);
                let forms = controller.host_editor_forms();
                set_input_value(&forms.name_input, "Submitted before unlock", window, cx);
                controller.request_profile_save(true, window, cx);
                set_input_value(&forms.name_input, "Later form change", window, cx);
                let mut latest = source.profiles()[0].clone();
                latest.is_favorite = true;
                latest.remote_path_favorites = vec!["/updated-during-unlock".into()];
                let reordered = vec![SessionProfile::blank("beta", 2), latest];
                source.profiles.replace(reordered.clone());
                controller.replace_profiles_from_application(reordered);
                controller.continue_save_profile_after_unlock(window, cx);
                assert!(!controller.editor_state().host_editor_open);
                assert_eq!(controller.selected_profile(), Some(1));
                assert_eq!(source.profiles()[1].name, "Submitted before unlock");
                assert!(source.profiles()[1].is_favorite);
                assert_eq!(
                    source.profiles()[1].remote_path_favorites,
                    vec!["/updated-during-unlock"]
                );
                controller.open_profile_editor(1, vec![], window, cx);
                set_input_value(&forms.name_input, "Deleted while unlocking", window, cx);
                controller.request_profile_save(true, window, cx);
                source.profiles.replace(vec![source.profiles()[0].clone()]);
                controller.continue_save_profile_after_unlock(window, cx);
                assert!(controller.editor_state().host_editor_open);
                assert_eq!(forms.name_input.read(cx).value(), "Deleted while unlocking");
                assert!(source.profile("alpha").is_none());
            });
        });
        assert_eq!(catalog.commits.get(), 1);
        std::fs::remove_file(store_path).unwrap();
    }

    #[gpui_kit::test]
    fn replacing_or_closing_host_editor_cancels_deferred_and_stale_saves(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let mut alpha = SessionProfile::blank("alpha", 1);
        alpha.host = "alpha.example".into();
        alpha.username = "alice".into();
        alpha.auth_method = Some(AuthMethod::KeyboardInteractive);
        let mut beta = SessionProfile::blank("beta", 2);
        beta.host = "beta.example".into();
        beta.username = "bob".into();
        beta.auth_method = Some(AuthMethod::KeyboardInteractive);
        let original = vec![alpha.clone(), beta];
        let catalog = Rc::new(CatalogFixture::default());
        catalog.profiles.replace(original.clone());
        let path = std::env::temp_dir().join(format!(
            "miaominal-host-editor-replacement-{}.json",
            uuid::Uuid::new_v4()
        ));
        let (window_handle, view) =
            crate::ui::windowing::open_test_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let controller = cx.new(|cx| {
                        let mut args = test_args(&catalog, original.clone());
                        args.session_store = Some(SessionStore::with_path(path.clone()));
                        HostsController::new(args, window, cx)
                    });
                    Harness { controller }
                })
            });
        let controller = cx.update(|cx| view.read(cx).controller.clone());
        cx.update_window(window_handle, |_, window, cx| {
            controller.update(cx, |controller, cx| {
                controller.open_profile_editor(0, vec![], window, cx);
                controller.request_profile_save(true, window, cx);
                let stale = controller
                    .pending_save
                    .borrow()
                    .clone()
                    .expect("deferred alpha save");
                controller.open_profile_editor(1, vec![], window, cx);
                assert!(controller.pending_save.borrow().is_none());
                controller.commit_profile_submission(stale, vec![], window, cx);
                controller.continue_save_profile_after_unlock(window, cx);
                assert!(controller.editor_state().host_editor_open);
                assert_eq!(
                    controller.current_host_editor_profile_id().as_deref(),
                    Some("beta")
                );
                controller.request_profile_save(true, window, cx);
                let stale = controller
                    .pending_save
                    .borrow()
                    .clone()
                    .expect("deferred beta save");
                controller.close_host_editor(cx);
                assert!(controller.pending_save.borrow().is_none());
                controller.commit_profile_submission(stale, vec![], window, cx);
                controller.continue_save_profile_after_unlock(window, cx);
                assert!(!controller.editor_state().host_editor_open);
            });
        })
        .unwrap();
        assert_eq!(catalog.commits.get(), 0);
        assert_eq!(catalog.profiles(), original);
        assert!(!path.exists());
    }

    #[test]
    fn new_submission_allocates_an_id_against_the_latest_catalog() {
        let service = ProfileService::new(
            None,
            SecretStore::with_credentials(CredentialStore::with_backend(
                "host-tests",
                EmptyCredentials,
            )),
        );
        let draft = SessionProfile::blank("profile-1", 1);
        let profiles = vec![draft.clone(), SessionProfile::blank("profile-2", 2)];
        let (submitted, index) = rebase_host_submission(
            &service,
            &profiles,
            HostSaveSubmission {
                editor_revision: 0,
                original_rdp_route: None,
                original_vnc: None,
                favorite_override: None,
                profile: draft,
                original_kind: None,
            },
        )
        .unwrap();
        assert!(index.is_none());
        assert!(profiles.iter().all(|existing| existing.id != submitted.id));
    }

    #[test]
    fn profile_actions_resolve_stable_id_after_display_reordering() {
        let profiles = vec![
            SessionProfile::blank("alpha", 1),
            SessionProfile::blank("beta", 2),
        ];
        assert_eq!(resolve_profile_index(&profiles, "beta"), Some(1));
        let reordered = vec![profiles[1].clone(), profiles[0].clone()];
        assert_eq!(resolve_profile_index(&reordered, "beta"), Some(0));
        assert_eq!(resolve_profile_index(&reordered, "missing"), None);
    }

    #[gpui_kit::test]
    fn ssh_profile_context_menu_exposes_add_port_forwarding_shortcut(cx: &mut TestAppContext) {
        use gpui_kit::MouseButton;
        use gpui_kit::component::{Root, menu::ContextMenuExt as _};
        use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestSupportExt as _};

        cx.update(gpui_kit::init);
        let mut ssh = SessionProfile::blank("ssh-host", 0);
        ssh.name = "Prod SSH".into();
        ssh.host = "prod.example".into();
        ssh.username = "ops".into();
        ssh.group = "Infra".into();

        let mut telnet = SessionProfile::blank("telnet-host", 1);
        telnet.kind = ProfileKind::Telnet;
        telnet.name = "Core Switch".into();
        telnet.host = "switch.lan".into();

        let mut local = SessionProfile::blank_local("local-shell", 2);
        local.name = "zsh".into();

        let rdp = SessionProfile::blank_rdp("rdp-host", 3);
        let catalog = Rc::new(CatalogFixture::default());
        catalog.profiles.replace(vec![ssh, telnet, local, rdp]);
        let emitted = Rc::new(RefCell::new(Vec::<TabOpenRequest>::new()));
        let captured_controller = Rc::new(RefCell::new(None));
        let recorded_commands = emitted.clone();
        let output_controller = captured_controller.clone();
        let search_triggered = Rc::new(RefCell::new(Vec::<String>::new()));
        let search_triggered_for_view = search_triggered.clone();

        let card_actions = Rc::new(RefCell::new(Vec::<String>::new()));
        let card_actions_for_view = card_actions.clone();
        struct HostMenuPageHarness {
            controller: Entity<HostsController>,
            card_actions: Rc<RefCell<Vec<String>>>,
            search_triggered: Rc<RefCell<Vec<String>>>,
            _subscription: Subscription,
        }

        impl Render for HostMenuPageHarness {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let forwarding_controller = self.controller.clone();
                let search_controller = self.controller.clone();
                let record = |action: &'static str| {
                    let actions = self.card_actions.clone();
                    move |id: String, _: &mut Window, _: &mut App| {
                        actions.borrow_mut().push(format!("{action}:{id}"));
                    }
                };
                let search_triggered = self.search_triggered.clone();
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("search-ssh-menu-probe")
                            .test_support()
                            .h(px(24.0))
                            .w(px(120.0))
                            .context_menu(move |menu, _, cx| {
                                let search_triggered = search_triggered.clone();
                                search_controller.read(cx).build_search_context_menu(
                                    search_controller.clone(),
                                    menu,
                                    "ssh-host",
                                    |_, _, _| {},
                                    |_, _, _| {},
                                    |_, _, _| {},
                                    move |id, _, _| search_triggered.borrow_mut().push(id),
                                )
                            }),
                    )
                    .child(div().flex_1().min_h_0().child(
                        self.controller.read(cx).render_hosts_page(
                            self.controller.clone(),
                            record("connect"),
                            record("edit"),
                            record("sftp"),
                            move |id, _, cx| {
                                forwarding_controller.update(cx, |controller, cx| {
                                    if let Some(index) = controller.profile_index(&id) {
                                        controller
                                            .request_port_forwarding_at_profile_index(index, cx);
                                    }
                                });
                            },
                            crate::ui::components::CatalogLayout::new(
                                window.viewport_size().width.as_f32() - 48.0,
                                0.0,
                                0.0,
                            ),
                            24.0,
                            crate::ui::components::animation::WorkspaceEntrance::COMPLETE,
                        ),
                    ))
            }
        }

        let store_dir = tempfile::tempdir().unwrap();
        let (handle, _) = crate::ui::windowing::open_test_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(1000.0), px(760.0)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                let profiles = catalog.profiles();
                let mut args = test_args(&catalog, profiles);
                args.session_store = Some(SessionStore::with_path(
                    store_dir.path().join("sessions.json"),
                ));
                let controller = cx.new(|cx| HostsController::new(args, window, cx));
                output_controller.replace(Some(controller.clone()));
                let subscription = cx.subscribe(&controller, move |_, command: &AppCommand, _| {
                    if let AppCommand::OpenTab(request) = command {
                        recorded_commands.borrow_mut().push(request.clone());
                    }
                });
                let view = cx.new(|_| HostMenuPageHarness {
                    controller,
                    search_triggered: search_triggered_for_view,
                    card_actions: card_actions_for_view,
                    _subscription: subscription,
                });
                cx.new(|cx| Root::new(view, window, cx))
            },
        );

        let add_forwarding_label = i18n::string("hosts.menu.add_port_forwarding");

        // Shortcuts, group filtering and starring are independent of the connection target.
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let open_local = i18n::string_args("hosts.home.open_local", &[("name", "zsh")]);
            assert_eq!(
                window.find_by_label(&open_local).bounds(),
                window.find("quick-host-local-shell:connect").bounds()
            );
            window.click("quick-host-local-shell:connect", cx);
            window.click("library-host-ssh-host:sftp", cx);
            assert!(window.try_find("library-host-ssh-host:edit").is_none());
            assert!(window.try_find("library-host-telnet-host:sftp").is_none());
            window.click("library-host-telnet-host:edit", cx);
            assert!(window.try_find("library-host-rdp-host:sftp").is_none());
            window.click("library-host-rdp-host:connect", cx);
            window.hover("library-host-ssh-host:connect", cx);
            assert!(window.try_find("library-host-ssh-host:favorite").is_none());
            let group = "library-host-ssh-host:group-label";
            assert!(window.find(group).visible());
            window.click("library-host-ssh-host:group", cx);
            window.render_frame(cx);
            assert!(window.try_find(group).is_none());
            assert!(window.try_find("library-host-telnet-host:edit").is_none());
            window.click("library-host-ssh-host:group", cx);
            window.render_frame(cx);
            assert!(window.find(group).visible());
            assert!(window.find("library-host-telnet-host:edit").visible());
        })
        .unwrap();
        for label in ["hosts.menu.add_to_favorites", "hosts.menu.pin_edit"] {
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.click("library-host-ssh-host:more", cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                let target = window.find_by_label(&i18n::string(label)).bounds().center();
                window.pointer_move(target, None, cx);
                window.pointer_down(target, MouseButton::Left, cx);
                window.pointer_up(target, MouseButton::Left, cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(catalog.profiles()[0].is_favorite);
            assert!(window.try_find("library-host-ssh-host:favorite").is_none());
            assert!(catalog.profiles()[0].edit_shortcut);
            assert!(window.try_find("library-host-ssh-host:sftp").is_none());
            window.click("library-host-ssh-host:edit", cx);
        })
        .unwrap();
        assert_eq!(
            card_actions.borrow().as_slice(),
            &[
                "connect:local-shell",
                "sftp:ssh-host",
                "edit:telnet-host",
                "connect:rdp-host",
                "edit:ssh-host"
            ]
        );

        // 1. Right-click on the SSH card shows "Add port forwarding" and triggers the command.
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.right_click("library-host-ssh-host:connect", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("popup-menu").is_some());
            assert!(
                window
                    .try_find_by_label(&i18n::string("rdp.open_menu"))
                    .is_some()
            );
            assert!(
                window.try_find_by_label(&add_forwarding_label).is_some(),
                "SSH profile right-click menu must offer Add port forwarding"
            );
            let target = window
                .find_by_label(&add_forwarding_label)
                .bounds()
                .center();
            window.pointer_move(target, None, cx);
            window.pointer_down(target, MouseButton::Left, cx);
            window.pointer_up(target, MouseButton::Left, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(emitted.borrow().len(), 1);
        assert!(matches!(
            &emitted.borrow()[0],
            TabOpenRequest::NewPortForwardRule { profile_id } if profile_id == "ssh-host"
        ));

        // 2. The card's More (...) dropdown also exposes it for SSH profiles.
        cx.update_window(handle, |_, window, cx| {
            window.click("library-host-ssh-host:more", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(
                window.try_find_by_label(&add_forwarding_label).is_some(),
                "SSH profile more dropdown must offer Add port forwarding"
            );
            let target = window
                .find_by_label(&add_forwarding_label)
                .bounds()
                .center();
            window.pointer_move(target, None, cx);
            window.render_frame(cx);
            let center = window
                .find("library-host-ssh-host:more")
                .bounds()
                .center()
                .scale(window.scale_factor());
            let highlight = gpui_kit::Background::from(
                crate::ui::components::shell_tokens::ShellColors::current().primary,
            );
            assert!(
                window
                    .painted_quads()
                    .iter()
                    .any(|quad| quad.bounds.contains(&center) && quad.background == highlight),
                "the trigger must stay highlighted when the pointer moves into the menu"
            );
            window.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();

        // 3. Only SSH hosts offer the secondary Remote desktop… launcher.
        for non_ssh_button in [
            "library-host-telnet-host:connect",
            "library-host-rdp-host:connect",
            "quick-host-local-shell:connect",
        ] {
            cx.update_window(handle, |_, window, cx| {
                window.right_click(non_ssh_button, cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                assert!(window.try_find("popup-menu").is_some());
                assert!(
                    window
                        .try_find_by_label(&i18n::string("rdp.open_menu"))
                        .is_none()
                );
                if non_ssh_button == "library-host-rdp-host:connect" {
                    assert!(
                        window
                            .try_find_by_label(&i18n::string("rdp.launch_title"))
                            .is_some()
                    );
                }
                assert!(
                    window.try_find_by_label(&add_forwarding_label).is_none(),
                    "{non_ssh_button} must not expose Add port forwarding"
                );
                window.press("escape", cx);
            })
            .unwrap();
            cx.run_until_parked();
        }

        // Calling request_port_forwarding_at_profile_index on non-SSH profiles is a no-op.
        let controller = captured_controller.borrow().as_ref().unwrap().clone();
        cx.update(|cx| {
            controller.update(cx, |controller, cx| {
                controller.request_port_forwarding_at_profile_index(1, cx);
                controller.request_port_forwarding_at_profile_index(2, cx);
                controller.request_port_forwarding_at_profile_index(3, cx);
                controller.request_sftp_at_profile_index(3, cx);
            });
        });
        assert_eq!(emitted.borrow().len(), 1);

        // 4. Search context menu reuses the SSH-only shortcut and triggers its callback.
        cx.update_window(handle, |_, window, cx| {
            window.right_click("search-ssh-menu-probe", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find_by_label(&add_forwarding_label).is_some());
            let target = window
                .find_by_label(&add_forwarding_label)
                .bounds()
                .center();
            window.pointer_move(target, None, cx);
            window.pointer_down(target, MouseButton::Left, cx);
            window.pointer_up(target, MouseButton::Left, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(*search_triggered.borrow(), vec!["ssh-host".to_string()]);
    }
}
