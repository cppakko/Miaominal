use super::*;
use crate::ui::components::forms::set_input_masked;
use crate::ui::components::forms::set_textarea_value;
use crate::ui::contracts::settings::SettingsPublication;
use gpui_kit::App;
use miaominal_services::provider_service::{self as service, Detection, TestStatus};
use std::collections::HashMap;

pub(super) enum Operation {
    Detect,
    Fetch,
    Test(Vec<String>),
}
enum Update {
    Detected(Detection),
    Models(service::Discovered),
    Test(String, TestStatus),
    Error(String),
}
struct Cancel(tokio::task::AbortHandle);
impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.abort();
    }
}
use miaominal_agent::model::{WireProtocol, provider_preset};
use miaominal_secrets::SecretKind;
use miaominal_settings::{AiModelConfig, AiProviderConfig, AiProviderKind};

struct AiProviderSaveTaskResult {
    store: SettingsStore,
    provider: AiProviderConfig,
    editor_revision: u64,
}

struct AiProviderApiKeyLoadTaskResult {
    editor_revision: u64,
    provider_id: String,
    api_key: anyhow::Result<Option<String>>,
}

fn models_fetched_notification(ids: &[String], configured: &[AiModelConfig]) -> AppNotification {
    let added: std::collections::HashSet<_> = configured.iter().map(|model| &model.id).collect();
    let message = if ids.is_empty() {
        "settings.ai_providers.notifications.empty"
    } else if ids.iter().all(|id| added.contains(id)) {
        "settings.ai_providers.notifications.all_added"
    } else {
        "settings.ai_providers.notifications.choose"
    };
    success_notification(
        i18n::string_args(
            "settings.ai_providers.notifications.found",
            &[("count", &ids.len().to_string())],
        ),
        i18n::string(message),
    )
}

fn append_model_ids(models: &mut Vec<AiModelConfig>, input: &str) {
    for id in input
        .split([',', '，', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !models.iter().any(|model| model.id == id) {
            models.push(AiModelConfig {
                id: id.to_owned(),
                ..Default::default()
            });
        }
    }
}

fn parse_optional_ai_provider_positive_u64(
    value: &str,
    validation_key: &'static str,
) -> Result<Option<u64>, ValidationFailure> {
    let trimmed_value = value.trim();
    if trimmed_value.is_empty() {
        return Ok(None);
    }

    let range_error = || {
        ValidationFailure::invalid(i18n::string_args(
            validation_key,
            &[(
                "min",
                &miaominal_settings::AI_PROVIDER_POSITIVE_INTEGER_MIN.to_string(),
            )],
        ))
    };
    let (digits, multiplier) = match trimmed_value.as_bytes().last() {
        Some(b'k' | b'K') => (&trimmed_value[..trimmed_value.len() - 1], 1_000),
        Some(b'm' | b'M') => (&trimmed_value[..trimmed_value.len() - 1], 1_000_000),
        _ => (trimmed_value, 1),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let mut number = whole
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(multiplier))
        .ok_or_else(range_error)?;
    if digits.contains('.') {
        let decimals = match multiplier {
            1_000 => 3,
            1_000_000 => 6,
            _ => return Err(range_error()),
        };
        if fraction.is_empty()
            || fraction.len() > decimals
            || !fraction.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(range_error());
        }
        let extra = fraction.parse::<u64>().map_err(|_| range_error())?
            * 10u64.pow((decimals - fraction.len()) as u32);
        number = number.checked_add(extra).ok_or_else(range_error)?;
    }

    if number < miaominal_settings::AI_PROVIDER_POSITIVE_INTEGER_MIN {
        return Err(range_error());
    }

    Ok(Some(number))
}

type AfterLeave =
    Box<dyn FnOnce(&mut SettingsController, &mut Window, &mut Context<SettingsController>)>;

pub(super) struct AiEditor {
    pub(super) id: String,
    pub(super) discovered: Vec<String>,
    pub(super) tests: HashMap<String, TestStatus>,
    pub(super) show_count: usize,
    generation: u64,
    cancel: Option<Cancel>,
    name: String,
    url: String,
    protocol: WireProtocol,
    models: Vec<AiModelConfig>,
    pub(super) key: zeroize::Zeroizing<String>,
    pub(super) connection: bool,
    pub(super) manual: bool,
    pub(super) removed: Option<(usize, AiModelConfig)>,
    pub(super) next: Option<AfterLeave>,
    scroll: gpui_kit::ScrollHandle,
    pub(super) entered: Instant,
    pub(super) panel_entered: Instant,
}

#[derive(Clone)]
pub(super) enum AiPrompt {
    Leave(String),
    Delete {
        id: String,
        name: String,
        count: usize,
    },
    Remove(String),
}

impl SettingsController {
    pub(in crate::ui) fn ai_provider_ids(&self) -> Vec<String> {
        self.settings_store
            .settings()
            .ai_providers
            .iter()
            .map(|provider| provider.id.clone())
            .collect()
    }

    pub(in crate::ui) fn start_new_ai_provider(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.renew_popup_forms("ai-provider", window, cx);
        self.editing_ai_provider_id = None;
        self.clear_ai_provider_api_key_visibility(window, cx);
        self.open_ai_editor(window, cx)
    }

