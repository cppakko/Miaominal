use super::*;
use crate::ui::assets::AppIcon;
use crate::ui::components::{
    SegmentedSwitch, editor_button_with_id, font_family_picker, md3_select, md3_select_for_options,
    md3_spinner, md3_switch,
};
use crate::ui::i18n;
use gpui_kit::KeyDownEvent;
use gpui_kit::component::{ActiveTheme, Disableable, Icon, Size, select::SelectItem as _};

mod navigation;
mod view;
use miaominal_core::ssh_bridge_security::{
    BridgePeerIdentity, BridgePendingPhase, BridgeProcessCaptureStatus, BridgeSecurityLevel,
};
use miaominal_settings::{self, KeyBinding, OpenSshIntegrationMode, ThemeId};
use miaominal_ssh::SshBridgeStatus;
use miaominal_sync::SyncProvider;
pub(super) use view::Field;
pub(in crate::ui) use view::render_settings_page;
use view::{SettingGroup, SettingItem};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum SettingsPageId {
    Appearance,
    Connections,
    OpenSshIntegration,
    KeyBindings,
    AiProviders,
    Sync,
    Vault,
    About,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum SettingsGroupId {
    Language,
    Typography,
    Theme,
    RecentConnections,
    SshNetwork,
    Monitoring,
    Tabs,
    Proxies,
    Rdp,
    #[cfg(feature = "embedded-vnc")]
    Vnc,
    Import,
    SshBridgeIntegration,
    SshBridgeSecurityPolicy,
    SshBridgeSecurityPending,
    WorkspaceKeys,
    TerminalKeys,
    Mouse,
    AiProviders,
    WebSearch,
    AgentSafety,
    SyncStatus,
    AutoSync,
    SyncEncryption,
    SyncProvider,
    LocalOnly,
    Vault,
    Overview,
    Licenses,
    Onboarding,
    DataDirectory,
    Reset,
}

fn switch_setting(
    controller: &Entity<SettingsController>,
    label: &'static str,
    value: fn(&SettingsController) -> bool,
    set_value: fn(&mut SettingsController, bool, &mut Context<SettingsController>),
) -> SettingItem {
    let title = SharedString::from(i18n::string(label));
    let controller = controller.clone();
    SettingItem::custom(label, move |_, cx| {
        let controller = controller.clone();
        md3_switch(label)
            .accessibility_label(title.clone())
            .checked(value(controller.read(cx)))
            .on_click(move |checked, _, cx| {
                controller.update(cx, |this, cx| set_value(this, *checked, cx));
            })
    })
}

fn groups_for(page: SettingsPageId, settings: Entity<SettingsController>) -> Vec<SettingGroup> {
    match page {
        SettingsPageId::Appearance => appearance_page(settings),
        SettingsPageId::Connections => connections_page(settings),
        SettingsPageId::OpenSshIntegration => openssh_page(settings),
        SettingsPageId::KeyBindings => key_bindings_page(settings),
        SettingsPageId::AiProviders => ai_providers_page(settings),
        SettingsPageId::Sync => sync_groups(settings),
        SettingsPageId::Vault => vec![sync_vault_group(settings)],
        SettingsPageId::About => about_page(settings),
    }
}

fn appearance_page(entity: Entity<SettingsController>) -> Vec<SettingGroup> {
    let default_font_family = miaominal_settings::default_font_family();
    let font_size_min = format!("{:.1}", miaominal_settings::FONT_SIZE_MIN);
    let font_size_max = format!("{:.1}", miaominal_settings::FONT_SIZE_MAX);
    let line_height_min = format!("{:.1}", miaominal_settings::LINE_HEIGHT_MIN);
    let line_height_max = format!("{:.1}", miaominal_settings::LINE_HEIGHT_MAX);

    vec![
        SettingGroup::new(SettingsGroupId::Language)
            .description(i18n::string(
                "settings.appearance.language_group.description",
            ))
            .item(
                SettingItem::new(
                    "settings.appearance.language.label",
                    AppLanguageField::new(entity.clone()),
                )
                .description(i18n::string("settings.appearance.language.description")),
            ),
        SettingGroup::new(SettingsGroupId::Typography)
            .description(i18n::string(
                "settings.appearance.typography_group.description",
            ))
            .items(vec![
                SettingItem::new(
                    "settings.appearance.font_family.label",
                    FontFamilyField::new(entity.clone()),
                )
                .stacked()
                .description(i18n::string_args(
                    "settings.appearance.font_family.description",
                    &[(
                        "font",
                        &i18n::string("settings.appearance.font_picker.system"),
                    )],
                )),
                SettingItem::new(
                    "settings.appearance.terminal_font_family.label",
                    TerminalFontFamilyField::new(entity.clone()),
                )
                .stacked()
                .description(i18n::string_args(
                    "settings.appearance.terminal_font_family.description",
                    &[("font", &default_font_family)],
                )),
                SettingItem::new(
                    "settings.appearance.font_fallbacks.label",
                    FontFallbacksField::new(entity.clone()),
                )
                .stacked()
                .description(i18n::string(
                    "settings.appearance.font_fallbacks.description",
                )),
                SettingItem::new(
                    "settings.appearance.interface_font_size.label",
                    Stepper::Interface(entity.clone()),
                )
                .description(i18n::string_args(
                    "settings.appearance.interface_font_size.description",
                    &[("min", &font_size_min), ("max", &font_size_max)],
                )),
                SettingItem::new(
                    "settings.appearance.terminal_font_size.label",
                    Stepper::Terminal(entity.clone()),
                )
                .description(i18n::string_args(
                    "settings.appearance.terminal_font_size.description",
                    &[("min", &font_size_min), ("max", &font_size_max)],
                )),
                SettingItem::new(
                    "settings.appearance.line_height.label",
                    Stepper::Line(entity.clone()),
                )
                .description(i18n::string_args(
                    "settings.appearance.line_height.description",
                    &[("min", &line_height_min), ("max", &line_height_max)],
                )),
            ]),
        SettingGroup::new(SettingsGroupId::Theme)
            .description(i18n::string("settings.appearance.theme_group.description"))
            .items(vec![
                switch_setting(
                    &entity,
                    "settings.appearance.dark_mode.label",
                    |this| this.settings().theme_id == ThemeId::Dark,
                    |this, enabled, cx| {
                        this.set_theme(
                            if enabled {
                                ThemeId::Dark
                            } else {
                                ThemeId::Light
                            },
                            cx,
                        )
                    },
                )
                .description(i18n::string("settings.appearance.dark_mode.description")),
                SettingItem::new(
                    "settings.appearance.seed_color.label",
                    SeedColorField::new(entity.clone()),
                )
                .description(i18n::string("settings.appearance.seed_color.description")),
                SettingItem::new(
                    "settings.appearance.terminal_color_scheme.label",
                    TerminalColorSchemeField::new(entity.clone()),
                )
                .description(i18n::string(
                    "settings.appearance.terminal_color_scheme.description",
                )),
                SettingItem::new(
                    "settings.appearance.terminal_cursor_style.label",
                    CursorField(entity.clone()),
                )
                .description(i18n::string(
                    "settings.appearance.terminal_cursor_style.description",
                )),
            ]),
    ]
}

// Select's root fills its parent even when the visible trigger has an explicit
// width. Give it an intrinsic-width wrapper so the row aligns the trigger itself.
fn settings_select<D: gpui_kit::component::select::SelectDelegate + 'static>(
    state: &Entity<SelectState<D>>,
    labels: impl IntoIterator<Item = SharedString>,
) -> AnyElement {
    div()
        .flex_none()
        .max_w_full()
        .child(md3_select_for_options(state, labels).with_size(Size::Medium))
        .into_any_element()
}

macro_rules! settings_select_field {
    ($name:ident, $field:ident, $options_fn:path) => {
        #[derive(Clone)]
        struct $name {
            controller: Entity<SettingsController>,
        }

        impl $name {
            fn new(controller: Entity<SettingsController>) -> Self {
                Self { controller }
            }
        }

        impl Field for $name {
            type Element = AnyElement;

            fn render_field(&self, _window: &mut Window, cx: &mut App) -> Self::Element {
                let select_state = self.controller.read(cx).forms.$field.clone();
                let select_options = $options_fn();

                settings_select(&select_state, select_options.iter().map(|opt| opt.title()))
            }
        }
    };
}

struct TerminalColorSchemeField {
    controller: Entity<SettingsController>,
}

impl TerminalColorSchemeField {
    fn new(controller: Entity<SettingsController>) -> Self {
        Self { controller }
    }
}

impl Field for TerminalColorSchemeField {
    type Element = AnyElement;

    fn render_field(&self, window: &mut Window, cx: &mut App) -> Self::Element {
        let (select_state, current_scheme) = {
            let controller = self.controller.read(cx);
            (
                controller.forms.terminal_color_scheme_select.clone(),
                controller.settings().terminal_color_scheme,
            )
        };
        if select_state.read(cx).selected_value() != Some(&current_scheme) {
            select_state.update(cx, |select, cx| {
                select.set_selected_value(&current_scheme, window, cx);
            });
        }

        let select_options = super::controller::terminal_color_scheme_select_options();
        settings_select(&select_state, select_options.iter().map(|opt| opt.title()))
    }
}

settings_select_field!(
    SshKeepaliveIntervalField,
    ssh_keepalive_interval_select,
    super::controller::ssh_keepalive_interval_select_options
);
settings_select_field!(
    SshConnectTimeoutField,
    ssh_connect_timeout_select,
    super::controller::ssh_connect_timeout_select_options
);

fn connections_page(settings: Entity<SettingsController>) -> Vec<SettingGroup> {
    let groups = vec![
        SettingGroup::new(SettingsGroupId::RecentConnections)
            .description(i18n::string(
                "settings.connections.recent_group.description",
            ))
            .items(vec![
                SettingItem::new(
                    "settings.connections.recent_count.label",
                    Stepper::Recent(settings.clone()),
                )
                .description(i18n::string_args(
                    "settings.connections.recent_count.description",
                    &[(
                        "max",
                        &miaominal_settings::RECENT_CONNECTIONS_COUNT_MAX.to_string(),
                    )],
                )),
            ]),
        SettingGroup::new(SettingsGroupId::SshNetwork)
            .description(i18n::string(
                "settings.connections.ssh_network_group.description",
            ))
            .items(vec![
                SettingItem::new(
                    "settings.connections.ssh_keepalive_interval.label",
                    SshKeepaliveIntervalField::new(settings.clone()),
                )
                .description(i18n::string(
                    "settings.connections.ssh_keepalive_interval.description",
                )),
                SettingItem::new(
                    "settings.connections.ssh_keepalive_max.label",
                    Stepper::Keepalive(settings.clone()),
                )
                .description(i18n::string(
                    "settings.connections.ssh_keepalive_max.description",
                )),
                SettingItem::new(
                    "settings.connections.ssh_connect_timeout.label",
                    SshConnectTimeoutField::new(settings.clone()),
                )
                .description(i18n::string(
                    "settings.connections.ssh_connect_timeout.description",
                )),
            ]),
        SettingGroup::new(SettingsGroupId::Monitoring)
            .description(i18n::string(
                "settings.connections.monitor_group.description",
            ))
            .items(vec![
                switch_setting(
                    &settings,
                    "settings.connections.auto_collect_monitoring.label",
                    |this| this.settings().auto_collect_session_monitoring,
                    |this, enabled, cx| {
                        this.emit(AppCommand::SessionMonitoringPreferenceChanged(enabled), cx);
                    },
                )
                .description(i18n::string(
                    "settings.connections.auto_collect_monitoring.description",
                )),
                SettingItem::new(
                    "settings.connections.monitor_history.label",
                    MonitorHistoryDurationField::new(settings.clone()),
                )
                .description(i18n::string(
                    "settings.connections.monitor_history.description",
                )),
            ]),
        SettingGroup::new(SettingsGroupId::Tabs)
            .description(i18n::string("settings.connections.tabs_group.description"))
            .items(closing_behavior_items(settings.clone())),
        SettingGroup::new(SettingsGroupId::Rdp)
            .description(super::rdp::settings_description())
            .item(
                SettingItem::new(
                    "rdp.client",
                    super::rdp::RdpClientField::new(settings.clone()),
                )
                .stacked(),
            ),
        SettingGroup::new(SettingsGroupId::Proxies)
            .description(i18n::string("settings.proxies.group.description"))
            .item(
                SettingItem::new(
                    "settings.proxies.saved.label",
                    ProxyManagementField::new(settings.clone()),
                )
                .stacked()
                .description(i18n::string("settings.proxies.saved.description")),
            ),
        SettingGroup::new(SettingsGroupId::Import)
            .description(i18n::string(
                "settings.connections.import_group.description",
            ))
            .items(vec![
                SettingItem::new(
                    "settings.connections.import_source.label",
                    ProfileImportSourceField::new(settings.clone()),
                )
                .description(i18n::string(
                    "settings.connections.import_source.description",
                )),
                SettingItem::new(
                    "settings.connections.import_action.label",
                    ProfileImportActionField::new(settings.clone()),
                )
                .description(i18n::string(
                    "settings.connections.import_action.description",
                )),
            ]),
    ];
    #[cfg(feature = "embedded-vnc")]
    let groups = {
        let mut groups = groups;
        groups.push(
            SettingGroup::new(SettingsGroupId::Vnc)
                .description(i18n::string("vnc.preferences"))
                .items(vec![
                    switch_setting(
                        &settings,
                        "vnc.actual_default",
                        |owner| owner.settings().vnc_actual_size,
                        |owner, value, cx| {
                            owner.change_preference(cx, |s| s.vnc_actual_size = value);
                            cx.notify();
                        },
                    ),
                    switch_setting(
                        &settings,
                        "vnc.read_only_default",
                        |owner| owner.settings().vnc_view_only,
                        |owner, value, cx| {
                            owner.change_preference(cx, |s| s.vnc_view_only = value);
                            cx.notify();
                        },
                    ),
                    SettingItem::custom("rdp.desktop.shortcuts", {
                        let controller = settings.clone();
                        move |_, cx| {
                            use miaominal_core::rdp::RdpShortcuts;
                            let modes = [
                                RdpShortcuts::Local,
                                RdpShortcuts::Remote,
                                RdpShortcuts::Fullscreen,
                            ];
                            let current = controller.read(cx).settings().vnc_shortcuts;
                            let selected = modes
                                .iter()
                                .position(|mode| *mode == current)
                                .unwrap_or_default();
                            let controller = controller.clone();
                            SegmentedSwitch::new("settings-vnc-shortcuts")
                                .width(312.)
                                .item(i18n::string("rdp.desktop.on_device"))
                                .item(i18n::string("rdp.desktop.on_remote"))
                                .item(i18n::string("rdp.desktop.only_fullscreen"))
                                .selected_index(selected)
                                .on_click(move |index, _, cx| {
                                    controller.update(cx, |owner, cx| {
                                        owner.change_preference(cx, |s| {
                                            s.vnc_shortcuts = modes[index]
                                        });
                                        cx.notify();
                                    });
                                })
                        }
                    })
                    .description(i18n::string("rdp.desktop.shortcut_hint")),
                ]),
        );
        groups
    };
    groups
}

