//! A preview is the last durable snapshot plus all outstanding field assignments.
//! Never copy an entire window's (possibly stale) preferences over the disk document.
use super::*;
use miaominal_settings::AppSettings;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

type Assignment = Arc<dyn Fn(&mut AppSettings) + Send + Sync>;
#[derive(Default, Clone)]
struct SettingsPatch(Vec<(String, Assignment)>);
impl SettingsPatch {
    fn between(old: &AppSettings, new: &AppSettings) -> Self {
        let mut patch = Self::default();
        macro_rules! fields {
            ($($head:ident $(.$tail:ident)?),*) => {$(
                if old.$head$(.$tail)? != new.$head$(.$tail)? {
                    let value=new.$head$(.$tail)?.clone();
                    patch.0.push((stringify!($head$(.$tail)?).into(),Arc::new(move|s|{
                        s.$head$(.$tail)?=value.clone();
                    })));
                }
            )*}
        }
        fields!(
            rdp_client,
            embed_rdp,
            vnc_actual_size,
            vnc_view_only,
            vnc_shortcuts,
            language,
            font_family,
            terminal_font_family,
            font_fallbacks,
            interface_font_size,
            terminal_font_size,
            line_height,
            theme_id,
            seed_color,
            terminal_color_scheme,
            terminal_cursor_style,
            recent_connections_count,
            terminal_right_click_behavior,
            terminal_shift_right_click_context_menu,
            terminal_free_type_mode,
            auto_collect_session_monitoring,
            last_tab_close_behavior,
            window_close_behavior,
            monitor_history_duration,
            local_sftp_hidden_columns,
            remote_sftp_hidden_columns,
            completed_onboarding_version,
            local_vault_auto_lock_duration,
            selected_ai_provider_id,
            agent_mode,
            agent_auto_approve_dangerous,
            web_search.enabled,
            ssh_keepalive_interval_secs,
            ssh_keepalive_max,
            ssh_connect_timeout_secs,
            key_bindings.copy,
            key_bindings.paste,
            key_bindings.search,
            key_bindings.split_right,
            key_bindings.split_down,
            key_bindings.close_pane,
            key_bindings.prev_command,
            key_bindings.next_command,
            key_bindings.next_tab,
            key_bindings.close_tab,
            key_bindings.reopen_tab,
            key_bindings.open_settings
        );
        for provider in &new.ai_providers {
            let Some(previous) = old.ai_providers.iter().find(|p| p.id == provider.id) else {
                continue;
            };
            if previous.enabled != provider.enabled {
                let id = provider.id.clone();
                let enabled = provider.enabled;
                patch.0.push((
                    format!("enabled/{id}"),
                    Arc::new(move |s| {
                        if let Some(p) = s.ai_providers.iter_mut().find(|p| p.id == id) {
                            p.enabled = enabled;
                        }
                    }),
                ));
            }
            if previous.model != provider.model {
                let id = provider.id.clone();
                let model = provider.model.clone();
                patch.0.push((
                    format!("model/{id}"),
                    Arc::new(move |s| {
                        if let Some(p) = s.ai_providers.iter_mut().find(|p| p.id == id) {
                            p.select_model(&model);
                        }
                    }),
                ));
            }
            if previous.reasoning_effort != provider.reasoning_effort {
                let effort = provider.reasoning_effort;
                let id = provider.id.clone();
                patch.0.push((
                    format!("effort/{id}"),
                    Arc::new(move |s| {
                        if let Some(p) = s.ai_providers.iter_mut().find(|p| p.id == id) {
                            p.reasoning_effort = effort
                        }
                    }),
                ));
            }
        }
        patch
    }
    fn merge(&mut self, other: Self) {
        self.0
            .retain(|(key, _)| !other.0.iter().any(|(k, _)| k == key));
        self.0.extend(other.0);
    }
    fn apply(&self, settings: &mut AppSettings) {
        for (_, assign) in &self.0 {
            assign(settings)
        }
    }
}

fn debounce_delay(field: &str) -> Duration {
    Duration::from_millis(match field {
        "font_fallbacks" => 300,
        "seed_color" | "local_sftp_hidden_columns" | "remote_sftp_hidden_columns" => 200,
        "interface_font_size" | "terminal_font_size" | "line_height" => 150,
        _ => 0,
    })
}

#[derive(Default)]
pub(super) struct Preferences {
    pending: SettingsPatch,
    sent: std::collections::VecDeque<(SettingsPatch, Arc<AtomicBool>)>,
    // Each field has its own (maximum deadline, quiet-period deadline). An
    // unrelated toggle must neither postpone nor force a font edit.
    deadlines: std::collections::HashMap<String, (Instant, Instant)>,
    timer: Option<gpui_kit::Task<()>>,
    failed: SettingsPatch,
}
impl Preferences {
    fn stage(&mut self, patch: SettingsPatch, now: Instant) {
        for (key, _) in &patch.0 {
            let (limit, due) = self
                .deadlines
                .entry(key.clone())
                .or_insert((now + Duration::from_secs(1), now));
            *due = (*limit).min(now + debounce_delay(key));
        }
        self.failed
            .0
            .retain(|(k, _)| !patch.0.iter().any(|(key, _)| key == k));
        self.pending.merge(patch);
    }

