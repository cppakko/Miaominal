# Remote desktop clients

The desktop application includes embedded RDP and external client support by default.
Use `cargo build --locked -p miaominal --no-default-features` for an external-only build.
The standalone GPUI example uses
`cargo run --locked -p miaominal-ui --features embedded-rdp --example rdp`.
Enter the certificate's DNS name or matching IP, port, username (optionally
`DOMAIN\user` or UPN) and password in the window. Enter connects, Escape
cancels setup and Ctrl+Alt+Esc releases control. Click the desktop to resume.
The example has no saved profiles and takes no credential arguments.

Bare usernames stay unqualified unless the profile specifies a domain.
After a sign-in failure, **Re-enter credentials** lets you try a different
username and password once without changing the saved profile.

## P0 implementation evidence

IronRDP 0.19 declares Rust 1.94. The optional `embedded` feature selects core,
PDU, connector, session, graphics and input plus `ironrdp-tokio` 0.14 without an
HTTP client and `ironrdp-tls` 0.3.2 with `rustls-aws-lc-rs`. The desktop service
and UI opt in with `embedded-rdp`. The `ironrdp-client` 0.3 high-level loop
applies server redirections before notifying the consumer. The module-level
API gives this implementation control of the destination and each handshake
step, including reactivation. It rejects redirects and legacy logons.

By source inspection, only HYBRID / HYBRID_EX are accepted. Rustls Strict uses
WebPKI with platform roots and name verification. An unknown issuer, a CA
certificate used as the server certificate, a name mismatch or a validity date
error prompts for a one-time decision on the opening screen. Check the endpoint
and SHA-256 fingerprint with the administrator before accepting. Declining,
closing the tab or waiting 120 seconds cancels the request. Approval retries
the handshake once and requires the same leaf certificate before sending
credentials. No exception is saved. The server must still present a supported
X.509 v3 certificate and prove possession of its private key. Other TLS failures
remain fatal.

IronRDP handles CredSSP with NTLM inside the TLS connection, including over SSH.
The client checks the TLS peer key binding before delegating credentials and
waits for early authorization with HYBRID_EX. Kerberos-only sites and servers
lacking Fast-Path input are unsupported. The RDP connector retains no password
for reactivation. The sign-in dialog can reveal the current input locally. It
hides it again on tab or window deactivation and clears it on submission.
The toolkit and SSPI own additional temporary allocations whose erasure is
not guaranteed. No desktop pixels or credentials are persisted by this path.

| Target | Dependency inspection | Build evidence | Connection, input, performance, cleanup |
| --- | --- | --- | --- |
| Windows x64 MSVC | Schannel roots, AWS-LC, libz-sys | Example and services `cargo check --locked` with Rust 1.100.1 | Pending |
| macOS arm64 | Security Framework, async-dnssd, AWS-LC, libz-sys | Dependency tree only | Pending |
| Linux x64 GNU | openssl-probe for roots, AWS-LC, libz-sys | Dependency tree only | Pending |

Allow for a native C toolchain for AWS-LC and zlib. The SSPI graph also brings
`cryptoki-sys` through smart card dependencies, without enabling smart card
redirection. Packaging, signing, third-party notices and minimum compiler for
the entire resolved graph require verification before shipping.

## Saved hosts (P1)

Select RDP in the host editor for an independent Windows host. The address,
port, username, optional domain, group and tags are metadata. Qualified usernames
win over a separate domain. A password uses the host ID's secret store slot.
Duplicating a host creates a new ID without credentials. Switching into or out
of RDP allocates a fresh host ID and clears the old credential slots. This
keeps stale SSH reconnects from reading a desktop password. References to the
old host need to be updated.

For an SSH shortcut, select **Reuse SSH password** to sign in with the SSH
account for this launch. This works for both direct and tunnelled connections
in a tab, and for supported external clients. Reopening a tab requires fresh
credentials. Key passphrases are never used as Windows passwords.
Clients that cannot accept credentials securely request them themselves.

Until older writers preserve the RDP configuration, standalone RDP hosts and
passwords stay local. Pull, overwrite and cleanup preserve those IDs. Android
hides desktop profiles. Avoid editing the same local files with an old desktop
client. Desktop and Android Rust compilation were checked on Windows. External
client launches, credential rollback and sync round trips remain unverified.

## Workspace integration (P2)

Run the application with `cargo run --locked -p miaominal`. **Default** follows
the preference in **Settings → Connections → Remote desktop client**. An unset
preference uses the embedded engine when available, including for existing hosts
set to **Default**. **External** and **In a tab** override that setting. A build
without the engine reports an explicit embedded preference as unavailable.
The tab prompts for an unsaved password and offers **Open externally…** on failure.
The status center and tab operate on the same session. A closed desktop tab
remembers the host ID and, for SSH shortcuts, the connection mode and RDP port.
Reopening resolves the profile and credentials again. Terminal splits and
cross-window transfers exclude desktop tabs. Runtime interaction is pending.

## Display and input (P3)

The RDP host editor stores display mode, initial resolution, full screen,
shortcut routing and device access separately for each host. Reconnect to
apply edits. The embedded client keeps Ctrl+Alt+Esc local. Other Ctrl, Alt
and platform shortcuts can stay local, go to the desktop, or go there only
in full screen. The OS may intercept some keys before delivery.