fn closing_behavior_items(settings: Entity<SettingsController>) -> Vec<SettingItem> {
    let last_tab_item = SettingItem::new(
        "settings.connections.last_tab_close_behavior.label",
        LastTabCloseBehaviorField::new(settings.clone()),
    )
    .description(i18n::string(
        "settings.connections.last_tab_close_behavior.description",
    ));
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        vec![
            SettingItem::new(
                "settings.connections.window_close_behavior.label",
                WindowCloseBehaviorField::new(settings),
            )
            .description(i18n::string(
                "settings.connections.window_close_behavior.description",
            )),
            last_tab_item,
        ]
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        vec![last_tab_item]
    }
}

fn openssh_page(settings: Entity<SettingsController>) -> Vec<SettingGroup> {
    let groups = vec![
        SettingGroup::new(SettingsGroupId::SshBridgeIntegration).items(vec![
            SettingItem::new(
                "settings.openssh_integration.mode.label",
                OpenSshIntegrationModeField::new(settings.clone()),
            ),
            SettingItem::custom("settings.openssh_integration.status.label", {
                let entity = settings.clone();
                move |_, cx| {
                    render_text_action_field(
                        ssh_bridge_status_label(entity.read(cx).ssh_bridge_status()),
                        None,
                    )
                }
            }),
            SettingItem::custom("settings.openssh_integration.endpoint.label", {
                let entity = settings.clone();
                move |_, cx| render_text_action_field(entity.read(cx).ssh_bridge_endpoint(), None)
            }),
            SettingItem::custom("settings.openssh_integration.config_path.label", {
                let entity = settings.clone();
                move |_, cx| render_text_action_field(entity.read(cx).open_ssh_config_path(), None)
            }),
            SettingItem::custom("settings.openssh_integration.profiles.label", {
                let entity = settings.clone();
                move |_, cx| {
                    let (exported, skipped) = ssh_bridge_profile_counts(entity.read(cx));
                    let exported = exported.to_string();
                    let skipped = skipped.to_string();
                    render_text_action_field(
                        i18n::string_args(
                            "settings.openssh_integration.profiles.value",
                            &[("exported", &exported), ("skipped", &skipped)],
                        ),
                        None,
                    )
                }
            }),
            SettingItem::custom("settings.openssh_integration.active_clients.label", {
                let entity = settings.clone();
                move |_, cx| {
                    render_text_action_field(
                        ssh_bridge_active_clients(entity.read(cx).ssh_bridge_status()).to_string(),
                        None,
                    )
                }
            }),
            SettingItem::custom("settings.openssh_integration.credentials.label", {
                let entity = settings.clone();
                move |_, cx| {
                    let key = ssh_bridge_credentials_key(entity.read(cx).local_vault_status());
                    render_text_action_field(i18n::string(key), None)
                }
            }),
            SettingItem::custom("settings.openssh_integration.validation.label", {
                let entity = settings.clone();
                move |_, cx| {
                    let diagnostics = entity.read(cx).ssh_bridge_validation_diagnostics();
                    let value = if diagnostics.is_empty() {
                        i18n::string("settings.openssh_integration.validation.ready")
                    } else {
                        let count = diagnostics.len().to_string();
                        i18n::string_args(
                            "settings.openssh_integration.validation.skipped",
                            &[("count", &count), ("error", &diagnostics[0])],
                        )
                    };
                    render_text_action_field(value, None)
                }
            }),
            SettingItem::custom("settings.openssh_integration.last_error.label", {
                let entity = settings.clone();
                move |_, cx| {
                    render_text_action_field(
                        ssh_bridge_last_error(entity.read(cx).ssh_bridge_status()),
                        None,
                    )
                }
            }),
        ]),
        SettingGroup::new(SettingsGroupId::SshBridgeSecurityPolicy)
            .description(i18n::string(
                "settings.openssh_integration.security_policy_group.description",
            ))
            .items(vec![
                SettingItem::custom("settings.openssh_integration.security.health_label", {
                    let entity = settings.clone();
                    move |_, cx| render_ssh_bridge_security_health(entity.read(cx))
                })
                .stacked(),
                SettingItem::custom("settings.openssh_integration.security.policies_label", {
                    let entity = settings.clone();
                    move |_, cx| render_ssh_bridge_policy(entity.clone(), cx)
                })
                .stacked(),
            ]),
        SettingGroup::new(SettingsGroupId::SshBridgeSecurityPending)
            .description(i18n::string(
                "settings.openssh_integration.security_pending_group.description",
            ))
            .item(
                SettingItem::custom("settings.openssh_integration.security.pending_label", {
                    let entity = settings.clone();
                    move |_, cx| render_ssh_bridge_pending(entity.clone(), cx)
                })
                .stacked(),
            ),
    ];
    groups
}

#[derive(Clone)]
struct OpenSshIntegrationModeField {
    controller: Entity<SettingsController>,
}

impl OpenSshIntegrationModeField {
    fn new(controller: Entity<SettingsController>) -> Self {
        Self { controller }
    }
}

const OPEN_SSH_INTEGRATION_MODES: [OpenSshIntegrationMode; 3] = [
    OpenSshIntegrationMode::Disabled,
    OpenSshIntegrationMode::Direct,
    OpenSshIntegrationMode::Bridge,
];

fn open_ssh_integration_mode_index(mode: OpenSshIntegrationMode) -> usize {
    OPEN_SSH_INTEGRATION_MODES
        .iter()
        .position(|candidate| *candidate == mode)
        .unwrap_or_default()
}

fn open_ssh_integration_mode_at(index: usize) -> Option<OpenSshIntegrationMode> {
    OPEN_SSH_INTEGRATION_MODES.get(index).copied()
}

fn open_ssh_integration_mode_segment_label(mode: OpenSshIntegrationMode) -> String {
    i18n::string(match mode {
        OpenSshIntegrationMode::Disabled => "settings.openssh_integration.modes.disabled",
        OpenSshIntegrationMode::Direct => "settings.openssh_integration.modes.direct",
        OpenSshIntegrationMode::Bridge => "settings.openssh_integration.modes.bridge_segment",
    })
}

fn open_ssh_integration_mode_tooltip(mode: OpenSshIntegrationMode) -> String {
    i18n::string(match mode {
        OpenSshIntegrationMode::Disabled => "settings.openssh_integration.mode_tooltips.disabled",
        OpenSshIntegrationMode::Direct => "settings.openssh_integration.mode_tooltips.direct",
        OpenSshIntegrationMode::Bridge => "settings.openssh_integration.mode_tooltips.bridge",
    })
}

impl Field for OpenSshIntegrationModeField {
    type Element = AnyElement;

    fn render_field(&self, _window: &mut Window, cx: &mut App) -> Self::Element {
        let selected_index = open_ssh_integration_mode_index(
            self.controller
                .read(cx)
                .settings()
                .open_ssh_integration_mode,
        );
        SegmentedSwitch::new("settings-openssh-integration-mode")
            .selected_index(selected_index)
            .width(252.0)
            .height(34.0)
            .padding(2.0)
            .item_with_tooltip(
                open_ssh_integration_mode_segment_label(OpenSshIntegrationMode::Disabled),
                open_ssh_integration_mode_tooltip(OpenSshIntegrationMode::Disabled),
            )
            .item_with_tooltip(
                open_ssh_integration_mode_segment_label(OpenSshIntegrationMode::Direct),
                open_ssh_integration_mode_tooltip(OpenSshIntegrationMode::Direct),
            )
            .item_with_tooltip(
                open_ssh_integration_mode_segment_label(OpenSshIntegrationMode::Bridge),
                open_ssh_integration_mode_tooltip(OpenSshIntegrationMode::Bridge),
            )
            .on_click({
                let controller = self.controller.clone();
                move |index, _, cx| {
                    let Some(mode) = open_ssh_integration_mode_at(index) else {
                        return;
                    };
                    controller.update(cx, |controller, cx| {
                        controller.set_open_ssh_integration_mode(mode, cx);
                    });
                }
            })
            .into_any_element()
    }
}

fn ssh_bridge_status_label(status: &SshBridgeStatus) -> String {
    i18n::string(ssh_bridge_status_key(status))
}

fn ssh_bridge_status_key(status: &SshBridgeStatus) -> &'static str {
    match status {
        SshBridgeStatus::Disabled => "settings.openssh_integration.states.disabled",
        SshBridgeStatus::Starting => "settings.openssh_integration.states.starting",
        SshBridgeStatus::Running { .. } => "settings.openssh_integration.states.running",
        SshBridgeStatus::Stopping => "settings.openssh_integration.states.stopping",
        SshBridgeStatus::Error { .. } => "settings.openssh_integration.states.error",
    }
}

fn ssh_bridge_profile_counts(controller: &SettingsController) -> (usize, usize) {
    ssh_bridge_profile_counts_from(
        controller.ssh_bridge_status(),
        controller.ssh_bridge_sync_result(),
    )
}

fn ssh_bridge_profile_counts_from(
    status: &SshBridgeStatus,
    sync_result: Option<&miaominal_ssh::SshBridgeSyncResult>,
) -> (usize, usize) {
    match status {
        SshBridgeStatus::Running {
            exported_profile_count,
            skipped_profile_count,
            ..
        } => (*exported_profile_count, *skipped_profile_count),
        _ => sync_result
            .map(|result| (result.exported_profile_count, result.skipped_profile_count))
            .unwrap_or((0, 0)),
    }
}

fn ssh_bridge_credentials_key(status: LocalVaultStatus) -> &'static str {
    match status {
        LocalVaultStatus::Locked => "settings.openssh_integration.credentials.locked",
        LocalVaultStatus::Disabled | LocalVaultStatus::Unlocked => {
            "settings.openssh_integration.credentials.ready"
        }
    }
}

fn ssh_bridge_active_clients(status: &SshBridgeStatus) -> usize {
    match status {
        SshBridgeStatus::Running {
            active_connection_count,
            ..
        } => *active_connection_count,
        _ => 0,
    }
}

fn ssh_bridge_last_error(status: &SshBridgeStatus) -> String {
    match status {
        SshBridgeStatus::Running {
            last_error: Some(error),
            ..
        }
        | SshBridgeStatus::Error { message: error, .. } => error.clone(),
        _ => i18n::string("settings.openssh_integration.last_error.none"),
    }
}

fn bridge_process_capture_status_label(status: BridgeProcessCaptureStatus) -> String {
    i18n::string(match status {
        BridgeProcessCaptureStatus::Captured => {
            "settings.openssh_integration.security.capture.captured"
        }
        BridgeProcessCaptureStatus::Exited => {
            "settings.openssh_integration.security.capture.exited"
        }
        BridgeProcessCaptureStatus::AccessDenied => {
            "settings.openssh_integration.security.capture.access_denied"
        }
        BridgeProcessCaptureStatus::Unsupported => {
            "settings.openssh_integration.security.capture.unsupported"
        }
        BridgeProcessCaptureStatus::Failed => {
            "settings.openssh_integration.security.capture.failed"
        }
    })
}

