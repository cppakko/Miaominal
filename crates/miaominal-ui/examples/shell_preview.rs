//! Native GPUI visual fixture. Uses isolated data and never opens a network connection.
//! cargo run -p miaominal-ui --example shell_preview -- <output.png> [width] [height] [light|dark] [font-size] [seed] [scenario] [react-project]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    App, AppContext as _, Bounds, InputEvent as _, WindowBounds, WindowOptions, point, px, size,
};
use miaominal_core::profile::SessionProfile;
use std::{borrow::Cow, path::PathBuf, time::Duration};

fn assert_docked(window: &gpui_kit::Window, id: &str) {
    let dock = window.find("bottom-navigation-dock").bounds();
    let action = window.find(gpui_kit::SharedString::from(id.to_owned()));
    let bounds = action.bounds();
    assert!(action.visible() && bounds.left() >= dock.left() && bounds.right() <= dock.right()
        && bounds.top() >= dock.top() && bounds.bottom() <= dock.bottom(),
        "{id} is outside the navigation dock: {bounds:?}, {dock:?}");
}

fn assert_catalog_grid(window: &gpui_kit::Window, grid_id: &str, card_ids: &[String]) {
    let scale = f32::from(window.rem_size()) / 14.0;
    let grid = window
        .find(gpui_kit::SharedString::from(grid_id.to_owned()))
        .bounds();
    let width = f32::from(grid.size.width);
    assert!(
        width <= 1280.0 * scale + 1.0,
        "{grid_id}: content width must be capped: {width}"
    );
    let columns = if width / scale < 532.0 {
        1
    } else {
        ((width / scale + 12.0) / 412.0).ceil() as usize
    };
    // GPUI snaps authored gaps before distributing the grid tracks, then snaps
    // each track's edges. Use that gap rather than accumulating fractional rems.
    let device_scale = window.scale_factor();
    let pixel = 1.0 / device_scale;
    let gap = (12.0 * scale * device_scale - 0.5).ceil() / device_scale;
    let cap = (400.0 * scale * device_scale - 0.5).ceil() / device_scale;
    let expected_card_width = ((width - (columns - 1) as f32 * gap) / columns as f32).min(cap);
    let inset = (width - columns as f32 * expected_card_width - (columns - 1) as f32 * gap) / 2.;
    let first = window
        .find(gpui_kit::SharedString::from(card_ids[0].clone()))
        .bounds();
    let mut first_row_count = 0;
    for (index, id) in card_ids.iter().enumerate() {
        let bounds = window
            .find(gpui_kit::SharedString::from(id.clone()))
            .bounds();
        assert!(
            (f32::from(bounds.size.width) - expected_card_width).abs() <= pixel,
            "{id}: unequal card width {:?}, expected {expected_card_width} in {columns} columns",
            bounds.size
        );
        assert!(
            bounds.left() >= grid.left() - px(pixel) && bounds.right() <= grid.right() + px(pixel),
            "{id}: card overflows its grid"
        );
        let expected_x =
            grid.left() + px(inset + (index % columns) as f32 * (expected_card_width + gap));
        assert!(
            f32::from(bounds.left() - expected_x).abs() <= pixel,
            "{id}: inconsistent column or gap"
        );
        if index % columns > 0 {
            let previous = window
                .find(gpui_kit::SharedString::from(card_ids[index - 1].clone()))
                .bounds();
            assert!(
                (f32::from(bounds.left() - previous.right()) - gap).abs() <= pixel * 0.01,
                "{id}: adjacent cards must keep the snapped gap of {gap}"
            );
        }
        if f32::from(bounds.top() - first.top()).abs() <= 1.0 {
            first_row_count += 1;
        }
    }
    assert_eq!(
        first_row_count,
        columns.min(card_ids.len()),
        "{grid_id}: column count must respond to its available width"
    );
    println!(
        "{grid_id}: grid={width:.1}, columns={columns}, card={expected_card_width:.1}, scale={scale:.3}"
    );
    if grid_id == "snippet-packages-grid" {
        assert_catalog_grid(
            window,
            "snippets-grid",
            &(0..7)
                .map(|i| format!("snippet-card-card-{i}"))
                .collect::<Vec<_>>(),
        );
    }
}

