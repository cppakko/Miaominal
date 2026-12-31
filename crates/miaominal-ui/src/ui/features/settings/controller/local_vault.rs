use super::*;
use crate::ui::components::forms::set_input_masked;
use miaominal_secrets::{MAX_VAULT_PASSPHRASE_BYTES, ProtectedPassphrase};
use zeroize::Zeroizing;

fn local_vault_passphrase_too_long(passphrase: &str) -> bool {
    passphrase.len() > MAX_VAULT_PASSPHRASE_BYTES
}

pub(in crate::ui) struct LocalVaultUnlockResult {
    pub(in crate::ui) transition: LocalVaultTransition,
    pub(in crate::ui) sync_secret_inputs: LocalVaultSyncSecretInputs,
}

pub(in crate::ui) type LocalVaultEnableResult = LocalVaultUnlockResult;

pub(in crate::ui) struct LocalVaultChangePassphraseResult {
    pub(in crate::ui) outcome: LocalVaultPassphraseChangeOutcome,
    pub(in crate::ui) sync_secret_inputs: LocalVaultSyncSecretInputs,
}

pub(in crate::ui) enum LocalVaultOperationResult {
    Unlock(anyhow::Result<LocalVaultUnlockResult>),
    Enable(anyhow::Result<LocalVaultEnableResult>),
    Disable(anyhow::Result<LocalVaultTransition>),
    ChangePassphrase(anyhow::Result<LocalVaultChangePassphraseResult>),
}

#[derive(Clone, Copy)]
enum LocalVaultOperationKind {
    Unlock,
    Enable,
    Disable,
    ChangePassphrase,
}

impl LocalVaultOperationKind {
    fn failure(self, error: anyhow::Error) -> LocalVaultOperationResult {
        match self {
            Self::Unlock => LocalVaultOperationResult::Unlock(Err(error)),
            Self::Enable => LocalVaultOperationResult::Enable(Err(error)),
            Self::Disable => LocalVaultOperationResult::Disable(Err(error)),
            Self::ChangePassphrase => LocalVaultOperationResult::ChangePassphrase(Err(error)),
        }
    }
}

impl SettingsController {
    pub(in crate::ui) fn local_vault_operation_in_progress(&self) -> bool {
        self.local_vault_unlock_in_progress || self.local_vault_disable_in_progress
    }

    pub(in crate::ui) fn local_vault_status_label(&self) -> String {
        i18n::string(match self.local_vault_status {
            LocalVaultStatus::Disabled => "settings.sync.vault.state.disabled",
            LocalVaultStatus::Locked => "settings.sync.vault.state.locked",
            LocalVaultStatus::Unlocked => "settings.sync.vault.state.unlocked",
        })
    }

    pub(in crate::ui) fn local_vault_requires_passphrase(&self) -> bool {
        self.local_vault_status != LocalVaultStatus::Unlocked
    }

    pub(in crate::ui) fn local_vault_primary_action_label(&self) -> String {
        i18n::string(match self.local_vault_status {
            LocalVaultStatus::Disabled => "settings.sync.vault.actions.enable",
            LocalVaultStatus::Locked => "settings.sync.vault.actions.unlock",
            LocalVaultStatus::Unlocked => "settings.sync.vault.actions.lock",
        })
    }

    pub(in crate::ui) fn local_vault_can_disable(&self) -> bool {
        miaominal_paths::credential_policy().ok()
            != Some(miaominal_paths::CredentialPolicy::LocalVaultRequired)
            && self.local_vault_status == LocalVaultStatus::Unlocked
            && !self.local_vault_operation_in_progress()
    }

    pub(in crate::ui) fn local_vault_can_change_passphrase(&self) -> bool {
        self.local_vault_status == LocalVaultStatus::Unlocked
            && self.local_vault_session_passphrase.is_some()
            && !self.local_vault_operation_in_progress()
    }

    pub(in crate::ui) fn local_vault_disable_action_label(&self) -> String {
        i18n::string("settings.sync.vault.actions.disable")
    }

    pub(in crate::ui) fn local_vault_change_action_label(&self) -> String {
        i18n::string("settings.sync.vault.actions.change_passphrase")
    }

    pub(in crate::ui) fn local_vault_passphrase_popup_title(
        &self,
        mode: LocalVaultPassphrasePopupMode,
    ) -> String {
        match mode {
            LocalVaultPassphrasePopupMode::PrimaryAction => self.local_vault_primary_action_label(),
            LocalVaultPassphrasePopupMode::ChangePassphrase => {
                self.local_vault_change_action_label()
            }
        }
    }

