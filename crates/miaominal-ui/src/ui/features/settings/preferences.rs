use super::*;
use crate::ui::contracts::preferences::{AgentPreferencesPort, AgentPreferencesSnapshot};

impl SettingsController {
    pub(in crate::ui) fn agent_preferences_port(entity: &Entity<Self>) -> AgentPreferencesPort {
        let reader = entity.downgrade();
        let provider_writer = entity.downgrade();

        AgentPreferencesPort::new(
            move |cx| {
                let Some(entity) = reader.upgrade() else {
                    return AgentPreferencesSnapshot::default();
                };
                let settings = entity.read(cx).settings();
                AgentPreferencesSnapshot::new(settings.ai_providers.clone())
            },
            move |selection, cx| {
                let _ = provider_writer.update(cx, |owner, cx| {
                    owner.change_preference(cx, |s| {
                        s.last_model_selection = Some(selection.clone())
                    });
                    cx.notify();
                });
            },
        )
    }
}
