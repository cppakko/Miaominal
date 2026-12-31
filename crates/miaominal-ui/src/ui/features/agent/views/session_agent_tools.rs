use super::super::*;
use super::session_agent_tool_parse::*;
use super::session_agent_tool_ui::*;
use crate::ui::i18n;
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::{
    ElementExt as _,
    diff::{Diff, DiffMode, DiffState},
};

#[cfg(test)]
#[path = "session_agent_patch_tests.rs"]
mod patch_tests;

/// Render the same persisted display payload on live completion and history
/// reload. Argument-only and legacy rows keep their existing parsers.
pub(super) fn render_execution_result(
    tool: &SessionAgentToolCall,
    display: Option<&miaominal_agent::transcript::ToolDisplay>,
    colors: ToolTerminalColors,
) -> Option<AnyElement> {
    use miaominal_agent::transcript::{PlanStatus, ToolDisplay};
    let block = |label: String, text: String, error| {
        render_tool_terminal_block(&tool.id, label, None, text, colors, error)
    };
    let mut body = v_flex().w_full().min_w_0().gap_2().p_2();
    let truncated = match display? {
        ToolDisplay::Shell {
            command,
            exit_code,
            stdout,
            stderr,
            timed_out,
            truncated,
            ..
        } => {
            body = body.child(render_bash_highlighted_command_block(
                &tool.id,
                tool_field_label("command"),
                command,
                colors,
            ));
            let status = if *timed_out {
                i18n::string("agent.flow.timeout")
            } else if let Some(code) = exit_code {
                format!("{} {code}", tool_field_label("exit"))
            } else {
                i18n::string("agent.flow.check_status")
            };
            body = body.child(
                div()
                    .text_size(miaominal_settings::scaled_font_size(12.))
                    .text_color(rgb(if *timed_out || *exit_code != Some(0) {
                        colors.error
                    } else {
                        colors.text_muted
                    }))
                    .child(status),
            );
            if !stdout.is_empty() || stderr.is_empty() {
                body = body.child(block(tool_field_label("stdout"), stdout.clone(), false));
            }
            if !stderr.is_empty() {
                body = body.child(block(tool_field_label("stderr"), stderr.clone(), true));
            }
            *truncated
        }
        ToolDisplay::File {
            path,
            start_line,
            content,
            truncated,
        } => {
            let start = (*start_line).max(1);
            let numbered = content
                .lines()
                .enumerate()
                .map(|(i, line)| format!("{}  {line}", start.saturating_add(i)))
                .collect::<Vec<_>>()
                .join("\n");
            body = body.child(block(path.clone(), numbered, false));
            *truncated
        }
        ToolDisplay::Entries {
            title,
            entries,
            truncated,
        } => {
            let text = if tool.name == "grep" {
                group_matches(&entries.join("\n"))
            } else {
                entries.join("\n")
            };
            body = body.child(block(format!("{title} · {}", entries.len()), text, false));
            *truncated
        }
        ToolDisplay::Plan { items } => {
            for item in items {
                let key = match item.status {
                    PlanStatus::Pending => "agent.flow.pending",
                    PlanStatus::InProgress => "agent.flow.running",
                    PlanStatus::Completed => "agent.flow.done",
                    PlanStatus::Blocked => "agent.flow.blocked",
                    PlanStatus::Skipped => "agent.flow.skipped",
                };
                body = body.child(
                    h_flex()
                        .gap_2()
                        .items_start()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(rgb(if item.status == PlanStatus::Blocked {
                                    colors.error
                                } else {
                                    colors.text_muted
                                }))
                                .child(i18n::string(key)),
                        )
                        .child(div().min_w_0().flex_1().child(item.step.clone())),
                );
            }
            false
        }
        ToolDisplay::Text { title, body: text } => {
            if tool.name == "web_search"
                && let Ok(results) = serde_json::from_str::<Vec<serde_json::Value>>(text)
                && !results.is_empty()
            {
                let primary = miaominal_settings::current_theme().material.roles.primary;
                for (ix, result) in results.iter().enumerate().take(32) {
                    let url = result["url"].as_str().unwrap_or_default().to_owned();
                    let title = result["title"].as_str().unwrap_or_default().to_owned();
                    let snippet = result["snippet"].as_str().unwrap_or_default().to_owned();
                    body = body.child(
                        v_flex()
                            .min_w_0()
                            .gap_1()
                            .child(div().font_weight(FontWeight::MEDIUM).child(title))
                            .child(
                                div()
                                    .id(("agent-source", ix))
                                    .min_w_0()
                                    .text_ellipsis()
                                    .child(url.clone())
                                    .when(valid_source(&url), |row| {
                                        row.cursor_pointer().text_color(rgb(primary)).on_click(
                                            move |_, _, cx| {
                                                cx.stop_propagation();
                                                let _ = open::that(&url);
                                            },
                                        )
                                    }),
                            )
                            .child(div().text_color(rgb(colors.text_muted)).child(snippet)),
                    );
                }
                results.len() > 32
            } else {
                let content = if tool.name == "grep" {
                    group_matches(text)
                } else {
                    text.clone()
                };
                body = body.child(block(title.clone(), content, false));
                false
            }
        }
        ToolDisplay::None if tool_has_result_status(tool) && tool.name != "run_shell" => {
            body = body.child(block(
                tool_field_label("result"),
                tool.confirmation_note.clone()?,
                true,
            ));
            false
        }
        _ => return None,
    };
    if truncated {
        body = body.child(
            div()
                .text_color(rgb(colors.text_muted))
                .child(i18n::string("agent.flow.truncated")),
        );
    }
    Some(body.into_any_element())
}