fn main() {
    // Initialize keyring's one-time platform selection before installing the
    // in-memory store. The preview must never read or write desktop secrets.
    let _ = keyring::Entry::new("miaominal-preview", "preview");
    keyring_core::set_default_store(keyring_core::mock::Store::new().unwrap());
    let args: Vec<_> = std::env::args().collect();
    // With no arguments, open an isolated visible fixture for native window
    // interaction checks. It still never reads the user's connection catalog.
    let interactive =
        args.len() == 1 || std::env::var_os("MIAOMINAL_PREVIEW_INTERACTIVE").is_some();
    let output = args
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_exe().unwrap().with_extension("png"));
    let output = if output.is_absolute() {
        output
    } else {
        std::env::current_dir().unwrap().join(output)
    };
    let width = args
        .get(2)
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(if interactive { 800.0 } else { 1242.0 });
    let height = args
        .get(3)
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(if interactive { 600.0 } else { 801.0 });
    let theme = args.get(4).map(String::as_str).unwrap_or("dark");
    let font = args
        .get(5)
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(14.0);
    let seed = args.get(6).map(String::as_str).unwrap_or("#8ECFAD");
    let scenario = args.get(7).cloned().unwrap_or_default();
    // Reference fonts belong to the isolated visual fixture, never user settings
    // or the shipped application. Read the exact asset used by the React app.
    let reference = args
        .get(8)
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("MIAOMINAL_REACT_REFERENCE").map(PathBuf::from));
    let reference_font = reference.map(|root| {
        std::fs::read(root.join("public/assets/RobotoFlex.ttf"))
            .expect("React reference must contain public/assets/RobotoFlex.ttf")
    });
    #[cfg_attr(not(target_os = "windows"), allow(unused_variables))]
    let reference_typography = reference_font.is_some();
    let fixture = output
        .parent()
        .unwrap()
        .join(format!("fixture-{}", std::process::id()));
    let data = fixture.join("data");
    let cache = fixture.join("cache");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&cache).unwrap();
    miaominal_paths::initialize_embedded_runtime(&data, &cache).unwrap();
    let english = std::env::var("MIAOMINAL_PREVIEW_LANGUAGE").as_deref() == Ok("en");
    let language = if english { "en" } else { "zh-CN" };
    let mut settings = format!(
        "language = \"{language}\"\ncompleted_onboarding_version = 1\nlocal_vault_enabled = false\ntheme_id = \"{theme}\"\ninterface_font_size = {font}\nseed_color = \"{seed}\"\n"
    );
    if scenario == "vault-unlock" {
        settings = settings.replace("local_vault_enabled = false", "local_vault_enabled = true");
        let passphrase = miaominal_secrets::ProtectedPassphrase::try_from_string(
            "isolated-preview-vault".to_string(),
        )
        .unwrap();
        miaominal_secrets::CredentialStore::with_backend(
            "miaominal-preview",
            miaominal_secrets::VaultCredentialBackend::new(passphrase).unwrap(),
        )
        .initialize()
        .unwrap();
        std::fs::write(
            data.join("sync_config.toml"),
            toml::to_string(&miaominal_sync::SyncConfig {
                provider: miaominal_sync::SyncProvider::WebDav,
                auto_sync_enabled: false,
                capability_probe_migrated: true,
                ..Default::default()
            })
            .unwrap(),
        )
        .unwrap();
    }
    if reference_font.is_some() {
        settings.push_str("font_family = \"Roboto Flex\"\nfont_fallbacks = [\"Microsoft YaHei UI\", \"Microsoft YaHei\"]\n");
    }
    if scenario.starts_with("agent-") || matches!(scenario.as_str(), "provider-dock" | "provider-save") {
        settings.push_str(r#"
[[ai_providers]]
id = "fixture"
name = "My Relay"
base_url = "https://api.example.com/v1"
models = [{id = "gpt-5.4"}, {id = "claude-sonnet-4-6"}]
"#);
    }
    if scenario == "agent-provider" {
        // Same display name and model ID. Only the provider changes.
        settings.push_str(r#"
[[ai_providers]]
id = "second"
name = "Team Relay"
base_url = "https://team.example.com/v1"
models = [{id = "gpt-5.4"}]
"#);
    }
    std::fs::write(data.join("settings.toml"), settings).unwrap();
    if matches!(scenario.as_str(), "agent-workspace" | "agent-review" | "agent-edit") {
        // Exercise draft saves and host history lookup against real encrypted
        // rows in the isolated preview database when switching conversations.
        use miaominal_agent::transcript::{Item, ItemKind, now_unix};
        let service = miaominal_services::ChatService::open_default().unwrap();
        for (id, title, host) in [
            ("0", "排查部署后的 502", "prod-gateway-01"),
            ("1", "检查磁盘空间", "Cloud API"),
            ("2", "查看 Nginx 配置", "prod-gateway-01"),
            ("3", "确认系统版本", "staging"),
        ] {
            service.create_session_v2(id, now_unix() - id.parse::<i64>().unwrap() * 86400).unwrap();
            service.update_session_title(id, title).unwrap();
            let item = Item::new("preview", ItemKind::UserMessage {
                text: title.into(),
                attachments: vec![],
                targets: vec![host.into()],
                context: None,
            });
            service.append_transcript(id, &[item]).unwrap();
        }
    }
    let names = [
        "生产环境 · Web",
        "数据库主节点",
        "测试环境",
        "备份服务器",
        "日志与监控",
        "一台名称很长的主机，用于验证真实布局省略行为",
    ];
    let mut profiles = Vec::new();
    for (index, name) in names.iter().enumerate() {
        let mut profile = SessionProfile::blank(format!("preview-{index}"), index);
        profile.name = (*name).into();
        profile.host = format!("192.0.2.{}", index + 1);
        profile.username = "fixture".into();
        profile.group = if index < 2 {
            "生产环境"
        } else {
            "开发与测试"
        }
        .into();
        profile.tags = vec!["Linux".into(), "SSH".into(), "Preview".into()];
        profile.is_favorite = index < 2;
        profile.last_connected_at = (index < 2).then_some(100 - index as u64);
        profiles.push(profile);
    }
    if scenario == "vault-unlock" {
        profiles[0].auth_method = Some(miaominal_core::profile::AuthMethod::Password);
        profiles[0].has_stored_password = true;
        profiles[0]
            .port_forwarding_rules
            .push(miaominal_core::profile::PortForwardRule {
                icon: None,
                is_favorite: false,
                id: "vault-rule".into(),
                label: "保险库解锁验证".into(),
                kind: miaominal_core::profile::PortForwardKind::Local,
                listen_host: "127.0.0.1".into(),
                listen_port: 15432,
                target_host: "127.0.0.1".into(),
                target_port: 5432,
                enabled: false,
            });
    }
    if scenario == "global-search" {
        profiles[0]
            .port_forwarding_rules
            .push(miaominal_core::profile::PortForwardRule {
                icon: None,
                is_favorite: false,
                id: "search-rule".into(),
                label: "SSH database tunnel".into(),
                kind: miaominal_core::profile::PortForwardKind::Local,
                listen_host: "127.0.0.1".into(),
                listen_port: 15432,
                target_host: "127.0.0.1".into(),
                target_port: 5432,
                enabled: false,
            });
    }
    if matches!(
        scenario.as_str(),
        "adaptive-cards" | "drawer-cards" | "view-modes" | "deploy-drawer"
    ) {
        use miaominal_core::profile::PortForwardKind;
        for index in 0..7 {
            let (label, kind, listen_port, target_port) = match index {
                0 => ("生产数据库".into(), PortForwardKind::Local, 15432, 5432),
                1 => ("Webhook 调试".into(), PortForwardKind::Remote, 8080, 3000),
                2 => ("SOCKS 代理".into(), PortForwardKind::Dynamic, 1080, 0),
                _ => (
                    format!("{index} · 数据库转发规则名称较长，用于检查自适应省略"),
                    PortForwardKind::Local,
                    15432 + index,
                    5432,
                ),
            };
            profiles[0]
                .port_forwarding_rules
                .push(miaominal_core::profile::PortForwardRule {
                    icon: None,
                    is_favorite: false,
                    id: format!("card-{index}"),
                    label,
                    kind,
                    listen_host: "127.0.0.1".into(),
                    listen_port,
                    target_host: "127.0.0.1".into(),
                    target_port,
                    enabled: false,
                });
        }
        let public_key =
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let keys = (0..7)
            .map(|index| miaominal_core::keychain::ManagedKeyRecord {
                id: format!("card-{index}"),
                name: match index {
                    0 => "0 · 开发环境密钥".into(),
                    1 => "1 · 运维跳板机".into(),
                    2 => "2 · CI 发布密钥".into(),
                    _ => format!("{index} · 生产环境部署密钥，检查长名称在卡片内省略"),
                },
                algorithm: "ssh-ed25519".into(),
                public_key: public_key.into(),
                source: if index % 2 == 0 {
                    miaominal_core::keychain::ManagedKeySource::Generated
                } else {
                    miaominal_core::keychain::ManagedKeySource::Imported
                },
            })
            .collect::<Vec<_>>();
        miaominal_storage::keychain_store::ManagedKeyStore::with_path(
            data.join("managed_keys.toml"),
        )
        .save(&keys)
        .unwrap();
        let snippets = (0..7)
            .map(|index| miaominal_core::snippet::SnippetRecord {
                id: format!("card-{index}"),
                description: format!("{index} · 检查数据库服务状态与长脚本名称"),
                package: format!("分组 {index}"),
                language: "bash".into(),
                script: match index {
                    0 => "df -hT | sort -hr",
                    1 => "docker ps --size",
                    2 => "ss -tulnp",
                    _ => "systemctl status database-service --no-pager --full",
                }
                .into(),
            })
            .collect::<Vec<_>>();
        miaominal_storage::config_store::store::SnippetStore::with_path(data.join("snippets.toml"))
            .save(&snippets)
            .unwrap();
        profiles[1].host = "card-0.example.com".into();
        std::fs::write(
            data.join("known_hosts"),
            (0..7)
                .map(|index| format!("card-{index}.example.com {public_key}\n"))
                .collect::<String>(),
        )
        .unwrap();
    }
    if scenario.starts_with("fusion") || scenario.starts_with("tag-editor") {
        profiles.clear();
        for (index, (name, group, user, host, tags)) in [
            ("Web 前端", "生产环境", "ops", 11, "Nginx HTTPS Ubuntu"),
            ("数据库主节点", "生产环境", "dba", 12, "PostgreSQL 主库"),
            ("容器测试机", "开发测试", "dev", 21, "Docker K8s ARM64"),
            ("备份服务器", "运维服务", "root", 32, "Backup 夜间 S3"),
            ("日志与监控", "运维服务", "ops", 31, "Grafana 监控"),
            ("CI 构建节点", "开发测试", "ci", 22, "Runner GitLab CI"),
            ("API 网关", "生产环境", "ops", 13, "Kong API 内网"),
            ("缓存集群", "生产环境", "db", 14, "Redis 缓存"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut profile = SessionProfile::blank(format!("preview-{index}"), index);
            profile.name = name.into();
            profile.host = format!("192.0.2.{host}");
            profile.port = if index == 5 { 2222 } else { 22 };
            profile.username = user.into();
            profile.group = group.into();
            profile.tags = tags.split_whitespace().map(str::to_owned).collect();
            if scenario == "fusion-tags" {
                match index {
                    0 => profile.tags.clear(),
                    1 => {
                        profile.tags = vec![
                            "很长的数据库标签用于检查中文省略".into(),
                            "主库".into(),
                            "SSH".into(),
                        ]
                    }
                    2 => profile
                        .tags
                        .extend(["Preview".into(), "Dev".into(), "SSH".into()]),
                    3 => profile.tags = vec![" Backup ".into(), "backup".into(), " ".into()],
                    _ => {}
                }
            }
            profile.is_favorite = matches!(index, 0 | 5);
            profile.last_connected_at = (index < 5).then_some(100 - index as u64);
            profiles.push(profile);
        }
    }
    if scenario == "hover-edit" || scenario.starts_with("tag-editor") {
        profiles[0].edit_shortcut = true;
    }
    let mut local = SessionProfile::blank("preview-local", profiles.len() + 1);
    local.kind = miaominal_core::profile::ProfileKind::Local;
    local.name = "PowerShell".into();
    local.local_shell = "pwsh.exe".into();
    profiles.push(local);
    if scenario == "local-menu" {
        let mut second = SessionProfile::blank_local("preview-local-alt", profiles.len() + 1);
        second.name = "Zsh".into();
        profiles.push(second);
    }
    if scenario.starts_with("reference") {
        // The same public demo data as the React reference makes geometry and
        // component comparisons independent of differing host names/counts.
        profiles.clear();
        for (index, (id, name, host, group, tag)) in [
            ("dev", "Osaka DevBox", "192.0.2.177", "Personal", "dev"),
            (
                "gateway",
                "prod-bastion-01",
                "198.51.100.10",
                "Infra",
                "prod",
            ),
            (
                "staging",
                "staging-api",
                "198.51.100.21",
                "Infra",
                "staging",
            ),
            ("echo", "Echo Worker", "192.0.2.32", "Network", ""),
            (
                "runner1",
                "linux-runner-01",
                "203.0.113.41",
                "CI Runners",
                "ci",
            ),
            (
                "runner2",
                "linux-runner-02",
                "203.0.113.42",
                "CI Runners",
                "ci",
            ),
            ("nas", "Home NAS", "192.0.2.50", "Homelab", "storage"),
            ("lab", "Lab Server", "192.0.2.51", "Homelab", "lab"),
            ("edge", "edge-node", "203.0.113.61", "", "edge"),
            ("backup", "backup-server", "203.0.113.62", "", "backup"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut profile = SessionProfile::blank(id, index);
            profile.name = name.into();
            profile.host = host.into();
            profile.username = "root".into();
            profile.group = group.into();
            profile.tags = if tag.is_empty() {
                vec![]
            } else {
                vec![tag.into()]
            };
            profile.last_connected_at = match id {
                "dev" => Some(100),
                "gateway" => Some(99),
                "echo" => Some(98),
                _ => None,
            };
            profiles.push(profile);
        }
        let mut local = SessionProfile::blank("local", 10);
        local.kind = miaominal_core::profile::ProfileKind::Local;
        local.name = "PowerShell".into();
        local.local_shell = "pwsh.exe".into();
        profiles.push(local);
    }
    if matches!(scenario.as_str(), "empty" | "agent-empty") {
        profiles.clear();
    } else if scenario == "profile-motion-remote" {
        profiles.retain(|profile| !profile.is_local());
    } else if scenario == "local" {
        profiles.retain(SessionProfile::is_local);
    } else if matches!(scenario.as_str(), "many" | "profile-motion-many") {
        for index in 8..68 {
            let mut profile = profiles[index % 6].clone();
            profile.id = format!("preview-{index}");
            profile.name = format!("主机 {index:02} · 长列表布局");
            profile.is_favorite = false;
            profile.last_connected_at = None;
            profiles.push(profile);
        }
    }
    std::fs::write(
        data.join("sessions.toml"),
        toml::to_string(&miaominal_storage::config_store::store::SessionsDocument {
            sessions: profiles,
        })
        .unwrap(),
    )
    .unwrap();
    let adaptive_trust_ids = if matches!(scenario.as_str(), "adaptive-cards" | "drawer-cards") {
        miaominal_storage::known_hosts_store::KnownHostsStore::with_path(data.join("known_hosts"))
            .list()
            .unwrap()
            .into_iter()
            .map(|entry| {
                format!(
                    "trusted-host-card-{}-{}-{}",
                    entry.host, entry.port, entry.fingerprint
                )
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let runtime_handle = runtime.handle().clone();
    gpui_kit::application()
        .with_assets(miaominal_ui::AppAssets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            if let Some(bytes) = reference_font {
                cx.text_system()
                    .add_fonts(vec![Cow::Owned(bytes)])
                    .expect("load the React reference font into GPUI");
                assert!(
                    cx.text_system()
                        .all_font_names()
                        .iter()
                        .any(|name| name == "Roboto Flex"),
                    "Roboto Flex must be registered before rendering"
                );
            }
            miaominal_ui::initialize_application_state(runtime_handle.clone(), cx);
            #[cfg(debug_assertions)]
            let fixture_scenario = scenario.clone();
            let opening = gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.0), px(0.0)),
                        size(px(width), px(height)),
                    ))),
                    titlebar: None,
                    // Keep the requested review viewport even when the active
                    // display is narrower (e.g. a portrait remote desktop).
                    window_min_size: Some(size(px(width), px(height))),
                    show: interactive,
                    focus: interactive,
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    cx.new(|cx| {
                        let app = miaominal_ui::AppView::new(runtime_handle.clone(), window, cx);
                        #[cfg(debug_assertions)]
                        if fixture_scenario.starts_with("agent-") && !matches!(fixture_scenario.as_str(), "agent-empty" | "agent-mentions") {
                            app.preview_agent(&fixture_scenario, width, cx);
                        }
                        app
                    })
                },
            );
            cx.spawn(async move |cx| {
                let (handle, _) = opening.await.unwrap();
                // Creation can constrain the initial bounds to the active display.
                // Request the review viewport again through the real native window;
                // never override GPUI's scale without resizing its render target.
                handle
                    .update(cx, |_, window, _| {
                        window.resize(size(px(width), px(height)))
                    })
                    .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(1500))
                    .await;
                cx.update(|cx| {
                    handle
                        .update(cx, |_, window, cx| {
                            window.render_frame(cx);
                            let viewport = window.viewport_size();
                            println!(
                                "Viewport {viewport:?}; native scale {}",
                                window.scale_factor()
                            );
                            assert!((f32::from(viewport.width) - width).abs() <= 1.0);
                            assert!((f32::from(viewport.height) - height).abs() <= 1.0);
                            if scenario.starts_with("agent-") {
                                let stop = window.try_find("session-agent-stop-action");
                                assert_eq!(stop.is_some_and(|button| button.visible()), scenario == "agent-approval");
                            }
                            match scenario.strip_prefix("reference-").unwrap_or(&scenario) {
                                #[cfg(debug_assertions)]
                                "notifications" | "notifications-sync" => {
                                    miaominal_ui::AppView::preview_notifications(cx);
                                    window.click("notification-center-trigger-button", cx);
                                }
                                "search" => {
                                    window.click("search-input-region", cx);
                                    window.input(if scenario.starts_with("reference") { "linux-runner" } else { "生产" }, cx);
                                }
                                "recent" => window.click("search-input-region", cx),
                                "group" => {
                                    let id = if scenario.starts_with("reference") { "host-filter:Infra" } else { "host-filter:生产环境" };
                                    if window.try_find(id).is_some() {
                                        window.click(id, cx);
                                    } else {
                                        window.click("host-filter-menu", cx);
                                    }
                                }
                                "editor" | "editor-validation" | "editor-name" | "drawer-dock" => window.click("hosts-create-fab", cx),
                                "tag-editor" | "tag-editor-input" => window.click("library-host-preview-0:edit", cx),
                                "forwarding" | "vault-unlock" => window.click("sidebar-forwarding", cx),
                                "keychain" | "deploy-drawer" => window.click("sidebar-keychain", cx),
                                "snippets" => window.click("sidebar-snippets", cx),
                                "agent-workspace" | "agent-review" | "agent-empty" | "agent-mentions" => {
                                    let agent = window.find("quick-agent").bounds();
                                    if scenario == "agent-empty" {
                                        assert!(window.try_find("quick-host-preview-local:connect").is_none());
                                    } else {
                                        assert!(window.find("quick-host-preview-local:edit").bounds().right() <= agent.left());
                                    }
                                    assert!(window.try_find("dock-agent").is_none());
                                    window.click("quick-agent", cx)
                                },
                                "agent-provider" => window.click("agent-model-toggle", cx),
                                "provider-dock" | "provider-save" => window.click("sidebar-settings", cx),
                                "known-hosts" => window.click("sidebar-known-hosts", cx),
                                "list" => window.click("hosts-view-mode-list", cx),
                                "fusion-group" => window.click("library-host-preview-2:group", cx),
                                "fusion-favorite" => window.click("library-host-preview-3:more", cx),
                                "fusion-pin" => window.click("library-host-preview-0:more", cx),
                                "favorites" => window.click("host-favorites", cx),
                                "recent-hosts" => window.click("host-recent", cx),
                                "hover" | "hover-edit" => {
                                    window.hover("library-host-preview-0:connect", cx);
                                    if scenario == "hover-edit" {
                                        window.click("library-host-preview-0:edit", cx);
                                    }
                                }
                                "local-menu" => window.click("quick-host-preview-local:more", cx),
                                "menu" | "rdp" | "rdp-direct" | "rdp-motion" => window.click("library-host-preview-0:more", cx),
                                "many" | "fusion-end" => window.scroll(
                                    "hosts-collection-scroll",
                                    gpui_kit::ScrollDelta::Pixels(point(px(0.0), px(-10000.0))),
                                    cx,
                                ),
                                "tab-context-focus" | "chrome" | "chrome-idle" | "chrome-active" | "chrome-close" => {
                                    window.click("top-add-host", cx);
                                }
                                _ => {}
                            }
                        })
                        .unwrap();
                });
                // Navigation commands are deferred until the click update exits.
                // Start their transition before waiting, including in hidden windows.
                cx.update(|cx| {
                    handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap();
                });
                // Hidden windows do not receive display-link frames. Advance the
                // editor and navigation springs before capturing their final bounds.
                for _ in 0..20 {
                    cx.background_executor().timer(Duration::from_millis(35)).await;
                    handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap();
                }
                if scenario == "notifications-sync" {
                    handle.update(cx, |_, window, cx| window.click("notification-expand-sync", cx)).unwrap();
                    settle_dock(handle, cx).await;
                }
                if scenario == "agent-thought" {
                    handle.update(cx, |_, window, cx| window.click(("session-agent-thinking-header", 1usize), cx)).unwrap();
                    settle_dock(handle, cx).await;
                    handle.update(cx, |_, window, _| {
                        assert!(window.find(("thinking-content", 1usize)).bounds().size.height > px(48.));
                        assert!(window.try_find(("session-agent-thinking-header", 2usize)).is_none());
                    }).unwrap();
                }
                if matches!(scenario.as_str(), "agent-steps" | "agent-steps-open") {
                    verify_agent_folding(handle, cx, scenario == "agent-steps-open").await;
                }
                if scenario == "agent-approval" {
                    handle.update(cx, |_, window, _| {
                        assert!(window.try_find("session-agent-tool-call-1").is_none());
                        assert!(window.find("session-agent-tool-call-2").visible());
                    }).unwrap();
                }
                if matches!(scenario.as_str(), "agent-history" | "agent-workspace") {
                    verify_agent_history_search(handle, cx).await;
                }
                #[cfg(debug_assertions)]
                if matches!(scenario.as_str(), "agent-workspace" | "agent-review" | "agent-empty" | "agent-mentions") {
                    verify_agent_workspace(handle, cx, &scenario).await;
                    if scenario == "agent-mentions" {
                        verify_agent_attachment_drop(handle, cx, &fixture, &output).await;
                    }
                }
                if scenario == "agent-provider" {
                    verify_agent_provider_change(handle, cx, &output).await;
                }
                if matches!(scenario.as_str(), "agent-chat" | "agent-edit") {
                    verify_question_actions(handle, cx, scenario == "agent-edit").await;
                }
                if matches!(scenario.as_str(), "provider-dock" | "provider-save") {
                    verify_provider_dock(handle, cx).await;
                    if scenario == "provider-save" {
                        handle.update(cx, |_, window, cx| window.click("ai-manual", cx)).unwrap();
                        settle_dock(handle, cx).await;
                        handle.update(cx, |_, window, cx| {
                            assert!(window.find("ai-add-model").visible());
                            window.render_to_image().unwrap().save(output.with_extension("manual.png")).unwrap();
                            window.input("example-model", cx);
                            window.render_frame(cx);
                            window.click("ai-add-model", cx);
                        }).unwrap();
                        settle_dock(handle, cx).await;
                        handle.update(cx, |_, window, cx| {
                            assert!(window.find(("ai-chip", 2usize)).visible());
                            assert_docked(window, "ai-cancel");
                            let before = window.find("ai-save").bounds();
                            assert!(window.try_find("dock-save-spinner").is_none());
                            window.click("ai-save", cx);
                            window.render_frame(cx);
                            window.render_to_image().unwrap().save(output.with_extension("loading.png")).unwrap();
                            assert!(window.try_find("ai-cancel").is_none_or(|action| !action.visible()));
                            let spinner = window.find("dock-save-spinner").bounds();
                            assert_eq!(window.find("ai-save").bounds(), before);
                            assert!((spinner.center().x - before.center().x).abs() <= px(1.));
                            assert!((spinner.center().y - before.center().y).abs() <= px(1.));
                        }).unwrap();
                        settle_dock(handle, cx).await;
                        handle.update(cx, |_, window, _| {
                            assert!(window.try_find("dock-save-spinner").is_none());
                            assert_docked(window, "ai-provider-add");
                        }).unwrap();
                        println!("PASS: manual model entry and centered save animation with stable bounds");
                    }
                }
                if scenario == "drawer-dock" {
                    verify_drawer_dock(handle, cx).await;
                }
                if scenario == "deploy-drawer" {
                    handle.update(cx, |_,window,cx|window.click("deploy-key-card-0",cx)).unwrap();
                    for _ in 0..16 {
                        cx.background_executor().timer(Duration::from_millis(30)).await;
                        handle.update(cx,|_,window,cx|window.render_frame(cx)).unwrap();
                    }
                    handle.update(cx,|_,window,_|assert!(window.find("keychain-editor-footer-deploy").visible())).unwrap();
                }
                if scenario == "editor-name" {
                    handle.update(cx, |_, window, cx| {
                        window.click("drawer-rename", cx);
                        window.render_frame(cx);
                    }).unwrap();
                }
                if scenario == "editor-validation" {
                    handle.update(cx, |_, window, cx| {
                        // The new draft has no address, so validation must stop before opening a socket.
                        window.click("host-editor-test-connection",cx);
                        window.render_frame(cx);
                        assert!(window.find("host-editor-connection-test-panel").visible());
                    }).unwrap();
                }
                if scenario.starts_with("tag-editor") {
                    handle.update(cx, |_, window, cx| {
                        window.click("host-editor-organization",cx);
                        window.render_frame(cx);
                        let field = window.find("host-tag-input").bounds();
                        let area = window.find("host-editor-scroll").bounds();
                        let delta = f32::from(field.center().y - area.center().y).max(0.0);
                        window.scroll("host-editor-scroll", gpui_kit::ScrollDelta::Pixels(point(px(0.0), px(-delta))), cx);
                        window.render_frame(cx);
                        if scenario == "tag-editor-input" {
                            window.click("host-tag-input", cx);
                            window.input("do", cx);
                        }
                    }).unwrap();
                }
                if scenario == "menu" {
                    handle.update(cx, |_, window, cx| {
                        window.hover("popup-menu", cx);
                    }).unwrap();
                }
                if matches!(scenario.as_str(), "fusion-pin" | "fusion-favorite") {
                    handle.update(cx, |_, window, cx| {
                        let item = if scenario == "fusion-pin" { 6usize } else { 2usize };
                        window.within("items").click(item, cx);
                    }).unwrap();
                }
                if matches!(scenario.as_str(), "group" | "reference-group") {
                    handle.update(cx, |_, window, cx| {
                        if window.try_find("popup-menu").is_some() {
                            // In this fixture Infra is third, 生产环境 second. In
                            // the single-menu layout both are the fifth entry.
                            let index = if window.try_find("host-filter:").is_none() {
                                4usize
                            } else if scenario == "reference-group" { 2 } else { 1 };
                            window.within("items").click(index, cx);
                        }
                    }).unwrap();
                }
                // At 864×548 all eight fusion cards fit in the viewport, but the dock
                // covers part of the last row until the user scrolls to the end.
                if matches!(scenario.as_str(), "many" | "fusion-end") {
                    handle.update(cx, |_, window, cx| {
                        window.render_frame(cx);
                        let viewport = window.find("hosts-collection-scroll").bounds();
                        let dock = window.find("bottom-navigation-dock").bounds();
                        let last_id = if scenario == "many" { "library-host-preview-67:connect" } else { "library-host-preview-7:connect" };
                        let last = window.find(last_id).bounds();
                        assert!(viewport.bottom() >= dock.bottom(), "the dock must float over the scroll viewport");
                        assert!(last.top() >= viewport.top() && last.bottom() <= dock.top(),
                            "the last host must scroll clear of the dock");
                        if scenario == "many" {
                            assert!(window.try_find("library-host-preview-12:connect").is_none());
                        }
                    }).unwrap();
                }
                if matches!(scenario.as_str(), "profile-motion" | "profile-motion-many" | "profile-motion-remote") {
                    verify_profile_motion(handle, cx).await;
                }
                if scenario == "notification-center" {
                    const TRIGGER: &str = "notification-center-trigger-button";
                    for key in [None, Some("enter"), Some("space")] {
                        if key == Some("enter") {
                            cx.update(|cx| {
                                handle.update(cx, |_, window, cx| {
                                    window.blur(cx);
                                    window.focus_next(cx);
                                    window.render_frame(cx);
                                }).unwrap();
                            });
                            for _ in 0..60 {
                                let focused = cx.update(|cx| {
                                    handle.update(cx, |_, window, _| window.find(TRIGGER).focused() == Some(true)).unwrap()
                                });
                                if focused { break; }
                                cx.update(|cx| { handle.update(cx, |_, window, cx| window.press("tab", cx)).unwrap(); });
                                cx.background_executor().timer(Duration::from_millis(20)).await;
                            }
                        }
                        cx.update(|cx| {
                            handle.update(cx, |_, window, cx| {
                                if let Some(key) = key {
                                    assert_eq!(window.find(TRIGGER).focused(), Some(true), "the bell must remain keyboard reachable");
                                    window.render_to_image().unwrap().save(output.with_file_name("notification-center-keyboard.png")).unwrap();
                                    window.press(key, cx);
                                } else {
                                    window.click(TRIGGER, cx);
                                }
                            }).unwrap();
                        });
                        for _ in 0..12 {
                            cx.background_executor().timer(Duration::from_millis(30)).await;
                            cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                        }
                        cx.update(|cx| {
                            handle.update(cx, |_, window, cx| {
                                assert!(window.try_find("notification-center-clear").is_some(), "activation must open the notification center");
                                assert_eq!(window.find(TRIGGER).focused(), Some(false), "opening must focus the popover content rather than the bell");
                                if key.is_none() {
                                    window.render_to_image().unwrap().save(output.with_file_name("notification-center-pointer.png")).unwrap();
                                }
                                window.press("escape", cx);
                            }).unwrap();
                        });
                        for _ in 0..12 {
                            cx.background_executor().timer(Duration::from_millis(30)).await;
                            cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                        }
                        cx.update(|cx| {
                            handle.update(cx, |_, window, _| {
                                assert!(window.try_find("notification-center-clear").is_none(), "Escape must dismiss the center");
                                assert_eq!(window.find(TRIGGER).focused(), Some(key.is_some()), "dismissal must restore the previous keyboard focus");
                            }).unwrap();
                        });
                    }
                    println!("PASS: notification center focuses its content on pointer/Enter/Space activation and restores keyboard focus on Escape");
                }
                if matches!(scenario.strip_prefix("reference-").unwrap_or(&scenario), "tabs" | "tabs-scroll") {
                    // The add button moves while each tab enters. Finish that
                    // transition before resolving the next pointer target.
                    for _ in 0..8 {
                        cx.update(|cx| {
                            handle.update(cx, |_, window, cx| window.click("top-add-host", cx)).unwrap();
                        });
                        cx.background_executor().timer(Duration::from_millis(250)).await;
                        cx.update(|cx| {
                            handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap();
                        });
                    }
                }
                if scenario == "vault-unlock" {
                    cx.update(|cx| {
                        handle.update(cx, |_, window, cx| {
                            window.render_frame(cx);
                            window.click("forward-rule-switch-preview-0-vault-rule", cx);
                        }).unwrap();
                    });
                    for _ in 0..12 {
                        cx.background_executor().timer(Duration::from_millis(30)).await;
                        cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                    }
                    cx.update(|cx| {
                        handle.update(cx, |_, window, cx| {
                            assert!(window.try_find("local-vault-passphrase-popup-submit").is_some(), "starting a locked forwarding rule must open the unlock dialog in its own window");
                            window.render_to_image().unwrap().save(output.with_file_name("vault-forwarding-start.png")).unwrap();
                            window.click("local-vault-passphrase-popup-cancel", cx);
                        }).unwrap();
                    });
                    for _ in 0..12 {
                        cx.background_executor().timer(Duration::from_millis(30)).await;
                        cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                    }
                    cx.update(|cx| {
                        handle.update(cx, |_, window, cx| {
                            assert!(window.try_find("local-vault-passphrase-popup-submit").is_none());
                            window.render_to_image().unwrap().save(output.with_file_name("vault-forwarding-pointer.png")).unwrap();
                            window.click("forward-rule-card-preview-0-vault-rule", cx);
                        }).unwrap();
                    });
                    for _ in 0..12 {
                        cx.background_executor().timer(Duration::from_millis(30)).await;
                        cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                    }
                    cx.update(|cx| {
                        handle.update(cx, |_, window, cx| window.click("forwarding-editor-save", cx)).unwrap();
                    });
                    for _ in 0..12 {
                        cx.background_executor().timer(Duration::from_millis(30)).await;
                        cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                    }
                    cx.update(|cx| {
                        handle.update(cx, |_, window, _| {
                            assert!(window.try_find("local-vault-passphrase-popup-submit").is_some(), "saving a locked forwarding rule must open the unlock dialog and retain its deferred action");
                        }).unwrap();
                    });
                    println!("PASS: locked forwarding start and save open the vault prompt without opening a connection");
                }
                if scenario == "rdp-motion" {
                    verify_rdp_motion(handle, cx, &output).await;
                }
                if scenario == "rdp" || scenario == "rdp-direct" {
                    // Host menu: Connect, Edit, Favorite, SFTP, Remote desktop…
                    cx.update(|cx| {
                        handle.update(cx, |_, window, cx| {
                            window.render_frame(cx);
                            window.within("items").click(4usize, cx);
                        }).unwrap();
                    });
                    for _ in 0..20 {
                        cx.background_executor().timer(Duration::from_millis(30)).await;
                        cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                    }
                    cx.update(|cx| {
                        handle.update(cx, |_, window, cx| {
                            assert!(window.try_find("rdp-launch-submit").is_some(), "the host menu must open the remote desktop panel");
                            assert!(window.try_find("rdp-port-input").is_none());
                            if scenario == "rdp-direct" || std::env::var_os("MIAOMINAL_PREVIEW_RDP_PORT").is_some() {
                                window.click("rdp-launch-settings", cx);
                                window.render_frame(cx);
                            }
                        }).unwrap();
                    });
                    for _ in 0..10 {
                        cx.background_executor().timer(Duration::from_millis(30)).await;
                        cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                    }
                    cx.update(|cx| {
                        handle.update(cx, |_, window, cx| {
                            if scenario == "rdp-direct" {
                                window.within("rdp-mode").click("rdp-mode-direct", cx);
                                window.render_frame(cx);
                            }
                            if let Ok(port) = std::env::var("MIAOMINAL_PREVIEW_RDP_PORT") {
                                window.click("rdp-port-input", cx);
                                window.press(if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" }, cx);
                                window.input(&port, cx);
                            }
                        }).unwrap();
                    });
                }
                if scenario == "view-modes" {
                    cx.update(|cx| cx.set_reduce_motion(false));
                    let pages = [
                        ("sidebar-hosts", "hosts-view-mode", "library-host-preview-0:connect", None),
                        ("sidebar-forwarding", "forwarding-view-mode", "forward-rule-card-preview-0-card-0", Some("forward-rule-row-preview-0-card-0")),
                        ("sidebar-snippets", "snippets-view-mode", "snippet-card-card-0", Some("snippet-row-card-0")),
                    ];
                    let mut control_size = None;
                    for (page, id, grid_content, list_content) in pages {
                        cx.update(|cx| { handle.update(cx, |_, window, cx| window.click(page, cx)).unwrap(); });
                        for _ in 0..12 {
                            cx.background_executor().timer(Duration::from_millis(30)).await;
                            cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                        }
                        let grid_width = cx.update(|cx| {
                            handle.update(cx, |_, window, _| {
                                let group = window.find(id);
                                if page == "sidebar-hosts" {
                                    assert!(group.bounds().bottom() <= window.find("hosts-collection-scroll").bounds().top(),
                                        "host view controls must stay above the scrolling collection");
                                }
                                assert_eq!(group.role(), Some(gpui_kit::Role::Group));
                                assert_eq!(group.label(), Some(if english { "View mode" } else { "视图模式" }));
                                if let Some(expected) = control_size {
                                    assert_eq!(group.bounds().size, expected, "all view switchers must have identical geometry");
                                } else {
                                    control_size = Some(group.bounds().size);
                                }
                                for (suffix, selected, label) in [("grid", true, if english { "Grid view" } else { "网格视图" }), ("list", false, if english { "List view" } else { "列表视图" })] {
                                    let button = window.find(gpui_kit::SharedString::from(format!("{id}-{suffix}")));
                                    assert_eq!(button.role(), Some(gpui_kit::Role::Button));
                                    assert_eq!(button.checked(), Some(selected));
                                    assert_eq!(button.label(), Some(label));
                                }
                                window.render_to_image().unwrap().save(output.with_file_name(format!("{id}-grid.png"))).unwrap();
                                window.find(grid_content).bounds().size.width
                            }).unwrap()
                        });
                        // Sample real intermediate geometry, then reverse before the
                        // transition finishes. Use stable domain IDs in both modes.
                        let (collection_id, layout_id, second_id) = match id {
                            "hosts-view-mode" => ("library-host", "library-host-preview-0-layout", "library-host-preview-1-layout"),
                            "forwarding-view-mode" => ("forwarding-grid", "forward-rule-layout-preview-0-card-0", "forward-rule-layout-preview-0-card-1"),
                            _ => ("snippets-grid", "snippet-layout-card-0", "snippet-layout-card-1"),
                        };
                        let indicator_id = gpui_kit::SharedString::from(format!("{id}-indicator"));
                        let (start_x, end_x, start_width, end_width, second_start) = cx.update(|cx| {
                            handle.update(cx, |_, window, cx| {
                                let start_x = window.find(indicator_id.clone()).bounds().left();
                                let end_x = window.find(gpui_kit::SharedString::from(format!("{id}-list"))).bounds().left();
                                let start_width = window.find(layout_id).bounds().size.width;
                                let end_width = window.find(collection_id).bounds().size.width;
                                let second_start = window.find(second_id).bounds().origin - window.find(collection_id).bounds().origin;
                                window.click(gpui_kit::SharedString::from(format!("{id}-list")), cx);
                                window.render_frame(cx);
                                (start_x, end_x, start_width, end_width, second_start)
                            }).unwrap()
                        });
                        cx.background_executor().timer(Duration::from_millis(25)).await;
                        let middle_x = cx.update(|cx| {
                            handle.update(cx, |_, window, cx| {
                                window.render_frame(cx);
                                let middle_x = window.find(indicator_id.clone()).bounds().left();
                                let middle_width = window.find(layout_id).bounds().size.width;
                                assert!(middle_x > start_x && middle_x < end_x, "{id}: selection pill must slide through intermediate positions");
                                if end_width > start_width + px(1.0) {
                                    assert!(middle_width > start_width && middle_width < end_width, "{id}: real cards must resize through intermediate widths");
                                    let second_middle = window.find(second_id).bounds().origin - window.find(collection_id).bounds().origin;
                                    assert!(second_middle.x > px(0.0) && second_middle.x < second_start.x, "{id}: the second card must move between columns");
                                    assert!(second_middle.y > second_start.y, "{id}: the second card must move toward its list row");
                                }
                                window.render_to_image().unwrap().save(output.with_file_name(format!("{id}-motion.png"))).unwrap();
                                window.click(gpui_kit::SharedString::from(format!("{id}-grid")), cx);
                                window.render_frame(cx);
                                let reversed_x = window.find(indicator_id.clone()).bounds().left();
                                assert!(reversed_x > start_x, "{id}: reversal must continue from the current position");
                                if end_width > start_width + px(1.0) {
                                    assert!(window.find(layout_id).bounds().size.width > start_width, "{id}: reversing cards must keep their current width");
                                }
                                middle_x
                            }).unwrap()
                        });
                        for _ in 0..12 {
                            cx.background_executor().timer(Duration::from_millis(30)).await;
                            cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                        }
                        cx.update(|cx| {
                            handle.update(cx, |_, window, cx| {
                                assert!(window.find(indicator_id.clone()).bounds().left() < middle_x);
                                assert_eq!(window.find(indicator_id.clone()).bounds().left(), start_x);
                                cx.set_reduce_motion(true);
                                window.click(gpui_kit::SharedString::from(format!("{id}-list")), cx);
                                window.render_frame(cx);
                                assert_eq!(window.find(indicator_id.clone()).bounds().left(), end_x, "{id}: reduced motion must settle immediately");
                                assert_eq!(window.find(layout_id).bounds().size.width, end_width, "{id}: reduced motion must settle card layout immediately");
                                window.click(gpui_kit::SharedString::from(format!("{id}-grid")), cx);
                                window.render_frame(cx);
                                cx.set_reduce_motion(false);
                            }).unwrap();
                        });
                        // Pointer, Enter and Space must all update the real page content.
                        for (list, keyboard) in [(true, None), (false, Some("enter")), (true, Some("space"))] {
                            let button_id = gpui_kit::SharedString::from(format!("{id}-{}", if list { "list" } else { "grid" }));
                            if keyboard.is_some() {
                                // Hidden native windows have no initial keyboard focus.
                                cx.update(|cx| {
                                    handle.update(cx, |_, window, cx| {
                                        window.blur(cx);
                                        window.focus_next(cx);
                                        window.render_frame(cx);
                                    }).unwrap();
                                });
                                for _ in 0..40 {
                                    let focused = cx.update(|cx| {
                                        handle.update(cx, |_, window, _| window.find(button_id.clone()).focused() == Some(true)).unwrap()
                                    });
                                    if focused { break; }
                                    cx.update(|cx| { handle.update(cx, |_, window, cx| window.press("tab", cx)).unwrap(); });
                                    cx.background_executor().timer(Duration::from_millis(20)).await;
                                }
                            }
                            cx.update(|cx| {
                                handle.update(cx, |_, window, cx| {
                                    if let Some(activate_key) = keyboard {
                                        assert_eq!(window.find(button_id).focused(), Some(true), "{id}: both view buttons must be keyboard reachable");
                                        window.press(activate_key, cx);
                                    } else {
                                        window.click(button_id, cx);
                                    }
                                }).unwrap();
                            });
                            for _ in 0..12 {
                                cx.background_executor().timer(Duration::from_millis(30)).await;
                                cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                            }
                            cx.update(|cx| {
                                handle.update(cx, |_, window, _| {
                                    for (suffix, selected) in [("grid", !list), ("list", list)] {
                                        assert_eq!(window.find(gpui_kit::SharedString::from(format!("{id}-{suffix}"))).checked(), Some(selected));
                                    }
                                    if let Some(row) = list_content {
                                        assert_eq!(window.try_find(grid_content).is_some(), !list);
                                        assert_eq!(window.try_find(row).is_some(), list);
                                    } else if list {
                                        assert!(window.find(grid_content).bounds().size.width > grid_width, "hosts must change from grid tracks to full-width rows");
                                    }
                                }).unwrap();
                            });
                        }
                        cx.update(|cx| {
                            handle.update(cx, |_, window, cx| {
                                window.click(gpui_kit::SharedString::from(format!("{id}-list")), cx);
                                window.render_to_image().unwrap().save(output.with_file_name(format!("{id}-list.png"))).unwrap();
                            }).unwrap();
                        });
                        if let Some(row) = list_content {
                            let close = if page == "sidebar-forwarding" { "forwarding-editor-cancel" } else { "snippets-editor-cancel" };
                            if page == "sidebar-snippets" {
                                cx.update(|cx| { handle.update(cx, |_, window, cx| {
                                    let top = window.find("snippets-collection-scroll").bounds().top() + px(8.0);
                                    let offset = top - window.find(row).bounds().top();
                                    window.scroll("snippets-collection-scroll", gpui_kit::ScrollDelta::Pixels(point(px(0.0), offset)), cx);
                                }).unwrap(); });
                            }
                            cx.update(|cx| { handle.update(cx, |_, window, cx| window.click(row, cx)).unwrap(); });
                            for _ in 0..12 {
                                cx.background_executor().timer(Duration::from_millis(30)).await;
                                cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                            }
                            cx.update(|cx| { handle.update(cx, |_, window, cx| {
                                assert!(window.try_find(close).is_some(), "{id}: animated cards must retain their real editor action");
                                window.click(close, cx);
                            }).unwrap(); });
                            for _ in 0..12 {
                                cx.background_executor().timer(Duration::from_millis(30)).await;
                                cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                            }
                        }
                    }
                    // Each page owns its mode; navigation must retain all three selections.
                    for (page, id, _, _) in pages {
                        cx.update(|cx| { handle.update(cx, |_, window, cx| window.click(page, cx)).unwrap(); });
                        for _ in 0..12 {
                            cx.background_executor().timer(Duration::from_millis(30)).await;
                            cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                        }
                        cx.update(|cx| {
                            handle.update(cx, |_, window, _| {
                                assert_eq!(window.find(gpui_kit::SharedString::from(format!("{id}-list"))).checked(), Some(true));
                            }).unwrap();
                        });
                    }
                    println!("PASS: all three view switchers animate the indicator and real card geometry, reverse continuously, honor reduced motion, support pointer/Enter/Space and retain their own mode");
                }
                if matches!(scenario.as_str(), "adaptive-cards" | "drawer-cards") {
                    cx.update(|cx| cx.set_reduce_motion(false));
                    for (page, grid, cards, editor_trigger, editor_close) in [
                        ("sidebar-keychain", "keychain-managed-grid", (0..7).map(|i| format!("managed-key-card-card-{i}")).collect::<Vec<_>>(), "keychain-create-fab".to_owned(), "keychain-editor-footer-cancel".to_owned()),
                        ("sidebar-forwarding", "forwarding-grid", (0..7).map(|i| format!("forward-rule-card-preview-0-card-{i}")).collect(), "forward-rule-card-preview-0-card-0".to_owned(), "forwarding-editor-cancel".to_owned()),
                        ("sidebar-snippets", "snippet-packages-grid", (0..7).map(|i| format!("snippet-package-card-分组 {i}")).collect(), "snippet-card-card-0".to_owned(), "snippets-editor-cancel".to_owned()),
                        ("sidebar-known-hosts", "trusted-hosts-grid", adaptive_trust_ids.clone(), adaptive_trust_ids[0].clone(), "known-host-sidebar-close".to_owned()),
                    ] {
                        cx.update(|cx| { handle.update(cx, |_, window, cx| window.click(page, cx)).unwrap(); });
                        for _ in 0..12 {
                            cx.background_executor().timer(Duration::from_millis(30)).await;
                            cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                        }
                        let widths = [width, 960.0, 1242.0, 1440.0, 1920.0];
                        let widths = if scenario == "adaptive-cards" { widths.as_slice() } else { &[] };
                        for &viewport_width in widths {
                            cx.update(|cx| { handle.update(cx, |_, window, _| window.resize(size(px(viewport_width), px(height)))).unwrap(); });
                            cx.background_executor().timer(Duration::from_millis(100)).await;
                            cx.update(|cx| {
                                handle.update(cx, |_, window, cx| {
                                    window.render_frame(cx);
                                    assert_catalog_grid(window, grid, &cards);
                                    window.render_to_image().unwrap().save(output.with_file_name(format!("{page}-{}.png", viewport_width as u32))).unwrap();
                                }).unwrap();
                            });
                        }
                        // Keys and trust records have stable card IDs across both layouts.
                        if let Some(switcher) = match page {
                            "sidebar-keychain" => Some("keychain-view-mode"),
                            "sidebar-known-hosts" => Some("trusted-view-mode"),
                            _ => None,
                        } {
                            cx.update(|cx| {handle.update(cx, |_,window,cx|{
                                cx.set_reduce_motion(true);
                                window.click(gpui_kit::SharedString::from(format!("{switcher}-list")),cx);
                                window.render_frame(cx);
                                let row=window.find(gpui_kit::SharedString::from(cards[0].clone())).bounds();
                                assert_eq!(row.size.width,window.find(grid).bounds().size.width);
                                assert!(row.size.height <= window.rem_size()*4.4);
                                window.click(gpui_kit::SharedString::from(format!("{switcher}-grid")),cx);
                                window.render_frame(cx);
                            }).unwrap()});
                            if page == "sidebar-keychain" {
                                // The shell receives drawer changes after the controller update.
                                for (target, expected, screenshot) in [
                                    ("managed-key-card-card-0", "key-detail-deploy", "key-details"),
                                    ("key-detail-deploy", "keychain-editor-footer-deploy", "key-deployment"),
                                    ("keychain-deploy-footer-cancel", "keychain-create-fab", "key-closed"),
                                ] {
                                    handle.update(cx, |_, window, cx| window.click(target, cx)).unwrap();
                                    for _ in 0..12 {
                                        cx.background_executor().timer(Duration::from_millis(30)).await;
                                        handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap();
                                    }
                                    handle.update(cx, |_, window, _| {
                                        window.render_to_image().unwrap().save(output.with_file_name(format!("{screenshot}.png"))).unwrap();
                                        assert!(window.find(expected).visible());
                                        if expected == "key-detail-deploy" {
                                            assert!(window.try_find("keychain-editor-footer-deploy").is_none());
                                        }
                                    }).unwrap();
                                }
                            }
                            cx.update(|cx| cx.set_reduce_motion(false));
                        }
                        // At the reference viewport, exercise the actual drawer command.
                        cx.update(|cx| { handle.update(cx, |_, window, _| window.resize(size(px(1242.0), px(height)))).unwrap(); });
                        cx.background_executor().timer(Duration::from_millis(100)).await;
                        let offset = |window: &gpui_kit::Window| {
                            let top = window.find(grid).bounds().top();
                            let last = window.find(gpui_kit::SharedString::from(cards.last().unwrap().clone())).bounds();
                            last.top() - top
                        };
                        let (start, wide) = cx.update(|cx| { handle.update(cx, |_, window, cx| {
                            window.render_frame(cx);
                            assert_catalog_grid(window, grid, &cards);
                            (offset(window), window.find(grid).bounds().size.width)
                        }).unwrap() });
                        cx.update(|cx| { handle.update(cx, |_, window, cx| {
                            window.render_frame(cx);
                            if page == "sidebar-snippets" {
                                let top = window.find("snippets-collection-scroll").bounds().top() + px(8.0);
                                let offset = top - window.find(gpui_kit::SharedString::from(editor_trigger.clone())).bounds().top();
                                window.scroll("snippets-collection-scroll", gpui_kit::ScrollDelta::Pixels(point(px(0.0), offset)), cx);
                            }
                            window.click(gpui_kit::SharedString::from(editor_trigger.clone()), cx);
                        }).unwrap(); });
                        let mut path = vec![start];
                        for _ in 0..14 {
                            cx.background_executor().timer(Duration::from_millis(30)).await;
                            let y = cx.update(|cx| { handle.update(cx, |_, window, cx| {
                                window.render_frame(cx);
                                offset(window)
                            }).unwrap() });
                            path.push(y);
                        }
                        let end = *path.last().unwrap();
                        if end > start {
                            assert!(path.iter().any(|&y| y > start && y < end),
                                "{grid} must interpolate rows while the drawer opens: {path:?}");
                            assert!(path.windows(2).all(|pair| pair[0] <= pair[1]),
                                "{grid} must not recoil: {path:?}");
                        }
                        cx.update(|cx| { handle.update(cx, |_, window, _| {
                            assert_catalog_grid(window, grid, &cards);
                            window.render_to_image().unwrap().save(output.with_file_name(format!("{page}-drawer.png"))).unwrap();
                        }).unwrap(); });
                        cx.update(|cx| { handle.update(cx, |_, window, cx| {
                            assert_docked(window, &editor_close);
                            assert!(window.find("sidebar-settings").visible());
                            if scenario == "drawer-cards" && page == "sidebar-known-hosts" {
                                window.press("escape", cx);
                            } else {
                                window.click(gpui_kit::SharedString::from(editor_close.clone()), cx);
                            }
                        }).unwrap(); });
                        let detail = match page {
                            "sidebar-forwarding" => "forwarding-editor-delete",
                            "sidebar-snippets" => "snippets-editor-delete",
                            "sidebar-known-hosts" => "known-hosts-detail-sidebar",
                            _ => "keychain-editor-sidebar",
                        };
                        let mut closing = vec![end];
                        for _ in 0..14 {
                            cx.background_executor().timer(Duration::from_millis(30)).await;
                            let y = cx.update(|cx| { handle.update(cx, |_, window, cx| {
                                window.render_frame(cx);
                                if window.find(grid).bounds().size.width < wide {
                                    assert!(window.try_find(detail).is_some(),
                                        "{page} changed the editor presentation before the drawer closed");
                                }
                                offset(window)
                            }).unwrap() });
                            closing.push(y);
                        }
                        assert_eq!(closing.last(), Some(&start), "failed to restore {grid}");
                        if end > start {
                            assert!(closing.iter().any(|&y| y > start && y < end),
                                "{grid} must interpolate rows while the drawer closes: {closing:?}");
                        }
                    }
                    println!("PASS: catalog grids maintain bounded tracks and animate into and out of editor drawers");
                }
                if scenario == "global-search" {
                    for page in ["sidebar-hosts", "sidebar-keychain", "sidebar-forwarding", "sidebar-snippets", "sidebar-known-hosts"] {
                        cx.update(|cx| {
                            handle.update(cx, |_, window, cx| {
                                window.click(page, cx);
                            }).unwrap();
                        });
                        for _ in 0..12 {
                            cx.background_executor().timer(Duration::from_millis(30)).await;
                            cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                        }
                        cx.update(|cx| {
                            handle.update(cx, |_, window, _| {
                                assert!(window.try_find("search-input-region").is_some(), "{page} must retain global search");
                                window.render_to_image().unwrap().save(output.with_file_name(format!("catalog-{page}.png"))).unwrap();
                            }).unwrap();
                        });
                        cx.update(|cx| {
                            handle.update(cx, |_, window, cx| {
                                window.click("search-input-region", cx);
                                window.render_frame(cx);
                                window.press(if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" }, cx);
                                window.input("SSH", cx);
                            }).unwrap();
                        });
                        cx.background_executor().timer(Duration::from_millis(80)).await;
                        cx.update(|cx| {
                            handle.update(cx, |_, window, cx| {
                                window.render_frame(cx);
                                window.render_to_image().unwrap().save(output.with_file_name(format!("global-search-{page}.png"))).unwrap();
                                for id in ["search-result:host:preview-0", "search-result:forward:preview-0:search-rule", "search-result:setting:settings.openssh_integration.mode.label"] {
                                    for _ in 0..40 {
                                        if window.try_find(id).is_some_and(|item| item.visible()) { break; }
                                        window.press("down", cx);
                                        window.render_frame(cx);
                                    }
                                    assert!(window.try_find(id).is_some_and(|item| item.visible()), "{page} must include {id}");
                                }
                                if page == "sidebar-keychain" {
                                    let forward = "search-result:forward:preview-0:search-rule";
                                    for _ in 0..40 {
                                        if window.try_find(forward).is_some_and(|item| item.visible()) { break; }
                                        window.press("up", cx);
                                        window.render_frame(cx);
                                    }
                                    window.click(forward, cx);
                                } else {
                                    window.press("escape", cx);
                                }
                            }).unwrap();
                        });
                        if page == "sidebar-keychain" {
                            for _ in 0..12 {
                                cx.background_executor().timer(Duration::from_millis(30)).await;
                                cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                            }
                            cx.update(|cx| {
                                handle.update(cx, |_, window, cx| {
                                    assert!(!window.find_all_by_label(if english { "Save rule" } else { "保存规则" }).is_empty(), "forward result must open its rule editor");
                                    window.click("forwarding-editor-cancel", cx);
                                }).unwrap();
                            });
                            for _ in 0..12 {
                                cx.background_executor().timer(Duration::from_millis(30)).await;
                                cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                            }
                        }
                    }
                    cx.update(|cx| {
                        handle.update(cx, |_, window, cx| {
                            window.click("search-input-region", cx);
                            window.press(if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" }, cx);
                            window.input(if english { "Interface font size" } else { "界面字号" }, cx);
                        }).unwrap();
                    });
                    cx.background_executor().timer(Duration::from_millis(80)).await;
                    cx.update(|cx| {
                        handle.update(cx, |_, window, cx| {
                            window.render_frame(cx);
                            window.click("search-result:setting:settings.appearance.interface_font_size.label", cx);
                        }).unwrap();
                    });
                    for _ in 0..12 {
                        cx.background_executor().timer(Duration::from_millis(30)).await;
                        cx.update(|cx| { handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap(); });
                    }
                    cx.update(|cx| {
                        handle.update(cx, |_, window, _| {
                            assert!(window.try_find("settings-interface-font-size-0-1-3-inc").is_some(), "setting result must select the typography group");
                            assert!(window.try_find("search-results").is_none(), "navigation must dismiss global results");
                        }).unwrap();
                    });
                    println!("PASS: hosts, forwarding and settings are searchable from every management page; settings result navigates to typography");
                }
                if scenario == "tab-context-focus" {
                    cx.update(|cx| {
                        handle.update(cx, |_, window, cx| {
                            window.render_frame(cx);
                            let tabs = window.find_all_by_role(gpui_kit::Role::Tab);
                            let source = tabs[0].bounds();
                            let position = point(source.left() + px(70.0), source.center().y);
                            for down in [true, false] {
                                if down {
                                    window.dispatch_event(gpui_kit::MouseDownEvent { position, button: gpui_kit::MouseButton::Right, ..Default::default() }.to_platform_input(), cx);
                                } else {
                                    window.dispatch_event(gpui_kit::MouseUpEvent { position, button: gpui_kit::MouseButton::Right, ..Default::default() }.to_platform_input(), cx);
                                }
                            }
                        }).unwrap();
                    });
                    cx.background_executor().timer(Duration::from_millis(150)).await;
                    cx.update(|cx| {
                        handle.update(cx, |_, window, cx| {
                            window.render_frame(cx);
                            assert!(!window.find_all_by_role(gpui_kit::Role::MenuItem).is_empty(), "right click must open the tab menu");
                            window.press("escape", cx);
                        }).unwrap();
                    });
                    cx.background_executor().timer(Duration::from_millis(200)).await;
                }
                if scenario == "navigation" {
                    // Include interrupted transitions, not only settled pages:
                    // both surfaces build their accessibility nodes during animation.
                    for delay in [350, 30] {
                        for target in ["sidebar-settings", "sidebar-hosts", "sidebar-keychain", "sidebar-hosts", "sidebar-forwarding", "sidebar-hosts", "sidebar-snippets", "sidebar-hosts", "sidebar-known-hosts", "sidebar-hosts", "sidebar-hosts"] {
                            println!("Navigate ({delay} ms): {target}");
                            cx.update(|cx| {
                                handle.update(cx, |_, window, cx| {
                                    window.click(target, cx);
                                    window.render_frame(cx);
                                }).unwrap();
                            });
                            for _ in 0..if delay == 350 { 12 } else { 1 } {
                                cx.background_executor().timer(Duration::from_millis(30)).await;
                                cx.update(|cx| {
                                    handle.update(cx, |_, window, cx| {
                                        window.render_frame(cx);
                                        assert_eq!(window.find(target).selected(), Some(true), "{target} should expose the current destination during navigation");
                                    }).unwrap();
                                });
                            }
                        }
                    }
                    // Hidden native windows need explicit frames to finish animation.
                    for _ in 0..12 {
                        cx.background_executor().timer(Duration::from_millis(30)).await;
                        cx.update(|cx| {
                            handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap();
                        });
                    }
                    cx.update(|cx| {
                        handle.update(cx, |_, window, cx| {
                            window.render_frame(cx);
                            assert!(window.try_find("hosts-view-mode-grid").is_some(), "navigation must return to the hosts page");
                            assert_eq!(window.elements().iter().filter(|element| {
                                element.path().last() == Some(&gpui_kit::ElementId::from("hosts-create-fab"))
                            }).count(), 1, "hosts must expose exactly one create button");
                            window.click("hosts-create-fab", cx);
                        }).unwrap();
                    });
                    cx.background_executor().timer(Duration::from_millis(350)).await;
                    cx.update(|cx| {
                        handle.update(cx, |_, window, cx| {
                            window.render_frame(cx);
                            assert!(window.try_find("host-editor-save").is_some(), "the surviving create command must open the host editor");
                        }).unwrap();
                    });
                    println!("PASS: settled and interrupted management navigation, repeated hosts click, unique create button and working host editor");
                }
                cx.update(|cx| {
                    handle
                        .update(cx, |_, window, cx| {
                            window.render_frame(cx);
                            let chrome_scene = scenario.strip_prefix("reference-").unwrap_or(&scenario);
                            if chrome_scene == "tabs-scroll" {
                                verify_tab_wheel_scrolling(window, cx);
                            }
                            if chrome_scene == "tab-context-focus" {
                                let labels: Vec<_> = window.elements().into_iter().filter(|element| {
                                    format!("{:?}", element.path().last()).contains("top-tab-label-")
                                }).collect();
                                println!("Tab label focus after menu dismissal: {:?}", labels.iter().map(|label| label.focused()).collect::<Vec<_>>());
                                assert_eq!(labels.len(), 2);
                                assert!(labels.iter().all(|label| label.focused() == Some(false)), "a pointer context menu must not leave focus on the nested tab label");
                                let tabs = window.find_all_by_role(gpui_kit::Role::Tab);
                                assert_eq!(tabs[0].selected(), Some(false));
                                assert_eq!(tabs[1].selected(), Some(true));
                            }
                            if matches!(chrome_scene, "chrome" | "chrome-active" | "chrome-close") {
                                let mut tabs: Vec<_> = window.find_all_by_role(gpui_kit::Role::Tab)
                                    .into_iter().collect();
                                tabs.sort_by(|a, b| f32::from(a.bounds().origin.x).total_cmp(&f32::from(b.bounds().origin.x)));
                                let tab = &tabs[usize::from(chrome_scene == "chrome-active")];
                                let mut position = tab.bounds().center();
                                if chrome_scene == "chrome-close" {
                                    position.x = tab.bounds().right() - px(22.0 * font / 14.0);
                                }
                                window.dispatch_event(gpui_kit::MouseMoveEvent {
                                    position,
                                    ..Default::default()
                                }.to_platform_input(), cx);
                                window.render_frame(cx);
                            }
                            #[cfg(target_os = "windows")]
                            if reference_typography {
                                verify_reference_fonts(window, &output);
                            }
                            assert!(
                                window.try_find("footer-session-info-trigger").is_none(),
                                "a preview interaction must never open a connection"
                            );
                            if matches!(scenario.as_str(), "editor" | "hover-edit") {
                                assert_docked(window, "host-editor-save");
                                assert_docked(window, "host-editor-cancel");
                                assert!(window.try_find("hosts-create-fab").is_none());
                            }
                            // Capture the settled surface after the transition wait.
                            window.render_frame(cx);
                            if matches!(scenario.as_str(), "empty" | "local" | "keychain" | "known-hosts" | "forwarding" | "snippets")
                                && height * 14.0 / font >= 370.0 {
                                let content = window.find("empty-state-content").bounds();
                                let navigation = window.find("bottom-navigation-dock").bounds();
                                assert!(content.bottom() <= navigation.top(), "empty state must stay above navigation");
                            }
                            if matches!(scenario.as_str(), "home" | "list" | "fusion") && width >= 720.0 && height >= 480.0 && font == 14.0 {
                                let viewport = window.find("hosts-collection-scroll").bounds();
                                assert!(window.find("search-input-region").bounds().right() <= window.find("quick-host-preview-local:connect").bounds().left());
                                assert!(window.find("host-group-filters").bounds().bottom() <= viewport.top());
                                let dock = window.find("bottom-navigation-dock").bounds();
                                assert!(viewport.bottom() >= dock.bottom(), "the dock must float over the scroll viewport");
                                let count = if scenario == "fusion" && (height >= 600.0 || width >= 1088.0) { 8 } else { 6 };
                                for index in 0..count {
                                    let id = gpui_kit::SharedString::from(format!("library-host-preview-{index}:connect"));
                                    let card = window.find(id).bounds();
                                    assert!(card.top() >= viewport.top() && card.bottom() <= dock.top(),
                                        "the first {count} hosts should fit above the dock");
                                }
                            }
                            if matches!(scenario.as_str(), "favorites" | "recent-hosts" | "group") {
                                assert!(window.find("library-host-preview-0:connect").visible());
                                assert!(window.find("library-host-preview-1:connect").visible());
                                assert!(window.try_find("library-host-preview-2:connect").is_none());
                            }
                            if scenario == "fusion-group" {
                                assert!(window.find("library-host-preview-2:connect").visible());
                                assert!(window.find("library-host-preview-5:connect").visible());
                                assert!(window.try_find("library-host-preview-0:connect").is_none());
                            }
                            if scenario == "fusion-pin" {
                                assert!(window.find("library-host-preview-0:edit").visible());
                                assert!(window.try_find("library-host-preview-0:sftp").is_none());
                                assert!(window.find("library-host-preview-1:sftp").visible());
                            }
                            if scenario.starts_with("tag-editor") {
                                assert!(window.find("host-tag-remove-Nginx").visible());
                                assert!(window.find("host-tag-input").visible());
                                if scenario == "tag-editor-input" {
                                    assert!(window.find("host-tag-add-Docker").visible());
                                }
                            }
                            if scenario == "local-menu" || scenario == "menu" {
                                assert!(window.try_find("popup-menu").is_some());
                            }
                            if matches!(scenario.as_str(), "agent-workspace" | "agent-empty" | "agent-blank" | "agent-chat" | "agent-history" | "agent-mentions") {
                                assert!(window.find("session-agent-new-chat").visible());
                                assert!(window.find("session-agent-title").visible());
                                if scenario != "agent-history" {
                                    assert!(window.find("session-agent-search").visible());
                                }
                                if matches!(scenario.as_str(), "agent-workspace" | "agent-history") {
                                    assert!(window.find("session-agent-history-panel").visible());
                                    assert!(window.find("session-agent-filter").visible());
                                    assert!(window.find(("agent-chat", 0usize)).visible());
                                }
                                if matches!(scenario.as_str(), "agent-empty" | "agent-blank" | "agent-mentions") {
                                    assert!(window.find(("agent-quick", 0usize)).visible());
                                    let suggestions = window.within("agent-suggestions");
                                    assert!(suggestions.find("empty-state-dots").visible());
                                    assert!(suggestions.find("empty-state-flower").visible());
                                }
                            }
                            window
                                .render_to_image()
                                .expect("capture native GPUI frame")
                                .save(&output)
                                .expect("save preview screenshot");
                            let layout: Vec<_> = [
                                "search-input-region", "host-group-filters", "sidebar-hosts", "sidebar-settings",
                                "host-favorites", "host-recent", "quick-agent", "quick-host-local:connect", "quick-host-preview-local:connect",
                                "library-host-dev:connect", "library-host-preview-0:connect", "hosts-collection-scroll",
                                "bottom-navigation-dock",
                                "hosts-view-mode", "hosts-create-fab", "window-minimize", "top-add-host", "status-footer-context", "topbar-window-drag",
                            ].into_iter().filter_map(|id| {
                                window.try_find(id).map(|element| {
                                    let bounds = element.bounds();
                                    serde_json::json!({"id": id, "x": f32::from(bounds.origin.x), "y": f32::from(bounds.origin.y), "w": f32::from(bounds.size.width), "h": f32::from(bounds.size.height)})
                                })
                            }).collect();
                            std::fs::write(output.with_extension("layout.json"), serde_json::to_vec_pretty(&layout).unwrap()).unwrap();
                            println!("Saved {}", output.display());
                        })
                        .unwrap();
                    if !interactive {
                        cx.quit();
                    }
                });
            })
            .detach();
        });
}

