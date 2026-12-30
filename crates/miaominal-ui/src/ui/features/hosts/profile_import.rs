use super::import_labels::{
    localized_profile_import_issue_reason, localized_profile_import_source_label,
};
use crate::ui::components::notifications::{
    ValidationNotificationKind, success_notification, validation_notification, warning_notification,
};
use crate::ui::contracts::commands::AppCommand;
use crate::ui::contracts::settings::{ProfileImportCallback, ProfileImportReport};
use crate::ui::features::hosts::{HostsController, PendingProfileImportResultState};
use crate::ui::i18n;
use gpui_kit::{Context, Window};
use miaominal_core::profile::{ImportSourceKind, ImportedBatch};
use miaominal_services::ImportedProfilesResult;
use miaominal_storage::config_store::import::import_profiles_from_path;
use rfd::AsyncFileDialog;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProfileImportPresentation {
    NoProfiles,
    FailedWithIssues,
    Success,
    PartialSuccess,
}

fn profile_import_presentation(
    imported_count: usize,
    issue_count: usize,
) -> ProfileImportPresentation {
    match (imported_count, issue_count) {
        (0, 0) => ProfileImportPresentation::NoProfiles,
        (0, _) => ProfileImportPresentation::FailedWithIssues,
        (_, 0) => ProfileImportPresentation::Success,
        _ => ProfileImportPresentation::PartialSuccess,
    }
}

fn read_batch(source: ImportSourceKind, path: &Path) -> Result<ImportedBatch, String> {
    if !source.accepts_path(path) {
        return Err(i18n::string_args(
            "settings.connections.import_messages.file_type_mismatch",
            &[("source", &localized_profile_import_source_label(source))],
        ));
    }
    import_profiles_from_path(source, path)
        .map_err(|error| import_error(source, &error.to_string()))
}

fn import_error(source: ImportSourceKind, error: &str) -> String {
    i18n::string_args(
        "settings.connections.import_messages.failed",
        &[
            ("source", &localized_profile_import_source_label(source)),
            ("error", error),
        ],
    )
}

fn no_profiles(source: ImportSourceKind) -> String {
    i18n::string_args(
        "settings.connections.import_messages.no_profiles",
        &[("source", &localized_profile_import_source_label(source))],
    )
}

fn inline_report(
    source: ImportSourceKind,
    file: String,
    names: Vec<String>,
    result: Result<ImportedProfilesResult, String>,
) -> ProfileImportReport {
    let (imported, issues) = match result {
        Err(message) => (0, vec![message]),
        Ok(result) if result.imported_count == 0 && result.issues.is_empty() => {
            (0, vec![no_profiles(source)])
        }
        Ok(result) => (
            result.imported_count,
            result
                .issues
                .iter()
                .map(|issue| {
                    let reason = localized_profile_import_issue_reason(&issue.reason);
                    if issue.entry_name.is_empty() {
                        reason
                    } else {
                        format!("{} · {reason}", issue.entry_name)
                    }
                })
                .collect(),
        ),
    };
    ProfileImportReport {
        file,
        source,
        imported,
        names: names.into_iter().take(imported).collect(),
        issues,
    }
}

