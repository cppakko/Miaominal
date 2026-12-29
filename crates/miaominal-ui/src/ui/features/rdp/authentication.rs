//! Window overlays own focus and shortcuts. The session owns each one-shot reply.
use super::*;
use crate::ui::components::{
    BasicDialogActionTone,
    animation::{render_basic_dialog, render_bottom_popup},
    authentication_field, basic_dialog_action_button, bottom_popup_panel,
    host_key_prompt::fingerprint_body,
    overlay_target::OverlayTarget,
};
use crate::ui::contracts::overlay::OverlaySnapshot;
use miaominal_services::embedded_rdp::{CertificateIssue, CertificatePrompt};

pub(super) enum Prompt {
    Password,
    Certificate(CertificatePrompt),
}

impl Desktop {
    pub(super) fn hide_password(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.password.read(cx).presentation().is_masked() {
            self.password
                .update(cx, |field, cx| field.set_masked(true, window, cx));
        }
    }

    pub(super) fn ask_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_password(window, cx);
        self.prompt = Some(Prompt::Password);
        cx.emit(DesktopEvent::Status(tr("rdp.credentials_label")));
        if self.active && self.workspace.is_none() {
            window.focus(&self.password.focus_handle(cx), cx);
        }
        cx.notify();
    }

    pub(super) fn take_prompt(&mut self, cx: &mut Context<Self>) -> Option<Prompt> {
        if self.workspace.is_some()
            && let Some(snapshot) = self.prompt_overlay(cx.entity(), cx)
        {
            cx.emit(DesktopEvent::OverlayDismissed(snapshot));
        }
        self.prompt.take()
    }

    fn accept_certificate(&mut self, cx: &mut Context<Self>) {
        if let Some(Prompt::Certificate(prompt)) = self.take_prompt(cx) {
            prompt.accept_once();
            cx.emit(DesktopEvent::Status(step_text(Stage::Verifying)));
            cx.notify();
        }
    }

    pub(in crate::ui) fn needs_attention(&self) -> bool {
        self.prompt.is_some()
    }

    pub(in crate::ui) fn prompt_overlay(
        &self,
        entity: Entity<Self>,
        cx: &App,
    ) -> Option<OverlaySnapshot> {
        let prompt = self.prompt.as_ref()?;
        let generation = self.generation;
        let target = OverlayTarget::new(entity, move |desktop| {
            desktop.active && desktop.generation == generation && desktop.prompt.is_some()
        });
        let cancel = target.clone();
        let dismiss = move |window: &mut Window, cx: &mut App| {
            cancel.update(cx, |view, cx| view.disconnect(window, cx));
        };
        let id = self.tab_id();
        Some(match prompt {
            Prompt::Password => {
                let profile = self.profile.as_ref()?;
                let user = self.user.clone();
                let password = self.password.clone();
                let focus = if user.read(cx).value().trim().is_empty() {
                    user.focus_handle(cx)
                } else {
                    password.focus_handle(cx)
                };
                let title = string_args("rdp.desktop.sign_in", &[("target", &profile.name)]);
                let summary = self.summary(cx);
                let submit = target.clone();
                OverlaySnapshot::new(
                    format!("rdp-password-{id}"),
                    generation,
                    move |exit, _, _| {
                        let cancel = target.clone();
                        let connect = target.clone();
                        let fields = v_flex()
                            .w_full()
                            .gap_4()
                            .child(authentication_field(
                                tr("placeholders.host_editor.username"),
                                &user,
                                false,
                            ))
                            .child(authentication_field(
                                tr("placeholders.host_editor.password"),
                                &password,
                                true,
                            ));
                        let actions = h_flex()
                            .gap_2()
                            .justify_end()
                            .child(
                                basic_dialog_action_button(
                                    "rdp-password-cancel",
                                    tr("dialogs.common.cancel"),
                                    BasicDialogActionTone::Default,
                                )
                                .on_click(move |_, window, cx| {
                                    cancel.update(cx, |view, cx| view.disconnect(window, cx));
                                }),
                            )
                            .child(
                                basic_dialog_action_button(
                                    "rdp-password-submit",
                                    tr("rdp.connect"),
                                    BasicDialogActionTone::Default,
                                )
                                .on_click(move |_, window, cx| {
                                    connect.update(cx, |view, cx| view.connect(window, cx));
                                }),
                            );
                        render_basic_dialog(
                            "rdp-password",
                            title.clone(),
                            Some(summary.clone()),
                            Some(fields.into_any_element()),
                            actions.into_any_element(),
                            exit,
                        )
                    },
                    dismiss,
                )
                .with_keyboard_focus(focus)
                .with_submit(move |window, cx| {
                    submit.update(cx, |view, cx| view.connect(window, cx));
                })
            }
            Prompt::Certificate(prompt) => {
                let endpoint = prompt.endpoint.clone();
                let fingerprint = prompt.fingerprint.clone();
                let issue = tr(match prompt.issue {
                    CertificateIssue::UnknownIssuer => "rdp.desktop.unknown_issuer",
                    CertificateIssue::CaAsServer => "rdp.desktop.ca_as_server",
                    CertificateIssue::NameMismatch => "rdp.desktop.name_mismatch",
                    CertificateIssue::Expired => "rdp.desktop.expired",
                    CertificateIssue::NotYetValid => "rdp.desktop.not_yet_valid",
                });
                // No default submit action. Enter must never approve a certificate.
                OverlaySnapshot::new(
                    format!("rdp-certificate-{id}"),
                    generation,
                    move |exit, height, _| {
                        let reject = target.clone();
                        let accept = target.clone();
                        let actions = h_flex()
                            .w_full()
                            .justify_end()
                            .gap_3()
                            .child(
                                basic_dialog_action_button(
                                    "rdp-certificate-reject",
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
                                    "rdp-certificate-once",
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
                            format!("rdp-certificate-{id}"),
                            exit,
                            |_, _| {},
                        )
                    },
                    dismiss,
                )
            }
        })
    }
}