async fn verify_question_actions(
    handle: gpui_kit::AnyWindowHandle,
    cx: &mut gpui_kit::AsyncApp,
    edit: bool,
) {
    use gpui_kit::component::WindowExt as _;
    if edit {
        handle.update(cx, |_, window, cx| {
            window.click("session-agent-prompt-input-menu", cx);
            window.input("draft", cx);
        }).unwrap();
    }
    for attempt in 0..2 {
        handle.update(cx, |_, window, cx| {
            window.hover("session-agent-message-menu-0-plain", cx);
        }).unwrap();
        settle_dock(handle, cx).await;
        handle.update(cx, |_, window, cx| {
            let copy = window.find(("workspace.menu.copy", 0usize));
            let pencil = window.find(("agent.flow.edit", 0usize));
            assert!(copy.visible() && pencil.visible());
            assert!(copy.bounds().right() <= pencil.bounds().left());
            assert!(window.try_find(("agent.flow.branch", 0usize)).is_none());
            if edit {
                window.click(("agent.flow.edit", 0usize), cx);
            }
        }).unwrap();
        if !edit { break; }
        settle_dock(handle, cx).await;
        handle.update(cx, |_, window, cx| {
            assert!(window.find("session-agent-target-badge-生产环境 · Web").visible());
            assert!(window.find("agent-cancel-edit").visible());
            let focused = window.focused_input(cx).unwrap();
            let input = focused.as_textarea().unwrap();
            assert_eq!(input.read(cx).value().as_ref(), "部署后一直报 502，帮我看看原因。");
            if attempt == 0 {
                window.input(" changed", cx);
                window.click("agent-cancel-edit", cx);
            } else {
                window.hover("session-agent-prompt-input-menu", cx);
            }
        }).unwrap();
        settle_dock(handle, cx).await;
        if attempt == 0 {
            handle.update(cx, |_, window, cx| {
                assert!(window.try_find("agent-cancel-edit").is_none());
                assert!(window.try_find("session-agent-target-badge-生产环境 · Web").is_none());
                let focused = window.focused_input(cx).unwrap();
                assert_eq!(focused.as_textarea().unwrap().read(cx).value().as_ref(), "draft");
            }).unwrap();
        }
    }
}