    pub(in crate::ui) fn edit_ai_provider(
        &mut self,
        provider_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<()> {
        let provider = self
            .settings_store
            .settings()
            .ai_providers
            .iter()
            .find(|provider| provider.id == provider_id)
            .cloned()?;

        if self.local_vault_status == LocalVaultStatus::Locked && provider.has_api_key {
            cx.emit(AppCommand::vault_unlock(DeferredAppCommand::Settings(
                SettingsDeferredCommand::OpenAiProvider(provider.id),
            )));
            return None;
        }

        self.renew_popup_forms("ai-provider", window, cx);
        self.editing_ai_provider_id = Some(provider.id.clone());
        let preset = provider_preset(provider.kind);
        self.forms.ai_protocol = provider.protocol;
        self.forms.ai_models = provider.configured_models();
        set_input_value(
            &self.forms.ai_provider_name_input,
            provider.name.clone(),
            window,
            cx,
        );
        let url = if provider.base_url.is_empty() {
            preset.default_base_url
        } else {
            &provider.base_url
        };
        set_input_value(&self.forms.ai_provider_base_url_input, url, window, cx);
        self.set_ai_provider_api_key_visibility(&provider.id, false, false, window, cx);

        self.open_ai_editor(window, cx);
        if provider.has_api_key {
            self.spawn_ai_provider_api_key_load(provider.id, cx);
        } else {
            self.ai_provider_api_key_load_in_progress = None;
        }
        cx.notify();
        Some(())
    }

    fn open_ai_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ai_provider_editor_revision = self.ai_provider_editor_revision.wrapping_add(1);
        self.ai_provider_api_key_load_tasks.clear();
        self.ai_provider_api_key_load_in_progress = None;
        self.ai_provider_key_loaded = false;
        self.reset_provider_test(cx);
        self.overlay_revisions.begin("ai-provider");
        self.ai_prompt = None;
        let new = self.editing_ai_provider_id.is_none();
        self.ai_editor = Some(AiEditor {
            id: self
                .editing_ai_provider_id
                .clone()
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            discovered: vec![],
            tests: HashMap::new(),
            show_count: 32,
            generation: 0,
            cancel: None,
            name: self
                .forms
                .ai_provider_name_input
                .read(cx)
                .value()
                .trim()
                .to_owned(),
            url: self
                .forms
                .ai_provider_base_url_input
                .read(cx)
                .value()
                .trim()
                .to_owned(),
            protocol: self.forms.ai_protocol,
            models: self.forms.ai_models.clone(),
            key: Default::default(),
            connection: new,
            manual: false,
            removed: None,
            next: None,
            scroll: gpui_kit::ScrollHandle::new(),
            entered: cx.background_executor().now(),
            panel_entered: cx.background_executor().now(),
        });
        if new {
            self.forms
                .ai_provider_name_input
                .update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    pub(in crate::ui::features::settings) fn ai_editor_open(&self) -> bool {
        self.ai_editor.is_some()
    }
    pub(in crate::ui::features::settings) fn ai_editor_scroll(
        &self,
    ) -> Option<gpui_kit::ScrollHandle> {
        self.ai_editor.as_ref().map(|editor| editor.scroll.clone())
    }

    pub(in crate::ui::features::settings) fn ai_editor_id(&self) -> Option<&str> {
        self.editing_ai_provider_id.as_deref()
    }
    pub(in crate::ui::features::settings) fn ai_dirty(&self, cx: &App) -> bool {
        let Some(original) = &self.ai_editor else {
            return false;
        };
        self.forms.ai_provider_name_input.read(cx).value().trim() != original.name
            || self
                .forms
                .ai_provider_base_url_input
                .read(cx)
                .value()
                .trim()
                != original.url
            || self.forms.ai_protocol != original.protocol
            || self
                .forms
                .ai_provider_api_key_input
                .read(cx)
                .value()
                .as_str()
                != original.key.as_str()
            || !self
                .forms
                .ai_provider_model_input
                .read(cx)
                .value()
                .trim()
                .is_empty()
            || !self
                .draft_models(cx)
                .is_ok_and(|models| models == original.models)
    }

    pub(super) fn show_ai_prompt(&mut self, prompt: AiPrompt, cx: &mut Context<Self>) {
        if self.ai_editor.is_none() || self.ai_provider_save_in_progress || self.ai_prompt.is_some()
        {
            return;
        }
        self.overlay_revisions.begin("ai-provider-confirm");
        self.ai_prompt = Some(prompt);
        cx.notify();
    }

    fn take_ai_prompt(&mut self, cx: &mut Context<Self>) -> Option<AiPrompt> {
        let prompt = self.ai_prompt.take()?;
        cx.emit(AppCommand::OverlayDismissed(self.overlay_snapshot(
            SettingsOverlay::AiProviderPopup(prompt.clone()),
            cx.entity(),
            cx,
        )));
        cx.notify();
        Some(prompt)
    }

    pub(super) fn cancel_ai_prompt(&mut self, cx: &mut Context<Self>) {
        self.take_ai_prompt(cx);
        if let Some(editor) = &mut self.ai_editor {
            editor.next = None;
        }
    }

    pub(super) fn resolve_ai_prompt(
        &mut self,
        discard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.take_ai_prompt(cx) {
            Some(AiPrompt::Leave(_)) if discard => self.leave_ai_editor(window, cx),
            Some(AiPrompt::Leave(_)) => self.submit_ai_provider_save(window, cx),
            Some(AiPrompt::Delete { id, .. })
                if self.editing_ai_provider_id.as_ref() == Some(&id) =>
            {
                self.delete_ai_provider(id, window, cx)
            }
            Some(AiPrompt::Remove(id)) => {
                if self.forms.ai_editing_model.as_ref() == Some(&id)
                    && let Ok(models) = self.draft_models(cx)
                {
                    self.forms.ai_models = models;
                }
                self.remove_ai_model(&id, cx)
            }
            _ => {}
        }
    }

    pub(in crate::ui) fn request_ai_leave(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        next: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.ai_provider_save_in_progress || self.ai_prompt.is_some() {
            return;
        }
        if self.ai_dirty(cx) {
            self.ai_editor.as_mut().unwrap().next = Some(Box::new(next));
            let name = self.forms.ai_provider_name_input.read(cx).value();
            let name = if name.trim().is_empty() {
                i18n::string("settings.ai_providers.actions.add")
            } else {
                name.trim().to_owned()
            };
            self.show_ai_prompt(AiPrompt::Leave(name), cx);
        } else {
            if self.ai_editor.is_some() {
                self.close_ai_editor(window, cx);
            }
            next(self, window, cx);
        }
    }

    pub(in crate::ui::features::settings) fn navigate_provider(
        &mut self,
        target: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ai_editor.is_some() && self.editing_ai_provider_id == target {
            return;
        }
        self.request_ai_leave(window, cx, move |owner, window, cx| {
            if let Some(id) = target {
                owner.edit_ai_provider(id, window, cx);
            } else {
                owner.start_new_ai_provider(window, cx);
            }
        });
    }

    fn leave_ai_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.ai_editor.as_mut().and_then(|e| e.next.take());
        self.close_ai_editor(window, cx);
        if let Some(next) = next {
            next(self, window, cx)
        }
    }

    fn close_ai_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        set_input_value(&self.forms.ai_provider_api_key_input, "", window, cx);
        self.clear_ai_provider_api_key_visibility(window, cx);
        self.dismiss_ai_editor(cx);
    }

    pub(in crate::ui) fn submit_ai_provider_save(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ai_provider_save_in_progress || self.ai_provider_api_key_load_in_progress.is_some()
        {
            return;
        }

        let draft = match self.ai_provider_save_draft(cx) {
            Ok(draft) => draft,
            Err(failure) => {
                if let Some(editor) = &mut self.ai_editor {
                    editor.connection = true;
                    editor.next = None;
                }
                self.notify_ai_provider_validation_failure(failure, window, cx);
                return;
            }
        };

        if self.local_vault_status == LocalVaultStatus::Locked && draft.requires_vault_unlock() {
            cx.emit(AppCommand::vault_unlock(DeferredAppCommand::Settings(
                SettingsDeferredCommand::SaveAiProvider(draft),
            )));
            return;
        }

        self.continue_save_ai_provider_after_unlock(draft, cx);
    }

    pub(in crate::ui) fn continue_save_ai_provider_after_unlock(
        &mut self,
        draft: AiProviderSaveDraft,
        cx: &mut Context<Self>,
    ) {
        if self.ai_provider_save_in_progress
            || draft.editor_revision() != self.ai_provider_editor_revision
            || self.ai_editor.is_none()
        {
            return;
        }

        if self.local_vault_status == LocalVaultStatus::Locked && draft.requires_vault_unlock() {
            cx.emit(AppCommand::vault_unlock(DeferredAppCommand::Settings(
                SettingsDeferredCommand::SaveAiProvider(draft),
            )));
            return;
        }

        self.spawn_ai_provider_save_operation(draft, cx);
    }

    fn ai_provider_save_draft(&self, cx: &App) -> Result<AiProviderSaveDraft, ValidationFailure> {
        let existing = self.editing_ai_provider_id.as_ref().and_then(|id| {
            self.settings_store
                .settings()
                .ai_providers
                .iter()
                .find(|provider| provider.id == *id)
                .cloned()
        });
        if self.editing_ai_provider_id.is_some() && existing.is_none() {
            return Err(ValidationFailure::invalid(i18n::string(
                "workspace.panel.agent.provider_missing",
            )));
        }
        let api_key = self
            .forms
            .ai_provider_api_key_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let name = self
            .forms
            .ai_provider_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        // A failed or interrupted key read must not turn a blank field into a deletion.
        if existing.as_ref().is_some_and(|p| p.has_api_key)
            && !self.ai_provider_key_loaded
            && api_key.is_empty()
        {
            return Err(ValidationFailure::required(i18n::string(
                "settings.ai_providers.validation.api_key_required",
            )));
        }
        let kind = self.draft_connection(cx).kind;
        let mut models = self.draft_models(cx)?;
        append_model_ids(
            &mut models,
            &self.forms.ai_provider_model_input.read(cx).value(),
        );
        let base_url = self
            .forms
            .ai_provider_base_url_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        let name = if name.is_empty() {
            base_url
                .split_once("://")
                .and_then(|(_, tail)| tail.split('/').next())
                .unwrap_or_default()
                .to_owned()
        } else {
            name
        };
        let keep_key = existing.as_ref().is_some_and(|p| p.has_api_key)
            && self.ai_provider_key_loaded
            && self
                .ai_editor
                .as_ref()
                .is_some_and(|e| e.key.as_str() == api_key);
        let draft =
            Self::validate_ai_provider_save_draft(existing, kind, name, models, base_url, api_key)?;
        let draft = if keep_key {
            draft.keep_api_key()
        } else {
            draft
        };
        let draft = if let Some(editor) = &self.ai_editor {
            draft.with_provider_id(&editor.id)
        } else {
            draft
        };
        Ok(draft.with_editor_revision(self.ai_provider_editor_revision))
    }