fn valid_source(url: &str) -> bool {
    if url.contains(['\\', '\u{202e}']) || url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    url.strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .and_then(|s| s.split(['/', '?', '#']).next())
        .is_some_and(|host| !host.is_empty() && !host.contains('@'))
}

fn group_matches(content: &str) -> String {
    // Split on the first :line: pair, preserving drive letters and colons
    // inside the matching text. Keep unparseable lines instead of losing them.
    let mut files = std::collections::BTreeMap::<&str, Vec<&str>>::new();
    for line in content.lines() {
        let split = line.match_indices(':').find_map(|(i, _)| {
            let entry = &line[i + 1..];
            entry.split_once(':')?.0.parse::<usize>().ok()?;
            Some((&line[..i], entry))
        });
        let (path, entry) = split.unwrap_or(("", line));
        files.entry(path).or_default().push(entry);
    }
    files
        .into_iter()
        .map(|(path, lines)| {
            if path.is_empty() {
                lines.join("\n")
            } else {
                format!("{path} · {}\n{}", lines.len(), lines.join("\n"))
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[test]
fn search_details_keep_line_numbers_and_only_link_web_sources() {
    assert_eq!(
        group_matches("a:1:http://a\nb:2:x\na:4:y"),
        "a · 2\n1:http://a\n4:y\n\nb · 1\n2:x"
    );
    assert!(valid_source("https://example.com/path"));
    for invalid in [
        "file:///tmp/test",
        "javascript:alert(1)",
        "https://x@y",
        "http://x\narg",
    ] {
        assert!(!valid_source(invalid));
    }
}

pub(in crate::ui::features::agent) fn render_structured_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
    patch_diff: Option<(Entity<DiffState>, f32)>,
) -> gpui_kit::AnyElement {
    if arguments_are_streaming(tool_call) && tool_call.name != "apply_patch" {
        return render_preparing_tool_body(tool_call, colors);
    }

    match tool_call.name.as_str() {
        "apply_patch" => render_apply_patch_tool_body(tool_call, colors, patch_diff),
        "edit_file" | "write_file" => render_file_change_tool_body(tool_call, colors, patch_diff),
        "read" => render_read_tool_body(tool_call, colors),
        "list" => render_list_tool_body(tool_call, colors),
        "glob" => render_glob_tool_body(tool_call, colors),
        "grep" => render_grep_tool_body(tool_call, colors),
        "start_job" => render_start_job_tool_body(tool_call, colors),
        "list_jobs" => render_list_jobs_tool_body(tool_call, colors),
        "poll_job" => render_poll_job_tool_body(tool_call, colors),
        "stop_job" => render_job_tool_body(tool_call, colors),
        "web_search" => render_web_search_tool_body(tool_call, colors),
        "web_fetch" => render_web_fetch_tool_body(tool_call, colors),
        "workspace_info" => render_workspace_info_tool_body(tool_call, colors),
        "ask_user" => render_ask_user_tool_body(tool_call, colors),
        "approval" => render_approval_tool_body(tool_call, colors),
        _ => render_generic_tool_body(tool_call, colors),
    }
}

pub(in crate::ui::features::agent) fn render_run_shell_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    let command = parse_run_shell_command(&tool_call.arguments)
        .or_else(|| partial_json_string_field(&tool_call.arguments, "command"))
        .unwrap_or_else(|| {
            if arguments_are_streaming(tool_call) {
                tool_placeholder("preparing_command")
            } else {
                tool_placeholder("no_command")
            }
        });
    let result = if tool_has_result_status(tool_call) {
        tool_call
            .confirmation_note
            .as_deref()
            .and_then(parse_run_shell_result)
    } else {
        None
    };
    let result_block = result
        .map(|result| {
            (
                i18n::string_args(
                    "workspace.panel.agent.tool_result.result_with_exit",
                    &[("status", &result.exit_status.to_string())],
                ),
                result.display_text(),
                result.exit_status != 0,
            )
        })
        .or_else(|| {
            tool_display_result(tool_call).map(|result| (tool_field_label("result"), result, false))
        });

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_bash_highlighted_command_block(
            &tool_call.id,
            tool_field_label("command"),
            &command,
            colors,
        ))
        .when_some(result_block, |this, (label, content, error)| {
            this.child(render_tool_terminal_block(
                &tool_call.id,
                label,
                None,
                content,
                colors,
                error,
            ))
        })
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_apply_patch_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
    patch_diff: Option<(Entity<DiffState>, f32)>,
) -> gpui_kit::AnyElement {
    let args = tool_arguments_value(&tool_call.arguments);
    let output = tool_output_value(tool_call);
    let patch = string_field(args.as_ref(), "patch")
        .or_else(|| partial_json_string_field(&tool_call.arguments, "patch"))
        .unwrap_or_else(|| tool_placeholder("preparing_patch"));
    let patch_ready = !patch.trim().is_empty() && patch != tool_placeholder("preparing_patch");
    let base_dir = string_field(args.as_ref(), "base_dir")
        .or_else(|| partial_json_string_field(&tool_call.arguments, "base_dir"))
        .unwrap_or_else(|| ".".to_string());
    let files = patch_paths(&patch);
    let summary = output
        .as_ref()
        .and_then(|value| string_field(Some(value), "summary"))
        .or_else(|| tool_display_result(tool_call))
        .filter(|text| text.trim() != patch.trim());

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_field_grid(
            vec![
                (i18n::string("agent.flow.base_dir"), base_dir),
                (
                    tool_field_label("files"),
                    if files.is_empty() {
                        if patch_ready {
                            tool_placeholder("no_files_detected")
                        } else {
                            tool_placeholder("detecting_files")
                        }
                    } else {
                        files.join(", ")
                    },
                ),
            ],
            colors,
        ))
        .child(if let Some((state, height)) = patch_diff {
            render_patch_review(&tool_call.id, state, height, files.len() > 1)
        } else {
            render_tool_terminal_block(
                &tool_call.id,
                tool_field_label("diff"),
                Some("diff"),
                patch,
                colors,
                false,
            )
        })
        .when_some(
            summary.filter(|summary| !summary.trim().is_empty()),
            |this, summary| {
                this.child(render_tool_terminal_block(
                    &tool_call.id,
                    tool_field_label("patch_output"),
                    Some("diff"),
                    summary,
                    colors,
                    false,
                ))
            },
        )
        .into_any_element()
}