async fn verify_agent_folding(
    handle: gpui_kit::AnyWindowHandle,
    cx: &mut gpui_kit::AsyncApp,
    leave_open: bool,
) {
    for (id, open) in [
        ("session-agent-thinking-header", true),
        ("session-agent-thinking-header", false),
        ("agent-fold", true),
        ("agent-fold", false),
    ] {
        handle.update(cx, |_, window, cx| {
            assert!(window.find(("session-agent-thinking-header", 1usize)).visible());
            for i in [2usize, 3] {
                assert!(window.try_find(("session-agent-thinking-header", i)).is_none());
            }
            if open {
                assert!(window.try_find("session-agent-tool-call-1").is_none());
                assert!(window.try_find("session-agent-tool-call-2").is_none());
            }
            window.click((id, if id == "agent-fold" { 4usize } else { 1usize }), cx);
        }).unwrap();
        settle_dock(handle, cx).await;
        handle.update(cx, |_, window, _| {
            if id == "agent-fold" {
                for call in ["session-agent-tool-call-1", "session-agent-tool-call-2"] {
                    assert_eq!(window.try_find(call).is_some_and(|el| el.visible()), open);
                }
            } else {
                assert_eq!(window.try_find(("thinking-content", 1usize)).is_some_and(|el| el.visible()), open);
            }
        }).unwrap();
        if leave_open && id == "agent-fold" { break; }
    }
}

