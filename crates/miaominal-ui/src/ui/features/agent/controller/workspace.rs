use super::*;
use miaominal_agent::transcript::{Item, ItemKind};

#[derive(Default)]
pub(in crate::ui::features::agent) struct AgentWorkspace {
    pub active: bool,
    pub collapsed: bool,
    pub drawer: bool,
    pub collapsed_groups: std::collections::HashSet<String>,
    pub archived: std::collections::HashSet<String>,
    pub show_archived: bool,
    pub(super) storage_generation: u64,
}

impl AgentWorkspace {
    pub(super) fn clear_history_state(&mut self) {
        self.collapsed_groups.clear();
        self.archived.clear();
        self.show_archived = false;
        self.storage_generation += 1;
    }
}

pub(super) fn collect_hosts(hosts: &mut Vec<String>, item: &Item) {
    let mut add = |name: &str| {
        let name = name.trim().trim_start_matches('@');
        if !name.is_empty() && !hosts.iter().any(|s| s == name) {
            hosts.push(name.to_owned());
        }
    };
    if let ItemKind::UserMessage { targets, .. } = &item.kind {
        for target in targets {
            add(target);
        }
    }
    if let Some(meta) = &item.meta {
        for target in &meta.targets {
            add(target);
        }
        if let Some(tool) = &meta.tool
            && !matches!(tool.target.as_str(), "local" | "web" | "default")
        {
            add(&tool.target);
        }
    }
}

impl AgentController {
    pub(in crate::ui) fn set_workspace_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.workspace.active == active {
            return;
        }
        self.workspace.drawer = false;
        self.workspace.active = active;
        self.runtime.get_mut().foreground.context_preview = None;
        self.model_picker = false;
        if active {
            self.runtime.get_mut().foreground.unread = false;
            let state = &mut self.runtime.get_mut().foreground;
            if state.panel_view == ChatPanelView::SessionList {
                state.search_query = None;
                state.panel_view = ChatPanelView::Conversation;
            }
            if self.chat_service.is_some() {
                self.refresh_chat_sessions(cx);
                self.load_history_flags(cx);
            }
        }
    }

    pub(in crate::ui::features::agent) fn set_review(
        &mut self,
        index: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.runtime.get_mut().foreground.review = index;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use miaominal_agent::transcript::{ToolExecution, TurnMetadata};

    #[test]
    fn references_and_executions_share_one_host_index_without_scope_data() {
        let mut item = Item::new(
            "turn",
            ItemKind::UserMessage {
                text: "compare".into(),
                context: None,
                attachments: vec![],
                targets: vec!["edge".into(), "@db".into()],
            },
        );
        item.meta = Some(TurnMetadata {
            targets: vec!["@edge".into(), "db".into()],
            scope: vec!["binding".into()],
            tool: Some(ToolExecution {
                target: "web".into(),
                ..Default::default()
            }),
            ..Default::default()
        });
        let mut hosts = vec![];
        collect_hosts(&mut hosts, &item);
        item.meta.as_mut().unwrap().tool.as_mut().unwrap().target = "@cache".into();
        collect_hosts(&mut hosts, &item);
        assert_eq!(hosts, ["edge", "db", "cache"]);
    }
}