    pub(in crate::ui) fn open_local_vault_passphrase_popup(
        &mut self,
        mode: LocalVaultPassphrasePopupMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.local_vault_operation_in_progress() {
            return false;
        }

        self.overlay_revisions.begin("local-vault-passphrase");

        self.renew_popup_forms("local-vault-passphrase", window, cx);
        self.local_vault_passphrase_popup = Some(mode);
        self.local_vault_unlock_in_progress = false;
        self.clear_local_vault_passphrase_input(window, cx);
        self.focus_local_vault_passphrase_input(mode, window, cx);
        cx.notify();
        true
    }

    pub(in crate::ui) fn open_local_vault_passphrase_popup_in_active_window(
        &mut self,
        mode: LocalVaultPassphrasePopupMode,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.local_vault_operation_in_progress() {
            return false;
        }

        self.overlay_revisions.begin("local-vault-passphrase");

        self.local_vault_passphrase_popup = Some(mode);
        self.local_vault_unlock_in_progress = false;

        if let Some(window_handle) = cx.active_window() {
            match window_handle.update(cx, move |_, window, cx| {
                let current_input = popup_forms::new_popup_input(
                    "settings.sync.placeholders.vault_current_passphrase",
                    window,
                    cx,
                );
                let input = popup_forms::new_popup_input(
                    "settings.sync.placeholders.vault_passphrase",
                    window,
                    cx,
                );
                let confirmation_input = popup_forms::new_popup_input(
                    "settings.sync.placeholders.vault_passphrase_confirmation",
                    window,
                    cx,
                );
                if mode == LocalVaultPassphrasePopupMode::ChangePassphrase {
                    current_input.update(cx, |input, cx| input.focus(window, cx));
                } else {
                    input.update(cx, |input, cx| input.focus(window, cx));
                }
                (current_input, input, confirmation_input)
            }) {
                Ok((current_input, input, confirmation_input)) => {
                    self.forms.local_vault_current_passphrase_input = current_input;
                    self.forms.local_vault_passphrase_input = input;
                    self.forms.local_vault_passphrase_confirmation_input = confirmation_input;
                }
                Err(error) => {
                    self.local_vault_passphrase_popup = None;
                    log::debug!("failed to prepare local vault popup inputs: {error:?}");
                    return false;
                }
            }
        } else {
            self.local_vault_passphrase_popup = None;
            return false;
        }

        self.secret_visibility
            .set_visible(SecretRevealTarget::LocalVaultCurrentPassphrase, false);
        self.secret_visibility
            .set_visible(SecretRevealTarget::LocalVaultPassphrase, false);
        self.secret_visibility
            .set_visible(SecretRevealTarget::LocalVaultPassphraseConfirmation, false);
        cx.notify();
        true
    }

    pub(in crate::ui) fn close_local_vault_passphrase_popup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.local_vault_operation_in_progress() {
            return false;
        }