/// Diff owns both scroll axes; the tool card supplies the bounded viewport.
fn render_patch_review(
    tool_id: &str,
    state: Entity<DiffState>,
    height_rem: f32,
    multiple_files: bool,
) -> AnyElement {
    let responsive_state = state.clone();
    div()
        .id(SharedString::from(format!(
            "session-agent-patch-review-{tool_id}"
        )))
        .test_support()
        .w_full()
        .min_w_0()
        .h(gpui_kit::rems(if multiple_files {
            height_rem
        } else {
            (height_rem - 1.6).max(6.)
        }))
        .on_prepaint(move |bounds, window, cx| {
            let mode = if bounds.size.width >= window.rem_size() * 48.0 {
                DiffMode::Split
            } else {
                DiffMode::Unified
            };
            if responsive_state.read(cx).mode() != mode {
                let state = responsive_state.clone();
                window.defer(cx, move |_, cx| {
                    state.update(cx, |state, cx| state.set_mode(mode, cx));
                });
            }
        })
        .child(
            Diff::new(&state)
                .header_visible(multiple_files)
                .soft_wrap(true)
                .size_full()
                .border_0()
                .rounded(px(12.))
                .overflow_hidden(),
        )
        .into_any_element()
}

fn render_file_change_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
    patch_diff: Option<(Entity<DiffState>, f32)>,
) -> AnyElement {
    let Some((state, height)) = patch_diff else {
        return render_generic_tool_body(tool_call, colors);
    };
    let args = tool_arguments_value(&tool_call.arguments);
    let path =
        string_field(args.as_ref(), "path").unwrap_or_else(|| tool_placeholder("unknown_path"));
    let non_completed_note = (tool_call.status != SessionAgentToolStatus::Completed)
        .then_some(tool_call.confirmation_note.as_deref())
        .flatten()
        .map(str::trim)
        .filter(|note| !note.is_empty())
        .map(ToOwned::to_owned);
    let note_label = if tool_call.status == SessionAgentToolStatus::WaitingForConfirmation {
        tool_field_label("approval")
    } else {
        tool_field_label("result")
    };
    let note_is_error = matches!(
        tool_call.status,
        SessionAgentToolStatus::Failed | SessionAgentToolStatus::Rejected
    );
    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_field_grid(
            vec![(tool_field_label("path"), path)],
            colors,
        ))
        .child(render_patch_review(&tool_call.id, state, height, false))
        .when_some(non_completed_note, |this, note| {
            this.child(render_tool_terminal_block(
                &tool_call.id,
                note_label,
                None,
                note,
                colors,
                note_is_error,
            ))
        })
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_read_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    let args = tool_arguments_value(&tool_call.arguments);
    let output = tool_output_value(tool_call);
    let path =
        string_field(args.as_ref(), "path").unwrap_or_else(|| tool_placeholder("unknown_path"));
    let range = match (
        number_field(args.as_ref(), "start_line"),
        number_field(args.as_ref(), "end_line"),
    ) {
        (Some(start), Some(end)) => format!("{start}-{end}"),
        (Some(start), None) => format!("{start}+"),
        _ => tool_placeholder("default_range"),
    };
    let content = output
        .as_ref()
        .and_then(|value| string_field(Some(value), "content"))
        .or_else(|| tool_display_result(tool_call));

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_field_grid(
            vec![
                (tool_field_label("path"), path),
                (tool_field_label("lines"), range),
            ],
            colors,
        ))
        .when_some(content, |this, content| {
            this.child(render_tool_terminal_block(
                &tool_call.id,
                tool_field_label("content"),
                None,
                content,
                colors,
                false,
            ))
        })
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_list_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    let args = tool_arguments_value(&tool_call.arguments);
    let output = tool_output_value(tool_call);
    let path = output
        .as_ref()
        .and_then(|value| string_field(Some(value), "path"))
        .or_else(|| string_field(args.as_ref(), "path"))
        .unwrap_or_else(|| ".".to_string());
    let entries = output
        .as_ref()
        .and_then(|value| value.get("entries"))
        .and_then(serde_json::Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .take(80)
                .filter_map(|entry| {
                    let name = entry.get("name")?.as_str()?;
                    let kind = entry
                        .get("entry_type")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("item");
                    Some(format!("{kind:>9}  {name}"))
                })
                .collect::<Vec<_>>()
                .join("\n")
        });

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_field_grid(
            vec![(tool_field_label("path"), path)],
            colors,
        ))
        .when_some(entries, |this, entries| {
            this.child(render_tool_terminal_block(
                &tool_call.id,
                tool_field_label("entries"),
                None,
                entries,
                colors,
                false,
            ))
        })
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_glob_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    let args = tool_arguments_value(&tool_call.arguments);
    let output = tool_output_value(tool_call);
    let root = string_field(args.as_ref(), "root").unwrap_or_else(|| ".".to_string());
    let pattern =
        string_field(args.as_ref(), "pattern").unwrap_or_else(|| tool_placeholder("pattern"));
    let entries = list_entries_text(output.as_ref());

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_field_grid(
            vec![
                (tool_field_label("root"), root),
                (tool_field_label("pattern"), pattern),
            ],
            colors,
        ))
        .when_some(entries, |this, entries| {
            this.child(render_tool_terminal_block(
                &tool_call.id,
                tool_field_label("results"),
                None,
                entries,
                colors,
                false,
            ))
        })
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_grep_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    let args = tool_arguments_value(&tool_call.arguments);
    let output = tool_output_value(tool_call);
    let root = string_field(args.as_ref(), "root").unwrap_or_else(|| ".".to_string());
    let pattern =
        string_field(args.as_ref(), "pattern").unwrap_or_else(|| tool_placeholder("pattern"));
    let content = output
        .as_ref()
        .and_then(|value| string_field(Some(value), "content"));

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_field_grid(
            vec![
                (tool_field_label("root"), root),
                (tool_field_label("pattern"), pattern),
            ],
            colors,
        ))
        .when_some(content, |this, content| {
            this.child(render_tool_terminal_block(
                &tool_call.id,
                tool_field_label("results"),
                None,
                content,
                colors,
                false,
            ))
        })
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_start_job_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    let args = tool_arguments_value(&tool_call.arguments);
    let output = tool_output_value(tool_call);
    let command =
        string_field(args.as_ref(), "command").unwrap_or_else(|| tool_placeholder("no_command"));
    let cwd = string_field(args.as_ref(), "cwd").unwrap_or_else(|| ".".to_string());
    let mut fields = vec![(tool_field_label("cwd"), cwd)];
    if let Some(job_id) = output
        .as_ref()
        .and_then(|value| value.get("job_id"))
        .map(display_json_value)
    {
        fields.push((tool_field_label("job"), job_id));
    }

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_field_grid(fields, colors))
        .child(render_tool_terminal_block(
            &tool_call.id,
            tool_field_label("command"),
            Some("bash"),
            command,
            colors,
            false,
        ))
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_job_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    let args = tool_arguments_value(&tool_call.arguments);
    let output = tool_output_value(tool_call);
    let job_id = args
        .as_ref()
        .and_then(|value| value.get("job_id"))
        .map(display_json_value)
        .unwrap_or_else(|| tool_placeholder("job"));
    let content = output
        .as_ref()
        .and_then(|value| string_field(Some(value), "content"))
        .or_else(|| tool_display_result(tool_call));

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_field_grid(
            vec![(tool_field_label("job"), job_id)],
            colors,
        ))
        .when_some(content, |this, content| {
            this.child(render_tool_terminal_block(
                &tool_call.id,
                tool_field_label("result"),
                None,
                content,
                colors,
                false,
            ))
        })
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_list_jobs_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    let output = tool_output_value(tool_call);
    let content = output
        .as_ref()
        .and_then(|value| value.get("jobs"))
        .map(display_json_value)
        .or_else(|| tool_display_result(tool_call));

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .when_some(content, |this, content| {
            this.child(render_tool_terminal_block(
                &tool_call.id,
                tool_field_label("jobs"),
                None,
                content,
                colors,
                false,
            ))
        })
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_poll_job_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    let args = tool_arguments_value(&tool_call.arguments);
    let output = tool_output_value(tool_call);
    let result = output.as_ref().and_then(|value| value.get("result"));
    let job_id = args
        .as_ref()
        .and_then(|value| value.get("job_id"))
        .or_else(|| result.and_then(|value| value.get("job_id")))
        .map(display_json_value)
        .unwrap_or_else(|| tool_placeholder("job"));
    let mut fields = vec![(tool_field_label("job"), job_id)];
    if let Some(status) = result.and_then(|value| string_field(Some(value), "status")) {
        fields.push((tool_field_label("status"), status));
    }
    if let Some(exit_status) = result
        .and_then(|value| value.get("exit_status"))
        .filter(|value| !value.is_null())
        .map(display_json_value)
    {
        fields.push((tool_field_label("exit"), exit_status));
    }
    let stdout = result.and_then(|value| string_field(Some(value), "stdout"));
    let stderr = result.and_then(|value| string_field(Some(value), "stderr"));
    let output_truncated = poll_job_output_truncated(result);

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_field_grid(fields, colors))
        .when_some(
            stdout.filter(|text| !text.trim().is_empty()),
            |this, stdout| {
                this.child(render_tool_terminal_block(
                    &tool_call.id,
                    tool_field_label("stdout"),
                    None,
                    stdout,
                    colors,
                    false,
                ))
            },
        )
        .when_some(
            stderr.filter(|text| !text.trim().is_empty()),
            |this, stderr| {
                this.child(render_tool_terminal_block(
                    &tool_call.id,
                    tool_field_label("stderr"),
                    None,
                    stderr,
                    colors,
                    true,
                ))
            },
        )
        .when(output_truncated, |this| {
            this.child(render_tool_terminal_block(
                &tool_call.id,
                tool_field_label("result"),
                None,
                i18n::string("workspace.panel.agent.tool_result.output_truncated"),
                colors,
                false,
            ))
        })
        .when(result.is_none(), |this| {
            this.when_some(tool_display_result(tool_call), |this, content| {
                this.child(render_tool_terminal_block(
                    &tool_call.id,
                    tool_field_label("result"),
                    None,
                    content,
                    colors,
                    false,
                ))
            })
        })
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_web_search_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    let args = tool_arguments_value(&tool_call.arguments);
    let output = tool_output_value(tool_call);
    let query = string_field(args.as_ref(), "query").unwrap_or_else(|| tool_placeholder("query"));
    let results = output
        .as_ref()
        .and_then(|value| value.get("results"))
        .map(display_json_value);

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_field_grid(
            vec![(tool_field_label("query"), query)],
            colors,
        ))
        .when_some(results, |this, results| {
            this.child(render_tool_terminal_block(
                &tool_call.id,
                tool_field_label("results"),
                None,
                results,
                colors,
                false,
            ))
        })
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_web_fetch_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    let args = tool_arguments_value(&tool_call.arguments);
    let output = tool_output_value(tool_call);
    let url = output
        .as_ref()
        .and_then(|value| string_field(Some(value), "url"))
        .or_else(|| string_field(args.as_ref(), "url"))
        .unwrap_or_else(|| tool_placeholder("url"));
    let content = output
        .as_ref()
        .and_then(|value| string_field(Some(value), "content"));

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_field_grid(
            vec![(tool_field_label("url"), url)],
            colors,
        ))
        .when_some(content, |this, content| {
            this.child(render_tool_terminal_block(
                &tool_call.id,
                tool_field_label("content"),
                None,
                content,
                colors,
                false,
            ))
        })
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_workspace_info_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    let output = tool_output_value(tool_call);
    let fields = output
        .as_ref()
        .map(|value| {
            vec![
                (
                    tool_field_label("host"),
                    string_field(Some(value), "host").unwrap_or_default(),
                ),
                (
                    tool_field_label("user"),
                    string_field(Some(value), "user").unwrap_or_default(),
                ),
                (
                    tool_field_label("cwd"),
                    string_field(Some(value), "cwd").unwrap_or_default(),
                ),
                (
                    tool_field_label("shell"),
                    string_field(Some(value), "shell").unwrap_or_default(),
                ),
            ]
        })
        .unwrap_or_else(|| vec![(tool_field_label("status"), pending_or_note(tool_call))]);

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_field_grid(fields, colors))
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_approval_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    let args = tool_arguments_value(&tool_call.arguments);
    let output = tool_output_value(tool_call);
    let message = output
        .as_ref()
        .and_then(|value| string_field(Some(value), "message"))
        .or_else(|| string_field(args.as_ref(), "message"))
        .unwrap_or_else(|| pending_or_note(tool_call));

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_terminal_block(
            &tool_call.id,
            tool_field_label("approval"),
            None,
            message,
            colors,
            false,
        ))
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_ask_user_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    let prompt = parse_ask_user_prompt(tool_call);
    let output = tool_output_value(tool_call);
    let answer = output
        .as_ref()
        .and_then(|value| string_field(Some(value), "answer"));

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_terminal_block(
            &tool_call.id,
            tool_field_label("question"),
            None,
            prompt.message,
            colors,
            false,
        ))
        .when_some(answer, |this, answer| {
            this.child(render_tool_terminal_block(
                &tool_call.id,
                tool_field_label("answer"),
                None,
                answer,
                colors,
                false,
            ))
        })
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_generic_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    if arguments_are_streaming(tool_call) {
        return render_preparing_tool_body(tool_call, colors);
    }

    let args = tool_arguments_value(&tool_call.arguments);
    let fields = args
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .map(|object| {
            object
                .iter()
                .take(8)
                .map(|(key, value)| (title_case_key(key), display_json_value(value)))
                .collect::<Vec<_>>()
        })
        .filter(|fields| !fields.is_empty());
    let result = tool_display_result(tool_call);

    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .when_some(fields, |this, fields| {
            this.child(render_tool_field_grid(fields, colors))
        })
        .when_some(result, |this, result| {
            this.child(render_tool_terminal_block(
                &tool_call.id,
                tool_field_label("result"),
                None,
                result,
                colors,
                false,
            ))
        })
        .into_any_element()
}

