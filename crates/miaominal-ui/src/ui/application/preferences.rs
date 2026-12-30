//! A preview is the last durable snapshot plus all outstanding field assignments.
//! Never copy an entire window's (possibly stale) preferences over the disk document.
use super::*;
use miaominal_settings::AppSettings;
use std::{sync::Arc, time::Duration};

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
            if old
                .ai_providers
                .iter()
                .any(|p| p.id == provider.id && p.reasoning_effort != provider.reasoning_effort)
            {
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
    fn delay(&self) -> Duration {
        Duration::from_millis(
            self.0
                .iter()
                .map(|(key, _)| match key.as_str() {
                    "font_fallbacks" => 300,
                    "seed_color" | "local_sftp_hidden_columns" | "remote_sftp_hidden_columns" => {
                        200
                    }
                    "interface_font_size" | "terminal_font_size" | "line_height" => 150,
                    _ => 0,
                })
                .max()
                .unwrap_or_default(),
        )
    }
}
#[derive(Default)]
pub(super) struct Preferences {
    pending: SettingsPatch,
    sent: std::collections::VecDeque<SettingsPatch>,
    first: Option<Instant>,
    timer: Option<gpui_kit::Task<()>>,
    failed: SettingsPatch,
}
impl Preferences {
    pub(super) fn effective(&self, committed: &SettingsStore) -> SettingsStore {
        let mut store = committed.clone();
        if !self.sent.is_empty() || !self.pending.0.is_empty() {
            store.preview(|s| {
                for patch in &self.sent {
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
        store.preview(|s| patch.apply(s));
        miaominal_settings::install(store.settings().clone());
        let mut writer = store.clone();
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
        let delay = patch.delay();
        let prefs = &mut app.preferences;
        prefs
            .failed
            .0
            .retain(|(k, _)| !patch.0.iter().any(|(key, _)| key == k));
        prefs.pending.merge(patch);
        let elapsed = prefs.first.get_or_insert_with(Instant::now).elapsed();
        let delay = delay.min(Duration::from_secs(1).saturating_sub(elapsed));
        prefs.timer = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let _ = this.update(cx, |app, cx| app.flush_preferences(cx));
        }));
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
        self.preferences.first = None;
        let patch = std::mem::take(&mut self.preferences.pending);
        if patch.0.is_empty() {
            return;
        }
        self.preferences.sent.push_back(patch.clone());
        let mut store = self.settings_store.clone();
        let state = cx.entity().downgrade();
        self.persistence.submit(
            cx,
            false,
            move || {
                store.update_unpublished(|s| patch.apply(s))?;
                Ok(store)
            },
            move |result, cx| {
                state.update(cx, move |app, cx| {
                    let before = app.preferences.effective(&app.settings_store);
                    let mut submitted = app
                        .preferences
                        .sent
                        .pop_front()
                        .expect("ordered preference completion");
                    if let Ok(store) = &result {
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
                    } else {
                        submitted.0.retain(|(k, _)| {
                            !app.preferences
                                .sent
                                .iter()
                                .chain([&app.preferences.pending])
                                .any(|p| p.0.iter().any(|(key, _)| key == k))
                        });
                        app.preferences.failed.merge(submitted);
                        persistence::warning("persistence.failed", cx);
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
        let failed = std::mem::take(&mut self.preferences.failed);
        self.preferences.pending.merge(failed);
        self.flush_preferences(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert_eq!(pending.delay(), Duration::from_millis(300));
        let mut disk = base;
        disk.terminal_font_size = 21.;
        pending.apply(&mut disk);
        assert_eq!(disk.terminal_font_size, 21.);
        assert_eq!(disk.font_fallbacks, ["font 99"]);
    }
}
