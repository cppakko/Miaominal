# Embedded VNC

Start the standalone desktop from the workspace root.

```sh
cargo run --locked -p miaominal-ui --features embedded-vnc --example vnc
```

Enter a host, TCP port (default 5900) and VNC password in the window. The
example accepts 1–8 UTF-8 bytes. It requests a shared desktop and keeps no
saved profiles. Click the image to control it. Ctrl+Alt+Esc releases input.
Refresh requests the full screen. Disconnect also cancels a pending handshake.

Direct VNC leaves desktop and input traffic unencrypted. The example asks
for confirmation before connecting to any address except a literal loopback
IP. Prefer an SSH tunnel. The example can use an existing local tunnel.
In-app SSH routing and saved hosts are outside this prototype.

## Protocol boundaries

- The crate accepts a Tokio stream or opens TCP. It has no GPUI or SSH dependency.
- The locked vnc-rs 0.6.1 connector prefers None on mixed offers. The adapter
  negotiates RFB 3.3, 3.7 or 3.8 on the original stream and permits only
  VncAuth. It presents the checked offer to the connector and consumes its
  duplicate version echo. No upstream fork or local listener is required.
- Raw, CopyRect, ZRLE and Tight (including JPEG) update an opaque BGRA
  framebuffer in wire order. A screen can be up to 8192 pixels on either
  side and 8,294,400 pixels total. JPEG dimensions must match the rectangle.
  Legacy and extended server resizes are accepted. Same-size announcements
  preserve pixels. The client never requests a resolution change.
- The driver publishes the latest changed snapshot at up to 30 Hz and
  throttles refresh requests. Hidden sessions retain the framebuffer and
  stop publishing. Read-only mode blocks input at the protocol boundary.
  Hiding, enabling read-only mode or disconnecting releases held inputs.
- The application filters the upstream `vnc` log target because the decoder
  can log server-controlled content. The example installs no logger. The
  connector and input widget may hold temporary password allocations.
- The feature is opt-in. The normal desktop build still defaults to RDP.

## Verification

```sh
cargo test --locked -p miaominal-vnc
cargo test --locked -p miaominal-services --features embedded-vnc --test forward_desktop vnc_over_direct_tcpip
cargo test --locked -p miaominal-ui --features embedded-vnc --example vnc
```

The SSH test opens a real russh direct-tcpip channel to a loopback RFB
fixture with a pinned test host key. It checks password selection, pixels,
key release and channel EOF on an idle screen.

On Intel macOS, a loopback LibVNCServer 0.9.15 test desktop (64 × 48,
RFB 3.8, VncAuth, Raw) delivered the first frame. Its input callbacks
confirmed key and pointer press/release pairs and the server observed
disconnect. The protocol crate cross-built for Windows x64/ARM64, macOS
ARM64 and Linux x86_64/ARM64. Native builds and interactive verification
on those release targets remain pending.

## Local profiles and rollback

VNC records and password slots stay on the device. Disabling the feature
keeps the profile format readable. The first VNC write makes a sanitized
`sessions.pre-vnc.toml` next to an existing `sessions.toml`. It preserves the
previous profiles without copying legacy plaintext passwords or passphrases.
A new installation with no previous profiles needs no backup.

Before launching a version that predates VNC, close all windows, keep a
separate copy of the current configuration directory and restore
`sessions.pre-vnc.toml` as `sessions.toml`. Changes since the snapshot
will be absent. This restores configuration only. Re-enter credentials
that were removed during a protocol change.

Two ignored release-mode checks exercise full-screen Tight fills and four
simulated desktops. The latter runs for two hours. Both use in-memory
duplex streams. Timing covers protocol processing and delivery of CPU
snapshots, excluding GPU presentation and real network latency.

```sh
cargo test --locked --release -p miaominal-vnc --test rfb synthetic_frame_rate -- --ignored --nocapture
cargo test --locked --release -p miaominal-vnc --test rfb four_sessions_two_hours -- --ignored --nocapture
```