// The SSH panel and the standalone page use the same list and filter.
async fn verify_agent_history_search(
    handle: gpui_kit::AnyWindowHandle,
    cx: &mut gpui_kit::AsyncApp,
) {
    handle
        .update(cx, |_, window, cx| {
            assert!(window.find(("agent-chat", 1usize)).visible());
            window.click("session-agent-filter", cx);
        })
        .unwrap();
    settle_dock(handle, cx).await;
    handle
        .update(cx, |_, window, cx| window.input("502", cx))
        .unwrap();
    settle_dock(handle, cx).await;
    handle
        .update(cx, |_, window, cx| {
            assert!(window.find(("agent-chat", 0usize)).visible());
            assert!(window.try_find(("agent-chat", 1usize)).is_none());
            window.click("session-agent-filter", cx);
        })
        .unwrap();
    settle_dock(handle, cx).await;
    handle
        .update(cx, |_, window, _| {
            assert!(window.find(("agent-chat", 1usize)).visible());
        })
        .unwrap();
    for expanded in [false, true] {
        handle.update(cx, |_, window, cx| window.click(("agent-heading", 0usize), cx)).unwrap();
        settle_dock(handle, cx).await;
        handle.update(cx, |_, window, _| {
            assert_eq!(window.find(("agent-heading", 0usize)).expanded(), Some(expanded));
            assert_eq!(window.try_find(("agent-chat", 0usize)).is_some(), expanded);
        }).unwrap();
    }
    handle.update(cx, |_, window, cx| window.hover(("agent-chat", 1usize), cx)).unwrap();
    settle_dock(handle, cx).await;
    handle.update(cx, |_, window, cx| window.click(("agent-options", 1usize), cx)).unwrap();
    settle_dock(handle, cx).await;
    handle.update(cx, |_, window, cx| {
        assert!(window.find("popup-menu").visible());
        window.press("escape", cx);
    }).unwrap();
    settle_dock(handle, cx).await;
    handle.update(cx, |_, window, cx| {
        assert!(window.try_find("popup-menu").is_none());
        window.hover("session-agent-filter", cx);
    }).unwrap();
}