fn bridge_process_chain_lines(peer: &BridgePeerIdentity) -> Vec<String> {
    if peer.process_chain.is_empty() {
        return vec![i18n::string(
            "settings.openssh_integration.security.no_process_chain",
        )];
    }
    peer.process_chain
        .iter()
        .map(|process| {
            let pid = process.pid.to_string();
            let parent = process
                .parent_pid
                .map(|value| value.to_string())
                .unwrap_or_else(|| "—".into());
            let path =
                bridge_security_display_text(process.executable_path.as_deref().unwrap_or("—"));
            let status = bridge_process_capture_status_label(process.capture_status);
            let started = process
                .started_at
                .and_then(|value| i64::try_from(value).ok())
                .map(|value| bridge_audit_timestamp(Some(value)))
                .unwrap_or_else(|| "—".into());
            i18n::string_args(
                "settings.openssh_integration.security.process_chain_entry",
                &[
                    ("pid", &pid),
                    ("parent", &parent),
                    ("path", &path),
                    ("started", &started),
                    ("status", &status),
                ],
            )
        })
        .collect()
}

fn bridge_audit_timestamp(timestamp: Option<i64>) -> String {
    let Some(timestamp) = timestamp else {
        return "—".into();
    };
    let Ok(value) = time::OffsetDateTime::from_unix_timestamp(timestamp) else {
        return timestamp.to_string();
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
        value.year(),
        u8::from(value.month()),
        value.day(),
        value.hour(),
        value.minute(),
        value.second()
    )
}

fn bridge_security_display_text(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

fn bridge_security_level_index(level: BridgeSecurityLevel) -> usize {
    match level {
        BridgeSecurityLevel::Standard => 0,
        BridgeSecurityLevel::RequireApproval { .. } => 1,
        BridgeSecurityLevel::RequireSystemAuth => 2,
    }
}

fn bridge_security_level_at(
    index: usize,
    current: BridgeSecurityLevel,
) -> Option<BridgeSecurityLevel> {
    match index {
        0 => Some(BridgeSecurityLevel::Standard),
        1 => Some(match current {
            BridgeSecurityLevel::RequireApproval { timeout_secs } => {
                BridgeSecurityLevel::RequireApproval { timeout_secs }
            }
            _ => SettingsController::default_bridge_approval_level(),
        }),
        2 => Some(BridgeSecurityLevel::RequireSystemAuth),
        _ => None,
    }
}

fn bridge_security_level_segment_label(level: BridgeSecurityLevel) -> String {
    i18n::string(match level {
        BridgeSecurityLevel::Standard => "settings.openssh_integration.security.levels.standard",
        BridgeSecurityLevel::RequireApproval { .. } => {
            "settings.openssh_integration.security.levels.approval_segment"
        }
        BridgeSecurityLevel::RequireSystemAuth => {
            "settings.openssh_integration.security.levels.system_auth_segment"
        }
    })
}

fn bridge_security_level_tooltip(level: BridgeSecurityLevel) -> String {
    i18n::string(match level {
        BridgeSecurityLevel::Standard => {
            "settings.openssh_integration.security.level_tooltips.standard"
        }
        BridgeSecurityLevel::RequireApproval { .. } => {
            "settings.openssh_integration.security.level_tooltips.approval"
        }
        BridgeSecurityLevel::RequireSystemAuth => {
            "settings.openssh_integration.security.level_tooltips.system_auth"
        }
    })
}

fn render_ssh_bridge_security_health(controller: &SettingsController) -> AnyElement {
    let security = controller.ssh_bridge_security();
    let error = security
        .policy_store_error
        .as_ref()
        .map(|error| {
            i18n::string_args(
                "settings.openssh_integration.security.policy_store_error",
                &[("error", error)],
            )
        })
        .or_else(|| {
            security.audit_health_error.as_ref().map(|error| {
                i18n::string_args(
                    "settings.openssh_integration.security.audit_health_error",
                    &[("error", error)],
                )
            })
        });
    if let Some(error) = error {
        let roles = miaominal_settings::current_theme().material.roles;
        return v_flex()
            .w_full()
            .p_3()
            .rounded(px(8.0))
            .bg(rgb(roles.error_container))
            .child(
                div()
                    .text_size(miaominal_settings::FontSize::Input.scaled())
                    .text_color(rgb(roles.on_error_container))
                    .child(error),
            )
            .into_any_element();
    }
    render_text_action_field(
        i18n::string("settings.openssh_integration.security.healthy"),
        None,
    )
}

fn render_ssh_bridge_pending(entity: Entity<SettingsController>, cx: &App) -> AnyElement {
    let (pending, system_auth_available, auth_in_flight) = {
        let controller = entity.read(cx);
        (
            controller.ssh_bridge_security().pending.clone(),
            controller.ssh_bridge_security().system_auth_available,
            controller.ssh_bridge_auth_in_flight(),
        )
    };
    if pending.is_empty() {
        return render_text_action_field(
            i18n::string("settings.openssh_integration.security.no_pending"),
            None,
        );
    }
    let roles = miaominal_settings::current_theme().material.roles;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    v_flex()
        .w_full()
        .gap_3()
        .children(pending.into_iter().map(|request| {
            let source = request
                .peer
                .application_source_path()
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| {
                    i18n::string("settings.openssh_integration.security.unknown_source")
                });
            let source = bridge_security_display_text(&source);
            let profile_name = bridge_security_display_text(&request.profile_name);
            let remaining = request.expires_at.saturating_sub(now).max(0).to_string();
            let summary_key = match request.phase {
                BridgePendingPhase::AwaitingVaultUnlock => {
                    "settings.openssh_integration.security.vault_pending_summary"
                }
                BridgePendingPhase::AwaitingApproval | BridgePendingPhase::AwaitingSystemAuth => {
                    "settings.openssh_integration.security.pending_summary"
                }
            };
            let summary = i18n::string_args(
                summary_key,
                &[
                    ("profile", &profile_name),
                    ("source", &source),
                    ("seconds", &remaining),
                ],
            );
            let request_id = request.request_id.clone();
            let process_chain = bridge_process_chain_lines(&request.peer);
            let reject_entity = entity.clone();
            let mut actions = vec![
                editor_button_with_id(
                    format!("ssh-bridge-reject-{request_id}"),
                    i18n::string("settings.openssh_integration.security.reject"),
                    false,
                    false,
                    false,
                    {
                        let request_id = request_id.clone();
                        move |_, cx| {
                            reject_entity.update(cx, |controller, cx| {
                                controller.reject_ssh_bridge_request(request_id.clone(), cx);
                            });
                        }
                    },
                )
                .into_any_element(),
            ];
            match request.phase {
                BridgePendingPhase::AwaitingApproval => {
                    let approve_entity = entity.clone();
                    let approve_id = request_id.clone();
                    actions.push(
                        editor_button_with_id(
                            format!("ssh-bridge-approve-{request_id}"),
                            i18n::string("settings.openssh_integration.security.approve"),
                            true,
                            false,
                            false,
                            move |_, cx| {
                                approve_entity.update(cx, |controller, cx| {
                                    controller.approve_ssh_bridge_request(approve_id.clone(), cx);
                                });
                            },
                        )
                        .into_any_element(),
                    );
                }
                BridgePendingPhase::AwaitingSystemAuth => {
                    let auth_entity = entity.clone();
                    let auth_id = request_id.clone();
                    actions.push(
                        editor_button_with_id(
                            format!("ssh-bridge-auth-{request_id}"),
                            i18n::string("settings.openssh_integration.security.authenticate"),
                            true,
                            false,
                            !system_auth_available || auth_in_flight,
                            move |window, cx| {
                                let owner_hwnd =
                                    crate::ui::bridge_security_platform::window_hwnd(window);
                                auth_entity.update(cx, |controller, cx| {
                                    controller.authenticate_ssh_bridge_request(
                                        auth_id.clone(),
                                        owner_hwnd,
                                        cx,
                                    );
                                });
                            },
                        )
                        .into_any_element(),
                    );
                }
                BridgePendingPhase::AwaitingVaultUnlock => {
                    let unlock_entity = entity.clone();
                    let cancel_entity = entity.clone();
                    let cancel_id = request_id.clone();
                    actions.clear();
                    actions.push(
                        editor_button_with_id(
                            format!("ssh-bridge-cancel-{request_id}"),
                            i18n::string("settings.openssh_integration.security.cancel_connection"),
                            false,
                            false,
                            false,
                            move |_, cx| {
                                cancel_entity.update(cx, |controller, cx| {
                                    controller.cancel_ssh_bridge_request(cancel_id.clone(), cx);
                                });
                            },
                        )
                        .into_any_element(),
                    );
                    actions.push(
                        editor_button_with_id(
                            format!("ssh-bridge-unlock-vault-{request_id}"),
                            i18n::string("settings.openssh_integration.security.unlock_vault"),
                            true,
                            false,
                            false,
                            move |_, cx| {
                                unlock_entity.update(cx, |controller, cx| {
                                    controller.unlock_ssh_bridge_vault(cx);
                                });
                            },
                        )
                        .into_any_element(),
                    );
                }
            }
            v_flex()
                .w_full()
                .gap_2()
                .p_3()
                .rounded(px(8.0))
                .border_1()
                .border_color(rgb(roles.outline_variant))
                .child(
                    div()
                        .text_size(miaominal_settings::FontSize::Input.scaled())
                        .text_color(rgb(roles.on_surface))
                        .child(summary),
                )
                .children(process_chain.into_iter().map(|line| {
                    div()
                        .text_size(miaominal_settings::FontSize::Input.scaled())
                        .text_color(rgb(roles.on_surface_variant))
                        .child(line)
                }))
                .child(
                    div()
                        .text_size(miaominal_settings::FontSize::Input.scaled())
                        .text_color(rgb(roles.on_surface_variant))
                        .child(i18n::string(
                            "settings.openssh_integration.security.source_best_effort",
                        )),
                )
                .child(h_flex().w_full().justify_end().gap_2().children(actions))
        }))
        .into_any_element()
}

fn render_ssh_bridge_policy(entity: Entity<SettingsController>, cx: &App) -> AnyElement {
    let (policy, system_auth_available) = {
        let controller = entity.read(cx);
        (
            controller.ssh_bridge_security_policy(),
            controller.ssh_bridge_security().system_auth_available,
        )
    };
    let level = policy.level;
    let show_legacy_system_auth = matches!(level, BridgeSecurityLevel::RequireSystemAuth);
    let security_level_entity = entity.clone();
    let system_auth_tooltip = if system_auth_available {
        bridge_security_level_tooltip(BridgeSecurityLevel::RequireSystemAuth)
    } else {
        i18n::string("settings.openssh_integration.security.system_auth_unavailable")
    };
    let mut security_level_switch =
        SegmentedSwitch::new("settings-ssh-bridge-security-level")
            .selected_index(bridge_security_level_index(level))
            .width(if show_legacy_system_auth {
                252.0
            } else {
                168.0
            })
            .height(34.0)
            .padding(2.0)
            .item_with_tooltip(
                bridge_security_level_segment_label(BridgeSecurityLevel::Standard),
                bridge_security_level_tooltip(BridgeSecurityLevel::Standard),
            )
            .item_with_tooltip(
                bridge_security_level_segment_label(
                    SettingsController::default_bridge_approval_level(),
                ),
                bridge_security_level_tooltip(SettingsController::default_bridge_approval_level()),
            );
    if show_legacy_system_auth {
        security_level_switch = security_level_switch.item_with_tooltip_disabled(
            bridge_security_level_segment_label(BridgeSecurityLevel::RequireSystemAuth),
            system_auth_tooltip,
            true,
        );
    }
    let security_level_switch = security_level_switch.on_click(move |index, _, cx| {
        let Some(selected_level) = bridge_security_level_at(index, level) else {
            return;
        };
        security_level_entity.update(cx, |controller, cx| {
            controller.request_ssh_bridge_security_policy(selected_level, cx);
        });
    });
    v_flex()
        .w_full()
        .gap_2()
        .child(h_flex().w_full().justify_end().child(security_level_switch))
        .when(
            matches!(level, BridgeSecurityLevel::RequireApproval { .. }),
            |panel| {
                let selected_timeout = level.approval_timeout_secs();
                panel.child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .justify_end()
                        .gap_2()
                        .child(i18n::string(
                            "settings.openssh_integration.security.approval_timeout",
                        ))
                        .children([5_u32, 15, 30, 60, 120].into_iter().map(|timeout_secs| {
                            let timeout_entity = entity.clone();
                            editor_button_with_id(
                                format!("ssh-bridge-approval-timeout-{timeout_secs}"),
                                i18n::string_args(
                                    "settings.openssh_integration.security.seconds",
                                    &[("seconds", &timeout_secs.to_string())],
                                ),
                                selected_timeout == Some(timeout_secs),
                                false,
                                selected_timeout == Some(timeout_secs),
                                move |_, cx| {
                                    timeout_entity.update(cx, |controller, cx| {
                                        controller.request_ssh_bridge_security_policy(
                                            BridgeSecurityLevel::RequireApproval { timeout_secs },
                                            cx,
                                        );
                                    });
                                },
                            )
                        })),
                )
            },
        )
        .into_any_element()
}

