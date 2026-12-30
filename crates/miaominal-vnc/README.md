# Embedded VNC

The default desktop build includes both VNC and RDP. Start Miaominal
from the repository root.

```sh
cargo run --locked -p miaominal
```

For local testing, a separate
`cargo run --locked -p miaominal-ui --features embedded-vnc --example vnc`
opens a direct, shared connection without a saved profile. It can connect to
an existing local tunnel. Enter the password in the window.

## Connecting

1. Create a **VNC** host and enter a DNS name or IP address and a separate
   TCP port. Port `5900` is the default. For display `:1` the port is usually
   `5901`. Leave the password blank to enter it at connection time.
2. Prefer an **SSH tunnel**. Select the saved SSH host that can reach the
   desktop. Its jump chain, entry proxy, host-key checks and interactive
   authentication apply. The last SSH host resolves the VNC address.
   Use `127.0.0.1` if the server runs there. A failed tunnel stops the
   connection. The application never opens a local forwarding port.
3. For a one-off connection, right-click an SSH host or SSH tab and choose
   **Open VNC over SSH…**. The initial destination is `127.0.0.1:5900`.
   Verify SSH first, then enter a separate VNC password. The SSH profile
   and its saved password remain unchanged.

Standard VNC password authentication (VncAuth), VeNCrypt TLS (`X509Vnc`), and
Apple Remote Desktop (ARD, security type 30) are supported:

