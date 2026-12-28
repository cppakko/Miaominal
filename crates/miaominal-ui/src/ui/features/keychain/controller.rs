use super::*;
#[path = "commands.rs"]
mod commands;
#[path = "dialogs.rs"]
mod dialogs;
#[cfg(test)]
#[path = "lifecycle_tests.rs"]
mod lifecycle_tests;
#[path = "overlays.rs"]
mod overlays;
use crate::ui::contracts::overlay::OverlayRevisionState;
use overlays::KeychainOverlay;

use super::{AppCommand, KeychainDeferredCommand};
use crate::ui::i18n;
use gpui_kit::EventEmitter;
use miaominal_core::keychain::{ManagedKeyRecord, ManagedKeySource};
use miaominal_secrets::SecretStore;
use miaominal_ssh::AgentIdentitySummary;
use miaominal_storage::keychain_store::ManagedKeyStore;
use miaominal_storage::known_hosts_store::KnownHostsStore;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum KeychainPageView {
    ManagedKeys,
    AgentIdentities,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum KeychainEditorMode {
    Import,
    Deploy,
    ManagedDetails,
    AgentDetails,
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct PendingManagedKeyDeleteState {
    pub(in crate::ui) key_id: String,
    pub(in crate::ui) key_name: String,
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct PendingManagedKeyRenameState {
    pub(in crate::ui) key_id: String,
    pub(in crate::ui) current_name: String,
}

#[derive(Clone)]
pub(in crate::ui) struct KeychainForms {
    pub(in crate::ui) name_input: Entity<InputState>,
    pub(in crate::ui) rename_name_input: Entity<InputState>,
    pub(in crate::ui) import_path_input: Entity<InputState>,
    pub(in crate::ui) import_private_key_input: Entity<EditorState>,
    pub(in crate::ui) import_public_key_input: Entity<EditorState>,
    pub(in crate::ui) import_passphrase_input: Entity<InputState>,
    pub(in crate::ui) deploy_profile_select: Entity<SelectState<SearchableVec<ProfileSelectItem>>>,
    pub(in crate::ui) deploy_location_input: Entity<InputState>,
    pub(in crate::ui) deploy_filename_input: Entity<InputState>,
    pub(in crate::ui) deploy_command_input: Entity<EditorState>,
}

pub(in crate::ui) struct KeychainControllerArgs {
    pub managed_keys: Vec<ManagedKeyRecord>,
    pub runtime: TokioHandle,
    pub keychain_store: Option<ManagedKeyStore>,
    pub secrets: SecretStore,
    pub known_hosts: KnownHostsStore,
    pub local_vault_status: LocalVaultStatus,
    pub managed_key_query: ManagedKeyQueryPort,
    pub managed_key_commit: ManagedKeyCommitPort,
}

pub(in crate::ui) struct KeychainController {
    pub(super) forms: KeychainForms,
    pub(super) managed_keys: Vec<ManagedKeyRecord>,
    pub(super) agent_identities: Vec<AgentIdentitySummary>,
    pub(super) catalog: CatalogQueryPort,
    pub(super) runtime: TokioHandle,
    pub(super) keychain_store: Option<ManagedKeyStore>,
    pub(super) secrets: SecretStore,
    pub(super) known_hosts: KnownHostsStore,
    pub(super) local_vault_status: LocalVaultStatus,
    pub(super) view_mode: crate::ui::contracts::navigation::ProfileViewMode,
    pub(super) page_view: KeychainPageView,
    pub(super) editor_mode: KeychainEditorMode,
    pub(super) editor_open: bool,
    pub(super) editor_error: Option<String>,
    initial_deploy_profile: Option<String>,
    pub(super) generation_in_progress: bool,
    pub(super) import_passphrase_visible: bool,
    pub(super) deploy_in_progress: bool,
    pub(super) editor_draft_source: Option<ManagedKeySource>,
    pub(super) editor_item_id: Option<String>,
    pub(super) pending_managed_key_delete: Option<PendingManagedKeyDeleteState>,
    pub(super) pending_managed_key_rename: Option<PendingManagedKeyRenameState>,
    pub(super) status_message: String,
    editor_revision: u64,
    import_picker_revision: u64,
    import_picker_task: Option<gpui_kit::Task<()>>,
    managed_key_query: ManagedKeyQueryPort,
    managed_key_commit: ManagedKeyCommitPort,
    pub(super) generation_task: Option<gpui_kit::Task<()>>,
    pub(super) import_task: Option<gpui_kit::Task<()>>,
    pub(super) deploy_task: Option<gpui_kit::Task<()>>,
    overlay_revisions: OverlayRevisionState,
}

impl KeychainController {
    fn build_forms(
        catalog: &CatalogQueryPort,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> KeychainForms {
        let name_input = new_input_state(
            i18n::string("placeholders.keychain.managed_key_name"),
            "",
            false,
            window,
            cx,
        );
        let rename_name_input = new_input_state(
            i18n::string("dialogs.managed_key_rename.name_label"),
            "",
            false,
            window,
            cx,
        );
        let import_path_input = new_input_state(
            i18n::string("placeholders.keychain.import_private_key_path"),
            "",
            false,
            window,
            cx,
        );
        let import_private_key_input = cx.new(|cx| {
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
        });
        set_code_editor_input_placeholder(
            &import_private_key_input,
            i18n::string("placeholders.keychain.import_private_key_body"),
            false,
            window,
            cx,
        );
        let import_public_key_input = cx.new(|cx| {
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
        });
        set_code_editor_input_placeholder(
            &import_public_key_input,
            i18n::string("placeholders.keychain.import_public_key_body"),
            false,
            window,
            cx,
        );
        let import_passphrase_input = new_input_state(
            i18n::string("placeholders.keychain.import_passphrase_optional"),
            "",
            true,
            window,
            cx,
        );
        let deploy_profile_select = cx.new(|cx| {
            SelectState::new(
                Self::keychain_deploy_profile_options(&catalog.profiles()),
                None,
                window,
                cx,
            )
            .searchable(true)
        });
        let deploy_location_input = new_input_state(
            i18n::string("placeholders.keychain.deploy_location"),
            KEYCHAIN_DEPLOY_DEFAULT_LOCATION,
            false,
            window,
            cx,
        );
        let deploy_filename_input = new_input_state(
            i18n::string("placeholders.keychain.deploy_filename"),
            KEYCHAIN_DEPLOY_DEFAULT_FILENAME,
            false,
            window,
            cx,
        );
        let deploy_command_input = cx.new(|cx| {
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
                .default_value(KEYCHAIN_DEPLOY_DEFAULT_COMMAND)
        });
        set_code_editor_input_placeholder(
            &deploy_command_input,
            i18n::string("placeholders.keychain.deploy_command"),
            false,
            window,
            cx,
        );

        KeychainForms {
            name_input,
            rename_name_input,
            import_path_input,
            import_private_key_input,
            import_public_key_input,
            import_passphrase_input,
            deploy_profile_select,
            deploy_location_input,
            deploy_filename_input,
            deploy_command_input,
        }
    }

    pub(in crate::ui) fn refresh_localized_placeholders(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (input, key) in [
            (
                &self.forms.name_input,
                "placeholders.keychain.managed_key_name",
            ),
            (
                &self.forms.rename_name_input,
                "dialogs.managed_key_rename.name_label",
            ),
            (
                &self.forms.import_path_input,
                "placeholders.keychain.import_private_key_path",
            ),
            (
                &self.forms.import_passphrase_input,
                "placeholders.keychain.import_passphrase_optional",
            ),
            (
                &self.forms.deploy_location_input,
                "placeholders.keychain.deploy_location",
            ),
            (
                &self.forms.deploy_filename_input,
                "placeholders.keychain.deploy_filename",
            ),
        ] {
            set_input_placeholder(input, i18n::string(key), window, cx);
        }
        set_code_editor_input_placeholder(
            &self.forms.import_private_key_input,
            i18n::string("placeholders.keychain.import_private_key_body"),
            false,
            window,
            cx,
        );
        set_code_editor_input_placeholder(
            &self.forms.import_public_key_input,
            i18n::string("placeholders.keychain.import_public_key_body"),
            false,
            window,
            cx,
        );
        set_code_editor_input_placeholder(
            &self.forms.deploy_command_input,
            i18n::string("placeholders.keychain.deploy_command"),
            false,
            window,
            cx,
        );
    }

    pub(in crate::ui) fn new(
        args: KeychainControllerArgs,
        catalog: CatalogQueryPort,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let forms = Self::build_forms(&catalog, window, cx);
        use gpui_kit::component::input::InputEvent;
        for field in [
            &forms.name_input,
            &forms.import_path_input,
            &forms.import_passphrase_input,
            &forms.deploy_location_input,
            &forms.deploy_filename_input,
        ] {
            cx.subscribe(field, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && this.editor_error.take().is_some() {
                    cx.notify()
                }
            })
            .detach();
        }
        for field in [
            &forms.import_private_key_input,
            &forms.import_public_key_input,
            &forms.deploy_command_input,
        ] {
            cx.subscribe(field, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && this.editor_error.take().is_some() {
                    cx.notify()
                }
            })
            .detach();
        }
        cx.subscribe(
            &forms.deploy_profile_select,
            |this,
             _,
             _: &gpui_kit::component::select::SelectEvent<SearchableVec<ProfileSelectItem>>,
             cx| {
                if this.editor_error.take().is_some() {
                    cx.notify()
                }
            },
        )
        .detach();
        Self {
            forms,
            managed_keys: args.managed_keys,
            agent_identities: Vec::new(),
            catalog,
            runtime: args.runtime,
            keychain_store: args.keychain_store,
            secrets: args.secrets,
            known_hosts: args.known_hosts,
            local_vault_status: args.local_vault_status,
            view_mode: crate::ui::contracts::navigation::ProfileViewMode::Grid,
            page_view: KeychainPageView::ManagedKeys,
            editor_mode: KeychainEditorMode::Import,
            editor_open: false,
            editor_error: None,
            initial_deploy_profile: None,
            generation_in_progress: false,
            import_passphrase_visible: false,
            deploy_in_progress: false,
            editor_draft_source: None,
            editor_item_id: None,
            pending_managed_key_delete: None,
            pending_managed_key_rename: None,
            status_message: String::new(),
            editor_revision: 0,
            import_picker_revision: 0,
            import_picker_task: None,
            managed_key_query: args.managed_key_query,
            managed_key_commit: args.managed_key_commit,
            generation_task: None,
            import_task: None,
            deploy_task: None,
            overlay_revisions: OverlayRevisionState::default(),
        }
    }

    pub(in crate::ui) fn status_message(&self) -> &str {
        &self.status_message
    }

    pub(in crate::ui) fn managed_keys(&self) -> &[ManagedKeyRecord] {
        &self.managed_keys
    }

    pub(in crate::ui) fn managed_key_ids(&self) -> Vec<String> {
        self.managed_keys.iter().map(|key| key.id.clone()).collect()
    }

    pub(in crate::ui) fn editor_open(&self) -> bool {
        self.editor_open
    }

    pub(in crate::ui) fn import_passphrase_visible(&self) -> bool {
        self.import_passphrase_visible
    }

    pub(in crate::ui) fn toggle_import_passphrase_visibility(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.import_passphrase_visible = !self.import_passphrase_visible;
        set_input_masked(
            &self.forms.import_passphrase_input,
            !self.import_passphrase_visible,
            false,
            window,
            cx,
        );
        cx.notify();
    }

    pub(in crate::ui) fn dismiss_editor(&mut self, cx: &mut Context<Self>) {
        if self.editor_open {
            self.editor_open = false;
            self.editor_mode = KeychainEditorMode::Import;
            self.editor_item_id = None;
            cx.emit(AppCommand::SidebarEditorStateChanged(None));
            cx.notify();
        }
    }

    pub(in crate::ui) fn take_pending_managed_key_delete(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<PendingManagedKeyDeleteState> {
        let pending = self.pending_managed_key_delete.take();
        if pending.is_some() {
            cx.notify();
        }
        pending
    }

    pub(in crate::ui) fn confirm_managed_key_delete(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.take_pending_managed_key_delete(cx) else {
            return;
        };
        cx.emit(AppCommand::OverlayDismissed(self.overlay_snapshot(
            KeychainOverlay::ManagedKeyDelete(pending.clone()),
            cx.entity(),
            cx,
        )));
        self.delete_managed_key(&pending.key_id, window, cx);
    }

    pub(in crate::ui) fn cancel_managed_key_delete(&mut self, cx: &mut Context<Self>) {
        if let Some(pending) = self.take_pending_managed_key_delete(cx) {
            cx.emit(AppCommand::OverlayDismissed(self.overlay_snapshot(
                KeychainOverlay::ManagedKeyDelete(pending),
                cx.entity(),
                cx,
            )));
        }
    }

    pub(in crate::ui) fn replace_managed_keys(
        &mut self,
        managed_keys: Vec<ManagedKeyRecord>,
        cx: &mut Context<Self>,
    ) {
        self.managed_keys = managed_keys;
        cx.notify();
    }

    pub(in crate::ui) fn update_credentials(
        &mut self,
        secrets: SecretStore,
        local_vault_status: LocalVaultStatus,
        cx: &mut Context<Self>,
    ) {
        self.secrets = secrets;
        self.local_vault_status = local_vault_status;
        cx.notify();
    }

    pub(in crate::ui) fn resume_deferred(
        &mut self,
        command: KeychainDeferredCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            KeychainDeferredCommand::ImportManagedKey(request) => {
                self.continue_import_managed_key_after_unlock(request, window, cx)
            }
            KeychainDeferredCommand::DeployManagedKey(request) => {
                self.continue_deploy_managed_key_after_unlock(*request, cx)
            }
        }
    }
}

impl EventEmitter<AppCommand> for KeychainController {}
