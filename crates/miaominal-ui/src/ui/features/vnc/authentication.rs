//! Prompt callbacks are bound both to an attempt and to one question within it.
//! Each challenge owns fresh inputs so an exiting dialog cannot read a later reply.
use super::*;
use crate::ui::{
    components::{
        BasicDialogActionTone,
        animation::{render_basic_dialog, render_bottom_popup},
        authentication_field, basic_dialog_action_button, bottom_popup_panel,
        host_key_prompt::{fingerprint_body, render_host_key_prompt},
        overlay_target::OverlayTarget,
    },
    contracts::overlay::OverlaySnapshot,
};
use gpui_kit::component::Sizable as _;
use miaominal_services::embedded_vnc::CertificateIssue;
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
            Prompt::Password(_) | Prompt::ArdCredentials { .. } => "vnc.enter_password",
            Prompt::Certificate(_) => "rdp.desktop.verify_certificate",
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
        let mut new_input = |masked, default: Option<String>| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).masked(masked);
                if let Some(value) = default {
                    state = state.default_value(value);
                }
                state
            })
        };
        let inputs = match &request {
            Prompt::Password(_) => vec![new_input(true, None)],
            Prompt::ArdCredentials {
                default_username, ..
            } => vec![
                new_input(false, Some(default_username.clone())),
                new_input(true, None),
            ],
            Prompt::KeyboardInteractive(request, _) => request
                .challenge
                .prompts
                .iter()
                .map(|p| new_input(!p.echo, None))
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
            request, inputs, ..
        }) = &self.prompt
        {
            match request {
                Prompt::Password(_) => {
                    for input in inputs {
                        input.update(cx, |s, cx| s.set_masked(true, window, cx));
                    }
                }
                Prompt::ArdCredentials { .. } => {
                    if let Some(pass) = inputs.get(1) {
                        pass.update(cx, |s, cx| s.set_masked(true, window, cx));
                    }
                }
                _ => {}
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

    fn accept_certificate(&mut self, cx: &mut Context<Self>) {
        if let Some(Challenge {
            request: Prompt::Certificate(prompt),
            ..
        }) = self.prompt.take()
        {
            prompt.accept_once();
            self.update_status(cx);
            cx.notify();
        }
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
        let mut ard = None;
        let mut answers = Vec::new();
        match &challenge.request {
            Prompt::Confirm(_) => {}
            Prompt::HostKey(..) | Prompt::Certificate(_) => return,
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
            Prompt::ArdCredentials { .. } => {
                let user_input = &challenge.inputs[0];
                let pass_input = &challenge.inputs[1];
                let user = Zeroizing::new(user_input.read(cx).value().trim().to_string());
                let pass = Zeroizing::new(pass_input.read(cx).text().to_string());
                if !(1..=63).contains(&user.len()) || !(1..=63).contains(&pass.len()) {
                    challenge.invalid = true;
                    self.prompt_revision += 1;
                    if user.is_empty() || user.len() > 63 {
                        window.focus(&user_input.focus_handle(cx), cx);
                    } else {
                        window.focus(&pass_input.focus_handle(cx), cx);
                    }
                    self.update_status(cx);
                    cx.notify();
                    return;
                }
                ard = Some((user, pass));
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
            Some(Prompt::ArdCredentials { reply, .. }) => {
                if let Some(pair) = ard {
                    let _ = reply.send(pair);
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
            Prompt::Certificate(cert) => {
                let endpoint = cert.endpoint.clone();
                let fingerprint = cert.fingerprint.clone();
                let issue = tr(match cert.issue {
                    CertificateIssue::UnknownIssuer => "rdp.desktop.unknown_issuer",
                    CertificateIssue::CaAsServer => "rdp.desktop.ca_as_server",
                    CertificateIssue::NameMismatch => "rdp.desktop.name_mismatch",
                    CertificateIssue::Expired => "rdp.desktop.expired",
                    CertificateIssue::NotYetValid => "rdp.desktop.not_yet_valid",
                });
                // Enter must never approve an untrusted TLS certificate.
                return Some(OverlaySnapshot::new(
                    key.clone(),
                    revision,
                    move |exit, height, _| {
                        let reject = target.clone();
                        let accept = target.clone();
                        let actions = h_flex()
                            .w_full()
                            .justify_end()
                            .gap_3()
                            .child(
                                basic_dialog_action_button(
                                    "vnc-certificate-reject",
                                    tr("trusted.actions.reject"),
                                    BasicDialogActionTone::Destructive,
                                )
                                .large()
                                .on_click(move |_, window, cx| {
                                    reject.update(cx, |view, cx| view.disconnect(window, cx));
                                }),
                            )
                            .child(
                                basic_dialog_action_button(
                                    "vnc-certificate-once",
                                    tr("trusted.actions.accept_once"),
                                    BasicDialogActionTone::Default,
                                )
                                .large()
                                .on_click(move |_, _, cx| {
                                    accept.update(cx, |view, cx| view.accept_certificate(cx));
                                }),
                            );
                        let body = fingerprint_body(
                            endpoint.clone(),
                            false,
                            [
                                (tr("rdp.desktop.certificate_issue"), issue.as_str()),
                                (
                                    tr("trusted.details.fingerprint_sha256"),
                                    fingerprint.as_str(),
                                ),
                            ],
                        );
                        render_bottom_popup(
                            bottom_popup_panel(
                                tr("rdp.desktop.verify_certificate"),
                                Some(tr("rdp.desktop.certificate_hint")),
                                Some(body),
                                actions.into_any_element(),
                                height,
                            ),
                            key.clone(),
                            exit,
                            |_, _| {},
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
            Prompt::ArdCredentials { .. } => (
                string_args("rdp.desktop.sign_in", &[("target", &profile.endpoint())]),
                if challenge.invalid {
                    tr("vnc.invalid_credentials")
                } else {
                    tr("vnc.ard_hint")
                },
                vec![
                    tr("placeholders.host_editor.username"),
                    tr("placeholders.host_editor.password"),
                ],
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
        let is_password = matches!(challenge.request, Prompt::Password(_));
        let is_ard = matches!(challenge.request, Prompt::ArdCredentials { .. });
        let inputs = challenge.inputs.clone();
        let focus = if is_ard && inputs.first().is_some_and(|u| !u.read(cx).value().trim().is_empty()) {
            inputs.get(1).map(|field| field.focus_handle(cx))
        } else {
            inputs.first().map(|field| field.focus_handle(cx))
        };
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
                        .children(
                            labels
                                .iter()
                                .zip(&inputs)
                                .enumerate()
                                .map(|(idx, (label, input))| {
                                    let revealable = is_password || (is_ard && idx == 1);
                                    authentication_field(label.clone(), input, revealable)
                                }),
                        )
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