#[cfg(test)]
mod ssh_bridge_tests {
    use super::*;
    use miaominal_ssh::{SshBridgeEndpoint, SshBridgeSyncResult};
    use std::path::PathBuf;

    fn running_status() -> SshBridgeStatus {
        SshBridgeStatus::Running {
            endpoint: SshBridgeEndpoint::WindowsNamedPipe(r"\\.\pipe\miaominal-test".into()),
            exported_profile_count: 3,
            skipped_profile_count: 2,
            active_connection_count: 4,
            last_error: Some("upstream unavailable".into()),
        }
    }

    #[test]
    fn bridge_status_render_helpers_map_counts_clients_and_errors() {
        let status = running_status();
        assert_eq!(
            ssh_bridge_status_key(&status),
            "settings.openssh_integration.states.running"
        );
        assert_eq!(ssh_bridge_profile_counts_from(&status, None), (3, 2));
        assert_eq!(ssh_bridge_active_clients(&status), 4);
        assert_eq!(ssh_bridge_last_error(&status), "upstream unavailable");

        let sync = SshBridgeSyncResult {
            config_path: PathBuf::from("config"),
            known_hosts_path: PathBuf::from("known_hosts"),
            exported_profile_count: 7,
            skipped_profile_count: 1,
        };
        assert_eq!(
            ssh_bridge_profile_counts_from(&SshBridgeStatus::Starting, Some(&sync)),
            (7, 1)
        );
        assert_eq!(ssh_bridge_active_clients(&SshBridgeStatus::Stopping), 0);
    }

    #[test]
    fn bridge_credential_readiness_distinguishes_locked_vaults() {
        assert_eq!(
            ssh_bridge_credentials_key(LocalVaultStatus::Locked),
            "settings.openssh_integration.credentials.locked"
        );
        for status in [LocalVaultStatus::Disabled, LocalVaultStatus::Unlocked] {
            assert_eq!(
                ssh_bridge_credentials_key(status),
                "settings.openssh_integration.credentials.ready"
            );
        }
    }

    #[test]
    fn open_ssh_integration_segment_indexes_round_trip() {
        for (index, mode) in OPEN_SSH_INTEGRATION_MODES.into_iter().enumerate() {
            assert_eq!(open_ssh_integration_mode_index(mode), index);
            assert_eq!(open_ssh_integration_mode_at(index), Some(mode));
        }
        assert_eq!(
            open_ssh_integration_mode_at(OPEN_SSH_INTEGRATION_MODES.len()),
            None
        );
    }

    #[test]
    fn security_level_segment_indexes_preserve_approval_timeout() {
        let approval = BridgeSecurityLevel::RequireApproval { timeout_secs: 60 };
        assert_eq!(
            bridge_security_level_index(BridgeSecurityLevel::Standard),
            0
        );
        assert_eq!(bridge_security_level_index(approval), 1);
        assert_eq!(
            bridge_security_level_index(BridgeSecurityLevel::RequireSystemAuth),
            2
        );
        assert_eq!(bridge_security_level_at(1, approval), Some(approval));
        assert_eq!(
            bridge_security_level_at(1, BridgeSecurityLevel::Standard),
            Some(SettingsController::default_bridge_approval_level())
        );
        assert_eq!(bridge_security_level_at(3, approval), None);
    }
}

#[derive(Clone)]
struct ProxyManagementField {
    controller: Entity<SettingsController>,
}

impl ProxyManagementField {
    fn new(controller: Entity<SettingsController>) -> Self {
        Self { controller }
    }
}

impl Field for ProxyManagementField {
    type Element = AnyElement;

    fn render_field(&self, _window: &mut Window, cx: &mut App) -> Self::Element {
        let roles = miaominal_settings::current_theme().material.roles;
        let controller = self.controller.read(cx);
        let forms = controller.forms();
        let picker_options = controller.proxy_management_picker_options();
        let selected_proxy_id = controller.selected_proxy_management_id(cx);
        let has_proxies = !picker_options.is_empty();
        let add_controller = self.controller.clone();
        let edit_controller = self.controller.clone();
        let delete_controller = self.controller.clone();

        h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .child(if has_proxies {
                div()
                    .flex_1()
                    .min_w(px(260.0))
                    .child(
                        md3_select(&forms.proxy_management_select)
                            .id("settings-proxy-management")
                            .w_full()
                            .with_size(Size::Medium)
                            .search_placeholder(i18n::string(
                                "settings.proxies.picker.search_placeholder",
                            ))
                            .empty(|_, _| {
                                crate::ui::components::empty_state::EmptyState::new(
                                    AppIcon::Search,
                                    i18n::string("settings.proxies.picker.no_matches"),
                                )
                                .size(crate::ui::components::empty_state::EmptyStateSize::Inline)
                                .build()
                            }),
                    )
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h(px(34.0))
                    .rounded(px(12.0))
                    .bg(rgb(roles.surface_container_low))
                    .child(
                        crate::ui::components::empty_state::EmptyState::new(
                            gpui_kit::assets::IconName::Network,
                            i18n::string("settings.proxies.empty"),
                        )
                        .size(crate::ui::components::empty_state::EmptyStateSize::Inline)
                        .build(),
                    )
                    .into_any_element()
            })
            .child(icon_button(
                AppIcon::Plus,
                34.0,
                12.0,
                None,
                None,
                Some(roles.outline_variant),
                move |window, cx| {
                    add_controller.update(cx, |controller, cx| {
                        controller.begin_new_proxy(window, cx);
                    });
                },
            ))
            .child(if selected_proxy_id.is_some() {
                icon_button(
                    AppIcon::Edit,
                    34.0,
                    12.0,
                    None,
                    None,
                    Some(roles.outline_variant),
                    move |window, cx| {
                        edit_controller.update(cx, |controller, cx| {
                            if let Some(proxy_id) = controller.selected_proxy_management_id(cx) {
                                controller.begin_edit_proxy(&proxy_id, window, cx);
                            }
                        });
                    },
                )
                .into_any_element()
            } else {
                div()
                    .size(px(34.0))
                    .rounded(px(12.0))
                    .bg(rgb(roles.surface_container_low))
                    .border_color(rgb(roles.outline_variant))
                    .opacity(0.45)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(roles.on_surface_variant))
                    .child(Icon::new(AppIcon::Edit).small())
                    .into_any_element()
            })
            .child(if selected_proxy_id.is_some() {
                icon_button(
                    AppIcon::Trash,
                    34.0,
                    12.0,
                    Some(roles.error_container),
                    Some(roles.on_error_container),
                    None,
                    move |window, cx| {
                        delete_controller.update(cx, |controller, cx| {
                            if let Some(proxy_id) = controller.selected_proxy_management_id(cx) {
                                controller.delete_proxy(&proxy_id, window, cx);
                            }
                        });
                    },
                )
                .into_any_element()
            } else {
                div()
                    .size(px(34.0))
                    .rounded(px(12.0))
                    .bg(rgb(roles.surface_container_low))
                    .border_color(rgb(roles.outline_variant))
                    .opacity(0.45)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(roles.on_surface_variant))
                    .child(Icon::new(AppIcon::Trash).small())
                    .into_any_element()
            })
            .into_any_element()
    }
}

fn about_page(settings: Entity<SettingsController>) -> Vec<SettingGroup> {
    let settings_onboarding = settings.clone();
    let settings_reset_local = settings.clone();

    vec![
        SettingGroup::new(SettingsGroupId::Overview).item(SettingItem::custom("", |_, _| {
            let material = miaominal_settings::current_theme().material;
            let roles = material.roles;
            let text_muted = crate::ui::theme::palette_tone_rgb(
                material.palettes.neutral_variant,
                if material.dark { 65 } else { 50 },
            );

            v_flex()
                .w_full()
                .gap_2()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .justify_center()
                        .text_color(rgb(roles.primary))
                        .child(Icon::from(AppIcon::Miaominal).size(px(96.0))),
                )
                .child(
                    div()
                        .text_size(miaominal_settings::FontSize::Title.scaled())
                        .text_color(rgb(roles.on_surface))
                        .child("Miaominal"),
                )
                .child(
                    div()
                        .text_size(miaominal_settings::FontSize::Input.scaled())
                        .text_color(rgb(roles.on_surface_variant))
                        .child(i18n::string_args(
                            "settings.about.overview.version",
                            &[("version", env!("CARGO_PKG_VERSION"))],
                        )),
                )
                .child(
                    div()
                        .text_size(miaominal_settings::FontSize::Input.scaled())
                        .text_color(rgb(text_muted))
                        .child(i18n::string("settings.about.overview.description")),
                )
                .into_any_element()
        })),
        SettingGroup::new(SettingsGroupId::Licenses)
            .item(
                SettingItem::new(
                    "GPL-3.0-only",
                    LicenseDocumentField(crate::ui::licenses::LicenseDocument::Project),
                )
                .description(i18n::string("settings.about.licenses.project_description")),
            )
            .item(
                SettingItem::new(
                    "settings.about.licenses.third_party",
                    LicenseDocumentField(crate::ui::licenses::LicenseDocument::ThirdParty),
                )
                .description(i18n::string(
                    "settings.about.licenses.third_party_description",
                )),
            ),
        SettingGroup::new(SettingsGroupId::Onboarding).item(
            SettingItem::new(
                "settings.about.onboarding.label",
                OnboardingActionField::new(settings_onboarding),
            )
            .description(i18n::string("settings.about.onboarding.description")),
        ),
        SettingGroup::new(SettingsGroupId::DataDirectory)
            .description(i18n::string("settings.about.data_directory.description"))
            .item(
                SettingItem::new("settings.about.data_directory.label", DataDirectoryField)
                    .stacked()
                    .description(i18n::string(
                        "settings.about.data_directory.item_description",
                    )),
            ),
        SettingGroup::new(SettingsGroupId::Reset).item(
            SettingItem::new(
                "settings.about.reset_local.label",
                ResetLocalDataActionField::new(settings_reset_local),
            )
            .description(i18n::string("settings.about.reset_local.description")),
        ),
    ]
}

#[derive(Clone)]
struct LicenseDocumentField(crate::ui::licenses::LicenseDocument);

impl Field for LicenseDocumentField {
    type Element = Button;

    fn render_field(&self, _: &mut Window, _: &mut App) -> Self::Element {
        let document = self.0;
        let (id, label) = match document {
            crate::ui::licenses::LicenseDocument::Project => (
                "settings-view-project-license",
                i18n::string("settings.about.licenses.view_project"),
            ),
            crate::ui::licenses::LicenseDocument::ThirdParty => (
                "settings-view-third-party-licenses",
                i18n::string("settings.about.licenses.view_third_party"),
            ),
        };
        settings_action_button(id, label, false, move |_, cx| {
            cx.background_executor()
                .spawn(async move {
                    if let Err(error) = document.open() {
                        log::warn!("failed to open license document: {error:#}");
                    }
                })
                .detach();
        })
    }
}

#[derive(Clone)]
struct AppLanguageField {
    controller: Entity<SettingsController>,
}

impl AppLanguageField {
    fn new(controller: Entity<SettingsController>) -> Self {
        Self { controller }
    }
}

impl Field for AppLanguageField {
    type Element = AnyElement;

    fn render_field(&self, _window: &mut Window, cx: &mut App) -> Self::Element {
        let select_state = self.controller.read(cx).forms.language_select.clone();
        let select_options = super::controller::language_select_options();

        settings_select(&select_state, select_options.iter().map(|opt| opt.title()))
    }
}

#[derive(Clone)]
struct MonitorHistoryDurationField {
    controller: Entity<SettingsController>,
}

impl MonitorHistoryDurationField {
    fn new(controller: Entity<SettingsController>) -> Self {
        Self { controller }
    }
}

impl Field for MonitorHistoryDurationField {
    type Element = AnyElement;

    fn render_field(&self, _window: &mut Window, cx: &mut App) -> Self::Element {
        let select_state = self
            .controller
            .read(cx)
            .forms
            .monitor_history_select
            .clone();
        let select_options = super::controller::monitor_history_select_options();

        settings_select(&select_state, select_options.iter().map(|opt| opt.title()))
    }
}

#[derive(Clone)]
struct LocalVaultAutoLockDurationField {
    controller: Entity<SettingsController>,
}

impl LocalVaultAutoLockDurationField {
    fn new(controller: Entity<SettingsController>) -> Self {
        Self { controller }
    }
}

impl Field for LocalVaultAutoLockDurationField {
    type Element = AnyElement;

    fn render_field(&self, _window: &mut Window, cx: &mut App) -> Self::Element {
        let select_state = self
            .controller
            .read(cx)
            .forms
            .local_vault_auto_lock_duration_select
            .clone();
        let select_options = super::controller::local_vault_auto_lock_duration_select_options();

        settings_select(&select_state, select_options.iter().map(|opt| opt.title()))
    }
}

#[derive(Clone)]
struct LastTabCloseBehaviorField {
    controller: Entity<SettingsController>,
}

// Only shown where a system tray exists (Windows and Linux).
#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
#[derive(Clone)]
struct WindowCloseBehaviorField {
    controller: Entity<SettingsController>,
}

#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
impl WindowCloseBehaviorField {
    fn new(controller: Entity<SettingsController>) -> Self {
        Self { controller }
    }
}

