use super::*;
use crate::ui::contracts::settings::ProfileImportReport;
use miaominal_core::profile::ImportSourceKind;

const SOURCES: [(ImportSourceKind, &str, &str, &str, IconName); 4] = [
    (
        ImportSourceKind::OpenSshConfig,
        "onboarding-openssh",
        "OpenSSH",
        "onboarding.import.openssh",
        IconName::FileText,
    ),
    (
        ImportSourceKind::PuttyRegistry,
        "onboarding-putty",
        "PuTTY",
        "onboarding.import.putty",
        IconName::SquareTerminal,
    ),
    (
        ImportSourceKind::SecureCrtXml,
        "onboarding-securecrt",
        "SecureCRT",
        "onboarding.import.securecrt",
        IconName::Globe,
    ),
    (
        ImportSourceKind::FinalShellJson,
        "onboarding-finalshell",
        "FinalShell",
        "onboarding.import.finalshell",
        IconName::Folder,
    ),
];

pub(super) fn render(
    settings: Entity<SettingsController>,
    colors: ShellColors,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let details = window.use_keyed_state("onboarding-import-details", cx, |_, _| false);
    let controller = settings.read(cx);
    let state = controller.onboarding_state();
    let selecting = !state.importing && controller.import_report.is_none();
    let panel = v_flex()
        .w_full()
        .items_center()
        .gap(space(14.0))
        .child(heading(
            "onboarding.import.title",
            selecting.then_some("onboarding.import.subtitle"),
            OnboardingStep::Import,
            colors,
        ));
    if state.importing {
        return panel
            .child(
                div()
                    .text_color(colors.muted)
                    .child(i18n::string("onboarding.import.busy")),
            )
            .into_any_element();
    }
    if let Some(report) = &controller.import_report {
        return panel
            .child(result(report, details, colors, cx))
            .into_any_element();
    }
    let single =
        f32::from(window.viewport_size().width) * 14.0 / f32::from(window.rem_size()) < 580.0;
    let buttons = SOURCES.into_iter().map(|(source, id, name, hint, icon)| {
        let entity = settings.clone();
        let details = details.clone();
        let subtitle = i18n::string(hint);
        Button::new(id)
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(colors.card)
                    .foreground(colors.foreground)
                    .hover(colors.hover),
            )
            .bg(colors.card)
            .flex_1()
            .h(space(69.0))
            .px(space(14.0))
            .rounded(miaominal_settings::scaled_font_size(20.0))
            .accessibility_label(format!("{name} {subtitle}"))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(space(11.0))
                    .child(
                        div()
                            .size(space(34.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(colors.selected)
                            .text_color(colors.on_selected)
                            .child(Icon::new(icon).size(space(18.0))),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .child(div().text_size(space(14.0)).child(name))
                            .child(
                                div()
                                    .text_size(space(12.0))
                                    .text_color(colors.muted)
                                    .child(subtitle),
                            ),
                    )
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .size(space(16.0))
                            .text_color(colors.muted),
                    ),
            )
            .on_click(move |_, _, cx| {
                details.update(cx, |expanded, _| *expanded = false);
                entity.update(cx, |controller, cx| {
                    controller.choose_onboarding_file(source, cx)
                });
            })
    });
    let mut rows = v_flex().w_full().gap(space(10.0));
    let mut buttons = buttons.peekable();
    while buttons.peek().is_some() {
        rows = rows.child(
            h_flex()
                .w_full()
                .gap(space(10.0))
                .children(buttons.by_ref().take(if single { 1 } else { 2 })),
        );
    }
    panel
        .child(rows)
        .when(state.imported > 0, |this| {
            this.child(
                div()
                    .text_size(space(13.0))
                    .text_color(colors.primary)
                    .child(i18n::string_args(
                        "onboarding.import.total",
                        &[("count", &state.imported.to_string())],
                    )),
            )
        })
        .into_any_element()
}

fn result(
    report: &ProfileImportReport,
    details: Entity<bool>,
    colors: ShellColors,
    cx: &App,
) -> impl IntoElement {
    let material = miaominal_settings::current_theme().material;
    let failed = report.imported == 0;
    let warnings = !report.issues.is_empty();
    let (key, icon, tone) = if failed {
        ("onboarding.import.failed", IconName::CircleX, colors.danger)
    } else if warnings {
        (
            "onboarding.import.partial",
            IconName::TriangleAlert,
            rgb(material.extended.warning.color).into(),
        )
    } else {
        (
            "onboarding.import.success",
            IconName::CircleCheck,
            rgb(material.extended.success.color).into(),
        )
    };
    let title = i18n::string_args(
        key,
        &[
            ("count", &report.imported.to_string()),
            ("issues", &report.issues.len().to_string()),
        ],
    );
    let message = if failed {
        report.issues.first().cloned().unwrap_or_default()
    } else {
        i18n::string(if warnings {
            "onboarding.import.partial_note"
        } else {
            "onboarding.import.success_note"
        })
    };
    let expanded = *details.read(cx);
    let extra = report.issues.iter().skip(usize::from(failed));
    let source = localized_profile_import_source_label(report.source);
    v_flex()
        .id("onboarding-import-report")
        .test_support()
        .w_full()
        .rounded(space(20.0))
        .bg(colors.card)
        .p(space(18.0))
        .gap(space(14.0))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap(space(8.0))
                .text_size(space(13.0))
                .child(Icon::new(AppIcon::File).size(space(17.0)))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .child(report.file.clone()),
                )
                .child(div().text_color(colors.muted).child(source)),
        )
        .child(
            h_flex()
                .w_full()
                .items_start()
                .gap(space(12.0))
                .child(
                    div()
                        .size(space(38.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .text_color(tone)
                        .bg(tone.opacity(0.13))
                        .child(Icon::new(icon).size(space(22.0))),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .items_start()
                        .gap(space(6.0))
                        .child(
                            div()
                                .text_size(space(17.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(div().w_full().text_color(colors.muted).child(message))
                        .when(!warnings, |this| {
                            this.child(h_flex().flex_wrap().gap(space(6.0)).children(
                                report.names.iter().map(|name| {
                                    summary(
                                        colors,
                                        IconName::SquareTerminal,
                                        name.chars().take(32).collect(),
                                    )
                                }),
                            ))
                        })
                        .when(extra.len() > 0, |this| {
                            let toggle = Button::new("onboarding-import-details")
                                .ghost()
                                .compact()
                                .rounded(px(999.0))
                                .label(i18n::string(if expanded {
                                    "onboarding.import.collapse"
                                } else {
                                    "onboarding.import.expand"
                                }))
                                .on_click(move |_, _, cx| {
                                    details.update(cx, |open, cx| {
                                        *open = !*open;
                                        cx.notify();
                                    })
                                });
                            let issues = div()
                                .w_full()
                                .max_h(space(128.0))
                                .overflow_y_scrollbar()
                                .child(
                                    v_flex()
                                        .w_full()
                                        .gap_1()
                                        .text_size(space(13.0))
                                        .text_color(colors.muted)
                                        .children(
                                            extra.map(|issue| div().w_full().child(issue.clone())),
                                        ),
                                );
                            this.child(v_flex().w_full().items_start().child(toggle).child(
                                crate::ui::components::Disclosure::new(
                                    "import-issues",
                                    expanded,
                                    div().pt(space(6.)).w_full().child(issues),
                                ),
                            ))
                        }),
                ),
        )
}
