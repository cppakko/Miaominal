<div align="center" style="border-bottom: none">
    <p>
        <img src="assets/hero.png" width="760" alt="Miaominal logo" />
    </p>
    <a href="https://github.com/cppakko/miaominal/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/cppakko/miaominal?include_prereleases&color=2ea44f"></a>
    <a href="https://github.com/cppakko/miaominal/actions/workflows/release.yml"><img alt="Release workflow" src="https://img.shields.io/github/actions/workflow/status/cppakko/miaominal/release.yml?label=release"></a>
    <a href="https://www.rust-lang.org/"><img alt="Rust 2024" src="https://img.shields.io/badge/Rust-2024-dea584?logo=rust&logoColor=white"></a>
    <a href="../LICENSE"><img alt="License GPL-3.0-only" src="https://img.shields.io/badge/license-GPL--3.0--only-blue"></a>
    <br>
    <p align="center">
        面向远程开发与服务器运维的桌面工作台，将终端、文件传输和会话级 AI 助手集中在同一工作区。
        <br>
        使用 Rust、GPUI Kit 和 <code>alacritty_terminal</code> 构建。
    </p>
</div>

<p align="center"><a href="./README.md">English</a> · <a href="./README_zh.md">简体中文</a></p>

<p align="center"><a href="https://github.com/cppakko/miaominal/releases/latest">下载</a> · <a href="#功能">功能</a> · <a href="#安装">安装</a> · <a href="#核心工作流">核心工作流</a> · <a href="#凭据与同步">凭据与同步</a> · <a href="#从源码构建">从源码构建</a></p>

## 功能