impl Field for WindowCloseBehaviorField {
    type Element = AnyElement;

    fn render_field(&self, _window: &mut Window, cx: &mut App) -> Self::Element {
        let select_state = self
            .controller
            .read(cx)
            .forms
            .window_close_behavior_select
            .clone();
        let select_options = super::controller::window_close_behavior_select_options();

        settings_select(&select_state, select_options.iter().map(|opt| opt.title()))
    }
}

impl LastTabCloseBehaviorField {
    fn new(controller: Entity<SettingsController>) -> Self {
        Self { controller }
    }
}

impl Field for LastTabCloseBehaviorField {
    type Element = AnyElement;

    fn render_field(&self, _window: &mut Window, cx: &mut App) -> Self::Element {
        let select_state = self
            .controller
            .read(cx)
            .forms
            .last_tab_close_behavior_select
            .clone();
        let select_options = super::controller::last_tab_close_behavior_select_options();

        settings_select(&select_state, select_options.iter().map(|opt| opt.title()))
    }
}

#[derive(Clone)]
struct ProfileImportSourceField {
    controller: Entity<SettingsController>,
}

impl ProfileImportSourceField {
    fn new(controller: Entity<SettingsController>) -> Self {
        Self { controller }
    }
}

impl Field for ProfileImportSourceField {
    type Element = AnyElement;

    fn render_field(&self, _window: &mut Window, cx: &mut App) -> Self::Element {
        let select_state = self
            .controller
            .read(cx)
            .forms
            .profile_import_source_select
            .clone();
        let select_options = super::controller::profile_import_source_select_options();

        settings_select(&select_state, select_options.iter().map(|opt| opt.title()))
    }
}

#[derive(Clone)]
struct ProfileImportActionField {
    controller: Entity<SettingsController>,
}

impl ProfileImportActionField {
    fn new(controller: Entity<SettingsController>) -> Self {
        Self { controller }
    }
}

impl Field for ProfileImportActionField {
    type Element = Button;

    fn render_field(&self, _window: &mut Window, _cx: &mut App) -> Self::Element {
        let controller = self.controller.clone();

        editor_button_with_id(
            "settings-import-profiles",
            i18n::string("settings.connections.import_action.action"),
            false,
            true,
            false,
            move |_window, cx| {
                controller.update(cx, |controller, cx| {
                    controller.request_profile_import(cx);
                });
            },
        )
    }
}

#[derive(Clone)]
struct FontFamilyField {
    entity: Entity<SettingsController>,
}

impl FontFamilyField {
    fn new(entity: Entity<SettingsController>) -> Self {
        Self { entity }
    }
}

impl Field for FontFamilyField {
    type Element = AnyElement;

    fn render_field(&self, _: &mut Window, cx: &mut App) -> Self::Element {
        let controller = self.entity.read(cx);
        let picker = controller.forms.font_family_picker.clone();
        let entity = self.entity.clone();

        setting_field_with_reset_action(
            font_family_picker("settings-interface-font-family", &picker, Size::Medium, cx),
            false,
            move |window, cx| {
                entity.update(cx, |this, cx| {
                    this.reset_font_family(window, cx);
                });
            },
        )
        .into_any_element()
    }
}

#[derive(Clone)]
struct TerminalFontFamilyField {
    entity: Entity<SettingsController>,
}

impl TerminalFontFamilyField {
    fn new(entity: Entity<SettingsController>) -> Self {
        Self { entity }
    }
}

impl Field for TerminalFontFamilyField {
    type Element = AnyElement;

    fn render_field(&self, _: &mut Window, cx: &mut App) -> Self::Element {
        let controller = self.entity.read(cx);
        let picker = controller.forms.terminal_font_family_picker.clone();
        let entity = self.entity.clone();

        setting_field_with_reset_action(
            font_family_picker("settings-terminal-font-family", &picker, Size::Medium, cx),
            false,
            move |window, cx| {
                entity.update(cx, |this, cx| {
                    this.reset_terminal_font_family(window, cx);
                });
            },
        )
        .into_any_element()
    }
}

#[derive(Clone)]
struct FontFallbacksField {
    entity: Entity<SettingsController>,
}

impl FontFallbacksField {
    fn new(entity: Entity<SettingsController>) -> Self {
        Self { entity }
    }
}

impl Field for FontFallbacksField {
    type Element = AnyElement;

    fn render_field(&self, _: &mut Window, cx: &mut App) -> Self::Element {
        let roles = miaominal_settings::current_theme().material.roles;
        let input = self.entity.read(cx).forms.font_fallbacks_input.clone();
        let entity = self.entity.clone();

        setting_field_with_reset_action(
            div().flex_1().min_w(px(0.0)).child(
                surface_text_input(&input, TextInputSurface::Highest)
                    .with_size(Size::Medium)
                    .text_color(rgb(roles.on_surface))
                    .into_any_element(),
            ),
            false,
            move |window, cx| {
                entity.update(cx, |this, cx| {
                    this.reset_font_fallbacks(window, cx);
                });
            },
        )
        .into_any_element()
    }
}

#[derive(Clone)]
struct SeedColorField {
    entity: Entity<SettingsController>,
}

impl SeedColorField {
    fn new(entity: Entity<SettingsController>) -> Self {
        Self { entity }
    }
}

impl Field for SeedColorField {
    type Element = AnyElement;

    fn render_field(&self, window: &mut Window, cx: &mut App) -> Self::Element {
        let current = self.entity.read(cx).settings().clone();
        let picker = self.entity.read(cx).forms.seed_color_picker.clone();
        let entity = self.entity.clone();
        let material = miaominal_settings::Theme::from_settings(&current).material;
        let desired_color = rgb(material.source);

        if picker.read(cx).value() != Some(desired_color.into()) {
            picker.update(cx, |picker, cx| {
                picker.set_value(desired_color, window, cx);
            });
        }

        let palette_hint = [
            ("settings.appearance.swatches.seed", material.source),
            (
                "settings.appearance.swatches.primary",
                material.roles.primary,
            ),
            (
                "settings.appearance.swatches.secondary",
                material.roles.secondary,
            ),
            (
                "settings.appearance.swatches.tertiary",
                material.roles.tertiary,
            ),
        ]
        .map(|(label, color)| format!("{}  #{:06X}", i18n::string(label), color & 0xffffff))
        .join("\n");
        let featured_colors = vec![
            rgb(material.source).into(),
            rgb(material.roles.primary).into(),
            rgb(material.roles.secondary).into(),
            rgb(material.roles.tertiary).into(),
            rgb(material.extended.success.color).into(),
            rgb(material.extended.warning.color).into(),
        ];

        use crate::ui::components::{button::ButtonCustomVariant, shell_tokens::space};
        use gpui_kit::base::motion::transition;
        let colors = h_flex()
            .gap(space(8.))
            .flex_wrap()
            .children(ACCENTS.into_iter().map(|(hex, color, key)| {
                let selected = current.seed_color.eq_ignore_ascii_case(hex)
                    && current.terminal_color_scheme
                        == miaominal_settings::TerminalColorScheme::ThemeDefault;
                let t = transition(
                    (key, "seed"),
                    if selected { 1f32 } else { 0. },
                    crate::ui::components::animation::indicator_motion(cx),
                    window,
                    cx,
                );
                let settings = entity.clone();
                div()
                    .size(space(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_2()
                    .border_color(rgb(material.roles.primary).opacity(t))
                    .child(
                        Button::new(key)
                            .rounded_full()
                            .p_0()
                            .size(space(22.))
                            .custom(
                                ButtonCustomVariant::new(cx)
                                    .color(rgb(color).into())
                                    .foreground(rgb(0xffffff).into())
                                    .hover(rgb(color).opacity(0.80).into()),
                            )
                            .aria_selected(selected)
                            .tooltip(i18n::string(key))
                            .accessibility_label(i18n::string(key))
                            .child(
                                div()
                                    .opacity(t)
                                    .child(Icon::new(AppIcon::Check).size(space(10. + 6. * t))),
                            )
                            .on_click(move |_, _, cx| {
                                settings.update(cx, |owner, cx| {
                                    owner.update_seed_color(hex.to_owned(), cx);
                                })
                            }),
                    )
            }));
        h_flex()
            .gap(space(12.))
            .items_center()
            .flex_wrap()
            .justify_end()
            .child(colors)
            .child(
                div()
                    .id("settings-palette")
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(palette_hint.clone())
                            .build(window, cx)
                    })
                    .child(setting_field_with_reset_action(
                        ColorPicker::new(&picker)
                            .with_size(Size::Medium)
                            .featured_colors(featured_colors),
                        false,
                        move |window, cx| {
                            entity.update(cx, |owner, cx| {
                                owner.reset_seed_color(window, cx);
                            })
                        },
                    )),
            )
            .into_any_element()
    }
}

#[derive(Clone)]
struct OnboardingActionField {
    controller: Entity<SettingsController>,
}

#[derive(Clone, Copy)]
struct DataDirectoryField;

impl Field for DataDirectoryField {
    type Element = AnyElement;

    fn render_field(&self, _window: &mut Window, _cx: &mut App) -> Self::Element {
        let roles = miaominal_settings::current_theme().material.roles;
        let context = miaominal_paths::initialization_outcome().ok();
        let portable = context
            .as_ref()
            .is_some_and(|context| context.mode() == miaominal_paths::RuntimeMode::Portable);
        let active = context
            .as_ref()
            .map(|context| context.active_data_dir().display().to_string())
            .unwrap_or_else(|| i18n::string("settings.about.data_directory.unavailable"));
        let is_default = context
            .as_ref()
            .is_some_and(|context| context.active_data_dir() == context.default_data_dir());

        v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap_3()
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .px_3()
                    .py_2()
                    .rounded(px(10.0))
                    .bg(rgb(roles.surface_container_high))
                    .text_color(rgb(roles.on_surface_variant))
                    .text_size(miaominal_settings::FontSize::Input.scaled())
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(active),
            )
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .flex_wrap()
                    .child(settings_data_directory_button(
                        "settings-open-data-directory",
                        i18n::string("settings.about.data_directory.open"),
                        move |_, _| {
                            if let Ok(path) = miaominal_paths::active_data_dir()
                                && let Err(error) = open::that(path)
                            {
                                log::warn!("failed to open data directory: {error}");
                            }
                        },
                    ))
                    .child(
                        settings_data_directory_button(
                            "settings-choose-data-directory",
                            i18n::string("settings.about.data_directory.choose"),
                            move |window, cx| {
                                choose_data_directory(window, cx);
                            },
                        )
                        .disabled(portable),
                    )
                    .child(
                        settings_data_directory_button(
                            "settings-restore-default-data-directory",
                            i18n::string("settings.about.data_directory.restore_default"),
                            move |window, cx| {
                                if let Ok(path) = miaominal_paths::default_data_dir() {
                                    request_data_directory_change_confirmation(path, window, cx);
                                }
                            },
                        )
                        .disabled(portable || is_default),
                    ),
            )
            .when(portable, |this| {
                this.child(
                    div()
                        .text_size(miaominal_settings::FontSize::Body.scaled())
                        .child(i18n::string("settings.about.data_directory.portable_hint")),
                )
            })
            .into_any_element()
    }
}

fn choose_data_directory(window: &Window, cx: &mut App) {
    let dialog = rfd::AsyncFileDialog::new()
        .set_parent(window)
        .set_title(i18n::string("settings.about.data_directory.dialog_title"));
    window
        .spawn(cx, async move |cx| {
            let Some(folder) = dialog.pick_folder().await else {
                return;
            };
            let path = folder.path().to_path_buf();
            if let Err(error) = cx.update(move |window, cx| {
                request_data_directory_change_confirmation(path, window, cx);
            }) {
                log::debug!("failed to request data directory confirmation: {error:?}");
            }
        })
        .detach();
}

fn request_data_directory_change_confirmation(
    path: std::path::PathBuf,
    window: &mut Window,
    cx: &mut App,
) {
    let description = i18n::string_args(
        "settings.about.data_directory.confirm_message",
        &[("path", &path.display().to_string())],
    );
    crate::ui::components::prompt::confirm(
        i18n::string("settings.about.data_directory.confirm_title"),
        Some(description),
        gpui_kit::PromptButton::ok(i18n::string("settings.about.data_directory.confirm")),
        window,
        cx,
        move |window, cx| {
            use crate::ui::application::{persistence, preferences};
            preferences::flush(cx);
            let handle = window.window_handle();
            let commit = persistence::write(
                cx,
                false,
                move || miaominal_paths::schedule_data_dir_change(path),
                |_, _| {},
            );
            cx.spawn(async move |cx| match commit.result().await {
                Ok(()) => cx.update(crate::ui::quit_application),
                Err(error) => {
                    let _ = handle.update(cx, |_, window, cx| {
                        log::warn!("failed to schedule data directory change: {error:#}");
                        let error = localized_data_directory_change_error(&error);
                        let notification = error_notification(
                            i18n::string("settings.about.data_directory.failed_title"),
                            i18n::string_args(
                                "settings.about.data_directory.failed",
                                &[("error", &error)],
                            ),
                        );
                        crate::ui::components::notifications::push_app_notification(
                            window,
                            notification,
                            cx,
                        );
                    });
                }
            })
            .detach();
        },
    );
}

