//! Native shell_preview scenes, rendered by the real controller with isolated data.
use super::*;
use miaominal_agent::{
    engine::{AgentEvent, ApprovalRequest},
    policy::AgentRiskLevel,
    transcript::*,
};
impl AgentController {
    pub(in crate::ui) fn load_fixture(&mut self, scene: &str, width: f32, cx: &mut Context<Self>) {
        self.preview = true;
        self.set_panel_width(width);
        self.set_panel_open(true);
        let now = now_unix();
        self.chat_sessions = [
            "排查部署后的 502",
            "检查磁盘空间",
            "查看 Nginx 配置",
            "确认系统版本",
        ]
        .iter()
        .enumerate()
        .map(|(i, t)| ChatSessionRecord {
            id: i.to_string(),
            title: t.to_string(),
            created_at: now,
            updated_at: now - [0, 86400, 259200, 864000][i],
        })
        .collect();
        let state = &mut self.runtime.get_mut().foreground;
        state.panel_view = ChatPanelView::Conversation;
        state.title = Some(self.chat_sessions[0].title.clone());
        state.selection = Some(miaominal_settings::ModelSelection {
            provider_id: "fixture".into(),
            model_id: "gpt-5.4".into(),
            reasoning_effort: None,
        });
        if scene == "agent-history" {
            state.panel_view = ChatPanelView::SessionList;
            return;
        }
        let mut push = |kind| {
            let mut item = Item::new("turn", kind);
            item.meta = Some(TurnMetadata {
                model: Some(ModelSnapshot {
                    requested: "gpt-5.4".into(),
                    display_name: "GPT-5.4".into(),
                    provider: "OpenAI".into(),
                    ..Default::default()
                }),
                targets: vec!["Cloud API".into()],
                ..Default::default()
            });
            state.apply_committed_item(item, false);
        };
        push(ItemKind::UserMessage {
            text: "部署后一直报 502，帮我看看原因。".into(),
            attachments: vec![],
            targets: vec![],
            context: None,
        });
        let patch = "--- nginx.conf\n+++ nginx.conf\n@@ -1,3 +1,3 @@\n location / {\n-    proxy_pass http://127.0.0.1:3000;\n+    proxy_pass http://127.0.0.1:3001;\n }\n";
        for (id, cmd) in [("1", "nginx -T"), ("2", "ss -lntp")] {
            if scene == "agent-chat" {
                break;
            }
            let diff = scene == "agent-diff" && id == "2";
            let approval = scene == "agent-approval" && id == "2";
            let name = if diff { "apply_patch" } else { "shell" };
            let cmd = if approval {
                "systemctl reload nginx"
            } else {
                cmd
            };
            let args = if diff {
                serde_json::json!({"patch":patch,"base_dir":"/etc/nginx"})
            } else {
                serde_json::json!({"command":cmd,"target":"Cloud API"})
            };
            push(ItemKind::ToolCall {
                call_id: id.into(),
                name: name.into(),
                arguments: args.to_string(),
                completion_id: id.into(),
            });
            if approval {
                break;
            }
            let output = if id == "1" {
                "proxy_pass http://127.0.0.1:3000;"
            } else {
                "LISTEN 127.0.0.1:3001"
            };
            push(ItemKind::ToolResult {
                call_id: id.into(),
                name: name.into(),
                status: ToolResultStatus::Ok,
                model_text: output.into(),
                display: if diff {
                    ToolDisplay::Diff {
                        path: "nginx.conf".into(),
                        diff: patch.into(),
                    }
                } else {
                    ToolDisplay::Shell {
                        target: Some("Cloud API".into()),
                        command: cmd.into(),
                        exit_code: Some(0),
                        stdout: output.into(),
                        stderr: String::new(),
                        timed_out: false,
                        truncated: false,
                        duration_ms: if id == "1" { 1200 } else { 600 },
                    }
                },
                elided: false,
            });
        }
        match scene{
 "agent-approval"=>{state.apply_engine_event(AgentEvent::ApprovalRequested(ApprovalRequest{call_id:"2".into(),tool:"shell".into(),target:"Cloud API".into(),reason:"重新加载服务配置".into(),risk:AgentRiskLevel::L2ServiceImpacting,summary:"systemctl reload nginx".into(),editable:Some("systemctl reload nginx".into()),grant_prefix:None}));}
 "agent-diff"=>state.toggle_tool_call_expanded("2"),
 "agent-recovery"=>push(ItemKind::Notice{level:NoticeLevel::Error,text:"连接中断，请先检查主机状态。".into()}),
 _=>push(ItemKind::AssistantText{text:"**Nginx 还在转发到旧端口。**\n\n应用已改用 `3001`，Nginx 仍在访问 `3000`。先验证新端口能否正常响应。\n\n```bash\ncurl -I http://127.0.0.1:3001\n```".into(),completion_id:"3".into()})
 }
        self.release_conversation_view(cx);
        self.ensure_conversation_view(cx);
    }
}