#[cfg(debug_assertions)]
async fn verify_agent_attachment_drop(
    handle: gpui_kit::AnyWindowHandle,
    cx: &mut gpui_kit::AsyncApp,
    fixture: &std::path::Path,
    output: &std::path::Path,
) {
    use gpui_kit::{ExternalPaths, FileDropEvent, PlatformInput};
    for (index, (target, name)) in [
        ("agent-suggestions", "deploy.log"),
        ("session-agent-prompt-input-menu", "nginx.cfg"),
    ].into_iter().enumerate() {
        let path = fixture.join(name);
        std::fs::write(&path, "preview only").unwrap();
        let position = handle.update(cx, |_, window, cx| {
            assert!(window.find("agent-attach-file").visible());
            for removed in ["agent-hosts", "agent-mention", "agent-add-context", "agent-terminal-settings"] {
                assert!(window.try_find(removed).is_none());
            }
            let position = window.find(target).bounds().center();
            let paths = ExternalPaths([path].into_iter().collect());
            window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Entered {position, paths}),cx);
            window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Pending {position}),cx);
            position
        }).unwrap();
        settle_dock(handle,cx).await;
        handle.update(cx, |_,window,cx| {
            if index == 0 {
                window.render_to_image().unwrap().save(output.with_extension("drag.png")).unwrap();
            }
            window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Submit {position}),cx);
            window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Ended),cx);
        }).unwrap();
        settle_dock(handle,cx).await;
        handle.update(cx, |_,window,_| {
            assert!(window.find(("agent-attachment",index)).visible());
            assert!(window.try_find(("agent-attachment",index+1)).is_none());
        }).unwrap();
    }
}

