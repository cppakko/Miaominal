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
        A desktop workspace for remote development and server operations, bringing terminals, file transfers, and a session AI assistant together.
        <br>
        Built with Rust, GPUI Kit, and <code>alacritty_terminal</code>.
    </p>
</div>

<p align="center"><a href="./README.md">English</a> · <a href="./README_zh.md">简体中文</a></p>

<p align="center"><a href="https://github.com/cppakko/miaominal/releases/latest">Download</a> · <a href="#features">Features</a> · <a href="#installation">Installation</a> · <a href="#core-workflows">Core Workflows</a> · <a href="#credentials-and-sync">Credentials and Sync</a> · <a href="#building-from-source">Building from Source</a></p>

## Features

- **Terminal workspace:** SSH, Telnet, and local terminals with tabs, split panes, search, detached windows, and Free Type mode.
- **Host management:** Groups, tags, unified search, and snippets, with SOCKS5 / HTTP CONNECT proxies and SSH profile imports from OpenSSH, PuTTY, SecureCRT, and FinalShell.
- **SFTP file transfer:** Browse local and remote files side by side, upload and download, save path favorites, and pause, resume, or cancel transfers.
- **Session Agent:** Ask questions using terminal context, read files, run commands, and edit files under the selected approval mode, with attachments and background tasks.
- **Forwarding and monitoring:** Manage local and remote port forwarding, and view CPU, memory, disk, network, and load metrics for SSH hosts.
- **Remote desktop:** Open RDP or [VNC](#embedded-vnc) in a tab, directly or through SSH. RDP also supports external clients.
- **OpenSSH integration:** Use saved SSH hosts from external clients through exported configuration or Bridge connections.
- **Configuration sync:** Sync manually or automatically through GitHub Gist or WebDAV, with sensitive fields encrypted before upload.

<p align="center">
    <img src="./assets/second.png" width="760" alt="Host management" />
</p>

## Installation

Download the package for your operating system and processor architecture from [Releases](https://github.com/cppakko/miaominal/releases/latest).

| Platform | Package | Installation |
| --- | --- | --- |
| macOS arm64 | `.dmg` | Open the image and drag Miaominal into Applications |
| Windows x64 / arm64 | `*-setup.exe` | Run the installer, or download `*-standalone.exe` to run without installation |
| Linux x86_64 / arm64 | `.AppImage`, `.deb`, `.rpm` | Make the AppImage executable, or install with your package manager |
| All three platforms | `*-portable.zip` | Extract and run, keeping application data in the included `data` directory |

> [!WARNING]
> Miaominal is not notarized for macOS. If the system blocks the app, remove the quarantine attribute:
> ~~~bash
> xattr -dr com.apple.quarantine /Applications/Miaominal.app
> ~~~

Linux AppImage example (replace the filename with the one you downloaded):

```bash
chmod +x Miaominal-0.3.1-x86_64.AppImage
./Miaominal-0.3.1-x86_64.AppImage
```

The Windows Standalone version uses the standard data directory by default. Choose the Portable package to carry your data with the program; see [portable mode](#data-directories-and-portable-mode) below.

## Core Workflows

### Hosts and Terminal Sessions

Save SSH, Telnet, and local terminal profiles, and organize daily connections with groups, tags, and recent connections. Unified search finds hosts, forwarding rules, keys, snippets, and settings directly.

Open multiple terminal tabs, split panes, or move tabs into detached windows. Free Type mode lets you click to move the cursor, select editable text, and drag it. Interface and terminal fonts and sizes can be configured independently.

System tray support, configurable close behavior, and single-instance activation help manage the desktop workspace. The notification center keeps operation history and provides shortcuts for items such as sync conflicts.

<p align="center">
    <img src="./assets/terminal.png" width="760" alt="Split terminal panes and remote monitoring" />
</p>

Telnet supports direct connections and entry proxies, but SSH-only features such as SFTP, SSH monitoring, and port forwarding are unavailable. Agent command execution is disabled by default for each Telnet host and must be enabled separately in its editor.

> [!WARNING]
> Telnet does not encrypt terminal traffic or login credentials. Use it only on trusted networks; prefer SSH when available.

### SFTP File Transfer

Open an SFTP tab for the local / remote dual-pane browser, or browse remote files from an SSH terminal's side panel. Upload and download files, create directories, save path favorites, and confirm overwrites or deletes.

Pause, resume, or cancel tasks in the transfer progress center. Favorite remote paths can be synced with your configuration.

<p align="center">
    <img src="./assets/sftp.png" width="760" alt="Local and remote SFTP file browser" />
</p>

### Session Agent

Open an Agent panel next to the current session and configure an OpenAI-compatible Chat Completions or Anthropic Messages provider. Ask questions using selected text, terminal context, and attachments.

Mention opened or saved SSH hosts with `@` to read and search files, run commands, and apply patches on a specific target. POSIX targets also support background tasks. Configure web lookup to use Web Search / Fetch.

Click the insert button on a single-line code block in a reply to place the command in the active terminal. Insertion does not press Enter or execute the command.

| Approval mode | Behavior |
| --- | --- |
| **Read-only** | Allows read-only tools and shell commands assessed as read-only; denies file edits and other operations with side effects. |
| **Standard** | Read-only operations and low-risk changes can run automatically; service-impacting or dangerous actions require approval. |
| **Cautious** | Read-only operations can run directly; other operations request approval. |
| **Full auto** | Read-only, low-risk, and service-impacting actions can run automatically. Dangerous actions still require approval unless the separate destructive-action setting is enabled. |

Forbidden commands and protected sensitive paths remain blocked in every mode. Approval modes provide risk checks, not an operating-system sandbox.

Conversation event payloads are encrypted locally; metadata such as titles and timestamps is not. Recovery cancels unfinished tool calls without automatically re-executing them.

<p align="center">
    <img src="./assets/agent.png" width="760" alt="Session Agent panel" />
</p>

### Port Forwarding and Monitoring

Create local or remote forwarding rules for saved SSH hosts, then quickly connect, disconnect, copy, edit, or open the forwarded target in a browser. Once an SSH session is ready, the monitoring panel shows CPU, memory, Swap, disk, network, and load metrics.

### Remote Desktop (RDP)

Create an **RDP** host with the Windows host name, port and username. The standard build opens it in a tab by default, directly or through an SSH tunnel. The embedded client requires NLA and prompts for an unsaved password on the connection screen. For a self-signed certificate or a similar trust warning, verify the SHA-256 fingerprint with your administrator before selecting **Accept once**.

Right-click the tab and choose **Resolution** to change the display mode. The footer shows the remote resolution, desktop actions and the full-screen button. Click the desktop to control it. Press `Ctrl+Alt+Esc` to release input and leave full screen, or move the pointer to the top center for the host name, resolution, desktop actions and exit button. Close the tab to disconnect. If the remote computer ends the connection, the tab stays open with a message and a reconnect button.

Each RDP host has its own resolution, scaling, full screen, shortcuts, clipboard and audio settings. Reconnect to apply changes. In a tab, use the footer menu to send or receive clipboard text once. Microphone and camera access start disabled. If enabled, the remote PC can use them throughout the session, including in background tabs. Embedded camera redirection is available on macOS and Windows. External clients may share all cameras.

Change the device default in **Settings → Connections → Remote desktop client** or override it with **Open with** in the host editor. Existing hosts set to **Default** follow the current device setting. If a connection fails, choose **Open externally…** on the error screen. Supported clients include `mstsc` on Windows, Windows App / Microsoft Remote Desktop on macOS, and Remmina / SDL3 FreeRDP on Linux.

For a temporary connection, choose **Open RDP desktop…** from an SSH host's context menu. If Windows and SSH use the same username and password, select **Reuse SSH password** for this launch. Otherwise, enter your Windows credentials in the tab. Keep Miaominal running while using a tunnel. Manage connections in the footer **Status** center.

### Embedded VNC

Desktop builds include VNC and RDP by default. To [run from source](#building-from-source), use `cargo run --locked -p miaominal` from the repository root.

- **Save a desktop.** Add a **VNC** host, enter the address and TCP port separately and choose an SSH tunnel or a direct connection. The default port is `5900`. Display `:1` usually uses port `5901`. Leave the password empty to enter it on connection. VNC hosts, their credentials and display preferences stay on this device.
- **Connect once.** Right-click an SSH host or its tab and choose **Open VNC over SSH…**. The default target `127.0.0.1:5900` is on the final SSH host. Verify the SSH host key and enter the separate VNC password when prompted. This leaves the SSH profile unchanged.
- **Control the session.** Click the image to capture input. Press `Ctrl+Alt+Esc` to release it and leave full screen. Desktop actions include fit, actual size, view-only mode, refresh and sending `Ctrl+Alt+Del`. Sharing is on by default. Disabling it may disconnect other viewers. Use the tab or the **Status** center to manage connections. Reconnect manually after a disconnect.

Only standard VNC password authentication (1–8 UTF-8 bytes) is supported. **VNC leaves screen and input traffic unencrypted.** Prefer SSH and run VNC on the SSH exit host. Any further network segment needs its own protection. A direct connection to a non-loopback address requires confirmation. If a tunnel fails, check the destination from the SSH host and its forwarding permissions. For other security modes, use a compatible client and keep server protections enabled. See [compatibility, troubleshooting and rollback](../crates/miaominal-vnc/README.md).

### OpenSSH Integration

Choose a mode under **Settings → OpenSSH Integration** to use saved SSH hosts from external OpenSSH clients:

| Mode | Connection behavior |
| --- | --- |
| Direct | Exports ordinary OpenSSH configuration for the external client to connect. Cannot directly use passwords saved in Miaominal or Miaominal-specific routes. |
| Bridge | Miaominal establishes the connection using saved credentials and entry proxies. The app must stay running, and credentials must be available. |

The settings page shows the generated configuration file path. Find a `Host` alias in the file to connect from an external terminal. For example, if it contains `Host miaominal-production`:

```bash
ssh miaominal-production
```

Direct and Bridge export ASCII aliases for compatibility with OpenSSH. If a script uses an older alias containing non-ASCII characters, find the original name in the generated file’s `# Miaominal Profile` comment and update the script to use the `Host` value in that block.

Bridge does not export passwords or private keys into the generated configuration. It supports connection approval, system authentication on supported platforms, and audit logs.

## Credentials and Sync

Local credential storage and cloud sync are managed separately:

- **Local storage:** API keys, SSH passwords, sync credentials, and managed private keys use the system credential store by default and can be migrated to an encrypted local vault.
- **Sensitive field encryption:** Passwords, private keys, and API keys included in sync are encrypted with an Argon2id-derived key and AES-256-GCM. Ordinary configuration is not encrypted. GitHub tokens and WebDAV passwords stay in the local credential store.
- **Sync scope:** Includes SSH hosts, proxies, snippets, managed keys, remote path favorites, shortcuts, model providers, and other configuration. Device-local options such as interface appearance are excluded.
- **Automatic sync:** Disabled by default. When enabled, it pushes local changes and checks for remote updates. Conflicts stop automatic operations and prompt manual handling; sync pauses while the vault is locked.

The local vault password and sync passphrase are independent. After pulling configuration on a new device, enter the same sync passphrase to decrypt synced sensitive fields.

## Data Directories and Portable Mode

In standard mode, select a custom data directory in settings and migrate your existing data.

For Portable packages, keep the program, `portable.flag`, and `data` directory together when moving them. On macOS, the flag and data directory sit beside the `.app` bundle. You can also enable portable mode with the `--portable` startup argument.

Portable mode stores sensitive credentials in a local vault. After moving to another device, use the original vault password to unlock them.

## Building from Source

Install the latest stable Rust toolchain (`rustup update stable`) and obtain the repository source first, then run the following commands from the repository root. The desktop app with GPUI Kit 1.2 passes `cargo check` on Windows with Rust 1.100.1.

### macOS Example

```bash
brew install cmake
xcodebuild -downloadComponent MetalToolchain
cargo build --release
```

### Linux Example

Ubuntu 24.04 example:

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

### Windows Example

```powershell
winget install -e --id Kitware.CMake
choco install nasm --yes --no-progress
cargo build --release
```

## License

Copyright (c) 2026 akko.

Miaominal is licensed under [GNU GPL-3.0-only](../LICENSE).