fn localized_data_directory_change_error(error: &anyhow::Error) -> String {
    let key = match miaominal_paths::data_directory_change_error_kind(error) {
        miaominal_paths::DataDirectoryChangeErrorKind::PortableMode => {
            "settings.about.data_directory.errors.portable_mode"
        }
        miaominal_paths::DataDirectoryChangeErrorKind::EmbeddedMode => {
            "settings.about.data_directory.errors.embedded_mode"
        }
        miaominal_paths::DataDirectoryChangeErrorKind::RuntimeUnavailable => {
            "settings.about.data_directory.errors.runtime_unavailable"
        }
        miaominal_paths::DataDirectoryChangeErrorKind::TargetUnavailable => {
            "settings.about.data_directory.errors.target_unavailable"
        }
        miaominal_paths::DataDirectoryChangeErrorKind::TargetUnsafeLink => {
            "settings.about.data_directory.errors.target_unsafe_link"
        }
        miaominal_paths::DataDirectoryChangeErrorKind::TargetNotDirectory => {
            "settings.about.data_directory.errors.target_not_directory"
        }
        miaominal_paths::DataDirectoryChangeErrorKind::TargetIsFilesystemRoot => {
            "settings.about.data_directory.errors.target_is_filesystem_root"
        }
        miaominal_paths::DataDirectoryChangeErrorKind::TargetOverlapsSource => {
            "settings.about.data_directory.errors.target_overlaps_source"
        }
        miaominal_paths::DataDirectoryChangeErrorKind::TargetNotEmpty => {
            "settings.about.data_directory.errors.target_not_empty"
        }
        miaominal_paths::DataDirectoryChangeErrorKind::TargetNotWritable => {
            "settings.about.data_directory.errors.target_not_writable"
        }
        miaominal_paths::DataDirectoryChangeErrorKind::BootstrapUnavailable => {
            "settings.about.data_directory.errors.bootstrap_unavailable"
        }
        miaominal_paths::DataDirectoryChangeErrorKind::Unknown => {
            "settings.about.data_directory.errors.unknown"
        }
    };
    i18n::string(key)
}

impl OnboardingActionField {
    fn new(controller: Entity<SettingsController>) -> Self {
        Self { controller }
    }
}

impl Field for OnboardingActionField {
    type Element = Button;

    fn render_field(&self, _: &mut Window, _: &mut App) -> Self::Element {
        let controller = self.controller.clone();

        settings_action_button(
            "settings-show-onboarding",
            i18n::string("settings.about.onboarding.action"),
            false,
            move |_, cx| {
                controller.update(cx, |controller, cx| {
                    controller.open_onboarding(cx);
                });
            },
        )
    }
}

#[derive(Clone)]
struct ResetLocalDataActionField {
    controller: Entity<SettingsController>,
}

impl ResetLocalDataActionField {
    fn new(controller: Entity<SettingsController>) -> Self {
        Self { controller }
    }
}

impl Field for ResetLocalDataActionField {
    type Element = Button;

    fn render_field(&self, _: &mut Window, cx: &mut App) -> Self::Element {
        let controller = self.controller.clone();
        let disabled = controller.read(cx).local_data_reset_in_progress();

        editor_button_with_id(
            "settings-reset-local-data",
            i18n::string("settings.about.reset_local.action"),
            false,
            true,
            disabled,
            move |_, cx| {
                controller.update(cx, |controller, cx| {
                    if !controller.local_data_reset_in_progress() {
                        controller
                            .set_local_data_reset_confirm(Some(PendingLocalDataResetConfirmState));
                        cx.notify();
                    }
                });
            },
        )
    }
}

fn settings_action_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    primary: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Button {
    editor_button_with_id(id, label, primary, true, false, on_click)
}

fn settings_compact_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Button {
    editor_button_with_id(id, label, false, false, false, on_click)
}

fn settings_data_directory_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Button {
    settings_compact_button(id, label, on_click)
        .min_w(px(104.0))
        .min_h(px(34.0))
}

struct CursorField(Entity<SettingsController>);

impl Field for CursorField {
    type Element = SegmentedSwitch;
    fn render_field(&self, _: &mut Window, cx: &mut App) -> Self::Element {
        let styles = miaominal_settings::TerminalCursorStyle::ALL;
        let current = self.0.read(cx).settings().terminal_cursor_style;
        let mut switch = SegmentedSwitch::new("settings-cursor").width(204.);
        for (i, style) in styles.into_iter().enumerate() {
            switch = switch.item(terminal_cursor_style_label(style));
            if style == current {
                switch = switch.selected_index(i);
            }
        }
        let settings = self.0.clone();
        switch.on_click(move |i, _, cx| {
            settings.update(cx, |owner, cx| {
                owner.set_terminal_cursor_style(styles[i], cx)
            })
        })
    }
}

#[derive(Clone)]
enum Stepper {
    Interface(Entity<SettingsController>),
    Terminal(Entity<SettingsController>),
    Line(Entity<SettingsController>),
    Recent(Entity<SettingsController>),
    Keepalive(Entity<SettingsController>),
}

impl Field for Stepper {
    type Element = gpui_kit::Div;
    fn render_field(&self, window: &mut Window, cx: &mut App) -> Self::Element {
        use crate::ui::components::{ContentMotion, shell_tokens::space};
        use miaominal_settings::{
            FONT_SIZE_MAX, FONT_SIZE_MIN, LINE_HEIGHT_MAX, LINE_HEIGHT_MIN,
            RECENT_CONNECTIONS_COUNT_MAX, RECENT_CONNECTIONS_COUNT_MIN, SSH_KEEPALIVE_MAX_MAX,
            SSH_KEEPALIVE_MAX_MIN, STEP,
        };
        let (entity, id, value, min, max) = match self {
            Self::Interface(e) => (
                e,
                "settings-interface-font-size",
                e.read(cx).settings().interface_font_size,
                FONT_SIZE_MIN,
                FONT_SIZE_MAX,
            ),
            Self::Terminal(e) => (
                e,
                "settings-terminal-font-size",
                e.read(cx).settings().terminal_font_size,
                FONT_SIZE_MIN,
                FONT_SIZE_MAX,
            ),
            Self::Line(e) => (
                e,
                "settings-line-height",
                e.read(cx).settings().line_height,
                LINE_HEIGHT_MIN,
                LINE_HEIGHT_MAX,
            ),
            Self::Recent(e) => (
                e,
                "settings-recent-count",
                e.read(cx).settings().recent_connections_count as f32,
                RECENT_CONNECTIONS_COUNT_MIN as f32,
                RECENT_CONNECTIONS_COUNT_MAX as f32,
            ),
            Self::Keepalive(e) => (
                e,
                "settings-keepalive-max",
                e.read(cx).settings().ssh_keepalive_max as f32,
                SSH_KEEPALIVE_MAX_MIN as f32,
                SSH_KEEPALIVE_MAX_MAX as f32,
            ),
        };
        let text = match self {
            Self::Recent(_) if value == 0. => i18n::string("settings.values.off"),
            Self::Recent(_) => value.to_string(),
            Self::Keepalive(_) => i18n::string_args(
                "settings.navigation.attempts",
                &[("count", &value.to_string())],
            ),
            _ => format!("{value} px"),
        };
        let roles = miaominal_settings::current_theme().material.roles;
        let t = ContentMotion::progress(id, value.to_bits() as usize, window, cx);
        let step = |delta: i16, suffix: &str, icon, disabled| {
            let entity = entity.clone();
            let field = self.clone();
            Button::new(SharedString::from(format!("{id}-{suffix}")))
                .ghost()
                .rounded_full()
                .p_0()
                .size(space(32.))
                .accessibility_label(if delta < 0 { "−" } else { "+" })
                .disabled(disabled)
                .child(
                    Icon::new(icon)
                        .size(space(16.))
                        .text_color(rgb(roles.primary)),
                )
                .on_click(move |_, _, cx| {
                    entity.update(cx, |owner, cx| {
                        let diff = delta as f32 * STEP;
                        match field {
                            Self::Interface(_) => {
                                owner.adjust_interface_font_size(diff, cx);
                            }
                            Self::Terminal(_) => {
                                owner.adjust_terminal_font_size(diff, cx);
                            }
                            Self::Line(_) => {
                                owner.adjust_line_height(diff, cx);
                            }
                            Self::Recent(_) => owner.adjust_recent_connections_count(delta, cx),
                            Self::Keepalive(_) => owner.set_ssh_keepalive_max(
                                owner
                                    .settings()
                                    .ssh_keepalive_max
                                    .saturating_add_signed(delta as i32),
                                cx,
                            ),
                        }
                    })
                })
        };
        h_flex()
            .w(space(154.))
            .h(space(36.))
            .px(space(3.))
            .rounded_full()
            .bg(rgb(roles.surface_container_highest))
            .child(step(-1, "dec", AppIcon::Minimize, value <= min))
            .child(
                div()
                    .flex_1()
                    .text_center()
                    .text_size(space(13.))
                    .relative()
                    .top(space(4. * (1. - t)))
                    .opacity(0.35 + t * 0.65)
                    .child(text),
            )
            .child(step(1, "inc", AppIcon::Plus, value >= max))
    }
}

fn ai_providers_page(settings: Entity<SettingsController>) -> Vec<SettingGroup> {
    vec![
        SettingGroup::new(SettingsGroupId::AiProviders)
            .description(i18n::string(
                "settings.ai_providers.providers_group.description",
            ))
            .item(
                SettingItem::custom("settings.ai_providers.saved.label", {
                    let settings = settings.clone();
                    move |_, cx| render_ai_provider_selector(settings.clone(), Size::Medium, cx)
                })
                .stacked()
                .description(i18n::string("settings.ai_providers.saved.description")),
            ),
        web_search_settings_group(settings.clone()),
        agent_safety_settings_group(settings),
    ]
}

fn agent_safety_settings_group(settings: Entity<SettingsController>) -> SettingGroup {
    SettingGroup::new(SettingsGroupId::AgentSafety)
        .description(i18n::string("settings.agent_safety.group.description"))
        .item(
            switch_setting(
                &settings,
                "settings.agent_safety.auto_approve_dangerous.label",
                |this| this.settings().agent_auto_approve_dangerous,
                SettingsController::set_agent_auto_approve_dangerous,
            )
            .description(i18n::string(
                "settings.agent_safety.auto_approve_dangerous.description",
            )),
        )
}

fn web_search_settings_group(settings: Entity<SettingsController>) -> SettingGroup {
    SettingGroup::new(SettingsGroupId::WebSearch)
        .description(i18n::string("settings.web_search.group.description"))
        .items(vec![
            switch_setting(
                &settings,
                "settings.web_search.enabled.label",
                |this| this.settings().web_search.enabled,
                SettingsController::set_web_search_enabled,
            )
            .description(i18n::string("settings.web_search.enabled.description")),
            SettingItem::custom("settings.web_search.kind.label", {
                let settings = settings.clone();
                move |_, cx| render_web_search_config_field(settings.clone(), cx)
            })
            .description(i18n::string("settings.web_search.kind.description")),
        ])
}

fn render_web_search_config_field(settings: Entity<SettingsController>, cx: &App) -> AnyElement {
    let roles = miaominal_settings::current_theme().material.roles;
    let web_search = settings.read(cx).settings().web_search.clone();
    let provider_label = i18n::string(web_search_provider_kind_label_key(web_search.kind));
    let save_in_progress = settings.read(cx).web_search_save_in_progress();
    let settings_edit = settings.clone();

    h_flex()
        .w_full()
        .gap_2()
        .items_center()
        .child(
            div()
                .flex_1()
                .min_w(px(220.0))
                .px_3()
                .py_2()
                .rounded(px(10.0))
                .bg(rgb(roles.surface_container_high))
                .text_color(rgb(roles.on_surface))
                .text_size(miaominal_settings::FontSize::Input.scaled())
                .child(provider_label),
        )
        .child(if save_in_progress {
            div()
                .id("web-search-config-entry-spinner")
                .size(px(34.0))
                .rounded(px(12.0))
                .flex()
                .items_center()
                .justify_center()
                .child(md3_spinner(16.0))
                .into_any_element()
        } else {
            icon_button(
                AppIcon::Edit,
                34.0,
                12.0,
                None,
                None,
                Some(roles.outline_variant),
                move |window, cx| {
                    settings_edit.update(cx, |controller, cx| {
                        controller.open_web_search_config_popup(window, cx);
                    });
                },
            )
            .into_any_element()
        })
        .into_any_element()
}