#[cfg(debug_assertions)]
async fn verify_agent_workspace(
    handle: gpui_kit::AnyWindowHandle,
    cx: &mut gpui_kit::AsyncApp,
    scenario: &str,
) {
    handle
        .update(cx, |_, window, _| {
            let page = window.find("agent-workspace");
            assert!(page.visible());
            assert!(page.bounds().left() > px(0.) && page.bounds().right() < window.viewport_size().width);
        })
        .unwrap();
    match scenario {
        "agent-mentions" => {
            for (query, key, expected) in [
                ("Web", "tab", "生产环境 · Web"),
                ("数据库", "enter", "数据库主节点"),
            ] {
                handle
                    .update(cx, |_, window, cx| {
                        window.click("session-agent-prompt-input-menu", cx);
                        window.input("@", cx);
                    })
                    .unwrap();
                settle_dock(handle, cx).await;
                handle
                    .update(cx, |_, window, cx| {
                        assert!(window.find("agent-at-mention-popup").visible());
                        window.input(query, cx);
                    })
                    .unwrap();
                settle_dock(handle, cx).await;
                handle
                    .update(cx, |_, window, cx| window.press(key, cx))
                    .unwrap();
                settle_dock(handle, cx).await;
                handle
                    .update(cx, |_, window, _| {
                        assert!(window.try_find("agent-at-mention-popup").is_none());
                        let badge = gpui_kit::SharedString::from(format!(
                            "session-agent-target-badge-{expected}"
                        ));
                        assert!(window.find(badge).visible());
                    })
                    .unwrap();
            }
            for name in ["数据库主节点", "生产环境 · Web"] {
                handle.update(cx, |_, window, cx| window.click(("agent-target-choice", 1usize), cx)).unwrap();
                settle_dock(handle, cx).await;
                handle.update(cx, |_, window, _| {
                    let id = gpui_kit::SharedString::from(format!("agent-default-{name}"));
                    assert!(window.find(id).visible());
                }).unwrap();
            }
        }
        "agent-review" => {
            handle.update(cx, |_, window, cx| window.click(("agent-show-change", 6usize), cx)).unwrap();
            settle_dock(handle, cx).await;
            handle.update(cx, |_, window, _| assert!(window.find("agent-review").visible())).unwrap();
            for (button, reviewing) in [
                ("agent-review-close", false),
                ("agent-review-open", true),
            ] {
                handle
                    .update(cx, |_, window, cx| window.click(button, cx))
                    .unwrap();
                settle_dock(handle, cx).await;
                handle
                    .update(cx, |_, window, _| {
                        assert_eq!(
                            window
                                .try_find("agent-review")
                                .is_some_and(|el| el.visible()),
                            reviewing
                        );
                        if reviewing {
                            assert!(window.try_find("agent-history").is_none());
                        }
                    })
                    .unwrap();
            }
        }
        "agent-workspace" => {
            let selected = handle.update(cx, |_, window, _| {
                assert!(window.try_find("agent-hosts").is_none());
                assert!(window.try_find(("agent-chat", 4usize)).is_none());
                (0usize..4).find(|&row| window.find(("agent-chat",row)).selected() == Some(true)).unwrap()
            }).unwrap();
            for row in [(selected + 1) % 4, selected] {
                handle.update(cx, |_, window, cx| window.click(("agent-chat", row), cx)).unwrap();
                settle_dock(handle, cx).await;
                handle.update(cx, |_, window, _| {
                    assert!(window.find("agent-history").visible());
                    assert_eq!(window.find(("agent-chat", row)).selected(), Some(true));
                    assert_eq!(window.try_find("agent-review-open").is_some_and(|el|el.visible()),row == selected);
                }).unwrap();
            }
        }
        _ => {}
    }
    handle.update(cx, |_, window, cx| {
        if window.try_find("session-agent-title").is_some() {
            window.hover("session-agent-title", cx);
        } else {
            window.hover("agent-review", cx);
        }
    }).unwrap();
    settle_dock(handle, cx).await;
}

async fn settle_dock(handle: gpui_kit::AnyWindowHandle, cx: &mut gpui_kit::AsyncApp) {
    for _ in 0..16 {
        cx.background_executor().timer(Duration::from_millis(30)).await;
        handle.update(cx, |_, window, cx| window.render_frame(cx)).unwrap();
    }
}

async fn verify_drawer_dock(handle: gpui_kit::AnyWindowHandle, cx: &mut gpui_kit::AsyncApp) {
    handle.update(cx, |_, window, cx| {
        assert_docked(window, "host-editor-save");
        window.click("drawer-rename", cx);
        window.render_frame(cx);
        window.input("Edited draft", cx);
    }).unwrap();
    for choice in ["prompt-action-0", "prompt-action-1"] {
        settle_dock(handle, cx).await;
        handle.update(cx, |_, window, cx| {
            assert_docked(window, "host-editor-cancel");
            window.click("sidebar-snippets", cx);
        }).unwrap();
        settle_dock(handle, cx).await;
        handle.update(cx, |_, window, cx| {
            assert!(window.has_active_prompt());
            assert_eq!(window.find("sidebar-hosts").selected(), Some(true));
            window.click(choice, cx);
        }).unwrap();
    }
    settle_dock(handle, cx).await;
    handle.update(cx, |_, window, _| {
        assert_eq!(window.find("sidebar-snippets").selected(), Some(true));
        assert!(window.try_find("host-editor-save").is_none());
    }).unwrap();
    println!("PASS: cancelling navigation retains a modified drawer, discarding opens the destination");
}

/// Capture native frames in memory so GIF encoding cannot stall the animation.
async fn verify_rdp_motion(
    handle: gpui_kit::AnyWindowHandle,
    cx: &mut gpui_kit::AsyncApp,
    output: &std::path::Path,
) {
    use image::codecs::gif::{GifEncoder, Repeat};
    cx.update(|cx| cx.set_reduce_motion(false));
    let mut frames = Vec::new();
    let mut steps = vec!["open", "expand", "direct", "collapse"];
    if cfg!(feature = "embedded-rdp") {
        steps.extend(["external", "embedded"]);
    }
    steps.push("cancel");
    for step in steps {
        handle.update(cx, |_, window, cx| {
            window.render_frame(cx);
            match step {
                "open" => window.within("items").click(4usize, cx),
                "expand" | "collapse" => window.click("rdp-launch-settings", cx),
                "direct" => window.within("rdp-mode").click("rdp-mode-direct", cx),
                "cancel" => window.click("rdp-launch-cancel", cx),
                _ => window.click(gpui_kit::ElementId::from((
                    gpui_kit::ElementId::from("rdp-shortcut-open"),
                    if step == "external" { "item-1" } else { "item-0" }.to_string(),
                )), cx),
            }
        }).unwrap();
        let start = std::time::Instant::now();
        loop {
            let last = start.elapsed() >= Duration::from_millis(320);
            handle.update(cx, |_, window, cx| {
                window.render_frame(cx);
                if last {
                    assert_eq!(window.try_find("rdp-launch-submit").is_some(), step != "cancel");
                    assert_eq!(window.try_find("rdp-port-input").is_some(), matches!(step, "expand" | "direct"));
                }
                frames.push(image::Frame::from_parts(
                    window.render_to_image().unwrap(), 0, 0,
                    image::Delay::from_numer_denom_ms(if last { 580 } else { 40 }, 1),
                ));
            }).unwrap();
            if last { break; }
            cx.background_executor().timer(Duration::from_millis(12)).await;
        }
    }
    let file = std::fs::File::create(output.with_extension("gif")).unwrap();
    let mut encoder = GifEncoder::new_with_speed(std::io::BufWriter::new(file), 10);
    encoder.set_repeat(Repeat::Infinite).unwrap();
    encoder.encode_frames(frames).unwrap();
}

/// Exercise the real selection handler and both ends of the label transition.
/// Leave the picker open so the capture shows the new provider in Recents.
async fn verify_agent_provider_change(
    handle: gpui_kit::AnyWindowHandle,
    cx: &mut gpui_kit::AsyncApp,
    output: &std::path::Path,
) {
    let capture = std::env::var_os("MIAOMINAL_PREVIEW_MOTION").is_some();
    let mut frames = Vec::new();
    // Capture actual native frames. Defer encoding until the animation
    // finishes so the encoder doesn't consume the transition time.
    let mut record = |window: &gpui_kit::Window, delay| {
        if capture {
            frames.push(image::Frame::from_parts(
                window.render_to_image().unwrap(),
                0,
                0,
                image::Delay::from_numer_denom_ms(delay, 1),
            ));
        }
    };
    let label_offset = |window: &gpui_kit::Window| {
        window.find("agent-model-label").bounds().top()
            - window.find("agent-model-toggle").bounds().top()
    };
    let (resting, reduced) = handle
        .update(cx, |_, window, cx| {
            let before = label_offset(window);
            assert!(window.find("model-2-0").visible());
            record(window, 1000);
            window.click("model-2-0", cx);
            (before, cx.reduce_motion())
        })
        .unwrap();
    let start = handle
        .update(cx, |_, window, cx| {
            window.render_frame(cx);
            record(window, 60);
            label_offset(window)
        })
        .unwrap();
    if !reduced {
        assert!(
            start > resting,
            "provider switch skipped the label transition"
        );
    }
    for reopen in [false, true] {
        for _ in 0..if capture { 16 } else { 8 } {
            cx.background_executor()
                .timer(Duration::from_millis(if capture { 14 } else { 35 }))
                .await;
            handle
                .update(cx, |_, window, cx| {
                    window.render_frame(cx);
                    record(window, 60);
                })
                .unwrap();
        }
        handle
            .update(cx, |_, window, cx| {
                if reopen {
                    assert!(window.find("model-0-0").visible());
                    record(window, 1200);
                } else {
                    assert_eq!(label_offset(window), resting);
                    assert!(window.try_find("model-2-0").is_none());
                    record(window, 500);
                    window.click("agent-model-toggle", cx);
                }
            })
            .unwrap();
    }
    if capture {
        use image::codecs::gif::{GifEncoder, Repeat};
        let file = std::fs::File::create(output.with_extension("gif")).unwrap();
        let mut encoder = GifEncoder::new_with_speed(std::io::BufWriter::new(file), 10);
        encoder.set_repeat(Repeat::Infinite).unwrap();
        encoder.encode_frames(frames).unwrap();
    }
    println!("PASS: switched providers with the same model and reopened the picker");
}

