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
        self.settings().theme_id
    }

    pub(in crate::ui::features::settings) fn onboarding_seed(&self) -> &str {
        &self.settings().seed_color
    }

    pub(super) fn preview_appearance(
        &mut self,
        mode: Option<ThemeId>,
        seed: Option<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let change = AppearanceChange { mode, seed };
        if !self.change_preference(cx, |s| change.apply(s)) {
            return false;
        }
        miaominal_settings::sync_component_theme(cx);
        cx.refresh_windows();
        cx.notify();
        true
    }
}