pub(in crate::ui::features::agent) fn render_preparing_tool_body(
    tool_call: &crate::ui::features::agent::SessionAgentToolCall,
    colors: ToolTerminalColors,
) -> gpui_kit::AnyElement {
    v_flex()
        .w_full()
        .gap_2()
        .p_2()
        .child(render_tool_terminal_block(
            &tool_call.id,
            tool_field_label("request"),
            None,
            preparing_tool_text(&tool_call.name),
            colors,
            false,
        ))
        .into_any_element()
}

fn tool_field_label(key: &str) -> String {
    match key {
        "answer" => i18n::string("workspace.panel.agent.tool_fields.answer"),
        "approval" => i18n::string("workspace.panel.agent.tool_fields.approval"),
        "base" => i18n::string("workspace.panel.agent.tool_fields.base"),
        "command" => i18n::string("workspace.panel.agent.tool_fields.command"),
        "content" => i18n::string("workspace.panel.agent.tool_fields.content"),
        "cwd" => i18n::string("workspace.panel.agent.tool_fields.cwd"),
        "diff" => i18n::string("workspace.panel.agent.tool_fields.diff"),
        "entries" => i18n::string("workspace.panel.agent.tool_fields.entries"),
        "exit" => i18n::string("workspace.panel.agent.tool_fields.exit"),
        "files" => i18n::string("workspace.panel.agent.tool_fields.files"),
        "host" => i18n::string("workspace.panel.agent.tool_fields.host"),
        "job" => i18n::string("workspace.panel.agent.tool_fields.job"),
        "jobs" => i18n::string("workspace.panel.agent.tool_fields.jobs"),
        "lines" => i18n::string("workspace.panel.agent.tool_fields.lines"),
        "patch_output" => i18n::string("workspace.panel.agent.tool_fields.patch_output"),
        "path" => i18n::string("workspace.panel.agent.tool_fields.path"),
        "pattern" => i18n::string("workspace.panel.agent.tool_fields.pattern"),
        "query" => i18n::string("workspace.panel.agent.tool_fields.query"),
        "question" => i18n::string("workspace.panel.agent.tool_fields.question"),
        "request" => i18n::string("workspace.panel.agent.tool_fields.request"),
        "result" => i18n::string("workspace.panel.agent.tool_fields.result"),
        "results" => i18n::string("workspace.panel.agent.tool_fields.results"),
        "root" => i18n::string("workspace.panel.agent.tool_fields.root"),
        "shell" => i18n::string("workspace.panel.agent.tool_fields.shell"),
        "status" => i18n::string("workspace.panel.agent.tool_fields.status"),
        "stderr" => i18n::string("workspace.panel.agent.tool_fields.stderr"),
        "stdout" => i18n::string("workspace.panel.agent.tool_fields.stdout"),
        "url" => i18n::string("workspace.panel.agent.tool_fields.url"),
        "user" => i18n::string("workspace.panel.agent.tool_fields.user"),
        _ => key.to_string(),
    }
}