impl HostsController {
    pub(in crate::ui) fn import_profiles_from_source(
        &self,
        source: ImportSourceKind,
        callback: Option<ProfileImportCallback>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = build_profile_import_dialog(source, window);
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let Some(file) = dialog.pick_file().await else {
                if let Some(callback) = callback {
                    cx.update(move |cx| callback(None, cx));
                }
                return;
            };
            let path = file.path().to_path_buf();
            let file_name = file.file_name();
            let batch = cx
                .background_executor()
                .spawn(async move { read_batch(source, &path) })
                .await;
            cx.update(move |cx| {
                if let Err(error) = window_handle.update(cx, move |_, window, cx| {
                    let _ = this.update(cx, |controller, cx| {
                        let names = if callback.is_some() {
                            batch
                                .as_ref()
                                .map(|batch| {
                                    batch
                                        .sessions
                                        .iter()
                                        .take(3)
                                        .map(|s| s.name.clone())
                                        .collect()
                                })
                                .unwrap_or_default()
                        } else {
                            Vec::new()
                        };
                        let finish =
                            move |controller: &HostsController,
                                  result,
                                  window: &mut Window,
                                  cx: &mut Context<HostsController>| {
                                if let Some(callback) = callback {
                                    callback(
                                        Some(inline_report(source, file_name, names, result)),
                                        cx,
                                    );
                                    cx.notify();
                                    return;
                                }
                                match result {
                                    Ok(result) => controller
                                        .present_profile_import(source, result, window, cx),
                                    Err(message) => controller
                                        .report_profile_import_validation(message, window, cx),
                                }
                            };
                        match batch {
                            Ok(batch) if batch.sessions.is_empty() => finish(
                                controller,
                                Ok(ImportedProfilesResult {
                                    imported_count: 0,
                                    issues: batch.issues,
                                }),
                                window,
                                cx,
                            ),
                            Ok(batch) => controller.import_profiles(batch, cx).with_window(
                                controller,
                                window,
                                cx,
                                move |owner, result, window, cx| {
                                    let r = result
                                        .map(|(profiles, report)| {
                                            owner.replace_profiles_from_application(profiles);
                                            report
                                        })
                                        .map_err(|e| import_error(source, &e.to_string()));
                                    finish(owner, r, window, cx);
                                },
                            ),
                            Err(e) => finish(controller, Err(e), window, cx),
                        }
                    });
                }) {
                    log::debug!("failed to apply selected profile import file: {error:?}");
                }
            });
        })
        .detach();
    }

    fn present_profile_import(
        &self,
        source: ImportSourceKind,
        result: ImportedProfilesResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ImportedProfilesResult {
            imported_count,
            issues,
        } = result;
        if imported_count == 0 {
            if issues.is_empty() {
                self.report_profile_import_validation(no_profiles(source), window, cx);
            } else {
                cx.emit(AppCommand::Feedback(no_profiles(source)));
                self.set_pending_profile_import_result(Some(PendingProfileImportResultState {
                    source,
                    imported_count,
                    issues,
                }));
                cx.notify();
            }
            return;
        }
        let warning_count = issues.len();
        let imported_count_value = imported_count;
        let imported_count = imported_count_value.to_string();
        let warning_count_text = warning_count.to_string();
        let message = if warning_count == 0 {
            i18n::string_args(
                "settings.connections.import_messages.imported",
                &[
                    ("source", &localized_profile_import_source_label(source)),
                    ("imported", &imported_count),
                ],
            )
        } else {
            i18n::string_args(
                "settings.connections.import_messages.imported_with_warnings",
                &[
                    ("source", &localized_profile_import_source_label(source)),
                    ("imported", &imported_count),
                    ("warnings", &warning_count_text),
                ],
            )
        };
        cx.emit(AppCommand::Feedback(message.clone()));
        let presentation = profile_import_presentation(imported_count_value, warning_count);
        crate::ui::components::notifications::push_app_notification(
            window,
            if matches!(presentation, ProfileImportPresentation::Success) {
                success_notification(
                    i18n::string("settings.connections.import_messages.success_title"),
                    message,
                )
            } else {
                warning_notification(
                    i18n::string("settings.connections.import_messages.partial_success_title"),
                    message,
                )
            },
            cx,
        );
        if matches!(presentation, ProfileImportPresentation::PartialSuccess) {
            self.set_pending_profile_import_result(Some(PendingProfileImportResultState {
                source,
                imported_count: imported_count_value,
                issues,
            }));
        }
        cx.notify();
    }

    fn report_profile_import_validation(
        &self,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.emit(AppCommand::Feedback(message.clone()));
        crate::ui::components::notifications::push_app_notification(
            window,
            validation_notification(ValidationNotificationKind::InvalidInput, message),
            cx,
        );
        cx.notify();
    }
}

fn build_profile_import_dialog(source: ImportSourceKind, window: &Window) -> AsyncFileDialog {
    let dialog = AsyncFileDialog::new()
        .set_parent(window)
        .set_title(i18n::string_args(
            "settings.connections.import_messages.dialog_title",
            &[("source", &localized_profile_import_source_label(source))],
        ));

    match source {
        ImportSourceKind::OpenSshConfig => {
            if let Some(directory) = default_ssh_config_directory() {
                dialog.set_directory(directory)
            } else {
                dialog
            }
        }
        ImportSourceKind::PuttyRegistry => dialog.add_filter(
            i18n::string("settings.connections.import_messages.putty_filter"),
            &["reg"],
        ),
        ImportSourceKind::SecureCrtXml => dialog.add_filter(
            i18n::string("settings.connections.import_messages.securecrt_filter"),
            &["xml"],
        ),
        ImportSourceKind::FinalShellJson => dialog.add_filter(
            i18n::string("settings.connections.import_messages.finalshell_filter"),
            &["json"],
        ),
    }
}

fn default_ssh_config_directory() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .map(|home| home.join(".ssh"))
        .filter(|path| path.exists())
}

#[cfg(test)]
mod tests {
    use super::*;
    use miaominal_core::profile::{ImportIssue, ImportIssueKind, ImportIssueReason};

    #[test]
    fn onboarding_only_reports_committed_profiles_and_keeps_warnings() {
        let source = ImportSourceKind::OpenSshConfig;
        let report = |result| inline_report(source, "config".into(), vec!["dev".into()], result);
        let failed = report(Err("Save failed".into()));
        assert_eq!(failed.imported, 0);
        assert!(failed.names.is_empty());
        assert_eq!(failed.issues, ["Save failed"]);

        let empty = report(Ok(ImportedProfilesResult {
            imported_count: 0,
            issues: vec![],
        }));
        assert!(empty.names.is_empty());
        assert_eq!(empty.issues, [no_profiles(source)]);

        let partial = report(Ok(ImportedProfilesResult {
            imported_count: 1,
            issues: vec![ImportIssue {
                kind: ImportIssueKind::UnsupportedFeature,
                entry_name: "dev".into(),
                reason: ImportIssueReason::ProxyJumpNotImported,
            }],
        }));
        assert_eq!(partial.imported, 1);
        assert_eq!(partial.names, ["dev"]);
        assert_eq!(partial.issues.len(), 1);
        assert!(partial.issues[0].starts_with("dev · "));
    }

    #[test]
    fn import_result_presentation_distinguishes_all_ui_outcomes() {
        assert_eq!(
            profile_import_presentation(0, 0),
            ProfileImportPresentation::NoProfiles
        );
        assert_eq!(
            profile_import_presentation(0, 2),
            ProfileImportPresentation::FailedWithIssues
        );
        assert_eq!(
            profile_import_presentation(3, 0),
            ProfileImportPresentation::Success
        );
        assert_eq!(
            profile_import_presentation(3, 2),
            ProfileImportPresentation::PartialSuccess
        );
    }
}