- **终端工作区**：SSH、Telnet 与本地终端，支持标签页、分屏、搜索、独立窗口和自由输入模式。
- **主机管理**：分组、标签、统一搜索与命令片段，支持 SOCKS5 / HTTP CONNECT 代理，以及从 OpenSSH、PuTTY、SecureCRT 和 FinalShell 导入 SSH 配置。
- **SFTP 文件传输**：本地 / 远程双栏浏览、上传下载、路径收藏，以及传输任务的暂停、恢复与取消。
- **Session Agent**：结合终端上下文问答，按审批模式读取文件、执行命令和编辑文件，支持附件与后台任务。
- **转发与监控**：管理本地 / 远程端口转发，查看 SSH 主机的 CPU、内存、磁盘、网络和负载指标。
- **远程桌面**：在标签页内打开 RDP 或 [VNC](#内嵌-vnc)，支持直连和 SSH 隧道。RDP 还可使用外部客户端。
- **OpenSSH 集成**：让外部客户端使用已保存的 SSH 主机，支持配置导出与 Bridge 连接。
- **配置同步**：通过 GitHub Gist 或 WebDAV 手动或自动同步配置，参与同步的敏感字段在上传前加密。

<p align="center">
    <img src="./assets/second.png" width="760" alt="主机管理界面" />
</p>

## 安装

从 [Releases](https://github.com/cppakko/miaominal/releases/latest) 下载对应系统和处理器架构的发行包。

| 平台 | 发行包 | 安装方式 |
| --- | --- | --- |
| macOS arm64 | `.dmg` | 打开后将 Miaominal 拖入 Applications |
| Windows x64 / arm64 | `*-setup.exe` | 运行安装包；也可下载 `*-standalone.exe` 免安装运行 |
| Linux x86_64 / arm64 | `.AppImage`、`.deb`、`.rpm` | AppImage 授予执行权限后运行，或使用包管理器安装 |
| 三个平台 | `*-portable.zip` | 解压运行，数据随程序保存在包内 `data` 目录 |

> [!WARNING]
> Miaominal 未经过 macOS 公证签名。如果系统阻止启动，请移除隔离属性：
> ~~~bash
> xattr -dr com.apple.quarantine /Applications/Miaominal.app
> ~~~

Linux AppImage 示例（请替换为实际下载的文件名）：

```bash
chmod +x Miaominal-0.3.1-x86_64.AppImage
./Miaominal-0.3.1-x86_64.AppImage
```

Windows 的 Standalone 版默认使用常规数据目录。需要随程序携带数据时，请选择 Portable 版，详见下方[便携模式](#数据目录与便携模式)。

## 核心工作流

### 主机与终端会话

保存 SSH、Telnet 和本地终端配置，通过分组、标签与最近连接管理日常目标。统一搜索可直接查找主机、转发规则、密钥、命令片段和设置。

在工作区中打开多个终端标签页、拆分窗格，或把标签页移入独立窗口。自由输入模式支持点击移动光标、选择和拖动可编辑文本；界面与终端的字体、字号可分别设置。

支持系统托盘、可配置的窗口关闭行为与单实例唤醒，通知中心保留操作历史，并为同步冲突等事项提供处理入口。

<p align="center">
    <img src="./assets/terminal.png" width="760" alt="终端分屏与远程监控" />
</p>

Telnet 支持直连和入口代理，但不提供 SFTP、SSH 监控、端口转发等 SSH 专用能力。每个 Telnet 主机默认禁止 Agent 执行命令，需在主机编辑器中单独开启。

> [!WARNING]
> Telnet 不加密终端流量和登录凭据，请仅在可信网络中使用；条件允许时优先选择 SSH。

### SFTP 文件传输

打开 SFTP 标签页使用本地 / 远程双栏浏览器，也可从 SSH 终端的侧边面板浏览远程文件。支持上传下载、创建目录、路径收藏，以及覆盖和删除确认。

在传输进度中心暂停、恢复或取消任务，收藏的远程路径可随配置同步。

<p align="center">
    <img src="./assets/sftp.png" width="760" alt="SFTP 文件传输界面" />
</p>

### Session Agent

在当前会话旁打开 Agent 面板，配置 OpenAI 兼容 Chat Completions 或 Anthropic Messages 模型服务，即可结合选中文本、终端上下文与附件进行问答。

通过 `@` 提及已打开或已保存的 SSH 主机，让 Agent 在指定目标上读取和搜索文件、执行命令、应用补丁。POSIX 目标还支持后台任务；配置联网检索后可使用 Web Search / Fetch。

点击回复中单行代码块的插入按钮，可把命令放入活动终端；插入不会自动按 Enter，也不会执行命令。

| 审批模式 | 行为 |
| --- | --- |
| **只读** | 允许只读工具和被判定为只读的 shell 命令，拒绝文件编辑及其他有副作用的操作。 |
| **标准** | 只读操作和低风险修改可自动执行；影响服务或危险的操作需要批准。 |
| **谨慎** | 只读操作可直接运行，其他操作请求批准。 |
| **全自动** | 只读、低风险和影响服务的操作可自动执行；危险操作仍需批准，除非另行开启自动执行破坏性操作的设置。 |

所有模式都会拒绝禁止命令和受保护的敏感路径。审批模式提供风险检查，不是操作系统级沙箱。

会话事件载荷在本地加密保存，标题、时间戳等元数据不加密。中断恢复会取消未完成的工具调用，不会自动重新执行。

<p align="center">
    <img src="./assets/agent.png" width="760" alt="Session Agent 面板" />
</p>

### 端口转发与监控

为已保存的 SSH 主机创建本地或远程转发规则，快速连接、断开、复制、编辑，或在浏览器中打开转发目标。SSH 会话就绪后，监控面板可查看 CPU、内存、Swap、磁盘、网络和负载指标。

### 远程桌面（RDP）

新建 **RDP** 主机，填写 Windows 主机名、端口和用户名。标准版默认在标签页中打开，支持直连和 SSH 隧道。内嵌连接要求服务器支持 NLA。若未保存密码，连接页会提示输入。遇到自签名证书等验证问题时，请向管理员核对 SHA-256 指纹，确认一致后选择「仅接受一次」。

右键点击标签页，在「分辨率」中选择适应窗口、实际大小或动态分辨率。底栏显示远端分辨率，并提供桌面操作和全屏按钮。点击远程桌面即可控制，按 `Ctrl+Alt+Esc` 释放输入并退出全屏。将鼠标移到屏幕顶部中央，可以查看主机名和分辨率、使用桌面操作或退出全屏。关闭标签页即可断开连接。远端断开时，标签页会保留断开提示和重连入口。

在 RDP 主机编辑器中可以单独设置分辨率、缩放、启动全屏、组合键、剪贴板和声音。保存后重新连接生效。内嵌会话通过底栏菜单手动收发剪贴板文本。麦克风和摄像头默认关闭，开启后远端可在会话期间使用，即使标签页位于后台。内嵌摄像头重定向支持 macOS 和 Windows，外部客户端可能共享全部摄像头。

在 **设置 → 连接 → 远程桌面客户端** 中修改本机默认值，或在单个主机的 **打开方式** 中指定内嵌标签或外部客户端。已有主机选择“跟随默认”时也会使用当前默认值。连接失败后可在错误页选择“用外部客户端打开…”。支持 Windows 的 `mstsc`、macOS 的 Windows App / Microsoft Remote Desktop，以及 Linux 的 Remmina / SDL3 FreeRDP。

从 SSH 主机的右键菜单选择“打开 RDP 远程桌面…”也可临时连接。如果 Windows 和 SSH 使用相同的用户名和密码，可勾选“复用 SSH 密码”，仅对本次连接生效。未勾选时，在内嵌标签页中输入 Windows 用户名和密码。使用 SSH 隧道期间请保持 Miaominal 运行，可在底部“状态”中心管理连接。

### 内嵌 VNC

桌面版默认内置 VNC 和 RDP。按[从源码构建](#从源码构建)准备好环境后，在仓库根目录运行 `cargo run --locked -p miaominal`。

- **保存主机**。新建 **VNC** 主机，分开填写地址和 TCP 端口，选择 SSH 隧道或直连。默认端口为 `5900`，显示号 `:1` 通常对应 `5901`。密码留空可在连接时输入。VNC 主机、凭据和显示偏好仅保存在本机。
- **临时连接**。右键点击 SSH 主机或其标签页，选择“通过 SSH 打开 VNC…”。默认目标 `127.0.0.1:5900` 指向最后一台 SSH 主机。核对 SSH 主机指纹，通过 SSH 验证后单独输入 VNC 密码。此操作不会修改 SSH 主机。
- **管理会话**。点击画面开始控制，按 `Ctrl+Alt+Esc` 释放输入并退出全屏。可切换适应窗口、实际大小、只读和全屏，刷新画面或发送 `Ctrl+Alt+Del`。默认允许共享，关闭共享可能使其他查看者断线。可通过标签页或底部“状态”中心管理连接，断线后手动重连。

仅支持标准 VNC 密码认证，密码长度为 1–8 个 UTF-8 字节。**VNC 本身不加密桌面画面和键鼠输入。** 建议使用 SSH 隧道，并在 SSH 出口主机上运行 VNC。若出口和 VNC 服务分属两台主机，后续网络段需另行保护。直连非回环地址前需要确认。若隧道连接失败，请检查从出口主机能否访问目标以及 SSH 转发权限。遇到其他安全模式时，请使用兼容客户端并保留服务端保护。详见[兼容性、排障和回退说明](../crates/miaominal-vnc/README.md)。

### OpenSSH 集成

在“设置 → OpenSSH 集成”中选择模式，让外部 OpenSSH 客户端使用已保存的 SSH 主机：

| 模式 | 连接方式 |
| --- | --- |
| Direct | 导出普通 OpenSSH 配置，由外部客户端连接远端；无法直接使用 Miaominal 保存的密码和专用路由。 |
| Bridge | 由 Miaominal 建立连接，使用已保存凭据和入口代理；应用需保持运行，凭据需可用。 |

设置页会显示生成的配置文件路径。找到文件中的 `Host` 别名后，即可从外部终端连接。例如，配置中出现 `Host miaominal-production` 时：

```bash
ssh miaominal-production
```

为兼容 OpenSSH，Direct 和 Bridge 导出的别名只含 ASCII 字符。如果脚本使用了含中文等非 ASCII 字符的旧别名，请在生成的配置文件中搜索原主机名称所在的 `# Miaominal Profile` 注释，将脚本中的别名换成同一段的 `Host` 值。

Bridge 不会把密码或私钥导出到生成的配置，支持连接审批、受支持平台上的系统认证和审计日志。

## 凭据与同步

本地凭据存储与云端同步分别管理：

- **本地存储**：API 密钥、SSH 密码、同步凭据和托管私钥默认保存在系统凭据存储中，也可迁移到本地加密保险库。
- **敏感字段加密**：参与同步的密码、私钥和 API 密钥使用 Argon2id 派生密钥与 AES-256-GCM 加密；普通配置不加密。GitHub token 和 WebDAV 密码仅保存在本地凭据存储中。
- **同步范围**：包括 SSH 主机、代理、命令片段、托管密钥、远程路径收藏、快捷键及模型服务等配置；界面外观等设备本地选项不参与同步。
- **自动同步**：默认关闭。开启后自动推送本地变更并检查远端更新；遇到冲突时停止自动操作并提示处理，保险库锁定期间暂停同步。

本地保险库口令与同步口令相互独立。新设备拉取配置后，需输入相同同步口令才能解密同步过来的敏感字段。

## 数据目录与便携模式

常规模式下，可在设置中选择自定义数据目录并迁移现有数据。

使用 Portable 发行包时，保持程序、`portable.flag` 和 `data` 目录一起移动；macOS 的标记文件和数据目录位于 `.app` 包旁。也可通过 `--portable` 启动参数启用便携模式。

便携模式使用本地保险库保存敏感凭据。迁移到另一台设备后，仍需原保险库口令解锁。

## 从源码构建

先安装最新稳定版 Rust 工具链（`rustup update stable`）并获取仓库源码，然后在仓库根目录执行以下命令。使用 GPUI Kit 1.2 的桌面端已在 Windows 上用 Rust 1.100.1 通过 `cargo check`。

### macOS 示例

```bash
brew install cmake
xcodebuild -downloadComponent MetalToolchain
cargo build --release
```

### Linux 示例

Ubuntu 24.04 示例：

```bash
sudo apt-get update
sudo apt-get install -y \
  build-essential clang cmake curl git pkg-config \
  libasound2-dev libdbus-1-dev libfontconfig-dev libglib2.0-dev \
  libgtk-3-dev libayatana-appindicator3-dev \
  libgit2-dev libsecret-1-dev libsqlite3-dev libssl-dev libva-dev \
  libvulkan1 libwayland-dev libx11-xcb-dev libxkbcommon-x11-dev \
  libzstd-dev
cargo build --release
```

### Windows 示例

```powershell
winget install -e --id Kitware.CMake
choco install nasm --yes --no-progress
cargo build --release
```

## 许可证

Copyright (c) 2026 akko.

Miaominal 采用 [GNU GPL-3.0-only](../LICENSE) 许可证。
