//! Prompt callbacks are bound both to an attempt and to one question within it.
//! Each challenge owns fresh inputs so an exiting dialog cannot read a later reply.
use super::*;
use crate::ui::{
    components::{
        BasicDialogActionTone, animation::render_basic_dialog, authentication_field,
        basic_dialog_action_button, host_key_prompt::render_host_key_prompt,
        overlay_target::OverlayTarget,
    },
    contracts::overlay::OverlaySnapshot,
};
use miaominal_ssh::HostKeyDecision;

pub(super) struct Challenge {
    request: Prompt,
    inputs: Vec<Entity<InputState>>,
    invalid: bool,
}

impl Challenge {
    pub(super) fn ssh_id(&self) -> Option<u64> {
        match &self.request {
            Prompt::HostKey(request, _) => Some(request.request_id),
            Prompt::KeyboardInteractive(request, _) => Some(request.request_id),
            _ => None,
        }
    }

    pub(super) fn label(&self) -> String {
        tr(match self.request {
            Prompt::Confirm(_) => "vnc.confirm",
            Prompt::Password(_) => "vnc.enter_password",
            Prompt::HostKey(..) => "session.status.verify_host_key",
            Prompt::KeyboardInteractive(..) => "vnc.authenticating_ssh",
        })
    }
}

fn consent(target: &DesktopTarget) -> String {
    let mut warnings = Vec::new();
    if !target.loopback() {
        warnings.push(match target.options.connection_mode {
            VncConnectionMode::Direct => string_args(
                "vnc.warning",
                &[("host", &target.host), ("port", &target.port.to_string())],
            ),
            VncConnectionMode::SshTunnel => {
                string_args("vnc.exit_warning", &[("endpoint", &target.endpoint())])
            }
        });
    }
    if !target.options.shared {
        warnings.push(tr("vnc.exclusive_warning"));
    }
    warnings.push(tr("vnc.security"));
    warnings.join("\n\n")
}

impl Desktop {
    pub(super) fn ask(&mut self, request: Prompt, window: &mut Window, cx: &mut Context<Self>) {
        self.release(window, cx);
        self.remove_prompt(window, cx);
        let mut new_input = |masked| cx.new(|cx| InputState::new(window, cx).masked(masked));
        let inputs = match &request {
            Prompt::Password(_) => vec![new_input(true)],
            Prompt::KeyboardInteractive(request, _) => request
                .challenge
                .prompts
                .iter()
                .map(|p| new_input(!p.echo))
                .collect(),
            _ => vec![],
        };
        self.prompt_revision += 1;
        self.prompt = Some(Challenge {
            request,
            inputs,
            invalid: false,
        });
        self.update_status(cx);
        cx.notify();
    }