fn render_ai_provider_selector(
    settings: Entity<SettingsController>,
    size: Size,
    cx: &App,
) -> AnyElement {
    let roles = miaominal_settings::current_theme().material.roles;
    let select = settings.read(cx).forms().ai_provider_select;
    let selected_provider_id = settings.read(cx).selected_ai_provider_id(cx);
    let settings_new = settings.clone();
    let settings_edit = settings.clone();

    v_flex()
        .w_full()
        .gap_3()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(260.0))
                        .child(md3_select(&select).with_size(size).w_full()),
                )
                .child(icon_button(
                    AppIcon::Plus,
                    34.0,
                    12.0,
                    None,
                    None,
                    Some(roles.outline_variant),
                    move |window, cx| {
                        settings_new.update(cx, |controller, cx| {
                            controller.start_new_ai_provider(window, cx);
                        });
                    },
                ))
                .child(if selected_provider_id.is_some() {
                    icon_button(
                        AppIcon::Edit,
                        34.0,
                        12.0,
                        None,
                        None,
                        Some(roles.outline_variant),
                        move |window, cx| {
                            settings_edit.update(cx, |controller, cx| {
                                if let Some(provider_id) = controller.selected_ai_provider_id(cx) {
                                    controller.edit_ai_provider(provider_id, window, cx);
                                }
                            });
                        },
                    )
                    .into_any_element()
                } else {
                    div()
                        .size(px(34.0))
                        .rounded(px(12.0))
                        .bg(rgb(roles.surface_container_low))
                        .border_color(rgb(roles.outline_variant))
                        .opacity(0.45)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(roles.on_surface_variant))
                        .child(Icon::new(AppIcon::Edit).small())
                        .into_any_element()
                }),
        )
        .into_any_element()
}

fn key_bindings_page(entity: Entity<SettingsController>) -> Vec<SettingGroup> {
    let workspace_slots = [
        KeyBindingSlot::NextTab,
        KeyBindingSlot::CloseTab,
        KeyBindingSlot::ReopenTab,
        KeyBindingSlot::OpenSettings,
    ];
    let terminal_slots = [
        KeyBindingSlot::Copy,
        KeyBindingSlot::Paste,
        KeyBindingSlot::Search,
        KeyBindingSlot::PrevCommand,
        KeyBindingSlot::NextCommand,
        KeyBindingSlot::SplitRight,
        KeyBindingSlot::SplitDown,
        KeyBindingSlot::ClosePane,
    ];

    let workspace_items = key_binding_items(entity.clone(), &workspace_slots);
    let terminal_items = key_binding_items(entity.clone(), &terminal_slots);

    vec![
        SettingGroup::new(SettingsGroupId::WorkspaceKeys)
            .description(i18n::string(
                "settings.key_bindings.workspace_group.description",
            ))
            .items(workspace_items),
        SettingGroup::new(SettingsGroupId::TerminalKeys)
            .description(i18n::string(
                "settings.key_bindings.terminal_group.description",
            ))
            .items(terminal_items),
        SettingGroup::new(SettingsGroupId::Mouse)
            .description(i18n::string(
                "settings.key_bindings.mouse_group.description",
            ))
            .items(vec![
                switch_setting(
                    &entity,
                    "settings.key_bindings.free_type_mode.label",
                    |this| this.settings().terminal_free_type_mode,
                    SettingsController::set_terminal_free_type_mode,
                )
                .description(i18n::string(
                    "settings.key_bindings.free_type_mode.description",
                )),
                SettingItem::new(
                    "settings.key_bindings.right_click.label",
                    TerminalRightClickBehaviorField::new(entity.clone()),
                )
                .description(i18n::string(
                    "settings.key_bindings.right_click.description",
                )),
                switch_setting(
                    &entity,
                    "settings.key_bindings.shift_right_click.label",
                    |this| this.settings().terminal_shift_right_click_context_menu,
                    SettingsController::set_terminal_shift_right_click_context_menu,
                )
                .description(i18n::string(
                    "settings.key_bindings.shift_right_click.description",
                )),
            ]),
    ]
}

fn key_binding_items(
    entity: Entity<SettingsController>,
    slots: &[KeyBindingSlot],
) -> Vec<SettingItem> {
    slots
        .iter()
        .copied()
        .map(|slot| {
            SettingItem::new(
                slot.label_key(),
                KeyBindingCaptureField::new(entity.clone(), slot),
            )
            .description(slot.description())
        })
        .collect()
}

#[derive(Clone)]
struct TerminalRightClickBehaviorField {
    controller: Entity<SettingsController>,
}

impl TerminalRightClickBehaviorField {
    fn new(controller: Entity<SettingsController>) -> Self {
        Self { controller }
    }
}

impl Field for TerminalRightClickBehaviorField {
    type Element = AnyElement;

    fn render_field(&self, _window: &mut Window, cx: &mut App) -> Self::Element {
        let select_state = self
            .controller
            .read(cx)
            .forms
            .terminal_right_click_behavior_select
            .clone();
        let select_options = super::controller::terminal_right_click_behavior_select_options();

        settings_select(&select_state, select_options.iter().map(|opt| opt.title()))
    }
}

#[derive(Clone)]
struct SyncProviderField {
    controller: Entity<SettingsController>,
}

impl SyncProviderField {
    fn new(controller: Entity<SettingsController>) -> Self {
        Self { controller }
    }
}

impl Field for SyncProviderField {
    type Element = AnyElement;

    fn render_field(&self, _window: &mut Window, cx: &mut App) -> Self::Element {
        let select_state = self.controller.read(cx).forms().sync_provider_select;
        let selected_provider = select_state
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(self.controller.read(cx).sync_config().provider);
        let roles = miaominal_settings::current_theme().material.roles;
        let controller = self.controller.clone();

        h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w(px(240.0))
                    .child(md3_select(&select_state).with_size(Size::Medium).w_full()),
            )
            .child(if selected_provider == SyncProvider::None {
                div()
                    .size(px(34.0))
                    .rounded(px(12.0))
                    .bg(rgb(roles.surface_container_low))
                    .border_color(rgb(roles.outline_variant))
                    .opacity(0.45)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(roles.on_surface_variant))
                    .child(Icon::new(AppIcon::Edit).small())
                    .into_any_element()
            } else {
                icon_button(
                    AppIcon::Edit,
                    34.0,
                    12.0,
                    None,
                    None,
                    Some(roles.outline_variant),
                    move |window, cx| {
                        controller.update(cx, |controller, cx| {
                            controller.open_selected_sync_provider_config_popup(window, cx);
                        });
                    },
                )
                .into_any_element()
            })
            .into_any_element()
    }
}

#[derive(Clone)]
struct KeyBindingCaptureField {
    controller: Entity<SettingsController>,
    slot: KeyBindingSlot,
}

impl KeyBindingCaptureField {
    fn new(controller: Entity<SettingsController>, slot: KeyBindingSlot) -> Self {
        Self { controller, slot }
    }
}

impl Field for KeyBindingCaptureField {
    type Element = AnyElement;

    fn render_field(&self, _window: &mut Window, cx: &mut App) -> Self::Element {
        let settings_controller = self.controller.read(cx);
        let settings = settings_controller.settings().clone();
        let is_recording = settings_controller.recording_binding() == Some(self.slot);
        let capture_focus = settings_controller.forms.key_capture_focus.clone();
        let pending_preview = settings_controller.pending_preview().map(str::to_owned);
        let has_pending_binding = settings_controller.pending_binding().is_some();
        let roles = miaominal_settings::current_theme().material.roles;

        let current_binding = match self.slot {
            KeyBindingSlot::NextTab => settings.key_bindings.next_tab.display(),
            KeyBindingSlot::CloseTab => settings.key_bindings.close_tab.display(),
            KeyBindingSlot::ReopenTab => settings.key_bindings.reopen_tab.display(),
            KeyBindingSlot::OpenSettings => settings.key_bindings.open_settings.display(),
            KeyBindingSlot::Copy => settings.key_bindings.copy.display(),
            KeyBindingSlot::Paste => settings.key_bindings.paste.display(),
            KeyBindingSlot::Search => settings.key_bindings.search.display(),
            KeyBindingSlot::SplitRight => settings.key_bindings.split_right.display(),
            KeyBindingSlot::SplitDown => settings.key_bindings.split_down.display(),
            KeyBindingSlot::ClosePane => settings.key_bindings.close_pane.display(),
            KeyBindingSlot::PrevCommand => settings.key_bindings.prev_command.display(),
            KeyBindingSlot::NextCommand => settings.key_bindings.next_command.display(),
        };

        let controller = self.controller.clone();
        let slot = self.slot;
        let controller_for_change = self.controller.clone();
        let controller_for_reset = self.controller.clone();

        let field = h_flex()
            .w_full()
            .justify_end()
            .gap_3()
            .items_center()
            .when(is_recording, |this| {
                let controller_capture = controller.clone();
                let preview_text: SharedString = match &pending_preview {
                    Some(p) => SharedString::from(p.clone()),
                    None => i18n::string("settings.key_bindings.capture.press_combo").into(),
                };
                // Show a different bg when a valid binding is staged
                let capture_bg = if has_pending_binding {
                    roles.secondary_container
                } else {
                    roles.primary_container
                };
                let capture_fg = if has_pending_binding {
                    roles.on_secondary_container
                } else {
                    roles.on_primary_container
                };
                let controller_save = controller.clone();
                let controller_cancel = controller.clone();
                let roles_save = roles;
                this.child(
                    v_flex()
                        .flex_1()
                        .gap_1()
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "key-capture-{}",
                                    slot.label_key()
                                )))
                                .track_focus(&capture_focus)
                                .w_full()
                                .px_3()
                                .py_2()
                                .rounded(px(14.0))
                                .bg(rgb(capture_bg))
                                .text_color(rgb(capture_fg))
                                .text_size(miaominal_settings::FontSize::Subheading.scaled())
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .child(preview_text)
                                .on_key_down(move |event: &KeyDownEvent, _window, cx| {
                                    let ks = &event.keystroke;
                                    let key = ks.key.as_str();
                                    let is_modifier_only = matches!(
                                        key,
                                        "control" | "alt" | "shift" | "meta" | "super"
                                    );
                                    let has_required_modifier = ks.modifiers.control
                                        || ks.modifiers.alt
                                        || ks.modifiers.platform;
                                    let binding = if has_required_modifier && !is_modifier_only {
                                        Some(KeyBinding::with_platform(
                                            ks.modifiers.control,
                                            ks.modifiers.shift,
                                            ks.modifiers.alt,
                                            ks.modifiers.platform,
                                            ks.key.to_lowercase(),
                                        ))
                                    } else {
                                        None
                                    };
                                    let preview = format_keystroke_preview(ks);
                                    controller_capture.update(cx, |this, cx| {
                                        this.update_key_preview(preview, binding, cx);
                                    });
                                }),
                        )
                        .child(
                            div()
                                .text_size(miaominal_settings::FontSize::Body.scaled())
                                .text_color(rgb(roles.on_surface_variant))
                                .child(SharedString::from(i18n::string(
                                    "settings.key_bindings.capture.esc_to_cancel",
                                ))),
                        ),
                )
                .when(has_pending_binding, |this| {
                    this.child(icon_button(
                        AppIcon::Check,
                        28.0,
                        8.0,
                        Some(roles_save.secondary_container),
                        Some(roles_save.on_secondary_container),
                        None,
                        move |_window, cx| {
                            controller_save.update(cx, |this, cx| {
                                this.accept_pending_key_binding(cx);
                            });
                        },
                    ))
                })
                .child(icon_button(
                    AppIcon::Close,
                    28.0,
                    8.0,
                    None,
                    None,
                    None,
                    move |_window, cx| {
                        controller_cancel.update(cx, |this, cx| {
                            this.cancel_recording_key_binding(cx);
                        });
                    },
                ))
            })
            .when(!is_recording, |this| {
                this.child(
                    pill_label(
                        current_binding,
                        roles.surface_container_high,
                        roles.on_surface,
                    )
                    .py_1()
                    .rounded(px(10.0))
                    .text_size(miaominal_settings::FontSize::Input.scaled())
                    .font_weight(gpui_kit::FontWeight::MEDIUM),
                )
            })
            .when(!is_recording, |this| {
                this.child(icon_button(
                    AppIcon::Edit,
                    28.0,
                    8.0,
                    None,
                    None,
                    None,
                    move |window, cx| {
                        controller_for_change.update(cx, |this, cx| {
                            this.begin_recording_key_binding(slot, window, cx);
                        });
                    },
                ))
            })
            .when(!is_recording, |this| {
                this.child(icon_button(
                    AppIcon::Rotate,
                    28.0,
                    8.0,
                    None,
                    None,
                    None,
                    move |_window, cx| {
                        controller_for_reset.update(cx, |this, cx| {
                            this.reset_key_binding(slot, cx);
                        });
                    },
                ))
            })
            .into_any_element();
        crate::ui::components::ContentMotion::fields(
            ("key-binding-motion", slot as usize),
            usize::from(is_recording),
            field,
        )
        .duration(crate::ui::components::animation::CONTAINER_TRANSITION_DURATION)
        .into_any_element()
    }
}

fn format_keystroke_preview(ks: &gpui_kit::Keystroke) -> String {
    let mut parts = String::new();
    if ks.modifiers.platform {
        #[cfg(target_os = "macos")]
        parts.push_str("Cmd+");
        #[cfg(not(target_os = "macos"))]
        parts.push_str("Super+");
    }
    if ks.modifiers.control {
        parts.push_str(&i18n::string("settings.key_bindings.capture.modifier.ctrl"));
    }
    if ks.modifiers.alt {
        parts.push_str(&i18n::string("settings.key_bindings.capture.modifier.alt"));
    }
    if ks.modifiers.shift {
        parts.push_str(&i18n::string(
            "settings.key_bindings.capture.modifier.shift",
        ));
    }
    let key_upper = ks.key.to_uppercase();
    if matches!(
        key_upper.as_str(),
        "CONTROL" | "ALT" | "SHIFT" | "META" | "SUPER"
    ) {
        parts.push('-');
    } else {
        parts.push_str(&key_upper);
    }
    parts
}

