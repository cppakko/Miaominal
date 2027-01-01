//! Native shell_preview scenes, rendered by the real controller with isolated data.
use super::*;
use miaominal_agent::{
    engine::{AgentEvent, ApprovalRequest},
    policy::AgentRiskLevel,
    transcript::*,
};
impl AgentController {
    pub(in crate::ui) fn load_fixture(&mut self, scene: &str, width: f32, cx: &mut Context<Self>) {
        let workspace = matches!(scene, "agent-workspace" | "agent-review");
        self.preview = !workspace;
        self.set_panel_width(width);
        self.set_panel_open(!workspace);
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
        let referenced = scene == "agent-references";
        if referenced || scene == "agent-history" {
            self.branches.insert("1".into());
        }
        if scene == "agent-terminal" {
            self.runtime.get_mut().foreground.include_output = Some(true);
            let preview = self.terminal_preview(
                miaominal_agent::toolkit::TerminalSnapshot {
                    target: "Cloud API".into(),
                    cwd: Some("/srv/api".into()),
                    tail: "$ curl -I http://127.0.0.1:3001\nHTTP/1.1 200 OK".into(),
                    ..Default::default()
                },
                &SessionAgentExecutionContext {
                    profile_id: "fixture".into(),
                    exec_mode: AgentExecMode::ExecChannel,
                    terminal_tab_id: None,
                },
                cx,
            );
            self.runtime.get_mut().foreground.context_preview = Some(preview);
        }
        let state = &mut self.runtime.get_mut().foreground;
        state.panel_view = ChatPanelView::Conversation;
        state.context_usage = Some((21820, 128000));
        state.title = Some(self.chat_sessions[0].title.clone());
        if workspace || matches!(scene, "agent-chat" | "agent-edit") {
            state.session_id = Some("0".into());
        } else if referenced {
            state.session_id = Some("1".into());
        }
        self.model_picker = false;
        state.selection = Some(miaominal_settings::ModelSelection {
            provider_id: "fixture".into(),
            model_id: "gpt-5.4".into(),
            reasoning_effort: None,
        });
        if scene == "agent-blank" {
            state.title = None;
            return;
        }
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
                targets: if workspace {
                    vec!["prod-gateway-01".into(), "Cloud API".into()]
                } else {
                    vec!["Cloud API".into()]
                },
                scope: vec!["fixture".into()],
                ..Default::default()
            });
            state.apply_committed_item(item, false);
        };
        push(ItemKind::UserMessage {
            text: if referenced {
                "?".into()
            } else {
                "部署后一直报 502，帮我看看原因。".into()
            },
            attachments: vec![],
            targets: if workspace {
                vec!["prod-gateway-01".into(), "Cloud API".into()]
            } else if scene == "agent-edit" {
                vec!["生产环境 · Web".into()]
            } else if referenced {
                vec!["prod-gateway-01".into()]
            } else {
                vec![]
            },
            context: None,
        });
        if workspace || matches!(scene, "agent-steps" | "agent-steps-open" | "agent-thought") {
            for text in [
                "核对部署时间。",
                "检查网关的上游地址。",
                "查看服务监听端口。",
            ] {
                push(ItemKind::Reasoning {
                    text: text.into(),
                    signature: None,
                    redacted: None,
                    completion_id: "1".into(),
                    replay: miaominal_agent::model::ReasoningReplay::Never,
                    duration_ms: Some(420),
                });
            }
        }
        let patch = "--- nginx.conf\n+++ nginx.conf\n@@ -1,3 +1,3 @@\n location / {\n-    proxy_pass http://127.0.0.1:3000;\n+    proxy_pass http://127.0.0.1:3001;\n }\n";
        for (id, cmd) in [("1", "nginx -T"), ("2", "ss -lntp")] {
            if matches!(
                scene,
                "agent-chat"
                    | "agent-edit"
                    | "agent-references"
                    | "agent-provider"
                    | "agent-terminal"
            ) {
                break;
            }
            if workspace && id == "2" {
                push(ItemKind::AssistantText {text:"**网关还在转发到旧端口。**\n\nCloud API 已切换到 `3001`，网关的 Nginx 配置仍指向 `3000`。建议先修改这一行，再检查配置。".into(),completion_id:"2".into()});
            }
            let diff = (workspace || scene == "agent-diff") && id == "2";
            let approval = (workspace || scene == "agent-approval") && id == "2";
            let failed =
                matches!(scene, "agent-recovery" | "agent-steps" | "agent-steps-open") && id == "2";
            let name = if diff { "apply_patch" } else { "shell" };
            let cmd = if failed {
                "curl -I http://127.0.0.1:3001"
            } else if approval {
                "systemctl reload nginx"
            } else {
                cmd
            };
            let args = if diff {
                serde_json::json!({"patch":patch,"base_dir":"/etc/nginx"})
            } else {
                serde_json::json!({"command":cmd,"target":if workspace {"prod-gateway-01"} else {"Cloud API"}})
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
                status: if failed {
                    ToolResultStatus::Failed
                } else {
                    ToolResultStatus::Ok
                },
                model_text: output.into(),
                display: if diff {
                    ToolDisplay::Diff {
                        path: "nginx.conf".into(),
                        diff: patch.into(),
                    }
                } else {
                    ToolDisplay::Shell {
                        target: Some(
                            if workspace {
                                "prod-gateway-01"
                            } else {
                                "Cloud API"
                            }
                            .into(),
                        ),
                        command: cmd.into(),
                        exit_code: Some(if failed { 7 } else { 0 }),
                        stdout: if failed { String::new() } else { output.into() },
                        stderr: if failed {
                            "curl: (7) Connection refused".into()
                        } else {
                            String::new()
                        },
                        timed_out: false,
                        truncated: false,
                        duration_ms: if id == "1" { 1200 } else { 600 },
                    }
                },
                elided: false,
            });
        }
        match scene {
            "agent-references" => push(ItemKind::AssistantText {text:"要检查这台主机的哪一项？可以先查看服务状态，或分析最近的错误日志。".into(),completion_id:"1".into()}),
            "agent-provider" | "agent-terminal" => {},
            "agent-chat" => push(ItemKind::AssistantText {text:"502 表示网关没有收到上游服务的有效响应。\n\n可以先核对两处配置。\n\n- 应用实际监听的端口\n- Nginx 的 `proxy_pass` 地址\n\n如果刚部署过，优先检查端口是否发生变化。".into(),completion_id:"1".into()}),
            "agent-workspace" | "agent-review" => {
                state.apply_engine_event(AgentEvent::ApprovalRequested(ApprovalRequest {
                    call_id:"2".into(),
                    tool:"apply_patch".into(),
                    target:"prod-gateway-01".into(),
                    reason:"修正 Nginx 上游端口".into(),
                    risk:AgentRiskLevel::L2ServiceImpacting,
                    summary:"/etc/nginx/nginx.conf".into(),
                    editable:None,
                    grant_prefix:None,
                }));
                state.engine_busy = true;
            }
            "agent-approval" => {
                state.apply_engine_event(AgentEvent::ApprovalRequested(ApprovalRequest {
                    call_id:"2".into(),
                    tool:"shell".into(),
                    target:"Cloud API".into(),
                    reason:"重新加载服务配置".into(),
                    risk:AgentRiskLevel::L2ServiceImpacting,
                    summary:"systemctl reload nginx".into(),
                    editable:Some("systemctl reload nginx".into()),
                    grant_prefix:None,
                }));
            }
            "agent-diff"=>state.toggle_tool_call_expanded("2"),
            "agent-recovery"=>{
                push(ItemKind::Notice{level:NoticeLevel::Error,text:"连接中断，请先检查主机状态。".into()});
                state.toggle_tool_call_expanded("2");
            },
            _=>push(ItemKind::AssistantText{text:"**Nginx 还在转发到旧端口。**\n\n应用已改用 `3001`，Nginx 仍在访问 `3000`。先验证新端口能否正常响应。\n\n```bash\ncurl -I http://127.0.0.1:3001\n```".into(),completion_id:"3".into()})
        }
        if matches!(scene, "agent-diff" | "agent-recovery") {
            state.folds.insert("turn".into(), true);
        }
        if scene == "agent-approval" {
            state.engine_busy = true;
        }
        self.release_conversation_view(cx);
        self.ensure_conversation_view(cx);
    }
}