Embedded audio playback uses RDPSND. Microphone input uses AUDIO_INPUT.
Both microphone and camera sharing start disabled, including on copies.
Enabling either lets the remote computer request it throughout the session,
including while the tab is in the background. Camera redirection uses
RDPECAM with one camera on macOS (640 × 480 MJPEG) or Windows. Linux builds
need ALSA development headers for audio and omit the embedded camera backend.
The remote host must support and allow the corresponding channels.

External clients receive settings through temporary connection files. An
enabled camera in a .rdp file requests all cameras. Remmina uses the initial
view mode to determine keyboard grab and receives no camera setting.

Right-click the desktop tab and choose **Resolution** to select Fit, Actual size
(device pixels), or Dynamic. The footer shows the current remote dimensions.
Dynamic uses Display Control when available and otherwise scales locally.
Use the scrollbars or Alt+wheel to pan an actual-size desktop. The footer menu
sends Ctrl+Alt+Del. With clipboard redirection enabled, capturing input shares the
current local plain text and automatically syncs subsequent text copies in either
direction (256 KiB limit). Release control, switch tabs or leave the window to
stop sharing. Previously sent data stays on the peer.

File transfer requires clipboard file streaming on the server. Files are shared
only on a file gesture or an explicit menu command.

- Drop local files on the remote desktop or inside an open Explorer folder.
  The client clicks the drop position and sends Ctrl+V after the server accepts
  the file offer. Keep the destination in focus while copying.
- On macOS, hold Option and drag a remote file. The client selects the file
  and sends Ctrl+C to get its name and metadata. Keep the mouse button down
  until the file icon appears, then drop it into Finder. Downloading starts
  only when Finder supplies the destination. Releasing early or cancelling
  the drag transfers no file contents.
- To download a selection, choose **Receive selected remote files** in the
  desktop menu and pick a local folder. On other platforms, Alt-drag also
  opens a folder picker. Cancelling the picker skips the download.

The footer or fullscreen toolbar shows download progress and speed and lets
you cancel. Keep the RDP tab active and the session open. A minute of
inactivity ends an unfinished transfer. Before each file, the client checks
free space when the destination reports it. Downloads stream in 256 KiB chunks
to a temporary file in the destination folder. Completion publishes the file
without overwriting an existing one. Cancellation removes the unfinished file
and leaves any completed files in place.

Each transfer supports up to 128 uniquely named regular files. Folders and
local symlinks are excluded. Individual files of 2 GiB or more require the
server to negotiate large file support.

Click the desktop to capture input. Press `Ctrl+Alt+Esc` to release it.
The fullscreen button hides the tab bar and footer and temporarily enables
dynamic resolution for automatic sizes. Fixed resolutions stay fixed. Move the pointer to the top center for the host name,
resolution, desktop actions and exit button. Press `Ctrl+Alt+Esc` to exit and
release input. Closing the tab ends the session. Cancelling setup closes the
tab. A remote disconnect keeps the tab open with the reason and a reconnect
action. A takeover is reported only when the server identifies it explicitly.

## Connection quality

Click the waveform in the footer or full-screen toolbar. Each embedded session
samples the active RDP channel once per second. The panel shows elapsed time,
upload and download rates (excluding TLS and SSH overhead), and the number
of changed frame batches delivered to the UI. A static screen can show zero fps.

The client advertises network auto-detection during RDP negotiation.
Server-reported average RTT and estimated bandwidth expire after 30 seconds.
Direct sessions can also show the operating system's smoothed TCP RTT. A
tunneled session never substitutes loopback latency for end-to-end latency.
A dash means there is no measurement. Opening the panel sends no extra probes.

## SSH transport and lifecycle (P4)

Select **SSH tunnel** and a saved SSH host in the RDP editor. The SSH exit
opens the Windows host and port using the existing forwarding service, including
its jump chain, host key checks and interactive authentication. The SSH shortcut
targets loopback on that SSH host when tunneled. The embedded shortcut prompts
for Windows credentials in the tab and only uses SSH credentials for SSH.
Both direct and tunneled connections verify the certificate against the host name.
Changing the launch preference leaves running tunnels in place.

Each embedded connection owns a separate ephemeral loopback listener. Only TCP
uses its address. TLS and CredSSP identify the Windows destination.
Changing or losing the route stops the forward. A manual reconnect resolves the
profile and creates a fresh listener. External clients may reuse their own
matching tunnel and may show a certificate warning because they see the
loopback address. No certificate bypass is configured. Verify the destination
independently when using an external client. Tunnel recovery only reports the
forward's state. It cannot confirm Windows sign-in.

Windows compilation covers the default and optional desktop paths. Direct and
tunnel connections with both external and embedded clients, concurrent session
isolation, SSH challenges and cleanup are pending on all three platforms.

## Measuring on an authorized target

Set `MIAOMINAL_RDP_METRICS=1` before launching to print first paint latency and
five-second samples of distinct painted images per second, mean CPU frame copy
and mean `paint_image` submission time. This excludes GPU completion. The
prototype requests 1920 × 1080, coalesces damage at about 30 Hz and queues at
most one complete BGRA snapshot. A copy is about 7.9 MiB at that resolution.
Measure resident memory and GPU/cache usage for 30 minutes during interaction
and after closing. Record hardware, OS, display scale, server version and load.
Verify scaling, pointer overlap with the OS cursor, non-US layouts, composition,
key release, bad credentials, untrusted and changed certificates, network loss,
timeouts, cancellation and re-opening on each platform. No runtime measurements
or live sign-ins have been performed.