    fn take_due(&mut self, now: Instant) -> SettingsPatch {
        let (due, pending) = std::mem::take(&mut self.pending.0)
            .into_iter()
            .partition(|(key, _)| self.deadlines[key].1 <= now);
        self.pending.0 = pending;
        self.deadlines.retain(|_, (_, due)| *due > now);
        SettingsPatch(due)
    }

    fn schedule(&mut self, cx: &mut Context<ApplicationState>) {
        self.timer = None;
        let Some(deadline) = self.deadlines.values().map(|(_, due)| *due).min() else {
            return;
        };
        self.timer = Some(cx.spawn(async move |this, cx| {
            let delay = deadline.saturating_duration_since(Instant::now());
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let _ = this.update(cx, |app, cx| {
                let due = app.preferences.take_due(Instant::now().max(deadline));
                app.preferences.schedule(cx);
                app.submit_preferences(due, cx);
            });
        }));
    }

    pub(super) fn effective(&self, committed: &SettingsStore) -> SettingsStore {
        let mut store = committed.clone();
        if !self.sent.is_empty() || !self.pending.0.is_empty() {
            store.preview(|s| {
                for (patch, _) in &self.sent {
                    patch.apply(s)
                }
                self.pending.apply(s)
            });
        }
        store
    }
}
#[derive(Default)]
struct StandaloneWrites(Option<gpui_kit::Task<()>>);
impl Global for StandaloneWrites {}
pub(crate) fn change(
    store: &mut SettingsStore,
    cx: &mut App,
    edit: impl FnOnce(&mut AppSettings),
) -> bool {
    let old = store.settings().clone();
    let mut next = old.clone();
    edit(&mut next);
    let patch = SettingsPatch::between(&old, &next);
    if patch.0.is_empty() {
        return false;
    }
    let Some(application) = cx
        .try_global::<GlobalApplicationState>()
        .map(|a| a.0.clone())
    else {
        // Standalone views (without a shell) still use the GPUI background executor.
        let mut writer = store.clone();
        store.preview(|s| patch.apply(s));
        miaominal_settings::install(store.settings().clone());
        if !cx.has_global::<StandaloneWrites>() {
            cx.set_global(StandaloneWrites::default());
        }
        let previous = cx.global_mut::<StandaloneWrites>().0.take();
        let write = cx.background_executor().spawn(async move {
            if let Some(previous) = previous {
                previous.await;
            }
            if let Err(e) = writer.update_unpublished(|s| patch.apply(s)) {
                log::warn!("preference update failed: {e}")
            }
        });
        cx.global_mut::<StandaloneWrites>().0 = Some(write);
        return true;
    };
    application.update(cx, |app, cx| {
        if app.persistence.suspended() {
            return false;
        }
        let prefs = &mut app.preferences;
        prefs.stage(patch, Instant::now());
        prefs.schedule(cx);
        *store = prefs.effective(&app.settings_store);
        miaominal_settings::install(store.settings().clone());
        app.generations.settings = next_generation(app.generations.settings);
        cx.notify();
        true
    })
}
pub(crate) fn flush(cx: &mut App) {
    if let Some(app) = cx
        .try_global::<GlobalApplicationState>()
        .map(|a| a.0.clone())
    {
        app.update(cx, |app, cx| app.flush_preferences(cx))
    }
}
impl ApplicationState {
    pub(super) fn flush_preferences(&mut self, cx: &mut Context<Self>) {
        self.preferences.timer = None;
        self.preferences.deadlines.clear();
        let patch = std::mem::take(&mut self.preferences.pending);
        self.submit_preferences(patch, cx);
    }
    fn submit_preferences(&mut self, patch: SettingsPatch, cx: &mut Context<Self>) {
        if patch.0.is_empty() {
            return;
        }
        // A later assignment may replace a whole queued patch. Partial overlap
        // must still commit the other fields in their original order.
        for (older, superseded) in &self.preferences.sent {
            if older
                .0
                .iter()
                .all(|(key, _)| patch.0.iter().any(|(k, _)| k == key))
            {
                superseded.store(true, Ordering::Release);
            }
        }
        let superseded = Arc::new(AtomicBool::new(false));
        self.preferences
            .sent
            .push_back((patch.clone(), superseded.clone()));
        let mut store = self.settings_store.clone();
        let state = cx.entity().downgrade();
        self.persistence.submit(
            cx,
            false,
            move || {
                if superseded.load(Ordering::Acquire) {
                    return Ok(None);
                }
                store.update_unpublished(|s| patch.apply(s))?;
                Ok(Some(store))
            },
            move |result, cx| {
                state.update(cx, move |app, cx| {
                    let before = app.preferences.effective(&app.settings_store);
                    let (mut submitted, _) = app
                        .preferences
                        .sent
                        .pop_front()
                        .expect("ordered preference completion");
                    if let Ok(Some(store)) = &result {
                        let lock_changed =
                            app.settings_store.settings().local_vault_auto_lock_duration
                                != store.settings().local_vault_auto_lock_duration;
                        app.settings_store = store.clone();
                        if lock_changed {
                            app.sync_vault_auto_lock_task(cx);
                        }
                        if let Some(auto) = &app.auto_sync {
                            auto.set_settings_store(store.clone());
                        }
                    } else if result.is_err() {
                        submitted.0.retain(|(k, _)| {
                            !app.preferences
                                .sent
                                .iter()
                                .map(|(p, _)| p)
                                .chain([&app.preferences.pending])
                                .any(|p| p.0.iter().any(|(key, _)| key == k))
                        });
                        if !submitted.0.is_empty() {
                            use crate::ui::components::notifications::*;
                            app.preferences.failed.merge(submitted);
                            publish_app_notification(
                                AppNotification::new(
                                    AppNotificationTone::Warning,
                                    AppNotificationPriority::High,
                                    i18n::string("persistence.failed"),
                                    String::new(),
                                )
                                .stable_id("persistence.preferences".to_string())
                                .structured_action(
                                    AppNotificationAction::RetryPreferences,
                                    i18n::string("persistence.retry"),
                                ),
                                cx,
                            );
                        }
                    }
                    let effective = app.preferences.effective(&app.settings_store);
                    if miaominal_settings::changed(before.settings(), effective.settings()) {
                        miaominal_settings::install(effective.settings().clone());
                        app.generations.settings = next_generation(app.generations.settings);
                        cx.notify();
                    }
                    result.map(|_| ())
                })?
            },
        );
    }
    pub(crate) fn preferences_failed(&self) -> bool {
        !self.preferences.failed.0.is_empty()
    }
    pub(crate) fn retry_preferences(&mut self, cx: &mut Context<Self>) {
        if self.persistence.suspended() || !self.preferences_failed() {
            return;
        }
        let failed = std::mem::take(&mut self.preferences.failed);
        self.preferences.pending.merge(failed);
        self.flush_preferences(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn immediate_fields_do_not_reset_the_debounce_or_starve_continuous_edits() {
        let mut prefs = Preferences::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let base = AppSettings::default();
        let mut font = base.clone();
        font.font_fallbacks = vec!["A".into()];
        let mut toggle = base.clone();
        toggle.embed_rdp = Some(true);
        prefs.stage(SettingsPatch::between(&base, &font), start);
        prefs.stage(SettingsPatch::between(&base, &toggle), at(40));
        let due = prefs.take_due(at(40));
        assert_eq!(due.0.len(), 1);
        assert_eq!(due.0[0].0, "embed_rdp");
        for ms in [200, 400, 600, 800, 990] {
            assert!(prefs.take_due(at(ms)).0.is_empty());
            font.font_fallbacks = vec![ms.to_string()];
            prefs.stage(SettingsPatch::between(&base, &font), at(ms));
        }
        let mut saved = base;
        prefs.take_due(at(1000)).apply(&mut saved);
        assert_eq!(saved.font_fallbacks, ["990"]);
        assert!(prefs.deadlines.is_empty());
        assert!(prefs.pending.0.is_empty());
    }

    #[test]
    fn provider_preferences_use_updated_model_limits_and_skip_removed_entries() {
        use miaominal_settings::{AiModelConfig, AiProviderConfig, AiProviderKind};
        let mut provider = AiProviderConfig::new(AiProviderKind::Custom);
        provider.models = ["a", "b"]
            .map(|id| AiModelConfig {
                id: id.into(),
                ..Default::default()
            })
            .into();
        provider.sanitize();
        let mut disk = AppSettings {
            ai_providers: vec![provider],
            ..Default::default()
        };
        let mut edit = disk.clone();
        edit.ai_providers[0].enabled = false;
        assert!(edit.ai_providers[0].select_model("b"));
        let patch = SettingsPatch::between(&disk, &edit);

        disk.ai_providers[0].name = "Edited elsewhere".into();
        disk.ai_providers[0].models[1].context_window = Some(8192);
        patch.apply(&mut disk);
        let saved = &disk.ai_providers[0];
        assert_eq!(saved.name, "Edited elsewhere");
        assert!(!saved.enabled);
        assert_eq!(saved.model, "b");
        assert_eq!(saved.context_window, Some(8192));
        disk.ai_providers.clear();
        patch.apply(&mut disk);
        assert!(disk.ai_providers.is_empty());
    }

    #[test]
    fn pending_updates_rebase_and_coalesce_by_field() {
        let base = AppSettings::default();
        let mut ui = base.clone();
        let mut pending = SettingsPatch::default();
        for i in 0..100 {
            let old = ui.clone();
            ui.font_fallbacks = vec![format!("font {i}")];
            pending.merge(SettingsPatch::between(&old, &ui));
        }
        assert_eq!(pending.0.len(), 1);
        assert_eq!(debounce_delay(&pending.0[0].0), Duration::from_millis(300));
        let mut disk = base;
        disk.terminal_font_size = 21.;
        pending.apply(&mut disk);
        assert_eq!(disk.terminal_font_size, 21.);
        assert_eq!(disk.font_fallbacks, ["font 99"]);
    }
}