        self.local_vault_unlock_in_progress = false;
        self.clear_local_vault_passphrase_input(window, cx);
        if self.local_vault_passphrase_popup == Some(LocalVaultPassphrasePopupMode::PrimaryAction) {
            cx.emit(AppCommand::VaultUnlockCancelled);
        }
        self.dismiss_local_vault_passphrase_popup(cx);
        true
    }

    pub(in crate::ui) fn open_local_vault_disable_confirm(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.local_vault_operation_in_progress() {
            return false;
        }
        if self.local_vault_status != LocalVaultStatus::Unlocked {
            self.notify_local_vault_validation_failure(
                ValidationNotificationKind::RequiredInputMissing,
                i18n::string("settings.sync.vault.disable_requires_unlock_error.message"),
                window,
                cx,
            );
            return false;
        }

        self.overlay_revisions.begin("local-vault-disable-confirm");

        self.local_vault_disable_confirm = Some(PendingLocalVaultDisableConfirmState);
        cx.notify();
        true
    }

    pub(in crate::ui) fn cancel_local_vault_disable_confirm(&mut self, cx: &mut Context<Self>) {
        if let Some(prompt) = self.local_vault_disable_confirm.take() {
            cx.emit(AppCommand::OverlayDismissed(self.overlay_snapshot(
                SettingsOverlay::LocalVaultDisableConfirm(prompt),
                cx.entity(),
                cx,
            )));
            cx.notify();
        }
    }

    pub(in crate::ui) fn confirm_local_vault_disable(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(prompt) = self.local_vault_disable_confirm.take() else {
            return false;
        };
        cx.emit(AppCommand::OverlayDismissed(self.overlay_snapshot(
            SettingsOverlay::LocalVaultDisableConfirm(prompt),
            cx.entity(),
            cx,
        )));
        cx.emit(AppCommand::VaultActionRequested(
            LocalVaultActionRequest::disable(),
        ));
        cx.notify();
        true
    }

    pub(in crate::ui) fn submit_local_vault_passphrase_popup_action(
        &mut self,
        mode: LocalVaultPassphrasePopupMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<LocalVaultActionRequest> {
        let request = match mode {
            LocalVaultPassphrasePopupMode::PrimaryAction => {
                self.submit_local_vault_primary_action(window, cx)
            }
            LocalVaultPassphrasePopupMode::ChangePassphrase => {
                self.submit_local_vault_change_passphrase_action(window, cx)
            }
        };
        if let Some(request) = request.as_ref() {
            cx.emit(AppCommand::VaultActionRequested(request.clone()));
        }
        request
    }

    fn submit_local_vault_primary_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<LocalVaultActionRequest> {
        if self.local_vault_operation_in_progress() {
            return None;
        }

        let passphrase = Zeroizing::new(
            self.forms
                .local_vault_passphrase_input
                .read(cx)
                .value()
                .trim()
                .to_string(),
        );

        match self.local_vault_status {
            LocalVaultStatus::Disabled => {
                let passphrase_confirmation = Zeroizing::new(
                    self.forms
                        .local_vault_passphrase_confirmation_input
                        .read(cx)
                        .value()
                        .trim()
                        .to_string(),
                );

                if passphrase.is_empty() {
                    self.notify_local_vault_validation_failure(
                        ValidationNotificationKind::RequiredInputMissing,
                        i18n::string("settings.sync.vault.passphrase_required_error.message"),
                        window,
                        cx,
                    );
                    return None;
                }
                if passphrase_confirmation.is_empty() {
                    self.notify_local_vault_validation_failure(
                        ValidationNotificationKind::RequiredInputMissing,
                        i18n::string(
                            "settings.sync.vault.passphrase_confirmation_required_error.message",
                        ),
                        window,
                        cx,
                    );
                    return None;
                }
                if passphrase != passphrase_confirmation {
                    self.notify_local_vault_validation_failure(
                        ValidationNotificationKind::InvalidInput,
                        i18n::string("settings.sync.vault.passphrase_mismatch_error.message"),
                        window,
                        cx,
                    );
                    return None;
                }

                let passphrase =
                    self.protect_local_vault_passphrase(passphrase.as_str(), window, cx)?;
                self.clear_local_vault_passphrase_input(window, cx);
                Some(LocalVaultActionRequest::enable(passphrase))
            }
            LocalVaultStatus::Locked => {
                if passphrase.is_empty() {
                    self.notify_local_vault_validation_failure(
                        ValidationNotificationKind::RequiredInputMissing,
                        i18n::string("settings.sync.vault.passphrase_required_error.message"),
                        window,
                        cx,
                    );
                    return None;
                }
                let passphrase =
                    self.protect_local_vault_passphrase(passphrase.as_str(), window, cx)?;
                self.clear_local_vault_passphrase_input(window, cx);
                Some(LocalVaultActionRequest::unlock(passphrase))
            }
            LocalVaultStatus::Unlocked => Some(LocalVaultActionRequest::lock()),
        }
    }

    fn submit_local_vault_change_passphrase_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<LocalVaultActionRequest> {
        if self.local_vault_operation_in_progress() {
            return None;
        }

        let current_passphrase = Zeroizing::new(
            self.forms
                .local_vault_current_passphrase_input
                .read(cx)
                .value()
                .trim()
                .to_string(),
        );
        let passphrase = Zeroizing::new(
            self.forms
                .local_vault_passphrase_input
                .read(cx)
                .value()
                .trim()
                .to_string(),
        );
        let passphrase_confirmation = Zeroizing::new(
            self.forms
                .local_vault_passphrase_confirmation_input
                .read(cx)
                .value()
                .trim()
                .to_string(),
        );

        if !self.local_vault_can_change_passphrase() {
            self.notify_local_vault_validation_failure(
                ValidationNotificationKind::RequiredInputMissing,
                i18n::string("settings.sync.vault.change_requires_unlock_error.message"),
                window,
                cx,
            );
            return None;
        }
        if current_passphrase.is_empty() {
            self.notify_local_vault_validation_failure(
                ValidationNotificationKind::RequiredInputMissing,
                i18n::string("settings.sync.vault.current_passphrase_required_error.message"),
                window,
                cx,
            );
            return None;
        }
        if passphrase.is_empty() {
            self.notify_local_vault_validation_failure(
                ValidationNotificationKind::RequiredInputMissing,
                i18n::string("settings.sync.vault.new_passphrase_required_error.message"),
                window,
                cx,
            );
            return None;
        }
        if passphrase_confirmation.is_empty() {
            self.notify_local_vault_validation_failure(
                ValidationNotificationKind::RequiredInputMissing,
                i18n::string(
                    "settings.sync.vault.new_passphrase_confirmation_required_error.message",
                ),
                window,
                cx,
            );
            return None;
        }
        if passphrase != passphrase_confirmation {
            self.notify_local_vault_validation_failure(
                ValidationNotificationKind::InvalidInput,
                i18n::string("settings.sync.vault.passphrase_mismatch_error.message"),
                window,
                cx,
            );
            return None;
        }

        let current_passphrase =
            self.protect_local_vault_passphrase(current_passphrase.as_str(), window, cx)?;
        let new_passphrase =
            self.protect_local_vault_passphrase(passphrase.as_str(), window, cx)?;
        Some(LocalVaultActionRequest::change_passphrase(
            current_passphrase,
            new_passphrase,
        ))
    }

    fn protect_local_vault_passphrase(
        &mut self,
        passphrase: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ProtectedPassphrase> {
        if local_vault_passphrase_too_long(passphrase) {
            self.notify_local_vault_validation_failure(
                ValidationNotificationKind::InvalidInput,
                i18n::string("settings.sync.vault.passphrase_too_long_error.message"),
                window,
                cx,
            );
            return None;
        }

        match ProtectedPassphrase::try_from_string(passphrase.to_string()) {
            Ok(passphrase) => Some(passphrase),
            Err(error) => {
                log::warn!("failed to protect local vault passphrase: {error:#}");
                self.notify_local_vault_validation_failure(
                    ValidationNotificationKind::InvalidInput,
                    i18n::string("settings.sync.vault.secure_memory_unavailable_error.message"),
                    window,
                    cx,
                );
                None
            }
        }
    }

    pub(in crate::ui) fn clear_local_vault_passphrase_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        set_input_value(
            &self.forms.local_vault_current_passphrase_input,
            String::new(),
            window,
            cx,
        );
        set_input_value(
            &self.forms.local_vault_passphrase_input,
            String::new(),
            window,
            cx,
        );
        set_input_value(
            &self.forms.local_vault_passphrase_confirmation_input,
            String::new(),
            window,
            cx,
        );
        set_input_masked(
            &self.forms.local_vault_current_passphrase_input,
            true,
            false,
            window,
            cx,
        );
        set_input_masked(
            &self.forms.local_vault_passphrase_input,
            true,
            false,
            window,
            cx,
        );
        set_input_masked(
            &self.forms.local_vault_passphrase_confirmation_input,
            true,
            false,
            window,
            cx,
        );
        self.secret_visibility
            .set_visible(SecretRevealTarget::LocalVaultCurrentPassphrase, false);
        self.secret_visibility
            .set_visible(SecretRevealTarget::LocalVaultPassphrase, false);
        self.secret_visibility
            .set_visible(SecretRevealTarget::LocalVaultPassphraseConfirmation, false);
    }

    fn focus_local_vault_passphrase_input(
        &self,
        mode: LocalVaultPassphrasePopupMode,
        window: &mut Window,
        cx: &mut gpui_kit::App,
    ) {
        let input = if mode == LocalVaultPassphrasePopupMode::ChangePassphrase {
            &self.forms.local_vault_current_passphrase_input
        } else {
            &self.forms.local_vault_passphrase_input
        };
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    pub(in crate::ui) fn dismiss_local_vault_passphrase_popup(&mut self, cx: &mut Context<Self>) {
        if let Some(mode) = self.local_vault_passphrase_popup.take() {
            cx.emit(AppCommand::OverlayDismissed(self.overlay_snapshot(
                SettingsOverlay::LocalVaultPassphrasePopup(mode),
                cx.entity(),
                cx,
            )));
            cx.notify();
        }
    }

    fn notify_local_vault_validation_failure(
        &mut self,
        kind: ValidationNotificationKind,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::ui::components::notifications::push_app_notification(
            window,
            validation_notification(kind, message.clone()),
            cx,
        );
        cx.emit(AppCommand::Feedback(message));
        cx.notify();
    }

    pub(in crate::ui) fn finish_local_vault_unlock(
        &mut self,
        sync_secret_inputs: LocalVaultSyncSecretInputs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.local_vault_unlock_in_progress = false;
        self.set_sync_passphrase_configured_from_inputs(&sync_secret_inputs.sync_passphrase, cx);
        self.apply_sync_secret_inputs(sync_secret_inputs, window, cx);
        self.clear_local_vault_passphrase_input(window, cx);
        self.dismiss_local_vault_passphrase_popup(cx);
        self.notify_local_vault_success(
            "settings.sync.vault.notifications.unlocked_title",
            "settings.sync.vault.notifications.unlocked_message",
            window,
            cx,
        )
    }

    pub(in crate::ui) fn finish_local_vault_unlock_without_window(
        &mut self,
        sync_secret_inputs: &LocalVaultSyncSecretInputs,
        cx: &mut Context<Self>,
    ) -> String {
        self.local_vault_unlock_in_progress = false;
        self.set_sync_passphrase_configured_from_inputs(&sync_secret_inputs.sync_passphrase, cx);
        self.dismiss_local_vault_passphrase_popup(cx);
        i18n::string("settings.sync.vault.notifications.unlocked_message")
    }

    pub(in crate::ui) fn finish_local_vault_enable(
        &mut self,
        sync_secret_inputs: LocalVaultSyncSecretInputs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.local_vault_unlock_in_progress = false;
        self.set_sync_passphrase_configured_from_inputs(&sync_secret_inputs.sync_passphrase, cx);
        self.apply_sync_secret_inputs(sync_secret_inputs, window, cx);
        self.clear_local_vault_passphrase_input(window, cx);
        self.dismiss_local_vault_passphrase_popup(cx);
        self.notify_local_vault_success(
            "settings.sync.vault.notifications.enabled_title",
            "settings.sync.vault.notifications.enabled_message",
            window,
            cx,
        )
    }

    pub(in crate::ui) fn finish_local_vault_enable_without_window(
        &mut self,
        sync_secret_inputs: &LocalVaultSyncSecretInputs,
        cx: &mut Context<Self>,
    ) -> String {
        self.local_vault_unlock_in_progress = false;
        self.set_sync_passphrase_configured_from_inputs(&sync_secret_inputs.sync_passphrase, cx);
        self.dismiss_local_vault_passphrase_popup(cx);
        i18n::string("settings.sync.vault.notifications.enabled_message")
    }

    pub(in crate::ui) fn finish_local_vault_change_passphrase(
        &mut self,
        sync_secret_inputs: LocalVaultSyncSecretInputs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.local_vault_unlock_in_progress = false;
        self.set_sync_passphrase_configured_from_inputs(&sync_secret_inputs.sync_passphrase, cx);
        self.apply_sync_secret_inputs(sync_secret_inputs, window, cx);
        self.clear_local_vault_passphrase_input(window, cx);
        self.dismiss_local_vault_passphrase_popup(cx);
        self.notify_local_vault_success(
            "settings.sync.vault.notifications.passphrase_changed_title",
            "settings.sync.vault.notifications.passphrase_changed_message",
            window,
            cx,
        )
    }

    pub(in crate::ui) fn finish_local_vault_change_passphrase_without_window(
        &mut self,
        sync_secret_inputs: &LocalVaultSyncSecretInputs,
        cx: &mut Context<Self>,
    ) -> String {
        self.local_vault_unlock_in_progress = false;
        self.set_sync_passphrase_configured_from_inputs(&sync_secret_inputs.sync_passphrase, cx);
        self.dismiss_local_vault_passphrase_popup(cx);
        i18n::string("settings.sync.vault.notifications.passphrase_changed_message")
    }

    pub(in crate::ui) fn finish_local_vault_change_passphrase_locked(
        &mut self,
        sync_secret_inputs: LocalVaultSyncSecretInputs,
        action: &str,
        error: &anyhow::Error,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.local_vault_unlock_in_progress = false;
        self.apply_sync_secret_inputs(sync_secret_inputs, window, cx);
        self.clear_local_vault_passphrase_input(window, cx);
        self.notify_local_vault_error(action, error, window, cx)
    }

    pub(in crate::ui) fn finish_local_vault_disable(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.local_vault_disable_in_progress = false;
        self.refresh_sync_secret_inputs(window, cx);
        self.clear_local_vault_passphrase_input(window, cx);
        self.notify_local_vault_success(
            "settings.sync.vault.notifications.disabled_title",
            "settings.sync.vault.notifications.disabled_message",
            window,
            cx,
        )
    }

    pub(in crate::ui) fn finish_local_vault_disable_without_window(&mut self) -> String {
        self.local_vault_disable_in_progress = false;
        i18n::string("settings.sync.vault.notifications.disabled_message")
    }

    pub(in crate::ui) fn finish_local_vault_lock(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.refresh_sync_secret_inputs(window, cx);
        self.hide_storage_backed_secret_visibility(window, cx);
        self.clear_local_vault_passphrase_input(window, cx);
        self.notify_local_vault_success(
            "settings.sync.vault.notifications.locked_title",
            "settings.sync.vault.notifications.locked_message",
            window,
            cx,
        )
    }

    pub(in crate::ui) fn apply_application_vault_lock(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_sync_secret_inputs(window, cx);
        self.hide_storage_backed_secret_visibility(window, cx);
        self.clear_local_vault_passphrase_input(window, cx);
        cx.notify();
    }

    pub(in crate::ui) fn finish_local_vault_error(
        &mut self,
        action: &str,
        error: &anyhow::Error,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.local_vault_unlock_in_progress = false;
        self.notify_local_vault_error(action, error, window, cx)
    }

    pub(in crate::ui) fn finish_local_vault_change_passphrase_error(
        &mut self,
        action: &str,
        error: &anyhow::Error,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.local_vault_unlock_in_progress = false;
        let message = Self::local_vault_change_passphrase_error_message(action, error);
        crate::ui::components::notifications::push_app_notification(
            window,
            error_notification(
                i18n::string("settings.sync.vault.notifications.failed_title"),
                message.clone(),
            ),
            cx,
        );
        cx.notify();
        message
    }

    pub(in crate::ui) fn finish_local_vault_disable_error(
        &mut self,
        action: &str,
        error: &anyhow::Error,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.local_vault_disable_in_progress = false;
        self.notify_local_vault_error(action, error, window, cx)
    }

    pub(in crate::ui) fn finish_local_vault_error_without_window(
        &mut self,
        action: &str,
        error: &anyhow::Error,
    ) -> String {
        self.local_vault_unlock_in_progress = false;
        Self::local_vault_error_message(action, error)
    }

    pub(in crate::ui) fn finish_local_vault_change_passphrase_error_without_window(
        &mut self,
        action: &str,
        error: &anyhow::Error,
    ) -> String {
        self.local_vault_unlock_in_progress = false;
        Self::local_vault_change_passphrase_error_message(action, error)
    }

    pub(in crate::ui) fn finish_local_vault_disable_error_without_window(
        &mut self,
        action: &str,
        error: &anyhow::Error,
    ) -> String {
        self.local_vault_disable_in_progress = false;
        Self::local_vault_error_message(action, error)
    }

    pub(in crate::ui) fn local_vault_error_message(action: &str, error: &anyhow::Error) -> String {
        let error_message = if error.chain().any(|cause| {
            cause
                .to_string()
                .contains("local vault session has been revoked")
        }) {
            i18n::string("settings.sync.vault.session_revoked_error.message")
        } else if error.chain().any(|cause| {
            let message = cause.to_string();
            message.contains("protected memory")
                || message.contains("protected-memory")
                || message.contains("unseal local vault passphrase")
                || message.contains("unseal local vault cache key")
                || message.contains("unseal derived key")
        }) {
            i18n::string("settings.sync.vault.secure_memory_unavailable_error.message")
        } else {
            log::warn!("local vault action {action} failed: {error:#}");
            i18n::string("settings.sync.vault.operation_failed_error.message")
        };
        i18n::string_args(
            "settings.sync.vault.notifications.failed_message",
            &[("action", action), ("error", &error_message)],
        )
    }

    fn local_vault_change_passphrase_error_message(action: &str, error: &anyhow::Error) -> String {
        if error
            .chain()
            .any(|cause| cause.to_string().contains("vault decryption failed"))
        {
            i18n::string("settings.sync.vault.current_passphrase_incorrect_error.message")
        } else {
            Self::local_vault_error_message(action, error)
        }
    }

    fn notify_local_vault_error(
        &mut self,
        action: &str,
        error: &anyhow::Error,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let message = Self::local_vault_error_message(action, error);
        crate::ui::components::notifications::push_app_notification(
            window,
            error_notification(
                i18n::string("settings.sync.vault.notifications.failed_title"),
                message.clone(),
            ),
            cx,
        );
        cx.notify();
        message
    }

    fn notify_local_vault_success(
        &mut self,
        title_key: &str,
        message_key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let message = i18n::string(message_key);
        crate::ui::components::notifications::push_app_notification(
            window,
            success_notification(i18n::string(title_key), message.clone()),
            cx,
        );
        cx.notify();
        message
    }

    fn hide_storage_backed_secret_visibility(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.secret_requests.clear();
        self.sync_secret_loaded = None;
        self.connection_changed(cx);
        self.ai_provider_api_key_load_tasks.clear();
        self.ai_provider_key_loaded = false;
        if let Some(editor) = &mut self.ai_editor {
            editor.key = Default::default();
        }
        self.ai_provider_api_key_load_in_progress = None;
        for input in [
            &self.forms.ai_provider_api_key_input,
            &self.forms.web_search_api_key_input,
            &self.forms.proxy_password_input,
        ] {
            set_input_value(input, "", window, cx);
            set_input_masked(input, true, false, window, cx);
        }
        self.secret_visibility = Default::default();
        self.set_sync_secret_visibility(
            SecretRevealTarget::SyncGithubToken,
            false,
            false,
            window,
            cx,
        );
        self.set_sync_secret_visibility(
            SecretRevealTarget::SyncWebdavPassword,
            false,
            false,
            window,
            cx,
        );
    }

    fn submit_vault(
        &mut self,
        kind: LocalVaultOperationKind,
        cx: &mut Context<Self>,
        work: impl FnOnce(
            &mut SettingsStore,
            Option<miaominal_services::AppServices>,
        ) -> anyhow::Result<LocalVaultOperationResult>
        + Send
        + 'static,
    ) {
        use crate::ui::application::persistence;
        if matches!(kind, LocalVaultOperationKind::Disable) {
            self.local_vault_disable_in_progress = true
        } else {
            self.local_vault_unlock_in_progress = true
        }
        cx.notify();
        let mut store = self.settings_store.clone();
        let commit = persistence::exclusive(
            cx,
            move |services| {
                store.reload_from_disk()?;
                let result = work(&mut store, services)?;
                Ok((result, store))
            },
            |(result, store), cx| {
                let transition = match result {
                    LocalVaultOperationResult::Unlock(Ok(v))
                    | LocalVaultOperationResult::Enable(Ok(v)) => &v.transition,
                    LocalVaultOperationResult::Disable(Ok(t)) => t,
                    LocalVaultOperationResult::ChangePassphrase(Ok(v)) => match &v.outcome {
                        LocalVaultPassphraseChangeOutcome::Reopened(t)
                        | LocalVaultPassphraseChangeOutcome::Locked { transition: t, .. } => t,
                    },
                    _ => return,
                };
                persistence::publish_transition(transition, store, cx);
            },
        );
        commit.on_mut(self, cx, move |owner, r, cx| {
            let result = match r {
                Ok((result, store)) => {
                    owner.settings_store = persistence::effective_store(cx, store);
                    result
                }
                Err(error) => kind.failure(error),
            };
            owner.publish_local_vault_operation(result, cx);
        });
    }

    pub(in crate::ui) fn start_vault_unlock(
        &mut self,
        passphrase: ProtectedPassphrase,
        cx: &mut Context<Self>,
    ) {
        self.submit_vault(LocalVaultOperationKind::Unlock, cx, move |_, _| {
            let transition = SettingsService::unlock_local_vault(passphrase)?;
            Ok(LocalVaultOperationResult::Unlock(Ok(
                LocalVaultUnlockResult {
                    transition,
                    sync_secret_inputs: Default::default(),
                },
            )))
        });
    }

    pub(in crate::ui) fn start_vault_enable(
        &mut self,
        passphrase: ProtectedPassphrase,
        session_ids: Vec<String>,
        managed_key_ids: Vec<String>,
        ai_provider_ids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let mut ids = VaultIds::new(self, session_ids, managed_key_ids, ai_provider_ids);
        let secrets = self.secrets.clone();
        let mut engine = self.sync.sync_engine.clone();
        self.submit_vault(
            LocalVaultOperationKind::Enable,
            cx,
            move |store, services| {
                ids.refresh(services, store)?;
                engine.config_store.sync_from_disk();
                let (vault, sync) = SettingsService::prepare_vault_enable(
                    &passphrase,
                    ids.sessions.clone(),
                    ids.keys.clone(),
                    ids.providers.clone(),
                    ids.proxies.clone(),
                    secrets.clone(),
                    engine.clone(),
                )?;
                let transition =
                    SettingsService::apply_vault_enable(passphrase, vault, sync, store)?;
                SettingsService::delete_migrated_keyring_secrets(
                    &ids.sessions,
                    &ids.keys,
                    &ids.providers,
                    &ids.proxies,
                    &secrets,
                    &engine,
                );
                Ok(LocalVaultOperationResult::Enable(Ok(
                    LocalVaultEnableResult {
                        transition,
                        sync_secret_inputs: Default::default(),
                    },
                )))
            },
        );
    }

    pub(in crate::ui) fn start_vault_disable(
        &mut self,
        session_ids: Vec<String>,
        managed_key_ids: Vec<String>,
        ai_provider_ids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let mut ids = VaultIds::new(self, session_ids, managed_key_ids, ai_provider_ids);
        let secrets = self.secrets.clone();
        let mut engine = self.sync.sync_engine.clone();
        self.submit_vault(
            LocalVaultOperationKind::Disable,
            cx,
            move |store, services| {
                ids.refresh(services, store)?;
                engine.config_store.sync_from_disk();
                let transition = SettingsService::prepare_vault_disable(
                    &secrets,
                    &engine,
                    &ids.sessions,
                    &ids.keys,
                    &ids.providers,
                    &ids.proxies,
                )?;
                SettingsService::apply_vault_disable(store)?;
                if SettingsService::erase_vault_file().is_err() {
                    log::warn!("could not erase disabled vault");
                }
                Ok(LocalVaultOperationResult::Disable(Ok(transition)))
            },
        );
    }

    pub(in crate::ui) fn start_vault_change_passphrase(
        &mut self,
        current: ProtectedPassphrase,
        new: ProtectedPassphrase,
        cx: &mut Context<Self>,
    ) {
        self.submit_vault(
            LocalVaultOperationKind::ChangePassphrase,
            cx,
            move |_, _| {
                let outcome = SettingsService::change_local_vault_passphrase(&current, new)?;
                Ok(LocalVaultOperationResult::ChangePassphrase(Ok(
                    LocalVaultChangePassphraseResult {
                        outcome,
                        sync_secret_inputs: Default::default(),
                    },
                )))
            },
        );
    }

    fn publish_local_vault_operation(
        &mut self,
        result: LocalVaultOperationResult,
        cx: &mut Context<Self>,
    ) {
        self.local_vault_operation_results.push_back(result);
        cx.emit(AppCommand::CredentialsChanged);
        cx.notify();
    }

    pub(in crate::ui) fn take_local_vault_operation_result(
        &mut self,
    ) -> Option<LocalVaultOperationResult> {
        self.local_vault_operation_results.pop_front()
    }

    pub(in crate::ui) fn local_vault_lock_transition(&self) -> LocalVaultTransition {
        crate::ui::application::persistence::lock_transition(self.sync.sync_engine.clone())
    }
}

pub(super) struct VaultIds {
    pub(super) sessions: Vec<String>,
    pub(super) keys: Vec<String>,
    pub(super) providers: Vec<String>,
    pub(super) proxies: Vec<String>,
}
impl VaultIds {
    pub(super) fn new(
        controller: &SettingsController,
        sessions: Vec<String>,
        keys: Vec<String>,
        providers: Vec<String>,
    ) -> Self {
        Self {
            sessions,
            keys,
            providers,
            proxies: controller.proxies.iter().map(|p| p.id.clone()).collect(),
        }
    }
    pub(super) fn refresh(
        &mut self,
        services: Option<miaominal_services::AppServices>,
        store: &SettingsStore,
    ) -> anyhow::Result<()> {
        if let Some(s) = services {
            if let Some(files) = s.session_store {
                self.sessions = files.load(&s.secrets)?.into_iter().map(|v| v.id).collect();
            }
            if let Some(files) = s.keychain_store {
                self.keys = files.load()?.into_iter().map(|v| v.id).collect();
            }
            if let Some(files) = s.proxy_store {
                self.proxies = files.load(&s.secrets)?.into_iter().map(|v| v.id).collect();
            }
            self.providers = store
                .settings()
                .ai_providers
                .iter()
                .map(|v| v.id.clone())
                .collect();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{SettingsController, local_vault_passphrase_too_long};
    use miaominal_secrets::MAX_VAULT_PASSPHRASE_BYTES;
    use miaominal_settings::AppLanguage;

    #[test]
    fn local_vault_passphrase_limit_uses_utf8_bytes() {
        assert!(!local_vault_passphrase_too_long(
            &"a".repeat(MAX_VAULT_PASSPHRASE_BYTES)
        ));
        assert!(local_vault_passphrase_too_long(
            &"a".repeat(MAX_VAULT_PASSPHRASE_BYTES + 1)
        ));
        assert!(local_vault_passphrase_too_long(
            &"猫".repeat(MAX_VAULT_PASSPHRASE_BYTES / "猫".len() + 1)
        ));
    }

    #[test]
    fn revoked_vault_session_uses_reunlock_guidance() {
        crate::ui::i18n::set_language(AppLanguage::English);
        let error = anyhow::anyhow!("local vault session has been revoked");

        let message = SettingsController::local_vault_error_message("Unlock", &error);

        assert!(message.contains("Unlock it again to continue."));
    }

    #[test]
    fn protected_memory_failures_use_safe_unlock_guidance() {
        crate::ui::i18n::set_language(AppLanguage::English);
        let error = anyhow::anyhow!("failed to unseal derived key: memory protection failed");

        let message = SettingsController::local_vault_error_message("Unlock", &error);

        assert!(message.contains("cannot be unlocked safely"));
    }

    #[test]
    fn cache_key_unseal_failures_use_safe_unlock_guidance() {
        crate::ui::i18n::set_language(AppLanguage::English);
        let error = anyhow::anyhow!("failed to unseal local vault cache key: protection failed");

        let message = SettingsController::local_vault_error_message("Unlock", &error);

        assert!(message.contains("cannot be unlocked safely"));
    }

    #[test]
    fn change_passphrase_decryption_failure_reports_incorrect_current_passphrase() {
        crate::ui::i18n::set_language(AppLanguage::English);
        let error = anyhow::anyhow!("vault decryption failed: authentication failure");

        let message = SettingsController::local_vault_change_passphrase_error_message(
            "Update secrets vault passphrase",
            &error,
        );

        assert_eq!(
            message,
            "The current local secrets vault passphrase is incorrect."
        );
    }
}