async fn verify_provider_dock(handle: gpui_kit::AnyWindowHandle, cx: &mut gpui_kit::AsyncApp) {
    let narrow = handle.update(cx, |_, window, _| window.try_find("settings-categories").is_some()).unwrap();
    if narrow {
        handle.update(cx, |_, window, cx| window.click("settings-categories", cx)).unwrap();
        settle_dock(handle, cx).await;
    }
    handle.update(cx, |_, window, cx| window.click("settings.pages.ai_providers.title", cx)).unwrap();
    settle_dock(handle, cx).await;
    if narrow {
        handle.update(cx, |_, window, cx| window.click(("ai-nav", 0usize), cx)).unwrap();
        settle_dock(handle, cx).await;
    }
    handle.update(cx, |_, window, cx| {
        assert_docked(window, "ai-provider-add");
        window.click("ai-row-fixture", cx);
    }).unwrap();
    settle_dock(handle, cx).await;
    handle.update(cx, |_, window, cx| {
        assert!(window.try_find("ai-provider-add").is_none());
        assert_docked(window, "ai-cancel");
        assert_docked(window, "ai-save");
        assert!(window.find("ai-delete").bounds().bottom() <= window.find("settings-content").bounds().top());
        window.click("ai-delete", cx);
    }).unwrap();
    settle_dock(handle, cx).await;
    handle.update(cx, |_, window, cx| {
        assert!(window.find("ai-confirm").visible());
        window.click("ai-provider-popup-cancel", cx);
    }).unwrap();
    settle_dock(handle, cx).await;

    // A cancelled navigation must leave the modified draft intact.
    handle.update(cx, |_, window, cx| window.click(("ai-remove", 1usize), cx)).unwrap();
    for target in ["ai-confirm", "sidebar-hosts", "ai-provider-popup-cancel", "ai-undo"] {
        settle_dock(handle, cx).await;
        handle.update(cx, |_, window, cx| {
            if target == "ai-provider-popup-cancel" {
                assert!(window.find("ai-discard").visible());
            }
            if target == "ai-undo" {
                assert!(window.try_find(("ai-chip", 1usize)).is_none());
                assert_docked(window, "ai-save");
            }
            window.click(target, cx);
        }).unwrap();
    }
    settle_dock(handle, cx).await;
    handle.update(cx, |_, window, _| assert!(window.find(("ai-chip", 1usize)).visible())).unwrap();
    println!("PASS: provider dock, delete confirmation and guarded navigation");
}

/// Compare profile-motion with profile-motion-many on the same build and
/// viewport. Time forced frames only, excluding menu clicks and PNG readback.
/// Frame costs are diagnostics, geometry and interaction are the assertions.
async fn verify_profile_motion(handle: gpui_kit::AnyWindowHandle, cx: &mut gpui_kit::AsyncApp) {
    let (initial, anchor, initial_position) = cx.update(|cx| {
        cx.set_reduce_motion(false);
        handle
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                let anchor = "library-host-preview-1-layout";
                let width = window.find("hosts-collection-scroll").bounds().size.width;
                (width, anchor, window.find(anchor).bounds().origin)
            })
            .unwrap()
    });
    let mut expanded = None;
    let mut position = initial_position;
    for action in ["open", "close", "reopen"] {
        let opening = action != "close";
        if opening {
            handle
                .update(cx, |_, window, cx| {
                    window.click("library-host-preview-0:more", cx);
                })
                .unwrap();
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
        }
        handle
            .update(cx, |_, window, cx| {
                if opening {
                    window.render_frame(cx);
                    // Edit the existing profile without opening a connection.
                    window.within("items").click(1usize, cx);
                } else {
                    window.click("host-editor-cancel", cx);
                }
            })
            .unwrap();

        let mut previous = if opening { initial } else { expanded.unwrap() };
        let mut samples = Vec::new();
        let mut path = vec![position];
        let mut settled = false;
        for _ in 0..48 {
            let (width, origin, elapsed, complete) = handle
                .update(cx, |_, window, cx| {
                    let start = std::time::Instant::now();
                    window.render_frame(cx);
                    let elapsed = start.elapsed();
                    let catalog = window.find("hosts-collection-scroll").bounds();
                    let width = catalog.size.width;
                    assert!(window.find("bottom-navigation-dock").visible());
                    let complete = if opening {
                        window.try_find("host-editor-save").is_some()
                            && window.try_find("hosts-create-fab").is_none()
                    } else {
                        window.try_find("host-editor-save").is_none()
                    };
                    (
                        width,
                        window.find(anchor).bounds().origin,
                        elapsed,
                        complete,
                    )
                })
                .unwrap();
            path.push(origin);
            position = origin;
            if opening {
                assert!(
                    width <= previous,
                    "{action} jumped from {previous} to {width}"
                );
            } else {
                assert!(
                    width >= previous,
                    "{action} jumped from {previous} to {width}"
                );
            }
            // Commands change before the catalog has finished moving.
            settled = complete && previous == width && samples.len() > 2;
            if settled {
                break;
            }
            previous = width;
            samples.push(elapsed);
            cx.background_executor()
                .timer(Duration::from_millis(8))
                .await;
        }
        assert!(settled, "profile {action} never settled");
        // A cold first frame must not teleport a card or an entire section.
        let travel = position - path[0];
        for pair in path.windows(2) {
            let step = pair[1] - pair[0];
            for (distance, delta) in [(travel.x, step.x), (travel.y, step.y)] {
                assert!(
                    f32::from(delta).abs() <= f32::from(distance).abs() * 0.3 + 2.0,
                    "{anchor} jumped during {action}: {path:?}"
                );
            }
        }
        if opening {
            assert!(previous < initial);
            assert_eq!(*expanded.get_or_insert(previous), previous);
        } else {
            assert_eq!(previous, initial);
            assert_eq!(position, initial_position);
        }
        let (first, rest) = samples.split_first_mut().unwrap();
        rest.sort_unstable();
        println!(
            "profile {action} first {first:.2?}, median {:.2?}, max {:.2?}, width {previous}",
            rest[rest.len() / 2],
            rest.last().unwrap()
        );
    }
}

/// Exercise the production shell with real pointer dispatch and overflowing tabs.
/// A tab's native-caption occlusion must not swallow vertical or horizontal wheels.
fn verify_tab_wheel_scrolling(window: &mut gpui_kit::Window, cx: &mut App) {
    use gpui_kit::{ScrollDelta, ScrollEvent};
    let add_bounds = window.find("top-add-host").bounds();
    let origin = window.bounds().origin;
    let first_x = |window: &gpui_kit::Window| {
        window.find_all_by_role(gpui_kit::Role::Tab)[0]
            .bounds()
            .origin
            .x
    };
    let wheel = |window: &mut gpui_kit::Window,
                 position: gpui_kit::Point<gpui_kit::Pixels>,
                 delta,
                 cx: &mut App| {
        window.dispatch_event(
            gpui_kit::MouseMoveEvent {
                position,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            ScrollEvent {
                position,
                delta,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    };
    assert!(
        first_x(window) < px(0.0),
        "the active last tab must initially be revealed"
    );
    for close_button in [false, true] {
        let tab = window
            .find_all_by_role(gpui_kit::Role::Tab)
            .into_iter()
            .find(|tab| tab.bounds().left() >= px(20.0) && tab.bounds().right() < add_bounds.left())
            .expect("fully visible tab");
        let bounds = tab.bounds();
        let position = point(
            if close_button {
                bounds.right() - px(22.0)
            } else {
                bounds.left() + px(60.0)
            },
            bounds.center().y,
        );
        let before = first_x(window);
        wheel(window, position, ScrollDelta::Lines(point(0.0, 3.0)), cx);
        assert_eq!(
            first_x(window) - before,
            px(120.0),
            "vertical wheel over tab/close must scroll exactly once"
        );
        wheel(
            window,
            position,
            ScrollDelta::Pixels(point(px(-120.0), px(0.0))),
            cx,
        );
        assert_eq!(
            first_x(window),
            before,
            "horizontal wheel must reverse the movement"
        );
    }
    let before = first_x(window);
    wheel(
        window,
        point(px(300.0), px(6.0)),
        ScrollDelta::Lines(point(0.0, 3.0)),
        cx,
    );
    assert_eq!(
        first_x(window) - before,
        px(120.0),
        "empty titlebar padding must scroll tabs"
    );
    wheel(
        window,
        add_bounds.center(),
        ScrollDelta::Pixels(point(px(0.0), px(10000.0))),
        cx,
    );
    let start = first_x(window);
    assert!(start >= px(0.0), "scrolling back must reveal the first tab");
    wheel(
        window,
        add_bounds.center(),
        ScrollDelta::Pixels(point(px(0.0), px(10000.0))),
        cx,
    );
    assert_eq!(first_x(window), start, "start boundary must clamp");
    wheel(
        window,
        add_bounds.center(),
        ScrollDelta::Pixels(point(px(0.0), px(-10000.0))),
        cx,
    );
    let end = first_x(window);
    wheel(
        window,
        add_bounds.center(),
        ScrollDelta::Pixels(point(px(0.0), px(-10000.0))),
        cx,
    );
    assert_eq!(first_x(window), end, "end boundary must clamp");
    assert_eq!(window.find_all_by_role(gpui_kit::Role::Tab).len(), 9);
    assert_eq!(window.find("top-add-host").bounds(), add_bounds);
    assert_eq!(
        window.bounds().origin,
        origin,
        "wheel must not move the OS window"
    );
    println!(
        "PASS: overflowing tabs scroll over labels, close buttons, new-tab and empty chrome; horizontal/vertical input, both boundaries, fixed controls"
    );
}

/// Validate the glyphs used by the native shaper, including the CJK fallback.
/// A family name in a settings file alone does not prove that it rendered.
#[cfg(target_os = "windows")]
fn verify_reference_fonts(window: &mut gpui_kit::Window, output: &std::path::Path) {
    use gpui_kit::{FontWeight, SharedString, TextRun};
    let mut measurements = Vec::new();
    for (text, size, weight, expected_family) in [
        ("PowerShell", 16.0, FontWeight::SEMIBOLD, "Roboto Flex"),
        ("快捷连接", 16.0, FontWeight::SEMIBOLD, "Microsoft YaHei UI"),
        ("本地终端", 12.0, FontWeight::NORMAL, "Microsoft YaHei UI"),
        ("搜索主机", 16.0, FontWeight::NORMAL, "Microsoft YaHei UI"),
    ] {
        let mut configured = miaominal_settings::interface_font();
        configured.weight = weight;
        let mut expected = gpui_kit::font(expected_family);
        expected.weight = weight;
        let text: SharedString = text.into();
        let font_size = miaominal_settings::scaled_font_size(size);
        let observed = window.text_system().shape_line(
            text.clone(),
            font_size,
            &[TextRun {
                len: text.len(),
                font: configured,
                ..Default::default()
            }],
            None,
        );
        let reference = window.text_system().shape_line(
            text.clone(),
            font_size,
            &[TextRun {
                len: text.len(),
                font: expected,
                ..Default::default()
            }],
            None,
        );
        let glyphs = |line: &gpui_kit::ShapedLine| {
            line.runs
                .iter()
                .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.id.0))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            glyphs(&observed),
            glyphs(&reference),
            "{text} must render with {expected_family}"
        );
        measurements.push(serde_json::json!({
            "text": text.as_str(), "font_size": f32::from(font_size),
            "weight": weight.0, "verified_family": expected_family,
            "width": f32::from(observed.width),
        }));
    }
    std::fs::write(
        output.with_extension("fonts.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "viewport": {
                "width": f32::from(window.viewport_size().width),
                "height": f32::from(window.viewport_size().height),
            },
            "device_scale_factor": window.scale_factor(),
            "samples": measurements,
        }))
        .unwrap(),
    )
    .unwrap();
}