    pub(super) fn draft_connection(&self, cx: &App) -> AiProviderConfig {
        let mut p = self
            .settings()
            .ai_providers
            .iter()
            .find(|p| Some(&p.id) == self.editing_ai_provider_id.as_ref())
            .cloned()
            .unwrap_or_else(|| AiProviderConfig::custom(self.forms.ai_protocol));
        if let Some(editor) = &self.ai_editor {
            p.id = editor.id.clone();
        }
        p.base_url = self
            .forms
            .ai_provider_base_url_input
            .read(cx)
            .value()
            .trim()
            .trim_end_matches('/')
            .to_owned();
        p.set_protocol(self.forms.ai_protocol);
        p
    }

    pub(super) fn run_provider(&mut self, op: Operation, cx: &mut Context<Self>) {
        if self.ai_busy()
            || self.ai_provider_test_in_progress
            || self.ai_provider_api_key_load_in_progress.is_some()
        {
            return;
        }
        let mut p = self.draft_connection(cx);
        let mut key = zeroize::Zeroizing::new(
            self.forms
                .ai_provider_api_key_input
                .read(cx)
                .value()
                .trim()
                .to_owned(),
        );
        if p.has_api_key && !self.ai_provider_key_loaded && key.is_empty() {
            self.ai_provider_test_status = Some((
                false,
                i18n::string("settings.ai_providers.validation.api_key_required"),
            ));
            cx.notify();
            return;
        }
        if !p.api_key_env.is_empty()
            && let Ok(env) = std::env::var(&p.api_key_env)
            && !env.trim().is_empty()
        {
            *key = env;
        }
        if let Operation::Test(_) = &op {
            match self.draft_models(cx) {
                Ok(models) => p.models = models,
                Err(e) => {
                    self.ai_provider_test_status = Some((false, e.message));
                    cx.notify();
                    return;
                }
            }
        }
        let Some(e) = &mut self.ai_editor else { return };
        if let Operation::Test(ids) = &op {
            for id in ids {
                e.tests.insert(id.clone(), TestStatus::Waiting);
            }
        }
        self.ai_provider_test_in_progress = true;
        self.ai_provider_test_status = None;
        e.generation = e.generation.wrapping_add(1);
        let revision = (self.ai_provider_editor_revision, e.generation);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let job = self.runtime.spawn(async move {
            let event = match op {
                Operation::Detect => service::detect_protocol(&p, &key)
                    .await
                    .map(Update::Detected),
                Operation::Fetch => match service::fetch_models(&p, &key).await {
                    Ok(mut list) => {
                        let records = std::mem::take(&mut list.records);
                        let provider_for_cache = p.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            miaominal_agent::catalog::resolver::remember(
                                &provider_for_cache,
                                records,
                            );
                        })
                        .await;
                        Ok(Update::Models(list))
                    }
                    Err(err) => Err(err),
                },
                Operation::Test(ids) => {
                    service::test_all_models(&p, &key, ids, |id, status| {
                        let _ = tx.send(Update::Test(id, status));
                    })
                    .await;
                    return;
                }
            };
            let _ = tx.send(event.unwrap_or_else(|err| Update::Error(err.to_string())));
        });
        e.cancel = Some(Cancel(job.abort_handle()));
        self.ai_provider_test_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let event = rx.recv().await;
                let done = event.is_none();
                if this
                    .update(cx, |owner, cx| {
                        let Some(e) = owner.ai_editor.as_mut() else {
                            return;
                        };
                        if revision != (owner.ai_provider_editor_revision, e.generation) {
                            return;
                        }
                        match event {
                            None => {
                                owner.ai_provider_test_in_progress = false;
                                e.cancel = None;
                            }
                            Some(Update::Error(err)) => {
                                owner.ai_provider_test_status = Some((false, err))
                            }
                            Some(Update::Models(list)) => {
                                e.discovered = list.ids;
                                e.show_count = 32;
                                crate::ui::components::notifications::publish_app_notification(
                                    models_fetched_notification(
                                        &e.discovered,
                                        &owner.forms.ai_models,
                                    ),
                                    cx,
                                );
                            }
                            Some(Update::Detected(result)) => {
                                let msg = match result {
                                    Detection::OpenAi | Detection::Anthropic => {
                                        let protocol = if result == Detection::OpenAi {
                                            WireProtocol::OpenAiChat
                                        } else {
                                            WireProtocol::Anthropic
                                        };
                                        if owner.forms.ai_protocol != protocol {
                                            e.discovered.clear();
                                            e.tests.clear();
                                        }
                                        owner.forms.ai_protocol = protocol;
                                        if protocol == WireProtocol::OpenAiChat {
                                            "settings.ai_providers.kind.openai"
                                        } else {
                                            "settings.ai_providers.kind.anthropic"
                                        }
                                    }
                                    Detection::Both => "settings.ai_providers.ui.both",
                                    Detection::Unknown => "settings.ai_providers.ui.unknown",
                                    Detection::Authentication => "settings.ai_providers.ui.auth",
                                    Detection::Network => "settings.ai_providers.ui.network",
                                };
                                owner.ai_provider_test_status = Some((
                                    matches!(
                                        result,
                                        Detection::Both | Detection::Anthropic | Detection::OpenAi
                                    ),
                                    i18n::string(msg),
                                ));
                            }
                            Some(Update::Test(id, status)) => {
                                match &status {
                                    TestStatus::Success(ms) => {
                                        owner.ai_provider_test_status = Some((
                                            true,
                                            i18n::string_args(
                                                "settings.ai_providers.test_connection.succeeded",
                                                &[("model", &id), ("ms", &ms.to_string())],
                                            ),
                                        ))
                                    }
                                    TestStatus::Failed(err) => {
                                        owner.ai_provider_test_status = Some((
                                            false,
                                            i18n::string_args(
                                                "settings.ai_providers.test_connection.failed",
                                                &[("model", &id), ("error", err)],
                                            ),
                                        ))
                                    }
                                    _ => {}
                                }
                                e.tests.insert(id, status);
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                    || done
                {
                    break;
                }
            }
        }));
        cx.notify();
    }
    pub(super) fn connection_changed(&mut self, cx: &mut Context<Self>) {
        self.reset_provider_test(cx);
        if let Some(e) = &mut self.ai_editor {
            e.discovered.clear();
            e.tests.clear();
        }
    }
    pub(super) fn reset_provider_test(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = &mut self.ai_editor {
            e.generation = e.generation.wrapping_add(1);
            e.cancel = None;
            for state in e.tests.values_mut() {
                if matches!(state, TestStatus::Running | TestStatus::Waiting) {
                    *state = TestStatus::Cancelled
                }
            }
        }
        self.ai_provider_test_task = None;
        self.ai_provider_test_in_progress = false;
        self.ai_provider_test_status = None;
        cx.notify();
    }
    pub(super) fn reset_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = self
            .forms
            .ai_models
            .iter_mut()
            .find(|m| Some(&m.id) == self.forms.ai_editing_model.as_ref())
        {
            *m = AiModelConfig {
                id: m.id.clone(),
                ..Default::default()
            };
        }
        for input in [
            &self.forms.ai_alias,
            &self.forms.ai_provider_max_tokens_input,
            &self.forms.ai_provider_context_window_input,
        ] {
            set_input_value(input, "", window, cx);
        }
        set_textarea_value(&self.forms.ai_system, "", window, cx);
        cx.notify();
    }

    fn draft_models(&self, cx: &App) -> Result<Vec<AiModelConfig>, ValidationFailure> {
        let mut models = self.forms.ai_models.clone();
        if let Some(model) = models
            .iter_mut()
            .find(|m| Some(&m.id) == self.forms.ai_editing_model.as_ref())
        {
            let alias = self.forms.ai_alias.read(cx).value();
            let prompt = self.forms.ai_system.read(cx).value();
            model.display_name = (!alias.trim().is_empty()).then(|| alias.trim().to_owned());
            model.system_prompt = (!prompt.trim().is_empty()).then(|| prompt.to_string());
            model.max_tokens = parse_optional_ai_provider_positive_u64(
                &self.forms.ai_provider_max_tokens_input.read(cx).value(),
                "settings.ai_providers.validation.max_tokens_range",
            )?;
            model.context_window = parse_optional_ai_provider_positive_u64(
                &self.forms.ai_provider_context_window_input.read(cx).value(),
                "settings.ai_providers.validation.context_window_range",
            )?;
        }
        Ok(models)
    }

    pub(super) fn add_ai_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        append_model_ids(
            &mut self.forms.ai_models,
            &self.forms.ai_provider_model_input.read(cx).value(),
        );
        set_input_value(&self.forms.ai_provider_model_input, "", window, cx);
        if let Some(editor) = &mut self.ai_editor {
            editor.manual = false;
            editor.removed = None;
            editor.panel_entered = cx.background_executor().now();
        }
        self.reset_provider_test(cx);
    }

    pub(super) fn remove_ai_model(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(index) = self.forms.ai_models.iter().position(|m| m.id == id)
            && let Some(editor) = &mut self.ai_editor
        {
            editor.removed = Some((index, self.forms.ai_models.remove(index)));
        }
        if self.forms.ai_editing_model.as_deref() == Some(id) {
            self.forms.ai_editing_model = None;
        }
        self.reset_provider_test(cx);
    }

    pub(super) fn edit_ai_model(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.draft_models(cx) {
            Ok(models) => self.forms.ai_models = models,
            Err(error) => return self.notify_ai_provider_validation_failure(error, window, cx),
        }
        if let Some(editor) = &mut self.ai_editor {
            editor.manual = false;
            editor.panel_entered = cx.background_executor().now();
        }
        if self.forms.ai_editing_model.as_deref() == Some(id) {
            self.forms.ai_editing_model = None;
        } else if let Some(model) = self.forms.ai_models.iter().find(|m| m.id == id) {
            self.forms.ai_editing_model = Some(model.id.clone());
            set_input_value(
                &self.forms.ai_alias,
                model.display_name.clone().unwrap_or_default(),
                window,
                cx,
            );
            set_textarea_value(
                &self.forms.ai_system,
                model.system_prompt.clone().unwrap_or_default(),
                window,
                cx,
            );
            for (input, value) in [
                (&self.forms.ai_provider_max_tokens_input, model.max_tokens),
                (
                    &self.forms.ai_provider_context_window_input,
                    model.context_window,
                ),
            ] {
                set_input_value(
                    input,
                    value.map(|n| n.to_string()).unwrap_or_default(),
                    window,
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn validate_ai_provider_save_draft(
        existing: Option<AiProviderConfig>,
        kind: AiProviderKind,
        name: String,
        models: Vec<AiModelConfig>,
        base_url: String,
        api_key: String,
    ) -> Result<AiProviderSaveDraft, ValidationFailure> {
        if name.is_empty() {
            return Err(ValidationFailure::required(i18n::string(
                "settings.ai_providers.validation.name_required",
            )));
        }
        let trimmed_base_url = base_url.trim();
        if trimmed_base_url.is_empty() {
            return Err(ValidationFailure::required(i18n::string(
                "settings.ai_providers.validation.base_url_required",
            )));
        }
        if !miaominal_agent::model::valid_provider_base_url(trimmed_base_url) {
            return Err(ValidationFailure::invalid(i18n::string(
                "settings.ai_providers.validation.base_url_invalid",
            )));
        }
        if models.is_empty() {
            return Err(ValidationFailure::required(i18n::string(
                "settings.ai_providers.validation.model_required",
            )));
        }
        if kind.requires_api_key()
            && api_key.is_empty()
            && !existing
                .as_ref()
                .is_some_and(|p| !p.api_key_env.is_empty() && !p.has_api_key)
        {
            return Err(ValidationFailure::required(i18n::string(
                "settings.ai_providers.validation.api_key_required",
            )));
        }

        let requires_existing_target = existing.is_some();
        let existing_has_api_key = existing
            .as_ref()
            .is_some_and(|provider| provider.has_api_key);
        let clears_existing_api_key =
            !kind.requires_api_key() && api_key.is_empty() && existing_has_api_key;
        let mut provider = existing.unwrap_or_else(|| AiProviderConfig::custom(kind.protocol()));
        provider.set_protocol(kind.protocol());
        provider.name = name;
        provider.models = models;
        provider.base_url = base_url;
        // New entries leave temperature unset. Preserve the value on legacy profiles.
        provider.has_api_key =
            !api_key.is_empty() || (kind.requires_api_key() && existing_has_api_key);
        provider.sanitize();

        Ok(
            AiProviderSaveDraft::new(provider, api_key, requires_existing_target)
                .with_clears_existing_api_key(clears_existing_api_key),
        )
    }

    fn apply_ai_provider_save_result(
        &mut self,
        task_result: AiProviderSaveTaskResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let matches_editor = task_result.editor_revision == self.ai_provider_editor_revision
            && self.ai_editor.is_some();
        self.settings_store =
            crate::ui::application::persistence::effective_store(cx, task_result.store);
        if matches_editor {
            if !task_result.provider.enabled {
                self.ai_disabled_open = true;
            }
            self.leave_ai_editor(window, cx);
        }

        let message = i18n::string("settings.ai_providers.notifications.saved_message");
        crate::ui::components::notifications::push_app_notification(
            window,
            success_notification(
                i18n::string("settings.ai_providers.notifications.saved_title"),
                message.clone(),
            ),
            cx,
        );
        cx.emit(AppCommand::Feedback(message));
        cx.notify();
    }

    fn finish_ai_provider_save_operation(
        &mut self,
        result: anyhow::Result<AiProviderSaveTaskResult>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ai_provider_save_in_progress = false;
        match result {
            Ok(task_result) => self.apply_ai_provider_save_result(task_result, window, cx),
            Err(error) => {
                if let Some(editor) = &mut self.ai_editor {
                    editor.next = None
                }
                self.notify_ai_provider_save_failed(window, &error, cx)
            }
        }
        cx.notify();
    }

    fn finish_ai_provider_save_operation_without_window(
        &mut self,
        result: anyhow::Result<AiProviderSaveTaskResult>,
        cx: &mut Context<Self>,
    ) {
        self.ai_provider_save_in_progress = false;

        let message = match result {
            Ok(task_result) => {
                let provider_id = task_result.provider.id.clone();
                self.settings_store =
                    crate::ui::application::persistence::effective_store(cx, task_result.store);
                if task_result.editor_revision == self.ai_provider_editor_revision
                    && self.ai_editor.is_some()
                {
                    self.editing_ai_provider_id = Some(provider_id.clone());
                    self.secret_visibility
                        .set_visible(SecretRevealTarget::AiProviderApiKey(provider_id), false);
                    self.dismiss_ai_editor(cx);
                }
                i18n::string("settings.ai_providers.notifications.saved_message")
            }
            Err(error) => Self::ai_provider_save_failed_message(&error),
        };
        cx.emit(AppCommand::Feedback(message));
        cx.notify();
    }

    fn spawn_ai_provider_save_operation(
        &mut self,
        draft: AiProviderSaveDraft,
        cx: &mut Context<Self>,
    ) {
        let notification_window = cx.active_window();
        self.ai_provider_save_in_progress = true;
        cx.notify();

        let secrets = self.secrets.clone();
        let mut settings_store = self.settings_store.clone();
        let commit = self.persistence.submit(cx, move || {
            let (
                mut provider,
                api_key,
                editor_revision,
                requires_existing_target,
                clears_existing_api_key,
            ) = draft.into_parts();
            let _sync_guard = miaominal_secrets::lock_sync_data();
            let changed = (|| {
                settings_store.reload_from_disk()?;
                if requires_existing_target {
                    let Some(current) = settings_store
                        .settings()
                        .ai_providers
                        .iter()
                        .find(|current| current.id == provider.id)
                    else {
                        anyhow::bail!(
                            "AI provider was deleted while its editor was waiting for vault unlock"
                        );
                    };
                    // These preferences are changed outside the editor, possibly in another window.
                    provider.enabled = current.enabled;
                    if api_key.is_empty() && !clears_existing_api_key {
                        provider.has_api_key = current.has_api_key;
                    }
                }
                let changed = miaominal_services::provider_service::save_provider(
                    &mut settings_store,
                    &secrets,
                    &mut provider,
                    (clears_existing_api_key || !api_key.is_empty()).then_some(api_key.as_str()),
                )?;
                Ok(changed)
            })();
            let result = changed.map(|_| AiProviderSaveTaskResult {
                store: settings_store.clone(),
                provider,
                editor_revision,
            });

            Ok((
                result?,
                SettingsPublication::Settings(Box::new(settings_store)),
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = commit.result().await;
            if let Some(window_handle) = notification_window {
                let result = std::rc::Rc::new(std::cell::RefCell::new(Some(result)));
                let result_for_window = result.clone();
                let this_for_window = this.clone();
                let update_result = window_handle.update(cx, move |_, window, cx| {
                    let Some(result) = result_for_window.borrow_mut().take() else {
                        return;
                    };
                    if let Err(error) = this_for_window.update(cx, move |this, cx| {
                        this.finish_ai_provider_save_operation(result, window, cx);
                    }) {
                        log::debug!("failed to apply AI provider save result in window: {error:?}");
                    }
                });

                if let Err(error) = update_result {
                    log::debug!("failed to access active window for AI provider save: {error:?}");
                    if let Some(result) = result.borrow_mut().take()
                        && let Err(error) = this.update(cx, move |this, cx| {
                            this.finish_ai_provider_save_operation_without_window(result, cx);
                        })
                    {
                        log::debug!(
                            "failed to apply AI provider save result without window: {error:?}"
                        );
                    }
                }
            } else if let Err(error) = this.update(cx, move |this, cx| {
                this.finish_ai_provider_save_operation_without_window(result, cx);
            }) {
                log::debug!(
                    "failed to apply AI provider save result without active window: {error:?}"
                );
            }
        })
        .detach();
    }

    fn spawn_ai_provider_api_key_load(&mut self, provider_id: String, cx: &mut Context<Self>) {
        let editor_revision = self.ai_provider_editor_revision;
        let notification_window = cx.active_window();
        let secrets = self.secrets.clone();
        let provider_id_for_worker = provider_id.clone();
        self.ai_provider_api_key_load_in_progress = Some(provider_id.clone());
        cx.notify();
        let load = crate::ui::application::persistence::read(cx, move || {
            secrets
                .get(&provider_id_for_worker, SecretKind::AiProviderApiKey)
                .map(|v| v.map(zeroize::Zeroizing::new))
        });
        let task_id = self.next_ai_provider_api_key_load_task_id;
        self.next_ai_provider_api_key_load_task_id =
            self.next_ai_provider_api_key_load_task_id.wrapping_add(1);
        let task = cx.spawn(async move |this, cx| {
            let result = AiProviderApiKeyLoadTaskResult {
                editor_revision,
                provider_id,
                api_key: load
                    .result()
                    .await
                    .map(|v| v.map(|mut key| std::mem::take(&mut *key))),
            };
            if let Some(window_handle) = notification_window {
                let result = std::rc::Rc::new(std::cell::RefCell::new(Some(result)));
                let result_for_window = result.clone();
                let this_for_window = this.clone();
                let update_result = window_handle.update(cx, move |_, window, cx| {
                    let Some(result) = result_for_window.borrow_mut().take() else {
                        return;
                    };
                    if let Err(error) = this_for_window.update(cx, move |this, cx| {
                        this.finish_ai_provider_api_key_load_in_window(
                            Some(task_id),
                            result,
                            window,
                            cx,
                        );
                    }) {
                        log::debug!(
                            "failed to apply AI provider key load result in window: {error:?}"
                        );
                    }
                });

                if let Err(error) = update_result {
                    log::debug!(
                        "failed to access active window for AI provider key load: {error:?}"
                    );
                    if let Some(result) = result.borrow_mut().take()
                        && let Err(error) = this.update(cx, move |this, cx| {
                            this.finish_ai_provider_api_key_load(Some(task_id), result, cx);
                        })
                    {
                        log::debug!(
                            "failed to apply AI provider key load result without window: {error:?}"
                        );
                    }
                }
            } else if let Err(error) = this.update(cx, move |this, cx| {
                this.finish_ai_provider_api_key_load(Some(task_id), result, cx);
            }) {
                log::debug!(
                    "failed to apply AI provider key load result without active window: {error:?}"
                );
            }
        });
        self.ai_provider_api_key_load_tasks.insert(task_id, task);
    }

    fn finish_ai_provider_api_key_load_in_window(
        &mut self,
        task_id: Option<u64>,
        result: AiProviderApiKeyLoadTaskResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remove_ai_provider_api_key_load_task(task_id);
        if !self.ai_provider_api_key_load_matches_current_editor(
            result.editor_revision,
            &result.provider_id,
        ) {
            return;
        }

        self.ai_provider_api_key_load_in_progress = None;
        if self.local_vault_status == LocalVaultStatus::Locked
            || !self
                .forms
                .ai_provider_api_key_input
                .read(cx)
                .value()
                .is_empty()
        {
            cx.notify();
            return;
        }
        match result.api_key {
            Ok(Some(api_key)) => {
                self.ai_provider_key_loaded = true;
                if let Some(editor) = &mut self.ai_editor {
                    editor.key = zeroize::Zeroizing::new(api_key.clone());
                }
                set_input_value(&self.forms.ai_provider_api_key_input, api_key, window, cx);
            }
            Ok(None) => {
                set_input_value(&self.forms.ai_provider_api_key_input, "", window, cx);
            }
            Err(error) => {
                set_input_value(&self.forms.ai_provider_api_key_input, "", window, cx);
                self.notify_ai_provider_secret_load_failed(window, &error, cx);
            }
        }
        cx.notify();
    }

    fn finish_ai_provider_api_key_load(
        &mut self,
        task_id: Option<u64>,
        result: AiProviderApiKeyLoadTaskResult,
        cx: &mut Context<Self>,
    ) {
        self.remove_ai_provider_api_key_load_task(task_id);
        if !self.ai_provider_api_key_load_matches_current_editor(
            result.editor_revision,
            &result.provider_id,
        ) {
            return;
        }

        self.ai_provider_api_key_load_in_progress = None;
        if let Err(error) = result.api_key {
            cx.emit(AppCommand::Feedback(error.to_string()));
        }
        cx.notify();
    }

    fn remove_ai_provider_api_key_load_task(&mut self, task_id: Option<u64>) {
        if let Some(task_id) = task_id {
            self.ai_provider_api_key_load_tasks.remove(&task_id);
        }
    }

    fn ai_provider_api_key_load_matches_current_editor(
        &self,
        editor_revision: u64,
        provider_id: &str,
    ) -> bool {
        editor_revision == self.ai_provider_editor_revision
            && self.ai_editor.is_some()
            && self.editing_ai_provider_id.as_deref() == Some(provider_id)
            && self.ai_provider_api_key_load_in_progress.as_deref() == Some(provider_id)
    }

    pub(in crate::ui) fn delete_ai_provider(
        &mut self,
        provider_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.local_vault_status == LocalVaultStatus::Locked {
            self.notify_ai_provider_validation_failure(
                ValidationFailure::required(i18n::string(
                    "settings.sync.vault.access_required_error.message",
                )),
                window,
                cx,
            );
            return;
        }

        self.ai_provider_save_in_progress = true;
        cx.notify();
        let mut store = self.settings_store.clone();
        let secrets = self.secrets.clone();
        let id = provider_id.clone();
        let revision = self.ai_provider_editor_revision;
        self.persistence
            .submit(cx, move || {
                let result =
                    miaominal_services::provider_service::delete_provider(&mut store, &secrets, id);
                Ok((
                    (store.clone(), result?),
                    SettingsPublication::Settings(Box::new(store)),
                ))
            })
            .in_window(self, window, cx, move |owner, result, window, cx| {
                owner.ai_provider_save_in_progress = false;
                cx.notify();
                let (store, removed) = match result {
                    Ok(v) => v,
                    Err(error) => {
                        owner.notify_ai_provider_save_failed(window, &error, cx);
                        return;
                    }
                };
                owner.settings_store =
                    crate::ui::application::persistence::effective_store(cx, store);
                if owner.ai_provider_editor_revision != revision {
                    return;
                }
                owner.secret_visibility.set_visible(
                    SecretRevealTarget::AiProviderApiKey(provider_id.clone()),
                    false,
                );
                if owner.editing_ai_provider_id.as_deref() == Some(provider_id.as_str()) {
                    owner.editing_ai_provider_id = None;
                    set_input_value(&owner.forms.ai_provider_api_key_input, "", window, cx);
                    owner.dismiss_ai_editor(cx);
                }

                if removed {
                    let message =
                        i18n::string("settings.ai_providers.notifications.deleted_message");
                    crate::ui::components::notifications::push_app_notification(
                        window,
                        success_notification(
                            i18n::string("settings.ai_providers.notifications.deleted_title"),
                            message.clone(),
                        ),
                        cx,
                    );
                    cx.emit(AppCommand::Feedback(message));
                }
                cx.notify();
            });
    }

    fn dismiss_ai_editor(&mut self, cx: &mut Context<Self>) {
        self.ai_provider_editor_revision = self.ai_provider_editor_revision.wrapping_add(1);
        self.ai_provider_api_key_load_tasks.clear();
        self.ai_provider_api_key_load_in_progress = None;
        self.ai_editor = None;
        self.editing_ai_provider_id = None;
        self.ai_provider_key_loaded = false;
        self.reset_provider_test(cx);
    }

    fn clear_ai_provider_api_key_visibility(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.secret_visibility.clear_ai_provider_visibility();
        set_input_masked(
            &self.forms.ai_provider_api_key_input,
            true,
            false,
            window,
            cx,
        );
    }

    fn set_ai_provider_api_key_visibility(
        &mut self,
        provider_id: &str,
        visible: bool,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.secret_visibility.set_visible(
            SecretRevealTarget::AiProviderApiKey(provider_id.to_string()),
            visible,
        );
        set_input_masked(
            &self.forms.ai_provider_api_key_input,
            !visible,
            focus,
            window,
            cx,
        );
    }

    fn notify_ai_provider_validation_failure(
        &mut self,
        failure: ValidationFailure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let message = failure.message;
        crate::ui::components::notifications::push_app_notification(
            window,
            validation_notification(failure.kind, message.clone()),
            cx,
        );
        cx.emit(AppCommand::Feedback(message));
        cx.notify();
    }

    fn notify_ai_provider_secret_load_failed(
        &mut self,
        window: &mut Window,
        error: &anyhow::Error,
        cx: &mut Context<Self>,
    ) {
        let message = error.to_string();
        crate::ui::components::notifications::push_app_notification(
            window,
            error_notification(
                i18n::string("settings.sync.vault.notifications.failed_title"),
                message.clone(),
            ),
            cx,
        );
        cx.emit(AppCommand::Feedback(message));
        cx.notify();
    }

    fn ai_provider_save_failed_message(error: &anyhow::Error) -> String {
        i18n::string_args(
            "settings.sync.save_feedback.failed_message",
            &[
                (
                    "field",
                    &i18n::string("settings.ai_providers.api_key.label"),
                ),
                ("error", &error.to_string()),
            ],
        )
    }

    fn notify_ai_provider_save_failed(
        &mut self,
        window: &mut Window,
        error: &anyhow::Error,
        cx: &mut Context<Self>,
    ) {
        let message = Self::ai_provider_save_failed_message(error);
        crate::ui::components::notifications::push_app_notification(
            window,
            error_notification(
                i18n::string("settings.sync.save_feedback.failed_title"),
                message.clone(),
            ),
            cx,
        );
        cx.emit(AppCommand::Feedback(message));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::contracts::catalog::CatalogReader;
    use crate::ui::contracts::overlay::OverlaySnapshot;
    use crate::ui::contracts::proxies::{ProxyCommitOperation, ProxyCommitter};
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;
    use miaominal_core::profile::SessionProfile;
    use miaominal_secrets::{CredentialStore, LockedCredentialBackend};
    use miaominal_settings::SshBridgeConfig;
    use miaominal_ssh::SshBridgeEndpoint;
    use miaominal_storage::{BridgeAuditLog, BridgeSecuritySettingsStore, KnownHostsStore};
    use miaominal_sync::SyncConfigStore;
    use std::rc::Rc;

    struct EmptyCatalog;
    impl CatalogReader for EmptyCatalog {
        fn profiles(&self) -> Vec<SessionProfile> {
            Vec::new()
        }
        fn profile(&self, _: &str) -> Option<SessionProfile> {
            None
        }
        fn proxies(&self) -> Vec<ProxyProfile> {
            Vec::new()
        }
    }
    struct UnusedProxyCommitter;
    impl ProxyCommitter for UnusedProxyCommitter {
        fn commit(
            &self,
            _: &mut App,
            _: ProxyCommitOperation,
        ) -> crate::ui::application::persistence::Commit<Vec<ProxyProfile>> {
            crate::ui::application::persistence::Commit::ready((|| {
                anyhow::bail!("the AI editor must not write proxy data")
            })())
        }
    }

    fn test_settings_args(
        root: &std::path::Path,
        runtime: &tokio::runtime::Runtime,
        settings_store: SettingsStore,
        persistence: SettingsPersistencePort,
    ) -> SettingsControllerArgs {
        let bridge = SshBridgeService::new_with_stores(
            runtime.handle().clone(),
            SshBridgeEndpoint::derive(root).unwrap(),
            SshBridgeEndpoint::instance_id(root).unwrap(),
            root.join("bridge_known_hosts"),
            SshBridgeConfig::default(),
            SecretStore::new_locked_vault(),
            KnownHostsStore::with_path(root.join("known_hosts")),
            BridgeSecuritySettingsStore::open(&root.join("settings.toml"))
                .map_err(|error| format!("{error:#}")),
            BridgeAuditLog::open(&root.join("bridge_audit.log"))
                .map_err(|error| format!("{error:#}")),
        );
        SettingsControllerArgs {
            runtime: runtime.handle().clone(),
            proxy_store: None,
            proxies: Vec::new(),
            settings_store,
            secrets: SecretStore::new_locked_vault(),
            sync_engine: SyncEngine {
                config_store: SyncConfigStore::with_credentials(
                    root.join("sync.toml"),
                    SyncConfig::default(),
                    CredentialStore::with_backend("settings-ui-test", LockedCredentialBackend),
                ),
                last_capability_report: None,
            },
            local_vault_status: LocalVaultStatus::Disabled,
            open_ssh_integration_service: OpenSshIntegrationService::new(
                bridge.clone(),
                root.join("ssh"),
                SshBridgeEndpoint::instance_id(root).unwrap(),
            ),
            ssh_bridge_service: bridge,
            sync_executor: None,
            auto_sync: miaominal_services::AutoSyncSnapshot {
                capability: Default::default(),
                capability_notice_id: None,
                updated_config: None,
                revision: 0,
                enabled: false,
                phase: miaominal_services::AutoSyncPhase::Disabled,
                message: None,
                last_result: None,
                last_result_id: None,
                dirty: false,
                retry_at_unix: None,
                intervention: None,
            },
            proxy_commit: ProxyCommitPort::new(UnusedProxyCommitter),
            auto_sync_control: AutoSyncControlPort::new(|_, _, _| false, |_| {}),
            persistence,
        }
    }

    #[test]
    fn discovery_notification_counts_models_and_suggests_available_actions() {
        let ids = vec!["a".to_owned(), "b".to_owned()];
        let models: Vec<_> = ids
            .iter()
            .map(|id| AiModelConfig {
                id: id.clone(),
                ..Default::default()
            })
            .collect();
        let found = models_fetched_notification(&ids, &models[..1]);
        assert!(found.title.contains('2'));
        assert_eq!(
            found.message,
            i18n::string("settings.ai_providers.notifications.choose")
        );
        assert_eq!(
            models_fetched_notification(&ids, &models).message,
            i18n::string("settings.ai_providers.notifications.all_added")
        );
        assert_eq!(
            models_fetched_notification(&[], &models).message,
            i18n::string("settings.ai_providers.notifications.empty")
        );
    }

    #[gpui_kit::test]
    async fn durable_save_publishes_latest_settings_after_its_window_and_owner_close(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let settings_path = directory.path().join("settings.toml");
        let mut store = SettingsStore::load_with_path(settings_path.clone()).unwrap();
        let mut initial = store.settings().clone();
        initial.mark_current_onboarding_completed();
        store.replace(initial).unwrap();
        let published = cx.new(|_| store.clone());
        let publication_count = Rc::new(std::cell::Cell::new(0));
        let persistence = SettingsPersistencePort::new({
            let published = published.downgrade();
            let publication_count = publication_count.clone();
            move |snapshot, cx| {
                published.upgrade().unwrap().update(cx, |store, cx| {
                    let SettingsPublication::Settings(saved) = snapshot else {
                        panic!()
                    };
                    *store = saved.as_ref().clone();
                    publication_count.set(publication_count.get() + 1);
                    cx.notify();
                });
            }
        });
        let args = test_settings_args(directory.path(), &runtime, store.clone(), persistence);
        let mut provider = AiProviderConfig::new(AiProviderKind::OpenAi);
        provider.id = "after-window-close".into();
        provider.name = "Saved after closing".into();
        let draft = AiProviderSaveDraft::new(provider, String::new(), false);

        // Prevent the durable worker from committing until the submitting window and owner
        // are dropped. Release the guard before running the test executor's receiver task.
        let sync_guard = miaominal_secrets::lock_sync_data();
        let closed_owner = {
            let mut owner = None;
            let (handle, harness) = crate::ui::windowing::open_test_window(
                gpui_kit::WindowOptions::default(),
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
                    settings.update(cx, |settings, cx| {
                        settings.spawn_ai_provider_save_operation(draft, cx);
                    });
                    owner = Some(settings.downgrade());
                    cx.new(|_| AiEditorHarness {
                        owner: settings,
                        retained: None,
                    })
                },
            );
            cx.update(|cx| {
                handle
                    .update(cx, |_, window, _| window.remove_window())
                    .unwrap();
                drop(harness);
            });
            owner.unwrap()
        };
        assert!(closed_owner.upgrade().is_none());
        assert!(store.update(|settings| settings.recent_connections_count = 3));
        drop(sync_guard);

        cx.condition(&published, |store, _| {
            store
                .settings()
                .ai_providers
                .iter()
                .any(|provider| provider.id == "after-window-close")
        })
        .await;
        published.read_with(cx, |store, _| {
            assert_eq!(store.settings().recent_connections_count, 3);
        });
        assert_eq!(publication_count.get(), 1);
        assert!(closed_owner.upgrade().is_none());
    }

    struct AiEditorHarness {
        owner: Entity<SettingsController>,
        retained: Option<OverlaySnapshot>,
    }
    impl Render for AiEditorHarness {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().children(
                self.retained
                    .as_ref()
                    .map(|surface| surface.render(None, 700., cx)),
            )
        }
    }

    #[gpui_kit::test]
    fn delayed_api_key_load_and_retained_cancel_cannot_touch_replacement_editor(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let mut settings_store = SettingsStore::load_with_path(root.join("settings.toml")).unwrap();
        let mut settings = settings_store.settings().clone();
        settings.mark_current_onboarding_completed();
        settings.ai_providers = ["alpha", "bravo"]
            .into_iter()
            .map(|id| {
                let mut provider = AiProviderConfig::new(AiProviderKind::OpenAi);
                provider.id = id.into();
                provider.name = id.into();
                provider
            })
            .collect();
        settings_store.replace(settings).unwrap();
        let bridge = SshBridgeService::new_with_stores(
            runtime.handle().clone(),
            SshBridgeEndpoint::derive(root).unwrap(),
            SshBridgeEndpoint::instance_id(root).unwrap(),
            root.join("bridge_known_hosts"),
            SshBridgeConfig::default(),
            SecretStore::new_locked_vault(),
            KnownHostsStore::with_path(root.join("known_hosts")),
            BridgeSecuritySettingsStore::open(&root.join("settings.toml"))
                .map_err(|error| format!("{error:#}")),
            BridgeAuditLog::open(&root.join("bridge_audit.log"))
                .map_err(|error| format!("{error:#}")),
        );
        let sync_engine = SyncEngine {
            config_store: SyncConfigStore::with_credentials(
                root.join("sync.toml"),
                SyncConfig::default(),
                CredentialStore::with_backend("settings-ui-test", LockedCredentialBackend),
            ),
            last_capability_report: None,
        };
        let args = SettingsControllerArgs {
            runtime: runtime.handle().clone(),
            proxy_store: None,
            proxies: Vec::new(),
            settings_store,
            secrets: SecretStore::new_locked_vault(),
            sync_engine,
            local_vault_status: LocalVaultStatus::Disabled,
            open_ssh_integration_service: OpenSshIntegrationService::new(
                bridge.clone(),
                root.join("ssh"),
                SshBridgeEndpoint::instance_id(root).unwrap(),
            ),
            ssh_bridge_service: bridge,
            sync_executor: None,
            auto_sync: miaominal_services::AutoSyncSnapshot {
                capability: Default::default(),
                capability_notice_id: None,
                updated_config: None,
                revision: 0,
                enabled: false,
                phase: miaominal_services::AutoSyncPhase::Disabled,
                message: None,
                last_result: None,
                last_result_id: None,
                dirty: false,
                retry_at_unix: None,
                intervention: None,
            },
            proxy_commit: ProxyCommitPort::new(UnusedProxyCommitter),
            auto_sync_control: AutoSyncControlPort::new(|_, _, _| false, |_| {}),
            persistence: SettingsPersistencePort::new(|_, _| {}),
        };
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let owner = cx.new(|cx| {
                SettingsController::new(
                    args,
                    CatalogQueryPort::new(Rc::new(EmptyCatalog)),
                    window,
                    cx,
                )
            });
            owner.update(cx, |owner, cx| {
                owner.edit_ai_provider("alpha".into(), window, cx).unwrap();
                set_input_value(
                    &owner.forms.ai_provider_api_key_input,
                    "alpha draft",
                    window,
                    cx,
                );
            });
            owner.update(cx, |owner, cx| {
                owner.request_ai_leave(window, cx, |_, _, _| {})
            });
            let retained = owner.read(cx).overlay_snapshots(owner.clone(), cx).pop();
            assert!(retained.is_some());
            AiEditorHarness { owner, retained }
        });
        let owner = view.read_with(cx, |view, _| view.owner.clone());
        let (old_revision, old_input) = owner.read_with(cx, |owner, _| {
            (
                owner.ai_provider_editor_revision,
                owner.forms.ai_provider_api_key_input.clone(),
            )
        });
        cx.update(|window, cx| {
            owner.update(cx, |owner, cx| {
                owner.edit_ai_provider("bravo".into(), window, cx).unwrap();
                set_input_value(
                    &owner.forms.ai_provider_api_key_input,
                    "bravo draft",
                    window,
                    cx,
                );
                owner.ai_provider_api_key_load_in_progress = Some("bravo".into());
                owner.finish_ai_provider_api_key_load_in_window(
                    None,
                    AiProviderApiKeyLoadTaskResult {
                        editor_revision: old_revision,
                        provider_id: "alpha".into(),
                        api_key: Ok(Some("late secret".into())),
                    },
                    window,
                    cx,
                );
                assert_eq!(
                    owner.forms.ai_provider_api_key_input.read(cx).value(),
                    "bravo draft"
                );
                assert_eq!(
                    owner.ai_provider_api_key_load_in_progress.as_deref(),
                    Some("bravo")
                );
                assert_eq!(old_input.read(cx).value(), "alpha draft");
                assert_ne!(
                    old_input.entity_id(),
                    owner.forms.ai_provider_api_key_input.entity_id()
                );
            })
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.click("ai-provider-popup-cancel", cx);
            let owner = owner.read(cx);
            assert!(owner.ai_editor.is_some());
            assert_eq!(owner.editing_ai_provider_id.as_deref(), Some("bravo"));
            assert_eq!(
                owner.forms.ai_provider_api_key_input.read(cx).value(),
                "bravo draft"
            );
        });
    }

    #[test]
    fn token_limit_suffixes_are_decimal_and_checked() {
        let parse = |value: &str| {
            parse_optional_ai_provider_positive_u64(
                value,
                "settings.ai_providers.validation.max_tokens_range",
            )
        };
        assert_eq!(parse("922K").unwrap(), Some(922_000));
        assert_eq!(parse("1.25m").unwrap(), Some(1_250_000));
        for bad in ["0K", "-3", "1.2", "1.0001K", "18446744073709551616M"] {
            assert!(parse(bad).is_err());
        }
    }

    #[test]
    fn parse_optional_ai_provider_positive_u64_rejects_zero() {
        assert!(
            parse_optional_ai_provider_positive_u64(
                "0",
                "settings.ai_providers.validation.max_tokens_range",
            )
            .is_err()
        );
        assert_eq!(
            parse_optional_ai_provider_positive_u64(
                "42",
                "settings.ai_providers.validation.max_tokens_range",
            )
            .unwrap(),
            Some(42)
        );
        assert_eq!(
            parse_optional_ai_provider_positive_u64(
                "   ",
                "settings.ai_providers.validation.max_tokens_range",
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn custom_provider_requires_valid_url_and_models_but_not_a_key() {
        let validate = |kind, url: &str, ids: &str| {
            let mut models = Vec::new();
            append_model_ids(&mut models, ids);
            SettingsController::validate_ai_provider_save_draft(
                None,
                kind,
                "Relay".into(),
                models,
                url.into(),
                String::new(),
            )
        };
        for url in [
            "",
            "localhost:8080",
            "http://",
            "https://bad host",
            "http://user@server",
        ] {
            assert!(validate(AiProviderKind::Custom, url, "a").is_err());
        }
        for kind in [AiProviderKind::Custom, AiProviderKind::CustomAnthropic] {
            let url = "http://localhost:8080/v1/";
            assert!(validate(kind, url, " , ").is_err());
            let draft = validate(kind, url, " a, b，a ").unwrap();
            assert!(!draft.requires_vault_unlock());
            let (p, key, _, _, clears) = draft.into_parts();
            assert_eq!(p.models.len(), 2);
            assert_eq!(p.model, "a");
            assert_eq!(p.temperature, None);
            assert!(!p.has_api_key && key.is_empty() && !clears);
        }
        assert!(validate(AiProviderKind::OpenAi, "https://example.com/v1", "a").is_err());
    }

    #[test]
    fn clearing_api_key_on_existing_custom_provider_marks_secret_deletion() {
        let mut existing = AiProviderConfig::new(AiProviderKind::Custom);
        existing.has_api_key = true;
        existing.enabled = false;
        let draft = SettingsController::validate_ai_provider_save_draft(
            Some(existing),
            AiProviderKind::Custom,
            "Local".into(),
            vec![AiModelConfig {
                id: "a".into(),
                ..Default::default()
            }],
            "http://localhost:8000/v1".into(),
            String::new(),
        )
        .unwrap();
        assert!(draft.requires_vault_unlock());
        let (provider, _, _, requires_existing, clears) = draft.into_parts();
        assert!(requires_existing && clears);
        assert!(!provider.enabled && !provider.has_api_key);
    }

    #[gpui_kit::test]
    async fn custom_provider_uses_independent_model_limits(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let settings_store =
            SettingsStore::load_with_path(directory.path().join("settings.toml")).unwrap();
        let args = test_settings_args(
            directory.path(),
            &runtime,
            settings_store,
            SettingsPersistencePort::new(|_, _| {}),
        );

        let (view, cx) = cx.add_window_view(move |window, cx| {
            let owner = cx.new(|cx| {
                SettingsController::new(
                    args,
                    CatalogQueryPort::new(Rc::new(EmptyCatalog)),
                    window,
                    cx,
                )
            });
            AiEditorHarness {
                owner,
                retained: None,
            }
        });
        let owner = view.read_with(cx, |view, _| view.owner.clone());

        cx.update(|window, cx| {
            owner.update(cx, |owner, cx| {
                owner.start_new_ai_provider(window, cx);
                assert!(
                    owner
                        .forms
                        .ai_provider_name_input
                        .read(cx)
                        .value()
                        .is_empty()
                );
                assert!(owner.forms.ai_models.is_empty());
                set_input_value(&owner.forms.ai_provider_model_input, "a,b", window, cx);
                owner.add_ai_models(window, cx);
                owner.edit_ai_model("b", window, cx);
                set_input_value(
                    &owner.forms.ai_provider_max_tokens_input,
                    "1024",
                    window,
                    cx,
                );
                owner.edit_ai_model("a", window, cx);
                assert!(
                    owner
                        .forms
                        .ai_provider_max_tokens_input
                        .read(cx)
                        .value()
                        .is_empty()
                );
                owner.edit_ai_model("b", window, cx);
                assert_eq!(
                    owner.forms.ai_provider_max_tokens_input.read(cx).value(),
                    "1024"
                );
                set_input_value(&owner.forms.ai_provider_name_input, "Local", window, cx);
                set_input_value(
                    &owner.forms.ai_provider_base_url_input,
                    "http://localhost:8080/v1",
                    window,
                    cx,
                );
                owner.forms.ai_protocol = WireProtocol::Anthropic;
                set_input_value(
                    &owner.forms.ai_provider_context_window_input,
                    "0",
                    window,
                    cx,
                );
                assert!(owner.ai_provider_save_draft(cx).is_err());
                set_input_value(
                    &owner.forms.ai_provider_context_window_input,
                    "8192",
                    window,
                    cx,
                );
                set_input_value(&owner.forms.ai_alias, "Friendly", window, cx);
                set_textarea_value(&owner.forms.ai_system, "First\nSecond", window, cx);
                owner.forms.ai_models[1].vision = Some(false);
                owner.forms.ai_models[1].reasoning_levels = Some(vec![]);
                // Saving without pressing Add must keep the pending model too.
                set_input_value(&owner.forms.ai_provider_model_input, "c", window, cx);
                let (mut saved, ..) = owner.ai_provider_save_draft(cx).unwrap().into_parts();
                assert_eq!(saved.kind, AiProviderKind::CustomAnthropic);
                assert_eq!(saved.model_ids().collect::<Vec<_>>(), ["a", "b", "c"]);
                assert_eq!((saved.max_tokens, saved.context_window), (None, None));
                assert!(saved.select_model("b"));
                assert_eq!(
                    (saved.max_tokens, saved.context_window),
                    (Some(1024), Some(8192))
                );
                assert_eq!(saved.models[1].display_name.as_deref(), Some("Friendly"));
                assert_eq!(
                    saved.models[1].system_prompt.as_deref(),
                    Some("First\nSecond")
                );
                assert_eq!(saved.models[1].vision, Some(false));
                assert_eq!(saved.models[1].reasoning_levels, Some(vec![]));
                owner.reset_model(window, cx);
                assert_eq!(
                    owner.draft_models(cx).unwrap()[1],
                    AiModelConfig {
                        id: "b".into(),
                        ..Default::default()
                    }
                );
                let editor = owner.ai_editor.as_mut().unwrap();
                editor.tests.insert("b".into(), TestStatus::Running);
                owner.reset_provider_test(cx);
                assert_eq!(
                    owner.ai_editor.as_ref().unwrap().tests["b"],
                    TestStatus::Cancelled
                );
                owner.remove_ai_model("b", cx);
                assert!(owner.forms.ai_editing_model.is_none());
                assert_eq!(owner.forms.ai_models.len(), 1);
            });
        });
    }
}