fn sync_groups(settings: Entity<SettingsController>) -> Vec<SettingGroup> {
    let mut groups = vec![
        sync_status_group(settings.clone()),
        sync_auto_sync_group(settings.clone()),
        sync_encryption_group(settings.clone()),
        sync_provider_group(settings),
    ];
    groups.push(sync_local_only_group());
    groups
}

fn sync_local_only_group() -> SettingGroup {
    SettingGroup::new(SettingsGroupId::LocalOnly)
        .description(i18n::string("settings.sync.local_only_hint"))
}

fn sync_vault_group(settings: Entity<SettingsController>) -> SettingGroup {
    SettingGroup::new(SettingsGroupId::Vault)
        .description(i18n::string("settings.sync.vault_group.description"))
        .items(vec![
            SettingItem::custom("settings.sync.vault.status.label", {
                let settings = settings.clone();
                move |_, cx| {
                    let controller = settings.read(cx);
                    let disable_in_progress = controller.local_vault_disable_in_progress();
                    let status_text = controller.local_vault_status_label();
                    let show_lock = controller.local_vault_status() == LocalVaultStatus::Unlocked;
                    let action = show_lock.then(|| {
                        let settings = settings.clone();
                        settings_action_button(
                            "local-vault-lock",
                            i18n::string("settings.sync.vault.actions.lock"),
                            false,
                            move |_window, cx| {
                                settings.update(cx, |controller, cx| {
                                    controller.emit(
                                        AppCommand::VaultActionRequested(
                                            LocalVaultActionRequest::lock(),
                                        ),
                                        cx,
                                    );
                                });
                            },
                        )
                        .disabled(disable_in_progress)
                    });
                    render_text_action_field(status_text, action)
                }
            })
            .description(i18n::string("settings.sync.vault.status.description")),
            SettingItem::custom("settings.sync.vault.passphrase.label", {
                let settings = settings.clone();
                move |_, cx| {
                    let controller = settings.read(cx);
                    let disable_in_progress = controller.local_vault_disable_in_progress();
                    let needs_passphrase = controller.local_vault_requires_passphrase();
                    let can_change_passphrase = controller.local_vault_can_change_passphrase();
                    if needs_passphrase || can_change_passphrase {
                        let popup_mode = if needs_passphrase {
                            LocalVaultPassphrasePopupMode::PrimaryAction
                        } else {
                            LocalVaultPassphrasePopupMode::ChangePassphrase
                        };
                        let action_label =
                            controller.local_vault_passphrase_popup_title(popup_mode);
                        let settings = settings.clone();
                        render_supporting_action_field(
                            settings_action_button(
                                "local-vault-passphrase-sheet",
                                action_label,
                                false,
                                move |window, cx| {
                                    settings.update(cx, |controller, cx| {
                                        controller.open_local_vault_passphrase_popup(
                                            popup_mode, window, cx,
                                        );
                                    });
                                },
                            )
                            .disabled(disable_in_progress),
                        )
                    } else {
                        render_text_action_field(
                            i18n::string("settings.sync.vault.passphrase.unlocked_hint"),
                            None,
                        )
                    }
                }
            })
            .description(i18n::string("settings.sync.vault.passphrase.description")),
            SettingItem::new(
                "settings.sync.vault.auto_lock_duration.label",
                LocalVaultAutoLockDurationField::new(settings.clone()),
            )
            .description(i18n::string(
                "settings.sync.vault.auto_lock_duration.description",
            )),
            SettingItem::custom("settings.sync.vault.disable.label", {
                let settings = settings.clone();
                move |_, cx| {
                    let controller = settings.read(cx);
                    let disable_in_progress = controller.local_vault_disable_in_progress();
                    if disable_in_progress {
                        v_flex()
                            .w_full()
                            .gap_3()
                            .child(
                                h_flex().w_full().justify_end().child(
                                    div()
                                        .id("local-vault-disable-spinner")
                                        .min_w(px(116.0))
                                        .min_h(px(32.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(md3_spinner(18.0)),
                                ),
                            )
                            .into_any_element()
                    } else if controller.local_vault_can_disable() {
                        let settings = settings.clone();
                        settings_action_button(
                            "local-vault-disable",
                            i18n::string("settings.sync.vault.actions.disable"),
                            false,
                            move |window, cx| {
                                settings.update(cx, |controller, cx| {
                                    controller.open_local_vault_disable_confirm(window, cx);
                                });
                            },
                        )
                        .into_any_element()
                    } else {
                        editor_button_with_id(
                            "local-vault-disable-disabled",
                            i18n::string("settings.sync.vault.actions.disable"),
                            false,
                            true,
                            true,
                            |_, _| {},
                        )
                        .into_any_element()
                    }
                }
            })
            .description(i18n::string("settings.sync.vault.disable.description")),
        ])
}

fn sync_provider_group(settings: Entity<SettingsController>) -> SettingGroup {
    SettingGroup::new(SettingsGroupId::SyncProvider)
        .description(i18n::string("settings.sync.provider_group.description"))
        .item(
            SettingItem::new(
                "settings.sync.provider.backend.label",
                SyncProviderField::new(settings),
            )
            .description(i18n::string("settings.sync.provider.backend.description")),
        )
}

fn setting_value(text: String) -> gpui_kit::Div {
    let roles = miaominal_settings::current_theme().material.roles;
    div()
        .min_w_0()
        .text_right()
        .text_size(miaominal_settings::FontSize::Input.scaled())
        .text_color(rgb(roles.on_surface_variant))
        .child(text)
}

fn render_text_action_field(text: String, action: Option<Button>) -> AnyElement {
    h_flex()
        .w_full()
        .justify_end()
        .gap_3()
        .items_center()
        .child(setting_value(text))
        .children(action)
        .into_any_element()
}

fn render_supporting_action_field(action: Button) -> AnyElement {
    v_flex()
        .w_full()
        .gap_3()
        .child(h_flex().w_full().justify_end().child(action))
        .into_any_element()
}

fn render_text_actions_field(text: String, actions: Vec<AnyElement>) -> AnyElement {
    let roles = miaominal_settings::current_theme().material.roles;

    v_flex()
        .w_full()
        .gap_3()
        .child(
            div()
                .min_w(px(0.0))
                .text_size(miaominal_settings::FontSize::Input.scaled())
                .text_color(rgb(roles.on_surface_variant))
                .child(text),
        )
        .child(h_flex().w_full().justify_end().gap_3().children(actions))
        .into_any_element()
}

fn sync_encryption_group(settings: Entity<SettingsController>) -> SettingGroup {
    SettingGroup::new(SettingsGroupId::SyncEncryption)
        .description(i18n::string("settings.sync.encryption_group.description"))
        .item(
            SettingItem::custom("settings.sync.encryption.passphrase.label", {
                let settings = settings.clone();
                move |_, cx| {
                    let configured = settings.read(cx).passphrase_is_set();
                    let operation_in_progress =
                        settings.read(cx).sync_passphrase_operation_in_progress();
                    let status_text = i18n::string(if configured {
                        "settings.sync.encryption.passphrase.configured_hint"
                    } else {
                        "settings.sync.encryption.passphrase.unconfigured_hint"
                    });

                    if operation_in_progress {
                        return render_text_actions_field(
                            status_text,
                            vec![
                                div()
                                    .id("settings-sync-passphrase-spinner")
                                    .min_w(px(116.0))
                                    .min_h(px(32.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(md3_spinner(18.0))
                                    .into_any_element(),
                            ],
                        );
                    }

                    let action_label = settings.read(cx).sync_passphrase_action_label();
                    let clear_label = settings.read(cx).sync_passphrase_clear_action_label();
                    let settings_open = settings.clone();
                    let mut actions = vec![
                        settings_action_button(
                            "sync-passphrase-open",
                            action_label,
                            !configured,
                            move |window, cx| {
                                settings_open.update(cx, |controller, cx| {
                                    controller.open_sync_passphrase_popup(window, cx);
                                });
                            },
                        )
                        .into_any_element(),
                    ];

                    if configured {
                        let settings_clear = settings.clone();
                        actions.push(
                            settings_action_button(
                                "sync-passphrase-clear",
                                clear_label,
                                false,
                                move |_window, cx| {
                                    settings_clear.update(cx, |controller, cx| {
                                        controller.open_sync_passphrase_clear_confirm_popup(cx);
                                    });
                                },
                            )
                            .into_any_element(),
                        );
                    }

                    render_text_actions_field(status_text, actions)
                }
            })
            .stacked()
            .description(i18n::string(
                "settings.sync.encryption.passphrase.description",
            )),
        )
}

fn sync_status_group(settings: Entity<SettingsController>) -> SettingGroup {
    SettingGroup::new(SettingsGroupId::SyncStatus)
        .description(i18n::string("settings.sync.status_group.description"))
        .items(vec![
            SettingItem::custom("settings.sync.status.last_synced.label", {
                let settings = settings.clone();
                move |_, cx| {
                    let last_sync_at = settings.read(cx).sync_config().last_sync_at;
                    let text = if last_sync_at == 0 {
                        i18n::string("settings.sync.status.last_synced.never")
                    } else {
                        use std::time::{Duration, UNIX_EPOCH};
                        let system_time = UNIX_EPOCH + Duration::from_secs(last_sync_at);
                        format_local_timestamp(Some(system_time)).to_string()
                    };
                    setting_value(text)
                }
            })
            .description(i18n::string("settings.sync.status.last_synced.description")),
            SettingItem::custom("settings.sync.status.state.label", {
                let settings = settings.clone();
                move |_, cx| {
                    use gpui_kit::TestSupportExt as _;
                    setting_value(sync_status_summary(settings.read(cx).sync_status()))
                        .id("settings-sync-state")
                        .test_support()
                }
            })
            .description(i18n::string("settings.sync.status.state.description")),
            SettingItem::custom("settings.sync.status.action.label", move |_, cx| {
                let settings = settings.clone();
                let disabled = matches!(settings.read(cx).sync_status(), SyncStatus::Syncing);

                editor_button_with_id(
                    "sync-now-button",
                    i18n::string("settings.sync.status.action.label"),
                    true,
                    true,
                    disabled,
                    move |window, cx| {
                        settings.update(cx, |controller, cx| {
                            controller.trigger_sync_now(window, cx);
                        });
                    },
                )
                .into_any_element()
            })
            .description(i18n::string("settings.sync.status.action.description")),
        ])
}

fn auto_sync_phase_label(phase: miaominal_services::AutoSyncPhase) -> String {
    let key = match phase {
        miaominal_services::AutoSyncPhase::CheckingCapability => {
            "settings.sync.capability.checking"
        }
        miaominal_services::AutoSyncPhase::PausedCapability => "settings.sync.capability.paused",
        miaominal_services::AutoSyncPhase::Disabled => "settings.sync.auto_sync.status.disabled",
        miaominal_services::AutoSyncPhase::Watching => "settings.sync.auto_sync.status.watching",
        miaominal_services::AutoSyncPhase::Debouncing => {
            "settings.sync.auto_sync.status.debouncing"
        }
        miaominal_services::AutoSyncPhase::Pushing => "settings.sync.auto_sync.status.pushing",
        miaominal_services::AutoSyncPhase::Pulling => "settings.sync.auto_sync.status.pulling",
        miaominal_services::AutoSyncPhase::PullRequired => {
            "settings.sync.auto_sync.status.pull_required"
        }
        miaominal_services::AutoSyncPhase::PausedVaultLocked => {
            "settings.sync.auto_sync.status.vault_locked"
        }
        miaominal_services::AutoSyncPhase::RetryBackoff => "settings.sync.auto_sync.status.retry",
    };
    i18n::string(key)
}

fn sync_auto_sync_group(settings: Entity<SettingsController>) -> SettingGroup {
    SettingGroup::new(SettingsGroupId::AutoSync)
        .description(i18n::string("settings.sync.auto_sync_group.description"))
        .items(vec![
            switch_setting(
                &settings,
                "settings.sync.auto_sync.label",
                SettingsController::auto_sync_enabled,
                SettingsController::set_auto_sync_enabled,
            )
            .description(i18n::string("settings.sync.auto_sync.description")),
            SettingItem::custom("settings.sync.auto_sync.status.label", {
                let settings = settings.clone();
                move |_, cx| {
                    let snapshot = settings.read(cx).auto_sync_snapshot();
                    let status_text = auto_sync_phase_label(snapshot.phase);
                    let text = match snapshot.message.as_deref() {
                        Some(message) if !message.is_empty() => {
                            format!("{status_text} · {message}")
                        }
                        _ => status_text,
                    };
                    setting_value(text)
                }
            })
            .description(i18n::string("settings.sync.auto_sync.status.description")),
        ])
}
