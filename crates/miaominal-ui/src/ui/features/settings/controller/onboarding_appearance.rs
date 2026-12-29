use super::*;
use miaominal_settings::TerminalColorScheme;

#[derive(Clone, Default, PartialEq)]
pub(super) struct AppearanceChange {
    mode: Option<ThemeId>,
    seed: Option<String>,
}

impl AppearanceChange {
    fn apply(&self, settings: &mut AppSettings) {
        if let Some(mode) = self.mode {
            settings.theme_id = mode;
        }
        if let Some(seed) = &self.seed {
            settings.seed_color.clone_from(seed);
        }
        settings.terminal_color_scheme = TerminalColorScheme::ThemeDefault;
    }
}

impl SettingsController {
    pub(in crate::ui::features::settings) fn onboarding_theme(&self) -> ThemeId {
        self.pending_appearance
            .as_ref()
            .and_then(|p| p.mode)
            .unwrap_or(self.settings().theme_id)
    }

    pub(in crate::ui::features::settings) fn onboarding_seed(&self) -> &str {
        self.pending_appearance
            .as_ref()
            .and_then(|p| p.seed.as_deref())
            .unwrap_or(&self.settings().seed_color)
    }

    pub(super) fn preview_appearance(
        &mut self,
        mode: Option<ThemeId>,
        seed: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        if (self.pending_appearance.is_some()
            || self.settings().terminal_color_scheme == TerminalColorScheme::ThemeDefault)
            && mode.is_none_or(|mode| mode == self.onboarding_theme())
            && seed
                .as_ref()
                .is_none_or(|seed| seed.eq_ignore_ascii_case(self.onboarding_seed()))
        {
            return false;
        }
        let mut preview = self.settings().clone();
        let saving = self.pending_appearance.is_some();
        let change = self.pending_appearance.get_or_insert_default();
        if mode.is_some() {
            change.mode = mode;
        }
        if seed.is_some() {
            change.seed = seed;
        }
        change.apply(&mut preview);
        miaominal_settings::install(preview);
        miaominal_settings::sync_component_theme(cx);
        // Notifying the controller reloads persisted settings in the shell.
        // Redraw the preview now, then publish only the final commit.
        cx.refresh_windows();
        if saving {
            return true;
        }

        cx.spawn(async move |this, cx| {
            // One writer per wizard. Clicks during a write replace its successor.
            while let Ok(Some((mut store, change))) = this.read_with(cx, |controller, _| {
                controller
                    .pending_appearance
                    .clone()
                    .map(|change| (controller.settings_store.clone(), change))
            }) {
                let before = store.settings().clone();
                let request = change.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        store.update_unpublished(|settings| request.apply(settings))?;
                        anyhow::Ok(store)
                    })
                    .await;
                let _ = this.update(cx, |controller, cx| {
                    if controller.pending_appearance.as_ref() != Some(&change) {
                        return;
                    }
                    controller.pending_appearance = None;
                    match result {
                        Ok(store)
                            if !miaominal_settings::changed(&before, controller.settings()) =>
                        {
                            controller.settings_store = store;
                        }
                        other => {
                            // Another preference may have changed during the write.
                            if let Err(error) = other {
                                log::warn!("failed to save onboarding appearance: {error:?}");
                            }
                            if let Err(error) = controller.settings_store.reload_from_disk() {
                                log::warn!("failed to reload settings: {error:?}");
                            }
                        }
                    }
                    miaominal_settings::install(controller.settings().clone());
                    miaominal_settings::sync_component_theme(cx);
                    cx.notify();
                });
            }
        })
        .detach();
        true
    }
}