    pub(super) fn hide_password(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Challenge {
            request: Prompt::Password(_),
            inputs,
            ..
        }) = &self.prompt
        {
            for input in inputs {
                input.update(cx, |s, cx| s.set_masked(true, window, cx));
            }
        }
    }

    pub(super) fn remove_prompt(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Prompt> {
        let challenge = self.prompt.take()?;
        for field in challenge.inputs {
            field.update(cx, |s, cx| s.set_value("", window, cx));
        }
        Some(challenge.request)
    }

    fn decide_host_key(&mut self, decision: HostKeyDecision, cx: &mut Context<Self>) {
        if let Some(Challenge {
            request: Prompt::HostKey(_, reply),
            ..
        }) = self.prompt.take()
        {
            let _ = reply.send(decision);
            self.update_status(cx);
            cx.notify();
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(challenge) = self.prompt.as_mut() else {
            return;
        };
        let mut password = None;
        let mut answers = Vec::new();
        match &challenge.request {
            Prompt::Confirm(_) => {}
            Prompt::HostKey(..) => return,
            Prompt::Password(_) => {
                let input = &challenge.inputs[0];
                let value = Zeroizing::new(input.read(cx).text().to_string());
                if !(1..=8).contains(&value.len()) {
                    challenge.invalid = true;
                    self.prompt_revision += 1;
                    window.focus(&input.focus_handle(cx), cx);
                    self.update_status(cx);
                    cx.notify();
                    return;
                }
                password = Some(value);
            }
            Prompt::KeyboardInteractive(..) => {
                answers = challenge
                    .inputs
                    .iter()
                    .map(|field| field.read(cx).text().to_string())
                    .collect();
            }
        }
        match self.remove_prompt(window, cx) {
            Some(Prompt::Confirm(reply)) => {
                let _ = reply.send(true);
            }
            Some(Prompt::Password(reply)) => {
                if let Some(password) = password {
                    let _ = reply.send(password);
                }
            }
            Some(Prompt::KeyboardInteractive(_, reply)) => {
                let _ = reply.send(answers);
            }
            _ => return,
        }
        self.update_status(cx);
        cx.notify();
    }

    pub(in crate::ui) fn prompt_overlay(
        &self,
        entity: Entity<Self>,
        cx: &App,
    ) -> Option<OverlaySnapshot> {
        let challenge = self.prompt.as_ref()?;
        let profile = self.profile.as_ref()?;
        let generation = self.generation;
        let revision = self.prompt_revision;
        let key = format!("vnc-auth-{:?}", entity.entity_id());
        let target = OverlayTarget::new(entity, move |desktop| {
            desktop.active
                && desktop.current(generation)
                && desktop.prompt_revision == revision
                && desktop.prompt.is_some()
        });
        let cancel = target.clone();
        let dismiss = move |window: &mut Window, cx: &mut App| {
            cancel.update(cx, |view, cx| view.disconnect(window, cx));
        };

        let (title, summary, labels, action) = match &challenge.request {
            Prompt::HostKey(request, _) => {
                let prompt = request.prompt.clone();
                return Some(OverlaySnapshot::new(
                    key.clone(),
                    revision,
                    move |exit, height, _| {
                        let decision_target = target.clone();
                        render_host_key_prompt(
                            move |decision, cx| {
                                decision_target
                                    .update(cx, |view, cx| view.decide_host_key(decision, cx));
                            },
                            &prompt,
                            exit,
                            height,
                            &key,
                        )
                    },
                    dismiss,
                ));
            }
            Prompt::Confirm(_) => (tr("vnc.confirm"), consent(profile), vec![], tr("vnc.allow")),
            Prompt::Password(_) => (
                string_args("rdp.desktop.sign_in", &[("target", &profile.endpoint())]),
                if challenge.invalid {
                    tr("vnc.invalid_password")
                } else {
                    tr("vnc.security")
                },
                vec![tr("vnc.password")],
                tr("rdp.connect"),
            ),
            Prompt::KeyboardInteractive(request, _) => {
                let challenge = &request.challenge;
                let summary = [challenge.name.trim(), challenge.instructions.trim()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                (
                    tr("vnc.authenticating_ssh"),
                    summary,
                    challenge.prompts.iter().map(|p| p.prompt.clone()).collect(),
                    tr("dialogs.common.submit"),
                )
            }
        };
        let confirm = matches!(challenge.request, Prompt::Confirm(_));
        let password = matches!(challenge.request, Prompt::Password(_));
        let inputs = challenge.inputs.clone();
        let focus = inputs.first().map(|field| field.focus_handle(cx));
        let submit = target.clone();
        let mut snapshot = OverlaySnapshot::new(
            key.clone(),
            revision,
            move |exit, _, _| {
                let reject = target.clone();
                let accept = target.clone();
                let fields = (!inputs.is_empty()).then(|| {
                    v_flex()
                        .w_full()
                        .gap_4()
                        .children(labels.iter().zip(&inputs).map(|(label, input)| {
                            authentication_field(label.clone(), input, password)
                        }))
                        .into_any_element()
                });
                let actions = h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        basic_dialog_action_button(
                            "vnc-prompt-cancel",
                            tr("vnc.cancel"),
                            BasicDialogActionTone::Default,
                        )
                        .on_click(move |_, window, cx| {
                            reject.update(cx, |view, cx| view.disconnect(window, cx));
                        }),
                    )
                    .child(
                        basic_dialog_action_button(
                            "vnc-prompt-submit",
                            action.clone(),
                            BasicDialogActionTone::Default,
                        )
                        .on_click(move |_, window, cx| {
                            accept.update(cx, |view, cx| view.submit(window, cx));
                        }),
                    );
                render_basic_dialog(
                    &key,
                    title.clone(),
                    (!summary.is_empty()).then(|| summary.clone()),
                    fields,
                    actions.into_any_element(),
                    exit,
                )
            },
            dismiss,
        );
        // Enter is never an implicit approval for an unencrypted or exclusive connection.
        if !confirm {
            snapshot = snapshot.with_submit(move |window, cx| {
                submit.update(cx, |view, cx| view.submit(window, cx));
            });
        }
        if let Some(focus) = focus {
            snapshot = snapshot.with_keyboard_focus(focus);
        }
        Some(snapshot)
    }
}