fn tool_placeholder(key: &str) -> String {
    match key {
        "default_range" => i18n::string("workspace.panel.agent.tool_placeholders.default_range"),
        "detecting_files" => {
            i18n::string("workspace.panel.agent.tool_placeholders.detecting_files")
        }
        "job" => i18n::string("workspace.panel.agent.tool_placeholders.job"),
        "no_command" => i18n::string("workspace.panel.agent.tool_placeholders.no_command"),
        "no_files_detected" => {
            i18n::string("workspace.panel.agent.tool_placeholders.no_files_detected")
        }
        "pattern" => i18n::string("workspace.panel.agent.tool_placeholders.pattern"),
        "preparing_command" => {
            i18n::string("workspace.panel.agent.tool_placeholders.preparing_command")
        }
        "preparing_patch" => {
            i18n::string("workspace.panel.agent.tool_placeholders.preparing_patch")
        }
        "query" => i18n::string("workspace.panel.agent.tool_placeholders.query"),
        "custom_answer" => i18n::string("workspace.panel.agent.tool_placeholders.custom_answer"),
        "unknown_path" => i18n::string("workspace.panel.agent.tool_placeholders.unknown_path"),
        "url" => i18n::string("workspace.panel.agent.tool_placeholders.url"),
        _ => key.to_string(),
    }
}