- **VNC password (VncAuth / VeNCrypt `X509Vnc`)**: Enter **1–8 UTF-8 bytes**.
  Multibyte characters count toward the limit. Longer passwords are rejected.
  When the server offers VeNCrypt `0.2` with `X509Vnc` (`261`), the viewer
  upgrades the connection to TLS before authentication and prompts for explicit
  one-shot approval on self-signed or untrusted certificates. Plain VncAuth
  leaves the desktop and input traffic unencrypted. See
  [RFC 6143 §7.2.2](https://www.rfc-editor.org/rfc/rfc6143.html#section-7.2.2).
- **Apple ARD (macOS Screen Sharing)**: Choose **Apple ARD** in the host editor
  and sign in with a macOS username and password (**1–63 UTF-8 bytes** each).
  ARD encrypts credentials for login while keeping the RFB stream unencrypted;
  use an SSH tunnel on untrusted networks.

Direct connections require confirmation except for literal loopback IPs.
SSH encryption ends at the last SSH host. Protect any remaining network
segment separately. Verify the host key before accepting a new SSH host.

## In a tab

- Click the image to capture input. Press `Ctrl+Alt+Esc` to release input
  and leave full screen. Use the desktop menu to send `Ctrl+Alt+Del` or perform
  one-shot text clipboard transfers (send local text or copy remote text once).
  Command on macOS maps to Super. Configure shortcut routing (**This device**,
  **Remote PC**, or **Full screen only**) under **Settings → Connections**.
  IME composition stays local until text is committed, and large commits are
  paced to avoid stalling input. The remote keyboard and fonts determine which
  characters can be displayed.
- Switch between **Fit**, **Actual size**, and **Match window** (dynamic resize
  via `ExtendedDesktopSize` when supported by the server), toggle full screen
  or view-only mode, or request a full refresh. In actual size, release input
  to scroll locally or hold Alt while scrolling. Remote cursor shapes
  (`CursorPseudo`) map standard system pointers to native hardware cursors and
  render custom cursors as a GPU overlay.
- Shared connections are requested by default. Disabling sharing can
  disconnect other clients. The server decides whether to honor the request.
  Device defaults for actual size and view-only mode are under **Settings →
  Connections**. A host saved as view-only always starts in that mode.
- Switch among independent desktop tabs or use the footer **Status** center.
  Switching away, losing focus or entering view-only mode releases held
  inputs. Closing the tab cancels any pending prompt and disconnects.
  A disconnected tab stays open for manual reconnect.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| VNC unavailable | Check that you are using the standard desktop build. |
| Invalid address or handshake | Enter only the address in the host field. Check that the TCP port serves RFB. TCP setup times out after 15 seconds and RFB negotiation after 20 seconds. |
| SSH channel refused | Check the jump chain, host keys, forwarding permissions and whether the final hop can reach the requested host and port. |
| Authentication failed | Unlock the credential store if needed. Retry with the VNC password. A change to the target can clear a saved password. |
| Unsupported security | Use a client compatible with the server's security policy. None-only, anonymous-DH `TLSVnc` (`258`), and proprietary security modes are unsupported. Keep server protections enabled. |
| Server rejected connection | The server closed security negotiation with count/type `0` (for example client limits or IP restrictions). Check server connection limits. |
| Certificate verification failed | Inspect the SHA-256 fingerprint before approving a self-signed VeNCrypt `X509Vnc` certificate. Revoked or malformed certificates are always rejected. |
| Missing or stale pixels | Request a refresh. Check the size and encoding limits below. |
| Host, route or credential source changed | Reopen the host from the current list to resolve it again. |

Automatic reconnect, external VNC clients, audio, and file transfers are outside
this version.

## Local data and rollback

VNC hosts, password slots and device preferences are excluded from sync.
Passwords use the selected credential backend. A VNC host cannot be used
as a terminal or an SSH hop. Copying a host or switching protocols creates
a new identity. Recheck credentials after changing the destination.

For a rollback, first try the current build without `embedded-vnc`. It
retains the profile format and reports the viewer as unavailable. Before
the first VNC write to an existing nonempty, VNC-free `sessions.toml`,
Miaominal saves a one-time `sessions.pre-vnc.toml` alongside it. The
snapshot omits legacy inline passwords and key passphrases.

Before running an older version that cannot parse VNC records, close all
windows and make a separate backup of the current data directory. Copy
`sessions.pre-vnc.toml` over `sessions.toml` in that directory. This
restores the earlier host list and omits changes made since the snapshot.
A new installation may have no snapshot. In that case use a known
compatible backup or remove VNC hosts in the current version before
downgrading. This procedure restores host records only. Re-enter missing
credentials. A fixture with SSH and RDP records completed this round
trip against the pre-VNC parser at `71231f8`.

## Protocol and resource limits

- The crate accepts Tokio streams or opens TCP. The service layer supplies
  a russh `direct-tcpip` stream for SSH. The driver has no SSH or GPUI
  dependency. Application code cancels and checks connection generations.
- The locked crates.io `vnc-rs` 0.6.1 connector prefers None when offered
  alongside VncAuth. The stream adapter parses `RFB MMM.mmm\n` per RFC 6143
  §7.1.1 (downgrading `3.4`–`3.6` to `3.3` and `3.8+` / `4.x` / `5.x` / Apple
  `3.889` to `3.8`), negotiates VeNCrypt `0.2` (`X509Vnc` over `tokio-rustls`),
  VncAuth, or Apple ARD (`30`), never allows `None`, and replays only the
  accepted offer to the connector. There is no upstream fork.
- CopyRect, Tight (including JPEG with a reusable decode buffer), ZRLE, Raw,
  and CursorPseudo update a 256 × 256 tiled opaque BGRA framebuffer in wire
  order. Only dirty tiles are copied and uploaded to GPUI, and unread dirty
  tiles are merged rather than dropped. The maximum is 8192 pixels per side
  and 8,294,400 pixels overall. The upstream compressed-data limit is 64 MiB.
  The viewer checks JPEG payloads against a 4 MiB limit and requires
  dimensions matching the rectangle. The client accepts `DesktopSize` and
  `ExtendedDesktopSize`, supports debounced client-initiated `SetDesktopSize`
  in Match window mode, and preserves pixels on same-size layouts (including
  when TigerVNC sends the layout alone in response to a full refresh).
- The driver drains ready rectangle batches before publishing at up to 60 Hz
  with a 1 ms micro-batch window for low interactive latency. Hidden sessions
  retain the framebuffer and stop publishing. Each input queue holds 256
  non-coalesced commands while coalescing consecutive pure pointer motion and
  resize requests in place. A stalled queue ends the session. View-only mode
  blocks remote input and outgoing clipboard transfers in both the UI and the
  driver.
- The app filters upstream VNC log messages that could contain remote
  data. The example installs no logger. The connector and input widget
  may hold temporary password allocations.

## Verification

```sh
cargo test --locked -p miaominal-vnc
cargo test --locked -p miaominal-services --features embedded-rdp,embedded-vnc
cargo test --locked -p miaominal-ui --features embedded-rdp,embedded-vnc
cargo test --locked -p miaominal-ui --features embedded-vnc --example vnc
python3 scripts/check_ui_boundaries.py
python3 scripts/generate_desktop_third_party_notices.py --check
```

The service suite opens real russh channels to loopback fixtures. It covers
host-key confirmation, interactive authentication, multiple hops, forwarding
refusal, cancellation, idle input and EOF. The workspace tests exercise
tabs, credential prompts, stale events and independent input capture.

For a separate Linux display, install TigerVNC server and password tools,
`xauth`, `xrandr`, `xsetroot`, `xev` and `xdotool`. The test creates a temporary
Xauthority file and a loopback-only server with a fresh password. It checks
two shared viewers, keyboard and pointer events in X11, a server resize,
disconnect and reconnect. It does not use the user's display.

```sh
cargo test --locked -p miaominal-vnc --test tigervnc -- --ignored
```

### Interoperability evidence

These runs used isolated test displays and VncAuth. Loopback and local
QEMU networking omit real LAN latency.

| Client and route | Server | Observed behavior |
| --- | --- | --- |
| Intel macOS, direct | LibVNCServer 0.9.15 | RFB 3.8 Raw, 64 × 48, display, key and pointer transitions, disconnect |
| Intel macOS, direct and SSH | TigerVNC Xvnc 1.15.0 on Alpine Linux x86_64 | First pixels, Tight and ZRLE, X11 input, 640 × 480 to 800 × 600, SSH channel cleanup |
| Intel macOS, direct | x11vnc 0.9.17 on an isolated X display | ZRLE, shared clients, input, resize and disconnect |
| Intel macOS, direct | QEMU 9.2.4 console | 720 × 400, two shared clients, refresh and disconnect |
| Linux x86_64 and ARM64 under QEMU TCG, direct | TigerVNC Xvnc 1.15.0 | Protocol tests and the isolated Linux display test above |

Windows TightVNC and macOS Screen Sharing in standard password mode
still need real servers. The simulated Apple banner test covers only
negotiation. ARD account authentication is unsupported. UltraVNC and
RealVNC interoperability has not been established.

### Builds and release checks

The normal desktop packaging commands include both viewers by default.
Run the verification commands above locally. The table separates build
and startup evidence from native interaction checks.

| Local build or guest | Evidence | Remaining checks |
| --- | --- | --- |
| macOS x86_64 | Native release, ad hoc signed app, DMG checksum, Portable ZIP extraction and isolated startup, Metal viewer exercise at 1× | Physical LAN and full screen, keyboard layout and IME checks |
| macOS ARM64 | Cross-linked release, bundle metadata, ad hoc signature, DMG checksum and ZIP contents | Apple Silicon launch, Retina scaling, Command, full screen and IME |
| Linux x86_64 | GNU release, Portable ZIP, Debian dependency scan and local deb, RPM and AppImage generation | Package validation stopped at the guest's BusyBox `dpkg-deb`. The X11 window opened but its captured contents were blank. Verify rendering and input on a native desktop. |
| Linux ARM64 | GNU debug application linked and protocol tests ran in a guest | Release packages, native X11 and Wayland display, input and fractional scaling |
| Windows x64 and ARM64 | MSVC protocol library builds and LLVM-MinGW debug application links | Cross-host debug builds have placeholder D3D11 shaders. A working renderer requires compiled shaders. Run the native release build with the Windows SDK and test installer, Portable ZIP, 125% and 150% scaling and shortcuts. |

Both Linux debug clients initialized portable data and created X11 windows
under QEMU TCG. Nested Weston also received Wayland surface buffers and
commits with Mesa llvmpipe. These are startup checks. Full desktop interaction,
SSH, reconnect and resource release still need native checks on the release
targets.

### Local timings

Set `MIAOMINAL_VNC_METRICS=1` to print timings locally. Protocol timings
start after RFB initialization. Rectangle processing includes JPEG decoding
and excludes upstream decompression. UI timings start when the view
receives Connected and count one submission per new image. Paint submission
ends when GPUI accepts the image. GPU completion and visible feedback on
a physical monitor require separate measurement.

```sh
cargo test --locked --release -p miaominal-vnc --test rfb synthetic_frame_rate -- --ignored --nocapture
cargo test --locked --release -p miaominal-vnc --test rfb reopen_4k_fifty_times -- --ignored --nocapture
cargo test --locked --release -p miaominal-vnc --test rfb four_sessions_two_hours -- --ignored --nocapture
```

The first test sends keys and full-screen Tight fills at 1080p and 4K
over in-memory duplex streams. Its feedback samples end when the CPU
snapshot and next update request arrive. The second test checks a full
4K image and a one-pixel update, closes the connection and waits briefly
for resource sampling. The two-hour test switches between four 1080p
sessions, verifies held-input release and checks that hidden sessions
stop publishing.

On Intel macOS, the release protocol test delivered 30.00 snapshots/s
at both sizes. Over 240 samples per size, key-to-snapshot and request
times (p50 / p95 / p99) were 33.34 / 34.64 / 35.30 ms at 1080p and
33.35 / 34.77 / 35.17 ms at 4K. Across 50 open/close cycles, idle RSS
was 66,964–67,108 KiB with nine descriptors open. A separate 1,000-cycle
run stayed within 66,912–67,132 KiB.

### Local window measurements

A separate instrumented release viewer ran on Intel macOS 26.7.4 with
Metal on a Radeon RX 7900 GRE. A loopback RFB fixture sent full-screen
Tight fills into a 960 × 600 window at 1× using Fit. It echoed a changing
pixel marker on key release. The harness injected a key about every 100 ms
and timed the first GPUI submission carrying the corresponding marker.
First submission starts at the UI's Connected event.

| Remote size | New images/s | First submission | Matched inputs | Key to submission p50 / p95 / p99 | Mean process CPU | Peak RSS | System GPU median / peak |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1920 × 1080 | 29.57 | 45.8 ms | 574 / 574 | 63.0 / 77.6 / 87.8 ms | 20.0% | 80.4 MiB | 3% / 6% |
| 3840 × 2160 | 29.71 | 54.4 ms | 1,140 / 1,140 | 64.4 / 86.0 / 99.4 ms | 71.4% | 175.2 MiB | 2% / 6% |

The runs supplied 1,800 and 3,600 frames respectively. CPU and GPU
were sampled about once a second. CPU is relative to one core and GPU
is system-wide. These synthetic results exclude physical scanout, real
desktop workloads and LAN latency. An earlier 4K run continued painting
but stopped echoing markers after 580 keys. The cause is unresolved.
The repeat above tracked capture and required no recapture. A separate
50-cycle 4K window test observed keyboard, pointer and stream closure
on every cycle with peak RSS of 177.1 MiB.

The four-session protocol run completed 2,768 switches and 30,448
post-warm-up snapshots in two hours before the TigerVNC layout fix.
The follow-up run with the fix was stopped after 1 h 51 min. It logged
2,500 switches and a final sampled RSS of 41,752 KiB. The second run
did not complete the two-hour check.
